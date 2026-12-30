use crate::domain::account_command::ProvisioningPhase;
use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::credential_key::{
    credential_display_hint, credential_identity, normalize_request_expiry,
    partner_llm_account_key, upstream_account_id_from_request,
};
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::oauth_account::RuntimeConfigRevisionAction;
use crate::domain::option_text::non_empty_optional;
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::partner_llm_account::{
    LlmProviderChannelResponse, PartnerCredentialRegistrationPreparationResponse,
};
use crate::domain::provisioning::{auth_mode_from_request, channel_code_from_request};
use primerouter_core::account::{AccountPurpose, PartnerAccountKeyType};
use primerouter_trust::PartnerCredentialAuthMode;
use crate::infrastructure::coordination::store::AccountCommandStore;
use crate::infrastructure::credential::{OAuthAccountStore, embedded_partner_client_error};
use crate::infrastructure::credential_sync::load_or_create_partner_credential_sync_key;
use crate::infrastructure::database::PartnerDatabase;
use crate::infrastructure::partner_llm_account::list_llm_provider_channel_tree;
use crate::infrastructure::relay::{
    PartnerCredentialBootstrapRefreshResponse, RelayStatusResponse, decode_api_response,
    post_json_to_relay, post_json_to_relay_with_timeout,
};
use crate::infrastructure::trust::session::{is_cpa_credential, partner_e2ee_session_for_credential};
use crate::infrastructure::trust::util::unix_now;
use crate::infrastructure::trust::{
    PartnerCredentialUploadRequest, build_partner_credential_upload_envelope,
};

pub fn provision_partner_credential(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    request: ProvisionCredentialRequest,
    target_worker_name: Option<&str>,
    purpose_transition: bool,
    refresh_token: bool,
) -> PartnerClientResult<Vec<u8>> {
    let mut trace = CredentialUploadTrace::new();
    let result = provision_partner_credential_inner(
        database,
        config,
        request,
        target_worker_name,
        purpose_transition,
        refresh_token,
        &mut trace,
    );
    trace.finish(result.as_ref().err());
    result
}

struct CredentialUploadTrace {
    phase: ProvisioningPhase,
    started: std::time::Instant,
    phase_started: std::time::Instant,
    revision_id: String,
    provision_id: String,
}

impl CredentialUploadTrace {
    fn new() -> Self {
        Self {
            phase: ProvisioningPhase::ValidateLocal,
            started: std::time::Instant::now(),
            phase_started: std::time::Instant::now(),
            revision_id: String::new(),
            provision_id: String::new(),
        }
    }
    fn advance(&mut self, phase: ProvisioningPhase) {
        tracing::info!(
            revision_id = %self.revision_id,
            provision_id = %self.provision_id,
            phase = self.phase.as_str(),
            outcome = "completed",
            duration_ms = self.phase_started.elapsed().as_millis() as u64,
            "partner credential upload"
        );
        self.phase = phase;
        self.phase_started = std::time::Instant::now();
        tracing::info!(
            revision_id = %self.revision_id,
            provision_id = %self.provision_id,
            phase = self.phase.as_str(),
            outcome = "started",
            "partner credential upload"
        );
    }
    fn finish(&self, error: Option<&PartnerClientError>) {
        tracing::info!(
            revision_id = %self.revision_id,
            provision_id = %self.provision_id,
            phase = self.phase.as_str(),
            outcome = if error.is_some() { "failed" } else { "accepted" },
            error_code = error.map(PartnerClientError::error_code).unwrap_or("NONE"),
            phase_duration_ms = self.phase_started.elapsed().as_millis() as u64,
            total_duration_ms = self.started.elapsed().as_millis() as u64,
            "partner credential upload"
        );
    }
}

