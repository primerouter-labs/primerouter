use crate::application::config::AttestedWorkerConfig;
use crate::domain::compatibility::PinnedFingerprintBundle;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::infrastructure::http_transport::{UpstreamHttpClient, UpstreamHttpRequest};
use crate::infrastructure::provider::endpoints;
use crate::infrastructure::provider::failure_funnel;
use crate::infrastructure::provider::fingerprint::{
    compile_resolved_transport, headers_from_resolved,
};
use crate::ports::oauth_refresh::{ImportedOAuthCredential, OAuthRefreshOutcome};
use primerouter_compat_contract::{
    ChannelKind, ProviderId,
    auxiliary::{AuxiliaryOperation, EndpointParams, ResolveEndpointInput},
};
use primerouter_trust::{PartnerCredentialAuthMode, PartnerCredentialRefreshOwner};
use reqwest::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, HeaderValue};
use serde_json::Value;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tonic::transport::Channel;

struct ClaudeProfileIdentity {
    account_id: String,
    email: Option<String>,
    organization_id: Option<String>,
    rate_limit_tier: Option<String>,
}

enum ProfileFetch {
    Resolved(ClaudeProfileIdentity),
    Failed {
        status: u16,
        error: AttestedWorkerError,
    },
}

pub(super) async fn refresh(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    context: Option<&RequestFingerprintContext>,
    emit_refresh_event: bool,
) -> AttestedWorkerResult<OAuthRefreshOutcome> {
    let context = context.ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ClaudeFingerprintContextInvalid,
            "refresh Claude OAuth credential",
            "the bound account fingerprint context is required",
        )
    })?;
    let refresh_token = super::response::require_refresh_token(credential)?;
    let started = Instant::now();
    let (result, http_status) = exchange_with_status(
        http,
        &credential.channel_id,
        &credential.llm_provider_code,
        &credential.channel_code,
        refresh_token,
        Some(context),
        |request| request.fingerprint_pool_partition_for_credential(credential),
    )
    .await;
    if emit_refresh_event
        && credential.refresh_owner() != PartnerCredentialRefreshOwner::OfficialClient
    {
        let duration_ms = started.elapsed().as_millis() as u64;
        let (ok, credential_invalidated, telemetry_credential) = match &result {
            Ok(OAuthRefreshOutcome::Refreshed(tokens)) => {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                (
                    true,
                    false,
                    credential.with_refreshed_access_token(
                        tokens.access_token.clone(),
                        now.saturating_add(tokens.expires_in_seconds.max(1)),
                    ),
                )
            }
            Ok(OAuthRefreshOutcome::Rejected(rejection)) => (
                false,
                crate::application::oauth_refresh::is_credential_invalidating_rejection(
                    rejection.failure_status,
                ),
                credential.clone(),
            ),
            Err(_) => (false, false, credential.clone()),
        };
        crate::infrastructure::compat_session::on_oauth_token_refreshed(
            worker_config,
            relay_channel,
            &telemetry_credential,
            Some(context),
            duration_ms,
            ok,
            http_status,
            credential_invalidated,
        );
    }
    result
}

pub(super) async fn exchange(
    http: &UpstreamHttpClient,
    channel_id: &str,
    provider: &str,
    channel: &str,
    refresh_token: &str,
    context: Option<&RequestFingerprintContext>,
    partition: impl FnOnce(UpstreamHttpRequest) -> UpstreamHttpRequest + Send,
) -> AttestedWorkerResult<OAuthRefreshOutcome> {
    exchange_with_status(
        http,
        channel_id,
        provider,
        channel,
        refresh_token,
        context,
        partition,
    )
    .await
    .0
}

