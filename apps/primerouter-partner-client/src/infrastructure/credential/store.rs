use std::io;
use std::path::PathBuf;

use primerouter_trust::PartnerCredentialRefreshResultPayload;
use serde::{Deserialize, Serialize};
use sqlx::any::AnyRow;
use sqlx::{Any, Row, Transaction};
use uuid::Uuid;

use crate::application::config::PartnerStorageDriver;
use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::credential_key::{
    CredentialKind, credential_display_hint, credential_identity, credential_kind,
    credential_secret_fingerprint, normalize_request_expiry, partner_llm_account_key,
    upstream_account_id_from_request,
};
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError};
use crate::domain::local_login::{LocalLoginAccountSource, LocalLoginProvider};
use crate::domain::oauth_account::{
    CredentialImportRecovery, LocalAccountIntent, OAuthAccountView, RuntimeConfigRevisionAction,
    StoredOAuthAccount,
};
use primerouter_core::account::{AccountPurpose, PartnerAccountKeyType};
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::partner_llm_account::{
    PartnerAccountRegistrationState, PartnerCredentialBindingStatus, PartnerLlmAccountResponse,
};
use crate::domain::provisioning::{auth_mode_from_request, auth_mode_wire_name};
use crate::domain::text::non_empty_optional;
use crate::infrastructure::database::PartnerDatabase;
use crate::ports::local_login::LocalLoginRepository;

const ACCOUNT_SELECT: &str = "SELECT
            a.local_account_id,
            a.account_key,
            a.llm_provider_code,
            a.channel_id,
            a.channel_code,
            a.upstream_account_id,
            a.provider_account_id,
            a.email,
            a.display_name,
            a.desired_intent,
            a.updated_at,
            CAST(c.credential_json AS CHAR) AS credential_json_text,
            c.auth_mode,
            c.credential_identity,
            c.credential_identity_type,
            c.secret_fingerprint,
            c.runtime_config_revision,
            c.runtime_config_revision_id,
            c.revision_action,
            c.access_token_expires_at,
            c.last_refresh_at,
            r.credential_registration_id,
            r.accepted_runtime_config_revision,
            b.binding_id,
            b.attested_worker_generation,
            a.created_at,
            p.proxy_id,
            p.display_name AS proxy_display_name,
            p.protocol AS proxy_protocol,
            p.host AS proxy_host,
            p.port AS proxy_port,
            p.username AS proxy_username,
            CAST(p.password AS CHAR) AS proxy_password,
            p.expires_at AS proxy_expires_at,
            p.fallback_mode AS proxy_fallback_mode,
            p.fallback_proxy_id AS proxy_fallback_proxy_id,
            fp.display_name AS fallback_proxy_display_name,
            fp.protocol AS fallback_proxy_protocol,
            fp.host AS fallback_proxy_host,
            fp.port AS fallback_proxy_port,
            fp.username AS fallback_proxy_username,
            CAST(fp.password AS CHAR) AS fallback_proxy_password,
            fp.expires_at AS fallback_proxy_expires_at,
            fp.fallback_mode AS fallback_proxy_fallback_mode,
            c.token_revision AS credential_token_revision,
            a.account_purpose,
            a.moderation_model,
            a.target_worker_name,
            CAST(a.allowed_upstream_domains_json AS CHAR) AS allowed_upstream_domains_json,
            COALESCE(a.allowed_upstream_domains_exact, 0) AS allowed_upstream_domains_exact
     FROM local_account a
     JOIN local_account_credential c
       ON c.user_id = a.user_id AND c.local_account_id = a.local_account_id
     LEFT JOIN relay_credential_registration r
       ON r.user_id = a.user_id AND r.local_account_id = a.local_account_id
     LEFT JOIN attested_worker_binding_snapshot b
       ON b.user_id = a.user_id
      AND b.credential_registration_id = r.credential_registration_id
     LEFT JOIN local_account_proxy_binding pb
       ON pb.user_id = a.user_id AND pb.local_account_id = a.local_account_id
     LEFT JOIN partner_proxy p
       ON p.user_id = pb.user_id AND p.proxy_id = pb.proxy_id
     LEFT JOIN partner_proxy fp
       ON fp.user_id = p.user_id AND fp.proxy_id = p.fallback_proxy_id";

fn account_select(driver: PartnerStorageDriver) -> String {
    let _ = driver;
    ACCOUNT_SELECT.to_string()
}