fn provision_partner_credential_inner(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    mut request: ProvisionCredentialRequest,
    target_worker_name: Option<&str>,
    purpose_transition: bool,
    refresh_token: bool,
    trace: &mut CredentialUploadTrace,
) -> PartnerClientResult<Vec<u8>> {
    request.normalize_secret_text();
    let llm_provider_code = request
        .llm_provider_code
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::LlmProviderCodeRequired,
                "LLM provider code is required",
            )
        })?;
    let auth_mode = auth_mode_from_request(request.auth_mode.as_deref())?;
    request.auth_mode = Some(auth_mode.as_wire_name().to_string());
    normalize_request_expiry(&mut request, unix_now())?;
    let upstream_account_id = upstream_account_id_from_request(&request)?;
    let channel = channel_from_request(config, &llm_provider_code, &request)?;
    let account_display_name = request.account_display_name().ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::AccountDisplayNameRequired,
            "account display name is required",
        )
    })?;

    let now = unix_now();
    let account_key = partner_llm_account_key(&llm_provider_code, &request)?;
    let local_account = OAuthAccountStore::load(database, config)
        .map_err(account_store_read_error)?
        .account(&account_key)
        .map_err(account_store_read_error)?
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::CredentialLocalSaveVerificationFailed,
                "saved credential was not found",
            )
        })?;
    let had_persisted_domains = !local_account.allowed_upstream_domains.is_empty();
    let sealed_allowed_domains = crate::domain::allowed_domains::resolve_official_channel_domains(
        &llm_provider_code,
        &channel.allowed_upstream_domains,
        &local_account.allowed_upstream_domains,
        &request.confirmed_allowed_upstream_domains,
        true,
    )?;
    let sealed_allowed_domains_exact = local_account.allowed_upstream_domains_exact;
    if !had_persisted_domains {
        let mut store =
            OAuthAccountStore::load(database, config).map_err(account_store_read_error)?;
        store
            .set_allowed_upstream_domains(
                &account_key,
                &sealed_allowed_domains,
                sealed_allowed_domains_exact,
                now,
            )
            .map_err(account_store_write_error)?;
    }
    let mut upload_credential = local_account.credential_for_upload(now)?;
    if refresh_token {
        // Only the encrypted candidate omits AT. Retain the stored credential and
        // the active serving binding until the replacement has been accepted.
        if !upload_credential.has_refresh_token()
            || upload_credential.refresh_owner
                != primerouter_trust::PartnerCredentialRefreshOwner::Worker
            || !auth_mode.supports_refresh()
        {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::OAuthRefreshTokenMissing,
                "manual OAuth refresh requires a locally maintained refresh token",
            ));
        }
        upload_credential.clear_access_token_for_refresh();
    }
    trace.revision_id = local_account.runtime_config_revision_id.clone();
    crate::infrastructure::local_login::require_current_login_for_upload(
        database,
        config,
        &local_account,
    )?;
    upload_credential.proxy = match local_account.credential.proxy.as_ref() {
        Some(proxy) => database
            .partner_proxy_config(&config.user_id, &proxy.proxy_id)
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::ProxyStoreReadFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?,
        None => None,
    };
    if upload_credential.refresh_owner
        == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
        && (upload_credential.egress_source
            == Some(primerouter_trust::PartnerAccountEgressSource::AttestedWorker)
            || upload_credential
                .proxy
                .as_ref()
                .is_some_and(|proxy| !proxy.is_fail_closed()))
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::LocalLoginEgressForbidden,
            "local login requires Client or non-direct proxy egress",
        ));
    }
    if upload_credential.refresh_owner
        == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
        && !auth_mode.is_cpa_oauth()
        && upload_credential
            .local_installation
            .as_ref()
            .is_none_or(|snapshot| !snapshot.valid_for(auth_mode))
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::LocalLoginChanged,
            "local login requires its current installation snapshot",
        ));
    }
    let (credential_identity, credential_identity_type) = credential_identity(&request)?;
    let egress_source = upload_credential.egress_source.ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::AccountEgressRequired,
            "account egress is not configured",
        )
    })?;
    if matches!(
        egress_source,
        primerouter_trust::PartnerAccountEgressSource::Proxy
            | primerouter_trust::PartnerAccountEgressSource::PartnerProxy
    ) != upload_credential.proxy.is_some()
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::AccountEgressProxyRequired,
            "account proxy and egress mode disagree",
        ));
    }
    if egress_source == primerouter_trust::PartnerAccountEgressSource::PartnerClient {
        tokio::runtime::Handle::current().block_on(
            crate::infrastructure::egress::require_supported_upload_exit(
                &llm_provider_code,
                auth_mode,
            ),
        )?;
    }
    trace.advance(ProvisioningPhase::PrepareRegistration);
    let preparation_request = PreparePartnerCredentialRegistrationRequest {
        local_installation: upload_credential.local_installation.clone(),
        account_purpose: (request.moderation || purpose_transition).then_some(
            if request.moderation {
                AccountPurpose::Moderation
            } else {
                AccountPurpose::Standard
            },
        ),
        target_worker_name: target_worker_name.map(str::to_owned),
        partner_instance_id: config.client_instance_id.clone(),
        channel_id: channel.channel_id.clone(),
        partner_llm_account_key: credential_identity.clone(),
        partner_llm_account_key_type: credential_identity_type,
        credential_auth_mode: auth_mode,
        refresh_owner: request.refresh_owner,
        configured_egress_source: egress_source,
        account_display_name: account_display_name.clone(),
        credential_registration_id: local_account.credential_registration_id.clone(),
        runtime_config_revision_action: local_account.runtime_config_revision_action,
        runtime_config_revision: local_account.runtime_config_revision,
        token_revision: local_account.token_revision,
        expected_runtime_config_revision: expected_runtime_config_revision(&local_account),
        runtime_config_revision_id: local_account.runtime_config_revision_id.clone(),
        upstream_account_id: Some(upstream_account_id.clone()),
        account_email: request.email.clone(),
        credential_hint: credential_display_hint(&request)?,
        bootstrap_refresh_requested: upload_credential.access_token.trim().is_empty()
            && upload_credential.has_refresh_token(),
    };
    let PreparedCredentialPlacement {
        registration: preparation,
        worker_name,
    } = match prepare_partner_credential_registration(
        config,
        &preparation_request,
        request.moderation || purpose_transition,
    ) {
        Ok(preparation) => preparation,
        Err(error) if is_registration_not_found(&error) => {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::CredentialRegistrationMissingOnRelay,
                "credential registration no longer exists on Relay",
            ));
        }
        Err(error) => return Err(error),
    };
    validate_preparation(&preparation, local_account.runtime_config_revision)?;
    trace.provision_id = preparation.provision_id.clone();
    {
        let mut store =
            OAuthAccountStore::load(database, config).map_err(account_store_read_error)?;
        store
            .mark_prepared(
                &account_key,
                &local_account.secret_fingerprint,
                &preparation.credential_registration_id,
                &preparation.binding_id,
                preparation.runtime_config_revision,
                &local_account.runtime_config_revision_id,
                preparation.attested_worker_generation,
                unix_now(),
            )
            .map_err(account_store_write_error)?;
    }
    trace.advance(ProvisioningPhase::E2eeSession);
    let cpa_channel = is_cpa_credential(Some(channel.channel_code.as_str()), auth_mode);
    let e2ee_session = partner_e2ee_session_for_credential(
        config,
        database,
        None,
        Some((&preparation, &worker_name)),
        cpa_channel,
    )?;
    trace.advance(ProvisioningPhase::SealCredential);
    let sync_key = match load_or_create_partner_credential_sync_key(database, config, now) {
        Ok(sync_key) => sync_key,
        Err(error) => {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::CredentialSyncKeyStoreFailed,
                error.to_string(),
            )
            .with_source(error));
        }
    };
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
        &e2ee_session,
        &preparation,
        &sync_key.sync_key_id,
        &sync_key.keypair,
        local_account.token_revision,
        PartnerCredentialUploadRequest {
            standby: false,
            local_installation: upload_credential.local_installation.clone(),
            egress_source: upload_credential.egress_source.ok_or_else(|| {
                PartnerClientError::new(
                    PartnerClientApiStatus::AccountEgressRequired,
                    "account egress is not configured",
                )
            })?,
            refresh_owner: upload_credential.refresh_owner,
            channel_id: channel.channel_id,
            upstream_account_id: upstream_account_id.clone(),
            access_token: upload_credential.access_token.clone(),
            refresh_token: upload_credential.refresh_token.clone(),
            id_token: upload_credential.id_token.clone(),
            email: upload_credential.email.clone(),
            account_id: upload_credential.account_id.clone(),
            access_token_expires_at_unix: upload_credential.access_token_expires_at_unix,
            auth_mode,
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
    let relay_path = if request.moderation {
        "/admin/moderation/partner-credentials"
    } else {
        "/relay/partner-credentials"
    };
    let relay_url = format!(
        "{}{}",
        config.relay_service_url.trim_end_matches('/'),
        relay_path
    );
    let envelope_json = match serde_json::to_vec(&envelope) {
        Ok(value) => value,
        Err(error) => {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::CredentialEnvelopeSerializationFailed,
                error.to_string(),
            )
            .with_source(error));
        }
    };
    trace.advance(ProvisioningPhase::ForwardAndVerify);
    // Relay/Worker owns the credential forwarding and upstream probe deadline;
    // a short client-side timeout causes premature retries that supersede an in-flight provision.
    let relay_response = post_json_to_relay_with_timeout(config, &relay_url, &envelope_json, None)
        .map_err(|error| error.with_provision_request(preparation.provision_id.clone()))?;
    let relay_status = decode_relay_status_response(&relay_response)
        .map_err(|error| error.with_provision_request(preparation.provision_id.clone()))?;
    if relay_status.provision_id != preparation.provision_id {
        let error = PartnerClientError::new(
            PartnerClientApiStatus::CredentialUploadProvisionIdMismatch,
            "partner credential upload returned a different provision id",
        );
        return Err(error);
    }
    if relay_status.bootstrap_refresh.is_none() && upload_credential.access_token.trim().is_empty()
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialRefreshResultInvalid,
            "Attested Worker did not return the bootstrapped OAuth credential",
        ));
    }
    trace.advance(ProvisioningPhase::CommitLocalAcceptance);
    let uploaded_secret_fingerprint =
        if let Some(bootstrap_refresh) = relay_status.bootstrap_refresh.as_ref() {
            apply_bootstrap_refresh(
                database,
                config,
                &sync_key,
                &local_account,
                &preparation,
                bootstrap_refresh,
            )?;
            OAuthAccountStore::load(database, config)
                .map_err(account_store_read_error)?
                .account(&account_key)
                .map_err(account_store_read_error)?
                .ok_or_else(|| {
                    PartnerClientError::new(
                        PartnerClientApiStatus::CredentialLocalSaveVerificationFailed,
                        "refreshed credential was not found before upload commit",
                    )
                })?
                .secret_fingerprint
        } else {
            local_account.secret_fingerprint.clone()
        };
    {
        let mut store =
            OAuthAccountStore::load(database, config).map_err(account_store_read_error)?;
        store
            .mark_uploaded(
                &account_key,
                &uploaded_secret_fingerprint,
                &preparation.credential_registration_id,
                &preparation.binding_id,
                preparation.runtime_config_revision,
                &local_account.runtime_config_revision_id,
                preparation.attested_worker_generation,
                unix_now(),
            )
            .map_err(account_store_write_error)?;
    }
    if !request.moderation
        && let Some(public_route_enabled) = request.initial_public_route_enabled
    {
        let command_store =
            AccountCommandStore::new(database.clone(), &config.user_id).map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::AccountCommandEnqueueFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?;
        if !command_store
            .account_configuration_intent_exists(&preparation.credential_registration_id)
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::AccountCommandEnqueueFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?
        {
            command_store
                .enqueue_account_configuration_intent(
                    &preparation.credential_registration_id,
                    AccountPurpose::Standard,
                    false,
                    public_route_enabled,
                    &request.label,
                    &[],
                    Some(false),
                    Some(public_route_enabled),
                    Some(&request.label),
                    Some(&[]),
                    unix_now(),
                )
                .map_err(|error| {
                    PartnerClientError::new(
                        PartnerClientApiStatus::AccountCommandEnqueueFailed,
                        error.to_string(),
                    )
                    .with_source(error)
                })?;
        }
    }
    Ok(relay_response)
}

