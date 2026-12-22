mod client_content;
use std::future::Future;
mod request_diagnostic;
mod route_tee_registry;
mod usage;
mod usage_journal;
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock, mpsc};

use sqlx::any::{AnyConnectOptions, AnyPoolOptions, AnyRow};
use sqlx::migrate::{MigrateDatabase, Migrator};
use sqlx::{Any, AnyPool, ConnectOptions, Executor, MySql, Row, Transaction};

use crate::application::user_session::sha256_hex;
use crate::domain::client_config::{ClientStorageConfig, ClientStorageDriver};
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::request_diagnostic::{
    ClientDiagnosticOptions, ClientDiagnosticPage, ClientDiagnosticQuery, ClientRequestRecord,
    ClientRequestStatus,
};
use crate::domain::trust::ClientTrustPolicyBundle;
use crate::domain::usage::{ClientUsageSyncState, UsageScope};
use crate::domain::user::{ClientUser, ClientWebSession};
use crate::ports::request_diagnostic::ClientRequestRecordRepository;
use crate::ports::trust::ClientTeeTrustPolicyStore;
use crate::ports::user_session::ClientUserRepository;

static SQLITE_MIGRATOR: Migrator = sqlx::migrate!("./migrations/sqlite");
static MYSQL_MIGRATOR: Migrator = sqlx::migrate!("./migrations/mysql");

const SESSION_TOUCH_INTERVAL_SECS: u64 = 60;
const RETENTION_WINDOW_MS: i64 = 90 * 86_400_000;
const RETENTION_PRUNE_INTERVAL_MS: i64 = 86_400_000;

#[derive(Default)]
pub(super) struct DatabaseCaches {
    pub(super) route_tee_registry: RwLock<HashMap<String, Option<String>>>,
    pub(super) trust_policies: RwLock<HashMap<String, ClientTrustPolicyBundle>>,
    pub(super) credentials: RwLock<HashMap<String, ClientUser>>,
    pub(super) session_last_touched: RwLock<HashMap<String, (String, u64)>>,
    pub(super) usage_generation: AtomicU64,
    pub(super) usage_options: RwLock<HashMap<UsageScope, serde_json::Value>>,
    pub(super) usage_counts: RwLock<HashMap<UsageScope, u64>>,
    pub(super) usage_sync_states: RwLock<HashMap<UsageScope, ClientUsageSyncState>>,
}

impl DatabaseCaches {
    pub(super) fn usage_gen(&self) -> u64 {
        self.usage_generation.load(Ordering::Acquire)
    }

    pub(super) fn invalidate_usage_scope(&self, scope: &UsageScope) {
        self.usage_generation.fetch_add(1, Ordering::AcqRel);
        self.usage_options
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .remove(scope);
        self.usage_counts
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .remove(scope);
    }

    pub(super) fn invalidate_usage_sync_scope(&self, scope: &UsageScope) {
        self.usage_generation.fetch_add(1, Ordering::AcqRel);
        self.usage_options
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .remove(scope);
        self.usage_counts
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .remove(scope);
        self.usage_sync_states
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .remove(scope);
    }

    pub(super) fn invalidate_all_usage(&self) {
        self.usage_generation.fetch_add(1, Ordering::AcqRel);
        self.usage_options
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
        self.usage_counts
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
        self.usage_sync_states
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
    }

    pub(super) fn invalidate_credentials(&self) {
        self.credentials
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
    }

    pub(super) fn invalidate_user(&self, user_id: &str) {
        self.invalidate_credentials();
        self.trust_policies
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .remove(user_id);
        self.session_last_touched
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .retain(|_, (owner, _)| owner != user_id);
        self.usage_generation.fetch_add(1, Ordering::AcqRel);
        self.usage_options
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .retain(|scope, _| scope.user_id != user_id);
        self.usage_counts
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .retain(|scope, _| scope.user_id != user_id);
        self.usage_sync_states
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .retain(|scope, _| scope.user_id != user_id);
    }
}

pub(super) struct WriteTransaction<'a> {
    tx: Transaction<'a, Any>,
    _guard: Option<tokio::sync::OwnedMutexGuard<()>>,
}

impl<'a> WriteTransaction<'a> {
    pub(super) fn tx(&mut self) -> &mut Transaction<'a, Any> {
        &mut self.tx
    }

    pub(super) async fn commit(self) -> io::Result<()> {
        let Self { tx, _guard } = self;
        let result = tx.commit().await.map_err(database_error);
        drop(_guard);
        result
    }
}

#[derive(Clone)]
pub(crate) struct ClientUserDatabase {
    driver: ClientStorageDriver,
    pool: AnyPool,
    write_lock: Arc<tokio::sync::Mutex<()>>,
    caches: Arc<DatabaseCaches>,
}

impl ClientUserDatabase {
    pub(super) async fn acquire_write_guard(&self) -> Option<tokio::sync::OwnedMutexGuard<()>> {
        if self.driver == ClientStorageDriver::Sqlite {
            Some(self.write_lock.clone().lock_owned().await)
        } else {
            None
        }
    }

