use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{OAuthRefreshFailureContext, now_unix_millis_best_effort};
use crate::infrastructure::http_transport::UpstreamHttpResponse;
use crate::infrastructure::provider::failure_funnel;
use crate::ports::oauth_refresh::{OAuthRefreshOutcome, RefreshedOAuthTokens};
use primerouter_trust::PartnerCredentialAuthMode;
use serde::Deserialize;

#[derive(Clone, Copy)]
pub(crate) enum OAuthProvider {
    Codex,
    Claude,
    Antigravity,
}

impl OAuthProvider {
    fn name(self) -> &'static str {
        match self {
            Self::Codex => "OpenAI",
            Self::Claude => "Claude",
            Self::Antigravity => "Antigravity",
        }
    }

    fn auth_mode(self) -> PartnerCredentialAuthMode {
        match self {
            Self::Codex => PartnerCredentialAuthMode::Codex,
            Self::Claude => PartnerCredentialAuthMode::ClaudeOAuth,
            Self::Antigravity => PartnerCredentialAuthMode::AntigravityOAuth,
        }
    }

    fn canonical_provider_code(self) -> &'static str {
        match self {
            Self::Codex => primerouter_compat_contract::ProviderId::OpenAi.as_str(),
            Self::Claude => primerouter_compat_contract::ProviderId::Anthropic.as_str(),
            Self::Antigravity => primerouter_compat_contract::ProviderId::Antigravity.as_str(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

pub(super) fn require_refresh_token(
    credential: &StoredPartnerCredential,
) -> AttestedWorkerResult<&str> {
    credential
        .refresh_token()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::OAuthRefreshTokenMissing,
                "build OAuth refresh request",
                "refresh token is missing",
            )
        })
}

pub(super) async fn decode(
    response: UpstreamHttpResponse,
    provider: OAuthProvider,
    channel_id: &str,
    provider_code: &str,
    channel_code: &str,
    secret_to_redact: Option<&str>,
    pinned: Option<&crate::domain::compatibility::PinnedFingerprintBundle>,
) -> AttestedWorkerResult<OAuthRefreshOutcome> {
    let status = response.status();
    let is_success = response.is_success();
    let headers = response.headers().clone();
    let body = response.text().map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::OAuthRefreshResponseReadFailed,
            "read OAuth refresh response",
            error,
        )
    })?;
    if !is_success {
        let resolved_provider_code = if provider_code.trim().is_empty() {
            provider.canonical_provider_code()
        } else {
            provider_code
        };
        let ctx = OAuthRefreshFailureContext {
            status,
            body: &body,
            headers: &headers,
            auth_mode: provider.auth_mode(),
            channel_id,
            provider_code: resolved_provider_code,
            channel_code,
            cpa_error_kind: None,
            extra_headers: None,
            extra_quota_snapshot: None,
            extra_retry_after_ms: None,
            secret_to_redact,
            now_millis: now_unix_millis_best_effort(),
            pinned,
        };
        return Ok(OAuthRefreshOutcome::Rejected(
            failure_funnel::oauth_refresh_rejection(&ctx),
        ));
    }
    let token: TokenResponse = serde_json::from_str(&body).map_err(|error| {
        AttestedWorkerError::runtime_cause(
            AttestedWorkerRuntimeStatus::OAuthRefreshResponseInvalid,
            "decode OAuth refresh response",
            primerouter_error_contract::ErrorCause::with_detail(
                format!("{} token response is invalid: {error}", provider.name()),
                error,
            ),
        )
    })?;
    if token.access_token.trim().is_empty() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::OAuthRefreshResponseInvalid,
            "decode OAuth refresh response",
            "OAuth response access token is empty",
        ));
    }
    let expires_in_seconds = token.expires_in.filter(|value| *value > 0).ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::OAuthRefreshResponseInvalid,
            "decode OAuth refresh response",
            "OAuth response expires_in is missing or zero",
        )
    })?;
    Ok(OAuthRefreshOutcome::Refreshed(RefreshedOAuthTokens {
        access_token: token.access_token,
        refresh_token: token.refresh_token,
        id_token: token.id_token,
        cpa_auth_json: None,
        expires_in_seconds,
    }))
}