pub(crate) fn apply_bootstrap_refresh(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    sync_key: &crate::infrastructure::credential_sync::PartnerCredentialSyncKey,
    account: &crate::domain::oauth_account::StoredOAuthAccount,
    preparation: &PartnerCredentialRegistrationPreparationResponse,
    result: &PartnerCredentialBootstrapRefreshResponse,
) -> PartnerClientResult<()> {
    let expected_operation_id = format!("bootstrap:{}", preparation.provision_id);
    let outer_valid = result.operation_id == expected_operation_id
        && result.credential_registration_id == preparation.credential_registration_id
        && result.binding_id == preparation.binding_id
        && result.runtime_config_revision == preparation.runtime_config_revision
        && result.attested_worker_generation == preparation.attested_worker_generation
        && result.previous_token_revision == 0
        && result.token_revision == account.token_revision
        && result.sync_key_id == sync_key.sync_key_id
        && result.access_token_expires_at_unix > 0;
    if !outer_valid {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialRefreshResultInvalid,
            "bootstrap OAuth refresh metadata does not match the upload binding",
        ));
    }
    let payload: primerouter_trust::PartnerCredentialRefreshResultPayload = sync_key
        .keypair
        .open_refresh_result_json(&result.operation_id, &result.sealed_payload)
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::CredentialRefreshResultDecryptionFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
    let payload_valid = payload.operation_id == result.operation_id
        && payload.credential_registration_id == result.credential_registration_id
        && payload.binding_id == result.binding_id
        && payload.runtime_config_revision == result.runtime_config_revision
        && payload.attested_worker_generation == result.attested_worker_generation
        && payload.previous_token_revision == result.previous_token_revision
        && payload.token_revision == result.token_revision
        && payload.sync_key_id == result.sync_key_id
        && payload.access_token_expires_at_unix == result.access_token_expires_at_unix
        && !payload.access_token.trim().is_empty();
    if !payload_valid {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialRefreshResultInvalid,
            "bootstrap OAuth refresh ciphertext does not match its response metadata",
        ));
    }
    OAuthAccountStore::load(database, config)
        .map_err(account_store_read_error)?
        .apply_bootstrap_refresh_result(
            &account.account_key,
            payload,
            &account.secret_fingerprint,
            &account.runtime_config_revision_id,
            unix_now(),
        )
        .map_err(|error| {
            embedded_partner_client_error(&error).unwrap_or_else(|| {
                PartnerClientError::new(
                    PartnerClientApiStatus::CredentialRefreshResultCommitFailed,
                    error.to_string(),
                )
                .with_source(error)
            })
        })?;
    Ok(())
}

