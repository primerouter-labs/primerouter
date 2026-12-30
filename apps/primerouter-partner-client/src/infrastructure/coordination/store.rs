use std::collections::HashSet;
use std::io;
use std::sync::OnceLock;

use crate::domain::error::PartnerClientApiStatus;
use primerouter_error_contract::{ApiStatus, ErrorContract, FailureRecord, OperationContext};
use primerouter_operations::{OperationAttempt, OperationHistory, Outcome};
use sqlx::any::AnyRow;
use sqlx::{Any, Row, Transaction};
use uuid::Uuid;

use crate::application::config::PartnerStorageDriver;
use crate::domain::account_command::{
    AccountCommand, AccountCommandPayload, AccountCommandPhase, AccountCommandView,
    AccountConfigurationFields, AccountRecovery, AccountRoutingResult,
};
use crate::infrastructure::database::PartnerDatabase;

const TERMINAL_RETENTION_SECONDS: u64 = 30 * 24 * 60 * 60;
const TERMINAL_COMMAND_LIMIT: usize = 5_000;

#[derive(Clone)]
pub(crate) struct AccountCommandStore {
    database: PartnerDatabase,
    user_id: String,
    executor_instance_id: String,
}

pub(crate) struct StoredAccountConfigurationIntent {
    pub(crate) routing_enabled: bool,
    pub(crate) public_route_enabled: bool,
    pub(crate) account_display_name: Option<String>,
    pub(crate) private_space_ids: Vec<String>,
}

impl AccountCommandStore {
    pub(crate) fn new(database: PartnerDatabase, user_id: impl Into<String>) -> io::Result<Self> {
        let user_id = user_id.into();
        if user_id.trim().is_empty() {
            return Err(invalid_input("authenticated user id is required"));
        }
        Ok(Self {
            database,
            user_id,
            executor_instance_id: executor_instance_id().to_string(),
        })
    }

    pub(crate) fn enqueue(
        &self,
        payload: AccountCommandPayload,
        now: u64,
    ) -> io::Result<AccountCommandView> {
        let user_id = self.user_id.clone();
        let runner = self.database.clone();
        let database = self.database.clone();
        runner.execute_blocking(async move {
            let mut transaction = database.begin_write().await?;
            let command =
                enqueue_command(&mut transaction, database.driver(), &user_id, payload, now)
                    .await?;
            prune_terminal_commands(&mut transaction, &user_id, now).await?;
            transaction.commit().await.map_err(database_error)?;
            Ok(AccountCommandView::from(&command))
        })
    }

    pub(crate) fn retry_provision(
        &self,
        command_id: &str,
        now: u64,
    ) -> io::Result<AccountCommandView> {
        let user_id = self.user_id.clone();
        let command_id = command_id.to_string();
        let runner = self.database.clone();
        let database = self.database.clone();
        runner.execute_blocking(async move {
            let mut tx = database.begin_write().await?;
            sqlx::query(
                "UPDATE account_command SET phase='QUEUED',recovery='NONE',next_attempt_at=?,completed_at=NULL,updated_at=?
                 WHERE user_id=? AND command_id=? AND command_type='ENSURE_DEPLOYED'
                   AND phase IN ('TERMINAL','WAITING')",
            )
            .bind(to_i64(now)?)
            .bind(to_i64(now)?)
            .bind(&user_id)
            .bind(&command_id)
            .execute(&mut *tx).await.map_err(database_error)?;
            let command = load_by_id(&mut tx, database.driver(), &user_id, &command_id)
                .await?.ok_or_else(|| io::Error::other("upload command no longer exists"))?;
            // Explicit re-upload may reopen the latest blocked rollout for this
            // account and credential revision; background reconciliation may not.
            if let AccountCommandPayload::EnsureDeployed {
                local_account_id, expected_secret_fingerprint, ..
            } = &command.payload
                && let Some(rollout) = load_latest_for_aggregate(
                    &mut tx, database.driver(), &user_id, &command.aggregate_key
                ).await?
            {
                sqlx::query(
                    "UPDATE account_command SET phase='QUEUED',recovery='NONE',next_attempt_at=?,completed_at=NULL,updated_at=?
                     WHERE user_id=? AND command_id=? AND command_type='TEE_ROLLOUT' AND local_account_id=?
                       AND runtime_config_revision_id=? AND token_revision=? AND secret_fingerprint=?
                       AND phase='TERMINAL' AND recovery='OPERATOR_INTERVENTION'",
                )
                .bind(to_i64(now)?)
                .bind(to_i64(now)?)
                .bind(&user_id)
                .bind(&rollout.command_id)
                .bind(local_account_id)
                .bind(&command.runtime_config_revision_id)
                .bind(command.token_revision.map(to_i64).transpose()?)
                .bind(expected_secret_fingerprint)
                .execute(&mut *tx).await.map_err(database_error)?;
            }
            tx.commit().await.map_err(database_error)?;
            Ok(AccountCommandView::from(&command))
        })
    }

