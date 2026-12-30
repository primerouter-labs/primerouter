use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use primerouter_trust::{
    PartnerCredentialAuthMode, PartnerCredentialPayload, PartnerCredentialRefreshResultPayload,
    PartnerProxyConfig,
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroize;

use crate::domain::error::{AttestedWorkerError, AttestedWorkerResult};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;

pub(crate) fn validate_prepared_egress(
    credential: &PartnerCredentialPayload,
    expected_source: primerouter_trust::PartnerAccountEgressSource,
    route: &AttestedWorkerUpstreamRoute,
) -> AttestedWorkerResult<()> {
    let expected_route = if matches!(
        credential.egress_source,
        primerouter_trust::PartnerAccountEgressSource::PartnerClient
            | primerouter_trust::PartnerAccountEgressSource::PartnerProxy
    ) {
        crate::domain::upstream_route::AttestedWorkerUpstreamRouteMode::Partner
    } else {
        crate::domain::upstream_route::AttestedWorkerUpstreamRouteMode::AttestedWorker
    };
    if credential.egress_source != expected_source
        || route.mode != expected_route
        || matches!(
            credential.egress_source,
            primerouter_trust::PartnerAccountEgressSource::Proxy
                | primerouter_trust::PartnerAccountEgressSource::PartnerProxy
        ) != credential.proxy.is_some()
    {
        return Err(AttestedWorkerError::runtime_message(
            crate::domain::error::AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
            "validate account egress policy",
            "sealed account egress policy differs from the prepared configuration or proxy payload",
        ));
    }
    Ok(())
}

pub(crate) fn valid_local_login_payload(
    credential: &PartnerCredentialPayload,
    expected_owner: primerouter_trust::PartnerCredentialRefreshOwner,
    now: u64,
) -> bool {
    let valid_official_client_cpa = credential.auth_mode.is_cpa_oauth()
        && credential.refresh_token.is_none()
        && credential.local_installation.is_none()
        && credential.egress_source
            != primerouter_trust::PartnerAccountEgressSource::AttestedWorker
        && credential
            .proxy
            .as_ref()
            .is_none_or(primerouter_trust::PartnerProxyConfig::is_fail_closed)
        && credential.id_token.is_none()
        && (!credential.access_token.trim().is_empty()
            || credential
                .cpa_auth_json
                .as_deref()
                .is_some_and(|raw| !raw.trim().is_empty()))
        && credential
            .access_token_expires_at_unix
            .is_some_and(|expiry| expiry > now);

    credential.refresh_owner == expected_owner
        && (credential.refresh_owner
            == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
            || (credential.local_installation.is_none()
                && credential.web_session_cookie.is_none()))
        && (credential.refresh_owner
            != primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
            || valid_official_client_cpa
            || (credential.refresh_token.is_none()
                && credential
                    .local_installation
                    .as_ref()
                    .is_some_and(|snapshot| snapshot.valid_for(credential.auth_mode))
                && credential.egress_source
                    != primerouter_trust::PartnerAccountEgressSource::AttestedWorker
                && credential
                    .proxy
                    .as_ref()
                    .is_none_or(primerouter_trust::PartnerProxyConfig::is_fail_closed)
                && credential.id_token.is_none()
                && !credential.access_token.trim().is_empty()
                && matches!(
                    credential.auth_mode,
                    PartnerCredentialAuthMode::Codex
                        | PartnerCredentialAuthMode::ClaudeOAuth
                        | PartnerCredentialAuthMode::AntigravityOAuth
                )
                && credential
                    .access_token_expires_at_unix
                    .is_some_and(|expiry| expiry > now)))
}

pub(crate) fn validate_local_fingerprint(
    credential: &PartnerCredentialPayload,
    context: Option<&RequestFingerprintContext>,
) -> AttestedWorkerResult<()> {
    if credential.auth_mode.is_cpa_oauth() {
        return Ok(());
    }
    if credential.refresh_owner != primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient {
        if let Some(context) = context {
            let expected_surface = if credential.auth_mode.is_claude_oauth_token()
                || credential.auth_mode.is_codex_subscription_token()
            {
                Some(primerouter_compat_contract::ClientSurface::Cli)
            } else if credential.auth_mode == PartnerCredentialAuthMode::AntigravityOAuth {
                Some(primerouter_compat_contract::ClientSurface::Desktop)
            } else {
                None
            };
            if let Some(expected) = expected_surface
                && context.client_surface() != expected
            {
                return Err(AttestedWorkerError::runtime_message(
                    crate::domain::error::AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
                    "validate account client surface",
                    "hosted OAuth account fingerprint surface does not match its fixed upstream surface",
                ));
            }
        }
        return Ok(());
    }
    let invalid = || {
        AttestedWorkerError::runtime_message(
            crate::domain::error::AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
            "validate supplier installation fingerprint",
            "request fingerprint differs from the installation snapshot bound to the accepted credential",
        )
    };
    let snapshot = credential.local_installation.as_ref().ok_or_else(invalid)?;
    let context = context.ok_or_else(invalid)?;
    if !snapshot.valid_for(credential.auth_mode) {
        return Err(invalid());
    }
    if context.client_surface().as_str() != snapshot.client_surface.as_str() {
        return Err(invalid());
    }
    let provider = primerouter_compat_contract::ProviderId::parse(&context.provider);
    let provider_matches = match credential.auth_mode {
        PartnerCredentialAuthMode::Codex => provider == Some(primerouter_compat_contract::ProviderId::OpenAi),
        PartnerCredentialAuthMode::ClaudeOAuth => {
            provider == Some(primerouter_compat_contract::ProviderId::Anthropic)
        }
        PartnerCredentialAuthMode::AntigravityOAuth => matches!(
            provider,
            Some(
                primerouter_compat_contract::ProviderId::Antigravity
                    | primerouter_compat_contract::ProviderId::Google
            )
        ),
        _ => false,
    };
    if !provider_matches {
        return Err(invalid());
    }
    let platform = format!("{}-{}", snapshot.platform, snapshot.architecture);
    if context
        .platform
        .map(primerouter_compat_contract::PlatformKey::as_str)
        != Some(platform.as_str())
        || context.os_env.local_source.as_deref() != Some(snapshot.source_id.as_str())
        || context.os_env.local_installation.as_deref() != Some(snapshot.installation_id.as_str())
        || context.os_env.username.as_deref() != Some(snapshot.username.as_str())
        || context.os_env.os_name.as_deref() != Some(snapshot.os_name.as_str())
        || context.os_env.os_version.as_deref() != Some(snapshot.os_version.as_str())
        || context.os_env.kernel_version.as_deref() != Some(snapshot.kernel_version.as_str())
        || context.os_env.os_edition.as_deref() != Some(snapshot.os_edition.as_deref().unwrap_or(""))
        || context.os_env.architecture.as_deref() != Some(snapshot.architecture.as_str())
    {
        return Err(invalid());
    }
    let cwd = context.virtual_cwd.as_deref().ok_or_else(invalid)?;
    let cwd_valid = match snapshot.parsed_platform() {
        Some(primerouter_trust::LocalInstallationPlatform::Macos) => {
            let prefix = format!("/Users/{}/", snapshot.username);
            cwd.strip_prefix(&prefix).is_some_and(|rel| {
                !rel.is_empty()
                    && !rel.contains('\\')
                    && !rel.bytes().any(|b| b.is_ascii_control())
                    && rel
                        .split('/')
                        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
            })
        }
        Some(primerouter_trust::LocalInstallationPlatform::Windows) => {
            let prefix = format!("C:\\Users\\{}\\", snapshot.username);
            cwd.strip_prefix(&prefix).is_some_and(|rel| {
                !rel.is_empty()
                    && !rel.contains('/')
                    && !rel.bytes().any(|b| b.is_ascii_control())
                    && rel
                        .split('\\')
                        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
            })
        }
        _ => false,
    };
    if !cwd_valid {
        return Err(invalid());
    }
    match credential.auth_mode {
        PartnerCredentialAuthMode::Codex => {
            if context.identity.installation_id.as_deref() != Some(snapshot.installation_id.as_str())
            {
                return Err(invalid());
            }
        }
        PartnerCredentialAuthMode::ClaudeOAuth => {
            if context.identity.device_id.as_deref() != Some(snapshot.installation_id.as_str())
                || context.identity.account_id.as_deref()
                    != Some(credential.upstream_account_id.as_str())
            {
                return Err(invalid());
            }
        }
        PartnerCredentialAuthMode::AntigravityOAuth => {}
        _ => return Err(invalid()),
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum PartnerCredentialRole {
    Active,
    Standby,
    StandbyModeration,
    Moderation,
    Byok,
    StandbyByok,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct PartnerCredentialFence {
    pub(crate) credential_registration_id: String,
    pub(crate) binding_id: String,
    pub(crate) runtime_config_revision: u64,
    pub(crate) attested_worker_generation: u64,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum PartnerCredentialRemovalOutcome {
    Removed,
    Absent,
    FenceMismatch,
    TokenRevisionMismatch,
}

#[derive(Clone)]
pub(crate) struct StoredPartnerCredential {
    pub(crate) fence: PartnerCredentialFence,
    pub(crate) llm_provider_id: String,
    pub(crate) llm_provider_code: String,
    pub(crate) channel_id: String,
    pub(crate) channel_code: String,
    pub(crate) upstream_account_id: String,
    pub(crate) partner_llm_account_key: String,
    pub(crate) partner_llm_account_key_type: String,
    pub(crate) account_tier: String,
    pub(crate) organization_id: Option<String>,
    pub(crate) organization_role: Option<String>,
    pub(crate) rate_limit_tier: Option<String>,
    pub(crate) web_session_cookie: Option<String>,
    pub(crate) antigravity_project_id: Option<String>,
    pub(crate) antigravity_web_search_model_ids: Vec<String>,
    pub(crate) antigravity_web_search_api_providers: BTreeMap<String, String>,
    pub(crate) auth_mode: PartnerCredentialAuthMode,
    pub(crate) access_token: String,
    pub(crate) access_token_expires_at_unix: Option<u64>,
    pub(crate) upstream_route: AttestedWorkerUpstreamRoute,
    moderation_fingerprint_seed: Option<RequestFingerprintContext>,
    moderation_fingerprint_timezone: String,
    pub(crate) org_id: Option<String>,
    role: PartnerCredentialRole,
    credential: PartnerCredentialPayload,
}

impl Drop for StoredPartnerCredential {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.web_session_cookie.zeroize();
    }
}

#[derive(Clone)]
pub(crate) struct PartnerCredentialRefreshUpdate {
    pub(crate) operation_id: String,
    pub(crate) fence: PartnerCredentialFence,
    pub(crate) expected_token_revision: u64,
    pub(crate) expected_sync_key_id: String,
    pub(crate) access_token: String,
    pub(crate) refresh_token: Option<String>,
    pub(crate) id_token: Option<String>,
    pub(crate) cpa_auth_json: Option<String>,
    pub(crate) access_token_expires_at_unix: u64,
}

impl std::fmt::Debug for PartnerCredentialRefreshUpdate {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PartnerCredentialRefreshUpdate")
            .field("operation_id", &self.operation_id)
            .field("fence", &self.fence)
            .field("expected_token_revision", &self.expected_token_revision)
            .field("expected_sync_key_id", &self.expected_sync_key_id)
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("id_token", &self.id_token.as_ref().map(|_| "[REDACTED]"))
            .field(
                "cpa_auth_json",
                &self.cpa_auth_json.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "access_token_expires_at_unix",
                &self.access_token_expires_at_unix,
            )
            .finish()
    }
}

impl Drop for PartnerCredentialRefreshUpdate {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
        self.id_token.zeroize();
        self.cpa_auth_json.zeroize();
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct VerifiedTierMap {
    version: u64,
    entries: BTreeMap<String, VerifiedTierMapEntry>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VerifiedTierMapEntry {
    pub(crate) provider_code: String,
    pub(crate) channel_code: String,
    pub(crate) verified_tier: String,
    pub(crate) credential_registration_id: String,
    pub(crate) binding_id: String,
    pub(crate) worker_generation: u64,
}

impl VerifiedTierMap {
    pub(crate) fn rebuild<'a>(
        &mut self,
        credentials: impl IntoIterator<Item = &'a StoredPartnerCredential>,
    ) {
        let entries = credentials
            .into_iter()
            .filter(|credential| !credential.account_tier.trim().is_empty())
            .map(|credential| {
                (
                    credential.binding_id().to_string(),
                    VerifiedTierMapEntry {
                        provider_code: credential.llm_provider_code.clone(),
                        channel_code: credential.channel_code.clone(),
                        verified_tier: credential.account_tier.clone(),
                        credential_registration_id: credential
                            .credential_registration_id()
                            .to_string(),
                        binding_id: credential.binding_id().to_string(),
                        worker_generation: credential.attested_worker_generation(),
                    },
                )
            })
            .collect();
        if entries != self.entries {
            self.version = self.version.saturating_add(1).max(1);
            self.entries = entries;
        }
    }

    pub(crate) fn contains_binding(&self, binding_id: &str) -> bool {
        self.entries.contains_key(binding_id)
    }

    pub(crate) fn version(&self) -> u64 {
        self.version
    }
}

#[derive(Clone)]
pub(crate) struct PartnerCredentialRegistration {
    pub(crate) retain_existing_bindings: bool,
    pub(crate) fence: PartnerCredentialFence,
    pub(crate) llm_provider_id: String,
    pub(crate) llm_provider_code: String,
    pub(crate) channel_id: String,
    pub(crate) channel_code: String,
    pub(crate) partner_llm_account_key: String,
    pub(crate) partner_llm_account_key_type: String,
    pub(crate) account_tier: String,
    pub(crate) organization_id: Option<String>,
    pub(crate) organization_role: Option<String>,
    pub(crate) rate_limit_tier: Option<String>,
    pub(crate) antigravity_project_id: Option<String>,
    pub(crate) antigravity_web_search_model_ids: Vec<String>,
    pub(crate) antigravity_web_search_api_providers: BTreeMap<String, String>,
    pub(crate) role: PartnerCredentialRole,
    pub(crate) org_id: Option<String>,
    pub(crate) upstream_route: AttestedWorkerUpstreamRoute,
    pub(crate) moderation_fingerprint_seed: Option<RequestFingerprintContext>,
    pub(crate) moderation_fingerprint_timezone: String,
    pub(crate) moderation_max_concurrency: Option<usize>,
    pub(crate) moderation_schedulable_profile_keys: Vec<String>,
    pub(crate) credential: PartnerCredentialPayload,
    pub(crate) bootstrap_refresh: bool,
}

impl StoredPartnerCredential {
    pub(crate) fn validate_fingerprint(
        &self,
        context: Option<&RequestFingerprintContext>,
    ) -> AttestedWorkerResult<()> {
        validate_local_fingerprint(&self.credential, context)
    }
    pub(crate) fn from_registration(registration: PartnerCredentialRegistration) -> Self {
        let credential = registration.credential;
        let moderation = matches!(
            registration.role,
            PartnerCredentialRole::Moderation | PartnerCredentialRole::StandbyModeration
        );
        Self {
            fence: registration.fence,
            llm_provider_id: registration.llm_provider_id,
            llm_provider_code: registration.llm_provider_code,
            channel_id: registration.channel_id,
            channel_code: registration.channel_code,
            upstream_account_id: credential.upstream_account_id.clone(),
            partner_llm_account_key: registration.partner_llm_account_key,
            partner_llm_account_key_type: registration.partner_llm_account_key_type,
            account_tier: stored_account_tier(&registration.account_tier),
            organization_id: normalize_optional_text(registration.organization_id.as_deref())
                .or_else(|| normalize_optional_text(credential.organization_id.as_deref())),
            organization_role: normalize_optional_text(registration.organization_role.as_deref())
                .or_else(|| normalize_optional_text(credential.organization_role.as_deref())),
            rate_limit_tier: normalize_optional_text(registration.rate_limit_tier.as_deref()),
            web_session_cookie: normalize_optional_text(credential.web_session_cookie.as_deref()),
            antigravity_project_id: normalize_antigravity_project_id(
                registration.antigravity_project_id.as_deref(),
            ),
            antigravity_web_search_model_ids: normalize_antigravity_web_search_model_ids(
                &registration.antigravity_web_search_model_ids,
            ),
            antigravity_web_search_api_providers: normalize_antigravity_api_providers(
                &registration.antigravity_web_search_api_providers,
            ),
            auth_mode: credential.auth_mode,
            access_token: credential.access_token.clone(),
            access_token_expires_at_unix: credential.access_token_expires_at_unix,
            upstream_route: registration.upstream_route,
            moderation_fingerprint_seed: if moderation {
                registration.moderation_fingerprint_seed
            } else {
                None
            },
            moderation_fingerprint_timezone: if moderation {
                registration.moderation_fingerprint_timezone
            } else {
                String::new()
            },
            org_id: registration
                .org_id
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            role: registration.role,
            credential,
        }
    }

    pub(crate) fn for_cpa_profile_probe(
        llm_provider_id: &str,
        llm_provider_code: &str,
        channel_id: &str,
        channel_code: &str,
        upstream_route: AttestedWorkerUpstreamRoute,
        credential: &PartnerCredentialPayload,
    ) -> Self {
        let fence = PartnerCredentialFence::new(
            credential.credential_registration_id.clone(),
            credential.binding_id.clone(),
            credential.runtime_config_revision,
            credential.attested_worker_generation.unwrap_or(0),
        );
        let resolved_channel_code = if !channel_code.trim().is_empty() {
            channel_code.trim().to_string()
        } else {
            match credential.auth_mode {
                PartnerCredentialAuthMode::KiroCpaOAuth => {
                    crate::domain::cpa::CPA_CHANNEL_KIRO.to_string()
                }
                _ => String::new(),
            }
        };
        let partner_llm_account_key =
            crate::domain::cpa::extract_cpa_account_id(credential).unwrap_or_default();
        Self {
            fence,
            llm_provider_id: llm_provider_id.to_string(),
            llm_provider_code: llm_provider_code.to_string(),
            channel_id: channel_id.trim().to_string(),
            channel_code: resolved_channel_code,
            upstream_account_id: credential.upstream_account_id.clone(),
            partner_llm_account_key,
            partner_llm_account_key_type: primerouter_core::account::PartnerAccountKeyType::OAuthAccountId
                .as_str()
                .to_string(),
            account_tier: String::new(),
            organization_id: normalize_optional_text(credential.organization_id.as_deref()),
            organization_role: normalize_optional_text(credential.organization_role.as_deref()),
            rate_limit_tier: None,
            web_session_cookie: normalize_optional_text(credential.web_session_cookie.as_deref()),
            antigravity_project_id: None,
            antigravity_web_search_model_ids: Vec::new(),
            antigravity_web_search_api_providers: BTreeMap::new(),
            auth_mode: credential.auth_mode,
            access_token: credential.access_token.clone(),
            access_token_expires_at_unix: credential.access_token_expires_at_unix,
            upstream_route,
            moderation_fingerprint_seed: None,
            moderation_fingerprint_timezone: String::new(),
            org_id: None,
            role: PartnerCredentialRole::Active,
            credential: credential.clone(),
        }
    }

    pub(crate) fn allowed_upstream_domains(&self) -> &[String] {
        &self.credential.allowed_upstream_domains
    }

    pub(crate) fn allowed_upstream_domains_exact(&self) -> bool {
        self.is_byok_material() || self.credential.allowed_upstream_domains_exact
    }

    pub(crate) fn require_execution_route(
        &self,
        policy: &primerouter_core::relay::ExecutionRoutePolicy,
        provider: &str,
        model: &str,
        buyer_allowed_domains: &[String],
        buyer_allow_byok_exact_hosts: bool,
    ) -> crate::domain::error::AttestedWorkerResult<()> {
        if !policy.allows(provider, &self.channel_code, &self.account_tier, model) {
            return Err(crate::domain::error::AttestedWorkerError::runtime_message(
                crate::domain::error::AttestedWorkerRuntimeStatus::CompletionRouteCredentialIdentityMismatch,
                "authorize Client execution route",
                "selected credential is outside the Client-encrypted provider/channel/plan/model scope",
            ));
        }
        if !buyer_allowed_domains.is_empty() {
            if !primerouter_trust::domain_allowlist::is_subset_of(
                self.allowed_upstream_domains(),
                self.allowed_upstream_domains_exact(),
                buyer_allowed_domains,
            ) {
                return Err(crate::domain::error::AttestedWorkerError::runtime_message(
                    crate::domain::error::AttestedWorkerRuntimeStatus::AllowedUpstreamHostRejected,
                    "authorize Client allowed upstream domains",
                    "selected credential allowed upstream domains are not a subset of Client-encrypted allowed domains",
                ));
            }
        } else if buyer_allow_byok_exact_hosts
            && (!self.is_byok_material() || !self.allowed_upstream_domains_exact())
        {
            return Err(crate::domain::error::AttestedWorkerError::runtime_message(
                crate::domain::error::AttestedWorkerRuntimeStatus::AllowedUpstreamHostRejected,
                "authorize Client BYOK exact-host route",
                "selected credential is not a BYOK exact-host credential required by Client policy",
            ));
        }
        Ok(())
    }

    pub(crate) fn credential_payload(&self) -> PartnerCredentialPayload {
        self.credential.clone()
    }

    pub(crate) fn effective_proxy(&self) -> AttestedWorkerResult<Option<&PartnerProxyConfig>> {
        let Some(proxy) = self.credential.proxy.as_ref() else {
            return Ok(None);
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| AttestedWorkerError::proxy_unavailable(&proxy.display_name, error))?
            .as_secs();
        let effective = proxy
            .effective_proxy(now)
            .map_err(|error| AttestedWorkerError::proxy_unavailable(&proxy.display_name, error))?;
        if self.refresh_owner() == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
            && (effective.is_none() || !proxy.is_fail_closed())
        {
            return Err(AttestedWorkerError::proxy_unavailable_message(
                &proxy.display_name,
                "local login proxy chains must not fall back to Worker egress",
            ));
        }
        Ok(effective)
    }

    pub(crate) fn validate_egress_route(
        &self,
        route: &AttestedWorkerUpstreamRoute,
    ) -> AttestedWorkerResult<()> {
        let partner = matches!(
            self.credential.egress_source,
            primerouter_trust::PartnerAccountEgressSource::PartnerClient
                | primerouter_trust::PartnerAccountEgressSource::PartnerProxy
        );
        let matches = if partner {
            route.mode == crate::domain::upstream_route::AttestedWorkerUpstreamRouteMode::Partner
                && route.selected_partner_owner_user_id
                    == self.upstream_route.selected_partner_owner_user_id
                && route.selected_partner_instance_id
                    == self.upstream_route.selected_partner_instance_id
        } else {
            route.mode
                == crate::domain::upstream_route::AttestedWorkerUpstreamRouteMode::AttestedWorker
        };
        if !matches {
            return Err(AttestedWorkerError::CredentialBindingConflict {
                binding_id: self.binding_id().to_string(),
            });
        }
        Ok(())
    }

    pub(crate) fn require_fresh_access_token(&self) -> AttestedWorkerResult<()> {
        if self.auth_mode == PartnerCredentialAuthMode::ApiKey {
            return Ok(());
        }
        let Some(expires_at_unix) = self.access_token_expires_at_unix else {
            return Ok(());
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    crate::domain::error::AttestedWorkerRuntimeStatus::SystemTimeReadFailed,
                    "check partner access token expiry",
                    error,
                )
            })?
            .as_secs();
        // Proactive refresh does not invalidate the access token still in use.
        // Only its actual expiration prevents a new upstream execution.
        if expires_at_unix <= now {
            return Err(AttestedWorkerError::CredentialRefreshRequired {
                partner_llm_account_key: self.partner_llm_account_key.clone(),
                expires_at_unix,
            });
        }
        Ok(())
    }

    pub(crate) fn credential_registration_id(&self) -> &str {
        &self.fence.credential_registration_id
    }

    pub(crate) fn binding_id(&self) -> &str {
        &self.fence.binding_id
    }

    pub(crate) fn runtime_config_revision(&self) -> u64 {
        self.fence.runtime_config_revision
    }

    pub(crate) fn attested_worker_generation(&self) -> u64 {
        self.fence.attested_worker_generation
    }

    pub(crate) fn token_revision(&self) -> u64 {
        self.credential.token_revision
    }

    pub(crate) fn is_byok_material(&self) -> bool {
        matches!(
            self.role,
            PartnerCredentialRole::Byok | PartnerCredentialRole::StandbyByok
        )
    }

    pub(crate) fn is_routable(&self) -> bool {
        matches!(
            self.role,
            PartnerCredentialRole::Active | PartnerCredentialRole::Byok
        )
    }

    pub(crate) fn is_moderation_material(&self) -> bool {
        matches!(
            self.role,
            PartnerCredentialRole::Moderation | PartnerCredentialRole::StandbyModeration
        )
    }

    pub(crate) fn is_moderation(&self) -> bool {
        self.role == PartnerCredentialRole::Moderation
    }

    pub(crate) fn moderation_request_fingerprint(
        &self,
        request_id: &str,
    ) -> AttestedWorkerResult<RequestFingerprintContext> {
        let mut seed = self
            .moderation_fingerprint_seed
            .as_ref()
            .ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    crate::domain::error::AttestedWorkerRuntimeStatus::ModerationExecutionUnavailable,
                    "derive moderation request fingerprint",
                    "the loaded moderation credential has no fingerprint seed",
                )
            })?
            .clone();
        self.bind_antigravity_project(&mut seed);
        seed.for_moderation_call(
            self.credential_registration_id(),
            request_id,
            &self.moderation_fingerprint_timezone,
        )
    }

    pub(crate) fn bind_antigravity_project(&self, context: &mut RequestFingerprintContext) {
        if self.auth_mode != PartnerCredentialAuthMode::AntigravityOAuth {
            return;
        }
        context.antigravity_project_id = self.antigravity_project_id.clone();
    }

    pub(crate) fn is_refreshable(&self) -> bool {
        matches!(
            self.role,
            PartnerCredentialRole::Active
                | PartnerCredentialRole::Moderation
                | PartnerCredentialRole::Byok
        )
    }

    pub(crate) fn activate(&mut self, token_revision: u64) -> bool {
        if self.credential.token_revision != token_revision {
            return false;
        }
        match self.role {
            PartnerCredentialRole::Moderation | PartnerCredentialRole::Byok => return true,
            PartnerCredentialRole::StandbyModeration => {
                self.role = PartnerCredentialRole::Moderation;
            }
            PartnerCredentialRole::StandbyByok => {
                self.role = PartnerCredentialRole::Byok;
            }
            PartnerCredentialRole::Standby | PartnerCredentialRole::Active => {
                self.role = PartnerCredentialRole::Active;
            }
        }
        true
    }

    pub(crate) fn sync_key_id(&self) -> &str {
        &self.credential.sync_key_id
    }

    pub(crate) fn sync_public_key_b64(&self) -> &str {
        &self.credential.sync_public_key_b64
    }

    pub(crate) fn refresh_token(&self) -> Option<&str> {
        self.credential.refresh_token.as_deref()
    }

    pub(crate) fn is_cpa_oauth(&self) -> bool {
        self.auth_mode.is_cpa_oauth()
    }

    pub(crate) fn refresh_owner(&self) -> primerouter_trust::PartnerCredentialRefreshOwner {
        self.credential.refresh_owner
    }

    pub(crate) fn id_token(&self) -> Option<&str> {
        self.credential.id_token.as_deref()
    }

    pub(crate) fn with_refreshed_access_token(
        &self,
        access_token: String,
        expires_at_unix: u64,
    ) -> Self {
        let mut updated = self.clone();
        updated.access_token.zeroize();
        updated.access_token = access_token.clone();
        updated.access_token_expires_at_unix = Some(expires_at_unix);
        updated.credential.access_token.zeroize();
        updated.credential.access_token = access_token;
        updated.credential.access_token_expires_at_unix = Some(expires_at_unix);
        updated
    }

    pub(crate) fn apply_refresh(
        &mut self,
        mut update: PartnerCredentialRefreshUpdate,
    ) -> PartnerCredentialRefreshResultPayload {
        let previous_token_revision = self.credential.token_revision;
        self.credential.token_revision = previous_token_revision.saturating_add(1);
        self.credential.access_token.zeroize();
        self.credential.access_token = std::mem::take(&mut update.access_token);
        self.credential.refresh_token.zeroize();
        self.credential.refresh_token = update.refresh_token.take();
        self.credential.id_token.zeroize();
        self.credential.id_token = update.id_token.take();
        if let Some(cpa_auth_json) = update.cpa_auth_json.take() {
            self.credential.cpa_auth_json.zeroize();
            self.credential.cpa_auth_json = Some(cpa_auth_json);
        }
        self.credential.access_token_expires_at_unix = Some(update.access_token_expires_at_unix);
        self.access_token.zeroize();
        self.access_token = self.credential.access_token.clone();
        self.access_token_expires_at_unix = self.credential.access_token_expires_at_unix;
        PartnerCredentialRefreshResultPayload {
            operation_id: std::mem::take(&mut update.operation_id),
            credential_registration_id: self.fence.credential_registration_id.clone(),
            binding_id: self.fence.binding_id.clone(),
            runtime_config_revision: self.fence.runtime_config_revision,
            attested_worker_generation: self.fence.attested_worker_generation,
            previous_token_revision,
            token_revision: self.credential.token_revision,
            sync_key_id: self.credential.sync_key_id.clone(),
            access_token: self.credential.access_token.clone(),
            refresh_token: self.credential.refresh_token.clone(),
            id_token: self.credential.id_token.clone(),
            access_token_expires_at_unix: update.access_token_expires_at_unix,
        }
    }

    pub(crate) fn matches_fence(&self, fence: &PartnerCredentialFence) -> bool {
        self.fence == *fence
    }

    pub(crate) fn same_credential_material(&self, other: &Self) -> bool {
        self.llm_provider_id == other.llm_provider_id
            && self.llm_provider_code == other.llm_provider_code
            && self.channel_id == other.channel_id
            && self.channel_code == other.channel_code
            && self.partner_llm_account_key == other.partner_llm_account_key
            && self.partner_llm_account_key_type == other.partner_llm_account_key_type
            && self.credential.upstream_account_id == other.credential.upstream_account_id
            && self.credential.access_token == other.credential.access_token
            && self.credential.refresh_token == other.credential.refresh_token
            && self.credential.id_token == other.credential.id_token
            && self.credential.email == other.credential.email
            && self.credential.account_id == other.credential.account_id
            && self.credential.access_token_expires_at_unix
                == other.credential.access_token_expires_at_unix
            && self.credential.auth_mode == other.credential.auth_mode
            && self.credential.refresh_owner == other.credential.refresh_owner
            && self.credential.egress_source == other.credential.egress_source
            && self.credential.local_installation == other.credential.local_installation
            && self.credential.proxy == other.credential.proxy
            && self.credential.cpa_provider == other.credential.cpa_provider
            && self.credential.cpa_auth_json == other.credential.cpa_auth_json
            && self.credential.web_session_cookie == other.credential.web_session_cookie
            && self.credential.organization_id == other.credential.organization_id
            && self.credential.organization_role == other.credential.organization_role
            && self.credential.allowed_upstream_domains == other.credential.allowed_upstream_domains
            && self.credential.allowed_upstream_domains_exact
                == other.credential.allowed_upstream_domains_exact
            && self.credential.token_revision == other.credential.token_revision
            && self.credential.sync_key_id == other.credential.sync_key_id
            && self.credential.sync_public_key_b64 == other.credential.sync_public_key_b64
            && self.upstream_route == other.upstream_route
            && self.org_id == other.org_id
            && self.role == other.role
    }

    pub(crate) fn same_runtime_config(&self, other: &Self) -> bool {
        // Relay-observed egress timezone and ephemeral moderation fingerprint seed
        // metadata change independently of Partner Client's runtime_config_revision.
        self.llm_provider_id == other.llm_provider_id
            && self.llm_provider_code == other.llm_provider_code
            && self.channel_id == other.channel_id
            && self.channel_code == other.channel_code
            && self.upstream_account_id == other.upstream_account_id
            && self.partner_llm_account_key == other.partner_llm_account_key
            && self.partner_llm_account_key_type == other.partner_llm_account_key_type
            && self.auth_mode == other.auth_mode
            && self.credential.refresh_owner == other.credential.refresh_owner
            && self.credential.egress_source == other.credential.egress_source
            && self.credential.account_id == other.credential.account_id
            && self.credential.proxy == other.credential.proxy
            && self.credential.allowed_upstream_domains == other.credential.allowed_upstream_domains
            && self.credential.allowed_upstream_domains_exact
                == other.credential.allowed_upstream_domains_exact
            && self.upstream_route == other.upstream_route
            && self.org_id == other.org_id
            && self.is_moderation_material() == other.is_moderation_material()
            && self.is_byok_material() == other.is_byok_material()
    }

    pub(crate) fn refresh_moderation_fingerprint_from(&mut self, incoming: &Self) {
        if !self.is_moderation_material() {
            return;
        }
        if let Some(seed) = incoming.moderation_fingerprint_seed.as_ref() {
            self.moderation_fingerprint_seed = Some(seed.clone());
        }
        let timezone = incoming.moderation_fingerprint_timezone.trim();
        if !timezone.is_empty() {
            self.moderation_fingerprint_timezone = timezone.to_string();
        }
    }

    pub(crate) fn update_verified_account_tier(&mut self, account_tier: &str) -> bool {
        let account_tier = stored_account_tier(account_tier);
        if account_tier.is_empty() || self.account_tier == account_tier {
            return false;
        }
        self.account_tier = account_tier;
        true
    }

    pub(crate) fn update_account_profile_identity(
        &mut self,
        organization_id: Option<&str>,
        organization_role: Option<&str>,
        rate_limit_tier: Option<&str>,
    ) -> bool {
        let mut changed = false;
        if let Some(org_id) = normalize_optional_text(organization_id)
            && self.organization_id.as_deref() != Some(org_id.as_str())
        {
            self.organization_id = Some(org_id);
            changed = true;
        }
        if let Some(org_role) = normalize_optional_text(organization_role)
            && self.organization_role.as_deref() != Some(org_role.as_str())
        {
            self.organization_role = Some(org_role);
            changed = true;
        }
        if let Some(tier) = normalize_optional_text(rate_limit_tier)
            && self.rate_limit_tier.as_deref() != Some(tier.as_str())
        {
            self.rate_limit_tier = Some(tier);
            changed = true;
        }
        changed
    }

    pub(crate) fn update_antigravity_project_id(&mut self, project_id: Option<&str>) -> bool {
        let Some(project_id) = normalize_antigravity_project_id(project_id) else {
            return false;
        };
        if self.antigravity_project_id.as_deref() == Some(project_id.as_str()) {
            return false;
        }
        self.antigravity_project_id = Some(project_id);
        true
    }

    pub(crate) fn antigravity_web_search_api_provider(&self, model: &str) -> Option<&str> {
        let model = model.trim();
        if model.is_empty() {
            return None;
        }
        self.antigravity_web_search_api_providers
            .get(model)
            .or_else(|| {
                self.antigravity_web_search_api_providers
                    .iter()
                    .find(|(candidate, _)| candidate.eq_ignore_ascii_case(model))
                    .map(|(_, provider)| provider)
            })
            .map(String::as_str)
    }

    pub(crate) fn update_antigravity_web_search_models(
        &mut self,
        model_ids: &[String],
        api_providers: &BTreeMap<String, String>,
    ) -> bool {
        let normalized_ids = normalize_antigravity_web_search_model_ids(model_ids);
        let normalized_providers = normalize_antigravity_api_providers(api_providers);
        let mut changed = false;
        if !normalized_ids.is_empty() && self.antigravity_web_search_model_ids != normalized_ids {
            self.antigravity_web_search_model_ids = normalized_ids;
            changed = true;
        }
        if !normalized_providers.is_empty()
            && self.antigravity_web_search_api_providers != normalized_providers
        {
            self.antigravity_web_search_api_providers = normalized_providers;
            changed = true;
        }
        changed
    }
}