pub(crate) fn apply_rollout_bootstrap_refresh(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    sync_key: &crate::infrastructure::credential_sync::PartnerCredentialSyncKey,
    preparation: &PartnerCredentialRegistrationPreparationResponse,
    expected_token_revision: u64,
    expected_secret_fingerprint: &str,
    expected_runtime_config_revision_id: &str,
    result: &PartnerCredentialBootstrapRefreshResponse,
) -> PartnerClientResult<()> {
    let expected_operation_id = format!("bootstrap:{}", preparation.provision_id);
    let outer_valid = result.operation_id == expected_operation_id
        && result.credential_registration_id == preparation.credential_registration_id
        && result.binding_id == preparation.binding_id
        && result.runtime_config_revision == preparation.runtime_config_revision
        && result.attested_worker_generation == preparation.attested_worker_generation
        && result.previous_token_revision == 0
        && result.token_revision == expected_token_revision
        && result.sync_key_id == sync_key.sync_key_id
        && result.access_token_expires_at_unix > 0;
    if !outer_valid {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialRefreshResultInvalid,
            "TEE rollout OAuth refresh metadata does not match the candidate binding",
        ));
    }
    let payload: primerouter_trust::PartnerCredentialRefreshResultPayload = sync_key
        .keypair
        .open_refresh_result_json(&result.operation_id, &result.sealed_payload)
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::CredentialRefreshResultDecryptionFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
    let payload_valid = payload.operation_id == result.operation_id
        && payload.credential_registration_id == result.credential_registration_id
        && payload.binding_id == result.binding_id
        && payload.runtime_config_revision == result.runtime_config_revision
        && payload.attested_worker_generation == result.attested_worker_generation
        && payload.previous_token_revision == result.previous_token_revision
        && payload.token_revision == result.token_revision
        && payload.sync_key_id == result.sync_key_id
        && payload.access_token_expires_at_unix == result.access_token_expires_at_unix
        && !payload.access_token.trim().is_empty();
    if !payload_valid {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialRefreshResultInvalid,
            "TEE rollout OAuth refresh ciphertext does not match its response metadata",
        ));
    }
    OAuthAccountStore::load(database, config)
        .map_err(account_store_read_error)?
        .apply_rollout_bootstrap_refresh_result(
            payload,
            expected_secret_fingerprint,
            expected_runtime_config_revision_id,
            unix_now(),
        )
        .map_err(|error| {
            embedded_partner_client_error(&error).unwrap_or_else(|| {
                PartnerClientError::new(
                    PartnerClientApiStatus::CredentialRefreshResultCommitFailed,
                    error.to_string(),
                )
                .with_source(error)
            })
        })?;
    Ok(())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PreparePartnerCredentialRegistrationRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    local_installation: Option<primerouter_trust::LocalInstallationFingerprint>,
    configured_egress_source: primerouter_trust::PartnerAccountEgressSource,
    refresh_owner: primerouter_trust::PartnerCredentialRefreshOwner,
    #[serde(skip_serializing_if = "Option::is_none")]
    account_purpose: Option<AccountPurpose>,
    target_worker_name: Option<String>,
    partner_instance_id: String,
    channel_id: String,
    partner_llm_account_key: String,
    partner_llm_account_key_type: PartnerAccountKeyType,
    credential_auth_mode: PartnerCredentialAuthMode,
    account_display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    credential_registration_id: Option<String>,
    runtime_config_revision_action: RuntimeConfigRevisionAction,
    runtime_config_revision: u64,
    token_revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    expected_runtime_config_revision: Option<u64>,
    runtime_config_revision_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    upstream_account_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    account_email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    credential_hint: Option<String>,
    bootstrap_refresh_requested: bool,
}