    pub(super) async fn begin_write(&self) -> io::Result<WriteTransaction<'_>> {
        let guard = self.acquire_write_guard().await;
        let tx = self.pool.begin().await.map_err(database_error)?;
        Ok(WriteTransaction { tx, _guard: guard })
    }

    pub(crate) fn connect_blocking(config: ClientStorageConfig) -> UserClientResult<Self> {
        execute_on_database_runtime(async move { Self::connect(&config).await })
            .map_err(database_initialization_error)
    }

    async fn connect(config: &ClientStorageConfig) -> io::Result<Self> {
        sqlx::any::install_default_drivers();
        match config.driver {
            ClientStorageDriver::Sqlite => prepare_sqlite_parent(&config.database_url)?,
            ClientStorageDriver::Mysql => {
                ensure_mysql_database_exists(&config.database_url).await?
            }
        }
        let options = config
            .database_url
            .parse::<AnyConnectOptions>()
            .map_err(database_error)?
            .disable_statement_logging();
        let driver = config.driver;
        let pool = AnyPoolOptions::new()
            .max_connections(match driver {
                // Concurrent WAL readers run across up to 4 connections while
                // SQLite writes serialize cleanly on write_lock before acquiring
                // a pool connection.
                ClientStorageDriver::Sqlite => 4,
                ClientStorageDriver::Mysql => 32,
            })
            .after_connect(move |connection, _| {
                Box::pin(async move {
                    if driver == ClientStorageDriver::Sqlite {
                        connection.execute("PRAGMA busy_timeout = 10000").await?;
                        connection.execute("PRAGMA foreign_keys = ON").await?;
                        connection.execute("PRAGMA journal_mode = WAL").await?;
                        connection.execute("PRAGMA synchronous = NORMAL").await?;
                        connection.execute("PRAGMA cache_size = -16000").await?;
                        connection.execute("PRAGMA temp_store = MEMORY").await?;
                    }
                    Ok(())
                })
            })
            .connect_with(options)
            .await
            .map_err(database_error)?;
        let database = Self {
            driver,
            pool,
            write_lock: Arc::new(tokio::sync::Mutex::new(())),
            caches: Arc::new(DatabaseCaches::default()),
        };
        database.initialize().await?;
        if driver == ClientStorageDriver::Sqlite {
            harden_sqlite_file_permissions(&config.database_url)?;
        }
        Ok(database)
    }

    fn execute<T, F>(&self, future: F) -> UserClientResult<T>
    where
        T: Send + 'static,
        F: Future<Output = io::Result<T>> + Send + 'static,
    {
        execute_on_database_runtime(future).map_err(database_operation_error)
    }

    async fn initialize(&self) -> io::Result<()> {
        let migrator = match self.driver {
            ClientStorageDriver::Sqlite => &SQLITE_MIGRATOR,
            ClientStorageDriver::Mysql => &MYSQL_MIGRATOR,
        };
        migrator.run(&self.pool).await.map_err(database_error)?;
        self.ensure_auxiliary_schema().await?;
        let now_ms = unix_now_ms() as i64;
        sqlx::query(
            "UPDATE client_request_record
             SET status = 'canceled',
                 completed_at_ms = COALESCE(completed_at_ms, ?),
                 duration_ms = COALESCE(duration_ms, CASE WHEN ? >= started_at_ms THEN ? - started_at_ms ELSE 0 END),
                 diagnostic = COALESCE(diagnostic, 'Request interrupted by User Client restart')
             WHERE status = 'in_progress'",
        )
        .bind(now_ms)
        .bind(now_ms)
        .bind(now_ms)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        let stripped_usage_rows = self.migrate_strip_usage_signed_execution(now_ms).await?;
        usage_journal::reconcile_orphaned_local_records(self, now_ms).await?;
        let compressed_evidence_rows =
            usage_journal::migrate_compress_evidence_blobs(self, now_ms).await?;
        let pruned_rows = self.prune_expired_history(now_ms).await?;
        if self.driver == ClientStorageDriver::Sqlite {
            self.reclaim_sqlite_space(
                stripped_usage_rows > 0 || compressed_evidence_rows > 0,
                pruned_rows > 0,
            )
            .await?;
        }
        Ok(())
    }

    async fn ensure_auxiliary_schema(&self) -> io::Result<()> {
        let (blob_ddl, maint_ddl) = match self.driver {
            ClientStorageDriver::Sqlite => (
                "CREATE TABLE IF NOT EXISTS client_evidence_blob (
                    payload_sha256 VARCHAR(64) PRIMARY KEY,
                    encoding VARCHAR(16) NOT NULL,
                    payload_blob BLOB NOT NULL
                )",
                "CREATE TABLE IF NOT EXISTS client_db_maintenance (
                    maintenance_key TEXT PRIMARY KEY,
                    value TEXT NOT NULL,
                    updated_at_ms INTEGER NOT NULL
                )",
            ),
            ClientStorageDriver::Mysql => (
                "CREATE TABLE IF NOT EXISTS client_evidence_blob (
                    payload_sha256 VARCHAR(64) COLLATE utf8mb4_bin PRIMARY KEY,
                    encoding VARCHAR(16) COLLATE utf8mb4_bin NOT NULL,
                    payload_blob LONGBLOB NOT NULL
                ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin",
                "CREATE TABLE IF NOT EXISTS client_db_maintenance (
                    maintenance_key VARCHAR(128) COLLATE utf8mb4_bin PRIMARY KEY,
                    value VARCHAR(255) COLLATE utf8mb4_bin NOT NULL,
                    updated_at_ms BIGINT NOT NULL
                ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin",
            ),
        };
        sqlx::query(blob_ddl)
            .execute(&self.pool)
            .await
            .map_err(database_error)?;
        sqlx::query(maint_ddl)
            .execute(&self.pool)
            .await
            .map_err(database_error)?;
        if self.driver == ClientStorageDriver::Sqlite {
            sqlx::query(
                "CREATE INDEX IF NOT EXISTS idx_client_request_evidence_sha256
                 ON client_request_evidence(payload_sha256)",
            )
            .execute(&self.pool)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "CREATE INDEX IF NOT EXISTS idx_client_request_evidence_recorded_at
                 ON client_request_evidence(recorded_at_ms)",
            )
            .execute(&self.pool)
            .await
            .map_err(database_error)?;
        }
        Ok(())
    }

    pub(super) async fn maintenance_value(&self, key: &str) -> io::Result<Option<String>> {
        let sql = format!(
            "SELECT {} FROM client_db_maintenance WHERE maintenance_key = ?",
            usage::text_column(self.driver, "value")
        );
        let row = sqlx::query(&sql)
            .bind(key)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?;
        row.map(|row| usage::row_text(&row, "value", self.driver))
            .transpose()
    }

    pub(super) async fn set_maintenance_value(
        &self,
        key: &str,
        value: &str,
        now_ms: i64,
    ) -> io::Result<()> {
        let _guard = self.acquire_write_guard().await;
        let sql = match self.driver {
            ClientStorageDriver::Sqlite => {
                "INSERT INTO client_db_maintenance(maintenance_key, value, updated_at_ms)
                 VALUES (?, ?, ?)
                 ON CONFLICT(maintenance_key) DO UPDATE SET
                   value = excluded.value,
                   updated_at_ms = excluded.updated_at_ms"
            }
            ClientStorageDriver::Mysql => {
                "INSERT INTO client_db_maintenance(maintenance_key, value, updated_at_ms)
                 VALUES (?, ?, ?)
                 ON DUPLICATE KEY UPDATE
                   value = VALUES(value),
                   updated_at_ms = VALUES(updated_at_ms)"
            }
        };
        sqlx::query(sql)
            .bind(key)
            .bind(value)
            .bind(now_ms)
            .execute(&self.pool)
            .await
            .map_err(database_error)?;
        Ok(())
    }

    async fn migrate_strip_usage_signed_execution(&self, now_ms: i64) -> io::Result<u64> {
        const KEY: &str = "strip_usage_signed_execution_v1";
        if self.maintenance_value(KEY).await?.is_some() {
            return Ok(0);
        }
        let stripped = match self.driver {
            ClientStorageDriver::Sqlite => {
                let mut wtx = self.begin_write().await?;
                let result = sqlx::query(
                    "UPDATE client_usage_record
                     SET local_record_json = CASE
                             WHEN local_record_json IS NOT NULL
                                  AND json_valid(local_record_json) = 1
                                  AND json_type(local_record_json, '$.signedExecution') IS NOT NULL
                             THEN json_set(
                                 json_remove(local_record_json, '$.signedExecution'),
                                 '$.hasUsageReceipt',
                                 json('true')
                             )
                             ELSE local_record_json
                         END,
                         record_json = CASE
                             WHEN json_type(record_json, '$.signedExecution') IS NOT NULL
                             THEN json_set(
                                 json_remove(record_json, '$.signedExecution'),
                                 '$.hasUsageReceipt',
                                 json('true')
                             )
                             ELSE record_json
                         END
                     WHERE (
                             instr(record_json, '\"signedExecution\"') > 0
                             AND json_type(record_json, '$.signedExecution') IS NOT NULL
                           )
                        OR (
                             local_record_json IS NOT NULL
                             AND instr(local_record_json, '\"signedExecution\"') > 0
                             AND json_valid(local_record_json) = 1
                             AND json_type(local_record_json, '$.signedExecution') IS NOT NULL
                           )",
                )
                .execute(&mut **wtx.tx())
                .await
                .map_err(database_error)?;
                wtx.commit().await?;
                result.rows_affected()
            }
            ClientStorageDriver::Mysql => {
                let mut total = 0_u64;
                loop {
                    let sql = format!(
                        "SELECT user_id, instance_id, login_key_id, request_id, {}, {}
                         FROM client_usage_record
                         WHERE LOCATE('\"signedExecution\"', record_json) > 0
                            OR (local_record_json IS NOT NULL AND LOCATE('\"signedExecution\"', local_record_json) > 0)
                         LIMIT 200",
                        usage::text_column(self.driver, "record_json"),
                        usage::text_column(self.driver, "local_record_json"),
                    );
                    let rows = sqlx::query(&sql)
                        .fetch_all(&self.pool)
                        .await
                        .map_err(database_error)?;
                    if rows.is_empty() {
                        break;
                    }
                    let mut updated_in_batch = 0_u64;
                    let mut wtx = self.begin_write().await?;
                    for row in rows {
                        let user_id: String = row.try_get("user_id").map_err(database_error)?;
                        let instance_id: String =
                            row.try_get("instance_id").map_err(database_error)?;
                        let request_id: String =
                            row.try_get("request_id").map_err(database_error)?;
                        let record_text = usage::row_text(&row, "record_json", self.driver)?;
                        let local_text =
                            usage::optional_row_text(&row, "local_record_json", self.driver)?;
                        let (next_record, record_changed) =
                            strip_signed_execution_json(&record_text);
                        let (next_local, local_changed) = match local_text {
                            Some(text) => {
                                let (stripped_text, changed) = strip_signed_execution_json(&text);
                                (Some(stripped_text), changed)
                            }
                            None => (None, false),
                        };
                        if !record_changed && !local_changed {
                            continue;
                        }
                        sqlx::query(
                            "UPDATE client_usage_record
                             SET record_json = ?, local_record_json = ?
                             WHERE user_id = ? AND instance_id = ? AND login_key_id = ? AND request_id = ?",
                        )
                        .bind(next_record)
                        .bind(next_local)
                        .bind(user_id)
                        .bind(instance_id).bind(row.try_get::<String, _>("login_key_id").map_err(database_error)?)
                        .bind(request_id)
                        .execute(&mut **wtx.tx())
                        .await
                        .map_err(database_error)?;
                        updated_in_batch += 1;
                    }
                    wtx.commit().await?;
                    total += updated_in_batch;
                    if updated_in_batch == 0 {
                        break;
                    }
                }
                total
            }
        };
        if stripped > 0 {
            self.caches.invalidate_all_usage();
        }
        self.set_maintenance_value(KEY, &stripped.to_string(), now_ms)
            .await?;
        Ok(stripped)
    }

    async fn prune_expired_history(&self, now_ms: i64) -> io::Result<u64> {
        const KEY: &str = "retention_prune_last_ms";
        if let Some(last) = self.maintenance_value(KEY).await?
            && let Ok(last_ms) = last.parse::<i64>()
            && now_ms.saturating_sub(last_ms) < RETENTION_PRUNE_INTERVAL_MS
        {
            return Ok(0);
        }
        let cutoff_ms = now_ms.saturating_sub(RETENTION_WINDOW_MS);
        let mut wtx = self.begin_write().await?;
        let diag_deleted = sqlx::query(
            "DELETE FROM client_request_record
             WHERE status <> 'in_progress'
               AND COALESCE(completed_at_ms, started_at_ms) < ?",
        )
        .bind(cutoff_ms)
        .execute(&mut **wtx.tx())
        .await
        .map_err(database_error)?
        .rows_affected();
        let usage_deleted = sqlx::query(
            "DELETE FROM client_usage_record
             WHERE created_at_ms < ?
               AND pending = 0
               AND status NOT IN (
                   'RECEIVED',
                   'CHARGE_PENDING',
                   'ATTESTED_WORKER_FORWARDING',
                   'WAITING_USAGE_RECEIPT'
               )",
        )
        .bind(cutoff_ms)
        .execute(&mut **wtx.tx())
        .await
        .map_err(database_error)?
        .rows_affected();
        let evidence_deleted = sqlx::query(
            "DELETE FROM client_request_evidence
             WHERE recorded_at_ms < ?
               AND NOT EXISTS (
                   SELECT 1 FROM client_usage_record u
                   WHERE u.user_id = client_request_evidence.user_id
                     AND u.instance_id = client_request_evidence.instance_id
                     AND u.login_key_id = client_request_evidence.login_key_id
                     AND u.request_id = client_request_evidence.request_id
               )",
        )
        .bind(cutoff_ms)
        .execute(&mut **wtx.tx())
        .await
        .map_err(database_error)?
        .rows_affected();
        let blobs_deleted = if evidence_deleted > 0 {
            sqlx::query(
                "DELETE FROM client_evidence_blob
                 WHERE NOT EXISTS (
                     SELECT 1 FROM client_request_evidence e
                     WHERE e.payload_sha256 = client_evidence_blob.payload_sha256
                 )",
            )
            .execute(&mut **wtx.tx())
            .await
            .map_err(database_error)?
            .rows_affected()
        } else {
            0
        };
        wtx.commit().await?;
        if usage_deleted > 0 {
            self.caches.invalidate_all_usage();
        }
        self.set_maintenance_value(KEY, &now_ms.to_string(), now_ms)
            .await?;
        Ok(diag_deleted + usage_deleted + evidence_deleted + blobs_deleted)
    }

    async fn reclaim_sqlite_space(
        &self,
        compacted_substantial: bool,
        pruned_rows: bool,
    ) -> io::Result<()> {
        let _guard = self.acquire_write_guard().await;
        let mut conn = self.pool.acquire().await.map_err(database_error)?;
        if compacted_substantial {
            sqlx::query("PRAGMA auto_vacuum = INCREMENTAL")
                .execute(&mut *conn)
                .await
                .map_err(database_error)?;
            sqlx::query("VACUUM")
                .execute(&mut *conn)
                .await
                .map_err(database_error)?;
            return Ok(());
        }
        let auto_vacuum: i64 = sqlx::query_scalar("PRAGMA auto_vacuum")
            .fetch_one(&mut *conn)
            .await
            .map_err(database_error)?;
        if auto_vacuum == 0 {
            let page_count: i64 = sqlx::query_scalar("PRAGMA page_count")
                .fetch_one(&mut *conn)
                .await
                .map_err(database_error)?;
            if page_count <= 256 {
                sqlx::query("PRAGMA auto_vacuum = INCREMENTAL")
                    .execute(&mut *conn)
                    .await
                    .map_err(database_error)?;
                sqlx::query("VACUUM")
                    .execute(&mut *conn)
                    .await
                    .map_err(database_error)?;
                return Ok(());
            }
        }
        if pruned_rows {
            sqlx::query("PRAGMA incremental_vacuum(512)")
                .execute(&mut *conn)
                .await
                .map_err(database_error)?;
        }
        Ok(())
    }

    async fn upsert_user_row(
        &self,
        user: ClientUser,
        fingerprint: String,
        now: u64,
    ) -> io::Result<()> {
        let user_id = user.user_id.clone();
        let query = match self.driver {
            ClientStorageDriver::Sqlite => {
                "INSERT INTO client_user(user_id, username, created_at, updated_at)
                 VALUES (?, ?, ?, ?)
                 ON CONFLICT(user_id) DO UPDATE SET
                   username = excluded.username,
                   updated_at = excluded.updated_at"
            }
            ClientStorageDriver::Mysql => {
                "INSERT INTO client_user(user_id, username, created_at, updated_at)
                 VALUES (?, ?, ?, ?)
                 ON DUPLICATE KEY UPDATE
                   username = VALUES(username),
                   updated_at = VALUES(updated_at)"
            }
        };
        let mut transaction = self.begin_write().await?;
        sqlx::query(query)
            .bind(user.user_id)
            .bind(Option::<String>::None)
            .bind(now as i64)
            .bind(now as i64)
            .execute(&mut **transaction.tx())
            .await
            .map_err(database_error)?;
        let existing_owner: Option<String> =
            sqlx::query_scalar("SELECT user_id FROM client_platform_key WHERE api_key_id = ?")
                .bind(&user.api_key_id)
                .fetch_optional(&mut **transaction.tx())
                .await
                .map_err(database_error)?;
        if existing_owner
            .as_ref()
            .is_some_and(|owner| owner != &user_id)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Platform Key owner mismatch",
            ));
        }
        let platform_query = match self.driver {
            ClientStorageDriver::Sqlite => {
                "INSERT INTO client_platform_key(api_key_id,user_id,api_key_name,display_name,client_api_key,api_key_fingerprint,created_at,updated_at) VALUES (?,?,?,?,?,?,?,?) ON CONFLICT(api_key_id) DO UPDATE SET display_name=excluded.display_name,api_key_name=excluded.api_key_name,client_api_key=excluded.client_api_key,api_key_fingerprint=excluded.api_key_fingerprint,updated_at=excluded.updated_at"
            }
            ClientStorageDriver::Mysql => {
                "INSERT INTO client_platform_key(api_key_id,user_id,api_key_name,display_name,client_api_key,api_key_fingerprint,created_at,updated_at) VALUES (?,?,?,?,?,?,?,?) ON DUPLICATE KEY UPDATE display_name=VALUES(display_name),api_key_name=VALUES(api_key_name),client_api_key=VALUES(client_api_key),api_key_fingerprint=VALUES(api_key_fingerprint),updated_at=VALUES(updated_at)"
            }
        };
        sqlx::query(platform_query)
            .bind(user.api_key_id)
            .bind(&user_id)
            .bind(user.api_key_name)
            .bind(user.username)
            .bind(user.client_api_key)
            .bind(fingerprint)
            .bind(now as i64)
            .bind(now as i64)
            .execute(&mut **transaction.tx())
            .await
            .map_err(database_error)?;
        transaction.commit().await?;
        self.caches.invalidate_credentials();
        Ok(())
    }

    async fn decode_optional_user(&self, row: Option<AnyRow>) -> io::Result<Option<ClientUser>> {
        row.map(|row| decode_user(row, self.driver)).transpose()
    }
}

