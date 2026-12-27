use crate::domain::account_command::AccountCommandPayload;
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::oauth_account::{LocalAccountIntent, StoredOAuthAccount};
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::partner_llm_account::PartnerCredentialRegistrationPreparationResponse;
use crate::domain::provisioning::auth_mode_from_request;
use crate::infrastructure::credential::OAuthAccountStore;
use crate::infrastructure::credential_sync::load_or_create_partner_credential_sync_key;
use crate::infrastructure::database::PartnerDatabase;
use crate::infrastructure::relay::{
    decode_api_response, get_json_from_relay, path_encode, post_json_to_relay,
    post_json_to_relay_with_timeout,
};
use crate::infrastructure::trust::session::{
    enforce_cpa_session_trust, is_cpa_credential, validate_partner_e2ee_session,
};
use crate::infrastructure::trust::util::{generate_protocol_challenge, unix_now};
use crate::infrastructure::trust::{
    PartnerCredentialUploadRequest, build_partner_credential_upload_envelope,
};
use primerouter_core::account::AccountPurpose;
use primerouter_trust::{PARTNER_E2EE_PROTOCOL_VERSION, PartnerProxyConfig};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum TeeRolloutStatus {
    Syncing,
    Switching,
    Active,
    Completed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum TeeRolloutPlacementStatus {
    Allocated,
    Uploading,
    Loaded,
    Activating,
    Stale,
    Activated,
    Failed,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TeeRollout {
    rollout_id: String,
    status: TeeRolloutStatus,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TeeRolloutPlacement {
    placement_id: String,
    credential_registration_id: String,
    status: TeeRolloutPlacementStatus,
    expected_token_revision: u64,
    expected_runtime_config_revision: u64,
    #[serde(default)]
    target_attested_worker_id: Option<String>,
    #[serde(default)]
    target_worker_generation: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AllocateRequest<'a> {
    partner_instance_id: &'a str,
    rollout_id: &'a str,
    credential_registration_ids: &'a [String],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RolloutSessionRequest<'a> {
    partner_instance_id: &'a str,
    placement_id: &'a str,
    protocol_version: u32,
    challenge: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RolloutPrepareRequest<'a> {
    partner_instance_id: &'a str,
    placement_id: &'a str,
    session_id: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RolloutPreparationResponse {
    #[serde(flatten)]
    registration: PartnerCredentialRegistrationPreparationResponse,
    channel_id: String,
}

pub(crate) fn desired_tee_rollout_commands(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    eligible_registration_ids: &HashSet<String>,
) -> PartnerClientResult<Vec<AccountCommandPayload>> {
    let current_url = format!(
        "{}/partner-client/tee-rollout?partnerInstanceId={}",
        config.relay_service_url.trim_end_matches('/'),
        path_encode(&config.client_instance_id)
    );
    let body = get_json_from_relay(config, &current_url)?;
    let Some(rollout): Option<TeeRollout> = decode_api_response(&body, "TEE rollout")? else {
        return Ok(Vec::new());
    };
    if !matches!(
        rollout.status,
        TeeRolloutStatus::Syncing | TeeRolloutStatus::Active
    ) {
        return Ok(Vec::new());
    }
    let accounts = OAuthAccountStore::load(database, config)
        .map_err(store_error)?
        .accounts()
        .map_err(store_error)?
        .into_iter()
        .filter(|account| account.desired_intent == LocalAccountIntent::Active)
        .filter(|account| {
            matches!(
                account.account_purpose,
                AccountPurpose::Standard | AccountPurpose::Moderation
            )
        })
        .filter_map(|account| {
            account
                .credential_registration_id
                .clone()
                .filter(|registration_id| eligible_registration_ids.contains(registration_id))
                .map(|registration_id| (registration_id, account))
        })
        .collect::<HashMap<_, _>>();
    let mut commands = Vec::new();
    for moderation in [false, true] {
        let ids = accounts
            .iter()
            .filter(|(_, a)| (a.account_purpose == AccountPurpose::Moderation) == moderation)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for batch in ids.chunks(10) {
            for placement in allocate(config, &rollout.rollout_id, batch, moderation)? {
                if matches!(
                    placement.status,
                    TeeRolloutPlacementStatus::Loaded | TeeRolloutPlacementStatus::Activated
                ) {
                    continue;
                }
                let Some(account) = accounts.get(&placement.credential_registration_id) else {
                    continue;
                };
                if account.token_revision != placement.expected_token_revision
                    || account.runtime_config_revision != placement.expected_runtime_config_revision
                {
                    continue;
                }
                commands.push(AccountCommandPayload::TeeRollout {
                    local_account_id: account.local_account_id.clone(),
                    rollout_id: rollout.rollout_id.clone(),
                    placement_id: placement.placement_id,
                    credential_registration_id: placement.credential_registration_id,
                    expected_runtime_config_revision_id: account.runtime_config_revision_id.clone(),
                    expected_runtime_config_revision: account.runtime_config_revision,
                    expected_token_revision: placement.expected_token_revision,
                    expected_secret_fingerprint: account.secret_fingerprint.clone(),
                    expected_auth_mode: account.credential.auth_mode.clone().unwrap_or_default(),
                    target_attested_worker_id: placement.target_attested_worker_id,
                    target_worker_generation: placement.target_worker_generation,
                });
            }
        }
    }
    Ok(commands)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_tee_rollout_command(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    local_account_id: &str,
    rollout_id: &str,
    placement_id: &str,
    credential_registration_id: &str,
    expected_runtime_config_revision_id: &str,
    expected_runtime_config_revision: u64,
    expected_token_revision: u64,
    expected_secret_fingerprint: &str,
    expected_auth_mode: &str,
    expected_target_attested_worker_id: Option<&str>,
    expected_target_worker_generation: Option<u64>,
) -> PartnerClientResult<()> {
    let account = OAuthAccountStore::load(database, config)
        .map_err(store_error)?
        .account_by_id(local_account_id)
        .map_err(store_error)?
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::CredentialOperationSuperseded,
                "TEE rollout account no longer exists",
            )
        })?;
    if account.desired_intent != LocalAccountIntent::Active
        || account.credential_registration_id.as_deref() != Some(credential_registration_id)
        || account.runtime_config_revision_id != expected_runtime_config_revision_id
        || account.runtime_config_revision != expected_runtime_config_revision
        || account.token_revision != expected_token_revision
        || account.secret_fingerprint != expected_secret_fingerprint
        || account.credential.auth_mode.as_deref().unwrap_or_default() != expected_auth_mode
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialOperationSuperseded,
            "TEE rollout placement no longer matches the current account revision",
        ));
    }
    let placements = allocate(
        config,
        rollout_id,
        &[credential_registration_id.to_string()],
        account.account_purpose == AccountPurpose::Moderation,
    )?;
    let placement = placements
        .iter()
        .find(|placement| placement.placement_id == placement_id)
        .filter(|placement| {
            placement.expected_token_revision == expected_token_revision
                && placement.expected_runtime_config_revision == expected_runtime_config_revision
                && expected_target_attested_worker_id.is_none_or(|worker_id| {
                    placement.target_attested_worker_id.as_deref() == Some(worker_id)
                })
                && expected_target_worker_generation
                    .is_none_or(|generation| placement.target_worker_generation == Some(generation))
        })
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::CredentialOperationSuperseded,
                "TEE rollout placement revision changed before upload",
            )
        })?;
    if matches!(
        placement.status,
        TeeRolloutPlacementStatus::Loaded | TeeRolloutPlacementStatus::Activated
    ) {
        return Ok(());
    }
    upload_placement(database, config, placement_id, &account)
}