fn expected_runtime_config_revision(
    account: &crate::domain::oauth_account::StoredOAuthAccount,
) -> Option<u64> {
    match account.runtime_config_revision_action {
        RuntimeConfigRevisionAction::Register => None,
        RuntimeConfigRevisionAction::Rotate
        | RuntimeConfigRevisionAction::EgressChange
        | RuntimeConfigRevisionAction::Takeover => {
            Some(account.runtime_config_revision.max(2).saturating_sub(1))
        }
        RuntimeConfigRevisionAction::Restore => Some(account.runtime_config_revision),
    }
}

#[derive(serde::Deserialize)]
struct PreparedCredentialPlacement {
    #[serde(flatten)]
    registration: PartnerCredentialRegistrationPreparationResponse,
    #[serde(rename = "workerName")]
    worker_name: String,
}

fn prepare_partner_credential_registration(
    config: &PartnerClientContext,
    request: &PreparePartnerCredentialRegistrationRequest,
    moderation: bool,
) -> PartnerClientResult<PreparedCredentialPlacement> {
    let path = if moderation {
        "/admin/moderation/partner-credentials/prepare"
    } else {
        "/relay/partner-credentials/prepare"
    };
    let url = format!("{}{}", config.relay_service_url.trim_end_matches('/'), path);
    let request = serde_json::to_vec(&request).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::CredentialPreparationRequestSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let body = post_json_to_relay(config, &url, &request)?;
    decode_api_response(&body, "prepare partner credential registration")
}