impl crate::ports::agent_rules::ClientAgentRuleCache for ClientUserDatabase {
    fn load_agent_rules(&self, relay_url: &str) -> UserClientResult<Option<String>> {
        let database = self.clone();
        let url = relay_url.to_string();
        self.execute(async move {
            let row =
                sqlx::query("SELECT envelope_json FROM client_agent_rule_cache WHERE relay_url=?")
                    .bind(url)
                    .fetch_optional(&database.pool)
                    .await
                    .map_err(database_error)?;
            row.map(|row| row_text(&row, "envelope_json", database.driver))
                .transpose()
        })
    }
    fn save_agent_rules(&self, relay_url: &str, envelope: &str, now: u64) -> UserClientResult<()> {
        let database = self.clone();
        let url = relay_url.to_string();
        let value = envelope.to_string();
        self.execute(async move {
            let _guard = database.acquire_write_guard().await;
            let statement = match database.driver {
                ClientStorageDriver::Sqlite => "INSERT INTO client_agent_rule_cache(relay_url,envelope_json,updated_at) VALUES(?,?,?) ON CONFLICT(relay_url) DO UPDATE SET envelope_json=excluded.envelope_json,updated_at=excluded.updated_at",
                ClientStorageDriver::Mysql => "INSERT INTO client_agent_rule_cache(relay_url,envelope_json,updated_at) VALUES(?,?,?) ON DUPLICATE KEY UPDATE envelope_json=VALUES(envelope_json),updated_at=VALUES(updated_at)",
            };
            sqlx::query(statement).bind(url).bind(value).bind(now as i64).execute(&database.pool).await.map_err(database_error)?;
            Ok(())
        })
    }
}