#[derive(Clone)]
pub struct OAuthAccountStore {
    database: PartnerDatabase,
    user_id: String,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum RemoteRefreshCommit {
    Applied,
    AlreadyApplied,
}

impl OAuthAccountStore {
    pub fn load(database: &PartnerDatabase, config: &PartnerClientContext) -> io::Result<Self> {
        if config.user_id.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "authenticated user id is required",
            ));
        }
        Ok(Self {
            database: database.clone(),
            user_id: config.user_id.clone(),
        })
    }

    pub fn views(&self) -> io::Result<Vec<OAuthAccountView>> {
        let mut views: Vec<OAuthAccountView> = self
            .accounts()?
            .iter()
            .map(StoredOAuthAccount::view)
            .collect::<io::Result<_>>()?;
        if views.iter().all(|view| {
            view.refresh_owner != primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
        }) {
            return Ok(views);
        }
        let bindings = self
            .database
            .bindings(&self.user_id)
            .map_err(partner_client_input_error)?;
        for view in &mut views {
            if view.refresh_owner
                != primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
            {
                continue;
            }
            let matching = |binding: &&crate::domain::local_login::LocalLoginBinding| {
                binding.account_key == view.account_key
                    && matches!(
                        (binding.provider, view.auth_mode.as_deref()),
                        (LocalLoginProvider::Codex, Some("codex"))
                            | (
                                LocalLoginProvider::Claude | LocalLoginProvider::ClaudeDesktop,
                                Some("claudeOAuth")
                            )
                            | (LocalLoginProvider::Antigravity, Some("antigravity_oauth"))
                            | (LocalLoginProvider::Kiro, Some("kiroCpaOAuth"))
                    )
            };
            view.local_login = bindings
                .iter()
                .find(|binding| binding.enabled && matching(binding))
                .or_else(|| bindings.iter().find(matching))
                .map(|binding| LocalLoginAccountSource {
                    provider: binding.provider,
                    enabled: binding.enabled,
                    status: binding.status.clone(),
                });
        }
        Ok(views)
    }

    pub fn changed_view(
        &self,
        change: &crate::domain::partner_llm_account::PartnerAccountChange,
    ) -> io::Result<Option<OAuthAccountView>> {
        let account = if let Some(id) = &change.local_account_id {
            self.account_by_id(id)?
        } else if let Some(key) = &change.account_key {
            self.account(key)?
        } else if let Some(id) = &change.credential_registration_id {
            let runner = self.database.clone();
            let database = self.database.clone();
            let user_id = self.user_id.clone();
            let id = id.clone();
            runner.execute_blocking(async move {
                let row = sqlx::query(&format!(
                    "{} WHERE a.user_id = ? AND r.credential_registration_id = ?",
                    account_select(database.driver())
                ))
                .bind(user_id)
                .bind(id)
                .fetch_optional(database.pool())
                .await
                .map_err(database_error)?;
                row.map(|row| decode_account(row, database.driver()))
                    .transpose()
            })?
        } else {
            None
        };
        let Some(account) = account else {
            return Ok(None);
        };
        let mut view = account.view()?;
        if view.refresh_owner == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient {
            let bindings = self
                .database
                .bindings(&self.user_id)
                .map_err(partner_client_input_error)?;
            let matching = |binding: &&crate::domain::local_login::LocalLoginBinding| {
                binding.account_key == view.account_key
                    && matches!(
                        (binding.provider, view.auth_mode.as_deref()),
                        (LocalLoginProvider::Codex, Some("codex"))
                            | (
                                LocalLoginProvider::Claude | LocalLoginProvider::ClaudeDesktop,
                                Some("claudeOAuth")
                            )
                            | (LocalLoginProvider::Antigravity, Some("antigravity_oauth"))
                            | (LocalLoginProvider::Kiro, Some("kiroCpaOAuth"))
                    )
            };
            view.local_login = bindings
                .iter()
                .find(|binding| binding.enabled && matching(binding))
                .or_else(|| bindings.iter().find(matching))
                .map(|binding| LocalLoginAccountSource {
                    provider: binding.provider,
                    enabled: binding.enabled,
                    status: binding.status.clone(),
                });
        }
        Ok(Some(view))
    }

    pub fn accounts(&self) -> io::Result<Vec<StoredOAuthAccount>> {
        let runner = self.database.clone();
        let database = self.database.clone();
        let user_id = self.user_id.clone();
        runner.execute_blocking(async move {
            let rows = sqlx::query(&format!(
                "{} WHERE a.user_id = ? ORDER BY a.updated_at, a.account_key",
                account_select(database.driver())
            ))
            .bind(user_id)
            .fetch_all(database.pool())
            .await
            .map_err(database_error)?;
            rows.into_iter()
                .map(|row| decode_account(row, database.driver()))
                .collect()
        })
    }

    pub fn account(&self, account_key: &str) -> io::Result<Option<StoredOAuthAccount>> {
        self.load_account(account_key.to_string(), false)
    }

    pub(crate) fn set_target_worker_name(
        &self,
        account_key: &str,
        target_worker_name: Option<&str>,
        now_unix: u64,
    ) -> io::Result<()> {
        let target = target_worker_name
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let runner = self.database.clone();
        let database = self.database.clone();
        let user_id = self.user_id.clone();
        let account_key = account_key.to_string();
        runner.execute_blocking(async move {
            let updated = sqlx::query(
                "UPDATE local_account SET target_worker_name=?,updated_at=?
                 WHERE user_id=? AND account_key=?",
            )
            .bind(target)
            .bind(to_i64(now_unix)?)
            .bind(user_id)
            .bind(account_key)
            .execute(database.pool())
            .await
            .map_err(database_error)?;
            if updated.rows_affected() != 1 {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "saved account was not found",
                ));
            }
            Ok(())
        })
    }

    pub(crate) fn apply_remote_refresh_result(
        &mut self,
        mut payload: PartnerCredentialRefreshResultPayload,
        now_unix: u64,
    ) -> io::Result<RemoteRefreshCommit> {
        let user_id = self.user_id.clone();
        let runner = self.database.clone();
        let database = self.database.clone();
        runner.execute_blocking(async move {
            let mut transaction = database.begin_write().await?;
            let local_account_id: String = sqlx::query_scalar(
                "SELECT r.local_account_id
                 FROM relay_credential_registration r
                 JOIN attested_worker_binding_snapshot b
                   ON b.user_id = r.user_id
                  AND b.credential_registration_id = r.credential_registration_id
                 WHERE r.user_id = ?
                   AND r.credential_registration_id = ?
                   AND b.binding_id = ?
                   AND b.runtime_config_revision = ?
                   AND b.attested_worker_generation = ?",
            )
            .bind(&user_id)
            .bind(&payload.credential_registration_id)
            .bind(&payload.binding_id)
            .bind(to_i64(payload.runtime_config_revision)?)
            .bind(to_i64(payload.attested_worker_generation)?)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(database_error)?
            .ok_or_else(|| {
                invalid_data("credential refresh result does not match the local binding")
            })?;
            let mut current = load_account_from_transaction(
                &mut transaction,
                database.driver(),
                &user_id,
                &local_account_id,
                true,
                true,
            )
            .await?
            .ok_or_else(|| invalid_data("credential refresh result account is missing"))?;
            if current.desired_intent == LocalAccountIntent::DeleteRequested {
                return Err(invalid_data(
                    "credential refresh result targets an account pending deletion",
                ));
            }
            if current.token_revision == payload.token_revision {
                if current.credential.access_token != payload.access_token
                    || current.credential.refresh_token != payload.refresh_token
                    || current.credential.id_token != payload.id_token
                    || current.access_token_expires_at_unix != payload.access_token_expires_at_unix
                {
                    return Err(invalid_data(
                        "credential refresh token revision conflicts with local token material",
                    ));
                }
                transaction.commit().await.map_err(database_error)?;
                return Ok(RemoteRefreshCommit::AlreadyApplied);
            }
            if current.runtime_config_revision != payload.runtime_config_revision
                || current.token_revision != payload.previous_token_revision
                || current.active_binding_id.as_deref() != Some(payload.binding_id.as_str())
                || current.attested_worker_generation != Some(payload.attested_worker_generation)
                || payload.token_revision != payload.previous_token_revision.saturating_add(1)
            {
                return Err(invalid_data(
                    "credential refresh result failed the local revision fence",
                ));
            }
            current.credential.access_token = std::mem::take(&mut payload.access_token);
            if let Some(refresh_token) = payload.refresh_token.take() {
                current.credential.refresh_token = Some(refresh_token);
            }
            if let Some(id_token) = payload.id_token.take() {
                current.credential.id_token = Some(id_token);
            }
            current.credential.access_token_expires_at_unix =
                Some(payload.access_token_expires_at_unix);
            current
                .credential
                .sync_cpa_auth_json_tokens(payload.access_token_expires_at_unix);
            current.access_token_expires_at_unix = payload.access_token_expires_at_unix;
            current.token_revision = payload.token_revision;
            current.last_refresh_unix = Some(now_unix);
            current.updated_at_unix = now_unix;
            current.secret_fingerprint = credential_secret_fingerprint(&current.credential);
            persist_account(&mut transaction, &user_id, &current).await?;
            transaction.commit().await.map_err(database_error)?;
            Ok(RemoteRefreshCommit::Applied)
        })
    }

    pub(crate) fn sync_remote_active_bindings(
        &mut self,
        remote_accounts: &[PartnerLlmAccountResponse],
        client_instance_id: &str,
        now_unix: u64,
    ) -> io::Result<usize> {
        let candidates: Vec<(String, u64, String, u64)> = remote_accounts
            .iter()
            .filter_map(|remote| {
                if !remote
                    .partner_instance_id
                    .eq_ignore_ascii_case(client_instance_id)
                    || remote.registration_status != PartnerAccountRegistrationState::Active
                    || remote.binding_status != Some(PartnerCredentialBindingStatus::Loaded)
                {
                    return None;
                }
                let binding_id = non_empty(remote.active_binding_id.as_deref())?;
                let generation = remote.attested_worker_generation?;
                Some((
                    remote.credential_registration_id.clone(),
                    remote.runtime_config_revision,
                    binding_id.to_string(),
                    generation,
                ))
            })
            .collect();
        if candidates.is_empty() {
            return Ok(0);
        }
        let user_id = self.user_id.clone();
        let runner = self.database.clone();
        let database = self.database.clone();
        runner.execute_blocking(async move {
            let mut transaction = database.begin_write().await?;
            let mut updated = 0usize;
            for (registration_id, runtime_config_revision, binding_id, generation) in candidates {
                let Some(local_account_id): Option<String> = sqlx::query_scalar(
                    "SELECT local_account_id FROM relay_credential_registration
                     WHERE user_id = ? AND credential_registration_id = ?",
                )
                .bind(&user_id)
                .bind(&registration_id)
                .fetch_optional(&mut *transaction)
                .await
                .map_err(database_error)?
                else {
                    continue;
                };
                let Some(mut current) = load_account_from_transaction(
                    &mut transaction,
                    database.driver(),
                    &user_id,
                    &local_account_id,
                    true,
                    true,
                )
                .await?
                else {
                    continue;
                };
                if current.desired_intent != LocalAccountIntent::Active
                    || current.runtime_config_revision != runtime_config_revision
                {
                    continue;
                }
                if current.active_binding_id.as_deref() == Some(binding_id.as_str())
                    && current.attested_worker_generation == Some(generation)
                    && current.deployment_accepted
                {
                    continue;
                }
                current.active_binding_id = Some(binding_id);
                current.attested_worker_generation = Some(generation);
                current.deployment_accepted = true;
                current.updated_at_unix = now_unix;
                persist_account(&mut transaction, &user_id, &current).await?;
                updated += 1;
            }
            transaction.commit().await.map_err(database_error)?;
            Ok(updated)
        })
    }

    pub(crate) fn apply_bootstrap_refresh_result(
        &mut self,
        account_key: &str,
        mut payload: PartnerCredentialRefreshResultPayload,
        expected_secret_fingerprint: &str,
        expected_runtime_config_revision_id: &str,
        now_unix: u64,
    ) -> io::Result<RemoteRefreshCommit> {
        let user_id = self.user_id.clone();
        let runner = self.database.clone();
        let database = self.database.clone();
        let account_key = account_key.to_string();
        let expected_secret_fingerprint = expected_secret_fingerprint.to_string();
        let expected_runtime_config_revision_id = expected_runtime_config_revision_id.to_string();
        runner.execute_blocking(async move {
            let mut transaction = database.begin_write().await?;
            let mut current = load_account_from_transaction(
                &mut transaction,
                database.driver(),
                &user_id,
                &account_key,
                false,
                true,
            )
            .await?
            .ok_or_else(|| io::Error::other("bootstrap refresh result account is missing"))?;
            if current.desired_intent != LocalAccountIntent::Active
                || current.runtime_config_revision != payload.runtime_config_revision
                || current.runtime_config_revision_id != expected_runtime_config_revision_id
                || current.token_revision != payload.token_revision
                || payload.previous_token_revision != 0
            {
                return Err(io::Error::other(
                    "bootstrap refresh result failed the local revision fence",
                ));
            }
            if current.credential.access_token == payload.access_token
                && payload
                    .refresh_token
                    .as_ref()
                    .is_none_or(|value| current.credential.refresh_token.as_ref() == Some(value))
                && payload
                    .id_token
                    .as_ref()
                    .is_none_or(|value| current.credential.id_token.as_ref() == Some(value))
                && current.access_token_expires_at_unix == payload.access_token_expires_at_unix
            {
                transaction.commit().await.map_err(database_error)?;
                return Ok(RemoteRefreshCommit::AlreadyApplied);
            }
            if current.secret_fingerprint != expected_secret_fingerprint {
                return Err(io::Error::other(
                    "bootstrap refresh result conflicts with existing local token material",
                ));
            }
            current.credential.access_token = std::mem::take(&mut payload.access_token);
            if let Some(refresh_token) = payload.refresh_token.take() {
                current.credential.refresh_token = Some(refresh_token);
            }
            if let Some(id_token) = payload.id_token.take() {
                current.credential.id_token = Some(id_token);
            }
            current.credential.access_token_expires_at_unix =
                Some(payload.access_token_expires_at_unix);
            current
                .credential
                .sync_cpa_auth_json_tokens(payload.access_token_expires_at_unix);
            current.access_token_expires_at_unix = payload.access_token_expires_at_unix;
            current.last_refresh_unix = Some(now_unix);
            current.updated_at_unix = now_unix;
            current.secret_fingerprint = credential_secret_fingerprint(&current.credential);
            persist_account(&mut transaction, &user_id, &current).await?;
            transaction.commit().await.map_err(database_error)?;
            Ok(RemoteRefreshCommit::Applied)
        })
    }

    pub(crate) fn apply_rollout_bootstrap_refresh_result(
        &mut self,
        mut payload: PartnerCredentialRefreshResultPayload,
        expected_secret_fingerprint: &str,
        expected_runtime_config_revision_id: &str,
        now_unix: u64,
    ) -> io::Result<RemoteRefreshCommit> {
        let user_id = self.user_id.clone();
        let runner = self.database.clone();
        let database = self.database.clone();
        let expected_secret_fingerprint = expected_secret_fingerprint.to_string();
        let expected_runtime_config_revision_id = expected_runtime_config_revision_id.to_string();
        runner.execute_blocking(async move {
            let mut transaction = database.begin_write().await?;
            let local_account_id: String = sqlx::query_scalar(
                "SELECT local_account_id FROM relay_credential_registration
                 WHERE user_id=? AND credential_registration_id=?",
            )
            .bind(&user_id)
            .bind(&payload.credential_registration_id)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(database_error)?
            .ok_or_else(|| io::Error::other("TEE rollout refresh account is missing"))?;
            let mut current = load_account_from_transaction(
                &mut transaction,
                database.driver(),
                &user_id,
                &local_account_id,
                true,
                true,
            )
            .await?
            .ok_or_else(|| io::Error::other("TEE rollout refresh account is missing"))?;
            if current.desired_intent != LocalAccountIntent::Active
                || current.runtime_config_revision != payload.runtime_config_revision
                || current.runtime_config_revision_id != expected_runtime_config_revision_id
                || current.token_revision != payload.token_revision
                || payload.previous_token_revision != 0
                || current.secret_fingerprint != expected_secret_fingerprint
            {
                return Err(io::Error::other(
                    "TEE rollout refresh result failed the local revision fence",
                ));
            }
            if current.credential.access_token == payload.access_token
                && payload
                    .refresh_token
                    .as_ref()
                    .is_none_or(|value| current.credential.refresh_token.as_ref() == Some(value))
                && payload
                    .id_token
                    .as_ref()
                    .is_none_or(|value| current.credential.id_token.as_ref() == Some(value))
                && current.access_token_expires_at_unix == payload.access_token_expires_at_unix
            {
                transaction.commit().await.map_err(database_error)?;
                return Ok(RemoteRefreshCommit::AlreadyApplied);
            }
            current.credential.access_token = std::mem::take(&mut payload.access_token);
            if let Some(refresh_token) = payload.refresh_token.take() {
                current.credential.refresh_token = Some(refresh_token);
            }
            if let Some(id_token) = payload.id_token.take() {
                current.credential.id_token = Some(id_token);
            }
            current.credential.access_token_expires_at_unix =
                Some(payload.access_token_expires_at_unix);
            current
                .credential
                .sync_cpa_auth_json_tokens(payload.access_token_expires_at_unix);
            current.access_token_expires_at_unix = payload.access_token_expires_at_unix;
            current.last_refresh_unix = Some(now_unix);
            current.updated_at_unix = now_unix;
            current.secret_fingerprint = credential_secret_fingerprint(&current.credential);
            persist_account(&mut transaction, &user_id, &current).await?;
            transaction.commit().await.map_err(database_error)?;
            Ok(RemoteRefreshCommit::Applied)
        })
    }

    pub(crate) fn account_by_id(
        &self,
        local_account_id: &str,
    ) -> io::Result<Option<StoredOAuthAccount>> {
        self.load_account(local_account_id.to_string(), true)
    }

    fn load_account(
        &self,
        identity: String,
        by_local_account_id: bool,
    ) -> io::Result<Option<StoredOAuthAccount>> {
        let runner = self.database.clone();
        let database = self.database.clone();
        let user_id = self.user_id.clone();
        runner.execute_blocking(async move {
            load_account_from_pool(&database, &user_id, &identity, by_local_account_id).await
        })
    }

    pub fn upsert_from_request(
        &mut self,
        llm_provider_code: &str,
        request: ProvisionCredentialRequest,
        now_unix: u64,
    ) -> io::Result<String> {
        self.upsert_from_request_with_recovery(
            llm_provider_code,
            request,
            CredentialImportRecovery::Preserve,
            now_unix,
        )
    }

    pub fn upsert_from_request_with_recovery(
        &mut self,
        llm_provider_code: &str,
        request: ProvisionCredentialRequest,
        recovery: CredentialImportRecovery,
        now_unix: u64,
    ) -> io::Result<String> {
        self.upsert_from_request_with_recovery_and_target(
            llm_provider_code,
            request,
            None,
            recovery,
            now_unix,
        )
    }

    pub(crate) fn upsert_from_request_with_recovery_and_target(
        &mut self,
        llm_provider_code: &str,
        mut request: ProvisionCredentialRequest,
        target_worker_name: Option<&str>,
        recovery: CredentialImportRecovery,
        now_unix: u64,
    ) -> io::Result<String> {
        request.normalize_secret_text();
        let auth_mode = auth_mode_from_request(request.auth_mode.as_deref())
            .map_err(partner_client_input_error)?;
        request.auth_mode = Some(auth_mode_wire_name(auth_mode).to_string());
        normalize_request_expiry(&mut request, now_unix).map_err(partner_client_input_error)?;
        let upstream_account_id =
            upstream_account_id_from_request(&request).map_err(partner_client_input_error)?;
        request.llm_provider_code = Some(llm_provider_code.to_string());
        request.upstream_account_id = Some(upstream_account_id.clone());
        request.access_token_expires_at_unix =
            Some(request.access_token_expires_at_unix.unwrap_or(0));
        let account_key = partner_llm_account_key(llm_provider_code, &request)
            .map_err(partner_client_input_error)?;
        let (credential_identity, credential_identity_type) =
            credential_identity(&request).map_err(partner_client_input_error)?;
        let secret_fingerprint = credential_secret_fingerprint(&request);
        let replaces_account_key = request
            .replaces_account_key
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let target_worker_name = target_worker_name
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if !request.moderation && target_worker_name.is_some() {
            return Err(invalid_input(
                "standard account cannot persist a moderation Worker target",
            ));
        }
        let user_id = self.user_id.clone();
        let provider = llm_provider_code.to_string();
        let runner = self.database.clone();
        let database = self.database.clone();
        let returned_key = account_key.clone();

        runner.execute_blocking(async move {
            let mut transaction = database.begin_write().await?;
            let account_at_target_key = load_account_from_transaction(
                &mut transaction,
                database.driver(),
                &user_id,
                &account_key,
                false,
                true,
            )
            .await?;
            let account_being_replaced = match replaces_account_key.as_deref() {
                Some(replaced_key) if replaced_key != account_key => {
                    load_account_from_transaction(
                        &mut transaction,
                        database.driver(),
                        &user_id,
                        replaced_key,
                        false,
                        true,
                    )
                    .await?
                }
                _ => None,
            };
            if let (Some(target), Some(replaced)) = (
                account_at_target_key.as_ref(),
                account_being_replaced.as_ref(),
            ) && target.local_account_id != replaced.local_account_id
            {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "credential is already assigned to another local account",
                ));
            }
            if replaces_account_key.is_some()
                && account_at_target_key.is_none()
                && account_being_replaced.is_none()
            {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "local account selected for credential replacement was not found",
                ));
            }
            let existing = account_being_replaced.or(account_at_target_key);
            if let Some(existing) = existing.as_ref() {
                // Credential replacement preserves account routing; /egress owns changes.
                request.egress_source = existing.credential.egress_source.or(request.egress_source);
                request.proxy = existing.credential.proxy.clone();
            }
            if existing
                .as_ref()
                .is_some_and(|account| account.desired_intent == LocalAccountIntent::DeleteRequested)
            {
                return Err(invalid_input("account deletion is pending"));
            }
            // An identical import is not a new authorization or a refresh-recovery shortcut.
            let recovery = if matches!(
                &recovery,
                CredentialImportRecovery::ReplaceRemoteCredential { .. }
            ) && existing
                .as_ref()
                .is_some_and(|account| account.secret_fingerprint == secret_fingerprint)
            {
                CredentialImportRecovery::Preserve
            } else {
                recovery
            };
            let replacement_token_revision = match &recovery {
                CredentialImportRecovery::TakeoverRemote {
                    current_token_revision,
                    ..
                }
                | CredentialImportRecovery::ReplaceRemoteCredential {
                    current_token_revision,
                    ..
                } => Some(
                    (*current_token_revision)
                        .max(
                            existing
                                .as_ref()
                                .map_or(0, |account| account.token_revision),
                        )
                        .checked_add(1)
                        .ok_or_else(|| invalid_input("token revision overflow"))?,
                ),
                _ => None,
            };
            let import_state = credential_import_state(existing.as_ref(), &request, recovery)?;
            let token_revision = match replacement_token_revision {
                Some(revision) => revision,
                None => next_token_revision(
                    existing.as_ref().map(|account| {
                        (account.secret_fingerprint.as_str(), account.token_revision)
                    }),
                    &secret_fingerprint,
                )?,
            };
            let allowed_upstream_domains = if !request.allowed_upstream_domains.is_empty() {
                request.allowed_upstream_domains.clone()
            } else {
                existing
                    .as_ref()
                    .map(|value| value.allowed_upstream_domains.clone())
                    .unwrap_or_default()
            };
            let allowed_upstream_domains_exact = if !request.allowed_upstream_domains.is_empty() {
                request.allowed_upstream_domains_exact
            } else {
                existing
                    .as_ref()
                    .is_some_and(|value| value.allowed_upstream_domains_exact)
            };
            let account = StoredOAuthAccount {
                local_account_id: existing
                    .as_ref()
                    .map(|account| account.local_account_id.clone())
                    .unwrap_or_else(|| Uuid::now_v7().to_string()),
                account_key: account_key.clone(),
                desired_intent: existing
                    .as_ref()
                    .map(|account| account.desired_intent)
                    .unwrap_or(LocalAccountIntent::LocalOnly),
                llm_provider_code: provider,
                account_purpose: if request.moderation {
                    AccountPurpose::Moderation
                } else {
                    AccountPurpose::Standard
                },
                moderation_model: None,
                target_worker_name: if request.moderation {
                    target_worker_name.or_else(|| {
                        existing
                            .as_ref()
                            .and_then(|value| value.target_worker_name.clone())
                    })
                } else {
                    None
                },
                channel_code: request.channel_code.clone(),
                upstream_account_id,
                account_id: request.account_id.clone(),
                email: request.email.clone(),
                access_token_expires_at_unix: request.access_token_expires_at_unix.unwrap_or(0),
                credential: request,
                updated_at_unix: now_unix,
                created_at_unix: existing
                    .as_ref()
                    .map(|value| value.created_at_unix)
                    .unwrap_or(now_unix),
                last_refresh_unix: existing.as_ref().and_then(|value| value.last_refresh_unix),
                credential_registration_id: import_state.credential_registration_id,
                runtime_config_revision: import_state.runtime_config_revision,
                token_revision,
                runtime_config_revision_id: import_state.runtime_config_revision_id,
                runtime_config_revision_action: import_state.runtime_config_revision_action,
                credential_identity,
                credential_identity_type,
                secret_fingerprint,
                active_binding_id: if import_state.revision_changed {
                    None
                } else {
                    existing
                        .as_ref()
                        .and_then(|value| value.active_binding_id.clone())
                },
                attested_worker_generation: if import_state.revision_changed {
                    None
                } else {
                    existing
                        .as_ref()
                        .and_then(|value| value.attested_worker_generation)
                },
                allowed_upstream_domains,
                allowed_upstream_domains_exact,
                deployment_accepted: if import_state.revision_changed || existing.is_none() {
                    false
                } else {
                    existing
                        .as_ref()
                        .is_some_and(|value| value.deployment_accepted)
                },
            };
            persist_account(&mut transaction, &user_id, &account).await?;
            if existing.is_none() && let Some(proxy) = &account.credential.proxy {
                sqlx::query(
                    "INSERT INTO local_account_proxy_binding(user_id, local_account_id, proxy_id, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?)",
                )
                .bind(&user_id)
                .bind(&account.local_account_id)
                .bind(&proxy.proxy_id)
                .bind(now_unix as i64)
                .bind(now_unix as i64)
                .execute(&mut *transaction)
                .await
                .map_err(database_error)?;
            }
            transaction.commit().await.map_err(database_error)?;
            Ok(returned_key)
        })
    }

    pub(crate) fn set_allowed_upstream_domains(
        &mut self,
        account_key: &str,
        domains: &[String],
        exact: bool,
        now_unix: u64,
    ) -> io::Result<()> {
        let user_id = self.user_id.clone();
        let account_key = account_key.to_string();
        let domains_json = serde_json::to_string(domains).map_err(json_error)?;
        let exact_flag = i64::from(exact);
        let updated_at = to_i64(now_unix)?;
        let database = self.database.clone();
        self.database.execute_blocking(async move {
            let mut transaction = database.begin_write().await?;
            sqlx::query(
                "UPDATE local_account
                 SET allowed_upstream_domains_json = ?,
                     allowed_upstream_domains_exact = ?,
                     updated_at = ?
                 WHERE user_id = ? AND account_key = ?",
            )
            .bind(&domains_json)
            .bind(exact_flag)
            .bind(updated_at)
            .bind(&user_id)
            .bind(&account_key)
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;
            transaction.commit().await.map_err(database_error)?;
            Ok(())
        })
    }

    pub fn delete_if_current(
        &mut self,
        account_key: &str,
        credential_registration_id: Option<&str>,
        secret_fingerprint: &str,
        runtime_config_revision: u64,
    ) -> io::Result<bool> {
        let user_id = self.user_id.clone();
        let account_key = account_key.to_string();
        let registration_id = credential_registration_id.map(str::to_string);
        let fingerprint = secret_fingerprint.to_string();
        let runner = self.database.clone();
        let database = self.database.clone();
        runner.execute_blocking(async move {
            let mut transaction = database.begin_write().await?;
            let local_account_id: Option<String> = sqlx::query_scalar(
                "SELECT a.local_account_id
                 FROM local_account a
                 JOIN local_account_credential c
                   ON c.user_id = a.user_id AND c.local_account_id = a.local_account_id
                 LEFT JOIN relay_credential_registration r
                   ON r.user_id = a.user_id AND r.local_account_id = a.local_account_id
                 WHERE a.user_id = ? AND a.account_key = ?
                   AND ((r.credential_registration_id IS NULL AND ? IS NULL)
                     OR r.credential_registration_id = ?)
                   AND c.secret_fingerprint = ?
                   AND c.runtime_config_revision = ?",
            )
            .bind(&user_id)
            .bind(&account_key)
            .bind(registration_id.as_deref())
            .bind(registration_id.as_deref())
            .bind(&fingerprint)
            .bind(to_i64(runtime_config_revision)?)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(database_error)?;
            let Some(local_account_id) = local_account_id else {
                transaction.commit().await.map_err(database_error)?;
                return Ok(false);
            };
            if let Some(registration_id) = registration_id {
                sqlx::query(
                    "DELETE FROM relay_credential_registration
                     WHERE user_id = ? AND credential_registration_id = ?",
                )
                .bind(&user_id)
                .bind(registration_id)
                .execute(&mut *transaction)
                .await
                .map_err(database_error)?;
            }
            let deleted =
                sqlx::query("DELETE FROM local_account WHERE user_id = ? AND local_account_id = ?")
                    .bind(user_id)
                    .bind(local_account_id)
                    .execute(&mut *transaction)
                    .await
                    .map_err(database_error)?
                    .rows_affected();
            transaction.commit().await.map_err(database_error)?;
            Ok(deleted == 1)
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn mark_prepared(
        &mut self,
        account_key: &str,
        expected_secret_fingerprint: &str,
        credential_registration_id: &str,
        binding_id: &str,
        runtime_config_revision: u64,
        expected_runtime_config_revision_id: &str,
        attested_worker_generation: u64,
        now_unix: u64,
    ) -> io::Result<()> {
        let credential_registration_id = credential_registration_id.to_string();
        let binding_id = binding_id.to_string();
        self.update_current(
            account_key,
            expected_secret_fingerprint,
            runtime_config_revision,
            expected_runtime_config_revision_id,
            move |account| {
                if account.desired_intent != LocalAccountIntent::Active {
                    return Err(stale_upload_error());
                }
                account.credential_registration_id = Some(credential_registration_id);
                account.active_binding_id = Some(binding_id);
                account.attested_worker_generation = Some(attested_worker_generation);
                account.deployment_accepted = false;
                if account.runtime_config_revision_action != RuntimeConfigRevisionAction::Takeover {
                    account.runtime_config_revision_action = RuntimeConfigRevisionAction::Restore;
                }
                account.updated_at_unix = now_unix;
                Ok(())
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn mark_uploaded(
        &mut self,
        account_key: &str,
        expected_secret_fingerprint: &str,
        credential_registration_id: &str,
        binding_id: &str,
        runtime_config_revision: u64,
        expected_runtime_config_revision_id: &str,
        attested_worker_generation: u64,
        now_unix: u64,
    ) -> io::Result<()> {
        let credential_registration_id = credential_registration_id.to_string();
        let binding_id = binding_id.to_string();
        self.update_current(
            account_key,
            expected_secret_fingerprint,
            runtime_config_revision,
            expected_runtime_config_revision_id,
            move |account| {
                if account.desired_intent != LocalAccountIntent::Active {
                    return Err(stale_upload_error());
                }
                account.credential_registration_id = Some(credential_registration_id);
                account.active_binding_id = Some(binding_id);
                account.attested_worker_generation = Some(attested_worker_generation);
                account.deployment_accepted = true;
                account.credential.initial_public_route_enabled = None;
                account.runtime_config_revision_action = RuntimeConfigRevisionAction::Restore;
                account.updated_at_unix = now_unix;
                Ok(())
            },
        )
    }

    pub fn recover_registration_if_current(
        &mut self,
        account_key: &str,
        expected_secret_fingerprint: &str,
        expected_runtime_config_revision: u64,
        expected_runtime_config_revision_id: &str,
        recovery: CredentialImportRecovery,
        now_unix: u64,
    ) -> io::Result<u64> {
        let recovered_revision = match &recovery {
            CredentialImportRecovery::TakeoverRemote { .. }
            | CredentialImportRecovery::ReplaceRemoteCredential { .. } => {
                return Err(invalid_input(
                    "credential replacement requires explicit new credentials",
                ));
            }
            CredentialImportRecovery::RotateRemote {
                credential_registration_id,
                current_runtime_config_revision,
            } => {
                if credential_registration_id.trim().is_empty()
                    || *current_runtime_config_revision == 0
                {
                    return Err(invalid_input(
                        "invalid credential registration rotation recovery state",
                    ));
                }
                current_runtime_config_revision
                    .checked_add(1)
                    .ok_or_else(|| invalid_input("remote runtime config revision overflow"))?
            }
            CredentialImportRecovery::RecreateRegistration => 1,
            CredentialImportRecovery::Preserve => {
                return Err(invalid_input(
                    "credential registration recovery mode is required",
                ));
            }
        };
        self.update_current(
            account_key,
            expected_secret_fingerprint,
            expected_runtime_config_revision,
            expected_runtime_config_revision_id,
            move |account| {
                match recovery {
                    CredentialImportRecovery::RotateRemote {
                        credential_registration_id,
                        ..
                    } => {
                        account.credential_registration_id = Some(credential_registration_id);
                        account.runtime_config_revision = recovered_revision;
                        account.runtime_config_revision_action =
                            RuntimeConfigRevisionAction::Rotate;
                    }
                    CredentialImportRecovery::RecreateRegistration => {
                        account.credential_registration_id = None;
                        account.runtime_config_revision = 1;
                        account.runtime_config_revision_action =
                            RuntimeConfigRevisionAction::Register;
                    }
                    CredentialImportRecovery::Preserve
                    | CredentialImportRecovery::TakeoverRemote { .. }
                    | CredentialImportRecovery::ReplaceRemoteCredential { .. } => unreachable!(),
                }
                account.runtime_config_revision_id = Uuid::now_v7().to_string();
                account.active_binding_id = None;
                account.attested_worker_generation = None;
                account.deployment_accepted = false;
                account.updated_at_unix = now_unix;
                Ok(())
            },
        )?;
        Ok(recovered_revision)
    }

    fn update_current<F>(
        &self,
        account_key: &str,
        expected_secret_fingerprint: &str,
        runtime_config_revision: u64,
        expected_runtime_config_revision_id: &str,
        update: F,
    ) -> io::Result<()>
    where
        F: FnOnce(&mut StoredOAuthAccount) -> io::Result<()> + Send + 'static,
    {
        let user_id = self.user_id.clone();
        let account_key = account_key.to_string();
        let expected_fingerprint = expected_secret_fingerprint.to_string();
        let expected_revision_id = expected_runtime_config_revision_id.to_string();
        let runner = self.database.clone();
        let database = self.database.clone();
        runner.execute_blocking(async move {
            let mut transaction = database.begin_write().await?;
            let Some(mut account) = load_account_from_transaction(
                &mut transaction,
                database.driver(),
                &user_id,
                &account_key,
                false,
                true,
            )
            .await?
            else {
                return Err(stale_upload_error());
            };
            ensure_current_credential(
                &account,
                &expected_fingerprint,
                runtime_config_revision,
                &expected_revision_id,
            )?;
            update(&mut account)?;
            persist_account(&mut transaction, &user_id, &account).await?;
            transaction.commit().await.map_err(database_error)
        })
    }
}

async fn load_account_from_pool(
    database: &PartnerDatabase,
    user_id: &str,
    identity: &str,
    by_local_account_id: bool,
) -> io::Result<Option<StoredOAuthAccount>> {
    let column = if by_local_account_id {
        "a.local_account_id"
    } else {
        "a.account_key"
    };
    let row = sqlx::query(&format!(
        "{} WHERE a.user_id = ? AND {column} = ?",
        account_select(database.driver())
    ))
    .bind(user_id)
    .bind(identity)
    .fetch_optional(database.pool())
    .await
    .map_err(database_error)?;
    row.map(|row| decode_account(row, database.driver()))
        .transpose()
}

async fn load_account_from_transaction(
    transaction: &mut Transaction<'_, Any>,
    driver: PartnerStorageDriver,
    user_id: &str,
    identity: &str,
    by_local_account_id: bool,
    for_update: bool,
) -> io::Result<Option<StoredOAuthAccount>> {
    let column = if by_local_account_id {
        "a.local_account_id"
    } else {
        "a.account_key"
    };
    let lock = if for_update && driver == PartnerStorageDriver::Mysql {
        " FOR UPDATE"
    } else {
        ""
    };
    let row = sqlx::query(&format!(
        "{} WHERE a.user_id = ? AND {column} = ?{lock}",
        account_select(driver)
    ))
    .bind(user_id)
    .bind(identity)
    .fetch_optional(&mut **transaction)
    .await
    .map_err(database_error)?;
    row.map(|row| decode_account(row, driver)).transpose()
}

async fn persist_account(
    transaction: &mut Transaction<'_, Any>,
    user_id: &str,
    account: &StoredOAuthAccount,
) -> io::Result<()> {
    validate_account_metadata(account)?;
    let local_account_id = account.local_account_id.clone();
    let display_name = account
        .credential
        .account_display_name()
        .unwrap_or_else(|| account.upstream_account_id.clone());
    let revision_id = account.runtime_config_revision_id.clone();
    let updated_at = to_i64(account.updated_at_unix)?;
    let allowed_domains_json =
        serde_json::to_string(&account.allowed_upstream_domains).map_err(json_error)?;
    let allowed_domains_exact = i64::from(account.allowed_upstream_domains_exact);
    let account_update = sqlx::query(
        "UPDATE local_account SET
           account_key = ?, llm_provider_code = ?, channel_id = ?, channel_code = ?,
           upstream_account_id = ?, provider_account_id = ?, email = ?, display_name = ?,
           desired_intent = ?, account_purpose = ?, moderation_model = ?,
           target_worker_name = ?, allowed_upstream_domains_json = ?,
           allowed_upstream_domains_exact = ?, updated_at = ?
         WHERE user_id = ? AND local_account_id = ?",
    )
    .bind(&account.account_key)
    .bind(&account.llm_provider_code)
    .bind(account.credential.channel_id.as_deref())
    .bind(account.channel_code.as_deref())
    .bind(&account.upstream_account_id)
    .bind(account.account_id.as_deref())
    .bind(account.email.as_deref())
    .bind(&display_name)
    .bind(account.desired_intent.as_str())
    .bind(account.account_purpose.as_str())
    .bind(account.moderation_model.as_deref())
    .bind(account.target_worker_name.as_deref())
    .bind(&allowed_domains_json)
    .bind(allowed_domains_exact)
    .bind(updated_at)
    .bind(user_id)
    .bind(&local_account_id)
    .execute(&mut **transaction)
    .await
    .map_err(database_error)?;
    if account_update.rows_affected() == 0 {
        sqlx::query(
            "INSERT INTO local_account(
               user_id, local_account_id, account_key, llm_provider_code, channel_id, channel_code,
               upstream_account_id, provider_account_id, email, display_name, desired_intent,
               account_purpose, moderation_model, target_worker_name,
               allowed_upstream_domains_json, allowed_upstream_domains_exact,
               created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(user_id)
        .bind(&local_account_id)
        .bind(&account.account_key)
        .bind(&account.llm_provider_code)
        .bind(account.credential.channel_id.as_deref())
        .bind(account.channel_code.as_deref())
        .bind(&account.upstream_account_id)
        .bind(account.account_id.as_deref())
        .bind(account.email.as_deref())
        .bind(&display_name)
        .bind(account.desired_intent.as_str())
        .bind(account.account_purpose.as_str())
        .bind(account.moderation_model.as_deref())
        .bind(account.target_worker_name.as_deref())
        .bind(&allowed_domains_json)
        .bind(allowed_domains_exact)
        .bind(updated_at)
        .bind(updated_at)
        .execute(&mut **transaction)
        .await
        .map_err(database_error)?;
    }

    let secret = StoredCredentialPayload {
        local_installation: account.credential.local_installation.clone(),
        egress_source: account.credential.egress_source,
        refresh_owner: account.credential.refresh_owner,
        access_token: account.credential.access_token.clone(),
        refresh_token: account.credential.refresh_token.clone(),
        id_token: account.credential.id_token.clone(),
        cpa_provider: account.credential.cpa_provider.clone(),
        cpa_auth_json: account.credential.cpa_auth_json.clone(),
        web_session_cookie: account.credential.web_session_cookie.clone(),
        organization_id: account.credential.organization_id.clone(),
        organization_role: account.credential.organization_role.clone(),
        initial_public_route_enabled: account.credential.initial_public_route_enabled,
    };
    let credential_json = serde_json::to_string(&secret).map_err(json_error)?;
    let credential_type = if credential_kind(&account.credential)
        .map_err(partner_client_input_error)?
        == CredentialKind::ApiKey
    {
        "API_KEY"
    } else {
        "OAUTH"
    };
    let revision = to_i64(account.runtime_config_revision)?;
    let token_revision = to_i64(account.token_revision)?;
    let expires_at = to_i64(account.access_token_expires_at_unix)?;
    let last_refresh = optional_i64(account.last_refresh_unix)?;
    let revision_action = account.runtime_config_revision_action.as_str();
    let credential_update = sqlx::query(
        "UPDATE local_account_credential SET
           credential_json = ?, credential_type = ?, auth_mode = ?, credential_identity = ?,
           credential_identity_type = ?, secret_fingerprint = ?, runtime_config_revision = ?,
           token_revision = ?, runtime_config_revision_id = ?, revision_action = ?, access_token_expires_at = ?,
           last_refresh_at = ?, updated_at = ?
         WHERE user_id = ? AND local_account_id = ?",
    )
    .bind(&credential_json)
    .bind(credential_type)
    .bind(account.credential.auth_mode.as_deref())
    .bind(&account.credential_identity)
    .bind(account.credential_identity_type.as_str())
    .bind(&account.secret_fingerprint)
    .bind(revision)
    .bind(token_revision)
    .bind(&revision_id)
    .bind(revision_action)
    .bind(expires_at)
    .bind(last_refresh)
    .bind(updated_at)
    .bind(user_id)
    .bind(&local_account_id)
    .execute(&mut **transaction)
    .await
    .map_err(database_error)?;
    if credential_update.rows_affected() == 0 {
        sqlx::query(
            "INSERT INTO local_account_credential(
               user_id, local_account_id, credential_json, credential_type, auth_mode,
               credential_identity, credential_identity_type, secret_fingerprint,
               runtime_config_revision, token_revision, runtime_config_revision_id, revision_action,
               access_token_expires_at, last_refresh_at,
               created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(user_id)
        .bind(&local_account_id)
        .bind(&credential_json)
        .bind(credential_type)
        .bind(account.credential.auth_mode.as_deref())
        .bind(&account.credential_identity)
        .bind(account.credential_identity_type.as_str())
        .bind(&account.secret_fingerprint)
        .bind(revision)
        .bind(token_revision)
        .bind(&revision_id)
        .bind(revision_action)
        .bind(expires_at)
        .bind(last_refresh)
        .bind(updated_at)
        .bind(updated_at)
        .execute(&mut **transaction)
        .await
        .map_err(database_error)?;
    }

    if let Some(registration_id) = non_empty(account.credential_registration_id.as_deref()) {
        sqlx::query(
            "DELETE FROM relay_credential_registration
             WHERE user_id = ? AND local_account_id = ? AND credential_registration_id <> ?",
        )
        .bind(user_id)
        .bind(&local_account_id)
        .bind(registration_id)
        .execute(&mut **transaction)
        .await
        .map_err(database_error)?;
        let accepted_revision = account.deployment_accepted.then_some(revision);
        let registration_update = sqlx::query(
            "UPDATE relay_credential_registration SET
               local_account_id = ?,
               accepted_runtime_config_revision = COALESCE(?, accepted_runtime_config_revision),
               updated_at = ?
             WHERE user_id = ? AND credential_registration_id = ?",
        )
        .bind(&local_account_id)
        .bind(accepted_revision)
        .bind(updated_at)
        .bind(user_id)
        .bind(registration_id)
        .execute(&mut **transaction)
        .await
        .map_err(database_error)?;
        if registration_update.rows_affected() == 0 {
            sqlx::query(
                "INSERT INTO relay_credential_registration(
                   credential_registration_id, user_id, local_account_id,
                   accepted_runtime_config_revision, created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(registration_id)
            .bind(user_id)
            .bind(&local_account_id)
            .bind(accepted_revision)
            .bind(updated_at)
            .bind(updated_at)
            .execute(&mut **transaction)
            .await
            .map_err(database_error)?;
        }
        bind_account_configuration_intent_to_registration(
            transaction,
            user_id,
            &local_account_id,
            registration_id,
            updated_at,
        )
        .await?;
        persist_binding(transaction, user_id, registration_id, account, updated_at).await?;
    } else {
        sqlx::query(
            "DELETE FROM relay_credential_registration
             WHERE user_id = ? AND local_account_id = ?",
        )
        .bind(user_id)
        .bind(&local_account_id)
        .execute(&mut **transaction)
        .await
        .map_err(database_error)?;
    }
    Ok(())
}

async fn bind_account_configuration_intent_to_registration(
    transaction: &mut Transaction<'_, Any>,
    user_id: &str,
    local_account_id: &str,
    credential_registration_id: &str,
    updated_at: i64,
) -> io::Result<()> {
    let local_intent_registration: Option<String> = sqlx::query_scalar(
        "SELECT credential_registration_id FROM account_configuration_intent
         WHERE user_id=? AND local_account_id=?",
    )
    .bind(user_id)
    .bind(local_account_id)
    .fetch_optional(&mut **transaction)
    .await
    .map_err(database_error)?;
    let target_intent_owner: Option<String> = sqlx::query_scalar(
        "SELECT COALESCE(local_account_id, '') FROM account_configuration_intent
         WHERE user_id=? AND credential_registration_id=?",
    )
    .bind(user_id)
    .bind(credential_registration_id)
    .fetch_optional(&mut **transaction)
    .await
    .map_err(database_error)?;

    if local_intent_registration
        .as_deref()
        .is_some_and(|current| current != credential_registration_id)
        && target_intent_owner.is_some()
    {
        return Err(invalid_data(
            "local account and credential registration have conflicting configuration intents",
        ));
    }
    if target_intent_owner
        .as_deref()
        .is_some_and(|owner| !owner.is_empty() && owner != local_account_id)
    {
        return Err(invalid_data(
            "credential registration configuration intent belongs to another local account",
        ));
    }
    if local_intent_registration
        .as_deref()
        .is_some_and(|current| current != credential_registration_id)
    {
        sqlx::query(
            "UPDATE account_configuration_intent
             SET credential_registration_id=?,updated_at=?
             WHERE user_id=? AND local_account_id=?",
        )
        .bind(credential_registration_id)
        .bind(updated_at)
        .bind(user_id)
        .bind(local_account_id)
        .execute(&mut **transaction)
        .await
        .map_err(database_error)?;
    }
    sqlx::query(
        "UPDATE account_configuration_intent SET local_account_id=?,updated_at=?
         WHERE user_id=? AND credential_registration_id=?",
    )
    .bind(local_account_id)
    .bind(updated_at)
    .bind(user_id)
    .bind(credential_registration_id)
    .execute(&mut **transaction)
    .await
    .map_err(database_error)?;
    Ok(())
}

async fn persist_binding(
    transaction: &mut Transaction<'_, Any>,
    user_id: &str,
    registration_id: &str,
    account: &StoredOAuthAccount,
    updated_at: i64,
) -> io::Result<()> {
    let Some(binding_id) = non_empty(account.active_binding_id.as_deref()) else {
        sqlx::query(
            "DELETE FROM attested_worker_binding_snapshot
             WHERE user_id = ? AND credential_registration_id = ?",
        )
        .bind(user_id)
        .bind(registration_id)
        .execute(&mut **transaction)
        .await
        .map_err(database_error)?;
        return Ok(());
    };
    let generation = optional_i64(account.attested_worker_generation)?;
    let revision = to_i64(account.runtime_config_revision)?;
    let updated = sqlx::query(
        "UPDATE attested_worker_binding_snapshot SET
           binding_id = ?, worker_name = ?, attested_worker_generation = ?,
           runtime_config_revision = ?, updated_at = ?
         WHERE user_id = ? AND credential_registration_id = ?",
    )
    .bind(binding_id)
    .bind(account.target_worker_name.as_deref())
    .bind(generation)
    .bind(revision)
    .bind(updated_at)
    .bind(user_id)
    .bind(registration_id)
    .execute(&mut **transaction)
    .await
    .map_err(database_error)?;
    if updated.rows_affected() == 0 {
        sqlx::query(
            "INSERT INTO attested_worker_binding_snapshot(
               binding_id, user_id, credential_registration_id,
               worker_name, attested_worker_generation, runtime_config_revision,
               created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(binding_id)
        .bind(user_id)
        .bind(registration_id)
        .bind(account.target_worker_name.as_deref())
        .bind(generation)
        .bind(revision)
        .bind(updated_at)
        .bind(updated_at)
        .execute(&mut **transaction)
        .await
        .map_err(database_error)?;
    }
    Ok(())
}

fn decode_account(row: AnyRow, driver: PartnerStorageDriver) -> io::Result<StoredOAuthAccount> {
    let credential_json = text_column_named(&row, "credential_json_text", driver)?;
    let secret: StoredCredentialPayload =
        serde_json::from_str(&credential_json).map_err(json_error)?;
    let account_key = string_named(&row, "account_key")?;
    let llm_provider_code = string_named(&row, "llm_provider_code")?;
    let channel_id = optional_string_named(&row, "channel_id")?;
    let channel_code = optional_string_named(&row, "channel_code")?;
    let upstream_account_id = string_named(&row, "upstream_account_id")?;
    let account_id = optional_string_named(&row, "provider_account_id")?;
    let email = optional_string_named(&row, "email")?;
    let display_name = string_named(&row, "display_name")?;
    let desired_intent_raw = string_named(&row, "desired_intent")?;
    let desired_intent = LocalAccountIntent::parse(&desired_intent_raw)
        .ok_or_else(|| invalid_data("stored account desired_intent is invalid"))?;
    let auth_mode = optional_string_named(&row, "auth_mode")?;
    let expires_at = non_negative_named(&row, "access_token_expires_at")?;
    let registration_id = optional_string_named(&row, "credential_registration_id")?;
    let revision = non_negative_named(&row, "runtime_config_revision")?;
    let binding_id = optional_string_named(&row, "binding_id")?;
    let accepted_revision = optional_non_negative_named(&row, "accepted_runtime_config_revision")?;
    let account_purpose_raw = string_named(&row, "account_purpose")?;
    let account_purpose = AccountPurpose::parse(&account_purpose_raw)
        .ok_or_else(|| invalid_data("stored account purpose is invalid"))?;
    let revision_action_raw = string_named(&row, "revision_action")?;
    let runtime_config_revision_action = RuntimeConfigRevisionAction::parse(&revision_action_raw)
        .ok_or_else(|| invalid_data("stored credential revision action is invalid"))?;
    let credential_identity_type_raw = string_named(&row, "credential_identity_type")?;
    let credential_identity_type = PartnerAccountKeyType::parse(&credential_identity_type_raw)
        .ok_or_else(|| invalid_data("stored credential identity type is invalid"))?;
    let allowed_upstream_domains = crate::domain::allowed_domains::parse_stored_domains_json(
        optional_text_column_named(&row, "allowed_upstream_domains_json", driver)?.as_deref(),
    );
    let allowed_upstream_domains_exact = row
        .try_get::<i64, _>("allowed_upstream_domains_exact")
        .map_err(database_error)?
        != 0;
    let account = StoredOAuthAccount {
        local_account_id: string_named(&row, "local_account_id")?,
        account_key,
        desired_intent,
        llm_provider_code: llm_provider_code.clone(),
        account_purpose,
        moderation_model: optional_string_named(&row, "moderation_model")?,
        target_worker_name: optional_string_named(&row, "target_worker_name")?,
        channel_code: channel_code.clone(),
        upstream_account_id: upstream_account_id.clone(),
        account_id: account_id.clone(),
        email: email.clone(),
        credential: ProvisionCredentialRequest {
            local_installation: secret.local_installation,
            egress_source: secret.egress_source,
            refresh_owner: secret.refresh_owner,
            moderation: account_purpose == AccountPurpose::Moderation,
            llm_provider_code: Some(llm_provider_code),
            channel_id,
            channel_code,
            upstream_account_id: Some(upstream_account_id),
            label: display_name,
            email,
            access_token: secret.access_token,
            refresh_token: secret.refresh_token,
            id_token: secret.id_token,
            account_id,
            auth_mode,
            cpa_provider: secret.cpa_provider,
            cpa_auth_json: secret.cpa_auth_json,
            web_session_cookie: secret.web_session_cookie,
            organization_id: secret.organization_id,
            organization_role: secret.organization_role,
            access_token_expires_at_unix: Some(expires_at),
            access_token_expires_in_seconds: None,
            replaces_account_key: None,
            replaces_registration_id: None,
            initial_public_route_enabled: secret.initial_public_route_enabled,
            proxy: decode_proxy(&row, driver)?,
            confirmed_allowed_upstream_domains: Vec::new(),
            allowed_upstream_domains: allowed_upstream_domains.clone(),
            allowed_upstream_domains_exact,
        },
        access_token_expires_at_unix: expires_at,
        created_at_unix: non_negative_named(&row, "created_at")?,
        updated_at_unix: non_negative_named(&row, "updated_at")?,
        last_refresh_unix: optional_non_negative_named(&row, "last_refresh_at")?,
        credential_registration_id: registration_id,
        runtime_config_revision: revision,
        token_revision: non_negative_named(&row, "credential_token_revision")?,
        runtime_config_revision_id: string_named(&row, "runtime_config_revision_id")?,
        runtime_config_revision_action,
        credential_identity: string_named(&row, "credential_identity")?,
        credential_identity_type,
        secret_fingerprint: string_named(&row, "secret_fingerprint")?,
        active_binding_id: binding_id,
        attested_worker_generation: optional_non_negative_named(
            &row,
            "attested_worker_generation",
        )?,
        allowed_upstream_domains,
        allowed_upstream_domains_exact,
        deployment_accepted: accepted_revision == Some(revision),
    };
    validate_account_metadata(&account)?;
    Ok(account)
}

fn decode_proxy(
    row: &AnyRow,
    driver: PartnerStorageDriver,
) -> io::Result<Option<primerouter_trust::PartnerProxyConfig>> {
    let Some(proxy_id) = optional_string_named(row, "proxy_id")? else {
        return Ok(None);
    };
    let protocol = match string_named(row, "proxy_protocol")?.as_str() {
        "HTTP" => primerouter_trust::PartnerProxyProtocol::Http,
        "HTTPS" => primerouter_trust::PartnerProxyProtocol::Https,
        "SOCKS5" => primerouter_trust::PartnerProxyProtocol::Socks5,
        "SOCKS5H" => primerouter_trust::PartnerProxyProtocol::Socks5h,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unsupported proxy protocol",
            ));
        }
    };
    let fallback_mode = decode_fallback_mode(&string_named(row, "proxy_fallback_mode")?)?;
    let fallback_proxy = if fallback_mode == primerouter_trust::PartnerProxyFallbackMode::Proxy {
        let fallback_proxy_id =
            optional_string_named(row, "proxy_fallback_proxy_id")?.ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "fallback proxy is missing")
            })?;
        Some(Box::new(primerouter_trust::PartnerProxyConfig {
            proxy_id: fallback_proxy_id,
            display_name: string_named(row, "fallback_proxy_display_name")?,
            protocol: decode_proxy_protocol(&string_named(row, "fallback_proxy_protocol")?)?,
            host: string_named(row, "fallback_proxy_host")?,
            port: u16::try_from(non_negative_named(row, "fallback_proxy_port")?)
                .map_err(invalid_input)?,
            username: optional_string_named(row, "fallback_proxy_username")?,
            password: optional_text_column_named(row, "fallback_proxy_password", driver)?,
            expires_at_unix: optional_non_negative_named(row, "fallback_proxy_expires_at")?,
            // Provisioning replaces this display snapshot with the complete recursive chain.
            fallback_mode: primerouter_trust::PartnerProxyFallbackMode::None,
            fallback_proxy: None,
        }))
    } else {
        None
    };
    Ok(Some(primerouter_trust::PartnerProxyConfig {
        proxy_id,
        display_name: string_named(row, "proxy_display_name")?,
        protocol,
        host: string_named(row, "proxy_host")?,
        port: u16::try_from(non_negative_named(row, "proxy_port")?).map_err(invalid_input)?,
        username: optional_string_named(row, "proxy_username")?,
        password: optional_text_column_named(row, "proxy_password", driver)?,
        expires_at_unix: optional_non_negative_named(row, "proxy_expires_at")?,
        fallback_mode,
        fallback_proxy,
    }))
}

fn decode_proxy_protocol(value: &str) -> io::Result<primerouter_trust::PartnerProxyProtocol> {
    match value {
        "HTTP" => Ok(primerouter_trust::PartnerProxyProtocol::Http),
        "HTTPS" => Ok(primerouter_trust::PartnerProxyProtocol::Https),
        "SOCKS5" => Ok(primerouter_trust::PartnerProxyProtocol::Socks5),
        "SOCKS5H" => Ok(primerouter_trust::PartnerProxyProtocol::Socks5h),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported proxy protocol",
        )),
    }
}

fn decode_fallback_mode(value: &str) -> io::Result<primerouter_trust::PartnerProxyFallbackMode> {
    match value {
        "NONE" => Ok(primerouter_trust::PartnerProxyFallbackMode::None),
        "DIRECT" => Ok(primerouter_trust::PartnerProxyFallbackMode::Direct),
        "PROXY" => Ok(primerouter_trust::PartnerProxyFallbackMode::Proxy),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported proxy fallback mode",
        )),
    }
}