fn allocate(
    config: &PartnerClientContext,
    rollout_id: &str,
    ids: &[String],
    moderation: bool,
) -> PartnerClientResult<Vec<TeeRolloutPlacement>> {
    let url = format!(
        "{}{}",
        config.relay_service_url.trim_end_matches('/'),
        if moderation {
            "/admin/moderation/tee-rollout/allocate"
        } else {
            "/partner-client/tee-rollout/allocate"
        }
    );
    let request = serde_json::to_vec(&AllocateRequest {
        partner_instance_id: &config.client_instance_id,
        rollout_id,
        credential_registration_ids: ids,
    })
    .map_err(serialization_error)?;
    decode_api_response(
        &post_json_to_relay(config, &url, &request)?,
        "TEE rollout allocation",
    )
}

fn upload_placement(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    placement_id: &str,
    account: &StoredOAuthAccount,
) -> PartnerClientResult<()> {
    let now = unix_now();
    let mut upload_credential = account.credential_for_upload(now)?;
    let challenge = generate_protocol_challenge()?;
    let session_url = format!(
        "{}{}",
        config.relay_service_url.trim_end_matches('/'),
        if account.account_purpose == AccountPurpose::Moderation {
            "/admin/moderation/tee-rollout/sessions"
        } else {
            "/partner-e2ee-operator/rollout-sessions"
        }
    );
    let request = serde_json::to_vec(&RolloutSessionRequest {
        partner_instance_id: &config.client_instance_id,
        placement_id,
        protocol_version: PARTNER_E2EE_PROTOCOL_VERSION,
        challenge: &challenge,
    })
    .map_err(serialization_error)?;
    let session = decode_api_response(
        &post_json_to_relay(config, &session_url, &request)?,
        "TEE rollout E2EE session",
    )?;
    validate_partner_e2ee_session(config, database, &challenge, &session)?;
    let rollout_auth_mode = auth_mode_from_request(upload_credential.auth_mode.as_deref())?;
    if is_cpa_credential(account.channel_code.as_deref(), rollout_auth_mode) {
        enforce_cpa_session_trust(config, database, &session)?;
    }

    let prepare_url = format!(
        "{}{}",
        config.relay_service_url.trim_end_matches('/'),
        if account.account_purpose == AccountPurpose::Moderation {
            "/admin/moderation/tee-rollout/prepare"
        } else {
            "/partner-client/tee-rollout/prepare"
        }
    );
    let request = serde_json::to_vec(&RolloutPrepareRequest {
        partner_instance_id: &config.client_instance_id,
        placement_id,
        session_id: &session.session_id,
    })
    .map_err(serialization_error)?;
    let response: RolloutPreparationResponse = decode_api_response(
        &post_json_to_relay(config, &prepare_url, &request)?,
        "TEE rollout credential preparation",
    )?;
    let preparation = response.registration;
    if preparation.credential_registration_id
        != account
            .credential_registration_id
            .clone()
            .unwrap_or_default()
        || preparation.runtime_config_revision != account.runtime_config_revision
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialUploadProvisionIdMismatch,
            "TEE rollout preparation does not match the current account revision",
        ));
    }
    let sync_key =
        load_or_create_partner_credential_sync_key(database, config, now).map_err(store_error)?;
    upload_credential.proxy = configured_proxy(database, config, upload_credential.proxy.as_ref())?;
    let sealed_allowed_domains = if !account.allowed_upstream_domains.is_empty() {
        account.allowed_upstream_domains.clone()
    } else {
        let preset = crate::domain::allowed_domains::preset_domains_for_provider(
            &account.llm_provider_code,
        );
        if preset.is_empty() {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::TeeTrustPolicyDenied,
                format!(
                    "TEE rollout account '{}' has no locally persisted allowed upstream domains",
                    account.account_key
                ),
            ));
        }
        preset.iter().map(|value| (*value).to_string()).collect()
    };
    let sealed_allowed_domains_exact = account.allowed_upstream_domains_exact;
    let egress_source = upload_credential.egress_source.ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::AccountEgressRequired,
            "account egress is not configured",
        )
    })?;
    let _pending_binding = matches!(
        egress_source,
        primerouter_trust::PartnerAccountEgressSource::PartnerClient
            | primerouter_trust::PartnerAccountEgressSource::PartnerProxy
    )
    .then(|| {
        database.pending_egress.bind(
            &config.user_id,
            &preparation.credential_registration_id,
            preparation.runtime_config_revision,
            upload_credential.proxy.as_ref(),
            sealed_allowed_domains.clone(),
            sealed_allowed_domains_exact,
        )
    });
    let envelope = build_partner_credential_upload_envelope(
        &session,
        &preparation,
        &sync_key.sync_key_id,
        &sync_key.keypair,
        account.token_revision,
        PartnerCredentialUploadRequest {
            standby: true,
            local_installation: upload_credential.local_installation.clone(),
            egress_source,
            refresh_owner: upload_credential.refresh_owner,
            channel_id: response.channel_id,
            upstream_account_id: account.upstream_account_id.clone(),
            access_token: upload_credential.access_token.clone(),
            refresh_token: upload_credential.refresh_token.clone(),
            id_token: upload_credential.id_token.clone(),
            email: upload_credential.email.clone(),
            account_id: upload_credential.account_id.clone(),
            access_token_expires_at_unix: upload_credential.access_token_expires_at_unix,
            auth_mode: auth_mode_from_request(upload_credential.auth_mode.as_deref())?,
            cpa_provider: upload_credential.cpa_provider.clone(),
            cpa_auth_json: upload_credential.cpa_auth_json.clone(),
            web_session_cookie: upload_credential.web_session_cookie.clone(),
            organization_id: upload_credential.organization_id.clone(),
            organization_role: upload_credential.organization_role.clone(),
            proxy: upload_credential.proxy.clone(),
            allowed_upstream_domains: sealed_allowed_domains,
            allowed_upstream_domains_exact: sealed_allowed_domains_exact,
        },
    )?;
    let upload_url = format!(
        "{}{}",
        config.relay_service_url.trim_end_matches('/'),
        if account.account_purpose == AccountPurpose::Moderation {
            "/admin/moderation/partner-credentials"
        } else {
            "/relay/partner-credentials"
        }
    );
    let request = serde_json::to_vec(&envelope).map_err(serialization_error)?;
    // Relay/Worker owns the credential forwarding and upstream probe deadline.
    let status: crate::infrastructure::relay::RelayStatusResponse =
        post_json_to_relay_with_timeout(config, &upload_url, &request, None)
            .and_then(|response| decode_api_response(&response, "TEE rollout credential upload"))
            .map_err(|error| error.with_provision_request(preparation.provision_id.clone()))?;
    if status.provision_id != preparation.provision_id {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialUploadProvisionIdMismatch,
            "TEE rollout upload returned a different provision id",
        ));
    }
    if status.bootstrap_refresh.is_none() && upload_credential.access_token.trim().is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialRefreshResultInvalid,
            "Attested Worker did not return the bootstrapped OAuth credential",
        ));
    }
    if let Some(bootstrap_refresh) = status.bootstrap_refresh.as_ref() {
        crate::infrastructure::partner_llm_account::apply_rollout_bootstrap_refresh(
            database,
            config,
            &sync_key,
            &preparation,
            account.token_revision,
            &account.secret_fingerprint,
            &account.runtime_config_revision_id,
            bootstrap_refresh,
        )?;
    }
    Ok(())
}

fn configured_proxy(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    proxy: Option<&PartnerProxyConfig>,
) -> PartnerClientResult<Option<PartnerProxyConfig>> {
    let Some(proxy) = proxy else { return Ok(None) };
    database
        .partner_proxy_config(&config.user_id, &proxy.proxy_id)
        .map_err(store_error)
}

fn serialization_error(error: serde_json::Error) -> PartnerClientError {
    PartnerClientError::new(
        PartnerClientApiStatus::PartnerE2eeSessionRequestSerializationFailed,
        error.to_string(),
    )
    .with_source(error)
}

fn store_error(error: std::io::Error) -> PartnerClientError {
    PartnerClientError::new(
        PartnerClientApiStatus::CredentialLocalSaveVerificationFailed,
        error.to_string(),
    )
    .with_source(error)
}