impl crate::ports::public_protocol::ClientPublicProtocolCache for ClientUserDatabase {
    fn load_public_protocol(&self, relay: &str) -> UserClientResult<Option<String>> {
        let database = self.clone();
        let relay = relay.to_string();
        self.execute(async move {
            let row = sqlx::query(
                "SELECT envelope_json FROM client_public_protocol_cache WHERE relay_url=?",
            )
            .bind(relay)
            .fetch_optional(&database.pool)
            .await
            .map_err(database_error)?;
            row.map(|row| row_text(&row, "envelope_json", database.driver))
                .transpose()
        })
    }
    fn save_public_protocol(&self, relay: &str, envelope: &str, now: u64) -> UserClientResult<()> {
        let database = self.clone();
        let relay = relay.to_string();
        let envelope = envelope.to_string();
        self.execute(async move {
            let _guard = database.acquire_write_guard().await;
            let query = match database.driver {
                ClientStorageDriver::Sqlite => "INSERT INTO client_public_protocol_cache(relay_url,envelope_json,updated_at) VALUES(?,?,?) ON CONFLICT(relay_url) DO UPDATE SET envelope_json=excluded.envelope_json,updated_at=excluded.updated_at",
                ClientStorageDriver::Mysql => "INSERT INTO client_public_protocol_cache(relay_url,envelope_json,updated_at) VALUES(?,?,?) ON DUPLICATE KEY UPDATE envelope_json=VALUES(envelope_json),updated_at=VALUES(updated_at)",
            };
            sqlx::query(query).bind(relay).bind(envelope).bind(now as i64).execute(&database.pool).await.map_err(database_error)?;
            Ok(())
        })
    }
}

