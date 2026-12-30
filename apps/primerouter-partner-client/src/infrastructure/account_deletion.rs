use sqlx::Row;

use crate::domain::account_deletion::{
    PartnerAccountDeletionCommand, PartnerAccountDeletionFact, PartnerAccountDeletionResult,
};
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::partner_context::PartnerClientContext;
use crate::infrastructure::database::PartnerDatabase;
use crate::ports::account_deletion::PartnerAccountDeletionHandler;

impl PartnerAccountDeletionHandler for PartnerDatabase {
    fn delete_exact(
        &self,
        config: &PartnerClientContext,
        command: &PartnerAccountDeletionCommand,
    ) -> PartnerClientResult<PartnerAccountDeletionResult> {
        let facts = crate::infrastructure::partner_llm_account::query_account_deletions(
            config,
            &[command.credential_registration_id.clone()],
        )?;
        let fact = facts
            .into_iter()
            .find(|fact| {
                fact.operation_id == command.operation_id
                    && fact.credential_registration_id == command.credential_registration_id
                    && fact.runtime_config_revision == command.runtime_config_revision
                    && fact.runtime_config_revision_id == command.runtime_config_revision_id
            })
            .ok_or_else(|| {
                PartnerClientError::new(
                    PartnerClientApiStatus::RemoteAccountNotFound,
                    "Relay has no matching account deletion fact",
                )
            })?;
        apply_deletion_fact(self, config, &fact)
    }
}

pub(crate) fn apply_deletion_facts(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    facts: &[PartnerAccountDeletionFact],
) -> PartnerClientResult<()> {
    for fact in facts {
        // A stale local version is retained as local-only; the deleted registration still ends.
        apply_deletion_fact(database, config, fact)?;
    }
    Ok(())
}

fn apply_deletion_fact(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    fact: &PartnerAccountDeletionFact,
) -> PartnerClientResult<PartnerAccountDeletionResult> {
    let _guard = database.local_login_serial.lock().map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::AccountDeletionStoreFailed,
            error.to_string(),
        )
    })?;
    let owned_database = database.clone();
    let user_id = config.user_id.clone();
    let fact = fact.clone();
    database
        .execute_blocking(async move { delete_exact(owned_database, user_id, fact).await })
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::AccountDeletionStoreFailed,
                error.to_string(),
            )
            .with_source(error)
        })
}

/// Called within the existing inventory recovery flow, only for missing local registrations.
pub(crate) fn reconcile_remote_account_deletions(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    inventory: &crate::domain::partner_llm_account::PartnerAccountInventory,
) -> PartnerClientResult<()> {
    use crate::ports::account::LocalOAuthAccountRepositoryFactory;
    let local: Vec<_> = database
        .load(config)?
        .views()?
        .into_iter()
        .filter(|account| {
            inventory.moderation_allowed
                || account.account_purpose != primerouter_core::account::AccountPurpose::Moderation
        })
        .collect();
    let missing = crate::domain::lifecycle::missing_registration_ids(&local, &inventory.accounts);
    let facts =
        crate::infrastructure::partner_llm_account::query_account_deletions(config, &missing)?;
    apply_deletion_facts(database, config, &facts)
}