    pub(crate) fn claim_due_excluding(
        &self,
        now: u64,
        lease_seconds: u64,
        excluded_aggregate_keys: &HashSet<String>,
        configuration_only: bool,
    ) -> io::Result<Option<AccountCommand>> {
        let user_id = self.user_id.clone();
        let executor_instance_id = self.executor_instance_id.clone();
        let excluded = excluded_aggregate_keys.clone();
        let runner = self.database.clone();
        let database = self.database.clone();
        runner.execute_blocking(async move {
            let mut transaction = database.begin_write().await?;
            expire_leases(&mut transaction, &user_id, now).await?;
            let lock = if database.driver() == PartnerStorageDriver::Mysql {
                " FOR UPDATE SKIP LOCKED"
            } else {
                ""
            };
            let rows = sqlx::query(&format!(
                "SELECT command_id,aggregate_key FROM account_command
                 WHERE user_id=? AND (?=0 OR command_type='SYNC_CONFIGURATION') AND (phase='QUEUED' OR
                   (phase='WAITING' AND recovery='TIMER' AND next_attempt_at<=?))
                   AND NOT EXISTS (
                     SELECT 1 FROM account_command running
                     WHERE running.user_id=account_command.user_id
                       AND running.aggregate_key=account_command.aggregate_key
                       AND running.phase='RUNNING'
                   )
                   AND NOT (command_type='SYNC_CONFIGURATION' AND EXISTS (
                     SELECT 1 FROM account_command deployment
                     WHERE deployment.user_id=account_command.user_id
                       AND deployment.aggregate_key=account_command.aggregate_key
                       AND deployment.command_type IN ('ENSURE_DEPLOYED','TEE_ROLLOUT','DELETE_ACCOUNT')
                       AND deployment.phase IN ('QUEUED','RUNNING','WAITING')
                   ))
                 ORDER BY priority,COALESCE(next_attempt_at,0),command_seq LIMIT 128{lock}"
            ))
            .bind(&user_id)
            .bind(bool_integer(configuration_only))
            .bind(to_i64(now)?)
            .fetch_all(&mut *transaction)
            .await
            .map_err(database_error)?;
            let mut selected = None;
            for row in rows {
                let aggregate: String = row.try_get("aggregate_key").map_err(database_error)?;
                if !excluded.contains(&aggregate) {
                    selected = Some(row.try_get::<String, _>("command_id").map_err(database_error)?);
                    break;
                }
            }
            let Some(command_id) = selected else {
                transaction.commit().await.map_err(database_error)?;
                return Ok(None);
            };
            let claim_id = Uuid::now_v7().to_string();
            let attempt_id = Uuid::now_v7().to_string();
            let lease_expires_at = now.saturating_add(lease_seconds);
            let updated = sqlx::query(
                "UPDATE account_command SET phase='RUNNING',recovery='NONE',current_failure_attempt_id=NULL,
                   attempt_count=attempt_count+1,claim_id=?,executor_instance_id=?,
                   lease_expires_at=?,next_attempt_at=NULL,updated_at=?
                 WHERE user_id=? AND command_id=? AND (phase='QUEUED' OR
                   (phase='WAITING' AND recovery='TIMER' AND next_attempt_at<=?))",
            )
            .bind(&claim_id)
            .bind(&executor_instance_id)
            .bind(to_i64(lease_expires_at)?)
            .bind(to_i64(now)?)
            .bind(&user_id)
            .bind(&command_id)
            .bind(to_i64(now)?)
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?
            .rows_affected();
            if updated == 1 {
                sqlx::query(
                    "INSERT INTO account_command_attempt(
                       attempt_id,user_id,command_id,attempt_number,claim_id,executor_instance_id,
                       payload_json,runtime_config_revision_id,token_revision,outcome,recovery,started_at
                     ) SELECT ?,user_id,command_id,attempt_count,?,?,payload_json,
                              runtime_config_revision_id,token_revision,'RUNNING','NONE',?
                       FROM account_command WHERE user_id=? AND command_id=?",
                )
                .bind(attempt_id)
                .bind(&claim_id)
                .bind(&executor_instance_id)
                .bind(to_i64(now)?)
                .bind(&user_id)
                .bind(&command_id)
                .execute(&mut *transaction)
                .await
                .map_err(database_error)?;
            }
            let command = if updated == 1 {
                load_by_id(&mut transaction, database.driver(), &user_id, &command_id).await?
            } else {
                None
            };
            transaction.commit().await.map_err(database_error)?;
            Ok(command)
        })
    }

    pub(crate) fn claim_due(
        &self,
        now: u64,
        lease_seconds: u64,
    ) -> io::Result<Option<AccountCommand>> {
        self.claim_due_excluding(now, lease_seconds, &HashSet::new(), false)
    }

    pub(crate) fn renew_lease(
        &self,
        command_id: &str,
        claim_id: &str,
        now: u64,
        lease_seconds: u64,
    ) -> io::Result<bool> {
        let runner = self.database.clone();
        let database = self.database.clone();
        let user_id = self.user_id.clone();
        let executor_instance_id = self.executor_instance_id.clone();
        let command_id = command_id.to_string();
        let claim_id = claim_id.to_string();
        runner.execute_blocking(async move {
            sqlx::query(
                "UPDATE account_command SET lease_expires_at=?,updated_at=?
                 WHERE user_id=? AND command_id=? AND phase='RUNNING' AND claim_id=?
                   AND executor_instance_id=?",
            )
            .bind(to_i64(now.saturating_add(lease_seconds))?)
            .bind(to_i64(now)?)
            .bind(user_id)
            .bind(command_id)
            .bind(claim_id)
            .bind(executor_instance_id)
            .execute(database.pool())
            .await
            .map(|result| result.rows_affected() == 1)
            .map_err(database_error)
        })
    }

    pub(crate) fn command(&self, id: &str) -> io::Result<AccountCommandView> {
        let id = id.to_string();
        let user_id = self.user_id.clone();
        let database = self.database.clone();
        self.database.execute_blocking(async move {
            let mut tx = database.pool().begin().await.map_err(database_error)?;
            let command = load_by_id(&mut tx, database.driver(), &user_id, &id)
                .await?
                .ok_or_else(|| invalid_input("account command was not found"))?;
            tx.commit().await.map_err(database_error)?;
            Ok(AccountCommandView::from(&command))
        })
    }

    pub(crate) fn mark_routing_succeeded(
        &self,
        id: &str,
        claim: &str,
        result: AccountRoutingResult,
        now: u64,
    ) -> io::Result<bool> {
        let id = id.to_string();
        let claim = claim.to_string();
        let user_id = self.user_id.clone();
        let executor = self.executor_instance_id.clone();
        let database = self.database.clone();
        self.database.execute_blocking(async move {
            let mut tx = database.begin_write().await?;
            let updated = finish_command(
                &mut tx,
                &user_id,
                &id,
                &claim,
                &executor,
                AccountCommandPhase::Succeeded,
                AccountRecovery::None,
                None,
                None,
                now,
            )
            .await?;
            if updated {
                let mut command = load_by_id(&mut tx, database.driver(), &user_id, &id)
                    .await?
                    .ok_or_else(|| invalid_data("completed configuration command was not found"))?;
                if let AccountCommandPayload::SyncConfiguration { routing_result, .. } =
                    &mut command.payload
                {
                    *routing_result = Some(result);
                }
                sqlx::query(
                    "UPDATE account_command SET payload_json=? WHERE user_id=? AND command_id=?",
                )
                .bind(serde_json::to_string(&command.payload).map_err(json_error)?)
                .bind(&user_id)
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
                apply_command_success(&mut tx, database.driver(), &user_id, &id, now).await?;
            }
            tx.commit().await.map_err(database_error)?;
            Ok(updated)
        })
    }

    pub(crate) fn mark_succeeded(&self, id: &str, claim: &str, now: u64) -> io::Result<bool> {
        self.finish(
            id,
            claim,
            AccountCommandPhase::Succeeded,
            AccountRecovery::None,
            None,
            None,
            now,
        )
    }

    pub(crate) fn mark_superseded(&self, id: &str, claim: &str, now: u64) -> io::Result<bool> {
        self.finish(
            id,
            claim,
            AccountCommandPhase::Superseded,
            AccountRecovery::RelayReconciliation,
            None,
            None,
            now,
        )
    }

    /// An inventory observation can retire an obsolete deployment intent without
    /// manufacturing a successful attempt or rewriting its failure evidence.
    pub(crate) fn supersede_observed_deployment(
        &self,
        command: &AccountCommandView,
        now: u64,
    ) -> io::Result<bool> {
        let user_id = self.user_id.clone();
        let command_id = command.command_id.clone();
        let phase = match command.phase {
            AccountCommandPhase::Queued => AccountCommandPhase::Queued.database_value(),
            AccountCommandPhase::Waiting => AccountCommandPhase::Waiting.database_value(),
            AccountCommandPhase::Terminal => AccountCommandPhase::Terminal.database_value(),
            AccountCommandPhase::Running
            | AccountCommandPhase::Succeeded
            | AccountCommandPhase::Superseded
            | AccountCommandPhase::Cancelled => {
                return Err(invalid_input(
                    "only an inactive deployment can be superseded",
                ));
            }
        };
        let attempt_count = command.attempt_count;
        let failure_attempt_id = command.operation_history.current_failure_attempt_id.clone();
        let database = self.database.clone();
        self.database.execute_blocking(async move {
            sqlx::query(
                "UPDATE account_command SET phase='SUPERSEDED',recovery='RELAY_RECONCILIATION',
                   next_attempt_at=NULL,completed_at=?,updated_at=?
                 WHERE user_id=? AND command_id=? AND command_type='ENSURE_DEPLOYED'
                   AND phase=? AND attempt_count=? AND claim_id IS NULL AND executor_instance_id IS NULL
                   AND (current_failure_attempt_id=? OR (current_failure_attempt_id IS NULL AND ? IS NULL))",
            )
            .bind(to_i64(now)?)
            .bind(to_i64(now)?)
            .bind(user_id)
            .bind(command_id)
            .bind(phase)
            .bind(i64::from(attempt_count))
            .bind(&failure_attempt_id)
            .bind(&failure_attempt_id)
            .execute(database.pool())
            .await
            .map(|result| result.rows_affected() == 1)
            .map_err(database_error)
        })
    }

    pub(crate) fn mark_waiting(
        &self,
        id: &str,
        claim: &str,
        recovery: AccountRecovery,
        next_attempt_at: Option<u64>,
        error: &crate::domain::error::PartnerClientError,
        now: u64,
    ) -> io::Result<bool> {
        self.finish(
            id,
            claim,
            AccountCommandPhase::Waiting,
            recovery,
            next_attempt_at,
            Some(error.failure_record()),
            now,
        )
    }

    pub(crate) fn mark_terminal(
        &self,
        id: &str,
        claim: &str,
        recovery: AccountRecovery,
        error: &crate::domain::error::PartnerClientError,
        now: u64,
    ) -> io::Result<bool> {
        self.finish(
            id,
            claim,
            AccountCommandPhase::Terminal,
            recovery,
            None,
            Some(error.failure_record()),
            now,
        )
    }

    fn finish(
        &self,
        id: &str,
        claim: &str,
        phase: AccountCommandPhase,
        recovery: AccountRecovery,
        next_attempt_at: Option<u64>,
        failure: Option<FailureRecord>,
        now: u64,
    ) -> io::Result<bool> {
        let runner = self.database.clone();
        let database = self.database.clone();
        let user_id = self.user_id.clone();
        let executor_instance_id = self.executor_instance_id.clone();
        let command_id = id.to_string();
        let claim_id = claim.to_string();
        runner.execute_blocking(async move {
            let mut tx = database.begin_write().await?;
            let updated = finish_command(
                &mut tx,
                &user_id,
                &command_id,
                &claim_id,
                &executor_instance_id,
                phase,
                recovery,
                next_attempt_at,
                failure,
                now,
            )
            .await?;
            if updated && phase == AccountCommandPhase::Succeeded {
                apply_command_success(&mut tx, database.driver(), &user_id, &command_id, now)
                    .await?;
            }
            tx.commit().await.map_err(database_error)?;
            Ok(updated)
        })
    }

    /// Wake retryable monitor attempts; terminal owner denials remain terminal.
    pub(crate) fn wake_local_login_monitor(&self, now: u64) -> io::Result<u64> {
        if self.database.local_login_reader.is_none() {
            return Ok(0);
        }
        let runner = self.database.clone();
        let database = self.database.clone();
        let user_id = self.user_id.clone();
        runner.execute_blocking(async move {
            sqlx::query(
                "UPDATE account_command SET phase='QUEUED',recovery='NONE',next_attempt_at=?,completed_at=NULL,updated_at=?
                 WHERE user_id=? AND command_type IN ('ENSURE_DEPLOYED','TEE_ROLLOUT')
                   AND phase='WAITING' AND recovery='TIMER'
                   AND current_failure_attempt_id IN (SELECT attempt_id FROM account_command_attempt
                     WHERE user_id=account_command.user_id AND CAST(JSON_EXTRACT(failure_json,'$.identity.bizCode') AS SIGNED)=?)",
            )
            .bind(to_i64(now)?)
            .bind(to_i64(now)?)
            .bind(user_id)
            .bind(PartnerClientApiStatus::LocalLoginMonitorUnavailable.biz_code())
            .execute(database.pool())
            .await
            .map(|result| result.rows_affected())
            .map_err(database_error)
        })
    }

    pub(crate) fn wake_recovery(&self, recovery: AccountRecovery, now: u64) -> io::Result<u64> {
        if matches!(recovery, AccountRecovery::None | AccountRecovery::Timer) {
            return Err(invalid_input("event recovery trigger is required"));
        }
        let runner = self.database.clone();
        let database = self.database.clone();
        let user_id = self.user_id.clone();
        runner.execute_blocking(async move {
            sqlx::query(
                "UPDATE account_command SET phase='QUEUED',recovery='NONE',next_attempt_at=?,updated_at=?
                 WHERE user_id=? AND phase='WAITING' AND recovery=?",
            )
            .bind(to_i64(now)?)
            .bind(to_i64(now)?)
            .bind(user_id)
            .bind(recovery.database_value())
            .execute(database.pool())
            .await
            .map(|result| result.rows_affected())
            .map_err(database_error)
        })
    }

    pub(crate) fn wake_relay_reconciliation_for_registrations(
        &self,
        registration_ids: &[String],
        now: u64,
    ) -> io::Result<u64> {
        let registration_ids = registration_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>();
        if registration_ids.is_empty() {
            return Ok(0);
        }
        let runner = self.database.clone();
        let database = self.database.clone();
        let user_id = self.user_id.clone();
        runner.execute_blocking(async move {
            let mut total = 0_u64;
            for registration_id in registration_ids {
                let updated = sqlx::query(
                    "UPDATE account_command SET phase='QUEUED',recovery='NONE',next_attempt_at=?,updated_at=?
                     WHERE user_id=? AND phase='WAITING' AND recovery=?
                       AND (
                         credential_registration_id_snapshot = ?
                         OR local_account_id IN (
                           SELECT local_account_id FROM relay_credential_registration
                           WHERE user_id=? AND credential_registration_id=?
                         )
                         OR (
                           command_type='ENSURE_DEPLOYED'
                           AND local_account_id IS NOT NULL
                           AND NOT EXISTS (
                             SELECT 1 FROM relay_credential_registration r
                             WHERE r.user_id=account_command.user_id
                               AND r.local_account_id=account_command.local_account_id
                               AND r.credential_registration_id<>''
                           )
                         )
                       )",
                )
                .bind(to_i64(now)?)
                .bind(to_i64(now)?)
                .bind(&user_id)
                .bind(AccountRecovery::RelayReconciliation.database_value())
                .bind(&registration_id)
                .bind(&user_id)
                .bind(&registration_id)
                .execute(database.pool())
                .await
                .map_err(database_error)?
                .rows_affected();
                total = total.saturating_add(updated);
            }
            Ok(total)
        })
    }

    pub(crate) fn list_actionable(&self) -> io::Result<Vec<AccountCommandView>> {
        self.load_views(
            "AND phase IN ('QUEUED','RUNNING','WAITING','TERMINAL')
             AND NOT EXISTS (
               SELECT 1 FROM account_command newer
               WHERE newer.user_id=account_command.user_id
                 AND newer.aggregate_key=account_command.aggregate_key
                 AND newer.command_type=account_command.command_type
                 AND newer.command_seq>account_command.command_seq
             )",
            5_000,
        )
    }

    fn load_views(
        &self,
        condition: &'static str,
        limit: usize,
    ) -> io::Result<Vec<AccountCommandView>> {
        let runner = self.database.clone();
        let database = self.database.clone();
        let user_id = self.user_id.clone();
        runner.execute_blocking(async move {
            let rows = sqlx::query(&format!(
                "{} WHERE user_id=? {condition} ORDER BY command_seq DESC LIMIT ?",
                command_select()
            ))
            .bind(&user_id)
            .bind(limit as i64)
            .fetch_all(database.pool())
            .await
            .map_err(database_error)?;
            let mut connection = database.pool().acquire().await.map_err(database_error)?;
            let mut views = Vec::with_capacity(rows.len());
            for row in rows {
                let mut command = decode_command(row, database.driver())?;
                load_history(&mut connection, database.driver(), &user_id, &mut command).await?;
                views.push(AccountCommandView::from(&command));
            }
            Ok(views)
        })
    }

    pub(crate) fn supersede_deployments(
        &self,
        local_account_id: Option<&str>,
        credential_registration_id: Option<&str>,
        include_terminal: bool,
        now: u64,
    ) -> io::Result<u64> {
        let local_account_id = local_account_id
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let credential_registration_id = credential_registration_id
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if local_account_id.is_none() && credential_registration_id.is_none() {
            return Ok(0);
        }
        let runner = self.database.clone();
        let database = self.database.clone();
        let user_id = self.user_id.clone();
        runner.execute_blocking(async move {
            let mut tx = database.begin_write().await?;
            let mut aggregate_keys = HashSet::new();
            if let Some(id) = local_account_id.as_deref() {
                aggregate_keys.insert(format!("account:{id}"));
            }
            if let Some(reg_id) = credential_registration_id.as_deref() {
                aggregate_keys.insert(format!("registration:{reg_id}"));
                if let Some(found_local_id) = sqlx::query_scalar::<_, String>(
                    "SELECT local_account_id FROM relay_credential_registration
                     WHERE user_id=? AND credential_registration_id=?",
                )
                .bind(&user_id)
                .bind(reg_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(database_error)?
                {
                    aggregate_keys.insert(format!("account:{found_local_id}"));
                }
            }
            let mut aggregate_keys: Vec<String> = aggregate_keys.into_iter().collect();
            aggregate_keys.sort();
            let phase_clause = if include_terminal {
                "phase IN ('QUEUED','WAITING','TERMINAL')"
            } else {
                "phase IN ('QUEUED','WAITING')"
            };
            let mut total = 0_u64;
            for aggregate_key in aggregate_keys {
                lock_command_aggregate(&mut tx, database.driver(), &user_id, &aggregate_key, now)
                    .await?;
                let affected = sqlx::query(&format!(
                    "UPDATE account_command SET phase='SUPERSEDED',recovery='NONE',
                       next_attempt_at=NULL,completed_at=?,updated_at=?
                     WHERE user_id=? AND aggregate_key=?
                       AND command_type IN ('ENSURE_DEPLOYED','TEE_ROLLOUT')
                       AND {phase_clause}"
                ))
                .bind(to_i64(now)?)
                .bind(to_i64(now)?)
                .bind(&user_id)
                .bind(&aggregate_key)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?
                .rows_affected();
                total = total.saturating_add(affected);
            }
            tx.commit().await.map_err(database_error)?;
            Ok(total)
        })
    }

    pub(crate) fn next_due_at(&self, configuration_only: bool) -> io::Result<Option<u64>> {
        let runner = self.database.clone();
        let database = self.database.clone();
        let user_id = self.user_id.clone();
        runner.execute_blocking(async move {
            let value: Option<i64> = sqlx::query_scalar(
                "SELECT MIN(COALESCE(next_attempt_at,0)) FROM account_command
                 WHERE user_id=? AND (?=0 OR command_type='SYNC_CONFIGURATION')
                   AND (phase='QUEUED' OR (phase='WAITING' AND recovery='TIMER'))
                   AND NOT EXISTS (
                     SELECT 1 FROM account_command running
                     WHERE running.user_id=account_command.user_id
                       AND running.aggregate_key=account_command.aggregate_key
                       AND running.phase='RUNNING'
                   )
                   AND NOT (command_type='SYNC_CONFIGURATION' AND EXISTS (
                     SELECT 1 FROM account_command deployment
                     WHERE deployment.user_id=account_command.user_id
                       AND deployment.aggregate_key=account_command.aggregate_key
                       AND deployment.command_type IN ('ENSURE_DEPLOYED','TEE_ROLLOUT','DELETE_ACCOUNT')
                       AND deployment.phase IN ('QUEUED','RUNNING','WAITING')
                   ))",
            )
            .bind(user_id)
            .bind(bool_integer(configuration_only))
            .fetch_one(database.pool())
            .await
            .map_err(database_error)?;
            value.map(non_negative).transpose()
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn enqueue_account_configuration_intent(
        &self,
        registration_id: &str,
        account_purpose: primerouter_core::account::AccountPurpose,
        base_routing_enabled: bool,
        base_public_route_enabled: bool,
        base_account_display_name: &str,
        base_private_space_ids: &[String],
        routing_enabled_update: Option<bool>,
        public_route_enabled_update: Option<bool>,
        account_display_name_update: Option<&str>,
        private_space_ids_update: Option<&[String]>,
        now: u64,
    ) -> io::Result<AccountCommandView> {
        let registration_id = registration_id.to_string();
        let base_display_name = base_account_display_name.to_string();
        let base_private_space_ids = base_private_space_ids.to_vec();
        let display_name_update = account_display_name_update.map(str::to_string);
        let private_space_ids_update = private_space_ids_update.map(<[String]>::to_vec);
        let user_id = self.user_id.clone();
        let runner = self.database.clone();
        let database = self.database.clone();
        runner.execute_blocking(async move {
            let mut tx = database.begin_write().await?;
            let provisional_payload = AccountCommandPayload::SyncConfiguration {
                credential_registration_id: registration_id.clone(),
                account_purpose,
                desired_revision: 1,
                fields: AccountConfigurationFields::all(),
                routing_result: None,
            };
            let identity = command_identity(&mut tx, &user_id, &provisional_payload).await?;
            lock_command_aggregate(
                &mut tx,
                database.driver(),
                &user_id,
                &identity.aggregate_key,
                now,
            )
            .await?;
            let current = sqlx::query(
                "SELECT desired_revision,applied_revision,local_account_id,routing_enabled,public_route_enabled,
                        account_display_name,CAST(private_space_ids_json AS CHAR) private_space_ids_text
                 FROM account_configuration_intent
                 WHERE user_id=? AND credential_registration_id=?",
            )
            .bind(&user_id)
            .bind(&registration_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(database_error)?;
            let current_revision = current
                .as_ref()
                .map(|row| row.try_get("desired_revision").map_err(database_error))
                .transpose()?
                .map(non_negative)
                .transpose()?
                .unwrap_or(0);
            let applied_revision = current.as_ref()
                .map(|row| row.try_get("applied_revision").map_err(database_error))
                .transpose()?.map(non_negative).transpose()?.unwrap_or(0);
            let mut fields = AccountConfigurationFields {
                routing: routing_enabled_update.is_some(),
                public_route: public_route_enabled_update.is_some(),
                profile: display_name_update.is_some(),
                private_spaces: private_space_ids_update.is_some(),
            };
            // A newer intent supersedes queued work, so retain every unapplied field.
            if current_revision > applied_revision {
                let row = sqlx::query(&format!("{} WHERE user_id=? AND aggregate_key=? AND command_type='SYNC_CONFIGURATION' ORDER BY command_seq DESC LIMIT 1", command_select()))
                    .bind(&user_id).bind(&identity.aggregate_key)
                    .fetch_optional(&mut *tx).await.map_err(database_error)?;
                if let Some(row) = row {
                    let previous = decode_command(row, database.driver())?;
                    if let AccountCommandPayload::SyncConfiguration { fields: pending, .. } = previous.payload {
                        fields.include(pending);
                    }
                }
            }
            let current_local_account_id: Option<String> = current
                .as_ref()
                .map(|row| {
                    row.try_get::<Option<String>, _>("local_account_id")
                        .map_err(database_error)
                })
                .transpose()?
                .flatten();
            let current_intent = current
                .map(|row| decode_account_configuration_intent(row, database.driver()))
                .transpose()?;
            if current_local_account_id.as_deref().is_some_and(|owner| {
                identity.local_account_id.as_deref() != Some(owner)
            }) {
                return Err(invalid_data(
                    "credential registration configuration intent belongs to another local account",
                ));
            }
            let desired = current_revision.saturating_add(1).max(1);
            let routing_enabled = routing_enabled_update.unwrap_or_else(|| {
                current_intent
                    .as_ref()
                    .map_or(base_routing_enabled, |intent| intent.routing_enabled)
            });
            let public_route_enabled = public_route_enabled_update.unwrap_or_else(|| {
                current_intent.as_ref().map_or(base_public_route_enabled, |intent| {
                    intent.public_route_enabled
                })
            });
            let display_name = display_name_update.clone().or_else(|| {
                current_intent
                    .as_ref()
                    .and_then(|intent| intent.account_display_name.clone())
                    .or(Some(base_display_name))
            });
            let private_space_ids = private_space_ids_update.unwrap_or_else(|| {
                current_intent
                    .as_ref()
                    .map_or(base_private_space_ids, |intent| intent.private_space_ids.clone())
            });
            let private_space_ids_json =
                serde_json::to_string(&private_space_ids).map_err(json_error)?;
            let updated = sqlx::query(
                "UPDATE account_configuration_intent SET routing_enabled=?,public_route_enabled=?,
                   account_display_name=?,private_space_ids_json=?,
                   local_account_id=COALESCE(local_account_id,?),desired_revision=?,updated_at=?
                 WHERE user_id=? AND credential_registration_id=?",
            )
            .bind(bool_integer(routing_enabled)).bind(bool_integer(public_route_enabled))
            .bind(display_name.as_deref())
            .bind(&private_space_ids_json)
            .bind(identity.local_account_id.as_deref()).bind(to_i64(desired)?)
            .bind(to_i64(now)?).bind(&user_id).bind(&registration_id)
            .execute(&mut *tx).await.map_err(database_error)?;
            if updated.rows_affected() == 0 {
                sqlx::query(
                    "INSERT INTO account_configuration_intent(user_id,credential_registration_id,local_account_id,routing_enabled,
                       public_route_enabled,desired_revision,applied_revision,account_display_name,
                       private_space_ids_json,created_at,updated_at) VALUES(?,?,?,?,?,?,0,?,?,?,?)",
                )
                .bind(&user_id).bind(&registration_id).bind(identity.local_account_id.as_deref())
                .bind(bool_integer(routing_enabled))
                .bind(bool_integer(public_route_enabled)).bind(to_i64(desired)?)
                .bind(display_name.as_deref()).bind(&private_space_ids_json)
                .bind(to_i64(now)?).bind(to_i64(now)?)
                .execute(&mut *tx).await.map_err(database_error)?;
            }
            if let Some(display_name) = display_name_update.as_deref() {
                sqlx::query(
                    "UPDATE local_account SET display_name=?,updated_at=?
                     WHERE user_id=? AND local_account_id=(
                       SELECT local_account_id FROM relay_credential_registration
                       WHERE user_id=? AND credential_registration_id=?
                     )",
                )
                .bind(display_name)
                .bind(to_i64(now)?)
                .bind(&user_id)
                .bind(&user_id)
                .bind(&registration_id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            }
            let payload = AccountCommandPayload::SyncConfiguration {
                credential_registration_id: registration_id,
                account_purpose,
                desired_revision: desired,
                fields,
                routing_result: None,
            };
            let command = enqueue_locked_command(
                &mut tx,
                database.driver(),
                &user_id,
                payload,
                identity,
                now,
            )
            .await?;
            prune_terminal_commands(&mut tx, &user_id, now).await?;
            tx.commit().await.map_err(database_error)?;
            Ok(AccountCommandView::from(&command))
        })
    }

    pub(crate) fn configuration_is_current(&self, command_id: &str) -> io::Result<bool> {
        let id = command_id.to_string();
        let user_id = self.user_id.clone();
        let database = self.database.clone();
        self.database.execute_blocking(async move {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM account_command configuration_command
                 WHERE configuration_command.user_id=? AND configuration_command.command_id=?
                   AND NOT EXISTS (SELECT 1 FROM local_account account
                     WHERE account.user_id=configuration_command.user_id AND account.local_account_id=configuration_command.local_account_id
                       AND account.desired_intent='DELETE_REQUESTED')
                   AND NOT EXISTS (SELECT 1 FROM account_command deletion
                     WHERE deletion.user_id=configuration_command.user_id AND deletion.aggregate_key=configuration_command.aggregate_key
                       AND deletion.command_type='DELETE_ACCOUNT' AND deletion.command_seq>configuration_command.command_seq)"
            ).bind(user_id).bind(id).fetch_one(database.pool()).await.map_err(database_error)?;
            Ok(count == 1)
        })
    }

    pub(crate) fn account_configuration_intent(
        &self,
        registration_id: &str,
        desired: u64,
    ) -> io::Result<Option<StoredAccountConfigurationIntent>> {
        let runner = self.database.clone();
        let database = self.database.clone();
        let user_id = self.user_id.clone();
        let registration_id = registration_id.to_string();
        runner.execute_blocking(async move {
            sqlx::query("SELECT routing_enabled,public_route_enabled,account_display_name,CAST(private_space_ids_json AS CHAR) private_space_ids_text FROM account_configuration_intent WHERE user_id=? AND credential_registration_id=? AND desired_revision=?")
                .bind(user_id).bind(registration_id).bind(to_i64(desired)?)
                .fetch_optional(database.pool()).await.map_err(database_error)?
                .map(|row| decode_account_configuration_intent(row, database.driver())).transpose()
        })
    }

    pub(crate) fn account_configuration_intent_exists(
        &self,
        registration_id: &str,
    ) -> io::Result<bool> {
        let runner = self.database.clone();
        let database = self.database.clone();
        let user_id = self.user_id.clone();
        let registration_id = registration_id.to_string();
        runner.execute_blocking(async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM account_configuration_intent
                 WHERE user_id=? AND credential_registration_id=?",
            )
            .bind(user_id)
            .bind(registration_id)
            .fetch_one(database.pool())
            .await
            .map(|count| count > 0)
            .map_err(database_error)
        })
    }

    pub(crate) fn enqueue_pending_account_configuration(
        &self,
        registration_id: &str,
        account_purpose: primerouter_core::account::AccountPurpose,
        now: u64,
    ) -> io::Result<Option<AccountCommandView>> {
        let user_id = self.user_id.clone();
        let registration = registration_id.to_string();
        let purpose = account_purpose;
        let database = self.database.clone();
        self.database.execute_blocking(async move {
            let mut tx = database.begin_write().await?;
            let provisional = AccountCommandPayload::SyncConfiguration {
                credential_registration_id: registration.clone(), account_purpose: purpose,
                desired_revision: 1, fields: AccountConfigurationFields::all(), routing_result: None,
            };
            let identity = command_identity(&mut tx, &user_id, &provisional).await?;
            lock_command_aggregate(&mut tx, database.driver(), &user_id, &identity.aggregate_key, now).await?;
            let pending: Option<i64> = sqlx::query_scalar(
                "SELECT desired_revision FROM account_configuration_intent
                 WHERE user_id=? AND credential_registration_id=? AND desired_revision>applied_revision"
            ).bind(&user_id).bind(&registration).fetch_optional(&mut *tx).await.map_err(database_error)?;
            let Some(revision) = pending else { tx.commit().await.map_err(database_error)?; return Ok(None); };
            let row = sqlx::query(&format!("{} WHERE user_id=? AND aggregate_key=? AND command_type='SYNC_CONFIGURATION' ORDER BY command_seq DESC LIMIT 1", command_select()))
                .bind(&user_id).bind(&identity.aggregate_key).fetch_one(&mut *tx).await.map_err(database_error)?;
            let mut payload = decode_command(row, database.driver())?.payload;
            if let AccountCommandPayload::SyncConfiguration { desired_revision, account_purpose, routing_result, .. } = &mut payload {
                if *desired_revision != non_negative(revision)? { return Err(invalid_data("configuration intent revision does not match command")); }
                *account_purpose = purpose;
                *routing_result = None;
            }
            let command = enqueue_locked_command(&mut tx, database.driver(), &user_id, payload, identity, now).await?;
            tx.commit().await.map_err(database_error)?;
            Ok(Some(AccountCommandView::from(&command)))
        })
    }
}

struct CommandIdentity {
    aggregate_key: String,
    local_account_id: Option<String>,
    account_key: Option<String>,
    credential_registration_id: Option<String>,
    runtime_config_revision: Option<u64>,
    runtime_config_revision_id: Option<String>,
    token_revision: Option<u64>,
    secret_fingerprint: Option<String>,
    target_worker_name: Option<String>,
}

async fn enqueue_command(
    tx: &mut Transaction<'_, Any>,
    driver: PartnerStorageDriver,
    user_id: &str,
    payload: AccountCommandPayload,
    now: u64,
) -> io::Result<AccountCommand> {
    let identity = command_identity(tx, user_id, &payload).await?;
    lock_command_aggregate(tx, driver, user_id, &identity.aggregate_key, now).await?;
    enqueue_locked_command(tx, driver, user_id, payload, identity, now).await
}

async fn enqueue_locked_command(
    tx: &mut Transaction<'_, Any>,
    driver: PartnerStorageDriver,
    user_id: &str,
    payload: AccountCommandPayload,
    identity: CommandIdentity,
    now: u64,
) -> io::Result<AccountCommand> {
    update_intent_for_command(tx, user_id, &payload, &identity, now).await?;

    if matches!(payload, AccountCommandPayload::TeeRollout { .. })
        && let Some(existing) =
            load_latest_for_aggregate(tx, driver, user_id, &identity.aggregate_key).await?
        // Reconciliation must preserve a permanent failure for the same placement.
        // Only changed intent/placement or an explicit user retry may reopen it.
        && existing.phase == AccountCommandPhase::Terminal
        && command_matches(&existing, &payload, &identity)
    {
        return Ok(existing);
    }

    let existing = load_active_for_type(
        tx,
        driver,
        user_id,
        &identity.aggregate_key,
        payload.command_type().as_str(),
    )
    .await?;
    if let Some(existing) = existing.as_ref()
        && command_matches(existing, &payload, &identity)
    {
        return Ok(existing.clone());
    }

    if matches!(payload, AccountCommandPayload::DeleteAccount { .. }) {
        supersede_all_queued(tx, user_id, &identity.aggregate_key, now).await?;
    } else if let Some(existing) = existing.as_ref()
        && existing.phase != AccountCommandPhase::Running
    {
        supersede_queued(tx, user_id, &existing.command_id, now).await?;
    }

    supersede_prior_for_type(
        tx,
        user_id,
        &identity.aggregate_key,
        payload.command_type().as_str(),
        now,
    )
    .await?;

    let payload_json = serde_json::to_string(&payload).map_err(json_error)?;
    let command_id = Uuid::now_v7().to_string();
    sqlx::query(
        "INSERT INTO account_command(
           command_id,user_id,command_type,aggregate_key,local_account_id,
           account_key_snapshot,credential_registration_id_snapshot,
           runtime_config_revision,runtime_config_revision_id,token_revision,
           secret_fingerprint,target_worker_name,idempotency_key,priority,
           payload_json,phase,recovery,attempt_count,next_attempt_at,created_at,updated_at
         ) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,'QUEUED','NONE',0,?,?,?)",
    )
    .bind(&command_id)
    .bind(user_id)
    .bind(payload.command_type().as_str())
    .bind(&identity.aggregate_key)
    .bind(identity.local_account_id.as_deref())
    .bind(identity.account_key.as_deref())
    .bind(identity.credential_registration_id.as_deref())
    .bind(optional_i64(identity.runtime_config_revision)?)
    .bind(identity.runtime_config_revision_id.as_deref())
    .bind(optional_i64(identity.token_revision)?)
    .bind(identity.secret_fingerprint.as_deref())
    .bind(identity.target_worker_name.as_deref())
    .bind(&command_id)
    .bind(i64::from(payload.priority()))
    .bind(payload_json)
    .bind(to_i64(now)?)
    .bind(to_i64(now)?)
    .bind(to_i64(now)?)
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    load_by_id(tx, driver, user_id, &command_id)
        .await?
        .ok_or_else(|| io::Error::other("account command disappeared after enqueue"))
}

