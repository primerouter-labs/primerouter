use crate::application::config::AttestedWorkerConfig;
use crate::domain::credential::{
    PartnerCredentialFence, PartnerCredentialRegistration, PartnerCredentialRole,
    openai_account_id_from_token, partner_llm_account_identity,
};
use crate::domain::enclave_attested_worker::EnclaveAttestedWorker;
use crate::domain::error::{
    AttestedWorkerApiStatus, AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::ErrorClassifier;
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use crate::ports::account_probe::PartnerLlmAccountProbePort;
use crate::ports::credential::PartnerCredentialRepository;
use crate::ports::oauth_refresh::{OAuthRefreshOutcome, PartnerOAuthRefreshPort};
use primerouter_trust::{
    PartnerCredentialAuthMode, PartnerCredentialPayload, PartnerCredentialRefreshOwner,
    SealedAttestedWorkerPayload,
};
use std::time::Instant;
use tonic::transport::Channel;

pub(crate) struct ProvisionPartnerCredentialResult {
    pub(crate) fence: PartnerCredentialFence,
    pub(crate) bootstrap_refresh: Option<BootstrapRefreshResult>,
    pub(crate) authorization_verified_at_unix_millis: Option<u64>,
}

pub(crate) struct BootstrapRefreshResult {
    pub(crate) operation_id: String,
    pub(crate) previous_token_revision: u64,
    pub(crate) token_revision: u64,
    pub(crate) sync_key_id: String,
    pub(crate) access_token_expires_at_unix: u64,
    pub(crate) sealed_payload: primerouter_trust::SealedPartnerClientPayload,
}

pub(crate) struct ProvisionPartnerCredentialCommand {
    pub(crate) expected_egress_source: primerouter_trust::PartnerAccountEgressSource,
    pub(crate) expected_refresh_owner: primerouter_trust::PartnerCredentialRefreshOwner,
    pub(crate) provision_id: String,
    pub(crate) session_id: String,
    pub(crate) llm_provider_id: String,
    pub(crate) llm_provider_code: String,
    pub(crate) channel_id: String,
    pub(crate) channel_code: String,
    pub(crate) expected_partner_llm_account_key: String,
    pub(crate) expected_partner_llm_account_key_type: String,
    pub(crate) fence: PartnerCredentialFence,
    pub(crate) expected_token_revision: u64,
    pub(crate) expected_sync_key_id: String,
    pub(crate) expected_access_token_expires_at_unix: u64,
    pub(crate) sealed_payload: SealedAttestedWorkerPayload,
    pub(crate) user_id: Option<String>,
    pub(crate) upstream_route: AttestedWorkerUpstreamRoute,
    pub(crate) request_fingerprint_context_json: String,
    pub(crate) fingerprint_timezone: String,
    pub(crate) moderation_max_concurrency: Option<usize>,
    pub(crate) moderation_schedulable_profile_keys: Vec<String>,
    pub(crate) standby: bool,
    pub(crate) retain_existing_bindings: bool,
    pub(crate) moderation: bool,
    pub(crate) account_purpose: String,
    pub(crate) org_id: Option<String>,
}

pub(crate) async fn provision_partner_credential(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    enclave_attested_worker: &EnclaveAttestedWorker,
    partner_credentials: &dyn PartnerCredentialRepository,
    account_probe: &dyn PartnerLlmAccountProbePort,
    oauth_refresh: &dyn PartnerOAuthRefreshPort,
    command: ProvisionPartnerCredentialCommand,
) -> AttestedWorkerResult<ProvisionPartnerCredentialResult> {
    let provision_started = Instant::now();
    command
        .fence
        .validate()
        .map_err(|field| AttestedWorkerError::InvalidCredentialFence { field })?;
    if command.provision_id.trim().is_empty()
        || command.session_id.trim().is_empty()
        || command.llm_provider_id.trim().is_empty()
        || command.llm_provider_code.trim().is_empty()
        || command.channel_id.trim().is_empty()
        || command.channel_code.trim().is_empty()
        || command.expected_partner_llm_account_key.trim().is_empty()
        || command
            .expected_partner_llm_account_key_type
            .trim()
            .is_empty()
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
            "provision partner credential",
            "provision, session, provider, channel, and prepared account identity are required",
        ));
    }

    let credential: PartnerCredentialPayload = enclave_attested_worker
        .open_sealed_attested_worker_json(&command.session_id, &command.sealed_payload)?;
    ensure_inner_fence_matches_outer(&credential, &command.fence, command.standby)?;
    crate::domain::credential::validate_prepared_egress(
        &credential,
        command.expected_egress_source,
        &command.upstream_route,
    )?;
    if credential.token_revision == 0
        || credential.token_revision != command.expected_token_revision
        || credential.sync_key_id.trim().is_empty()
        || credential.sync_public_key_b64.trim().is_empty()
        || credential.sync_key_id != command.expected_sync_key_id
        || credential.access_token_expires_at_unix.unwrap_or_default()
            != command.expected_access_token_expires_at_unix
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
            "validate provisioned credential lifecycle metadata",
            "token revision, sync key, or access-token expiry does not match the sealed payload",
        ));
    }

    let identity =
        partner_llm_account_identity(&command.llm_provider_code, &credential).map_err(|error| {
            AttestedWorkerError::runtime(
                crate::domain::error::AttestedWorkerRuntimeStatus::PartnerAccountIdentityResolutionFailed,
                "resolve partner LLM account identity",
                error,
            )
        })?;
    if identity.key != command.expected_partner_llm_account_key {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ProvisionAccountKeyMismatch,
            "validate provisioned account identity",
            "sealed credential account key does not match prepared account key",
        ));
    }
    if identity.key_type != command.expected_partner_llm_account_key_type {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ProvisionAccountKeyTypeMismatch,
            "validate provisioned account identity",
            "sealed credential account key type does not match prepared account key type",
        ));
    }

    let is_byok = command.account_purpose.trim().eq_ignore_ascii_case("BYOK");
    if is_byok && command.moderation {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
            "validate BYOK credential purpose",
            "BYOK credentials cannot be provisioned as moderation credentials",
        ));
    }
    if is_byok && credential.auth_mode != primerouter_trust::PartnerCredentialAuthMode::ApiKey {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
            "validate BYOK credential auth mode",
            "BYOK credentials require API Key authentication",
        ));
    }
    let role = if command.moderation && command.standby {
        PartnerCredentialRole::StandbyModeration
    } else if command.moderation {
        PartnerCredentialRole::Moderation
    } else if is_byok && command.standby {
        PartnerCredentialRole::StandbyByok
    } else if is_byok {
        PartnerCredentialRole::Byok
    } else if command.standby {
        PartnerCredentialRole::Standby
    } else {
        PartnerCredentialRole::Active
    };
    let moderation_fingerprint_seed = if command.moderation {
        if command.fingerprint_timezone.trim().is_empty() {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
                "validate moderation credential runtime metadata",
                "fingerprint timezone is required for moderation credentials",
            ));
        }
        Some(
            RequestFingerprintContext::parse(&command.request_fingerprint_context_json)
                .ok_or_else(|| {
                    AttestedWorkerError::runtime_message(
                        AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
                        "validate moderation credential runtime metadata",
                        "fingerprint seed is required for moderation credentials",
                    )
                })?,
        )
    } else {
        None
    };
    let mut credential = credential;
    let exact_domains = if is_byok {
        if !credential.allowed_upstream_domains_exact {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::AllowedUpstreamHostRejected,
                "validate BYOK allowed upstream domains",
                "BYOK credentials must seal exact allowed upstream hosts",
            ));
        }
        true
    } else {
        credential.allowed_upstream_domains_exact
    };
    credential.allowed_upstream_domains =
        primerouter_trust::domain_allowlist::normalize_allowed_domains(
            &credential.allowed_upstream_domains,
            exact_domains,
        )
        .map_err(|error| {
            let status = match error {
                primerouter_trust::domain_allowlist::DomainAllowlistError::EmptyAllowlist => {
                    AttestedWorkerRuntimeStatus::AllowedUpstreamHostMissing
                }
                _ => AttestedWorkerRuntimeStatus::AllowedUpstreamHostRejected,
            };
            AttestedWorkerError::runtime_message(
                status,
                "validate sealed allowed upstream domains",
                error.to_string(),
            )
        })?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::SystemTimeReadFailed,
                "validate local login expiry",
                error,
            )
        })?
        .as_secs();
    if !crate::domain::credential::valid_local_login_payload(
        &credential,
        command.expected_refresh_owner,
        now,
    ) {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
            "validate official-client credential",
            "credential refresh ownership must match Relay policy; local logins require an unexpired access token without refresh or ID tokens",
        ));
    }
    let emit_hosted_oauth_login = !command.standby
        && !command.moderation
        && credential.refresh_owner != PartnerCredentialRefreshOwner::OfficialClient
        && credential.auth_mode != PartnerCredentialAuthMode::ApiKey
        && !credential.auth_mode.is_cpa_oauth()
        && command.fence.runtime_config_revision == 1
        && credential.token_revision == 1
        && partner_credentials
            .get_for_maintenance(&command.fence)
            .is_none();
    let mut bootstrap_refresh = false;
    if credential.access_token.trim().is_empty() {
        bootstrap_refresh = true;
        if !credential.auth_mode.supports_refresh() {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
                "bootstrap OAuth credential",
                "an empty access token is only valid for refreshable OAuth credentials",
            ));
        }
        if !credential.auth_mode.is_cpa_oauth()
            && credential
                .refresh_token
                .as_deref()
                .is_none_or(|value| value.trim().is_empty())
        {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::OAuthRefreshTokenMissing,
                "bootstrap OAuth credential",
                "refresh token is required when access token is empty",
            ));
        }
        if let Some(existing) = partner_credentials
            .get_for_maintenance(&command.fence)
            .filter(|existing| {
                existing.llm_provider_code == command.llm_provider_code
                    && existing.channel_id == command.channel_id
                    && existing.partner_llm_account_key == identity.key
                    && existing.token_revision() == credential.token_revision
                    && existing.sync_key_id() == credential.sync_key_id
            })
        {
            credential = existing.credential_payload();
        } else {
            let bootstrap_fingerprint =
                RequestFingerprintContext::parse(&command.request_fingerprint_context_json);
            crate::domain::credential::validate_local_fingerprint(
                &credential,
                bootstrap_fingerprint.as_ref(),
            )?;
            let bootstrap = crate::domain::credential::StoredPartnerCredential::from_registration(
                PartnerCredentialRegistration {
                    retain_existing_bindings: command.retain_existing_bindings,
                    fence: command.fence.clone(),
                    llm_provider_id: command.llm_provider_id.clone(),
                    llm_provider_code: command.llm_provider_code.clone(),
                    channel_id: command.channel_id.clone(),
                    channel_code: command.channel_code.clone(),
                    partner_llm_account_key: identity.key.clone(),
                    partner_llm_account_key_type: identity.key_type.to_string(),
                    account_tier: String::new(),
                    organization_id: None,
                    organization_role: None,
                    rate_limit_tier: None,
                    antigravity_project_id: None,
                    antigravity_web_search_model_ids: Vec::new(),
                    antigravity_web_search_api_providers: std::collections::BTreeMap::new(),
                    role,
                    org_id: command.org_id.clone(),
                    upstream_route: command.upstream_route.clone(),
                    moderation_fingerprint_seed: moderation_fingerprint_seed.clone(),
                    moderation_fingerprint_timezone: command.fingerprint_timezone.clone(),
                    moderation_max_concurrency: command.moderation_max_concurrency,
                    moderation_schedulable_profile_keys: command
                        .moderation_schedulable_profile_keys
                        .clone(),
                    credential: credential.clone(),
                    bootstrap_refresh: false,
                },
            );
            let emit_refresh_event =
                !emit_hosted_oauth_login && !command.standby && !command.moderation;
            let refreshed = match oauth_refresh
                .refresh(
                    command.upstream_route.clone(),
                    &bootstrap,
                    bootstrap_fingerprint.as_ref(),
                    emit_refresh_event,
                )
                .await
            {
                Ok(outcome) => outcome,
                Err(error) => {
                    if emit_hosted_oauth_login {
                        crate::infrastructure::compat_session::on_oauth_login_completed(
                            worker_config,
                            relay_channel,
                            &bootstrap,
                            bootstrap_fingerprint.as_ref(),
                            provision_started.elapsed().as_millis() as u64,
                            false,
                            false,
                            false,
                        );
                    }
                    return Err(error);
                }
            };
            let tokens = match refreshed {
                OAuthRefreshOutcome::Refreshed(tokens) => tokens,
                OAuthRefreshOutcome::Rejected(rejection) => {
                    if emit_hosted_oauth_login {
                        crate::infrastructure::compat_session::on_oauth_login_completed(
                            worker_config,
                            relay_channel,
                            &bootstrap,
                            bootstrap_fingerprint.as_ref(),
                            provision_started.elapsed().as_millis() as u64,
                            false,
                            false,
                            false,
                        );
                    }
                    let reason = rejection
                        .upstream_error_description
                        .clone()
                        .or_else(|| {
                            (!rejection.failure.upstream_error_code.is_empty())
                                .then(|| rejection.failure.upstream_error_code.clone())
                        })
                        .unwrap_or_else(|| "OAuth refresh was rejected".to_string());
                    return Err(AttestedWorkerError::from_decision_http(
                        command.llm_provider_code.clone(),
                        rejection.failure_status,
                        reason,
                        rejection.failure,
                        Vec::new(),
                    ));
                }
            };
            let expires_in_seconds = tokens.expires_in_seconds.max(1);
            if credential.auth_mode == primerouter_trust::PartnerCredentialAuthMode::Codex
                && let Some(claimed_account_id) = tokens
                    .id_token
                    .as_deref()
                    .and_then(openai_account_id_from_token)
                    .or_else(|| openai_account_id_from_token(&tokens.access_token))
                && credential.account_id.as_deref() != Some(claimed_account_id.as_str())
            {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::ProvisionAccountKeyMismatch,
                    "validate bootstrapped OAuth credential identity",
                    "OAuth token account id does not match the requested Codex account id",
                ));
            }
            credential.access_token = tokens.access_token;
            credential.refresh_token = tokens
                .refresh_token
                .filter(|value| !value.trim().is_empty())
                .or_else(|| credential.refresh_token.take());
            credential.id_token = tokens
                .id_token
                .filter(|value| !value.trim().is_empty())
                .or_else(|| credential.id_token.take());
            if let Some(cpa_auth_json) = tokens.cpa_auth_json {
                credential.cpa_auth_json = Some(cpa_auth_json);
            }
            credential.access_token_expires_at_unix = Some(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
                    .saturating_add(expires_in_seconds),
            );
        }
    }

    let request_fingerprint =
        RequestFingerprintContext::parse(&command.request_fingerprint_context_json);
    if credential.auth_mode == PartnerCredentialAuthMode::ApiKey
        && let Some(execution) = request_fingerprint
            .as_ref()
            .and_then(|context| context.execution.as_ref())
    {
        crate::infrastructure::provider::api_key::validate_config_against_allowed_domains(
            execution,
            &credential.allowed_upstream_domains,
            exact_domains || execution.custom_endpoint,
        )?;
    }
    crate::domain::credential::validate_local_fingerprint(
        &credential,
        request_fingerprint.as_ref(),
    )?;
    let profile_probe_started_at_unix_millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::AccountProbeClockReadFailed,
                "read credential profile probe start time",
                error,
            )
        })?
        .as_millis() as u64;
    let profile_probe = account_probe
        .probe_partner_credential_profile(
            command.upstream_route.clone(),
            &command.llm_provider_id,
            &command.llm_provider_code,
            &command.channel_id,
            &command.channel_code,
            &credential,
            request_fingerprint.as_ref(),
        )
        .await;
    if !profile_probe.successful {
        if emit_hosted_oauth_login {
            let failed_credential =
                crate::domain::credential::StoredPartnerCredential::from_registration(
                    PartnerCredentialRegistration {
                        retain_existing_bindings: command.retain_existing_bindings,
                        fence: command.fence.clone(),
                        llm_provider_id: command.llm_provider_id.clone(),
                        llm_provider_code: command.llm_provider_code.clone(),
                        channel_id: command.channel_id.clone(),
                        channel_code: command.channel_code.clone(),
                        partner_llm_account_key: identity.key.clone(),
                        partner_llm_account_key_type: identity.key_type.to_string(),
                        account_tier: String::new(),
                        organization_id: profile_probe.profile.organization_id.clone(),
                        organization_role: profile_probe.profile.organization_role.clone(),
                        rate_limit_tier: profile_probe.profile.rate_limit_tier.clone(),
                        antigravity_project_id: profile_probe.profile.project_id.clone(),
                        antigravity_web_search_model_ids: Vec::new(),
                        antigravity_web_search_api_providers: std::collections::BTreeMap::new(),
                        upstream_route: command.upstream_route.clone(),
                        moderation_fingerprint_seed: None,
                        moderation_fingerprint_timezone: String::new(),
                        moderation_max_concurrency: None,
                        moderation_schedulable_profile_keys: Vec::new(),
                        role,
                        org_id: command.org_id.clone(),
                        credential: credential.clone(),
                        bootstrap_refresh,
                    },
                );
            crate::infrastructure::compat_session::on_oauth_login_completed(
                worker_config,
                relay_channel,
                &failed_credential,
                request_fingerprint.as_ref(),
                provision_started.elapsed().as_millis() as u64,
                false,
                false,
                profile_probe.profile.organization_role.is_some(),
            );
        }
        let decision = profile_probe.failure.unwrap_or_else(|| {
            ErrorClassifier::classify_status(
                AttestedWorkerApiStatus::Runtime(
                    AttestedWorkerRuntimeStatus::PartnerAccountTierMissing,
                ),
                String::new(),
            )
        });
        let reason = "credential profile probe failed before account tier verification";
        return Err(AttestedWorkerError::from_decision(
            command.llm_provider_code.clone(),
            reason,
            decision,
            profile_probe.quota_windows,
        ));
    }
    let verified_account_tier = if profile_probe.profile.account_tier_verified {
        profile_probe.profile.account_tier.clone()
    } else {
        String::new()
    };
    if verified_account_tier.trim().is_empty() {
        let diagnostic = format!(
            "account tier missing; probeErrorCode={}; upstreamStatus={}; upstreamErrorCode={}",
            profile_probe
                .failure
                .as_ref()
                .map(|failure| failure.canonical_error_code.as_str())
                .unwrap_or("NONE"),
            profile_probe
                .failure
                .as_ref()
                .filter(|failure| failure.upstream_status_code > 0)
                .map(|failure| failure.upstream_status_code.to_string())
                .unwrap_or_else(|| "NONE".to_string()),
            profile_probe
                .failure
                .as_ref()
                .filter(|failure| !failure.upstream_error_code.is_empty())
                .map(|failure| failure.upstream_error_code.as_str())
                .unwrap_or("NONE")
        );
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::PartnerAccountTierMissing,
            "validate provisioned account profile",
            diagnostic,
        ));
    }
    let owner_user_id = command
        .user_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(AttestedWorkerError::MissingEnvelopeUserId {
            envelope: "partner credential envelope",
        })?;
    let _ = owner_user_id;

    let registration = PartnerCredentialRegistration {
        retain_existing_bindings: command.retain_existing_bindings,
        fence: command.fence.clone(),
        llm_provider_id: command.llm_provider_id.clone(),
        llm_provider_code: command.llm_provider_code.clone(),
        channel_id: command.channel_id.clone(),
        channel_code: command.channel_code.clone(),
        partner_llm_account_key: identity.key.clone(),
        partner_llm_account_key_type: identity.key_type.to_string(),
        account_tier: verified_account_tier,
        organization_id: profile_probe.profile.organization_id.clone(),
        organization_role: profile_probe.profile.organization_role.clone(),
        rate_limit_tier: profile_probe.profile.rate_limit_tier.clone(),
        antigravity_project_id: profile_probe.profile.project_id.clone(),
        antigravity_web_search_model_ids: crate::domain::credential::extract_web_search_model_ids(
            profile_probe.capabilities_json.as_deref(),
        ),
        antigravity_web_search_api_providers:
            crate::domain::credential::extract_web_search_api_providers(
                profile_probe.capabilities_json.as_deref(),
            ),
        upstream_route: command.upstream_route,
        moderation_fingerprint_seed,
        moderation_fingerprint_timezone: command.fingerprint_timezone,
        moderation_max_concurrency: command.moderation_max_concurrency,
        moderation_schedulable_profile_keys: command.moderation_schedulable_profile_keys,
        role,
        org_id: command.org_id,
        credential: credential.clone(),
        bootstrap_refresh,
    };
    let cpa_sync_candidate = credential
        .auth_mode
        .is_cpa_oauth()
        .then(|| crate::domain::credential::StoredPartnerCredential::from_registration(registration.clone()));
    partner_credentials.upsert(registration)?;
    if let Some(stored) = cpa_sync_candidate
        && let Err(error) = crate::infrastructure::cpa::sync_credential(&stored).await
    {
        let _ = partner_credentials.remove_exact(&command.fence, Some(credential.token_revision));
        return Err(error);
    }
    if !command.standby
        && !command.moderation
        && let Some(updated) = partner_credentials.get_for_maintenance(&command.fence)
    {
        crate::infrastructure::compat_session::on_credential_updated(&updated);
        if emit_hosted_oauth_login {
            crate::infrastructure::compat_session::on_oauth_login_completed(
                worker_config,
                relay_channel,
                &updated,
                request_fingerprint.as_ref(),
                provision_started.elapsed().as_millis() as u64,
                true,
                profile_probe.successful,
                updated.organization_role.is_some(),
            );
        }
    }

    let bootstrap_refresh = if bootstrap_refresh {
        let expires_at_unix = credential.access_token_expires_at_unix.ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::OAuthRefreshResponseInvalid,
                "prepare bootstrap OAuth refresh result",
                "refreshed OAuth credential has no access-token expiry",
            )
        })?;
        let payload = primerouter_trust::PartnerCredentialRefreshResultPayload {
            operation_id: format!("bootstrap:{}", command.provision_id),
            credential_registration_id: command.fence.credential_registration_id.clone(),
            binding_id: command.fence.binding_id.clone(),
            runtime_config_revision: command.fence.runtime_config_revision,
            attested_worker_generation: command.fence.attested_worker_generation,
            previous_token_revision: 0,
            token_revision: credential.token_revision,
            sync_key_id: credential.sync_key_id.clone(),
            access_token: credential.access_token.clone(),
            refresh_token: credential.refresh_token.clone(),
            id_token: credential.id_token.clone(),
            access_token_expires_at_unix: expires_at_unix,
        };
        let sealed_payload = primerouter_trust::crypto::seal_refresh_result_to_partner_client(
            &credential.sync_public_key_b64,
            &payload.operation_id,
            &payload,
        )
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::OAuthRefreshResultSealFailed,
                "seal bootstrap OAuth refresh result",
                error,
            )
        })?;
        Some(BootstrapRefreshResult {
            operation_id: payload.operation_id.clone(),
            previous_token_revision: payload.previous_token_revision,
            token_revision: payload.token_revision,
            sync_key_id: payload.sync_key_id.clone(),
            access_token_expires_at_unix: payload.access_token_expires_at_unix,
            sealed_payload,
        })
    } else {
        None
    };

    Ok(ProvisionPartnerCredentialResult {
        fence: command.fence,
        bootstrap_refresh,
        authorization_verified_at_unix_millis: matches!(
            profile_probe.success_scope,
            crate::domain::account_status::SUCCESS_SCOPE_AUTH
                | crate::domain::account_status::SUCCESS_SCOPE_FULL
        )
        .then_some(profile_probe_started_at_unix_millis),
    })
}

