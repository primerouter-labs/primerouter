use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{
    AttestedWorkerApiStatus, AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{
    ErrorClassifier, HttpFailureContext, UpstreamFailureDecision, now_unix_millis_best_effort,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::infrastructure::http_transport::{
    UpstreamHttpClient, UpstreamHttpRequest, UpstreamTransportFingerprint,
};
use crate::infrastructure::provider::account_benefits::probe_account_json;
use crate::infrastructure::provider::endpoints;
use crate::infrastructure::provider::fingerprint::{
    compile_resolved_transport, headers_from_resolved,
};
use crate::infrastructure::provider::shared::model_capability_snapshot_json;
use primerouter_compat_contract::{
    ChannelKind, ProviderId,
    auxiliary::{AccountProbeKind, AuxiliaryOperation, EndpointParams},
};
use primerouter_trust::{PartnerCredentialAuthMode, PartnerCredentialPayload};
use reqwest::header::HeaderMap;
use serde_json::{Value, json};

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct AntigravityAccountProfile {
    pub(crate) account_tier: String,
    pub(crate) email: Option<String>,
    pub(crate) project_id: Option<String>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct AntigravityAccountProfileProbe {
    pub(crate) profile: AntigravityAccountProfile,
    pub(crate) successful: bool,
    pub(crate) failure: Option<UpstreamFailureDecision>,
    pub(crate) capabilities_json: Option<String>,
}

pub(super) struct CodeAssistState {
    pub(super) body: Value,
    pub(super) headers: HeaderMap,
}

fn context_headers_and_transport(
    context: &RequestFingerprintContext,
    access_token: &str,
    operation: AuxiliaryOperation,
) -> AttestedWorkerResult<(String, HeaderMap, UpstreamTransportFingerprint)> {
    let resolved = endpoints::resolve_context(
        context,
        ChannelKind::AntigravityOauth,
        operation,
        None,
        EndpointParams::default(),
    )?;
    let headers = headers_from_resolved(&resolved, Some(access_token.trim()), None, None)?;
    let bundle = context.pinned_bundle()?;
    let provider =
        endpoints::provider_id_for_code(&context.provider).unwrap_or(ProviderId::Antigravity);
    let transport = compile_resolved_transport(
        &bundle,
        provider,
        ChannelKind::AntigravityOauth,
        operation,
        None,
        context.platform,
        Some(context.client_surface()),
        &resolved,
    )?;
    Ok((resolved.url, headers, transport))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn load_code_assist_for_payload(
    http_client: &UpstreamHttpClient,
    context: &RequestFingerprintContext,
    channel_id: &str,
    provider_code: &str,
    channel_code: &str,
    access_token: &str,
    credential: Option<&StoredPartnerCredential>,
) -> Result<CodeAssistState, AntigravityAccountProfileProbe> {
    load_code_assist_inner(
        http_client,
        context,
        channel_id,
        provider_code,
        channel_code,
        access_token,
        None,
        credential,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn load_code_assist_inner(
    http_client: &UpstreamHttpClient,
    context: &RequestFingerprintContext,
    channel_id: &str,
    provider_code: &str,
    channel_code: &str,
    access_token: &str,
    payload: Option<&PartnerCredentialPayload>,
    credential: Option<&StoredPartnerCredential>,
) -> Result<CodeAssistState, AntigravityAccountProfileProbe> {
    let (url, headers, transport) = match context_headers_and_transport(
        context,
        access_token,
        AuxiliaryOperation::LoadCodeAssist,
    ) {
        Ok(parts) => parts,
        Err(error) => return Err(failed_profile_from_error(error)),
    };
    let load_body: Value = probe_account_json(
        context,
        endpoints::provider_id_for_code(&context.provider).unwrap_or(ProviderId::Antigravity),
        AccountProbeKind::LoadCodeAssistBody,
    )
    .map_err(failed_profile_from_error)?;
    let mut request = UpstreamHttpRequest::post(url)
        .headers(headers)
        .json(&load_body)
        .map_err(failed_profile_from_error)?
        .transport_profile(transport);
    if let Some(credential) = credential {
        request = request.fingerprint_pool_partition_for_credential(credential);
    } else if let Some(payload) = payload {
        request =
            request.fingerprint_pool_partition_for_payload(provider_code, channel_id, payload);
    }
    let response = http_client
        .send_probe(request)
        .await
        .map_err(failed_profile_from_error)?;
    let status = response.status();
    let headers = response.headers().clone();
    let raw_body = response.text().map_err(|error| {
        failed_profile(
            AttestedWorkerApiStatus::Runtime(
                AttestedWorkerRuntimeStatus::UpstreamResponseBodyTextDecodeFailed,
            ),
            format!("Antigravity loadCodeAssist body read failed: {error}"),
            Some(status),
        )
    })?;
    if !response.is_success() {
        let pinned = context.pinned_compatibility().ok();
        let resolved_channel_id = credential
            .map(|c| c.channel_id.as_str())
            .filter(|v| !v.trim().is_empty())
            .unwrap_or(channel_id);
        let resolved_provider_code = credential
            .map(|c| c.llm_provider_code.as_str())
            .filter(|v| !v.trim().is_empty())
            .or_else(|| (!provider_code.trim().is_empty()).then_some(provider_code))
            .unwrap_or(primerouter_compat_contract::ProviderId::Antigravity.as_str());
        let resolved_channel_code = credential
            .map(|c| c.channel_code.as_str())
            .filter(|v| !v.trim().is_empty())
            .or_else(|| (!channel_code.trim().is_empty()).then_some(channel_code))
            .unwrap_or(primerouter_compat_contract::ChannelKind::AntigravityOauth.as_str());
        let ctx = HttpFailureContext {
            status,
            body: &raw_body,
            headers: &headers,
            auth_mode: credential
                .map(|c| c.auth_mode)
                .unwrap_or(PartnerCredentialAuthMode::AntigravityOAuth),
            channel_id: resolved_channel_id,
            provider_code: resolved_provider_code,
            channel_code: resolved_channel_code,
            model: None,
            operation: None,
            cpa_error_kind: None,
            extra_headers: None,
            extra_quota_snapshot: None,
            extra_retry_after_ms: None,
            secret_to_redact: Some(access_token),
            raw_observed_at_transport: false,
            now_millis: now_unix_millis_best_effort(),
            pinned: pinned.as_ref(),
        };
        let classified = ErrorClassifier::classify_http_failure(&ctx);
        return Err(AntigravityAccountProfileProbe {
            profile: unavailable_profile(),
            successful: false,
            failure: Some(classified.decision),
            capabilities_json: None,
        });
    }
    let body: Value = serde_json::from_str(&raw_body).map_err(|error| {
        failed_profile(
            AttestedWorkerApiStatus::Runtime(
                AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
            ),
            format!("Antigravity loadCodeAssist JSON parse failed: {error}"),
            Some(status),
        )
    })?;
    Ok(CodeAssistState {
        body,
        headers,
    })
}

pub(crate) async fn probe_account_profile(
    http_client: &UpstreamHttpClient,
    channel_id: &str,
    provider_code: &str,
    channel_code: &str,
    credential: &PartnerCredentialPayload,
    fingerprint: Option<&RequestFingerprintContext>,
) -> AntigravityAccountProfileProbe {
    if credential.auth_mode != PartnerCredentialAuthMode::AntigravityOAuth {
        return successful_profile(unavailable_profile());
    }
    let resolved_provider_code = if provider_code.trim().is_empty()
        || endpoints::provider_id_for_code(provider_code).ok() == Some(ProviderId::Google)
    {
        ProviderId::Antigravity.as_str()
    } else {
        provider_code
    };
    let resolved_channel_code = if channel_code.trim().is_empty() {
        ChannelKind::AntigravityOauth.as_str()
    } else {
        channel_code
    };
    let Some(context) = fingerprint else {
        return failed_profile_from_error(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::FingerprintBundleProfilesMissing,
            "probe Antigravity account profile",
            "Antigravity account profile requires a Relay fingerprint context",
        ));
    };
    let (userinfo_url, userinfo_headers, userinfo_transport) = match context_headers_and_transport(
        context,
        &credential.access_token,
        AuxiliaryOperation::Userinfo,
    ) {
        Ok(parts) => parts,
        Err(error) => return failed_profile_from_error(error),
    };
    let response = match http_client
        .send_probe(
            UpstreamHttpRequest::get(userinfo_url)
                .headers(userinfo_headers)
                .transport_profile(userinfo_transport)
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
                    AttestedWorkerRuntimeStatus::UpstreamResponseBodyTextDecodeFailed,
                ),
                format!("Google userinfo body read failed: {error}"),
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
        return AntigravityAccountProfileProbe {
            profile: unavailable_profile(),
            successful: false,
            failure: Some(classified.decision),
            capabilities_json: None,
        };
    }
    let userinfo: Value = match serde_json::from_str(&body) {
        Ok(value) => value,
        Err(error) => {
            return failed_profile(
                AttestedWorkerApiStatus::Runtime(
                    AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
                ),
                format!("Google userinfo JSON parse failed: {error}"),
                Some(status),
            );
        }
    };
    if credential.refresh_owner == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
        && !local_login_identity_matches(&userinfo, credential.account_id.as_deref())
    {
        return failed_profile(
            AttestedWorkerApiStatus::Runtime(
                AttestedWorkerRuntimeStatus::ProvisionAccountKeyMismatch,
            ),
            "Antigravity userinfo does not match the synchronized account".into(),
            Some(status),
        );
    }

    let code_assist = match load_code_assist_inner(
        http_client,
        context,
        channel_id,
        resolved_provider_code,
        resolved_channel_code,
        &credential.access_token,
        Some(credential),
        None,
    )
    .await
    {
        Ok(state) => state,
        Err(probe) => return probe,
    };

    let account_tier = extract_tier(&code_assist.body).unwrap_or_default();
    let project_id = extract_project_id(&code_assist.body);
    let email = userinfo
        .get("email")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let capabilities_json = probe_available_models_capabilities(
        http_client,
        context,
        resolved_provider_code,
        channel_id,
        credential,
        project_id.as_deref(),
    )
    .await;
    let mut probe = successful_profile(AntigravityAccountProfile {
        account_tier,
        email,
        project_id,
    });
    probe.capabilities_json = capabilities_json;
    probe
}

async fn probe_available_models_capabilities(
    http_client: &UpstreamHttpClient,
    context: &RequestFingerprintContext,
    provider_code: &str,
    channel_id: &str,
    credential: &PartnerCredentialPayload,
    project_id: Option<&str>,
) -> Option<String> {
    let pinned = context.pinned_compatibility().ok()?;
    let (url, headers, transport) = context_headers_and_transport(
        context,
        &credential.access_token,
        AuxiliaryOperation::FetchAvailableModels,
    )
    .ok()?;
    let payload = match project_id {
        Some(project) => json!({ "project": project }),
        None => json!({}),
    };
    let request = UpstreamHttpRequest::post(url)
        .headers(headers)
        .json(&payload)
        .ok()?
        .transport_profile(transport)
        .fingerprint_pool_partition_for_payload(provider_code, channel_id, credential);
    let response = http_client.send_probe(request).await.ok()?;
    if !response.is_success() {
        return None;
    }
    let body = response.text().ok()?;
    let mut windows = Vec::new();
    let normalized = super::service::normalize_available_models_manifest(&body, &mut windows).ok()?;
    use crate::domain::api_key_execution::ModelCapabilityEndpoint;
    model_capability_snapshot_json(
        &pinned,
        &normalized,
        ProviderId::Google.as_str(),
        "antigravity_models",
        &[
            ModelCapabilityEndpoint::AntigravityStreamGenerateContent,
            ModelCapabilityEndpoint::AntigravityGenerateContent,
        ],
    )
    .ok()
}

pub(crate) fn extract_tier(body: &Value) -> Option<String> {
    ["/paidTier/id", "/currentTier/id"]
        .into_iter()
        .filter_map(|path| body.pointer(path).and_then(Value::as_str))
        .map(str::trim)
        .find(|tier| !tier.is_empty())
        .map(str::to_owned)
}

pub(crate) fn extract_project_id(body: &Value) -> Option<String> {
    body.get("cloudaicompanionProject")
        .and_then(Value::as_str)
        .or_else(|| {
            body.pointer("/cloudaicompanionProject/id")
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub(crate) fn local_login_identity_matches(userinfo: &Value, expected: Option<&str>) -> bool {
    let Some(expected) = expected.map(str::trim).filter(|id| !id.is_empty()) else {
        return false;
    };
    let matches_id = userinfo
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| id.trim() == expected);
    let matches_email = userinfo
        .get("email")
        .and_then(Value::as_str)
        .is_some_and(|email| email.trim().eq_ignore_ascii_case(expected));
    matches_id || matches_email
}

fn successful_profile(profile: AntigravityAccountProfile) -> AntigravityAccountProfileProbe {
    AntigravityAccountProfileProbe {
        profile,
        successful: true,
        failure: None,
        capabilities_json: None,
    }
}

pub(super) fn failed_profile(
    failure: AttestedWorkerApiStatus,
    diagnostic: String,
    upstream_status_code: Option<u16>,
) -> AntigravityAccountProfileProbe {
    let mut decision = ErrorClassifier::classify_status(failure, diagnostic);
    decision.upstream_status_code = upstream_status_code.unwrap_or_default();
    AntigravityAccountProfileProbe {
        profile: unavailable_profile(),
        successful: false,
        failure: Some(decision),
        capabilities_json: None,
    }
}

fn failed_profile_from_error(error: AttestedWorkerError) -> AntigravityAccountProfileProbe {
    AntigravityAccountProfileProbe {
        profile: unavailable_profile(),
        successful: false,
        failure: Some(ErrorClassifier::classify_worker_error(&error)),
        capabilities_json: None,
    }
}

fn unavailable_profile() -> AntigravityAccountProfile {
    AntigravityAccountProfile {
        account_tier: String::new(),
        email: None,
        project_id: None,
    }
}