fn next_runtime_config_revision(
    existing: Option<&StoredOAuthAccount>,
    request: &ProvisionCredentialRequest,
) -> io::Result<u64> {
    existing
        .map(|account| {
            if same_runtime_config(&account.credential, request) {
                Ok(account.runtime_config_revision)
            } else {
                account
                    .runtime_config_revision
                    .checked_add(1)
                    .ok_or_else(|| invalid_input("runtime revision overflow"))
            }
        })
        .unwrap_or(Ok(1))
}

fn next_token_revision(
    existing: Option<(&str, u64)>,
    incoming_fingerprint: &str,
) -> io::Result<u64> {
    existing
        .map(|(current_fingerprint, current_revision)| {
            if current_fingerprint == incoming_fingerprint {
                Ok(current_revision)
            } else {
                current_revision
                    .checked_add(1)
                    .ok_or_else(|| invalid_input("token revision overflow"))
            }
        })
        .unwrap_or(Ok(1))
}

fn same_runtime_config(
    current: &ProvisionCredentialRequest,
    incoming: &ProvisionCredentialRequest,
) -> bool {
    current.llm_provider_code == incoming.llm_provider_code
        && current.local_installation == incoming.local_installation
        && current.egress_source == incoming.egress_source
        && current.moderation == incoming.moderation
        && current.channel_id == incoming.channel_id
        && current.channel_code == incoming.channel_code
        && current.upstream_account_id == incoming.upstream_account_id
        && current.email == incoming.email
        && current.access_token == incoming.access_token
        && current.refresh_token == incoming.refresh_token
        && current.id_token == incoming.id_token
        && current.account_id == incoming.account_id
        && current.auth_mode == incoming.auth_mode
        && current.cpa_provider == incoming.cpa_provider
        && current.cpa_auth_json == incoming.cpa_auth_json
        && current.web_session_cookie == incoming.web_session_cookie
        && current.organization_id == incoming.organization_id
        && current.organization_role == incoming.organization_role
        && current.access_token_expires_at_unix == incoming.access_token_expires_at_unix
        && current.proxy == incoming.proxy
}