async fn lock_command_aggregate(
    tx: &mut Transaction<'_, Any>,
    driver: PartnerStorageDriver,
    user_id: &str,
    aggregate_key: &str,
    now: u64,
) -> io::Result<()> {
    let statement = match driver {
        PartnerStorageDriver::Sqlite => {
            "INSERT INTO account_command_aggregate_lock(user_id,aggregate_key,updated_at)
             VALUES(?,?,?)
             ON CONFLICT(user_id,aggregate_key) DO UPDATE SET updated_at=excluded.updated_at"
        }
        PartnerStorageDriver::Mysql => {
            "INSERT INTO account_command_aggregate_lock(user_id,aggregate_key,updated_at)
             VALUES(?,?,?)
             ON DUPLICATE KEY UPDATE updated_at=VALUES(updated_at)"
        }
    };
    sqlx::query(statement)
        .bind(user_id)
        .bind(aggregate_key)
        .bind(to_i64(now)?)
        .execute(&mut **tx)
        .await
        .map(|_| ())
        .map_err(database_error)
}

async fn command_identity(
    tx: &mut Transaction<'_, Any>,
    user_id: &str,
    payload: &AccountCommandPayload,
) -> io::Result<CommandIdentity> {
    let mut local_id = payload.local_account_id().map(str::to_string);
    if local_id.is_none()
        && let Some(registration_id) = payload.credential_registration_id()
    {
        local_id = sqlx::query_scalar("SELECT local_account_id FROM relay_credential_registration WHERE user_id=? AND credential_registration_id=?")
            .bind(user_id).bind(registration_id).fetch_optional(&mut **tx).await.map_err(database_error)?;
    }
    let account_key = if let Some(id) = local_id.as_deref() {
        sqlx::query_scalar(
            "SELECT account_key FROM local_account WHERE user_id=? AND local_account_id=?",
        )
        .bind(user_id)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(database_error)?
    } else {
        None
    };
    let aggregate_key = local_id.as_ref().map_or_else(
        || {
            format!(
                "registration:{}",
                payload.credential_registration_id().unwrap_or("missing")
            )
        },
        |id| format!("account:{id}"),
    );
    let (runtime, revision_id, token, fingerprint, target) = match payload {
        AccountCommandPayload::EnsureDeployed {
            expected_runtime_config_revision,
            expected_runtime_config_revision_id,
            expected_token_revision,
            expected_secret_fingerprint,
            target_worker_name,
            ..
        } => (
            Some(*expected_runtime_config_revision),
            Some(expected_runtime_config_revision_id.clone()),
            Some(*expected_token_revision),
            Some(expected_secret_fingerprint.clone()),
            target_worker_name.clone(),
        ),
        AccountCommandPayload::DeleteAccount {
            expected_runtime_config_revision_id,
            expected_runtime_config_revision,
            expected_token_revision,
            expected_secret_fingerprint,
            ..
        } => (
            *expected_runtime_config_revision,
            expected_runtime_config_revision_id.clone(),
            *expected_token_revision,
            expected_secret_fingerprint.clone(),
            None,
        ),
        AccountCommandPayload::TeeRollout {
            expected_runtime_config_revision_id,
            expected_runtime_config_revision,
            expected_token_revision,
            expected_secret_fingerprint,
            ..
        } => (
            Some(*expected_runtime_config_revision),
            Some(expected_runtime_config_revision_id.clone()),
            Some(*expected_token_revision),
            Some(expected_secret_fingerprint.clone()),
            None,
        ),
        AccountCommandPayload::SyncConfiguration { .. } => (None, None, None, None, None),
    };
    Ok(CommandIdentity {
        aggregate_key,
        local_account_id: local_id,
        account_key,
        credential_registration_id: payload.credential_registration_id().map(str::to_string),
        runtime_config_revision: runtime,
        runtime_config_revision_id: revision_id,
        token_revision: token,
        secret_fingerprint: fingerprint,
        target_worker_name: target,
    })
}