impl ClientUserRepository for ClientUserDatabase {
    fn upsert_user(
        &self,
        user: &ClientUser,
        api_key_fingerprint: &str,
        now: u64,
    ) -> UserClientResult<()> {
        let database = self.clone();
        let user = user.clone();
        let fingerprint = api_key_fingerprint.to_string();
        self.execute(async move { database.upsert_user_row(user, fingerprint, now).await })
    }

    fn ensure_org_gateway_user(
        &self,
        user_id: &str,
        username: Option<&str>,
        now: u64,
    ) -> UserClientResult<()> {
        let database = self.clone();
        let user_id = user_id.trim().to_string();
        let username = username.map(str::to_string);
        self.execute(async move {
            let query = match database.driver {
                ClientStorageDriver::Sqlite => {
                    "INSERT INTO client_user(user_id, username, created_at, updated_at)
                     VALUES (?, ?, ?, ?)
                     ON CONFLICT(user_id) DO UPDATE SET
                       username = COALESCE(excluded.username, client_user.username),
                       updated_at = excluded.updated_at"
                }
                ClientStorageDriver::Mysql => {
                    "INSERT INTO client_user(user_id, username, created_at, updated_at)
                     VALUES (?, ?, ?, ?)
                     ON DUPLICATE KEY UPDATE
                       username = COALESCE(VALUES(username), username),
                       updated_at = VALUES(updated_at)"
                }
            };
            let mut transaction = database.begin_write().await?;
            sqlx::query(query)
                .bind(user_id)
                .bind(username)
                .bind(now as i64)
                .bind(now as i64)
                .execute(&mut **transaction.tx())
                .await
                .map_err(database_error)?;
            transaction.commit().await
        })
    }

