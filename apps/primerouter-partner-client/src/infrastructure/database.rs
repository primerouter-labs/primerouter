mod client_content;
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, mpsc};
use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::any::{AnyConnectOptions, AnyPoolOptions};
use sqlx::migrate::{MigrateDatabase, Migrator};
use sqlx::{Any, AnyPool, ConnectOptions, Executor, MySql, Row, Transaction};

use crate::application::config::{PartnerStorageConfig, PartnerStorageDriver};
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError};
use crate::domain::partner_user::{
    PartnerUserContext, PartnerWebSession, ResolvedPartnerWebSession, StoredPartnerUser,
};
use crate::domain::tee_trust::PartnerTrustPolicyBundle;
use crate::ports::tee_trust::PartnerTeeTrustPolicyRepository;
use crate::ports::web_session::PartnerWebSessionRepository;

const SESSION_TOUCH_INTERVAL_SECONDS: u64 = 60;

static SQLITE_MIGRATOR: Migrator = sqlx::migrate!("./migrations/sqlite");
static MYSQL_MIGRATOR: Migrator = sqlx::migrate!("./migrations/mysql");

pub(crate) fn sqlite_database_url(path: &std::path::Path) -> io::Result<String> {
    let path = path.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "SQLite path must be valid UTF-8",
        )
    })?;
    // An opaque URL keeps Windows drive letters out of the URL authority.
    let encoded = percent_encoding::utf8_percent_encode(path, percent_encoding::NON_ALPHANUMERIC);
    Ok(format!("sqlite:{encoded}?mode=rwc"))
}

pub(crate) fn schema_migration_count(driver: PartnerStorageDriver) -> usize {
    match driver {
        PartnerStorageDriver::Sqlite => SQLITE_MIGRATOR.iter().count(),
        PartnerStorageDriver::Mysql => MYSQL_MIGRATOR.iter().count(),
    }
}

#[derive(Clone)]
pub struct PartnerDatabase {
    driver: PartnerStorageDriver,
    pool: AnyPool,
    pub(crate) local_login_reader: Option<Arc<dyn crate::ports::local_login::LocalLoginReader>>,
    pub(crate) pending_egress: super::proxy::PendingEgress,
    pub(crate) local_login_serial: Arc<std::sync::Mutex<()>>,
}

impl PartnerDatabase {
    pub async fn connect(config: &PartnerStorageConfig) -> io::Result<Self> {
        sqlx::any::install_default_drivers();
        if config.driver == PartnerStorageDriver::Sqlite {
            prepare_sqlite_parent(&config.database_url)?;
        } else {
            ensure_mysql_database_exists(&config.database_url).await?;
        }
        let options = config
            .database_url
            .parse::<AnyConnectOptions>()
            .map_err(database_error)?
            .disable_statement_logging();
        let driver = config.driver;
        let pool = AnyPoolOptions::new()
            .max_connections(match config.driver {
                // Background reconciliation and the web API must be able to
                // read concurrently; writes remain serialized by begin_write.
                PartnerStorageDriver::Sqlite => 4,
                PartnerStorageDriver::Mysql => 32,
            })
            .after_connect(move |connection, _| {
                Box::pin(async move {
                    if driver == PartnerStorageDriver::Sqlite {
                        connection.execute("PRAGMA foreign_keys = ON").await?;
                        connection.execute("PRAGMA journal_mode = WAL").await?;
                        connection.execute("PRAGMA synchronous = NORMAL").await?;
                        connection.execute("PRAGMA busy_timeout = 10000").await?;
                    }
                    Ok(())
                })
            })
            .connect_with(options)
            .await
            .map_err(database_error)?;
        let database = Self {
            driver: config.driver,
            pool,
            local_login_reader: None,
            pending_egress: Default::default(),
            local_login_serial: Arc::new(std::sync::Mutex::new(())),
        };
        database.initialize().await?;
        if config.driver == PartnerStorageDriver::Sqlite {
            harden_sqlite_file_permissions(&config.database_url)?;
        }
        Ok(database)
    }

