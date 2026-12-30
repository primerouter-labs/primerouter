use crate::domain::enclave_attested_worker::EnclaveAttestedWorker;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::ports::oauth_refresh::{OAuthRefreshOutcome, PartnerOAuthRefreshPort};
use primerouter_trust::{SealedAttestedWorkerPayload, SealedPartnerClientPayload};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexImportPayload {
    refresh_token: String,
    response_public_key_b64: String,
    #[serde(default)]
    allowed_upstream_domains: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OAuthCredentialImportPayload {
    egress_source: Option<primerouter_trust::PartnerAccountEgressSource>,
    partner_instance_id: Option<String>,
    proxy: Option<primerouter_trust::PartnerProxyConfig>,
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    response_public_key_b64: String,
    #[serde(default)]
    allowed_upstream_domains: Vec<String>,
}

pub(crate) async fn import_codex_refresh_token(
    worker: &EnclaveAttestedWorker,
    oauth: &dyn PartnerOAuthRefreshPort,
    operation_id: &str,
    session_id: &str,
    llm_provider_id: &str,
    sealed_payload: &SealedAttestedWorkerPayload,
) -> AttestedWorkerResult<SealedPartnerClientPayload> {
    let context = format!("codex-refresh-import/{session_id}/{operation_id}");
    let input: CodexImportPayload =
        worker.open_sealed_attested_worker_json(&context, sealed_payload)?;
    if input.refresh_token.trim().is_empty() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::OAuthRefreshTokenMissing,
            "import Codex refresh token",
            "refresh token is missing",
        ));
    }
    let allowed_upstream_domains = primerouter_trust::domain_allowlist::normalize_allowed_domains(
        &input.allowed_upstream_domains,
        false,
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
            "import Codex refresh token",
            error.to_string(),
        )
    })?;
    let tokens = match oauth
        .import_codex_refresh_token(
            llm_provider_id,
            operation_id,
            input.refresh_token.trim(),
            &allowed_upstream_domains,
        )
        .await?
    {
        OAuthRefreshOutcome::Refreshed(tokens) => tokens,
        OAuthRefreshOutcome::Rejected(rejection) => {
            return Err(AttestedWorkerError::from_decision_http(
                primerouter_compat_contract::ProviderId::OpenAi.as_str(),
                rejection.failure_status,
                rejection
                    .upstream_error_description
                    .unwrap_or_else(|| "OAuth refresh was rejected".into()),
                rejection.failure,
                Vec::new(),
            ));
        }
    };
    primerouter_trust::crypto::seal_refresh_result_to_partner_client(
        &input.response_public_key_b64,
        operation_id,
        &serde_json::json!({
            "access_token": tokens.access_token,
            "refresh_token": tokens.refresh_token.unwrap_or(input.refresh_token),
            "id_token": tokens.id_token,
            "expires_in": tokens.expires_in_seconds,
        }),
    )
    .map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::OAuthRefreshResponseInvalid,
            "seal Codex import result for Partner Client",
            error,
        )
    })
}

pub(crate) async fn import_oauth_credential(
    worker: &EnclaveAttestedWorker,
    oauth: &dyn PartnerOAuthRefreshPort,
    operation_id: &str,
    session_id: &str,
    llm_provider_id: &str,
    llm_provider_code: &str,
    partner_owner_user_id: &str,
    sealed_payload: &SealedAttestedWorkerPayload,
) -> AttestedWorkerResult<SealedPartnerClientPayload> {
    let provider = primerouter_compat_contract::ProviderId::parse(llm_provider_code).filter(|id| {
        matches!(
            id,
            primerouter_compat_contract::ProviderId::OpenAi
                | primerouter_compat_contract::ProviderId::Anthropic
                | primerouter_compat_contract::ProviderId::Antigravity
        )
    });
    let Some(provider) = provider else {
        return Err(AttestedWorkerError::UnsupportedLlmProvider {
            llm_provider_code: llm_provider_code.to_owned(),
            realtime: false,
        });
    };
    let provider_code = provider.as_str();
    let context = format!("oauth-credential-import/{session_id}/{operation_id}");
    let input: OAuthCredentialImportPayload =
        worker.open_sealed_attested_worker_json(&context, sealed_payload)?;
    let access_token = input
        .access_token
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let refresh_token = input
        .refresh_token
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if provider == primerouter_compat_contract::ProviderId::OpenAi && refresh_token.is_none() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::OAuthRefreshTokenMissing,
            "import OAuth credential",
            "refresh token is missing",
        ));
    }
    if access_token.is_none() && refresh_token.is_none() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::OAuthRefreshTokenMissing,
            "import OAuth credential",
            "access token and refresh token are both missing",
        ));
    }
    use crate::domain::upstream_route::{
        AttestedWorkerUpstreamRoute, AttestedWorkerUpstreamRouteMode,
    };
    use primerouter_trust::PartnerAccountEgressSource as Egress;
    // Earlier clients sent no routing fields and used the Worker directly.
    let egress = input.egress_source.unwrap_or(Egress::AttestedWorker);
    if matches!(egress, Egress::Proxy | Egress::PartnerProxy) != input.proxy.is_some() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
            "import OAuth credential",
            "inconsistent proxy selection",
        ));
    }
    let route = if matches!(egress, Egress::PartnerClient | Egress::PartnerProxy) {
        AttestedWorkerUpstreamRoute::new(
            AttestedWorkerUpstreamRouteMode::Partner,
            partner_owner_user_id,
            input.partner_instance_id.unwrap_or_default(),
        )?
    } else {
        AttestedWorkerUpstreamRoute::attested_worker()
    };
    let proxy = if let Some(proxy) = &input.proxy {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| AttestedWorkerError::proxy_unavailable(&proxy.display_name, error))?
            .as_secs();
        proxy
            .effective_proxy(now)
            .map_err(|error| AttestedWorkerError::proxy_unavailable(&proxy.display_name, error))?
            .cloned()
    } else {
        None
    };
    let allowed_upstream_domains = primerouter_trust::domain_allowlist::normalize_allowed_domains(
        &input.allowed_upstream_domains,
        false,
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
            "import OAuth credential",
            error.to_string(),
        )
    })?;
    let imported = oauth
        .import_oauth_credential(
            llm_provider_id,
            &provider_code,
            route,
            proxy,
            operation_id,
            access_token,
            refresh_token,
            &allowed_upstream_domains,
        )
        .await?;
    primerouter_trust::crypto::seal_refresh_result_to_partner_client(
        &input.response_public_key_b64,
        operation_id,
        &serde_json::json!({
            "access_token": imported.access_token,
            "refresh_token": imported.refresh_token,
            "id_token": imported.id_token,
            "expires_in": imported.expires_in,
            "account_id": imported.account_id,
            "email": imported.email,
            "organization_id": imported.organization_id,
            "rate_limit_tier": imported.rate_limit_tier,
        }),
    )
    .map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::OAuthRefreshResponseInvalid,
            "seal OAuth credential import result for Partner Client",
            error,
        )
    })
}