pub(crate) fn extract_web_search_model_ids(capabilities_json: Option<&str>) -> Vec<String> {
    let Some(raw) = capabilities_json else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let known_models = extract_capability_model_id_set(&value);
    let ids: Vec<String> = value
        .get("webSearchModelIds")
        .or_else(|| value.get("web_search_model_ids"))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty() && (known_models.is_empty() || known_models.contains(*id)))
        .map(str::to_string)
        .collect();
    normalize_antigravity_web_search_model_ids(&ids)
}

pub(crate) fn extract_web_search_api_providers(
    capabilities_json: Option<&str>,
) -> BTreeMap<String, String> {
    let Some(raw) = capabilities_json else {
        return BTreeMap::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return BTreeMap::new();
    };
    let mut providers = BTreeMap::new();
    if let Some(items) = value
        .get("modelMetadata")
        .and_then(serde_json::Value::as_array)
    {
        collect_api_providers_from_entries(items, &mut providers);
    }
    match value.get("models") {
        Some(serde_json::Value::Array(items)) => {
            collect_api_providers_from_entries(items, &mut providers);
        }
        Some(serde_json::Value::Object(map)) => {
            for (model_id, entry) in map {
                let id = model_id.trim();
                if let Some(provider) = entry_api_provider(entry)
                    && !id.is_empty()
                {
                    providers
                        .entry(id.to_string())
                        .or_insert_with(|| provider.to_string());
                }
            }
        }
        _ => {}
    }
    providers
}

