use axum::body::Body;
use axum::extract::{Extension, Path, Query, Request, State};
use axum::http::header::{CONTENT_TYPE, HOST, ORIGIN, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::task;
use tokio_stream::wrappers::{BroadcastStream, WatchStream};

use crate::application::events::{
    PartnerLlmAccountEventView, recent_partner_llm_account_events,
    subscribe_account_command_events, subscribe_partner_llm_account_events,
};
use crate::application::status::PartnerWebStatus;
use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError};
use crate::domain::oauth::{
    AntigravityCredentialImportRequest, ClaudeCredentialImportRequest,
    LlmProviderOAuthAuthUrlRequest, LlmProviderOAuthAuthUrlView,
    LlmProviderOAuthExchangeCodeRequest, OpenAiCodexCredentialImportRequest,
};
use crate::domain::oauth_account::{AccountDataFile, AccountExportRequest, OAuthAccountView};
use crate::domain::partner_llm_account::{
    PartnerLlmAccountBatchDeleteRequest, PartnerLlmAccountBatchProvisionRequest,
    PartnerLlmAccountBatchSelectionRequest, PartnerLlmAccountBatchUpdateRequest,
    PartnerLlmAccountConfigurationUpdate, PartnerLlmAccountConnectionTestRequest,
    PartnerLlmAccountErrorEventQuery, PartnerLlmAccountPrivateSpacesUpdate,
    PartnerLlmAccountSettingsUpdate,
};
use crate::domain::proxy::{
    ConfigureAccountEgressRequest, PartnerProxyAccountView, PartnerProxyBatchImportRequest,
    PartnerProxyBatchImportResult, PartnerProxyBatchProbeRequest, PartnerProxyBatchProbeResult,
    PartnerProxyBatchUpdateRequest, PartnerProxyBatchUpdateResult, PartnerProxyDataFile,
    PartnerProxyImportResult, PartnerProxyListQuery, PartnerProxyPage, PartnerProxyProbeResult,
    PartnerProxyQualityReport, PartnerProxyUrlView, PartnerProxyView, SavePartnerProxyRequest,
    UpdatePartnerProxyStatusRequest,
};
use crate::domain::tee_trust::{
    PartnerTrustReleaseHistoryPage, PartnerTrustReleaseHistoryQuery, TeeTrustStatus,
};

use super::assets::static_assets;
use super::context::{
    PartnerRequestContext, PartnerWebState, require_partner_session, session_cookie,
    session_token_hash, unix_now,
};
use super::error::PartnerWebResult;
use super::response::{ApiError, ApiResult, ok};
use super::{account_service, auth_service, session_service};

pub fn router(state: PartnerWebState) -> Router {
    let protected = Router::new()
        .route("/api/account-commands/:command_id", get(account_command))
        .route(
            "/api/session",
            get(current_partner_session).delete(logout_partner_session),
        )
        .route("/api/instance-access/stream", get(instance_access_stream))
        .route(
            "/api/instance-access/recheck",
            post(recheck_instance_access),
        )
        .route(
            "/api/client-content/announcements",
            get(client_announcements),
        )
        .route("/api/local-data", delete(clear_local_partner_data))
        .route(
            "/api/network-health",
            get(network_health).post(recheck_network_health),
        )
        .route("/api/tee/trust", get(tee_trust_status))
        .route("/api/tee/trust/history", get(tee_trust_release_history))
        .route("/api/tee/trust/policy", post(save_tee_trust_policy))
        .route(
            "/api/partner-llm-account-events/stream",
            get(partner_llm_account_event_stream),
        )
        .route(
            "/api/partner-llm-account-events",
            get(partner_llm_account_events),
        )
        .route("/api/upload-workers", get(upload_workers))
        .route("/api/upload-availability", get(upload_availability))
        .route(
            "/api/proxies",
            get(partner_proxies).post(save_partner_proxy),
        )
        .route("/api/proxies/page", get(partner_proxy_page))
        .route(
            "/api/proxies/batch/import",
            post(batch_import_partner_proxies),
        )
        .route(
            "/api/proxies/batch/update",
            post(batch_update_partner_proxies),
        )
        .route(
            "/api/proxies/batch/probe",
            post(batch_probe_partner_proxies),
        )
        .route("/api/proxies/data/export", get(export_partner_proxies))
        .route("/api/proxies/data/import", post(import_partner_proxies))
        .route("/api/proxies/:proxy_id", delete(delete_partner_proxy))
        .route("/api/proxies/:proxy_id/urls", get(partner_proxy_urls))
        .route(
            "/api/proxies/:proxy_id/status",
            post(set_partner_proxy_status),
        )
        .route("/api/proxies/:proxy_id/probe", post(probe_partner_proxy))
        .route(
            "/api/proxies/:proxy_id/quality",
            post(check_partner_proxy_quality),
        )
        .route(
            "/api/proxies/:proxy_id/accounts",
            get(partner_proxy_accounts),
        )
        .route(
            "/api/partner-llm-accounts/:account_key/egress",
            post(configure_partner_account_egress),
        )
        .route(
            "/api/account-command-events/stream",
            get(account_command_event_stream),
        )
        .route(
            "/api/oauth/openai/generate-auth-url",
            post(generate_openai_codex_auth_url),
        )
        .route(
            "/api/oauth/openai/exchange-code",
            post(exchange_openai_codex_code),
        )
        .route(
            "/api/oauth/openai/import-credential",
            post(import_openai_codex_credential),
        )
        .route(
            "/api/oauth/claude/generate-auth-url",
            post(generate_claude_code_auth_url),
        )
        .route(
            "/api/oauth/claude/generate-setup-token-url",
            post(generate_claude_setup_token_auth_url),
        )
        .route(
            "/api/oauth/claude/exchange-code",
            post(exchange_claude_code),
        )
        .route(
            "/api/oauth/claude/import-credential",
            post(import_claude_credential),
        )
        .route(
            "/api/oauth/antigravity/sessions/:session_id",
            get(antigravity_session_status),
        )
        .route(
            "/api/oauth/antigravity/generate-auth-url",
            post(generate_antigravity_native_auth_url),
        )
        .route(
            "/api/oauth/antigravity/exchange-code",
            post(exchange_antigravity_native_code),
        )
        .route(
            "/api/oauth/antigravity/import-credential",
            post(import_antigravity_credential),
        )
        .route(
            "/api/oauth/kiro/start-device-auth",
            post(start_kiro_device_auth),
        )
        .route(
            "/api/oauth/kiro/poll-device-auth",
            post(poll_kiro_device_auth),
        )
        .route(
            "/api/oauth/kiro/import-credential",
            post(import_kiro_credential),
        )
        .route(
            "/api/partner-llm-account-lifecycle",
            get(partner_llm_account_lifecycle),
        )
        .route(
            "/api/partner-llm-account-lifecycle/:credential_registration_id",
            get(partner_llm_account_lifecycle_row),
        )
        .route(
            "/api/llm-provider-channels/tree",
            get(llm_provider_channel_tree),
        )
        .route("/api/partner-private-spaces", get(partner_private_spaces))
        .route(
            "/api/partner-llm-accounts/batch/update",
            post(batch_update_partner_llm_accounts),
        )
        .route(
            "/api/partner-llm-accounts/batch/recheck",
            post(batch_recheck_partner_llm_accounts),
        )
        .route(
            "/api/partner-llm-accounts/batch/provision",
            post(batch_provision_partner_llm_accounts),
        )
        .route(
            "/api/partner-llm-accounts/batch/delete",
            post(batch_delete_partner_llm_accounts),
        )
        .route(
            "/api/partner-llm-accounts/:account_id/routing",
            post(update_remote_partner_llm_account_routing),
        )
        .route(
            "/api/partner-llm-accounts/:account_id/private-spaces",
            post(update_remote_partner_llm_account_private_spaces),
        )
        .route(
            "/api/partner-llm-accounts/:account_id/settings",
            post(update_remote_partner_llm_account_settings),
        )
        .route(
            "/api/partner-llm-accounts/:account_id/recheck",
            post(recheck_remote_partner_llm_account),
        )
        .route(
            "/api/partner-llm-accounts/:account_id/connection-test/options",
            get(partner_llm_account_connection_test_options),
        )
        .route(
            "/api/partner-llm-accounts/:account_id/connection-test",
            post(test_partner_llm_account_connection),
        )
        .route(
            "/api/partner-llm-accounts/:account_id/usage/refresh",
            post(refresh_remote_partner_llm_account_usage),
        )
        .route(
            "/api/partner-llm-accounts/:account_id/benefits",
            get(account_benefits),
        )
        .route(
            "/api/partner-llm-accounts/:account_id/benefits/resets/:operation_id",
            get(account_reset_result),
        )
        .route(
            "/api/partner-llm-accounts/:account_id/benefits/reset",
            post(reset_account_benefits),
        )
        .route(
            "/api/partner-credentials/provisions/:provision_id/evidence",
            get(credential_provision_evidence),
        )
        .route(
            "/api/partner-llm-accounts/:account_id/errors",
            get(partner_llm_account_errors),
        )
        .route(
            "/api/partner-llm-account-errors",
            get(partner_llm_account_error_history),
        )
        .route(
            "/api/partner-llm-accounts/:account_key/token/refresh",
            post(refresh_partner_llm_account_token),
        )
        .route("/api/partner-llm-accounts", post(save_partner_llm_account))
        .route(
            "/api/partner-llm-accounts/data/export",
            post(export_accounts),
        )
        .route(
            "/api/local-logins",
            get(super::local_login::discover).post(super::local_login::connect),
        )
        .route(
            "/api/local-logins/inspect",
            post(super::local_login::inspect),
        )
        .route(
            "/api/local-logins/disconnect",
            post(super::local_login::disconnect),
        )
        .route("/api/local-logins/renew", post(super::local_login::renew))
        .route(
            "/api/partner-llm-accounts/:account_key",
            delete(delete_partner_llm_account),
        )
        .route(
            "/api/partner-llm-account-registrations/:registration_id",
            delete(delete_remote_partner_llm_account),
        )
        .route(
            "/api/partner-llm-account-registrations/:registration_id/unload",
            post(unload_worker_credential),
        )
        .route(
            "/api/partner-llm-accounts/:account_key/provision",
            post(provision_saved_partner_llm_account),
        )
        .route("/api/org/custom-channels", get(list_org_custom_channels))
        .route(
            "/api/partner-byok-accounts",
            get(list_partner_byok_accounts),
        )
        .route(
            "/api/partner-byok-accounts/provision",
            post(provision_partner_byok_account),
        )
        .route(
            "/api/partner-byok-accounts/:account_id/connection-test",
            post(test_partner_byok_account_connection),
        )
        .route(
            "/api/partner-byok-accounts/:account_id/refresh-models",
            post(refresh_partner_byok_account_models),
        )
        .route(
            "/api/partner-byok-accounts/:account_id/enable",
            post(enable_partner_byok_account),
        )
        .route(
            "/api/partner-byok-accounts/:account_id/disable",
            post(disable_partner_byok_account),
        )
        .route(
            "/api/partner-byok-accounts/:account_id",
            delete(delete_partner_byok_account),
        )
        .route(
            "/api/partner-byok-accounts/:account_id/errors",
            get(partner_byok_account_errors),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_partner_session,
        ));
    Router::new()
        .route("/health", get(health))
        .route("/api/status", get(status))
        .route("/api/client-content", get(client_content))
        .route("/api/session", post(login_partner_session))
        .route("/api/update", get(update_status))
        .route("/api/update/check", post(check_update))
        .route("/api/update/routing-policy", post(check_routing_policy))
        .route("/api/update/install", post(install_update))
        .route("/api/update/preferences", post(save_update_preferences))
        .merge(protected)
        .fallback(static_assets)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            guard_partner_api_requests,
        ))
        .with_state(state)
}