    fn insert_session(&self, session: &ClientWebSession) -> UserClientResult<()> {
        let database = self.clone();
        let session = session.clone();
        self.execute(async move {
            let _guard = database.acquire_write_guard().await;
            sqlx::query(
                "INSERT INTO client_web_session(
                   session_token_hash, user_id, api_key_id, created_at, last_seen_at
                 ) VALUES (?, ?, ?, ?, ?)",
            )
            .bind(&session.session_token_hash)
            .bind(&session.user_id)
            .bind(&session.api_key_id)
            .bind(session.created_at as i64)
            .bind(session.last_seen_at as i64)
            .execute(&database.pool)
            .await
            .map_err(database_error)?;
            database
                .caches
                .session_last_touched
                .write()
                .unwrap_or_else(|error| error.into_inner())
                .insert(
                    session.session_token_hash,
                    (session.user_id, session.last_seen_at),
                );
            Ok(())
        })
    }

    fn user_for_session(&self, session_token_hash: &str) -> UserClientResult<Option<ClientUser>> {
        let database = self.clone();
        let token_hash = session_token_hash.to_string();
        self.execute(async move {
            let row = sqlx::query(
                "SELECT u.user_id, p.display_name AS username, p.api_key_id, p.api_key_name,
                        CAST(p.client_api_key AS CHAR) AS client_api_key,
                        p.openai_speed_mode, p.anthropic_speed_mode,
                        s.last_seen_at
                 FROM client_web_session s
                 JOIN client_user u ON u.user_id = s.user_id
                 JOIN client_platform_key p ON p.user_id = s.user_id AND p.api_key_id = s.api_key_id
                 WHERE s.session_token_hash = ?",
            )
            .bind(&token_hash)
            .fetch_optional(&database.pool)
            .await
            .map_err(database_error)?;
            let Some(row) = row else {
                return Ok(None);
            };
            let last_seen_at = row_i64(&row, "last_seen_at")? as u64;
            let user = decode_user(row, database.driver)?;
            let mut touched = database
                .caches
                .session_last_touched
                .write()
                .unwrap_or_else(|error| error.into_inner());
            touched
                .entry(token_hash)
                .and_modify(|(owner, seen)| {
                    *owner = user.user_id.clone();
                    if last_seen_at > *seen {
                        *seen = last_seen_at;
                    }
                })
                .or_insert_with(|| (user.user_id.clone(), last_seen_at));
            Ok(Some(user))
        })
    }

    fn touch_session(&self, session_token_hash: &str, now: u64) -> UserClientResult<bool> {
        {
            let touched = self
                .caches
                .session_last_touched
                .read()
                .unwrap_or_else(|error| error.into_inner());
            if let Some((_, last_seen)) = touched.get(session_token_hash)
                && now >= *last_seen
                && now.saturating_sub(*last_seen) < SESSION_TOUCH_INTERVAL_SECS
            {
                return Ok(true);
            }
        }
        let database = self.clone();
        let token_hash = session_token_hash.to_string();
        self.execute(async move {
            let _guard = database.acquire_write_guard().await;
            let result = sqlx::query(
                "UPDATE client_web_session SET last_seen_at = ?
                 WHERE session_token_hash = ?",
            )
            .bind(now as i64)
            .bind(&token_hash)
            .execute(&database.pool)
            .await
            .map_err(database_error)?;
            let updated = result.rows_affected() == 1;
            let mut touched = database
                .caches
                .session_last_touched
                .write()
                .unwrap_or_else(|error| error.into_inner());
            if updated {
                if let Some((_, seen)) = touched.get_mut(&token_hash) {
                    *seen = now;
                }
            } else {
                touched.remove(&token_hash);
            }
            Ok(updated)
        })
    }

    fn delete_session(&self, session_token_hash: &str) -> UserClientResult<()> {
        let database = self.clone();
        let token_hash = session_token_hash.to_string();
        self.execute(async move {
            let _guard = database.acquire_write_guard().await;
            sqlx::query("DELETE FROM client_web_session WHERE session_token_hash = ?")
                .bind(&token_hash)
                .execute(&database.pool)
                .await
                .map_err(database_error)?;
            database
                .caches
                .session_last_touched
                .write()
                .unwrap_or_else(|error| error.into_inner())
                .remove(&token_hash);
            Ok(())
        })
    }

    fn clear_user_data(&self, user_id: &str) -> UserClientResult<bool> {
        let database = self.clone();
        let user_id = user_id.trim().to_string();
        self.execute(async move {
            let mut wtx = database.begin_write().await?;
            let result = sqlx::query("DELETE FROM client_user WHERE user_id = ?")
                .bind(&user_id)
                .execute(&mut **wtx.tx())
                .await
                .map_err(database_error)?;
            if result.rows_affected() == 1 {
                sqlx::query(
                    "DELETE FROM client_evidence_blob
                     WHERE NOT EXISTS (
                         SELECT 1 FROM client_request_evidence e
                         WHERE e.payload_sha256 = client_evidence_blob.payload_sha256
                     )",
                )
                .execute(&mut **wtx.tx())
                .await
                .map_err(database_error)?;
            }
            wtx.commit().await?;
            database.caches.invalidate_user(&user_id);
            Ok(result.rows_affected() == 1)
        })
    }

    fn resolve_credential(&self, credential: &str) -> UserClientResult<Option<ClientUser>> {
        let credential = credential.trim().to_owned();
        let fingerprint = sha256_hex(&credential);
        if let Some(cached) = self
            .caches
            .credentials
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .get(&fingerprint)
            .cloned()
        {
            return Ok(Some(cached));
        }
        let database = self.clone();
        self.execute(async move {
            let row = sqlx::query(
                "SELECT u.user_id, p.display_name AS username, p.api_key_id, p.api_key_name,
                        CAST(p.client_api_key AS CHAR) AS client_api_key,
                        p.openai_speed_mode, p.anthropic_speed_mode
                 FROM client_platform_key p JOIN client_user u ON u.user_id=p.user_id
                 WHERE p.api_key_fingerprint = ? OR p.gateway_credential = ?",
            )
            .bind(&fingerprint)
            .bind(credential)
            .fetch_optional(&database.pool)
            .await
            .map_err(database_error)?;
            let resolved = database.decode_optional_user(row).await?;
            if let Some(user) = resolved.as_ref() {
                let mut cache = database
                    .caches
                    .credentials
                    .write()
                    .unwrap_or_else(|error| error.into_inner());
                if cache.len() >= 128 {
                    cache.clear();
                }
                cache.insert(fingerprint, user.clone());
            }
            Ok(resolved)
        })
    }

    fn gateway_credential(
        &self,
        user_id: &str,
        api_key_id: &str,
        generated: &str,
    ) -> UserClientResult<String> {
        let database = self.clone();
        let (user_id, api_key_id, generated) = (
            user_id.to_owned(),
            api_key_id.to_owned(),
            generated.to_owned(),
        );
        self.execute(async move {
            let mut wtx = database.begin_write().await?;
            sqlx::query("UPDATE client_platform_key SET gateway_credential = ? WHERE user_id = ? AND api_key_id = ? AND gateway_credential IS NULL")
                .bind(generated).bind(&user_id).bind(&api_key_id)
                .execute(&mut **wtx.tx()).await.map_err(database_error)?;
            let credential: String = sqlx::query_scalar("SELECT gateway_credential FROM client_platform_key WHERE user_id = ? AND api_key_id = ?")
                .bind(user_id).bind(api_key_id).fetch_one(&mut **wtx.tx()).await.map_err(database_error)?;
            wtx.commit().await?;
            database.caches.invalidate_credentials();
            Ok(credential)
        })
    }

    fn set_speed_modes(
        &self,
        user_id: &str,
        api_key_id: &str,
        modes: &crate::domain::user::ModelSpeedModes,
    ) -> UserClientResult<()> {
        let database = self.clone();
        let user_id = user_id.to_owned();
        let api_key_id = api_key_id.to_owned();
        let modes = modes.clone();
        self.execute(async move {
            let _guard = database.acquire_write_guard().await;
            sqlx::query(
                "UPDATE client_platform_key SET openai_speed_mode = ?, anthropic_speed_mode = ? WHERE user_id = ? AND api_key_id = ?",
            )
            .bind(modes.openai)
            .bind(modes.anthropic)
            .bind(user_id)
            .bind(api_key_id)
            .execute(&database.pool)
            .await
            .map_err(database_error)?;
            database.caches.invalidate_credentials();
            Ok(())
        })
    }

    fn browser_keys(&self, session_hash: &str) -> UserClientResult<Vec<ClientUser>> {
        let database = self.clone();
        let session_hash = session_hash.to_owned();
        self.execute(async move {
            let rows = sqlx::query(
                "SELECT p.user_id, p.display_name AS username, p.api_key_id, p.api_key_name,
                        CAST(p.client_api_key AS CHAR) AS client_api_key,
                        p.openai_speed_mode, p.anthropic_speed_mode
                 FROM client_platform_key p
                 JOIN client_web_session s ON s.session_token_hash = ?
                 WHERE p.api_key_id = s.api_key_id OR EXISTS (
                   SELECT 1 FROM client_session_key k
                   WHERE k.session_token_hash = s.session_token_hash AND k.api_key_id = p.api_key_id
                 )
                 ORDER BY p.updated_at DESC, p.api_key_id",
            )
            .bind(session_hash)
            .fetch_all(&database.pool)
            .await
            .map_err(database_error)?;
            rows.into_iter().map(|row| decode_user(row, database.driver)).collect()
        })
    }

    fn rotate_session(&self, previous: &str, next: &str, desktop: bool) -> UserClientResult<()> {
        let database = self.clone();
        let (previous, next) = (previous.to_owned(), next.to_owned());
        self.execute(async move {
            let mut wtx = database.begin_write().await?;
            if !desktop {
                // The new session already names the active key. Move only the other grants.
                sqlx::query(
                    "INSERT INTO client_session_key (session_token_hash, api_key_id)
                     SELECT ?, saved.api_key_id FROM (
                         SELECT api_key_id FROM client_web_session WHERE session_token_hash = ?
                         UNION SELECT api_key_id FROM client_session_key WHERE session_token_hash = ?
                     ) saved
                     JOIN client_web_session current_session ON current_session.session_token_hash = ?
                     WHERE saved.api_key_id <> current_session.api_key_id",
                )
                .bind(&next).bind(&previous).bind(&previous).bind(&next)
                .execute(&mut **wtx.tx()).await.map_err(database_error)?;
            }
            sqlx::query("DELETE FROM client_web_session WHERE session_token_hash = ?")
                .bind(&previous).execute(&mut **wtx.tx()).await.map_err(database_error)?;
            wtx.commit().await?;
            database.caches.session_last_touched.write().unwrap_or_else(|e| e.into_inner()).remove(&previous);
            Ok(())
        })
    }

    fn forget_key(&self, session: &str, user_id: &str, key_id: &str, desktop: bool) -> UserClientResult<bool> {
        let database = self.clone();
        let (session, user, key) = (session.to_owned(), user_id.to_owned(), key_id.to_owned());
        self.execute(async move {
            let mut wtx = database.begin_write().await?;
            let removed = if desktop {
                sqlx::query("DELETE FROM client_web_session WHERE user_id = ? AND api_key_id = ?")
                    .bind(&user).bind(&key).execute(&mut **wtx.tx()).await.map_err(database_error)?;
                sqlx::query("DELETE FROM client_platform_key WHERE user_id = ? AND api_key_id = ?")
                    .bind(&user).bind(&key).execute(&mut **wtx.tx()).await.map_err(database_error)?
            } else {
                sqlx::query("DELETE FROM client_session_key WHERE session_token_hash = ? AND api_key_id = ?")
                    .bind(session).bind(&key).execute(&mut **wtx.tx()).await.map_err(database_error)?
            };
            wtx.commit().await?;
            if desktop {
                database.caches.invalidate_user(&user);
            }
            Ok(removed.rows_affected() == 1)
        })
    }

    fn stored_users(&self) -> UserClientResult<Vec<ClientUser>> {
        let database = self.clone();
        self.execute(async move {
            let rows = sqlx::query(
                "SELECT u.user_id,p.display_name AS username,p.api_key_id,p.api_key_name,
                        CAST(p.client_api_key AS CHAR) AS client_api_key,
                        p.openai_speed_mode, p.anthropic_speed_mode
                 FROM client_platform_key p JOIN client_user u ON u.user_id=p.user_id
                 ORDER BY p.updated_at DESC,p.api_key_id",
            )
            .fetch_all(&database.pool)
            .await
            .map_err(database_error)?;
            rows.into_iter()
                .map(|row| decode_user(row, database.driver))
                .collect()
        })
    }

    fn user_by_id(&self, user_id: &str, api_key_id: &str) -> UserClientResult<Option<ClientUser>> {
        let database = self.clone();
        let user_id = user_id.to_string();
        let api_key_id = api_key_id.to_string();
        self.execute(async move {
            let row = sqlx::query(
                "SELECT u.user_id,p.display_name AS username,p.api_key_id,p.api_key_name,
                        CAST(p.client_api_key AS CHAR) AS client_api_key,
                        p.openai_speed_mode, p.anthropic_speed_mode
                 FROM client_platform_key p JOIN client_user u ON u.user_id=p.user_id
                 WHERE p.user_id = ? AND p.api_key_id = ?",
            )
            .bind(user_id)
            .bind(api_key_id)
            .fetch_optional(&database.pool)
            .await
            .map_err(database_error)?;
            database.decode_optional_user(row).await
        })
    }
}