fn extract_capability_model_id_set(
    value: &serde_json::Value,
) -> std::collections::BTreeSet<String> {
    let mut known = std::collections::BTreeSet::new();
    match value.get("models") {
        Some(serde_json::Value::Array(items)) => {
            for item in items {
                if let Some(id) = item
                    .as_str()
                    .or_else(|| {
                        item.get("id")
                            .or_else(|| item.get("slug"))
                            .and_then(serde_json::Value::as_str)
                    })
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                {
                    known.insert(id.to_string());
                }
            }
        }
        Some(serde_json::Value::Object(map)) => {
            for model_id in map.keys() {
                let id = model_id.trim();
                if !id.is_empty() {
                    known.insert(id.to_string());
                }
            }
        }
        _ => {}
    }
    if let Some(items) = value
        .get("modelMetadata")
        .and_then(serde_json::Value::as_array)
    {
        for item in items {
            if let Some(id) = item
                .get("id")
                .or_else(|| item.get("slug"))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
            {
                known.insert(id.to_string());
            }
        }
    }
    known
}

fn collect_api_providers_from_entries(
    items: &[serde_json::Value],
    providers: &mut BTreeMap<String, String>,
) {
    for item in items {
        let Some(id) = item
            .get("id")
            .or_else(|| item.get("slug"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        if let Some(provider) = entry_api_provider(item) {
            providers
                .entry(id.to_string())
                .or_insert_with(|| provider.to_string());
        }
    }
}

fn entry_api_provider(entry: &serde_json::Value) -> Option<&str> {
    entry
        .get("apiProvider")
        .or_else(|| entry.get("api_provider"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|provider| !provider.is_empty())
}

fn normalize_antigravity_api_providers(
    api_providers: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    api_providers
        .iter()
        .filter_map(|(model, provider)| {
            let model = model.trim();
            let provider = provider.trim();
            (!model.is_empty() && !provider.is_empty())
                .then(|| (model.to_string(), provider.to_string()))
        })
        .collect()
}

fn normalize_antigravity_web_search_model_ids(model_ids: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for id in model_ids {
        let trimmed = id.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing: &String| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn normalize_antigravity_project_id(project_id: Option<&str>) -> Option<String> {
    normalize_optional_text(project_id)
}

fn normalize_optional_text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

impl PartnerCredentialFence {
    pub(crate) fn new(
        credential_registration_id: impl Into<String>,
        binding_id: impl Into<String>,
        runtime_config_revision: u64,
        attested_worker_generation: u64,
    ) -> Self {
        Self {
            credential_registration_id: credential_registration_id.into(),
            binding_id: binding_id.into(),
            runtime_config_revision,
            attested_worker_generation,
        }
    }

    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if self.credential_registration_id.trim().is_empty() {
            return Err("credentialRegistrationId");
        }
        if self.binding_id.trim().is_empty() {
            return Err("bindingId");
        }
        if self.runtime_config_revision == 0 {
            return Err("runtimeConfigRevision");
        }
        if self.attested_worker_generation == 0 {
            return Err("attestedWorkerGeneration");
        }
        Ok(())
    }
}

#[derive(Debug)]
pub(crate) struct PartnerLlmAccountIdentity {
    pub(crate) key: String,
    pub(crate) key_type: primerouter_core::account::PartnerAccountKeyType,
}

pub(crate) fn openai_account_id_from_token(token: &str) -> Option<String> {
    let payload = decode_jwt_payload(token)?;
    let auth = payload.get("https://api.openai.com/auth");
    string_field(auth, "chatgpt_account_id")
        .or_else(|| string_field(Some(&payload), "chatgpt_account_id"))
        .map(str::to_string)
}

fn decode_jwt_payload(token: &str) -> Option<serde_json::Value> {
    let payload = token.split('.').nth(1)?;
    let standard_payload = primerouter_trust::base64_url_no_pad_to_standard(payload).ok()?;
    let bytes = STANDARD.decode(standard_payload).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn string_field<'a>(value: Option<&'a serde_json::Value>, field: &str) -> Option<&'a str> {
    value?
        .get(field)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

pub(crate) fn partner_llm_account_identity(
    llm_provider_code: &str,
    credential: &PartnerCredentialPayload,
) -> Result<PartnerLlmAccountIdentity, PartnerLlmAccountIdentityError> {
    match credential.auth_mode {
        PartnerCredentialAuthMode::ApiKey => Ok(PartnerLlmAccountIdentity {
            key: sha256_hex(credential.access_token.as_bytes()),
            key_type: primerouter_core::account::PartnerAccountKeyType::ApiKeySha256,
        }),
        PartnerCredentialAuthMode::Codex
        | PartnerCredentialAuthMode::CodexPat
        | PartnerCredentialAuthMode::ClaudeOAuth
        | PartnerCredentialAuthMode::ClaudeSetupToken
        | PartnerCredentialAuthMode::AntigravityOAuth => {
            let account_id = credential
                .account_id
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    if primerouter_compat_contract::ProviderId::parse(llm_provider_code)
                        == Some(primerouter_compat_contract::ProviderId::OpenAi)
                    {
                        credential
                            .id_token
                            .as_deref()
                            .and_then(openai_account_id_from_token)
                    } else {
                        None
                    }
                })
                .ok_or_else(|| PartnerLlmAccountIdentityError::MissingOAuthAccountId {
                    llm_provider_code: llm_provider_code.to_string(),
                    auth_mode: credential.auth_mode.as_wire_name(),
                })?;
            Ok(PartnerLlmAccountIdentity {
                key: account_id,
                key_type: primerouter_core::account::PartnerAccountKeyType::OAuthAccountId,
            })
        }
        PartnerCredentialAuthMode::KiroCpaOAuth => {
            let account_id =
                crate::domain::cpa::extract_cpa_account_id(credential).ok_or_else(|| {
                    PartnerLlmAccountIdentityError::MissingOAuthAccountId {
                        llm_provider_code: llm_provider_code.to_string(),
                        auth_mode: credential.auth_mode.as_wire_name(),
                    }
                })?;
            Ok(PartnerLlmAccountIdentity {
                key: account_id,
                key_type: primerouter_core::account::PartnerAccountKeyType::OAuthAccountId,
            })
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum PartnerLlmAccountIdentityError {
    MissingOAuthAccountId {
        llm_provider_code: String,
        auth_mode: &'static str,
    },
}

impl std::fmt::Display for PartnerLlmAccountIdentityError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingOAuthAccountId {
                llm_provider_code,
                auth_mode,
            } => write!(
                formatter,
                "OAuth partner LLM account id is required for LLM provider code {llm_provider_code} auth mode {auth_mode}"
            ),
        }
    }
}

impl std::error::Error for PartnerLlmAccountIdentityError {}

pub(crate) fn sha256_hex(input: &[u8]) -> String {
    let digest = Sha256::digest(input);
    let mut output = String::with_capacity(digest.len() * 2);
    for byte in digest {
        output.push_str(&format!("{byte:02x}"));
    }
    output
}

fn stored_account_tier(account_tier: &str) -> String {
    let plan = account_tier.trim();
    plan.to_string()
}