async fn guard_partner_api_requests(
    State(state): State<PartnerWebState>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let require_loopback_host = state.desktop_capability.is_some()
        || state.update_manager.snapshot().build.distribution_kind
            != primerouter_update::DistributionKind::DockerCompose;
    let host_header = request
        .headers()
        .get(HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::trim);
    if require_loopback_host && !host_header.is_some_and(is_loopback_host_header) {
        return forbidden_response();
    }
    if request.uri().path().starts_with("/api/")
        && matches!(
            *request.method(),
            Method::POST | Method::PUT | Method::PATCH | Method::DELETE
        )
    {
        if let Some(sec_fetch_site) = request.headers().get("sec-fetch-site") {
            let valid = sec_fetch_site.to_str().ok().is_some_and(|value| {
                let normalized = value.trim();
                normalized.eq_ignore_ascii_case("same-origin")
                    || normalized.eq_ignore_ascii_case("none")
            });
            if !valid {
                return forbidden_response();
            }
        }
        if let Some(origin) = request.headers().get(ORIGIN) {
            let valid = origin.to_str().ok().is_some_and(|origin| {
                host_header.is_some_and(|host| {
                    origin_matches_host(
                        origin,
                        host,
                        forwarded_https(request.headers()),
                        require_loopback_host,
                    )
                })
            });
            if !valid {
                return forbidden_response();
            }
        }
        if matches!(*request.method(), Method::POST | Method::PUT | Method::PATCH)
            && !has_json_content_type(request.headers())
        {
            return (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                Json(serde_json::json!({
                    "success": false,
                    "error": "Content-Type: application/json is required",
                })),
            )
                .into_response();
        }
    }
    next.run(request).await
}

fn forbidden_response() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!({
            "success": false,
            "error": "forbidden",
        })),
    )
        .into_response()
}

fn has_json_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            let media_type = value.split(';').next().unwrap_or_default().trim();
            media_type.eq_ignore_ascii_case("application/json")
                || media_type
                    .to_ascii_lowercase()
                    .ends_with("+json")
        })
}

fn parse_host_and_port(raw: &str) -> Option<(&str, Option<u16>)> {
    let value = raw.trim();
    if value.is_empty()
        || value.bytes().any(|byte| {
            byte.is_ascii_whitespace()
                || byte.is_ascii_control()
                || matches!(byte, b'/' | b'\\' | b'@' | b'?' | b'#')
        })
    {
        return None;
    }
    if let Some(rest) = value.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = &rest[..end];
        if host.is_empty() {
            return None;
        }
        let remainder = &rest[end + 1..];
        if remainder.is_empty() {
            return Some((host, None));
        }
        let port = remainder.strip_prefix(':')?.parse::<u16>().ok()?;
        if port == 0 {
            return None;
        }
        return Some((host, Some(port)));
    }
    if let Some((host, port_raw)) = value.split_once(':') {
        if host.is_empty() || port_raw.contains(':') {
            return None;
        }
        let port = port_raw.parse::<u16>().ok()?;
        if port == 0 {
            return None;
        }
        return Some((host, Some(port)));
    }
    Some((value, None))
}