async fn exchange_with_status(
    http: &UpstreamHttpClient,
    channel_id: &str,
    provider: &str,
    channel: &str,
    refresh_token: &str,
    context: Option<&RequestFingerprintContext>,
    partition: impl FnOnce(UpstreamHttpRequest) -> UpstreamHttpRequest + Send,
) -> (AttestedWorkerResult<OAuthRefreshOutcome>, Option<u16>) {
    let pinned = match context {
        Some(context) => match context.pinned_compatibility() {
            Ok(pinned) => pinned,
            Err(error) => return (Err(error), None),
        },
        None => match PinnedFingerprintBundle::current() {
            Ok(pinned) => pinned,
            Err(error) => return (Err(error), None),
        },
    };
    let provider_id = endpoints::provider_id_for_code(provider).unwrap_or(ProviderId::Anthropic);
    let channel_kind =
        endpoints::channel_kind_for_code(channel).unwrap_or(ChannelKind::ClaudeOauth);
    let surface = context.map(RequestFingerprintContext::client_surface);
    let platform = context.and_then(|context| context.platform);
    let resolved = match endpoints::resolve_pinned(
        &pinned,
        &ResolveEndpointInput {
            provider: provider_id,
            channel: channel_kind,
            operation: AuxiliaryOperation::OAuthRefresh,
            surface,
            platform,
            model: None,
            params: EndpointParams {
                session: context.map(|context| context.to_session_anchor(None, None, None)),
                ..Default::default()
            },
        },
    ) {
        Ok(resolved) => resolved,
        Err(error) => return (Err(error), None),
    };
    let headers = match headers_from_resolved(&resolved, None, None, None) {
        Ok(headers) => headers,
        Err(error) => return (Err(error), None),
    };
    let transport = match compile_resolved_transport(
        &pinned.0,
        provider_id,
        channel_kind,
        AuxiliaryOperation::OAuthRefresh,
        None,
        platform,
        surface,
        &resolved,
    ) {
        Ok(transport) => transport,
        Err(error) => return (Err(error), None),
    };
    let Some(client_config) = resolved.oauth_client else {
        return (
            Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::OAuthRefreshRequestBuildFailed,
                "configure Claude OAuth client",
                "Claude OAuth client configuration is missing in active bundle",
            )),
            None,
        );
    };
    let token_url = client_config
        .token_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or(resolved.url);
    let mut body = serde_json::Map::new();
    body.insert("grant_type".into(), Value::String("refresh_token".into()));
    body.insert(
        "refresh_token".into(),
        Value::String(refresh_token.to_owned()),
    );
    body.insert("client_id".into(), Value::String(client_config.client_id));
    if let Some(scope) = client_config
        .scope
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        body.insert("scope".into(), Value::String(scope.to_owned()));
    }
    let request = match UpstreamHttpRequest::post(token_url)
        .headers(headers)
        .json(&Value::Object(body))
    {
        Ok(request) => partition(request.transport_profile(transport)),
        Err(error) => return (Err(error), None),
    };
    let response = match http.send(request).await {
        Ok(response) => response,
        Err(error) => {
            let status = error.upstream_status_code();
            return (Err(error), status);
        }
    };
    let status = response.status();
    let decoded = super::refresh_response(
        response,
        super::response::OAuthProvider::Claude,
        channel_id,
        provider,
        channel,
        Some(refresh_token),
        Some(&pinned),
    )
    .await;
    (decoded, Some(status))
}