struct CredentialImportState {
    credential_registration_id: Option<String>,
    runtime_config_revision: u64,
    runtime_config_revision_id: String,
    runtime_config_revision_action: RuntimeConfigRevisionAction,
    revision_changed: bool,
}

fn credential_import_state(
    existing: Option<&StoredOAuthAccount>,
    request: &ProvisionCredentialRequest,
    recovery: CredentialImportRecovery,
) -> io::Result<CredentialImportState> {
    if request.refresh_owner == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
        && request.moderation
    {
        return Err(partner_client_input_error(PartnerClientError::new(
            PartnerClientApiStatus::LocalLoginPurposeUnsupported,
            "desktop login sync supports standard supplier accounts",
        )));
    }
    if existing.is_some_and(|account| account.credential.refresh_owner != request.refresh_owner)
        && !matches!(&recovery, CredentialImportRecovery::TakeoverRemote { .. })
    {
        return Err(invalid_input(
            "credential refresh ownership cannot change through credential import",
        ));
    }
    match recovery {
        CredentialImportRecovery::TakeoverRemote {
            credential_registration_id,
            current_runtime_config_revision,
            ..
        } => {
            if credential_registration_id.trim().is_empty() || current_runtime_config_revision == 0
            {
                return Err(invalid_input("invalid takeover registration"));
            }
            Ok(CredentialImportState {
                credential_registration_id: Some(credential_registration_id),
                runtime_config_revision: current_runtime_config_revision
                    .checked_add(1)
                    .ok_or_else(|| invalid_input("runtime revision overflow"))?,
                runtime_config_revision_id: Uuid::now_v7().to_string(),
                runtime_config_revision_action: RuntimeConfigRevisionAction::Takeover,
                revision_changed: true,
            })
        }
        CredentialImportRecovery::RecreateRegistration => {
            existing.ok_or_else(|| {
                invalid_input("credential registration recovery requires an existing account")
            })?;
            Ok(CredentialImportState {
                credential_registration_id: None,
                runtime_config_revision: 1,
                runtime_config_revision_id: Uuid::now_v7().to_string(),
                runtime_config_revision_action: RuntimeConfigRevisionAction::Register,
                revision_changed: true,
            })
        }
        CredentialImportRecovery::RotateRemote {
            credential_registration_id,
            current_runtime_config_revision,
        }
        | CredentialImportRecovery::ReplaceRemoteCredential {
            credential_registration_id,
            current_runtime_config_revision,
            ..
        } => {
            existing.ok_or_else(|| {
                invalid_input("credential rotation recovery requires an existing account")
            })?;
            if credential_registration_id.trim().is_empty() || current_runtime_config_revision == 0
            {
                return Err(invalid_input("invalid credential rotation recovery state"));
            }
            Ok(CredentialImportState {
                credential_registration_id: Some(credential_registration_id),
                runtime_config_revision: current_runtime_config_revision
                    .checked_add(1)
                    .ok_or_else(|| {
                        invalid_input("remote runtime config revision cannot be incremented")
                    })?,
                runtime_config_revision_id: Uuid::now_v7().to_string(),
                runtime_config_revision_action: RuntimeConfigRevisionAction::Rotate,
                revision_changed: true,
            })
        }
        CredentialImportRecovery::Preserve => {
            if let Some(existing) = existing
                && non_empty(existing.credential_registration_id.as_deref()).is_none()
            {
                let registration_state_changed =
                    !same_runtime_config(&existing.credential, request)
                        || existing.runtime_config_revision != 1
                        || existing.runtime_config_revision_action
                            != RuntimeConfigRevisionAction::Register
                        || existing.runtime_config_revision_id.trim().is_empty();
                return Ok(CredentialImportState {
                    credential_registration_id: None,
                    runtime_config_revision: 1,
                    runtime_config_revision_id: if registration_state_changed {
                        Uuid::now_v7().to_string()
                    } else {
                        existing.runtime_config_revision_id.clone()
                    },
                    runtime_config_revision_action: RuntimeConfigRevisionAction::Register,
                    revision_changed: registration_state_changed,
                });
            }
            let runtime_config_revision = next_runtime_config_revision(existing, request)?;
            let revision_changed = existing
                .is_none_or(|account| account.runtime_config_revision != runtime_config_revision);
            Ok(CredentialImportState {
                credential_registration_id: existing
                    .and_then(|value| value.credential_registration_id.clone()),
                runtime_config_revision,
                runtime_config_revision_id: match existing {
                    Some(account) if !revision_changed => {
                        account.runtime_config_revision_id.clone()
                    }
                    _ => Uuid::now_v7().to_string(),
                },
                runtime_config_revision_action: if existing.is_some() && revision_changed {
                    RuntimeConfigRevisionAction::Rotate
                } else if let Some(existing) = existing {
                    existing.runtime_config_revision_action
                } else {
                    RuntimeConfigRevisionAction::Register
                },
                revision_changed,
            })
        }
    }
}