fn is_registration_not_found(error: &PartnerClientError) -> bool {
    error.remote_error().is_some_and(|identity| {
        identity.biz_code() == crate::domain::error_codes::PARTNER_LLM_ACCOUNT_NOT_FOUND
    })
}

fn validate_preparation(
    preparation: &PartnerCredentialRegistrationPreparationResponse,
    expected_revision: u64,
) -> PartnerClientResult<()> {
    if preparation.provision_id.trim().is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialPreparationProvisionIdMissing,
            "credential preparation returned an empty provision id",
        ));
    }
    if preparation.credential_registration_id.trim().is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialPreparationRegistrationIdMissing,
            "credential preparation returned an empty credential registration id",
        ));
    }
    if preparation.binding_id.trim().is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialPreparationBindingIdMissing,
            "credential preparation returned an empty binding id",
        ));
    }
    if preparation.attested_worker_generation == 0 {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialPreparationWorkerGenerationInvalid,
            "credential preparation returned generation zero",
        ));
    }
    if preparation.runtime_config_revision != expected_revision {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialPreparationRevisionMismatch,
            format!(
                "credential preparation returned revision {}, expected {expected_revision}",
                preparation.runtime_config_revision
            ),
        ));
    }
    Ok(())
}

fn decode_relay_status_response(body: &[u8]) -> PartnerClientResult<RelayStatusResponse> {
    let status: RelayStatusResponse = serde_json::from_slice(body).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::CredentialUploadResponseJsonInvalid,
            error.to_string(),
        )
        .with_source(error)
    })?;
    if status.provision_id.trim().is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialUploadProvisionIdMissing,
            "partner credential upload response did not include provisionId",
        ));
    }
    Ok(status)
}