impl ClientTeeTrustPolicyStore for ClientUserDatabase {
    fn load_policy(&self, user_id: &str) -> UserClientResult<ClientTrustPolicyBundle> {
        if let Some(cached) = self
            .caches
            .trust_policies
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .get(user_id)
            .cloned()
        {
            return Ok(cached);
        }
        let database = self.clone();
        let user_id = user_id.to_string();
        self.execute(async move {
            let row = sqlx::query(
                "SELECT CAST(policy_json AS CHAR) AS policy_json
                 FROM client_tee_trust_policy WHERE user_id = ?",
            )
            .bind(&user_id)
            .fetch_optional(&database.pool)
            .await
            .map_err(database_error)?;
            let policy = match row {
                None => ClientTrustPolicyBundle::default(),
                Some(row) => {
                    let policy_json = row_text(&row, "policy_json", database.driver)?;
                    serde_json::from_str::<ClientTrustPolicyBundle>(&policy_json)
                        .map(ClientTrustPolicyBundle::normalized)
                        .map_err(invalid_database_json)?
                }
            };
            database
                .caches
                .trust_policies
                .write()
                .unwrap_or_else(|error| error.into_inner())
                .insert(user_id, policy.clone());
            Ok(policy)
        })
    }

    fn save_policy(&self, user_id: &str, policy: &ClientTrustPolicyBundle) -> UserClientResult<()> {
        let database = self.clone();
        let user_id = user_id.to_string();
        let normalized = policy.clone().normalized();
        let policy_json = serde_json::to_string(&normalized).map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::TrustPolicySerializationFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
        let now = unix_now();
        self.execute(async move {
            let _guard = database.acquire_write_guard().await;
            let query = match database.driver {
                ClientStorageDriver::Sqlite => {
                    "INSERT INTO client_tee_trust_policy(user_id, policy_json, updated_at)
                     VALUES (?, ?, ?)
                     ON CONFLICT(user_id) DO UPDATE SET
                       policy_json = excluded.policy_json,
                       updated_at = excluded.updated_at"
                }
                ClientStorageDriver::Mysql => {
                    "INSERT INTO client_tee_trust_policy(user_id, policy_json, updated_at)
                     VALUES (?, ?, ?)
                     ON DUPLICATE KEY UPDATE
                       policy_json = VALUES(policy_json),
                       updated_at = VALUES(updated_at)"
                }
            };
            sqlx::query(query)
                .bind(&user_id)
                .bind(policy_json)
                .bind(now as i64)
                .execute(&database.pool)
                .await
                .map_err(database_error)?;
            database
                .caches
                .trust_policies
                .write()
                .unwrap_or_else(|error| error.into_inner())
                .insert(user_id, normalized);
            Ok(())
        })
    }
}

pub(super) async fn insert_request_record_in_tx(
    tx: &mut Transaction<'_, Any>,
    scope: &UsageScope,
    record: &ClientRequestRecord,
) -> io::Result<()> {
    sqlx::query(
        "INSERT INTO client_request_record(
           user_id, login_key_id, request_id, started_at_ms, completed_at_ms, duration_ms,
           method, path, protocol, provider, model, local_key_id, local_key_label,
           status, http_status, error_code, biz_code, message, diagnostic,
           remote_error_json, public_http_status, public_message
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&scope.user_id)
    .bind(&scope.login_key_id)
    .bind(&record.request_id)
    .bind(record.started_at_ms as i64)
    .bind(record.completed_at_ms.map(|value| value as i64))
    .bind(record.duration_ms.map(|value| value as i64))
    .bind(&record.method)
    .bind(&record.path)
    .bind(&record.protocol)
    .bind(&record.provider)
    .bind(&record.model)
    .bind(&record.local_key_id)
    .bind(&record.local_key_label)
    .bind(record.status.as_str())
    .bind(record.http_status.map(i64::from))
    .bind(&record.error_code)
    .bind(record.biz_code.map(i64::from))
    .bind(&record.message)
    .bind(&record.diagnostic)
    .bind(
        record
            .remote_error
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(invalid_database_json)?,
    )
    .bind(record.public_http_status.map(i64::from))
    .bind(&record.public_message)
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    Ok(())
}

pub(super) async fn replace_request_record_in_tx(
    tx: &mut Transaction<'_, Any>,
    scope: &UsageScope,
    record: &ClientRequestRecord,
) -> io::Result<bool> {
    let result = sqlx::query(
        "UPDATE client_request_record SET
           provider = ?, model = ?,
           completed_at_ms = ?, duration_ms = ?, status = ?, http_status = ?,
           error_code = ?, biz_code = ?, message = ?, diagnostic = ?,
           remote_error_json = ?, public_http_status = ?, public_message = ?
         WHERE user_id = ? AND login_key_id = ? AND request_id = ?",
    )
    .bind(&record.provider)
    .bind(&record.model)
    .bind(record.completed_at_ms.map(|value| value as i64))
    .bind(record.duration_ms.map(|value| value as i64))
    .bind(record.status.as_str())
    .bind(record.http_status.map(i64::from))
    .bind(&record.error_code)
    .bind(record.biz_code.map(i64::from))
    .bind(&record.message)
    .bind(&record.diagnostic)
    .bind(
        record
            .remote_error
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(invalid_database_json)?,
    )
    .bind(record.public_http_status.map(i64::from))
    .bind(&record.public_message)
    .bind(&scope.user_id)
    .bind(&scope.login_key_id)
    .bind(&record.request_id)
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    Ok(result.rows_affected() == 1)
}