async fn update_intent_for_command(
    tx: &mut Transaction<'_, Any>,
    user_id: &str,
    payload: &AccountCommandPayload,
    identity: &CommandIdentity,
    now: u64,
) -> io::Result<()> {
    let Some(local_id) = identity.local_account_id.as_deref() else {
        return Ok(());
    };
    if matches!(payload, AccountCommandPayload::DeleteAccount { .. }) {
        sqlx::query("UPDATE local_account SET desired_intent='DELETE_REQUESTED',updated_at=? WHERE user_id=? AND local_account_id=?")
            .bind(to_i64(now)?).bind(user_id).bind(local_id).execute(&mut **tx).await.map_err(database_error)?;
        return Ok(());
    }
    let intent: Option<String> = sqlx::query_scalar(
        "SELECT desired_intent FROM local_account WHERE user_id=? AND local_account_id=?",
    )
    .bind(user_id)
    .bind(local_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(database_error)?;
    if intent
        .as_deref()
        .and_then(crate::domain::oauth_account::LocalAccountIntent::parse)
        == Some(crate::domain::oauth_account::LocalAccountIntent::DeleteRequested)
    {
        return Err(invalid_input("account deletion is pending"));
    }
    if matches!(payload, AccountCommandPayload::EnsureDeployed { .. }) {
        sqlx::query("UPDATE local_account SET desired_intent='ACTIVE',updated_at=? WHERE user_id=? AND local_account_id=?")
            .bind(to_i64(now)?).bind(user_id).bind(local_id).execute(&mut **tx).await.map_err(database_error)?;
    }
    Ok(())
}

fn command_matches(
    command: &AccountCommand,
    payload: &AccountCommandPayload,
    identity: &CommandIdentity,
) -> bool {
    command.command_type == payload.command_type()
        && command.runtime_config_revision_id == identity.runtime_config_revision_id
        && command.token_revision == identity.token_revision
        && command.target_worker_name == identity.target_worker_name
        && serde_json::to_value(&command.payload).ok() == serde_json::to_value(payload).ok()
}

const COMMAND_SELECT: &str =
    "SELECT command_id,command_type,aggregate_key,local_account_id,account_key_snapshot,
credential_registration_id_snapshot,runtime_config_revision,runtime_config_revision_id,
token_revision,secret_fingerprint,target_worker_name,CAST(payload_json AS CHAR) payload_text,
phase,recovery,attempt_count,next_attempt_at,claim_id,current_failure_attempt_id,created_at,updated_at FROM account_command";

fn command_select() -> &'static str {
    COMMAND_SELECT
}