fn is_loopback_host_header(raw: &str) -> bool {
    let Some((host, _)) = parse_host_and_port(raw) else {
        return false;
    };
    let normalized = host.trim_end_matches('.');
    normalized.eq_ignore_ascii_case("localhost")
        || normalized
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn origin_matches_host(
    origin: &str,
    host_header: &str,
    https: bool,
    require_http_when_unforwarded: bool,
) -> bool {
    let Some((scheme, authority)) = origin.trim().split_once("://") else {
        return false;
    };
    let default_port = if scheme.eq_ignore_ascii_case("https") {
        if !https && require_http_when_unforwarded {
            return false;
        }
        443
    } else if scheme.eq_ignore_ascii_case("http") {
        if https {
            return false;
        }
        80
    } else {
        return false;
    };
    let Some((origin_host, origin_port)) = parse_host_and_port(authority) else {
        return false;
    };
    let Some((req_host, req_port)) = parse_host_and_port(host_header) else {
        return false;
    };
    origin_host
        .trim_end_matches('.')
        .eq_ignore_ascii_case(req_host.trim_end_matches('.'))
        && origin_port.unwrap_or(default_port) == req_port.unwrap_or(default_port)
}

async fn resolve_partner_session_cookie(
    state: &PartnerWebState,
    headers: &HeaderMap,
) -> Result<crate::domain::partner_context::PartnerClientContext, ApiError> {
    let token = session_cookie(headers).ok_or_else(|| {
        ApiError::new(
            PartnerClientApiStatus::PartnerWebSessionMissing,
            "Partner Client login is required",
        )
    })?;
    state
        .session_use_cases
        .resolve(&session_token_hash(&token), unix_now())
        .await
        .map_err(|error| ApiError::from(super::error::PartnerWebError::from(error)))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct HealthView {
    service: &'static str,
    status: &'static str,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountRoutingUpdateRequest {
    routing_enabled: Option<bool>,
    public_route_enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountSettingsUpdateRequest {
    account_purpose: Option<String>,
    target_worker_name: Option<String>,
    account_display_name: String,
    routing_enabled: bool,
    public_route_enabled: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountPrivateSpacesUpdateRequest {
    private_space_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PartnerSessionLoginRequest {
    #[serde(default)]
    partner_api_key: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrgCustomChannelsQuery {
    #[serde(default)]
    org_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountErrorEventQueryRequest {
    page_no: Option<u64>,
    page_size: Option<u64>,
    account_id: Option<String>,
    operation_type: Option<String>,
    error_code: Option<String>,
    recovered: Option<bool>,
}

async fn health() -> ApiResult<HealthView> {
    Ok(ok(HealthView {
        service: "primerouter-partner-web",
        status: "ok",
    }))
}

async fn update_status(
    State(state): State<PartnerWebState>,
) -> ApiResult<primerouter_update::UpdateSnapshot> {
    blocking(move || Ok(state.update_manager.snapshot())).await
}

async fn check_update(
    State(state): State<PartnerWebState>,
) -> ApiResult<primerouter_update::UpdateSnapshot> {
    blocking(move || match state.update_manager.check() {
        Ok(snapshot) => Ok(snapshot),
        Err(primerouter_update::UpdateError::Busy(_)) => Ok(state.update_manager.snapshot()),
        Err(error) => Err(PartnerClientError::new(
            PartnerClientApiStatus::UpdateCheckFailed,
            error.to_string(),
        )
        .with_source(error)
        .into()),
    })
    .await
}

async fn check_routing_policy(
    State(state): State<PartnerWebState>,
    headers: HeaderMap,
) -> ApiResult<bool> {
    let _context = resolve_partner_session_cookie(&state, &headers).await?;
    blocking(move || {
        state
            .update_manager
            .routing_policy_requires_update()
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::UpdateCheckFailed,
                    error.to_string(),
                )
                .with_source(error)
                .into()
            })
    })
    .await
}

async fn install_update(
    State(state): State<PartnerWebState>,
    headers: HeaderMap,
) -> ApiResult<primerouter_update::UpdateSnapshot> {
    let context = resolve_partner_session_cookie(&state, &headers).await?;
    blocking(move || {
        let snapshot = state
            .update_manager
            .install_with_partner_api_key(&context.partner_api_key)
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::UpdateInstallFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?;
        if let Some(on_update_installed) = state.on_update_installed.as_ref() {
            on_update_installed(&snapshot);
        }
        Ok(snapshot)
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdatePreferencesRequest {
    auto_update_enabled: bool,
}

async fn save_update_preferences(
    State(state): State<PartnerWebState>,
    headers: HeaderMap,
    Json(request): Json<UpdatePreferencesRequest>,
) -> ApiResult<primerouter_update::UpdateSnapshot> {
    let _context = resolve_partner_session_cookie(&state, &headers).await?;
    blocking(move || {
        state
            .update_manager
            .set_auto_update_enabled(request.auto_update_enabled)
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::UpdateInstallFailed,
                    error.to_string(),
                )
                .with_source(error)
                .into()
            })
    })
    .await
}

async fn tee_trust_status(
    Extension(context): Extension<PartnerRequestContext>,
) -> ApiResult<TeeTrustStatus> {
    blocking(move || Ok(context.tee_trust_use_cases.status(&context.config)?)).await
}

async fn tee_trust_release_history(
    Extension(context): Extension<PartnerRequestContext>,
    Query(query): Query<PartnerTrustReleaseHistoryQuery>,
) -> ApiResult<PartnerTrustReleaseHistoryPage> {
    blocking(move || {
        Ok(context
            .tee_trust_use_cases
            .release_history_page(&context.config, &query)?)
    })
    .await
}

async fn save_tee_trust_policy(
    Extension(context): Extension<PartnerRequestContext>,
    Json(policy): Json<crate::domain::tee_trust::PartnerTrustPolicyUpdateRequest>,
) -> ApiResult<TeeTrustStatus> {
    blocking(move || {
        Ok(context
            .tee_trust_use_cases
            .save_policy(&context.config, policy, unix_now())?)
    })
    .await
}

async fn partner_proxies(
    Extension(context): Extension<PartnerRequestContext>,
) -> ApiResult<Vec<PartnerProxyView>> {
    blocking(move || account_service::partner_proxies(&context.account_use_cases, &context.config))
        .await
}

async fn export_partner_proxies(
    Extension(context): Extension<PartnerRequestContext>,
) -> ApiResult<PartnerProxyDataFile> {
    blocking(move || {
        account_service::export_partner_proxies(&context.account_use_cases, &context.config)
    })
    .await
}

async fn import_partner_proxies(
    Extension(context): Extension<PartnerRequestContext>,
    Json(data): Json<PartnerProxyDataFile>,
) -> ApiResult<PartnerProxyImportResult> {
    blocking(move || {
        account_service::import_partner_proxies(&context.account_use_cases, &context.config, data)
    })
    .await
}

async fn partner_proxy_page(
    Extension(context): Extension<PartnerRequestContext>,
    Query(query): Query<PartnerProxyListQuery>,
) -> ApiResult<PartnerProxyPage> {
    blocking(move || {
        account_service::partner_proxy_page(&context.account_use_cases, &context.config, query)
    })
    .await
}

async fn batch_import_partner_proxies(
    Extension(context): Extension<PartnerRequestContext>,
    Json(mut request): Json<PartnerProxyBatchImportRequest>,
) -> ApiResult<PartnerProxyBatchImportResult> {
    let auto_probe = request.auto_probe;
    request.auto_probe = false;
    let use_cases = context.account_use_cases.clone();
    let config = context.config.clone();
    let result = task::spawn_blocking(move || {
        account_service::batch_import_partner_proxies(&use_cases, &config, request)
    })
    .await
    .map_err(ApiError::task_join_failed)?
    .map_err(ApiError::from)?;
    if auto_probe {
        let proxy_ids = result
            .items
            .iter()
            .filter(|item| {
                matches!(
                    item.status,
                    crate::domain::proxy::PartnerProxyBatchImportStatus::Added
                        | crate::domain::proxy::PartnerProxyBatchImportStatus::Updated
                )
            })
            .filter_map(|item| item.proxy_id.clone())
            .collect::<Vec<_>>();
        if !proxy_ids.is_empty() {
            task::spawn_blocking(move || {
                let _ = account_service::batch_probe_partner_proxies(
                    &context.account_use_cases,
                    &context.config,
                    PartnerProxyBatchProbeRequest {
                        proxy_ids,
                        quality: false,
                    },
                );
            });
        }
    }
    Ok(ok(result))
}

async fn batch_update_partner_proxies(
    Extension(context): Extension<PartnerRequestContext>,
    Json(request): Json<PartnerProxyBatchUpdateRequest>,
) -> ApiResult<PartnerProxyBatchUpdateResult> {
    blocking(move || {
        account_service::batch_update_partner_proxies(
            &context.account_use_cases,
            &context.config,
            request,
        )
    })
    .await
}

async fn batch_probe_partner_proxies(
    Extension(context): Extension<PartnerRequestContext>,
    Json(request): Json<PartnerProxyBatchProbeRequest>,
) -> ApiResult<PartnerProxyBatchProbeResult> {
    blocking(move || {
        account_service::batch_probe_partner_proxies(
            &context.account_use_cases,
            &context.config,
            request,
        )
    })
    .await
}

async fn partner_proxy_urls(
    Extension(context): Extension<PartnerRequestContext>,
    Path(proxy_id): Path<String>,
) -> ApiResult<PartnerProxyUrlView> {
    blocking(move || {
        account_service::partner_proxy_urls(&context.account_use_cases, &context.config, proxy_id)
    })
    .await
}

async fn save_partner_proxy(
    Extension(context): Extension<PartnerRequestContext>,
    Json(request): Json<SavePartnerProxyRequest>,
) -> ApiResult<PartnerProxyView> {
    let use_cases = context.account_use_cases.clone();
    let config = context.config.clone();
    let view = task::spawn_blocking(move || {
        account_service::save_partner_proxy(&use_cases, &config, request)
    })
    .await
    .map_err(ApiError::task_join_failed)?
    .map_err(ApiError::from)?;
    let proxy_id = view.proxy_id.clone();
    task::spawn_blocking(move || {
        let _ = account_service::probe_partner_proxy(
            &context.account_use_cases,
            &context.config,
            proxy_id,
        );
    });
    Ok(ok(view))
}

async fn delete_partner_proxy(
    Extension(context): Extension<PartnerRequestContext>,
    Path(proxy_id): Path<String>,
) -> ApiResult<()> {
    blocking(move || {
        account_service::delete_partner_proxy(&context.account_use_cases, &context.config, proxy_id)
    })
    .await
}

async fn set_partner_proxy_status(
    Extension(context): Extension<PartnerRequestContext>,
    Path(proxy_id): Path<String>,
    Json(request): Json<UpdatePartnerProxyStatusRequest>,
) -> ApiResult<PartnerProxyView> {
    blocking(move || {
        account_service::set_partner_proxy_enabled(
            &context.account_use_cases,
            &context.config,
            proxy_id,
            request.enabled,
        )
    })
    .await
}

async fn probe_partner_proxy(
    Extension(context): Extension<PartnerRequestContext>,
    Path(proxy_id): Path<String>,
) -> ApiResult<PartnerProxyProbeResult> {
    blocking(move || {
        account_service::probe_partner_proxy(&context.account_use_cases, &context.config, proxy_id)
    })
    .await
}

async fn partner_proxy_accounts(
    Extension(context): Extension<PartnerRequestContext>,
    Path(proxy_id): Path<String>,
) -> ApiResult<Vec<PartnerProxyAccountView>> {
    blocking(move || {
        account_service::partner_proxy_accounts(
            &context.account_use_cases,
            &context.config,
            proxy_id,
        )
    })
    .await
}

async fn check_partner_proxy_quality(
    Extension(context): Extension<PartnerRequestContext>,
    Path(proxy_id): Path<String>,
) -> ApiResult<PartnerProxyQualityReport> {
    blocking(move || {
        account_service::check_partner_proxy_quality(
            &context.account_use_cases,
            &context.config,
            proxy_id,
        )
    })
    .await
}

async fn configure_partner_account_egress(
    Extension(context): Extension<PartnerRequestContext>,
    Path(account_key): Path<String>,
    Json(request): Json<ConfigureAccountEgressRequest>,
) -> ApiResult<serde_json::Value> {
    blocking(move || {
        account_service::configure_partner_account_egress(
            &context.account_use_cases,
            &context.config,
            account_key,
            request.egress_source,
            request.proxy_id,
        )
    })
    .await
}

async fn status(
    State(state): State<PartnerWebState>,
    headers: HeaderMap,
) -> ApiResult<PartnerWebStatus> {
    let mut status = state.status.clone();
    if let Some(token) = session_cookie(&headers) {
        match state
            .session_use_cases
            .resolve(&session_token_hash(&token), unix_now())
            .await
        {
            Ok(config) => {
                status.authenticated = true;
                status.user_id = config.user_id;
            }
            Err(error)
                if error.status() == PartnerClientApiStatus::PartnerWebSessionExpired => {}
            Err(error) => return Err(super::error::PartnerWebError::from(error).into()),
        }
    }
    Ok(ok(status))
}

async fn login_partner_session(
    State(state): State<PartnerWebState>,
    headers: HeaderMap,
    Json(request): Json<PartnerSessionLoginRequest>,
) -> Result<Response, ApiError> {
    let secure_cookie = forwarded_https(&headers);
    let (session, cookie) =
        session_service::login(&state, request.partner_api_key, secure_cookie).await?;
    let cookie =
        HeaderValue::from_str(&cookie).map_err(|error| ApiError::cookie_encoding_failed(error))?;
    Ok(([(SET_COOKIE, cookie)], ok(session)).into_response())
}

async fn current_partner_session(
    State(state): State<PartnerWebState>,
    Extension(PartnerRequestContext {
        config,
        session_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    match session_use_cases.current(&config).await {
        Ok(view) => Ok(ok(view).into_response()),
        Err(error) => {
            let terminal_auth =
                crate::domain::upstream_agent::is_terminal_partner_auth_error(&error);
            let api_error = ApiError::from(super::error::PartnerWebError::from(error));
            if !terminal_auth {
                return Err(api_error);
            }
            let _ = state
                .session_use_cases
                .logout(super::context::session_cookie(&headers).as_deref())
                .await;
            let cookie = session_service::clear_session_cookie(forwarded_https(&headers));
            let cookie = HeaderValue::from_str(&cookie)
                .map_err(|err| ApiError::cookie_encoding_failed(err))?;
            let mut response = api_error.into_response();
            response.headers_mut().append(SET_COOKIE, cookie);
            Ok(response)
        }
    }
}

async fn instance_access_stream(
    Extension(context): Extension<PartnerRequestContext>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, std::convert::Infallible>>> {
    let access = context.session_use_cases.instance_access(&context.config);
    Sse::new(WatchStream::new(access).map(|value| Ok(Event::default().data(value.wire_name()))))
        .keep_alive(KeepAlive::default())
}

async fn recheck_instance_access(
    Extension(context): Extension<PartnerRequestContext>,
) -> ApiResult<()> {
    context
        .session_use_cases
        .recheck_instance_access(&context.config);
    Ok(ok(()))
}

async fn logout_partner_session(
    State(state): State<PartnerWebState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let cookie = session_service::logout(&state, &headers, forwarded_https(&headers)).await?;
    let cookie =
        HeaderValue::from_str(&cookie).map_err(|error| ApiError::cookie_encoding_failed(error))?;
    Ok((
        [(SET_COOKIE, cookie)],
        ok(serde_json::json!({ "loggedOut": true })),
    )
        .into_response())
}

async fn clear_local_partner_data(
    Extension(PartnerRequestContext {
        config,
        session_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    session_use_cases
        .clear_device_data(config)
        .await
        .map_err(super::error::PartnerWebError::from)?;

    let cookie = session_service::clear_session_cookie(forwarded_https(&headers));
    let cookie =
        HeaderValue::from_str(&cookie).map_err(|error| ApiError::cookie_encoding_failed(error))?;
    Ok((
        [(SET_COOKIE, cookie)],
        ok(serde_json::json!({ "cleared": true })),
    )
        .into_response())
}

pub(super) fn forwarded_https(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("https"))
}

type AccountEventError = Box<dyn std::error::Error + Send + Sync>;

// Event payloads carry status, never proxy credentials or Worker names. The normal
// authenticated inventory remains the source for local configuration editing.
fn account_update_event_data(
    mut update: crate::domain::partner_llm_account::PartnerLlmAccountLifecycleUpdate,
) -> Result<serde_json::Value, serde_json::Error> {
    fn clear_proxy_credentials(proxy: &mut primerouter_trust::PartnerProxyConfig) {
        proxy.username = None;
        proxy.password = None;
        if let Some(fallback) = &mut proxy.fallback_proxy {
            clear_proxy_credentials(fallback);
        }
    }
    if let Some(row) = &mut update.row {
        if let Some(local) = &mut row.local {
            if let Some(proxy) = &mut local.proxy {
                clear_proxy_credentials(proxy);
            }
        }
    }
    let mut value = serde_json::to_value(update)?;
    if let Some(remote) = value
        .pointer_mut("/row/remote")
        .and_then(serde_json::Value::as_object_mut)
    {
        remote.remove("workerName");
    }
    if let Some(local) = value
        .pointer_mut("/row/local")
        .and_then(serde_json::Value::as_object_mut)
    {
        local.remove("targetWorkerName");
    }
    if let Some(command) = value
        .pointer_mut("/row/accountCommand")
        .and_then(serde_json::Value::as_object_mut)
    {
        command.remove("targetWorkerName");
    }
    Ok(value)
}

async fn account_command_event_stream(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, std::convert::Infallible>>> {
    let stream = BroadcastStream::new(subscribe_account_command_events(&config.user_id)).filter_map(
        move |message| {
            let config = config.clone();
            let accounts = account_use_cases.clone();
            async move {
                let change = match message {
                    Ok(crate::application::events::AccountCommandEvent::Changed(change)) => change,
                    Ok(crate::application::events::AccountCommandEvent::RelayConnected) => {
                        return Some(Ok(Event::default().event("accountSyncRequired").data("{}")));
                    }
                    Err(tokio_stream::wrappers::errors::BroadcastStreamRecvError::Lagged(
                        skipped,
                    )) => {
                        tracing::warn!(
                            skipped,
                            "local account event stream lagged; requesting sync"
                        );
                        return Some(Ok(Event::default().event("accountSyncRequired").data("{}")));
                    }
                };
                let result: Result<Event, AccountEventError> = async {
                    let update = task::spawn_blocking(move || {
                        accounts.project_partner_llm_account_change(&config, change)
                    })
                    .await??;
                    Ok(Event::default()
                        .event("accountCommandChanged")
                        .data(serde_json::to_string(&account_update_event_data(update)?)?))
                }
                .await;
                match result {
                    Ok(event) => Some(Ok(event)),
                    Err(error) => {
                        tracing::warn!(%error, "local account event projection failed");
                        None
                    }
                }
            }
        },
    );
    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn generate_openai_codex_auth_url(
    Extension(PartnerRequestContext {
        config,
        oauth_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Json(request): Json<LlmProviderOAuthAuthUrlRequest>,
) -> ApiResult<LlmProviderOAuthAuthUrlView> {
    auth_service::generate_openai_codex_auth_url(&oauth_use_cases, &config, request)
        .map(ok)
        .map_err(ApiError::from)
}

async fn generate_claude_code_auth_url(
    Extension(PartnerRequestContext {
        config,
        oauth_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
) -> ApiResult<LlmProviderOAuthAuthUrlView> {
    auth_service::generate_claude_code_auth_url(&oauth_use_cases, &config)
        .map(ok)
        .map_err(ApiError::from)
}

async fn generate_claude_setup_token_auth_url(
    Extension(PartnerRequestContext {
        config,
        oauth_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
) -> ApiResult<LlmProviderOAuthAuthUrlView> {
    auth_service::generate_claude_setup_token_auth_url(&oauth_use_cases, &config)
        .map(ok)
        .map_err(ApiError::from)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct OAuthInput<T> {
    egress_source: Option<primerouter_trust::PartnerAccountEgressSource>,
    proxy_id: Option<String>,
    #[serde(flatten)]
    payload: T,
}

impl<T: Send + 'static> OAuthInput<T> {
    async fn authorize<R: Serialize + Send + 'static>(
        self,
        context: PartnerRequestContext,
        replacement: fn(&T) -> Option<&str>,
        authorize: fn(
            &crate::application::oauth::PartnerOAuthUseCases,
            &crate::domain::partner_context::PartnerClientContext,
            T,
        ) -> PartnerWebResult<R>,
    ) -> ApiResult<R> {
        blocking(move || {
            let config = context
                .account_use_cases
                .with_account_egress(
                    context.config,
                    self.egress_source
                        .unwrap_or(primerouter_trust::PartnerAccountEgressSource::PartnerClient),
                    self.proxy_id.as_deref(),
                    replacement(&self.payload),
                )
                .map_err(super::error::PartnerWebError::from)?;
            authorize(&context.oauth_use_cases, &config, self.payload)
        })
        .await
    }
}

async fn exchange_openai_codex_code(
    Extension(context): Extension<PartnerRequestContext>,
    Json(input): Json<OAuthInput<LlmProviderOAuthExchangeCodeRequest>>,
) -> ApiResult<OAuthAccountView> {
    input
        .authorize(
            context,
            |request| request.replaces_account_key.as_deref(),
            auth_service::exchange_openai_codex_code,
        )
        .await
}

async fn import_openai_codex_credential(
    Extension(context): Extension<PartnerRequestContext>,
    Json(input): Json<OAuthInput<OpenAiCodexCredentialImportRequest>>,
) -> ApiResult<OAuthAccountView> {
    input
        .authorize(
            context,
            |request| request.replaces_account_key.as_deref(),
            auth_service::import_openai_codex_credential,
        )
        .await
}

async fn exchange_claude_code(
    Extension(context): Extension<PartnerRequestContext>,
    Json(input): Json<OAuthInput<LlmProviderOAuthExchangeCodeRequest>>,
) -> ApiResult<OAuthAccountView> {
    input
        .authorize(
            context,
            |request| request.replaces_account_key.as_deref(),
            auth_service::exchange_claude_code,
        )
        .await
}

async fn import_claude_credential(
    Extension(context): Extension<PartnerRequestContext>,
    Json(input): Json<OAuthInput<ClaudeCredentialImportRequest>>,
) -> ApiResult<OAuthAccountView> {
    input
        .authorize(
            context,
            |request| request.replaces_account_key.as_deref(),
            auth_service::import_claude_credential,
        )
        .await
}

async fn antigravity_session_status(
    Extension(PartnerRequestContext {
        config,
        oauth_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(session_id): Path<String>,
) -> ApiResult<crate::domain::oauth::AntigravityOAuthSessionStatusView> {
    blocking(move || {
        auth_service::antigravity_session_status(&oauth_use_cases, &config, &session_id)
    })
    .await
}

async fn generate_antigravity_native_auth_url(
    Extension(PartnerRequestContext {
        config,
        oauth_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    request: Option<Json<LlmProviderOAuthAuthUrlRequest>>,
) -> ApiResult<LlmProviderOAuthAuthUrlView> {
    let request = request
        .map(|Json(value)| value)
        .unwrap_or(LlmProviderOAuthAuthUrlRequest { redirect_uri: None });
    auth_service::generate_antigravity_native_auth_url(&oauth_use_cases, &config, request)
        .map(ok)
        .map_err(ApiError::from)
}

async fn exchange_antigravity_native_code(
    Extension(context): Extension<PartnerRequestContext>,
    Json(input): Json<OAuthInput<LlmProviderOAuthExchangeCodeRequest>>,
) -> ApiResult<OAuthAccountView> {
    input
        .authorize(
            context,
            |request| request.replaces_account_key.as_deref(),
            auth_service::exchange_antigravity_native_code,
        )
        .await
}

async fn import_antigravity_credential(
    Extension(context): Extension<PartnerRequestContext>,
    Json(input): Json<OAuthInput<AntigravityCredentialImportRequest>>,
) -> ApiResult<OAuthAccountView> {
    input
        .authorize(
            context,
            |request| request.replaces_account_key.as_deref(),
            auth_service::import_antigravity_credential,
        )
        .await
}

async fn start_kiro_device_auth(
    Extension(context): Extension<PartnerRequestContext>,
    Json(input): Json<OAuthInput<crate::domain::oauth::KiroDeviceAuthStartRequest>>,
) -> ApiResult<crate::domain::oauth::KiroDeviceAuthStartView> {
    input
        .authorize(context, |_| None, auth_service::start_kiro_device_auth)
        .await
}

async fn poll_kiro_device_auth(
    Extension(context): Extension<PartnerRequestContext>,
    Json(input): Json<OAuthInput<crate::domain::oauth::KiroDeviceAuthPollRequest>>,
) -> ApiResult<crate::domain::oauth::KiroDeviceAuthPollView> {
    input
        .authorize(
            context,
            |request| request.replaces_account_key.as_deref(),
            auth_service::poll_kiro_device_auth,
        )
        .await
}

async fn import_kiro_credential(
    Extension(context): Extension<PartnerRequestContext>,
    Json(input): Json<OAuthInput<crate::domain::oauth::KiroCredentialImportRequest>>,
) -> ApiResult<OAuthAccountView> {
    input
        .authorize(
            context,
            |request| request.replaces_account_key.as_deref(),
            auth_service::import_kiro_credential,
        )
        .await
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LifecycleSnapshotResponse {
    #[serde(flatten)]
    response: super::response::ApiResponse<
        Vec<crate::domain::partner_llm_account::PartnerLlmAccountLifecycleView>,
    >,
    projection_version: String,
    excluded_keys: Vec<String>,
}

async fn partner_llm_account_lifecycle(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
) -> Result<Json<LifecycleSnapshotResponse>, ApiError> {
    let snapshot = task::spawn_blocking(move || {
        account_service::partner_llm_account_lifecycle(&account_use_cases, &config)
    })
    .await
    .map_err(ApiError::task_join_failed)?
    .map_err(ApiError::from)?;
    Ok(Json(LifecycleSnapshotResponse {
        response: super::response::ApiResponse::ok(snapshot.rows),
        projection_version: snapshot.projection_version,
        excluded_keys: snapshot.excluded_keys,
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LifecycleRowQuery {
    account_purpose: Option<String>,
}

async fn partner_llm_account_lifecycle_row(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(credential_registration_id): Path<String>,
    Query(query): Query<LifecycleRowQuery>,
) -> ApiResult<crate::domain::partner_llm_account::PartnerLlmAccountLifecycleUpdate> {
    blocking(move || {
        account_use_cases
            .project_partner_llm_account_change(
                &config,
                crate::domain::partner_llm_account::PartnerAccountChange {
                    credential_registration_id: Some(credential_registration_id),
                    account_purpose: query.account_purpose,
                    ..Default::default()
                },
            )
            .map_err(super::error::PartnerWebError::from)
    })
    .await
}

async fn llm_provider_channel_tree(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
) -> ApiResult<Vec<crate::domain::partner_llm_account::LlmProviderChannelTreeResponse>> {
    blocking(move || account_service::llm_provider_channel_tree(&account_use_cases, &config)).await
}

async fn network_health(
    State(state): State<PartnerWebState>,
    Extension(context): Extension<PartnerRequestContext>,
) -> ApiResult<Option<crate::domain::network_health::ClientNetworkHealth>> {
    Ok(ok(state.network_health.load(&context.config, false).await))
}

async fn recheck_network_health(
    State(state): State<PartnerWebState>,
    Extension(context): Extension<PartnerRequestContext>,
) -> ApiResult<Option<crate::domain::network_health::ClientNetworkHealth>> {
    Ok(ok(state.network_health.load(&context.config, true).await))
}

async fn partner_llm_account_event_stream(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, std::convert::Infallible>>> {
    let receiver = subscribe_partner_llm_account_events(&config.user_id);
    let history = recent_partner_llm_account_events(&config.user_id)
        .into_iter()
        .filter(|event| event.probe_progress.is_some())
        .map(Ok::<_, tokio_stream::wrappers::errors::BroadcastStreamRecvError>);
    let stream = futures_util::stream::iter(history)
        .chain(BroadcastStream::new(receiver))
        .filter_map(move |message| {
            let config = config.clone();
            let accounts = account_use_cases.clone();
            async move {
                let event = match message {
                    Ok(event) => event,
                    Err(tokio_stream::wrappers::errors::BroadcastStreamRecvError::Lagged(
                        skipped,
                    )) => {
                        tracing::warn!(
                            skipped,
                            "partner account event stream lagged; requesting sync"
                        );
                        return Some(Ok(Event::default().event("accountSyncRequired").data("{}")));
                    }
                };
                let result: Result<Event, AccountEventError> = async {
                    let mut data = serde_json::to_value(&event)?;
                    if event.probe_progress.is_none() {
                        let change = crate::domain::partner_llm_account::PartnerAccountChange {
                            credential_registration_id: Some(event.account_id.clone()),
                            account_purpose: Some(event.account_purpose.clone()),
                            ..Default::default()
                        };
                        let update = task::spawn_blocking(move || {
                            accounts.project_partner_llm_account_change(&config, change)
                        })
                        .await??;
                        data["lifecycleUpdate"] = account_update_event_data(update)?;
                    }
                    Ok(Event::default()
                        .event("partnerLlmAccountChanged")
                        .id(event.event_id)
                        .data(serde_json::to_string(&data)?))
                }
                .await;
                match result {
                    Ok(event) => Some(Ok(event)),
                    Err(error) => {
                        tracing::warn!(%error, "partner account event projection failed");
                        None
                    }
                }
            }
        });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn partner_llm_account_events(
    Extension(PartnerRequestContext { config, .. }): Extension<PartnerRequestContext>,
) -> ApiResult<Vec<PartnerLlmAccountEventView>> {
    Ok(ok(recent_partner_llm_account_events(&config.user_id)))
}

async fn partner_private_spaces(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
) -> ApiResult<Vec<crate::domain::partner_llm_account::PartnerPrivateSpaceResponse>> {
    blocking(move || account_service::partner_private_spaces(&account_use_cases, &config)).await
}

async fn account_command(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(command_id): Path<String>,
) -> ApiResult<crate::domain::account_command::AccountCommandView> {
    blocking(move || account_service::account_command(&account_use_cases, &config, &command_id))
        .await
}

async fn update_remote_partner_llm_account_routing(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
    Json(request): Json<AccountRoutingUpdateRequest>,
) -> ApiResult<crate::domain::account_command::AccountCommandView> {
    blocking(move || {
        account_service::update_remote_partner_llm_account_routing(
            &account_use_cases,
            &config,
            PartnerLlmAccountConfigurationUpdate {
                credential_registration_id: account_id,
                routing_enabled: request.routing_enabled,
                public_route_enabled: request.public_route_enabled,
                account_purpose: None,
                account_display_name: None,
                private_space_ids: None,
            },
        )
    })
    .await
}

async fn batch_update_partner_llm_accounts(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Json(request): Json<PartnerLlmAccountBatchUpdateRequest>,
) -> ApiResult<crate::domain::partner_llm_account::PartnerLlmAccountBatchResult> {
    blocking(move || {
        account_service::batch_update_partner_llm_accounts(&account_use_cases, &config, request)
    })
    .await
}

async fn batch_recheck_partner_llm_accounts(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Json(request): Json<PartnerLlmAccountBatchSelectionRequest>,
) -> ApiResult<crate::domain::partner_llm_account::PartnerLlmAccountBatchResult> {
    blocking(move || {
        account_service::batch_recheck_partner_llm_accounts(&account_use_cases, &config, request)
    })
    .await
}

async fn batch_provision_partner_llm_accounts(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Json(request): Json<PartnerLlmAccountBatchProvisionRequest>,
) -> ApiResult<crate::domain::partner_llm_account::PartnerLlmAccountBatchResult> {
    blocking(move || {
        account_service::batch_provision_partner_llm_accounts(&account_use_cases, &config, request)
    })
    .await
}

async fn batch_delete_partner_llm_accounts(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Json(request): Json<PartnerLlmAccountBatchDeleteRequest>,
) -> ApiResult<crate::domain::partner_llm_account::PartnerLlmAccountBatchResult> {
    blocking(move || {
        account_service::batch_delete_partner_llm_accounts(&account_use_cases, &config, request)
    })
    .await
}

async fn update_remote_partner_llm_account_private_spaces(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
    Json(request): Json<AccountPrivateSpacesUpdateRequest>,
) -> ApiResult<Vec<crate::domain::partner_llm_account::PartnerLlmAccountLifecycleView>> {
    blocking(move || {
        account_service::update_remote_partner_llm_account_private_spaces(
            &account_use_cases,
            &config,
            PartnerLlmAccountPrivateSpacesUpdate {
                credential_registration_id: account_id,
                private_space_ids: request.private_space_ids,
            },
        )
    })
    .await
}

async fn update_remote_partner_llm_account_settings(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
    Json(request): Json<AccountSettingsUpdateRequest>,
) -> ApiResult<Vec<crate::domain::partner_llm_account::PartnerLlmAccountLifecycleView>> {
    blocking(move || {
        account_service::update_remote_partner_llm_account_settings(
            &account_use_cases,
            &config,
            PartnerLlmAccountSettingsUpdate {
                credential_registration_id: account_id,
                routing_enabled: request.routing_enabled,
                public_route_enabled: request.public_route_enabled,
                account_purpose: request.account_purpose,
                target_worker_name: request.target_worker_name,
                account_display_name: request.account_display_name,
            },
        )
    })
    .await
}

async fn recheck_remote_partner_llm_account(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> ApiResult<Vec<crate::domain::partner_llm_account::PartnerLlmAccountLifecycleView>> {
    blocking(move || {
        account_service::recheck_remote_partner_llm_account(
            &account_use_cases,
            &config,
            account_id,
            query.get("requestId").cloned(),
        )
    })
    .await
}

async fn refresh_remote_partner_llm_account_usage(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
) -> ApiResult<Vec<crate::domain::partner_llm_account::PartnerLlmAccountLifecycleView>> {
    blocking(move || {
        account_service::refresh_remote_partner_llm_account_usage(
            &account_use_cases,
            &config,
            account_id,
        )
    })
    .await
}

async fn account_reset_result(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path((account_id, operation_id)): Path<(String, String)>,
) -> ApiResult<primerouter_core::account_benefits::AccountResetLookup> {
    blocking(move || {
        account_service::account_reset_result(&account_use_cases, &config, account_id, operation_id)
    })
    .await
}

async fn account_benefits(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
) -> ApiResult<primerouter_core::account_benefits::AccountBenefits> {
    blocking(move || account_service::account_benefits(&account_use_cases, &config, account_id))
        .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResetAccountBenefitsRequest {
    operation_id: String,
}

async fn reset_account_benefits(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
    Json(request): Json<ResetAccountBenefitsRequest>,
) -> ApiResult<primerouter_core::account_benefits::AccountResetResult> {
    blocking(move || {
        account_service::reset_account_benefits(
            &account_use_cases,
            &config,
            account_id,
            request.operation_id,
        )
    })
    .await
}

async fn credential_provision_evidence(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(provision_id): Path<String>,
) -> ApiResult<crate::domain::partner_llm_account::CredentialProvisionEvidence> {
    blocking(move || {
        account_service::credential_provision_evidence(&account_use_cases, &config, provision_id)
    })
    .await
}

async fn partner_llm_account_errors(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
    Query(query): Query<AccountErrorEventQueryRequest>,
) -> ApiResult<crate::domain::partner_llm_account::PartnerLlmAccountErrorEventPage> {
    blocking(move || {
        account_service::partner_llm_account_errors(
            &account_use_cases,
            &config,
            account_id,
            PartnerLlmAccountErrorEventQuery {
                page_no: query.page_no.unwrap_or(1),
                page_size: query.page_size.unwrap_or(20),
                account_id: None,
                operation_type: query.operation_type,
                error_code: query.error_code,
                recovered: query.recovered,
            },
        )
    })
    .await
}

async fn partner_llm_account_error_history(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Query(query): Query<AccountErrorEventQueryRequest>,
) -> ApiResult<crate::domain::partner_llm_account::PartnerLlmAccountErrorEventPage> {
    blocking(move || {
        account_service::partner_llm_account_error_history(
            &account_use_cases,
            &config,
            PartnerLlmAccountErrorEventQuery {
                page_no: query.page_no.unwrap_or(1),
                page_size: query.page_size.unwrap_or(20),
                account_id: query.account_id,
                operation_type: query.operation_type,
                error_code: query.error_code,
                recovered: query.recovered,
            },
        )
    })
    .await
}

async fn partner_llm_account_connection_test_options(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
) -> ApiResult<crate::domain::partner_llm_account::PartnerLlmAccountConnectionTestOptions> {
    blocking(move || {
        account_service::partner_llm_account_connection_test_options(
            &account_use_cases,
            &config,
            account_id,
        )
    })
    .await
}

async fn test_partner_llm_account_connection(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
    Json(request): Json<PartnerLlmAccountConnectionTestRequest>,
) -> ApiResult<crate::domain::partner_llm_account::PartnerLlmAccountConnectionTestResult> {
    blocking(move || {
        account_service::test_partner_llm_account_connection(
            &account_use_cases,
            &config,
            account_id,
            request,
        )
    })
    .await
}

async fn export_accounts(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Json(request): Json<AccountExportRequest>,
) -> ApiResult<AccountDataFile> {
    blocking(move || {
        account_use_cases
            .export_accounts(&config, request.account_keys)
            .map_err(super::error::PartnerWebError::from)
    })
    .await
}

async fn refresh_partner_llm_account_token(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(account_key): Path<String>,
) -> ApiResult<crate::domain::partner_llm_account::PartnerTokenRefreshSubmission> {
    blocking(move || {
        account_use_cases
            .refresh_partner_llm_account_token(&config, account_key)
            .map_err(super::error::PartnerWebError::from)
    })
    .await
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveAccountInput {
    proxy_id: Option<String>,
    #[serde(flatten)]
    credential: ProvisionCredentialRequest,
}

async fn save_partner_llm_account(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Json(input): Json<SaveAccountInput>,
) -> ApiResult<OAuthAccountView> {
    blocking(move || {
        let request = input.credential;
        let source = request.egress_source.ok_or_else(|| {
            super::error::PartnerWebError::from(crate::domain::error::PartnerClientError::new(
                crate::domain::error::PartnerClientApiStatus::AccountEgressProxyRequired,
                "missing egress mode",
            ))
        })?;
        let config = account_use_cases
            .with_account_egress(
                config,
                source,
                input.proxy_id.as_deref(),
                request.replaces_account_key.as_deref(),
            )
            .map_err(super::error::PartnerWebError::from)?;
        account_service::save_partner_llm_account(&account_use_cases, &config, request)
    })
    .await
}

async fn delete_partner_llm_account(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(account_key): Path<String>,
) -> ApiResult<Vec<OAuthAccountView>> {
    blocking(move || {
        account_service::delete_partner_llm_account(&account_use_cases, &config, account_key)
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadTargetRequest {
    target_worker_name: Option<String>,
}

async fn upload_availability(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
) -> ApiResult<bool> {
    blocking(move || {
        account_use_cases
            .upload_available(&config)
            .map_err(super::error::PartnerWebError::from)
    })
    .await
}

async fn upload_workers(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
) -> ApiResult<Vec<crate::domain::credential::UploadWorker>> {
    blocking(move || {
        account_use_cases
            .upload_workers(&config)
            .map_err(super::error::PartnerWebError::from)
    })
    .await
}

async fn provision_saved_partner_llm_account(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(account_key): Path<String>,
    Json(target): Json<UploadTargetRequest>,
) -> ApiResult<serde_json::Value> {
    blocking(move || {
        account_service::provision_saved_partner_llm_account(
            &account_use_cases,
            &config,
            account_key,
            target.target_worker_name,
        )
    })
    .await
}

async fn unload_worker_credential(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(registration_id): Path<String>,
) -> ApiResult<()> {
    blocking(move || {
        account_service::unload_worker_credential(&account_use_cases, &config, registration_id)
    })
    .await
}

async fn delete_remote_partner_llm_account(
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Path(registration_id): Path<String>,
) -> ApiResult<Vec<crate::domain::partner_llm_account::PartnerLlmAccountLifecycleView>> {
    blocking(move || {
        account_service::delete_remote_partner_llm_account(
            &account_use_cases,
            &config,
            registration_id,
        )
    })
    .await
}

async fn blocking<T, F>(operation: F) -> ApiResult<T>
where
    T: Serialize + Send + 'static,
    F: FnOnce() -> PartnerWebResult<T> + Send + 'static,
{
    let result = task::spawn_blocking(operation)
        .await
        .map_err(ApiError::task_join_failed)?;
    result.map(ok).map_err(ApiError::from)
}

async fn client_content(
    State(state): State<PartnerWebState>,
) -> Json<super::response::ApiResponse<primerouter_core::client_content::ClientContentDocument>> {
    ok(state.client_content.snapshot())
}
async fn client_announcements(
    State(state): State<PartnerWebState>,
    Extension(context): Extension<PartnerRequestContext>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Json<super::response::ApiResponse<Vec<primerouter_core::client_content::ClientNotice>>> {
    let source = state.client_content.clone();
    let locale = query.get("locale").cloned().unwrap_or_else(|| "en".into());
    let items = tokio::task::spawn_blocking(move || {
        source.notices(
            &context.config.user_id,
            &context.config.partner_api_key,
            &locale,
        )
    })
    .await
    .unwrap_or_default();
    ok(items)
}

async fn list_org_custom_channels(
    Extension(PartnerRequestContext { config, .. }): Extension<PartnerRequestContext>,
    Query(query): Query<OrgCustomChannelsQuery>,
) -> ApiResult<Vec<crate::domain::partner_llm_account::OrgCustomChannelResponse>> {
    blocking(move || {
        crate::infrastructure::partner_llm_account::byok::list_org_custom_channels(
            &config,
            query.org_id.as_deref(),
        )
        .map_err(super::error::PartnerWebError::from)
    })
    .await
}

async fn list_partner_byok_accounts(
    Extension(PartnerRequestContext { config, .. }): Extension<PartnerRequestContext>,
    Query(query): Query<crate::domain::partner_llm_account::PartnerByokAccountQuery>,
) -> ApiResult<Vec<crate::domain::partner_llm_account::PartnerLlmAccountResponse>> {
    blocking(move || {
        crate::infrastructure::partner_llm_account::byok::list_partner_byok_accounts(
            &config, &query,
        )
        .map_err(super::error::PartnerWebError::from)
    })
    .await
}

async fn provision_partner_byok_account(
    State(state): State<PartnerWebState>,
    Extension(PartnerRequestContext {
        config,
        account_use_cases,
        ..
    }): Extension<PartnerRequestContext>,
    Json(mut request): Json<crate::domain::partner_llm_account::PartnerByokAccountProvisionRequest>,
) -> ApiResult<serde_json::Value> {
    let database = state.database.clone();
    blocking(move || {
        let config = account_use_cases
            .with_account_egress(
                config,
                request.egress_source,
                request.proxy_id.as_deref(),
                None,
            )
            .map_err(super::error::PartnerWebError::from)?;
        request.egress_source = config.account_egress.as_ref().unwrap().0;
        crate::infrastructure::partner_llm_account::byok::provision_partner_byok_account(
            &database, &config, request,
        )
        .map_err(super::error::PartnerWebError::from)
    })
    .await
}

async fn test_partner_byok_account_connection(
    Extension(PartnerRequestContext { config, .. }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
    Json(request): Json<PartnerLlmAccountConnectionTestRequest>,
) -> ApiResult<crate::domain::partner_llm_account::PartnerLlmAccountConnectionTestResult> {
    blocking(move || {
        crate::infrastructure::partner_llm_account::byok::test_partner_byok_account_connection(
            &config,
            &account_id,
            &request,
        )
        .map_err(super::error::PartnerWebError::from)
    })
    .await
}

async fn refresh_partner_byok_account_models(
    Extension(PartnerRequestContext { config, .. }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
) -> ApiResult<serde_json::Value> {
    blocking(move || {
        crate::infrastructure::partner_llm_account::byok::refresh_partner_byok_account_models(
            &config,
            &account_id,
        )
        .map_err(super::error::PartnerWebError::from)
    })
    .await
}

async fn enable_partner_byok_account(
    Extension(PartnerRequestContext { config, .. }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
) -> ApiResult<serde_json::Value> {
    blocking(move || {
        crate::infrastructure::partner_llm_account::byok::set_partner_byok_account_enabled(
            &config,
            &account_id,
            true,
        )
        .map_err(super::error::PartnerWebError::from)
    })
    .await
}

async fn disable_partner_byok_account(
    Extension(PartnerRequestContext { config, .. }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
) -> ApiResult<serde_json::Value> {
    blocking(move || {
        crate::infrastructure::partner_llm_account::byok::set_partner_byok_account_enabled(
            &config,
            &account_id,
            false,
        )
        .map_err(super::error::PartnerWebError::from)
    })
    .await
}

async fn delete_partner_byok_account(
    State(state): State<PartnerWebState>,
    Extension(PartnerRequestContext { config, .. }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
) -> ApiResult<serde_json::Value> {
    let database = state.database.clone();
    blocking(move || {
        crate::infrastructure::partner_llm_account::byok::delete_partner_byok_account(
            &database,
            &config,
            &account_id,
        )
        .map(|()| serde_json::json!({ "deleted": true }))
        .map_err(super::error::PartnerWebError::from)
    })
    .await
}

async fn partner_byok_account_errors(
    Extension(PartnerRequestContext { config, .. }): Extension<PartnerRequestContext>,
    Path(account_id): Path<String>,
    Query(query): Query<AccountErrorEventQueryRequest>,
) -> ApiResult<crate::domain::partner_llm_account::PartnerLlmAccountErrorEventPage> {
    blocking(move || {
        crate::infrastructure::partner_llm_account::byok::list_partner_byok_account_errors(
            &config,
            &account_id,
            PartnerLlmAccountErrorEventQuery {
                page_no: query.page_no.unwrap_or(1),
                page_size: query.page_size.unwrap_or(20),
                account_id: None,
                operation_type: query.operation_type,
                error_code: query.error_code,
                recovered: query.recovered,
            },
        )
        .map_err(super::error::PartnerWebError::from)
    })
    .await
}