    pub(crate) fn connect_blocking(config: PartnerStorageConfig) -> io::Result<Self> {
        execute_on_database_runtime(async move { Self::connect(&config).await })
    }

    pub(crate) fn driver(&self) -> PartnerStorageDriver {
        self.driver
    }

    pub(crate) fn pool(&self) -> &AnyPool {
        &self.pool
    }

    pub(crate) fn execute_blocking<T, F>(&self, future: F) -> io::Result<T>
    where
        T: Send + 'static,
        F: Future<Output = io::Result<T>> + Send + 'static,
    {
        execute_on_database_runtime(future)
    }

    pub(crate) async fn begin_write(&self) -> io::Result<Transaction<'_, Any>> {
        let mut transaction = self.pool.begin().await.map_err(database_error)?;
        if self.driver == PartnerStorageDriver::Sqlite {
            sqlx::query(
                "UPDATE partner_client_write_lock
                 SET singleton_id = singleton_id
                 WHERE singleton_id = 1",
            )
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;
        }
        Ok(transaction)
    }

    pub async fn upsert_partner_user(
        &self,
        user: &PartnerUserContext,
        api_key_fingerprint: &str,
        now: u64,
    ) -> io::Result<()> {
        let query = match self.driver {
            PartnerStorageDriver::Sqlite => {
                "INSERT INTO partner_client_user(
                   user_id, username, org_id, org_slug, org_name, partner_api_key, api_key_fingerprint,
                   status, last_validated_at, created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, 'ACTIVE', ?, ?, ?)
                 ON CONFLICT(user_id) DO UPDATE SET
                   username = excluded.username,
                   org_id = excluded.org_id,
                   org_slug = excluded.org_slug,
                   org_name = excluded.org_name,
                   partner_api_key = excluded.partner_api_key,
                   api_key_fingerprint = excluded.api_key_fingerprint,
                   status = 'ACTIVE',
                   last_validated_at = excluded.last_validated_at,
                   updated_at = excluded.updated_at"
            }
            PartnerStorageDriver::Mysql => {
                "INSERT INTO partner_client_user(
                   user_id, username, org_id, org_slug, org_name, partner_api_key, api_key_fingerprint,
                   status, last_validated_at, created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, 'ACTIVE', ?, ?, ?)
                 ON DUPLICATE KEY UPDATE
                   username = VALUES(username),
                   org_id = VALUES(org_id),
                   org_slug = VALUES(org_slug),
                   org_name = VALUES(org_name),
                   partner_api_key = VALUES(partner_api_key),
                   api_key_fingerprint = VALUES(api_key_fingerprint),
                   status = 'ACTIVE',
                   last_validated_at = VALUES(last_validated_at),
                   updated_at = VALUES(updated_at)"
            }
        };
        let mut transaction = self.begin_write().await?;
        sqlx::query(query)
            .bind(user.user_id.trim())
            .bind(user.username.as_deref())
            .bind(user.org_id.as_deref())
            .bind(user.org_slug.as_deref())
            .bind(user.org_name.as_deref())
            .bind(user.partner_api_key.as_str())
            .bind(api_key_fingerprint)
            .bind(now as i64)
            .bind(now as i64)
            .bind(now as i64)
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;
        transaction.commit().await.map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn background_update_api_key(&self) -> io::Result<Option<String>> {
        let row = sqlx::query(
            "SELECT CAST(partner_api_key AS CHAR) AS partner_api_key FROM partner_client_user
             WHERE status = 'ACTIVE'
             ORDER BY last_validated_at DESC, updated_at DESC
             LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.map(|row| decode_cast_text(&row, "partner_api_key", self.driver))
            .transpose()
    }

    pub(crate) async fn active_partner_users(&self) -> io::Result<Vec<StoredPartnerUser>> {
        let rows = sqlx::query(
            "SELECT user_id, username, org_id, org_slug, org_name, CAST(partner_api_key AS CHAR) AS partner_api_key
             FROM partner_client_user
             WHERE status = 'ACTIVE'
             ORDER BY user_id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.into_iter()
            .map(|row| decode_partner_user(row, self.driver))
            .collect()
    }

    pub async fn insert_web_session(&self, session: &PartnerWebSession) -> io::Result<()> {
        sqlx::query(
            "INSERT INTO partner_client_web_session(
               session_token_hash, user_id, created_at, last_seen_at
             ) VALUES (?, ?, ?, ?)",
        )
        .bind(session.session_token_hash.as_str())
        .bind(session.user_id.as_str())
        .bind(session.created_at as i64)
        .bind(session.last_seen_at as i64)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    pub async fn partner_user_for_session(
        &self,
        session_token_hash: &str,
    ) -> io::Result<Option<ResolvedPartnerWebSession>> {
        let row = sqlx::query(
            "SELECT
               u.user_id, u.username, u.org_id, u.org_slug, u.org_name,
               CAST(u.partner_api_key AS CHAR) AS partner_api_key,
               s.last_seen_at
             FROM partner_client_web_session s
             JOIN partner_client_user u ON u.user_id = s.user_id
             WHERE s.session_token_hash = ?
               AND u.status = 'ACTIVE'",
        )
        .bind(session_token_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.map(|row| {
            let last_seen_at: i64 = row.try_get("last_seen_at").map_err(database_error)?;
            let last_seen_at = u64::try_from(last_seen_at)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            Ok(ResolvedPartnerWebSession {
                user: decode_partner_user(row, self.driver)?,
                last_seen_at,
            })
        })
        .transpose()
    }

    pub async fn touch_web_session(&self, session_token_hash: &str, now: u64) -> io::Result<bool> {
        let threshold = now.saturating_sub(SESSION_TOUCH_INTERVAL_SECONDS) as i64;
        let result = sqlx::query(
            "UPDATE partner_client_web_session
             SET last_seen_at = ?
             WHERE session_token_hash = ?
               AND last_seen_at <= ?",
        )
        .bind(now as i64)
        .bind(session_token_hash)
        .bind(threshold)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn delete_web_session(&self, session_token_hash: &str) -> io::Result<()> {
        sqlx::query("DELETE FROM partner_client_web_session WHERE session_token_hash = ?")
            .bind(session_token_hash)
            .execute(&self.pool)
            .await
            .map_err(database_error)?;
        Ok(())
    }

    pub async fn clear_partner_local_data(&self, user_id: &str) -> io::Result<bool> {
        let mut transaction = self.begin_write().await?;
        let result = sqlx::query("DELETE FROM partner_client_user WHERE user_id = ?")
            .bind(user_id)
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;
        transaction.commit().await.map_err(database_error)?;
        Ok(result.rows_affected() == 1)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_local_byok_account_blocking(
        &self,
        user_id: &str,
        org_id: &str,
        llm_provider_code: &str,
        channel_id: &str,
        channel_code: &str,
        custom_channel_id: Option<&str>,
        account_display_name: &str,
        credential_registration_id: &str,
        runtime_config_revision: u64,
        egress_source: &str,
        proxy_id: Option<&str>,
        allowed_upstream_domains: &[String],
        now: u64,
    ) -> io::Result<()> {
        let database = self.clone();
        let user_id = user_id.to_string();
        let org_id = org_id.to_string();
        let llm_provider_code = llm_provider_code.to_string();
        let channel_id = channel_id.to_string();
        let channel_code = channel_code.to_string();
        let custom_channel_id = custom_channel_id.map(str::to_string);
        let account_display_name = account_display_name.to_string();
        let credential_registration_id = credential_registration_id.to_string();
        let egress_source = egress_source.to_string();
        let proxy_id = proxy_id.map(str::to_string);
        let allowed_upstream_domains_json = serde_json::to_string(allowed_upstream_domains)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error.to_string()))?;
        let byok_account_id = uuid::Uuid::now_v7().to_string();
        self.execute_blocking(async move {
            let mut transaction = database.begin_write().await?;
            sqlx::query(
                "DELETE FROM local_byok_account
                 WHERE user_id = ? AND credential_registration_id = ?",
            )
            .bind(&user_id)
            .bind(&credential_registration_id)
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "INSERT INTO local_byok_account(
                    byok_account_id, user_id, org_id, llm_provider_code, channel_id, channel_code,
                    custom_channel_id, account_display_name, credential_registration_id,
                    runtime_config_revision, egress_source, proxy_id, allowed_upstream_domains_json,
                    created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&byok_account_id)
            .bind(&user_id)
            .bind(&org_id)
            .bind(&llm_provider_code)
            .bind(&channel_id)
            .bind(&channel_code)
            .bind(custom_channel_id.as_deref())
            .bind(&account_display_name)
            .bind(&credential_registration_id)
            .bind(runtime_config_revision as i64)
            .bind(&egress_source)
            .bind(proxy_id.as_deref())
            .bind(&allowed_upstream_domains_json)
            .bind(now as i64)
            .bind(now as i64)
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;
            transaction.commit().await.map_err(database_error)?;
            Ok(())
        })
    }

    pub(crate) fn delete_local_byok_account_blocking(
        &self,
        user_id: &str,
        credential_registration_id: &str,
    ) -> io::Result<()> {
        let database = self.clone();
        let user_id = user_id.to_string();
        let credential_registration_id = credential_registration_id.to_string();
        self.execute_blocking(async move {
            let mut transaction = database.begin_write().await?;
            sqlx::query(
                "DELETE FROM local_byok_account
                 WHERE user_id = ? AND credential_registration_id = ?",
            )
            .bind(&user_id)
            .bind(&credential_registration_id)
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;
            transaction.commit().await.map_err(database_error)?;
            Ok(())
        })
    }

    async fn tee_trust_policy(&self, user_id: &str) -> io::Result<PartnerTrustPolicyBundle> {
        let row = sqlx::query(
            "SELECT CAST(policy_json AS CHAR) AS policy_json FROM partner_tee_trust_policy WHERE user_id = ?",
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        let policy_json = row
            .map(|row| decode_cast_text(&row, "policy_json", self.driver))
            .transpose()?;
        policy_json
            .map(|json| serde_json::from_str(&json).map_err(database_error))
            .transpose()
            .map(|policy| policy.unwrap_or_default())
    }

    async fn save_tee_trust_policy(
        &self,
        user_id: &str,
        policy: &PartnerTrustPolicyBundle,
        now_unix: u64,
    ) -> io::Result<()> {
        let policy_json = serde_json::to_string(policy).map_err(database_error)?;
        let query = match self.driver {
            PartnerStorageDriver::Sqlite => {
                "INSERT INTO partner_tee_trust_policy(user_id, policy_json, updated_at)
                 VALUES (?, ?, ?)
                 ON CONFLICT(user_id) DO UPDATE SET
                   policy_json = excluded.policy_json,
                   updated_at = excluded.updated_at"
            }
            PartnerStorageDriver::Mysql => {
                "INSERT INTO partner_tee_trust_policy(user_id, policy_json, updated_at)
                 VALUES (?, ?, ?)
                 ON DUPLICATE KEY UPDATE
                   policy_json = VALUES(policy_json),
                   updated_at = VALUES(updated_at)"
            }
        };
        sqlx::query(query)
            .bind(user_id)
            .bind(policy_json)
            .bind(now_unix as i64)
            .execute(&self.pool)
            .await
            .map_err(database_error)?;
        Ok(())
    }

    async fn initialize(&self) -> io::Result<()> {
        let migrator = match self.driver {
            PartnerStorageDriver::Sqlite => &SQLITE_MIGRATOR,
            PartnerStorageDriver::Mysql => &MYSQL_MIGRATOR,
        };
        migrator.run(&self.pool).await.map_err(database_error)?;
        self.prune_startup_history(current_unix_seconds()).await
    }

    async fn prune_startup_history(&self, now: u64) -> io::Result<()> {
        let mut transaction = self.begin_write().await?;
        crate::infrastructure::coordination::store::prune_startup_terminal_history(
            &mut transaction,
            now,
        )
        .await?;
        sqlx::query(
            "DELETE FROM partner_client_web_session
             WHERE user_id NOT IN (
                 SELECT user_id FROM partner_client_user WHERE status = 'ACTIVE'
             )",
        )
        .execute(&mut *transaction)
        .await
        .map_err(database_error)?;
        sqlx::query("DELETE FROM oauth_authorization_session WHERE expires_at <= ?")
            .bind(now as i64)
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;
        transaction.commit().await.map_err(database_error)
    }
}

#[async_trait::async_trait]
impl PartnerWebSessionRepository for PartnerDatabase {
    async fn user_for_session(
        &self,
        session_token_hash: &str,
    ) -> crate::domain::error::PartnerClientResult<Option<ResolvedPartnerWebSession>> {
        self.partner_user_for_session(session_token_hash)
            .await
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::WebSessionLookupFailed,
                    error.to_string(),
                )
                .with_source(error)
            })
    }

    async fn touch_session(
        &self,
        session_token_hash: &str,
        now: u64,
    ) -> crate::domain::error::PartnerClientResult<bool> {
        self.touch_web_session(session_token_hash, now)
            .await
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::WebSessionTouchFailed,
                    error.to_string(),
                )
                .with_source(error)
            })
    }

    async fn upsert_user(
        &self,
        user: &PartnerUserContext,
        api_key_fingerprint: &str,
        now: u64,
    ) -> crate::domain::error::PartnerClientResult<()> {
        self.upsert_partner_user(user, api_key_fingerprint, now)
            .await
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::WebSessionUserSaveFailed,
                    error.to_string(),
                )
                .with_source(error)
            })
    }

    async fn insert_session(
        &self,
        session: &PartnerWebSession,
    ) -> crate::domain::error::PartnerClientResult<()> {
        self.insert_web_session(session).await.map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::WebSessionCreateFailed,
                error.to_string(),
            )
            .with_source(error)
        })
    }

    async fn delete_session(
        &self,
        session_token_hash: &str,
    ) -> crate::domain::error::PartnerClientResult<()> {
        self.delete_web_session(session_token_hash)
            .await
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::WebSessionDeleteFailed,
                    error.to_string(),
                )
                .with_source(error)
            })
    }

    async fn clear_user_data(
        &self,
        user_id: &str,
    ) -> crate::domain::error::PartnerClientResult<bool> {
        self.clear_partner_local_data(user_id)
            .await
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::LocalDataClearFailed,
                    error.to_string(),
                )
                .with_source(error)
            })
    }
}