fn ensure_current_credential(
    account: &StoredOAuthAccount,
    expected_secret_fingerprint: &str,
    expected_revision: u64,
    expected_revision_id: &str,
) -> io::Result<()> {
    if account.secret_fingerprint != expected_secret_fingerprint
        || account.runtime_config_revision != expected_revision
        || account.runtime_config_revision_id != expected_revision_id
    {
        return Err(stale_upload_error());
    }
    Ok(())
}

fn stale_upload_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        PartnerClientError::new(
            PartnerClientApiStatus::CredentialOperationSuperseded,
            "credential changed while an operation was in progress",
        ),
    )
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn validate_account_metadata(account: &StoredOAuthAccount) -> io::Result<()> {
    if account.runtime_config_revision == 0 || account.token_revision == 0 {
        return Err(invalid_data("stored credential revisions must be positive"));
    }
    if [
        account.local_account_id.as_str(),
        account.runtime_config_revision_id.as_str(),
        account.credential_identity.as_str(),
        account.secret_fingerprint.as_str(),
    ]
    .iter()
    .any(|value| value.trim().is_empty())
    {
        return Err(invalid_data(
            "stored credential identity metadata is incomplete",
        ));
    }
    if !matches!(
        account.account_purpose,
        AccountPurpose::Standard | AccountPurpose::Moderation
    ) {
        return Err(invalid_data("stored account purpose is invalid"));
    }
    Ok(())
}