async fn load_by_id(
    tx: &mut Transaction<'_, Any>,
    driver: PartnerStorageDriver,
    user_id: &str,
    id: &str,
) -> io::Result<Option<AccountCommand>> {
    let row = sqlx::query(&format!(
        "{} WHERE user_id=? AND command_id=?",
        command_select()
    ))
    .bind(user_id)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(database_error)?;
    match row {
        Some(row) => {
            let mut command = decode_command(row, driver)?;
            load_history(&mut **tx, driver, user_id, &mut command).await?;
            Ok(Some(command))
        }
        None => Ok(None),
    }
}

async fn load_active_for_type(
    tx: &mut Transaction<'_, Any>,
    driver: PartnerStorageDriver,
    user_id: &str,
    aggregate: &str,
    command_type: &str,
) -> io::Result<Option<AccountCommand>> {
    let lock = if driver == PartnerStorageDriver::Mysql {
        " FOR UPDATE"
    } else {
        ""
    };
    let row = sqlx::query(&format!("{} WHERE user_id=? AND aggregate_key=? AND command_type=? AND (phase IN ('QUEUED','RUNNING','WAITING') OR (command_type='ENSURE_DEPLOYED' AND phase='TERMINAL')) ORDER BY command_seq DESC LIMIT 1{lock}", command_select()))
        .bind(user_id).bind(aggregate).bind(command_type).fetch_optional(&mut **tx).await.map_err(database_error)?;
    match row {
        Some(row) => {
            let mut command = decode_command(row, driver)?;
            load_history(&mut **tx, driver, user_id, &mut command).await?;
            Ok(Some(command))
        }
        None => Ok(None),
    }
}