fn channel_from_request(
    config: &PartnerClientContext,
    llm_provider_code: &str,
    request: &ProvisionCredentialRequest,
) -> PartnerClientResult<LlmProviderChannelResponse> {
    let requested_channel_id = non_empty_optional(&request.channel_id);
    let requested_channel_code = channel_code_from_request(request)?;
    let channels = list_llm_provider_channel_tree(config)?
        .into_iter()
        .flat_map(|provider_tree| provider_tree.channels.into_iter())
        .filter(|channel| channel.llm_provider_code == llm_provider_code)
        .collect::<Vec<_>>();
    let channel = channels
            .into_iter()
            .find(|channel| channel.channel_code == requested_channel_code
                && requested_channel_id.as_ref().is_none_or(|id| channel.channel_id == *id))
        .ok_or_else(|| {
            PartnerClientError::new(PartnerClientApiStatus::LlmProviderChannelUnavailable, format!(
                "LLM provider channel is not available: {llm_provider_code}/{requested_channel_code}"
            ))
        })?;
    let auth_mode = auth_mode_from_request(request.auth_mode.as_deref())?;
    if !channel
        .credential_auth_modes
        .iter()
        .any(|mode| mode == auth_mode.as_wire_name())
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialAuthModeUnsupported,
            format!(
                "channel {llm_provider_code}/{requested_channel_code} does not support this credential auth mode"
            ),
        ));
    }
    Ok(channel)
}

fn account_store_read_error(error: std::io::Error) -> PartnerClientError {
    PartnerClientError::new(
        PartnerClientApiStatus::LocalAccountStoreReadFailed,
        error.to_string(),
    )
    .with_source(error)
}

fn account_store_write_error(error: std::io::Error) -> PartnerClientError {
    if error.kind() == std::io::ErrorKind::WouldBlock {
        return PartnerClientError::new(
            PartnerClientApiStatus::CredentialOperationSuperseded,
            error.to_string(),
        )
        .with_source(error);
    }
    embedded_partner_client_error(&error).unwrap_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::LocalAccountStoreWriteFailed,
            error.to_string(),
        )
        .with_source(error)
    })
}