fn string_named(row: &AnyRow, name: &str) -> io::Result<String> {
    row.try_get(name).map_err(database_error)
}

fn optional_string_named(row: &AnyRow, name: &str) -> io::Result<Option<String>> {
    row.try_get(name).map_err(database_error)
}

fn text_column_named(row: &AnyRow, name: &str, driver: PartnerStorageDriver) -> io::Result<String> {
    match driver {
        PartnerStorageDriver::Sqlite => string_named(row, name),
        PartnerStorageDriver::Mysql => {
            let bytes: Vec<u8> = row.try_get(name).map_err(database_error)?;
            String::from_utf8(bytes)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        }
    }
}

fn optional_text_column_named(
    row: &AnyRow,
    name: &str,
    driver: PartnerStorageDriver,
) -> io::Result<Option<String>> {
    match driver {
        PartnerStorageDriver::Sqlite => optional_string_named(row, name),
        PartnerStorageDriver::Mysql => row
            .try_get::<Option<Vec<u8>>, _>(name)
            .map_err(database_error)?
            .map(|bytes| {
                String::from_utf8(bytes)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
            })
            .transpose(),
    }
}

fn non_negative_named(row: &AnyRow, name: &str) -> io::Result<u64> {
    let value: i64 = row.try_get(name).map_err(database_error)?;
    u64::try_from(value).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("database column {name} must not be negative"),
        )
    })
}