impl PartnerTeeTrustPolicyRepository for PartnerDatabase {
    fn load(
        &self,
        user_id: &str,
    ) -> crate::domain::error::PartnerClientResult<PartnerTrustPolicyBundle> {
        let database = self.clone();
        let user_id = user_id.to_string();
        self.execute_blocking(async move { database.tee_trust_policy(&user_id).await })
            .map_err(|error| {
                PartnerClientError::new(
                    crate::domain::error::PartnerClientApiStatus::TeeTrustPolicyStoreReadFailed,
                    error.to_string(),
                )
                .with_source(error)
            })
    }

    fn save(
        &self,
        user_id: &str,
        policy: &PartnerTrustPolicyBundle,
        now_unix: u64,
    ) -> crate::domain::error::PartnerClientResult<()> {
        let database = self.clone();
        let user_id = user_id.to_string();
        let policy = policy.clone();
        self.execute_blocking(async move {
            database
                .save_tee_trust_policy(&user_id, &policy, now_unix)
                .await
        })
        .map_err(|error| {
            PartnerClientError::new(
                crate::domain::error::PartnerClientApiStatus::TeeTrustPolicyStoreWriteFailed,
                error.to_string(),
            )
            .with_source(error)
        })
    }
}

async fn ensure_mysql_database_exists(database_url: &str) -> io::Result<()> {
    let exists = MySql::database_exists(database_url)
        .await
        .map_err(|error| mysql_database_setup_error("check", error))?;
    if !exists {
        MySql::create_database(database_url)
            .await
            .map_err(|error| mysql_database_setup_error("create", error))?;
    }
    Ok(())
}

