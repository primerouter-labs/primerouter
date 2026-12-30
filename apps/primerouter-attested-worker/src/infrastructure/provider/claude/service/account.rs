use crate::domain::error::{AttestedWorkerApiStatus, AttestedWorkerRuntimeStatus};
use crate::domain::error_classifier::{
    ErrorClassifier, HttpFailureContext, UpstreamFailureDecision, now_unix_millis_best_effort,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::infrastructure::http_transport::{UpstreamHttpClient, UpstreamHttpRequest};
use crate::infrastructure::provider::{
    account_benefits::{non_secret_response, probe_account_json},
    endpoints,
    fingerprint::{compile_resolved_transport, headers_from_resolved},
};
use primerouter_compat_contract::{
    ChannelKind, ProviderId,
    auxiliary::{AccountProbeKind, AuxiliaryOperation, EndpointParams},
};
use primerouter_trust::{PartnerCredentialAuthMode, PartnerCredentialPayload};
use reqwest::header::HeaderValue;
use serde_json::Value;

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct ClaudeAccountProfile {
    pub(crate) account_tier: String,
    pub(crate) email: Option<String>,
    pub(crate) organization_id: Option<String>,
    pub(crate) organization_role: Option<String>,
    pub(crate) rate_limit_tier: Option<String>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct ClaudeAccountProfileProbe {
    pub(crate) profile: ClaudeAccountProfile,
    pub(crate) successful: bool,
    pub(crate) failure: Option<UpstreamFailureDecision>,
}

pub(crate) async fn probe_account_profile(
    http_client: &UpstreamHttpClient,
    channel_id: &str,
    provider_code: &str,
    channel_code: &str,
    credential: &PartnerCredentialPayload,
    fingerprint: Option<&RequestFingerprintContext>,
) -> ClaudeAccountProfileProbe {
    if !credential.auth_mode.is_claude_oauth_token() {
        return successful_profile(unavailable_profile());
    }
    let resolved_provider_code = if provider_code.trim().is_empty()
        || endpoints::provider_id_for_code(provider_code).ok()
            == Some(primerouter_compat_contract::ProviderId::Anthropic)
    {
        primerouter_compat_contract::ProviderId::Anthropic.as_str()
    } else {
        provider_code
    };
    let resolved_channel_code = if channel_code.trim().is_empty() {
        ChannelKind::ClaudeOauth.as_str()
    } else {
        channel_code
    };
    let Some(context) = fingerprint else {
        let error = crate::domain::error::AttestedWorkerError::claude_fingerprint_unsupported(
            "missing",
            "Claude account profile requires a Relay fingerprint context",
        );
        return failed_profile_from_error(error);
    };

    let resolved = match endpoints::resolve_context(
        context,
        ChannelKind::ClaudeOauth,
        AuxiliaryOperation::OAuthProfile,
        None,
        EndpointParams::default(),
    ) {
        Ok(resolved) => resolved,
        Err(error) => return failed_profile_from_error(error),
    };
    let mut headers = match headers_from_resolved(&resolved, None, None, None) {
        Ok(headers) => headers,
        Err(error) => return failed_profile_from_error(error),
    };
    headers.insert(
        "authorization",
        match claude_oauth_authorization_header(&credential.access_token) {
            Ok(value) => value,
            Err(error) => {
                return failed_profile(
                    AttestedWorkerApiStatus::Runtime(
                        AttestedWorkerRuntimeStatus::ClaudeOAuthProfileAuthorizationHeaderInvalid,
                    ),
                    format!("Claude OAuth profile authorization header is invalid: {error}"),
                    None,
                );
            }
        },
    );
    headers.insert("content-type", HeaderValue::from_static("application/json"));
    headers.insert("cache-control", HeaderValue::from_static("no-cache"));

    let bundle = match context.pinned_bundle() {
        Ok(bundle) => bundle,
        Err(error) => return failed_profile_from_error(error),
    };
    let transport = match compile_resolved_transport(
        &bundle,
        ProviderId::Anthropic,
        ChannelKind::ClaudeOauth,
        AuxiliaryOperation::OAuthProfile,
        None,
        context.platform,
        Some(context.client_surface()),
        &resolved,
    ) {
        Ok(transport) => transport,
        Err(error) => return failed_profile_from_error(error),
    };
    let response = match http_client
        .send_probe(
            UpstreamHttpRequest::get(resolved.url)
                .headers(headers)
                .transport_profile(transport)
                .fingerprint_pool_partition_for_payload(
                    resolved_provider_code,
                    channel_id,
                    credential,
                ),
        )
        .await
    {
        Ok(response) => response,
        Err(error) => return failed_profile_from_error(error),
    };
    let status = response.status();
    let response_headers = response.headers().clone();
    let body = match response.text() {
        Ok(body) => body,
        Err(error) => {
            return failed_profile(
                AttestedWorkerApiStatus::Runtime(
                    AttestedWorkerRuntimeStatus::ClaudeOAuthProfileResponseReadFailed,
                ),
                format!("Claude OAuth profile body read failed: {error}"),
                Some(status),
            );
        }
    };
    if !response.is_success() {
        let pinned = context.pinned_compatibility().ok();
        let ctx = HttpFailureContext {
            status,
            body: &body,
            headers: &response_headers,
            auth_mode: credential.auth_mode,
            channel_id,
            provider_code: resolved_provider_code,
            channel_code: resolved_channel_code,
            model: None,
            operation: None,
            cpa_error_kind: None,
            extra_headers: None,
            extra_quota_snapshot: None,
            extra_retry_after_ms: None,
            secret_to_redact: Some(credential.access_token.as_str()),
            raw_observed_at_transport: false,
            now_millis: now_unix_millis_best_effort(),
            pinned: pinned.as_ref(),
        };
        let classified = ErrorClassifier::classify_http_failure(&ctx);
        return ClaudeAccountProfileProbe {
            profile: unavailable_profile(),
            successful: false,
            failure: Some(classified.decision),
        };
    }
    let value: Value = match serde_json::from_str(&body) {
        Ok(value) => value,
        Err(error) => {
            return failed_profile(
                AttestedWorkerApiStatus::Runtime(
                    AttestedWorkerRuntimeStatus::ClaudeOAuthProfileResponseJsonInvalid,
                ),
                format!("Claude OAuth profile JSON parse failed: {error}"),
                Some(status),
            );
        }
    };
    if credential.refresh_owner == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
        && !local_login_identity_matches(&value, credential.account_id.as_deref())
    {
        return failed_profile(
            AttestedWorkerApiStatus::Runtime(
                AttestedWorkerRuntimeStatus::ProvisionAccountKeyMismatch,
            ),
            "Claude profile does not match the synchronized account".into(),
            Some(status),
        );
    }
    let email = profile_email(&value);
    let organization_id = profile_str(&value, "/organization/uuid").or_else(|| {
        credential
            .organization_id
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    });
    let rate_limit_tier = profile_str(&value, "/organization/rate_limit_tier");
    let mut sanitized = value;
    non_secret_response(&mut sanitized);
    let tier: Option<String> = match probe_account_json(
        context,
        ProviderId::Anthropic,
        AccountProbeKind::ProfileTier { body: sanitized },
    ) {
        Ok(tier) => tier,
        Err(error) => return failed_profile_from_error(error),
    };
    let organization_role = if credential.auth_mode == PartnerCredentialAuthMode::ClaudeOAuth {
        probe_account_roles(
            http_client,
            resolved_provider_code,
            channel_id,
            credential,
            context,
        )
        .await
        .or_else(|| {
            credential
                .organization_role
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        })
    } else {
        credential
            .organization_role
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    successful_profile(ClaudeAccountProfile {
        account_tier: tier.unwrap_or_default(),
        email,
        organization_id,
        organization_role,
        rate_limit_tier,
    })
}

async fn probe_account_roles(
    http_client: &UpstreamHttpClient,
    provider_code: &str,
    channel_id: &str,
    credential: &PartnerCredentialPayload,
    context: &RequestFingerprintContext,
) -> Option<String> {
    let resolved = match endpoints::resolve_context(
        context,
        ChannelKind::ClaudeOauth,
        AuxiliaryOperation::OAuthRoles,
        None,
        EndpointParams::default(),
    ) {
        Ok(resolved) => resolved,
        Err(error) => {
            tracing::debug!(
                %error,
                "Claude OAuth roles endpoint unavailable in active bundle; skipping roles probe"
            );
            return None;
        }
    };
    let mut headers = match headers_from_resolved(
        &resolved,
        Some(credential.access_token.trim()),
        None,
        None,
    ) {
        Ok(headers) => headers,
        Err(error) => {
            tracing::debug!(%error, "build Claude OAuth roles headers failed; skipping roles probe");
            return None;
        }
    };
    if !headers.contains_key("authorization") {
        let Ok(auth) = claude_oauth_authorization_header(&credential.access_token) else {
            return None;
        };
        headers.insert("authorization", auth);
    }
    if !headers.contains_key("content-type") {
        headers.insert("content-type", HeaderValue::from_static("application/json"));
    }
    let bundle = match context.pinned_bundle() {
        Ok(bundle) => bundle,
        Err(error) => {
            tracing::debug!(%error, "resolve pinned bundle for Claude OAuth roles probe failed");
            return None;
        }
    };
    let transport = match compile_resolved_transport(
        &bundle,
        ProviderId::Anthropic,
        ChannelKind::ClaudeOauth,
        AuxiliaryOperation::OAuthRoles,
        None,
        context.platform,
        Some(context.client_surface()),
        &resolved,
    ) {
        Ok(transport) => transport,
        Err(error) => {
            tracing::debug!(%error, "compile transport for Claude OAuth roles probe failed");
            return None;
        }
    };
    let response = match http_client
        .send_probe(
            UpstreamHttpRequest::get(resolved.url)
                .headers(headers)
                .transport_profile(transport)
                .fingerprint_pool_partition_for_payload(provider_code, channel_id, credential),
        )
        .await
    {
        Ok(response) => response,
        Err(error) => {
            tracing::debug!(%error, "Claude OAuth roles probe request failed; continuing without role");
            return None;
        }
    };
    if !response.is_success() {
        tracing::debug!(
            status = response.status(),
            "Claude OAuth roles probe returned non-success status; continuing without role"
        );
        return None;
    }
    let body = match response.text() {
        Ok(body) => body,
        Err(error) => {
            tracing::debug!(%error, "read Claude OAuth roles response failed");
            return None;
        }
    };
    let value: Value = match serde_json::from_str(&body) {
        Ok(value) => value,
        Err(error) => {
            tracing::debug!(%error, "parse Claude OAuth roles JSON failed");
            return None;
        }
    };
    value
        .get("organization_role")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|role| !role.is_empty())
        .map(str::to_string)
}

pub(crate) fn local_login_identity_matches(value: &Value, expected: Option<&str>) -> bool {
    expected
        .filter(|id| !id.trim().is_empty())
        .is_some_and(|id| value.pointer("/account/uuid").and_then(Value::as_str) == Some(id))
}

fn claude_oauth_authorization_header(
    access_token: &str,
) -> Result<HeaderValue, reqwest::header::InvalidHeaderValue> {
    HeaderValue::from_str(&format!("Bearer {access_token}"))
}

fn successful_profile(profile: ClaudeAccountProfile) -> ClaudeAccountProfileProbe {
    ClaudeAccountProfileProbe {
        profile,
        successful: true,
        failure: None,
    }
}

fn failed_profile(
    failure: AttestedWorkerApiStatus,
    diagnostic: String,
    upstream_status_code: Option<u16>,
) -> ClaudeAccountProfileProbe {
    let mut decision = ErrorClassifier::classify_status(failure, diagnostic);
    decision.upstream_status_code = upstream_status_code.unwrap_or_default();
    ClaudeAccountProfileProbe {
        profile: unavailable_profile(),
        successful: false,
        failure: Some(decision),
    }
}

fn failed_profile_from_error(
    error: crate::domain::error::AttestedWorkerError,
) -> ClaudeAccountProfileProbe {
    ClaudeAccountProfileProbe {
        profile: unavailable_profile(),
        successful: false,
        failure: Some(ErrorClassifier::classify_worker_error(&error)),
    }
}

fn unavailable_profile() -> ClaudeAccountProfile {
    ClaudeAccountProfile {
        account_tier: String::new(),
        email: None,
        organization_id: None,
        organization_role: None,
        rate_limit_tier: None,
    }
}

fn profile_str(value: &Value, pointer: &str) -> Option<String> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn profile_email(value: &Value) -> Option<String> {
    [
        value.pointer("/account/email"),
        value.pointer("/account/email_address"),
        value.get("email"),
        value.pointer("/user/email"),
        value.pointer("/profile/email"),
    ]
    .into_iter()
    .flatten()
    .find_map(Value::as_str)
    .map(str::trim)
    .filter(|email| !email.is_empty())
    .map(str::to_string)
}