fn optional_non_negative_named(row: &AnyRow, name: &str) -> io::Result<Option<u64>> {
    row.try_get::<Option<i64>, _>(name)
        .map_err(database_error)?
        .map(|value| {
            u64::try_from(value).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("database column {name} must not be negative"),
                )
            })
        })
        .transpose()
}

fn to_i64(value: u64) -> io::Result<i64> {
    i64::try_from(value).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "timestamp or revision exceeds database integer range",
        )
    })
}

fn optional_i64(value: Option<u64>) -> io::Result<Option<i64>> {
    value.map(to_i64).transpose()
}

fn invalid_input(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, error)
}

fn partner_client_input_error(error: PartnerClientError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, error)
}

pub(crate) fn embedded_partner_client_error(error: &io::Error) -> Option<PartnerClientError> {
    error
        .get_ref()
        .and_then(|source| source.downcast_ref::<PartnerClientError>())
        .cloned()
}

fn database_error(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::other(error)
}
fn invalid_data(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
fn json_error(error: serde_json::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

#[derive(Serialize, Deserialize)]
struct StoredCredentialPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local_installation: Option<primerouter_trust::LocalInstallationFingerprint>,
    #[serde(default)]
    egress_source: Option<primerouter_trust::PartnerAccountEgressSource>,
    refresh_owner: primerouter_trust::PartnerCredentialRefreshOwner,
    access_token: String,
    refresh_token: Option<String>,
    id_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cpa_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cpa_auth_json: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    web_session_cookie: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    organization_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    organization_role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    initial_public_route_enabled: Option<bool>,
}

impl StoredOAuthAccount {
    fn view(&self) -> io::Result<OAuthAccountView> {
        let kind = credential_kind(&self.credential).map_err(partner_client_input_error)?;
        Ok(OAuthAccountView {
            egress_source: self.credential.egress_source,
            local_login: None,
            takeover_pending: self.runtime_config_revision_action
                == RuntimeConfigRevisionAction::Takeover,
            refresh_owner: self.credential.refresh_owner,
            local_account_id: self.local_account_id.clone(),
            account_key: self.account_key.clone(),
            desired_intent: self.desired_intent,
            llm_provider_code: self.llm_provider_code.clone(),
            account_purpose: self.account_purpose,
            moderation_model: self.moderation_model.clone(),
            target_worker_name: self.target_worker_name.clone(),
            channel_code: self.channel_code.clone(),
            upstream_account_id: self.upstream_account_id.clone(),
            label: self.credential.label.clone(),
            email: self.email.clone(),
            account_id: self.account_id.clone(),
            credential_kind: kind,
            credential_hint: credential_display_hint(&self.credential)
                .map_err(partner_client_input_error)?,
            auth_mode: self.credential.auth_mode.clone(),
            refresh_token_present: self.credential.has_refresh_token(),
            id_token_present: non_empty_optional(&self.credential.id_token).is_some(),
            access_token_present: !self.credential.access_token.trim().is_empty(),
            access_token_expires_at_unix: self.access_token_expires_at_unix,
            created_at_unix: self.created_at_unix,
            updated_at_unix: self.updated_at_unix,
            last_refresh_unix: self.last_refresh_unix,
            credential_registration_id: self.credential_registration_id.clone(),
            runtime_config_revision: self.runtime_config_revision,
            runtime_config_revision_id: self.runtime_config_revision_id.clone(),
            token_revision: self.token_revision,
            credential_identity: self.credential_identity.clone(),
            credential_identity_type: self.credential_identity_type,
            proxy: self.credential.proxy.clone(),
            allowed_upstream_domains: self.allowed_upstream_domains.clone(),
            allowed_upstream_domains_exact: self.allowed_upstream_domains_exact,
        })
    }
}

pub fn default_partner_database_path() -> io::Result<PathBuf> {
    Ok(default_partner_data_dir()?.join("partner-client.sqlite3"))
}

pub(crate) fn default_partner_data_dir() -> io::Result<PathBuf> {
    primerouter_maintenance::data_root(primerouter_maintenance::Product::Partner)
}