#[derive(Debug)]
struct DatabaseSetupCause {
    action: String,
    source: Box<dyn std::error::Error + Send + Sync>,
}
impl std::fmt::Display for DatabaseSetupCause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "failed to {} the configured MySQL database: {}",
            self.action, self.source
        )
    }
}
impl std::error::Error for DatabaseSetupCause {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}
fn mysql_database_setup_error(
    action: &str,
    error: impl Into<Box<dyn std::error::Error + Send + Sync>>,
) -> io::Error {
    io::Error::other(DatabaseSetupCause {
        action: action.into(),
        source: error.into(),
    })
}

fn prepare_sqlite_parent(database_url: &str) -> io::Result<()> {
    let path = sqlite_path_from_url(database_url)?;
    if path == std::path::Path::new(":memory:") {
        return Ok(());
    }
    if let Some(parent) = path.parent()
        && !parent.exists()
    {
        std::fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    if !path.exists() {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn harden_sqlite_file_permissions(database_url: &str) -> io::Result<()> {
    let path = sqlite_path_from_url(database_url)?;
    if path == std::path::Path::new(":memory:") {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in sqlite_files(&path) {
            if path.exists() {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn sqlite_files(database_path: &std::path::Path) -> [PathBuf; 3] {
    let sidecar = |suffix: &str| {
        let mut value = database_path.as_os_str().to_os_string();
        value.push(suffix);
        PathBuf::from(value)
    };
    [
        database_path.to_path_buf(),
        sidecar("-wal"),
        sidecar("-shm"),
    ]
}

fn sqlite_path_from_url(database_url: &str) -> io::Result<PathBuf> {
    let location = database_url
        .strip_prefix("sqlite://")
        .or_else(|| database_url.strip_prefix("sqlite:"))
        .unwrap_or(database_url);
    let (path, query) = location.split_once('?').unwrap_or((location, ""));
    if path == ":memory:"
        || url::form_urlencoded::parse(query.as_bytes())
            .any(|(key, value)| key == "mode" && value == "memory")
    {
        return Ok(PathBuf::from(":memory:"));
    }
    let options = database_url
        .parse::<sqlx::sqlite::SqliteConnectOptions>()
        .map_err(database_error)?;
    let path = options.get_filename();
    if path.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "SQLite database URL must include a database path",
        ));
    }
    Ok(path.to_path_buf())
}

fn database_error(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::other(error)
}

fn current_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn database_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("partner-client-db")
            .enable_all()
            .build()
            .expect("Partner Client database runtime must initialize")
    })
}

pub(super) fn execute_on_database_runtime<T, F>(future: F) -> io::Result<T>
where
    T: Send + 'static,
    F: Future<Output = io::Result<T>> + Send + 'static,
{
    let (sender, receiver) = mpsc::sync_channel(1);
    drop(database_runtime().spawn(async move {
        let _ = sender.send(future.await);
    }));
    receiver.recv().map_err(|_| {
        io::Error::other("Partner Client database runtime stopped before completing the operation")
    })?
}

fn decode_cast_text(
    row: &sqlx::any::AnyRow,
    column: &str,
    driver: PartnerStorageDriver,
) -> io::Result<String> {
    match driver {
        PartnerStorageDriver::Sqlite => row.try_get(column).map_err(database_error),
        PartnerStorageDriver::Mysql => {
            let bytes: Vec<u8> = row.try_get(column).map_err(database_error)?;
            String::from_utf8(bytes)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        }
    }
}

fn decode_partner_user(
    row: sqlx::any::AnyRow,
    driver: PartnerStorageDriver,
) -> io::Result<StoredPartnerUser> {
    Ok(StoredPartnerUser {
        context: PartnerUserContext {
            user_id: row.try_get("user_id").map_err(database_error)?,
            username: row.try_get("username").map_err(database_error)?,
            org_id: row.try_get("org_id").map_err(database_error)?,
            org_slug: row.try_get("org_slug").map_err(database_error)?,
            org_name: row.try_get("org_name").map_err(database_error)?,
            partner_api_key: decode_cast_text(&row, "partner_api_key", driver)?,
        },
    })
}
