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
use serde_json::Value;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tonic::transport::Channel;

const CLIENT_ID_ENV: &str = "PRIMEROUTER_ANTIGRAVITY_OAUTH_CLIENT_ID";
const CLIENT_SECRET_ENV: &str = "PRIMEROUTER_ANTIGRAVITY_OAUTH_CLIENT_SECRET";

struct AntigravityUserinfoIdentity {
    account_id: String,
    email: Option<String>,
}

enum UserinfoFetch {
    Resolved(AntigravityUserinfoIdentity),
    Failed {
        status: u16,
        error: AttestedWorkerError,
    },
}

fn env_var(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn missing_config(message: String) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::OAuthRefreshRequestBuildFailed,
        "configure Antigravity OAuth client",
        message,
    )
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
            AttestedWorkerRuntimeStatus::OAuthRefreshCredentialUnavailable,
            "refresh Antigravity OAuth credential",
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
    let provider_id =
        endpoints::provider_id_for_code(provider).unwrap_or(ProviderId::Antigravity);
    let channel_kind =
        endpoints::channel_kind_for_code(channel).unwrap_or(ChannelKind::AntigravityOauth);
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
                project_id: context.and_then(|context| context.antigravity_project_id.clone()),
                session: context.map(|context| context.to_session_anchor(None, None, None)),
                ..Default::default()
            },
        },
    ) {
        Ok(resolved) => resolved,
        Err(error) => return (Err(error), None),
    };
    let mut headers = match headers_from_resolved(&resolved, None, None, None) {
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
    let from_bundle = resolved.oauth_client.as_ref();
    let Some(client_id) = from_bundle
        .map(|cfg| cfg.client_id.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| env_var(CLIENT_ID_ENV))
    else {
        return (
            Err(missing_config(format!(
                "Antigravity OAuth client_id is missing in active bundle and {CLIENT_ID_ENV}"
            ))),
            None,
        );
    };
    let Some(client_secret) = from_bundle
        .and_then(|cfg| cfg.client_secret.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| env_var(CLIENT_SECRET_ENV))
    else {
        return (
            Err(missing_config(format!(
                "Antigravity OAuth client_secret is missing in active bundle and {CLIENT_SECRET_ENV}"
            ))),
            None,
        );
    };
    let token_url = from_bundle
        .and_then(|cfg| cfg.token_url.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or(resolved.url);
    headers.insert(
        reqwest::header::CONTENT_TYPE,
        reqwest::header::HeaderValue::from_static("application/x-www-form-urlencoded"),
    );
    let body = form_urlencoded::Serializer::new(String::new())
        .append_pair("client_id", &client_id)
        .append_pair("client_secret", &client_secret)
        .append_pair("refresh_token", refresh_token)
        .append_pair("grant_type", "refresh_token")
        .finish()
        .into_bytes();
    let request = UpstreamHttpRequest::post(token_url)
        .headers(headers)
        .body(body)
        .transport_profile(transport);
    let request = partition(request);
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
        super::response::OAuthProvider::Antigravity,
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
        match fetch_userinfo(http, &pinned, operation_id, at).await? {
            UserinfoFetch::Resolved(identity) => {
                return Ok(ImportedOAuthCredential {
                    access_token: at.to_owned(),
                    refresh_token: refresh_token.map(str::to_owned),
                    id_token: None,
                    expires_in: None,
                    account_id: Some(identity.account_id),
                    email: identity.email,
                    organization_id: None,
                    rate_limit_tier: None,
                });
            }
            UserinfoFetch::Failed { status, error } => {
                if !((status == 401 || status == 403) && refresh_token.is_some()) {
                    return Err(error);
                }
            }
        }
    }
    let rt = refresh_token.ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::OAuthRefreshTokenMissing,
            "import Antigravity OAuth credential",
            "refresh token is missing",
        )
    })?;
    let tokens = match exchange(
        http,
        "",
        ProviderId::Antigravity.as_str(),
        ChannelKind::AntigravityOauth.as_str(),
        rt,
        None,
        |request| request.fingerprint_pool_partition(format!("oauth-import:{operation_id}")),
    )
    .await?
    {
        OAuthRefreshOutcome::Refreshed(tokens) => tokens,
        OAuthRefreshOutcome::Rejected(rejection) => {
            return Err(super::rejection_to_error(
                ProviderId::Antigravity.as_str(),
                rejection,
            ));
        }
    };
    let identity = match fetch_userinfo(http, &pinned, operation_id, &tokens.access_token).await? {
        UserinfoFetch::Resolved(identity) => identity,
        UserinfoFetch::Failed { error, .. } => return Err(error),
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
        account_id: Some(identity.account_id),
        email: identity.email,
        organization_id: None,
        rate_limit_tier: None,
    })
}

async fn fetch_userinfo(
    http: &UpstreamHttpClient,
    pinned: &PinnedFingerprintBundle,
    operation_id: &str,
    access_token: &str,
) -> AttestedWorkerResult<UserinfoFetch> {
    let resolved = endpoints::resolve_pinned(
        pinned,
        &ResolveEndpointInput {
            provider: ProviderId::Antigravity,
            channel: ChannelKind::AntigravityOauth,
            operation: AuxiliaryOperation::Userinfo,
            surface: None,
            platform: None,
            model: None,
            params: EndpointParams::default(),
        },
    )?;
    let headers = headers_from_resolved(&resolved, Some(access_token.trim()), None, None)?;
    let transport = compile_resolved_transport(
        &pinned.0,
        ProviderId::Antigravity,
        ChannelKind::AntigravityOauth,
        AuxiliaryOperation::Userinfo,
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
            AttestedWorkerRuntimeStatus::UpstreamResponseBodyTextDecodeFailed,
            "read Antigravity userinfo response",
            error,
        )
    })?;
    if !is_success {
        let error = failure_funnel::http_error_for_payload(
            "",
            ProviderId::Antigravity.as_str(),
            ChannelKind::AntigravityOauth.as_str(),
            PartnerCredentialAuthMode::AntigravityOAuth,
            Some(access_token),
            status,
            &body,
            &response_headers,
            Some(pinned),
        );
        return Ok(UserinfoFetch::Failed { status, error });
    }
    let userinfo: Value = serde_json::from_str(&body).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
            "decode Antigravity userinfo response",
            error,
        )
    })?;
    let account_id = userinfo
        .get("id")
        .or_else(|| userinfo.get("sub"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::PartnerAccountIdentityResolutionFailed,
                "resolve Antigravity account identity",
                "Google userinfo response is missing id",
            )
        })?;
    let email = userinfo
        .get("email")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    Ok(UserinfoFetch::Resolved(AntigravityUserinfoIdentity {
        account_id,
        email,
    }))
}