async fn load_latest_for_aggregate(
    tx: &mut Transaction<'_, Any>,
    driver: PartnerStorageDriver,
    user_id: &str,
    aggregate: &str,
) -> io::Result<Option<AccountCommand>> {
    let row = sqlx::query(&format!("{} WHERE user_id=? AND aggregate_key=? AND command_type='TEE_ROLLOUT' ORDER BY command_seq DESC LIMIT 1", command_select()))
        .bind(user_id).bind(aggregate).fetch_optional(&mut **tx).await.map_err(database_error)?;
    match row {
        Some(row) => {
            let mut command = decode_command(row, driver)?;
            load_history(&mut **tx, driver, user_id, &mut command).await?;
            Ok(Some(command))
        }
        None => Ok(None),
    }
}

async fn load_history(
    connection: &mut sqlx::AnyConnection,
    driver: PartnerStorageDriver,
    user_id: &str,
    command: &mut AccountCommand,
) -> io::Result<()> {
    let rows = sqlx::query("SELECT * FROM (SELECT attempt_id,attempt_number,outcome,started_at,finished_at,CAST(failure_json AS CHAR) failure_text,ROW_NUMBER() OVER (ORDER BY attempt_number DESC) AS position,MAX(CASE WHEN outcome IN ('WAITING','TERMINAL','LEASE_EXPIRED') THEN attempt_number END) OVER () AS recent_failure FROM account_command_attempt WHERE user_id=? AND command_id=?) history WHERE position<=64 OR attempt_number=recent_failure ORDER BY attempt_number DESC")
        .bind(user_id).bind(&command.command_id).fetch_all(&mut *connection).await.map_err(database_error)?;
    let mut attempts = Vec::with_capacity(rows.len());
    for row in rows.into_iter().rev() {
        let outcome_raw: String = row.try_get("outcome").map_err(database_error)?;
        let parsed_outcome =
            crate::domain::account_command::AccountCommandAttemptOutcome::parse(&outcome_raw);
        let failure = optional_text_named(&row, "failure_text", driver)?
            .map(|value| serde_json::from_str::<FailureRecord>(&value).map_err(json_error))
            .transpose()?;
        let failed = parsed_outcome.is_some_and(
            crate::domain::account_command::AccountCommandAttemptOutcome::is_failure,
        );
        attempts.push(OperationAttempt {
            attempt_id: row.try_get("attempt_id").map_err(database_error)?,
            operation_id: command.command_id.clone(),
            operation: command.command_type.as_str().to_string(),
            phase: crate::domain::account_command::PartnerOperationPhase::Execute
                .as_str()
                .into(),
            outcome: parsed_outcome
                .map(
                    crate::domain::account_command::AccountCommandAttemptOutcome::into_operation_outcome,
                )
                .unwrap_or(Outcome::Superseded),
            started_at: non_negative(row.try_get("started_at").map_err(database_error)?)?
                .saturating_mul(1000),
            finished_at: optional_non_negative(
                row.try_get("finished_at").map_err(database_error)?,
            )?
            .map(|value| value.saturating_mul(1000)),
            failure: failure.or_else(|| {
                failed.then(|| {
                    FailureRecord::new(
                        PartnerClientApiStatus::AccountCommandLegacyFailure
                            .descriptor()
                            .identity(),
                    )
                })
            }),
        });
    }
    command.operation_history.attempts = attempts;
    Ok(())
}

fn decode_command(row: AnyRow, driver: PartnerStorageDriver) -> io::Result<AccountCommand> {
    let phase_text: String = row.try_get("phase").map_err(database_error)?;
    let recovery_text: String = row.try_get("recovery").map_err(database_error)?;
    let command_type_text: String = row.try_get("command_type").map_err(database_error)?;
    let command_type = crate::domain::account_command::AccountCommandType::parse(&command_type_text)
        .ok_or_else(|| invalid_data(format!("invalid command type {command_type_text}")))?;
    let aggregate_key: String = row.try_get("aggregate_key").map_err(database_error)?;
    let local_account_id: Option<String> =
        row.try_get("local_account_id").map_err(database_error)?;
    let credential_registration_id: Option<String> = row
        .try_get("credential_registration_id_snapshot")
        .map_err(database_error)?;
    let runtime_config_revision = optional_non_negative(
        row.try_get("runtime_config_revision")
            .map_err(database_error)?,
    )?;
    let runtime_config_revision_id: Option<String> = row
        .try_get("runtime_config_revision_id")
        .map_err(database_error)?;
    let token_revision =
        optional_non_negative(row.try_get("token_revision").map_err(database_error)?)?;
    let secret_fingerprint: Option<String> =
        row.try_get("secret_fingerprint").map_err(database_error)?;
    let target_worker_name: Option<String> =
        row.try_get("target_worker_name").map_err(database_error)?;
    let payload: AccountCommandPayload =
        serde_json::from_str(&text_named(&row, "payload_text", driver)?).map_err(json_error)?;
    validate_command_snapshot(
        &payload,
        command_type,
        &aggregate_key,
        local_account_id.as_deref(),
        credential_registration_id.as_deref(),
        runtime_config_revision,
        runtime_config_revision_id.as_deref(),
        token_revision,
        secret_fingerprint.as_deref(),
        target_worker_name.as_deref(),
    )?;
    Ok(AccountCommand {
        command_id: row.try_get("command_id").map_err(database_error)?,
        command_type,
        aggregate_key,
        account_key: row
            .try_get("account_key_snapshot")
            .map_err(database_error)?,
        credential_registration_id,
        runtime_config_revision,
        runtime_config_revision_id,
        token_revision,
        target_worker_name,
        payload,
        phase: AccountCommandPhase::from_database(&phase_text)
            .ok_or_else(|| invalid_data(format!("invalid command phase {phase_text}")))?,
        recovery: AccountRecovery::from_database(&recovery_text)
            .ok_or_else(|| invalid_data(format!("invalid command recovery {recovery_text}")))?,
        attempt_count: u32::try_from(
            row.try_get::<i64, _>("attempt_count")
                .map_err(database_error)?,
        )
        .map_err(invalid_data)?,
        next_attempt_at: optional_non_negative(
            row.try_get("next_attempt_at").map_err(database_error)?,
        )?,
        claim_id: row.try_get("claim_id").map_err(database_error)?,
        operation_history: OperationHistory {
            current_failure_attempt_id: row
                .try_get("current_failure_attempt_id")
                .map_err(database_error)?,
            attempts: Vec::new(),
        },
        created_at: non_negative(row.try_get("created_at").map_err(database_error)?)?,
        updated_at: non_negative(row.try_get("updated_at").map_err(database_error)?)?,
    })
}