fn ensure_inner_fence_matches_outer(
    credential: &PartnerCredentialPayload,
    outer: &PartnerCredentialFence,
    standby: bool,
) -> AttestedWorkerResult<()> {
    let inner = PartnerCredentialFence::new(
        credential.credential_registration_id.clone(),
        credential.binding_id.clone(),
        credential.runtime_config_revision,
        outer.attested_worker_generation,
    );
    inner
        .validate()
        .map_err(|field| AttestedWorkerError::InvalidCredentialFence { field })?;
    if inner.credential_registration_id != outer.credential_registration_id {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ProvisionCredentialRegistrationIdMismatch,
            "validate provisioned credential fence",
            "sealed credential registration id does not match outer fence",
        ));
    }
    if inner.binding_id != outer.binding_id {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ProvisionCredentialBindingIdMismatch,
            "validate provisioned credential fence",
            "sealed credential binding id does not match outer fence",
        ));
    }
    if inner.runtime_config_revision != outer.runtime_config_revision {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ProvisionCredentialRuntimeRevisionMismatch,
            "validate provisioned credential fence",
            "sealed credential runtime revision does not match outer fence",
        ));
    }
    let generation_matches = if standby {
        credential.attested_worker_generation.is_none()
    } else {
        credential.attested_worker_generation == Some(outer.attested_worker_generation)
    };
    if !generation_matches {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ProvisionCredentialWorkerGenerationMismatch,
            "validate provisioned credential fence",
            if standby {
                "sealed standby credential must not contain Worker generation"
            } else {
                "sealed credential Worker generation does not match outer fence"
            },
        ));
    }
    Ok(())
}