pub(super) async fn import_credential(
    http: &UpstreamHttpClient,
    operation_id: &str,
    access_token: Option<&str>,
    refresh_token: Option<&str>,
) -> AttestedWorkerResult<ImportedOAuthCredential> {
    let pinned = PinnedFingerprintBundle::current()?;
    if let Some(at) = access_token {
        match fetch_oauth_profile(http, &pinned, operation_id, at).await? {
            ProfileFetch::Resolved(profile) => {
                return Ok(ImportedOAuthCredential {
                    access_token: at.to_owned(),
                    refresh_token: refresh_token.map(str::to_owned),
                    id_token: None,
                    expires_in: None,
                    account_id: Some(profile.account_id),
                    email: profile.email,
                    organization_id: profile.organization_id,
                    rate_limit_tier: profile.rate_limit_tier,
                });
            }
            ProfileFetch::Failed { status, error } => {
                if !((status == 401 || status == 403) && refresh_token.is_some()) {
                    return Err(error);
                }
            }
        }
    }
    let rt = refresh_token.ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::OAuthRefreshTokenMissing,
            "import Claude OAuth credential",
            "refresh token is missing",
        )
    })?;
    let tokens = match exchange(
        http,
        "",
        ProviderId::Anthropic.as_str(),
        ChannelKind::ClaudeOauth.as_str(),
        rt,
        None,
        |request| request.fingerprint_pool_partition(format!("oauth-import:{operation_id}")),
    )
    .await?
    {
        OAuthRefreshOutcome::Refreshed(tokens) => tokens,
        OAuthRefreshOutcome::Rejected(rejection) => {
            return Err(super::rejection_to_error(
                ProviderId::Anthropic.as_str(),
                rejection,
            ));
        }
    };
    let profile =
        match fetch_oauth_profile(http, &pinned, operation_id, &tokens.access_token).await? {
            ProfileFetch::Resolved(profile) => profile,
            ProfileFetch::Failed { error, .. } => return Err(error),
        };
    let resolved_refresh = tokens
        .refresh_token
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| rt.to_owned());
    Ok(ImportedOAuthCredential {
        access_token: tokens.access_token,
        refresh_token: Some(resolved_refresh),
        id_token: tokens.id_token,
        expires_in: Some(tokens.expires_in_seconds),
        account_id: Some(profile.account_id),
        email: profile.email,
        organization_id: profile.organization_id,
        rate_limit_tier: profile.rate_limit_tier,
    })
}

async fn fetch_oauth_profile(
    http: &UpstreamHttpClient,
    pinned: &PinnedFingerprintBundle,
    operation_id: &str,
    access_token: &str,
) -> AttestedWorkerResult<ProfileFetch> {
    let resolved = endpoints::resolve_pinned(
        pinned,
        &ResolveEndpointInput {
            provider: ProviderId::Anthropic,
            channel: ChannelKind::ClaudeOauth,
            operation: AuxiliaryOperation::OAuthProfile,
            surface: None,
            platform: None,
            model: None,
            params: EndpointParams::default(),
        },
    )?;
    let authorization =
        HeaderValue::from_str(&format!("Bearer {}", access_token.trim())).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::ClaudeOAuthProfileAuthorizationHeaderInvalid,
                "build Claude OAuth profile authorization header",
                error,
            )
        })?;
    let mut headers = headers_from_resolved(&resolved, Some(access_token.trim()), None, None)?;
    headers.insert(AUTHORIZATION, authorization);
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    let transport = compile_resolved_transport(
        &pinned.0,
        ProviderId::Anthropic,
        ChannelKind::ClaudeOauth,
        AuxiliaryOperation::OAuthProfile,
        None,
        None,
        None,
        &resolved,
    )?;
    let request = UpstreamHttpRequest::get(resolved.url)
        .headers(headers)
        .transport_profile(transport)
        .fingerprint_pool_partition(format!("oauth-import:{operation_id}"));
    let response = http.send(request).await?;
    let status = response.status();
    let is_success = response.is_success();
    let response_headers = response.headers().clone();
    let body = response.text().map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::ClaudeOAuthProfileResponseReadFailed,
            "read Claude OAuth profile response",
            error,
        )
    })?;
    if !is_success {
        let error = failure_funnel::http_error_for_payload(
            "",
            ProviderId::Anthropic.as_str(),
            ChannelKind::ClaudeOauth.as_str(),
            PartnerCredentialAuthMode::ClaudeOAuth,
            Some(access_token),
            status,
            &body,
            &response_headers,
            Some(pinned),
        );
        return Ok(ProfileFetch::Failed { status, error });
    }
    let value: Value = serde_json::from_str(&body).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::ClaudeOAuthProfileResponseJsonInvalid,
            "decode Claude OAuth profile response",
            error,
        )
    })?;
    let account_id = value
        .pointer("/account/uuid")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::PartnerAccountIdentityResolutionFailed,
                "resolve Claude account identity",
                "Claude OAuth profile response is missing /account/uuid",
            )
        })?;
    let email = [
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
    .map(str::to_owned);
    let organization_id = value
        .pointer("/organization/uuid")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let rate_limit_tier = value
        .pointer("/organization/rate_limit_tier")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    Ok(ProfileFetch::Resolved(ClaudeProfileIdentity {
        account_id,
        email,
        organization_id,
        rate_limit_tier,
    }))
}