#[allow(clippy::too_many_arguments)]
fn validate_command_snapshot(
    payload: &AccountCommandPayload,
    command_type: crate::domain::account_command::AccountCommandType,
    aggregate_key: &str,
    local_account_id: Option<&str>,
    credential_registration_id: Option<&str>,
    runtime_config_revision: Option<u64>,
    runtime_config_revision_id: Option<&str>,
    token_revision: Option<u64>,
    secret_fingerprint: Option<&str>,
    target_worker_name: Option<&str>,
) -> io::Result<()> {
    let expected_aggregate = local_account_id.map_or_else(
        || {
            format!(
                "registration:{}",
                credential_registration_id.unwrap_or("missing")
            )
        },
        |id| format!("account:{id}"),
    );
    if command_type != payload.command_type() || aggregate_key != expected_aggregate {
        return Err(invalid_data(
            "account command identity snapshot does not match payload",
        ));
    }
    let valid = match payload {
        AccountCommandPayload::EnsureDeployed {
            local_account_id: payload_local,
            expected_runtime_config_revision_id,
            expected_runtime_config_revision,
            expected_token_revision,
            expected_secret_fingerprint,
            target_worker_name: expected_target,
            ..
        } => {
            local_account_id == Some(payload_local.as_str())
                && credential_registration_id.is_none()
                && runtime_config_revision == Some(*expected_runtime_config_revision)
                && runtime_config_revision_id == Some(expected_runtime_config_revision_id.as_str())
                && token_revision == Some(*expected_token_revision)
                && secret_fingerprint == Some(expected_secret_fingerprint.as_str())
                && target_worker_name == expected_target.as_deref()
        }
        AccountCommandPayload::DeleteAccount {
            local_account_id: payload_local,
            credential_registration_id: payload_registration,
            account_purpose,
            expected_runtime_config_revision_id,
            expected_runtime_config_revision,
            expected_token_revision,
            expected_secret_fingerprint,
        } => {
            matches!(
                account_purpose,
                primerouter_core::account::AccountPurpose::Standard
                    | primerouter_core::account::AccountPurpose::Moderation
            ) && local_account_id == payload_local.as_deref()
                && credential_registration_id == Some(payload_registration.as_str())
                && runtime_config_revision == *expected_runtime_config_revision
                && runtime_config_revision_id == expected_runtime_config_revision_id.as_deref()
                && token_revision == *expected_token_revision
                && secret_fingerprint == expected_secret_fingerprint.as_deref()
                && target_worker_name.is_none()
        }
        AccountCommandPayload::SyncConfiguration {
            credential_registration_id: payload_registration,
            account_purpose: _,
            ..
        } => {
            credential_registration_id == Some(payload_registration.as_str())
                && runtime_config_revision.is_none()
                && runtime_config_revision_id.is_none()
                && token_revision.is_none()
                && secret_fingerprint.is_none()
                && target_worker_name.is_none()
        }
        AccountCommandPayload::TeeRollout {
            local_account_id: payload_local,
            credential_registration_id: payload_registration,
            expected_runtime_config_revision_id,
            expected_runtime_config_revision,
            expected_token_revision,
            expected_secret_fingerprint,
            ..
        } => {
            local_account_id == Some(payload_local.as_str())
                && credential_registration_id == Some(payload_registration.as_str())
                && runtime_config_revision == Some(*expected_runtime_config_revision)
                && runtime_config_revision_id == Some(expected_runtime_config_revision_id.as_str())
                && token_revision == Some(*expected_token_revision)
                && secret_fingerprint == Some(expected_secret_fingerprint.as_str())
                && target_worker_name.is_none()
        }
    };
    if !valid {
        return Err(invalid_data(
            "account command snapshot does not match payload",
        ));
    }
    Ok(())
}

fn decode_account_configuration_intent(
    row: AnyRow,
    driver: PartnerStorageDriver,
) -> io::Result<StoredAccountConfigurationIntent> {
    let private_space_ids_json = optional_text_named(&row, "private_space_ids_text", driver)?;
    Ok(StoredAccountConfigurationIntent {
        routing_enabled: integer_bool(row.try_get("routing_enabled").map_err(database_error)?)?,
        public_route_enabled: integer_bool(
            row.try_get("public_route_enabled")
                .map_err(database_error)?,
        )?,
        account_display_name: row
            .try_get("account_display_name")
            .map_err(database_error)?,
        private_space_ids: private_space_ids_json
            .map(|value| serde_json::from_str(&value).map_err(json_error))
            .transpose()?
            .unwrap_or_default(),
    })
}

#[allow(clippy::too_many_arguments)]
async fn finish_command(
    tx: &mut Transaction<'_, Any>,
    user_id: &str,
    id: &str,
    claim: &str,
    executor: &str,
    phase: AccountCommandPhase,
    recovery: AccountRecovery,
    next: Option<u64>,
    failure: Option<FailureRecord>,
    now: u64,
) -> io::Result<bool> {
    let attempt_id: Option<String> = sqlx::query_scalar("SELECT attempt_id FROM account_command_attempt WHERE user_id=? AND command_id=? AND claim_id=? AND outcome='RUNNING'")
        .bind(user_id).bind(id).bind(claim).fetch_optional(&mut **tx).await.map_err(database_error)?;
    let completed = matches!(
        phase,
        AccountCommandPhase::Succeeded
            | AccountCommandPhase::Superseded
            | AccountCommandPhase::Cancelled
            | AccountCommandPhase::Terminal
    )
    .then_some(to_i64(now)?);
    let failure_json = failure
        .map(|record| {
            record.context(OperationContext {
                operation: crate::domain::account_command::PartnerOperationKind::AccountCommand
                    .as_str()
                    .into(),
                phase: Some(phase.database_value().into()),
                request_id: None,
                attempt_id: attempt_id.clone(),
            })
        })
        .map(|record| serde_json::to_string(&record))
        .transpose()
        .map_err(json_error)?;
    let current_failure = if failure_json.is_some() {
        attempt_id.as_deref()
    } else {
        None
    };
    let updated = sqlx::query("UPDATE account_command SET phase=?,recovery=?,next_attempt_at=?,claim_id=NULL,executor_instance_id=NULL,lease_expires_at=NULL,current_failure_attempt_id=?,completed_at=?,updated_at=? WHERE user_id=? AND command_id=? AND phase='RUNNING' AND claim_id=? AND executor_instance_id=?")
        .bind(phase.database_value()).bind(recovery.database_value()).bind(optional_i64(next)?)
        .bind(current_failure).bind(completed).bind(to_i64(now)?).bind(user_id).bind(id).bind(claim).bind(executor)
        .execute(&mut **tx).await.map_err(database_error)?.rows_affected();
    if updated == 1 {
        sqlx::query("UPDATE account_command_attempt SET outcome=?,recovery=?,failure_json=?,retry_at=?,finished_at=? WHERE user_id=? AND command_id=? AND claim_id=? AND outcome='RUNNING'")
            .bind(phase.database_value()).bind(recovery.database_value()).bind(failure_json).bind(optional_i64(next)?).bind(to_i64(now)?)
            .bind(user_id).bind(id).bind(claim).execute(&mut **tx).await.map_err(database_error)?;
    }
    if updated == 1 {
        prune_command_attempts(tx, user_id, id).await?;
    }
    Ok(updated == 1)
}

async fn apply_command_success(
    tx: &mut Transaction<'_, Any>,
    driver: PartnerStorageDriver,
    user_id: &str,
    id: &str,
    now: u64,
) -> io::Result<()> {
    let Some(payload) = load_by_id(tx, driver, user_id, id)
        .await?
        .map(|value| value.payload)
    else {
        return Ok(());
    };
    match payload {
        AccountCommandPayload::SyncConfiguration {
            credential_registration_id,
            desired_revision,
            ..
        } => {
            sqlx::query("UPDATE account_configuration_intent SET applied_revision=CASE WHEN applied_revision<? THEN ? ELSE applied_revision END,updated_at=? WHERE user_id=? AND credential_registration_id=?")
                .bind(to_i64(desired_revision)?).bind(to_i64(desired_revision)?).bind(to_i64(now)?)
                .bind(user_id).bind(credential_registration_id).execute(&mut **tx).await.map_err(database_error)?;
        }
        AccountCommandPayload::DeleteAccount {
            credential_registration_id,
            ..
        } => {
            sqlx::query(
                "DELETE FROM account_configuration_intent
                 WHERE user_id=? AND credential_registration_id=?",
            )
            .bind(user_id)
            .bind(credential_registration_id)
            .execute(&mut **tx)
            .await
            .map_err(database_error)?;
        }
        AccountCommandPayload::EnsureDeployed { .. } | AccountCommandPayload::TeeRollout { .. } => {
        }
    }
    Ok(())
}

