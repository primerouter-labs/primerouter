use crate::application::config::OpenAiAccountTierConfig;
use crate::domain::error::{
    AttestedWorkerApiStatus, AttestedWorkerError, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{
    ErrorClassifier, HttpFailureContext, UpstreamFailureDecision, now_unix_millis_best_effort,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::infrastructure::http_transport::{UpstreamHttpClient, UpstreamHttpRequest};
use crate::infrastructure::provider::account_benefits::{non_secret_response, probe_account_json};
use crate::infrastructure::provider::fingerprint::codex::chatgpt_account_endpoint;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use primerouter_compat_contract::{
    ProviderId,
    auxiliary::{AccountProbeKind, AuxiliaryOperation, EndpointParams},
};
use primerouter_trust::{PartnerCredentialAuthMode, PartnerCredentialPayload};
use reqwest::header::HeaderMap;
use serde_json::Value;

const OPENAI_PROVIDER: &str = primerouter_compat_contract::ProviderId::OpenAi.as_str();
const OPENAI_AUTH_CLAIM: &str = "https://api.openai.com/auth";
const OPENAI_PROFILE_CLAIM: &str = "https://api.openai.com/profile";

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct OpenAiAccountProfile {
    pub account_tier: String,
    pub email: Option<String>,
    pub subscription: Option<crate::domain::account_status::SubscriptionObservation>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct OpenAiAccountProfileProbe {
    pub profile: OpenAiAccountProfile,
    pub account_tier_verified: bool,
    pub successful: bool,
    pub failure: Option<UpstreamFailureDecision>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
struct OpenAiAccountProfileProbeFailure {
    decision: UpstreamFailureDecision,
}

impl OpenAiAccountProfileProbeFailure {
    fn from_status(
        status: AttestedWorkerApiStatus,
        diagnostic: impl Into<String>,
        upstream_status_code: Option<u16>,
    ) -> Self {
        let mut decision = ErrorClassifier::classify_status(status, diagnostic);
        decision.upstream_status_code = upstream_status_code.unwrap_or_default();
        Self { decision }
    }

    fn from_worker_error(error: AttestedWorkerError) -> Self {
        Self {
            decision: ErrorClassifier::classify_worker_error(&error),
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn probe_account_profile(
    channel_id: &str,
    llm_provider_code: &str,
    channel_code: &str,
    credential: &PartnerCredentialPayload,
    config: &OpenAiAccountTierConfig,
    http_client: &UpstreamHttpClient,
    request_fingerprint: Option<&RequestFingerprintContext>,
) -> OpenAiAccountProfileProbe {
    if !llm_provider_code.eq_ignore_ascii_case(OPENAI_PROVIDER) {
        return OpenAiAccountProfileProbe {
            profile: OpenAiAccountProfile {
                account_tier: String::new(),
                email: None,
                subscription: None,
            },
            account_tier_verified: false,
            successful: false,
            failure: Some(ErrorClassifier::classify_status(
                AttestedWorkerApiStatus::UpstreamUsageEndpointUnsupported,
                "OpenAI profile probe requires openai provider",
            )),
        };
    }
    let local_email =
        trusted_openai_local_email(credential).or_else(|| explicit_account_email(credential));
    if is_openai_platform_api_key_credential(credential) {
        return successful_profile(
            OpenAiAccountProfile {
                account_tier: "api".to_string(),
                email: local_email,
                subscription: None,
            },
            true,
        );
    }
    if !config.enabled {
        return OpenAiAccountProfileProbe {
            profile: OpenAiAccountProfile {
                account_tier: String::new(),
                email: local_email,
                subscription: None,
            },
            account_tier_verified: false,
            successful: false,
            failure: Some(ErrorClassifier::classify_status(
                AttestedWorkerApiStatus::UpstreamUsageEndpointUnsupported,
                "OpenAI account tier probing is disabled",
            )),
        };
    }

    match fetch_live_chatgpt_account_profile(
        channel_id,
        llm_provider_code,
        channel_code,
        credential,
        http_client,
        request_fingerprint,
    )
    .await
    {
        Ok(profile) => successful_profile(
            OpenAiAccountProfile {
                account_tier: profile.account_tier,
                email: local_email.or(profile.email),
                subscription: profile.subscription,
            },
            true,
        ),
        Err(failure) => OpenAiAccountProfileProbe {
            profile: OpenAiAccountProfile {
                account_tier: request_fingerprint
                    .and_then(|context| {
                        trusted_openai_local_tier(credential).and_then(|tier| {
                            probe_account_json::<String>(
                                context,
                                ProviderId::OpenAi,
                                AccountProbeKind::NormalizeTier { tier },
                            )
                            .ok()
                        })
                    })
                    .unwrap_or_default(),
                email: local_email,
                subscription: None,
            },
            account_tier_verified: false,
            successful: false,
            failure: Some(failure.decision),
        },
    }
}

pub fn extract_account_id_from_id_token(token: &str) -> Option<String> {
    extract_account_id_from_jwt(token)
}

pub fn extract_account_id_from_access_token(token: &str) -> Option<String> {
    extract_account_id_from_jwt(token)
}

fn extract_account_id_from_jwt(token: &str) -> Option<String> {
    let payload = decode_jwt_payload(token)?;
    string_field(payload.get(OPENAI_AUTH_CLAIM), "chatgpt_account_id").map(str::to_string)
}

fn is_openai_platform_api_key_credential(credential: &PartnerCredentialPayload) -> bool {
    credential.auth_mode == PartnerCredentialAuthMode::ApiKey
        && credential.access_token.trim_start().starts_with("sk-")
}

fn explicit_account_email(credential: &PartnerCredentialPayload) -> Option<String> {
    credential.email.as_deref().and_then(normalize_email)
}

fn trusted_openai_local_tier(credential: &PartnerCredentialPayload) -> Option<String> {
    if is_openai_platform_api_key_credential(credential) {
        return Some("api".to_string());
    }
    credential
        .id_token
        .as_deref()
        .and_then(extract_tier_from_id_token)
}

fn trusted_openai_local_email(credential: &PartnerCredentialPayload) -> Option<String> {
    if is_openai_platform_api_key_credential(credential) {
        return None;
    }
    credential
        .id_token
        .as_deref()
        .and_then(extract_email_from_id_token)
}

fn codex_payload_fingerprint_pool_partition(
    credential: &PartnerCredentialPayload,
) -> Option<String> {
    let registration_id = credential.credential_registration_id.trim();
    let binding_id = credential.binding_id.trim();
    if registration_id.is_empty() || binding_id.is_empty() {
        return None;
    }
    let account_id = credential
        .account_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            credential
                .id_token
                .as_deref()
                .and_then(extract_account_id_from_id_token)
        })
        .or_else(|| extract_account_id_from_access_token(&credential.access_token))?;
    Some(format!(
        "provider:openai|auth:codex|account:{account_id}|registration:{registration_id}|binding:{binding_id}|revision:{}|worker-generation:{}",
        credential.runtime_config_revision,
        credential.attested_worker_generation.unwrap_or_default(),
    ))
}

async fn fetch_chatgpt_usage_profile_probe(
    channel_id: &str,
    provider_code: &str,
    channel_code: &str,
    credential: &PartnerCredentialPayload,
    http_client: &UpstreamHttpClient,
    request_fingerprint: Option<&RequestFingerprintContext>,
) -> Result<OpenAiAccountProfile, OpenAiAccountProfileProbeFailure> {
    let access_token = require_openai_profile_access_token(&credential.access_token)?;
    let account_id = preferred_account_ids(credential, access_token)
        .into_iter()
        .next()
        .ok_or_else(|| {
            OpenAiAccountProfileProbeFailure::from_status(
                AttestedWorkerApiStatus::Runtime(
                    AttestedWorkerRuntimeStatus::ChatGptUsageAccountIdMissing,
                ),
                "OpenAI usage account id is missing",
                None,
            )
        })?;

    let context = request_fingerprint
        .filter(|context| context.is_codex())
        .ok_or_else(|| {
            OpenAiAccountProfileProbeFailure::from_status(
                AttestedWorkerApiStatus::Runtime(
                    AttestedWorkerRuntimeStatus::CodexFingerprintContextMissing,
                ),
                "Codex request fingerprint context is required",
                None,
            )
        })?;
    let (resolved, headers, transport) = chatgpt_account_endpoint(
        Some(&account_id),
        Some(access_token),
        context,
        AuxiliaryOperation::CodexWhamUsage,
        EndpointParams::default(),
    )
    .map_err(OpenAiAccountProfileProbeFailure::from_worker_error)?;
    let mut request = UpstreamHttpRequest::get(resolved.url)
        .headers(headers)
        .bearer_auth(access_token)
        .map_err(|error| {
            OpenAiAccountProfileProbeFailure::from_status(
                AttestedWorkerApiStatus::Runtime(
                    AttestedWorkerRuntimeStatus::OpenAiUsageProfileRequestBuildFailed,
                ),
                format!("OpenAI usage profile request build failed: {error}"),
                None,
            )
        })?
        .transport_profile(transport);
    if let Some(partition) = codex_payload_fingerprint_pool_partition(credential) {
        request = request.fingerprint_pool_partition(partition);
    }
    let response = http_client
        .send_probe(request)
        .await
        .map_err(OpenAiAccountProfileProbeFailure::from_worker_error)?;
    let status = response.status();
    let response_headers = response.headers().clone();
    let body = response.text().map_err(|error| {
        OpenAiAccountProfileProbeFailure::from_status(
            AttestedWorkerApiStatus::Runtime(
                AttestedWorkerRuntimeStatus::OpenAiUsageProfileResponseReadFailed,
            ),
            format!("OpenAI usage profile response read failed: {error}"),
            Some(status),
        )
    })?;
    if !response.is_success() {
        let pinned = context.pinned_compatibility().ok();
        return Err(classify_profile_probe_failure(
            credential.auth_mode,
            channel_id,
            provider_code,
            channel_code,
            access_token,
            status,
            &body,
            &response_headers,
            pinned.as_ref(),
        ));
    }
    let mut body: Value = serde_json::from_str(&body).map_err(|error| {
        OpenAiAccountProfileProbeFailure::from_status(
            AttestedWorkerApiStatus::Runtime(
                AttestedWorkerRuntimeStatus::OpenAiUsageProfileResponseJsonInvalid,
            ),
            format!("OpenAI usage profile JSON parse failed: {error}"),
            Some(status),
        )
    })?;
    let email = body
        .get("email")
        .and_then(Value::as_str)
        .and_then(normalize_email);
    non_secret_response(&mut body);
    let account_tier: Option<String> = probe_account_json(
        context,
        ProviderId::OpenAi,
        AccountProbeKind::ProfileTier { body },
    )
    .map_err(OpenAiAccountProfileProbeFailure::from_worker_error)?;
    let account_tier = account_tier.ok_or_else(|| {
        OpenAiAccountProfileProbeFailure::from_status(
            AttestedWorkerApiStatus::Runtime(
                AttestedWorkerRuntimeStatus::OpenAiUsageProfileTierMissing,
            ),
            "OpenAI usage profile response did not include plan_type",
            Some(status),
        )
    })?;
    Ok(OpenAiAccountProfile {
        account_tier: account_tier.clone(),
        email,
        subscription: super::subscription::query_subscription(
            http_client,
            credential,
            &account_tier,
            &account_id,
            context,
        )
        .await
        .map_err(OpenAiAccountProfileProbeFailure::from_worker_error)?,
    })
}

async fn fetch_live_chatgpt_account_profile(
    channel_id: &str,
    provider_code: &str,
    channel_code: &str,
    credential: &PartnerCredentialPayload,
    http_client: &UpstreamHttpClient,
    request_fingerprint: Option<&RequestFingerprintContext>,
) -> Result<OpenAiAccountProfile, OpenAiAccountProfileProbeFailure> {
    fetch_chatgpt_usage_profile_probe(
        channel_id,
        provider_code,
        channel_code,
        credential,
        http_client,
        request_fingerprint,
    )
    .await
}

fn require_openai_profile_access_token(
    access_token: &str,
) -> Result<&str, OpenAiAccountProfileProbeFailure> {
    let access_token = access_token.trim();
    if access_token.is_empty() {
        return Err(OpenAiAccountProfileProbeFailure::from_status(
            AttestedWorkerApiStatus::Runtime(
                AttestedWorkerRuntimeStatus::OpenAiProfileAccessTokenMissing,
            ),
            "OpenAI account profile access token is missing",
            None,
        ));
    }
    Ok(access_token)
}

fn successful_profile(
    profile: OpenAiAccountProfile,
    account_tier_verified: bool,
) -> OpenAiAccountProfileProbe {
    OpenAiAccountProfileProbe {
        profile,
        account_tier_verified,
        successful: true,
        failure: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn classify_profile_probe_failure(
    auth_mode: PartnerCredentialAuthMode,
    channel_id: &str,
    provider_code: &str,
    channel_code: &str,
    access_token: &str,
    status: u16,
    body: &str,
    headers: &HeaderMap,
    pinned: Option<&crate::domain::compatibility::PinnedFingerprintBundle>,
) -> OpenAiAccountProfileProbeFailure {
    let resolved_provider_code = if provider_code.trim().is_empty() {
        OPENAI_PROVIDER
    } else {
        provider_code
    };
    let resolved_channel_code = if channel_code.trim().is_empty() {
        primerouter_compat_contract::ChannelKind::Codex.as_str()
    } else {
        channel_code
    };
    let ctx = HttpFailureContext {
        status,
        body,
        headers,
        auth_mode,
        channel_id,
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
        pinned,
    };
    let classified = ErrorClassifier::classify_http_failure(&ctx);
    OpenAiAccountProfileProbeFailure {
        decision: classified.decision,
    }
}

fn extract_tier_from_id_token(token: &str) -> Option<String> {
    let payload = decode_jwt_payload(token)?;
    string_field(payload.get(OPENAI_AUTH_CLAIM), "chatgpt_plan_type")
        .map(str::to_string)
        .filter(|tier| !tier.is_empty())
}

fn extract_email_from_id_token(token: &str) -> Option<String> {
    let payload = decode_jwt_payload(token)?;
    string_field(Some(&payload), "email")
        .or_else(|| string_field(payload.get(OPENAI_PROFILE_CLAIM), "email"))
        .and_then(normalize_email)
}

fn preferred_account_ids(credential: &PartnerCredentialPayload, access_token: &str) -> Vec<String> {
    let mut ids = Vec::new();
    push_unique(
        &mut ids,
        credential
            .account_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty()),
    );
    push_unique(
        &mut ids,
        credential
            .id_token
            .as_deref()
            .and_then(extract_account_id_from_id_token)
            .as_deref(),
    );
    push_unique(
        &mut ids,
        extract_account_id_from_access_token(access_token).as_deref(),
    );
    ids
}

fn push_unique(values: &mut Vec<String>, value: Option<&str>) {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return;
    };
    if !values.iter().any(|existing| existing == value) {
        values.push(value.to_string());
    }
}

fn decode_jwt_payload(token: &str) -> Option<Value> {
    let payload_b64 = token.split('.').nth(1)?;
    let payload = URL_SAFE_NO_PAD.decode(payload_b64).ok()?;
    serde_json::from_slice(&payload).ok()
}

fn normalize_email(value: &str) -> Option<String> {
    let value = value.trim();
    if value.contains('@') && !value.starts_with('@') && !value.ends_with('@') {
        Some(value.to_ascii_lowercase())
    } else {
        None
    }
}

fn string_field<'a>(value: Option<&'a Value>, field: &str) -> Option<&'a str> {
    value?
        .get(field)?
        .as_str()
        .filter(|value| !value.is_empty())
}