impl ClientRequestRecordRepository for ClientUserDatabase {
    fn replace(&self, scope: &UsageScope, record: &ClientRequestRecord) -> UserClientResult<bool> {
        let database = self.clone();
        let scope = scope.clone();
        let record = record.clone();
        self.execute(async move {
            let mut wtx = database.begin_write().await?;
            let updated = replace_request_record_in_tx(wtx.tx(), &scope, &record).await?;
            wtx.commit().await?;
            Ok(updated)
        })
    }

    fn query(
        &self,
        scope: &UsageScope,
        query: &ClientDiagnosticQuery,
    ) -> UserClientResult<ClientDiagnosticPage> {
        request_diagnostic::query(self, scope, query)
    }

    fn get(
        &self,
        scope: &UsageScope,
        request_id: &str,
    ) -> UserClientResult<Option<ClientRequestRecord>> {
        request_diagnostic::get(self, scope, request_id)
    }

    fn options(&self, scope: &UsageScope) -> UserClientResult<ClientDiagnosticOptions> {
        request_diagnostic::options(self, scope)
    }
}

fn decode_user(row: AnyRow, driver: ClientStorageDriver) -> io::Result<ClientUser> {
    decode_user_from_ref(&row, driver)
}

fn decode_user_from_ref(row: &AnyRow, driver: ClientStorageDriver) -> io::Result<ClientUser> {
    Ok(ClientUser {
        user_id: row.try_get("user_id").map_err(database_error)?,
        api_key_id: row.try_get("api_key_id").map_err(database_error)?,
        username: row.try_get("username").map_err(database_error)?,
        api_key_name: row.try_get("api_key_name").map_err(database_error)?,
        client_api_key: row_text(row, "client_api_key", driver)?,
        speed_modes: crate::domain::user::ModelSpeedModes {
            openai: row.try_get("openai_speed_mode").map_err(database_error)?,
            anthropic: row
                .try_get("anthropic_speed_mode")
                .map_err(database_error)?,
        },
    })
}

fn decode_request_record(
    row: AnyRow,
    driver: ClientStorageDriver,
) -> io::Result<ClientRequestRecord> {
    let status: String = row.try_get("status").map_err(database_error)?;
    let status = ClientRequestStatus::from_database(&status).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid client request status: {status}"),
        )
    })?;
    let remote_error = optional_row_text(&row, "remote_error_json", driver)?
        .map(|value| serde_json::from_str(&value))
        .transpose()
        .map_err(invalid_database_json)?;
    let completed_at_ms: Option<i64> = row.try_get("completed_at_ms").map_err(database_error)?;
    let duration_ms: Option<i64> = row.try_get("duration_ms").map_err(database_error)?;
    let http_status: Option<i64> = row.try_get("http_status").map_err(database_error)?;
    let biz_code: Option<i64> = row.try_get("biz_code").map_err(database_error)?;
    Ok(ClientRequestRecord {
        request_id: row.try_get("request_id").map_err(database_error)?,
        started_at_ms: row_i64(&row, "started_at_ms")? as u64,
        completed_at_ms: completed_at_ms.map(|value| value as u64),
        duration_ms: duration_ms.map(|value| value as u64),
        method: row.try_get("method").map_err(database_error)?,
        path: row.try_get("path").map_err(database_error)?,
        protocol: row.try_get("protocol").map_err(database_error)?,
        provider: row.try_get("provider").map_err(database_error)?,
        model: row.try_get("model").map_err(database_error)?,
        local_key_id: row.try_get("local_key_id").map_err(database_error)?,
        local_key_label: row.try_get("local_key_label").map_err(database_error)?,
        status,
        http_status: http_status.map(|value| value as u16),
        public_http_status: row
            .try_get::<Option<i64>, _>("public_http_status")
            .map_err(database_error)?
            .map(|value| value as u16),
        public_message: optional_row_text(&row, "public_message", driver)?,
        error_code: row.try_get("error_code").map_err(database_error)?,
        biz_code: biz_code.map(|value| value as i32),
        message: optional_row_text(&row, "message", driver)?,
        diagnostic: optional_row_text(&row, "diagnostic", driver)?,
        remote_error,
    })
}

fn row_text(row: &AnyRow, column: &str, driver: ClientStorageDriver) -> io::Result<String> {
    match driver {
        ClientStorageDriver::Sqlite => row.try_get(column).map_err(database_error),
        ClientStorageDriver::Mysql => {
            let bytes: Vec<u8> = row.try_get(column).map_err(database_error)?;
            String::from_utf8(bytes)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        }
    }
}

fn optional_row_text(
    row: &AnyRow,
    column: &str,
    driver: ClientStorageDriver,
) -> io::Result<Option<String>> {
    match driver {
        ClientStorageDriver::Sqlite => row.try_get(column).map_err(database_error),
        ClientStorageDriver::Mysql => {
            let bytes: Option<Vec<u8>> = row.try_get(column).map_err(database_error)?;
            bytes
                .map(|value| {
                    String::from_utf8(value)
                        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
                })
                .transpose()
        }
    }
}

fn row_i64(row: &AnyRow, column: &str) -> io::Result<i64> {
    row.try_get(column).map_err(database_error)
}

fn invalid_database_json(error: serde_json::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

async fn ensure_mysql_database_exists(database_url: &str) -> io::Result<()> {
    let exists = MySql::database_exists(database_url)
        .await
        .map_err(database_error)?;
    if !exists {
        MySql::create_database(database_url)
            .await
            .map_err(database_error)?;
    }
    Ok(())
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

fn database_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("user-client-db")
            .enable_all()
            .build()
            .expect("User Client database runtime must initialize")
    })
}

fn execute_on_database_runtime<T, F>(future: F) -> io::Result<T>
where
    T: Send + 'static,
    F: Future<Output = io::Result<T>> + Send + 'static,
{
    let (sender, receiver) = mpsc::sync_channel(1);
    drop(database_runtime().spawn(async move {
        let _ = sender.send(future.await);
    }));
    receiver.recv().map_err(|_| {
        io::Error::other("User Client database runtime stopped before completing the operation")
    })?
}

fn database_error(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::other(error)
}

fn database_initialization_error(error: io::Error) -> UserClientError {
    UserClientError::new(
        UserClientApiStatus::UserDatabaseInitializationFailed,
        error.to_string(),
    )
    .with_source(error)
}

fn database_operation_error(error: io::Error) -> UserClientError {
    UserClientError::new(
        UserClientApiStatus::UserDatabaseOperationFailed,
        error.to_string(),
    )
    .with_source(error)
}

fn strip_signed_execution_json(raw: &str) -> (String, bool) {
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return (raw.to_string(), false);
    };
    let Some(map) = value.as_object_mut() else {
        return (raw.to_string(), false);
    };
    if map.remove("signedExecution").is_none() {
        return (raw.to_string(), false);
    }
    map.insert("hasUsageReceipt".into(), serde_json::Value::Bool(true));
    (value.to_string(), true)
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn unix_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