async fn delete_exact(
    database: PartnerDatabase,
    user_id: String,
    command: PartnerAccountDeletionFact,
) -> std::io::Result<PartnerAccountDeletionResult> {
    let mut transaction = database.begin_write().await?;
    let tombstone = sqlx::query(
        "SELECT runtime_config_revision, runtime_config_revision_id
         FROM partner_account_deletion_tombstone
         WHERE user_id = ? AND credential_registration_id = ?",
    )
    .bind(&user_id)
    .bind(&command.credential_registration_id)
    .fetch_optional(&mut *transaction)
    .await
    .map_err(database_error)?;
    if let Some(row) = tombstone {
        let revision: i64 = row
            .try_get("runtime_config_revision")
            .map_err(database_error)?;
        let revision_id: String = row
            .try_get("runtime_config_revision_id")
            .map_err(database_error)?;
        transaction.commit().await.map_err(database_error)?;
        return Ok(
            if revision == to_i64(command.runtime_config_revision)?
                && revision_id == command.runtime_config_revision_id
            {
                PartnerAccountDeletionResult::Completed
            } else {
                stale_revision()
            },
        );
    }

    let lock = if database.driver() == crate::application::config::PartnerStorageDriver::Mysql {
        " FOR UPDATE"
    } else {
        ""
    };
    let account_query = format!(
        "SELECT r.local_account_id, a.account_key, c.runtime_config_revision, c.runtime_config_revision_id, c.token_revision
         FROM relay_credential_registration r
         JOIN local_account a ON a.user_id=r.user_id AND a.local_account_id=r.local_account_id
         JOIN local_account_credential c
           ON c.user_id = r.user_id AND c.local_account_id = r.local_account_id
         WHERE r.user_id = ? AND r.credential_registration_id = ?{lock}"
    );
    let account = sqlx::query(&account_query)
        .bind(&user_id)
        .bind(&command.credential_registration_id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(database_error)?;
    let Some(row) = account else {
        insert_tombstone(&mut transaction, &user_id, &command).await?;
        transaction.commit().await.map_err(database_error)?;
        return Ok(PartnerAccountDeletionResult::Completed);
    };
    let local_account_id: String = row.try_get("local_account_id").map_err(database_error)?;
    let revision: i64 = row
        .try_get("runtime_config_revision")
        .map_err(database_error)?;
    let revision_id: String = row
        .try_get("runtime_config_revision_id")
        .map_err(database_error)?;
    let token_revision: i64 = row.try_get("token_revision").map_err(database_error)?;
    let exact = revision == to_i64(command.runtime_config_revision)?
        && revision_id == command.runtime_config_revision_id
        && token_revision == to_i64(command.token_revision)?;

    let account_key: String = row.try_get("account_key").map_err(database_error)?;
    pause_local_login(
        &mut transaction,
        database.driver(),
        &user_id,
        &account_key,
        &command.credential_registration_id,
        exact,
    )
    .await?;
    insert_tombstone(&mut transaction, &user_id, &command).await?;
    sqlx::query(
        "DELETE FROM relay_credential_registration
         WHERE user_id = ? AND credential_registration_id = ?",
    )
    .bind(&user_id)
    .bind(&command.credential_registration_id)
    .execute(&mut *transaction)
    .await
    .map_err(database_error)?;
    sqlx::query(
        "DELETE FROM account_configuration_intent WHERE user_id=? AND credential_registration_id=?",
    )
    .bind(&user_id)
    .bind(&command.credential_registration_id)
    .execute(&mut *transaction)
    .await
    .map_err(database_error)?;
    if !exact {
        // Keep newer credentials, but end all automatic work for this deleted registration.
        sqlx::query("UPDATE local_account SET desired_intent='LOCAL_ONLY' WHERE user_id=? AND local_account_id=?")
            .bind(&user_id).bind(&local_account_id)
            .execute(&mut *transaction).await.map_err(database_error)?;
        sqlx::query("UPDATE local_account_credential SET runtime_config_revision=1,runtime_config_revision_id=?,revision_action='register' WHERE user_id=? AND local_account_id=?")
            .bind(uuid::Uuid::now_v7().to_string()).bind(&user_id).bind(&local_account_id)
            .execute(&mut *transaction).await.map_err(database_error)?;
        transaction.commit().await.map_err(database_error)?;
        return Ok(stale_revision());
    }
    let deleted =
        sqlx::query("DELETE FROM local_account WHERE user_id = ? AND local_account_id = ?")
            .bind(&user_id)
            .bind(&local_account_id)
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?
            .rows_affected();
    if deleted != 1 {
        return Err(std::io::Error::other(
            "exact account deletion lost its local account fence",
        ));
    }
    transaction.commit().await.map_err(database_error)?;
    Ok(PartnerAccountDeletionResult::Completed)
}

async fn pause_local_login(
    transaction: &mut sqlx::Transaction<'_, sqlx::Any>,
    driver: crate::application::config::PartnerStorageDriver,
    user_id: &str,
    account_key: &str,
    registration_id: &str,
    delete_binding: bool,
) -> std::io::Result<()> {
    let lock = if driver == crate::application::config::PartnerStorageDriver::Mysql {
        " FOR UPDATE"
    } else {
        ""
    };
    let query =
        format!("SELECT CAST(binding_json AS CHAR) FROM local_login_sync WHERE user_id=?{lock}");
    let rows = sqlx::query(&query)
        .bind(user_id)
        .fetch_all(&mut **transaction)
        .await
        .map_err(database_error)?;
    for row in rows {
        let encoded = match driver {
            crate::application::config::PartnerStorageDriver::Sqlite => {
                row.try_get::<String, _>(0).map_err(database_error)?
            }
            crate::application::config::PartnerStorageDriver::Mysql => {
                String::from_utf8(row.try_get::<Vec<u8>, _>(0).map_err(database_error)?)
                    .map_err(database_error)?
            }
        };
        let mut binding: crate::domain::local_login::LocalLoginBinding =
            serde_json::from_str(&encoded).map_err(database_error)?;
        if binding.account_key != account_key {
            continue;
        }
        if delete_binding {
            sqlx::query("DELETE FROM local_login_sync WHERE user_id=? AND provider=?")
                .bind(user_id)
                .bind(binding.provider.key())
                .execute(&mut **transaction)
                .await
                .map_err(database_error)?;
            continue;
        }
        binding.enabled = false;
        binding.status = crate::domain::local_login::LocalLoginBindingStatus::Paused;
        binding.upload_pending = false;
        binding
            .pending_stops
            .retain(|stop| stop.credential_registration_id != registration_id);
        let json = serde_json::to_string(&binding).map_err(database_error)?;
        sqlx::query("UPDATE local_login_sync SET binding_json=? WHERE user_id=? AND provider=?")
            .bind(json)
            .bind(user_id)
            .bind(binding.provider.key())
            .execute(&mut **transaction)
            .await
            .map_err(database_error)?;
    }
    Ok(())
}

async fn insert_tombstone(
    transaction: &mut sqlx::Transaction<'_, sqlx::Any>,
    user_id: &str,
    command: &PartnerAccountDeletionFact,
) -> std::io::Result<()> {
    sqlx::query(
        "INSERT INTO partner_account_deletion_tombstone(
           operation_id, user_id, credential_registration_id, runtime_config_revision,
           runtime_config_revision_id, completed_at
         ) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&command.operation_id)
    .bind(user_id)
    .bind(&command.credential_registration_id)
    .bind(to_i64(command.runtime_config_revision)?)
    .bind(&command.runtime_config_revision_id)
    .bind(to_i64(unix_now()?)?)
    .execute(&mut **transaction)
    .await
    .map(|_| ())
    .map_err(database_error)
}

fn stale_revision() -> PartnerAccountDeletionResult {
    PartnerAccountDeletionResult::Rejected {
        status: PartnerClientApiStatus::AccountDeletionRevisionStale,
    }
}

fn unix_now() -> std::io::Result<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(std::io::Error::other)
}

fn to_i64(value: u64) -> std::io::Result<i64> {
    i64::try_from(value).map_err(|_| std::io::Error::other("integer exceeds database range"))
}

fn database_error(error: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(error.to_string())
}