async fn supersede_queued(
    tx: &mut Transaction<'_, Any>,
    user_id: &str,
    id: &str,
    now: u64,
) -> io::Result<()> {
    sqlx::query("UPDATE account_command SET phase='SUPERSEDED',recovery='RELAY_RECONCILIATION',next_attempt_at=NULL,completed_at=?,updated_at=? WHERE user_id=? AND command_id=? AND phase IN ('QUEUED','WAITING')")
        .bind(to_i64(now)?).bind(to_i64(now)?).bind(user_id).bind(id)
        .execute(&mut **tx).await.map(|_| ()).map_err(database_error)
}

async fn supersede_all_queued(
    tx: &mut Transaction<'_, Any>,
    user_id: &str,
    aggregate: &str,
    now: u64,
) -> io::Result<()> {
    sqlx::query("UPDATE account_command SET phase='SUPERSEDED',recovery='RELAY_RECONCILIATION',next_attempt_at=NULL,completed_at=?,updated_at=? WHERE user_id=? AND aggregate_key=? AND phase IN ('QUEUED','WAITING')")
        .bind(to_i64(now)?).bind(to_i64(now)?).bind(user_id).bind(aggregate)
        .execute(&mut **tx).await.map(|_| ()).map_err(database_error)
}

async fn supersede_prior_for_type(
    tx: &mut Transaction<'_, Any>,
    user_id: &str,
    aggregate: &str,
    command_type: &str,
    now: u64,
) -> io::Result<()> {
    sqlx::query(
        "UPDATE account_command
         SET phase='SUPERSEDED',recovery='RELAY_RECONCILIATION',next_attempt_at=NULL,
             completed_at=?,updated_at=?
         WHERE user_id=? AND aggregate_key=? AND command_type=?
           AND phase IN ('QUEUED','WAITING','TERMINAL')",
    )
    .bind(to_i64(now)?)
    .bind(to_i64(now)?)
    .bind(user_id)
    .bind(aggregate)
    .bind(command_type)
    .execute(&mut **tx)
    .await
    .map(|_| ())
    .map_err(database_error)
}

async fn expire_leases(tx: &mut Transaction<'_, Any>, user_id: &str, now: u64) -> io::Result<()> {
    let failure = FailureRecord::new(
        PartnerClientApiStatus::AccountCommandLeaseExpired
            .descriptor()
            .identity(),
    );
    let failure_json = serde_json::to_string(&failure).map_err(json_error)?;
    sqlx::query("UPDATE account_command_attempt SET outcome='LEASE_EXPIRED',recovery='TIMER',failure_json=?,retry_at=?,finished_at=? WHERE user_id=? AND claim_id IN (SELECT claim_id FROM account_command WHERE user_id=? AND phase='RUNNING' AND lease_expires_at<=?) AND outcome='RUNNING'")
        .bind(failure_json).bind(to_i64(now)?).bind(to_i64(now)?).bind(user_id).bind(user_id).bind(to_i64(now)?)
        .execute(&mut **tx).await.map_err(database_error)?;
    sqlx::query("UPDATE account_command SET current_failure_attempt_id=(SELECT attempt_id FROM account_command_attempt a WHERE a.user_id=account_command.user_id AND a.claim_id=account_command.claim_id),phase='WAITING',recovery='TIMER',next_attempt_at=?,claim_id=NULL,executor_instance_id=NULL,lease_expires_at=NULL,updated_at=? WHERE user_id=? AND phase='RUNNING' AND lease_expires_at<=?")
        .bind(to_i64(now)?).bind(to_i64(now)?).bind(user_id).bind(to_i64(now)?)
        .execute(&mut **tx).await.map(|_| ()).map_err(database_error)
}

async fn prune_command_attempts(
    tx: &mut Transaction<'_, Any>,
    user_id: &str,
    id: &str,
) -> io::Result<()> {
    sqlx::query("DELETE FROM account_command_attempt WHERE user_id=? AND command_id=? AND attempt_id IN (SELECT attempt_id FROM (SELECT attempt_id,attempt_number,ROW_NUMBER() OVER (ORDER BY attempt_number DESC) AS position,MAX(CASE WHEN failure_json IS NOT NULL OR outcome IN ('WAITING','TERMINAL','LEASE_EXPIRED') THEN attempt_number END) OVER () AS recent_failure FROM account_command_attempt WHERE user_id=? AND command_id=? AND outcome!='RUNNING') retained WHERE position>64 AND (recent_failure IS NULL OR attempt_number!=recent_failure))")
        .bind(user_id).bind(id).bind(user_id).bind(id).execute(&mut **tx).await.map_err(database_error)?;
    Ok(())
}

// Field selection belongs to unapplied intent, even if its last attempt failed.
// Keep that command until the intent is applied or deleted.
const PRESERVE_UNAPPLIED_CONFIGURATION: &str = "AND NOT (
        command_type='SYNC_CONFIGURATION' AND EXISTS (
            SELECT 1 FROM account_configuration_intent intent
            WHERE intent.user_id=account_command.user_id
              AND intent.credential_registration_id=account_command.credential_registration_id_snapshot
              AND intent.desired_revision>intent.applied_revision
              AND intent.desired_revision=CAST(JSON_EXTRACT(account_command.payload_json,'$.desired_revision') AS SIGNED)
        ))";

pub(crate) async fn prune_startup_terminal_history(
    tx: &mut Transaction<'_, Any>,
    now: u64,
) -> io::Result<()> {
    let cutoff = to_i64(now.saturating_sub(TERMINAL_RETENTION_SECONDS))?;
    sqlx::query(&format!(
        "DELETE FROM account_command
         WHERE phase IN ('SUCCEEDED','SUPERSEDED','CANCELLED','TERMINAL')
           AND COALESCE(completed_at, updated_at) < ? {PRESERVE_UNAPPLIED_CONFIGURATION}"
    ))
    .bind(cutoff)
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    sqlx::query(
        "DELETE FROM account_command_attempt
         WHERE outcome IN ('SUCCEEDED','WAITING','SUPERSEDED','CANCELLED','TERMINAL','LEASE_EXPIRED')
           AND finished_at IS NOT NULL
           AND finished_at < ?
           AND NOT EXISTS (
               SELECT 1 FROM account_command c
               WHERE c.user_id = account_command_attempt.user_id
                 AND c.command_id = account_command_attempt.command_id
                 AND c.current_failure_attempt_id = account_command_attempt.attempt_id
           )",
    )
    .bind(cutoff)
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    Ok(())
}

async fn prune_terminal_commands(
    tx: &mut Transaction<'_, Any>,
    user_id: &str,
    now: u64,
) -> io::Result<()> {
    sqlx::query(&format!("DELETE FROM account_command WHERE user_id=? AND phase IN ('SUCCEEDED','SUPERSEDED','CANCELLED','TERMINAL') AND completed_at<? {PRESERVE_UNAPPLIED_CONFIGURATION}"))
        .bind(user_id).bind(to_i64(now.saturating_sub(TERMINAL_RETENTION_SECONDS))?)
        .execute(&mut **tx).await.map_err(database_error)?;
    let stale: Vec<String> = sqlx::query_scalar(&format!("SELECT command_id FROM account_command WHERE user_id=? AND phase IN ('SUCCEEDED','SUPERSEDED','CANCELLED','TERMINAL') {PRESERVE_UNAPPLIED_CONFIGURATION} ORDER BY command_seq DESC LIMIT 100000 OFFSET ?"))
        .bind(user_id).bind(TERMINAL_COMMAND_LIMIT as i64).fetch_all(&mut **tx).await.map_err(database_error)?;
    for id in stale {
        sqlx::query("DELETE FROM account_command WHERE user_id=? AND command_id=?")
            .bind(user_id)
            .bind(id)
            .execute(&mut **tx)
            .await
            .map_err(database_error)?;
    }
    Ok(())
}

fn executor_instance_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| Uuid::now_v7().to_string())
}

fn bool_integer(value: bool) -> i64 {
    i64::from(value)
}
fn integer_bool(value: i64) -> io::Result<bool> {
    match value {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(invalid_data("database boolean must be 0 or 1")),
    }
}
fn to_i64(value: u64) -> io::Result<i64> {
    i64::try_from(value).map_err(invalid_data)
}
fn optional_i64(value: Option<u64>) -> io::Result<Option<i64>> {
    value.map(to_i64).transpose()
}
fn non_negative(value: i64) -> io::Result<u64> {
    u64::try_from(value).map_err(invalid_data)
}
fn optional_non_negative(value: Option<i64>) -> io::Result<Option<u64>> {
    value.map(non_negative).transpose()
}

fn text_named(row: &AnyRow, name: &str, driver: PartnerStorageDriver) -> io::Result<String> {
    match driver {
        PartnerStorageDriver::Sqlite => row.try_get(name).map_err(database_error),
        PartnerStorageDriver::Mysql => {
            String::from_utf8(row.try_get::<Vec<u8>, _>(name).map_err(database_error)?)
                .map_err(invalid_data)
        }
    }
}

fn optional_text_named(
    row: &AnyRow,
    name: &str,
    driver: PartnerStorageDriver,
) -> io::Result<Option<String>> {
    match driver {
        PartnerStorageDriver::Sqlite => row.try_get(name).map_err(database_error),
        PartnerStorageDriver::Mysql => row
            .try_get::<Option<Vec<u8>>, _>(name)
            .map_err(database_error)?
            .map(|bytes| String::from_utf8(bytes).map_err(invalid_data))
            .transpose(),
    }
}

fn invalid_input(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}
fn invalid_data(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}
fn database_error(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::other(error)
}
fn json_error(error: serde_json::Error) -> io::Error {
    invalid_data(error)
}
