use super::assets::handle_static_asset;
use super::response::{write_api_ok, write_api_ok_with_headers, write_json, write_openai_error};
use super::route::{is_provider_route, normalize_route_path, route_provider_override};
use super::runtime::ResponseStoreRegistry;
use super::side_channel::handle_client_side_channel;
use crate::application::dashboard::ClientDashboardService;
use crate::application::provider_api::RelayCompletionPayloadAccumulator;
use crate::application::provider_api::{
    ClientProviderApiService, ProviderApiRequest, responses_failed_stream_body,
};
use crate::application::provider_gateway::{
    CompletionSseKeepalive, ProviderGatewayResponse, RelayCompletionGatewaySseStream,
    execute_provider_gateway_route_with_history_reader,
};
use crate::application::realtime::ClientRealtimeService;
use crate::application::request_diagnostic::ClientRequestDiagnosticsService;
use crate::application::response_store::ResponseHistorySnapshot;
use crate::application::trust::ClientTrustService;
use crate::application::user_session::{ClientUserSessionService, session_view_from_config, sha256_hex};
use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::provider_api::{InboundOperation, RelayCompletionFrameKind, RelayRequestType};
use crate::domain::request_diagnostic::{ClientDiagnosticQuery, ClientRequestRecord};
use crate::domain::trust::ClientTrustReleaseHistoryQuery;
use crate::domain::usage::UsageScope;
use crate::interface::dashboard::{client_dashboard_status, fetch_current_local_key_route_options};
use crate::interface::responses::realtime::{
    ResponsesWebSocketOutcome, handle_responses_websocket,
};
use crate::interface::responses::response_writer::request_json_stream_flag;
use crate::interface::responses::response_writer::write_raw_upstream_response;
use crate::interface::trust::{
    ClientTeeTrustPolicyUpdateRequest, client_tee_trust_status, client_trust_release_history_page,
    save_client_tee_trust_policy,
};
use crate::ports::model_catalog::ModelCatalogSource;
use crate::ports::provider_api::RelayCompletionFrameRead;
use crate::ports::response_store::ResponseHistoryStore;
use primerouter_error_contract::{ApiStatus, RemoteErrorIdentity};
use primerouter_transport::error::TransportErrorCode;
use primerouter_transport::http::request::{HttpRequest, read_http_request};
use primerouter_transport::http::response::{
    write_chunked_response_chunk, write_chunked_response_end, write_empty_response,
    write_empty_response_without_cors, write_http_response_without_cors,
};
use primerouter_transport::http::url::query_param;
use primerouter_transport::http::websocket_server::is_websocket_upgrade;
use primerouter_trust::new_request_id;
use primerouter_update::UpdateManager;
use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::net::TcpStream;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub(super) struct GatewayConnectionError {
    path: Option<String>,
    public_message: String,
    diagnostic_message: String,
    remote_error: Option<Box<RemoteErrorIdentity>>,
    request_id: String,
    error_code: String,
    biz_code: i32,
    http_code: u16,
    record_scope: Option<UsageScope>,
    response_write_failed: bool,
    source: UserClientError,
}

impl GatewayConnectionError {
    pub(super) fn from_error(
        _method: Option<&str>,
        path: Option<&str>,
        error: UserClientError,
    ) -> Self {
        let public_message = error.safe_message().to_string();
        let diagnostic_message = error.diagnostic_evidence();
        let response_write_failed = error.is_response_write_failure();
        let error_code = error.error_code().to_string();
        let biz_code = error.biz_code();
        let http_code = error.http_code();
        let remote_error = error.remote_error().cloned().map(Box::new);
        Self {
            path: path.map(str::to_string),
            public_message,
            diagnostic_message,
            remote_error,
            request_id: new_request_id(),
            error_code,
            biz_code,
            http_code,
            record_scope: None,
            response_write_failed,
            source: error,
        }
    }

    pub(super) fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    pub(super) fn safe_message(&self) -> &str {
        &self.public_message
    }

    pub(super) fn diagnostic_message(&self) -> &str {
        &self.diagnostic_message
    }

    pub(super) fn remote_error(&self) -> Option<&RemoteErrorIdentity> {
        self.remote_error.as_deref()
    }

    pub(super) fn request_id(&self) -> &str {
        &self.request_id
    }

    pub(super) fn error_code(&self) -> &str {
        &self.error_code
    }

    pub(super) fn biz_code(&self) -> i32 {
        self.biz_code
    }

    pub(super) fn http_code(&self) -> u16 {
        self.http_code
    }

    pub(super) fn record_scope(&self) -> Option<&UsageScope> {
        self.record_scope.as_ref()
    }
    pub(super) fn response_write_failed(&self) -> bool {
        self.response_write_failed
    }
    fn with_record_scope(mut self, scope: Option<UsageScope>) -> Self {
        self.record_scope = scope;
        self
    }

    fn with_request_id(mut self, request_id: &str) -> Self {
        self.request_id = request_id.to_string();
        self
    }
}

#[derive(Debug)]
pub(super) enum RoutedConnectionOutcome {
    Succeeded(u16),
    Canceled(u16),
    FailedAfterResponse(UserClientError),
}

impl std::fmt::Display for GatewayConnectionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.diagnostic_message)
    }
}

impl std::error::Error for GatewayConnectionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}
impl primerouter_error_contract::ErrorContract for GatewayConnectionError {
    fn identity(&self) -> RemoteErrorIdentity {
        primerouter_error_contract::ErrorContract::identity(&self.source)
    }
    fn parameters(&self) -> primerouter_error_contract::ErrorParameters {
        self.failure_record().params
    }
    fn failure_record(&self) -> primerouter_error_contract::FailureRecord {
        let mut context = primerouter_error_contract::OperationContext::new("http.request");
        context.request_id = Some(self.request_id.clone());
        primerouter_error_contract::ErrorContract::failure_record(&self.source).context(context)
    }
}

#[derive(Debug, Serialize)]
pub(super) struct HealthResponse<'a> {
    status: &'a str,
    service: &'a str,
}

pub(super) fn handle_connection(
    client_content: &crate::application::client_content::ClientContentUseCases,
    user_session_service: &ClientUserSessionService<'_>,
    usage_service: &crate::application::usage::ClientUsageService<'_>,
    request_diagnostics_service: &ClientRequestDiagnosticsService<'_>,
    dashboard_service: &ClientDashboardService<'_>,
    provider_api_service: &ClientProviderApiService<'_>,
    realtime_service: &ClientRealtimeService<'_>,
    trust_service: &ClientTrustService<'_>,
    model_catalog: &dyn ModelCatalogSource,
    update_manager: &UpdateManager,
    response_stores: &ResponseStoreRegistry,
    stream: &mut TcpStream,
) -> Result<(), GatewayConnectionError> {
    let request = read_http_request(stream).map_err(|error| {
        GatewayConnectionError::from_error(
            None,
            None,
            UserClientError::new(
                match error.code() {
                    TransportErrorCode::HttpRequestBodyTooLarge => {
                        UserClientApiStatus::CompletionRequestTooLarge
                    }
                    _ => UserClientApiStatus::HttpRequestReadFailed,
                },
                error.to_string(),
            )
            .with_source(error),
        )
    })?;
    let _ = stream.set_read_timeout(None);
    let original_route = request
        .path
        .split('?')
        .next()
        .unwrap_or(request.path.as_str())
        .to_string();
    let route = normalize_route_path(&original_route);

    if request.method == "OPTIONS" {
        let response = if route.starts_with("/_primerouter/") {
            write_empty_response_without_cors(stream, 204)
        } else {
            write_empty_response(stream, 204)
        };
        return response.map_err(|error| {
            let disconnected = error.is_peer_disconnect();
            GatewayConnectionError::from_error(
                Some(request.method.as_str()),
                Some(request.path.as_str()),
                UserClientError::new(
                    UserClientApiStatus::CorsPreflightResponseWriteFailed,
                    error.to_string(),
                )
                .with_response_write_failure(204, disconnected)
                .with_source(error),
            )
        });
    }

    if handle_client_side_channel(&request, stream).map_err(|error| {
        GatewayConnectionError::from_error(
            Some(request.method.as_str()),
            Some(request.path.as_str()),
            error,
        )
    })? {
        return Ok(());
    }
    if handle_static_asset(&request, stream).map_err(|error| {
        GatewayConnectionError::from_error(
            Some(request.method.as_str()),
            Some(request.path.as_str()),
            error,
        )
    })? {
        return Ok(());
    }

    if route.starts_with("/_primerouter/")
        && let Err(reason) = validate_management_request(user_session_service.runtime, &request)
    {
        tracing::warn!(
            method = %request.method,
            route = %route,
            reason,
            "Rejected User Client management request"
        );
        return write_http_response_without_cors(
            stream,
            403,
            "application/json",
            br#"{"success":false,"error":"forbidden"}"#,
        )
        .map_err(|error| {
            let disconnected = error.is_peer_disconnect();
            GatewayConnectionError::from_error(
                Some(request.method.as_str()),
                Some(route.as_str()),
                UserClientError::new(
                    UserClientApiStatus::ErrorResponseWriteFailed,
                    error.to_string(),
                )
                .with_response_write_failure(403, disconnected)
                .with_source(error),
            )
        });
    }

    if route == "/health" {
        return handle_health(stream).map_err(|error| {
            GatewayConnectionError::from_error(
                Some(request.method.as_str()),
                Some(route.as_str()),
                error,
            )
        });
    }
    if request.method == "GET" && route == "/_primerouter/client/build" {
        return write_api_ok(stream, update_manager.snapshot().build).map_err(|error| {
            GatewayConnectionError::from_error(Some(&request.method), Some(&route), error)
        });
    }
    if request.method == "GET" && route == "/_primerouter/client/content" {
        return write_api_ok(stream, client_content.snapshot()).map_err(|error| {
            GatewayConnectionError::from_error(Some(&request.method), Some(&route), error)
        });
    }
    if route.starts_with("/_primerouter/client/session") {
        return handle_session_request(
            user_session_service,
            response_stores,
            stream,
            &request,
            route.as_str(),
        )
        .map_err(|error| {
            GatewayConnectionError::from_error(
                Some(request.method.as_str()),
                Some(route.as_str()),
                error,
            )
        });
    }

    if !route.starts_with("/_primerouter/") && !is_provider_route(request.method.as_str(), &route) {
        return Err(GatewayConnectionError::from_error(
            Some(request.method.as_str()),
            Some(route.as_str()),
            UserClientError::new(UserClientApiStatus::RouteNotFound, "not found"),
        ));
    }

    let management_route = route.starts_with("/_primerouter/");
    let provider_override = route_provider_override(&original_route);
    let provider_hint = provider_override;
    let body_is_json = (!management_route) && request_is_json(&request);
    let parsed_json_body = (!management_route)
        .then(|| request_json_body(&request, body_is_json))
        .flatten();
    let request_is_stream = parsed_json_body
        .as_ref()
        .is_some_and(request_json_stream_flag);
    let requested_model = (!management_route)
        .then(|| requested_model_hint(&request, parsed_json_body.as_ref()))
        .flatten();
    let requested_effort = (!management_route)
        .then(|| requested_effort_hint(parsed_json_body.as_ref(), &route))
        .flatten();
    let title_fallback_operation = (!management_route)
        .then(|| route_title_fallback_operation(&request, parsed_json_body.as_ref(), &route))
        .flatten();
    let request_id = new_request_id();
    let started_at_ms = unix_now_ms();
    let public_contract = provider_api_service.public_protocol.snapshot();
    let (mut routed_config, local_key_id, local_key_label) = if management_route {
        let raw_token = session_cookie(&request).ok_or_else(|| {
            GatewayConnectionError::from_error(
                Some(request.method.as_str()),
                Some(route.as_str()),
                UserClientError::new(
                    UserClientApiStatus::WebSessionExpired,
                    "User Client login is required",
                ),
            )
        })?;
        let config = user_session_service
            .resolve_session(&raw_token, unix_now())
            .map_err(|error| {
                GatewayConnectionError::from_error(
                    Some(request.method.as_str()),
                    Some(route.as_str()),
                    error,
                )
            })?;
        (config, None, None)
    } else {
        let request_key = request_api_key(&request, Some(request_protocol(&route, &request)))
            .ok_or_else(|| {
                GatewayConnectionError::from_error(
                    Some(request.method.as_str()),
                    Some(route.as_str()),
                    UserClientError::new(
                        UserClientApiStatus::ClientApiKeyMissing,
                        "A platform or local API key is required",
                    ),
                )
            })?;
        let tenant = user_session_service
            .resolve_gateway(
                &request_key,
                provider_hint,
                requested_model.as_deref(),
                requested_effort.as_deref(),
                title_fallback_operation,
            )
            .map_err(|error| {
                let mut record_scope = None;
                if let Ok(Some(context)) = user_session_service.diagnostic_context(&request_key) {
                    let mut record = ClientRequestRecord::started(
                        request_id.clone(),
                        started_at_ms,
                        request.method.clone(),
                        route.clone(),
                        request_protocol(&route, &request).into(),
                        context.config.provider.clone(),
                        requested_model.clone(),
                        context.local_key_id,
                        context.local_key_label,
                    );
                    if request_diagnostics_service
                        .start(&context.config, &record)
                        .is_ok()
                    {
                        record_scope = Some(crate::application::usage::scope(&context.config));
                        let _ = request_diagnostics_service.fail(
                            &context.config,
                            &mut record,
                            &error,
                            unix_now_ms(),
                            None,
                        );
                    }
                }
                GatewayConnectionError::from_error(
                    Some(request.method.as_str()),
                    Some(route.as_str()),
                    error,
                )
                .with_request_id(&request_id)
                .with_record_scope(record_scope)
            })?;
        (tenant.config, tenant.local_key_id, tenant.local_key_label)
    };
    if request.method == "GET"
        && (route == "/v1/models" || route.starts_with("/v1/models/"))
        && provider_override.is_none()
    {
        routed_config.provider.clear();
    }
    let effective_model = requested_model.as_deref().map(|model| {
        if title_fallback_operation.is_some()
            && !routed_config.catalog_contains_model_or_variant(model)
        {
            routed_config
                .resolve_title_fallback(title_fallback_operation)
                .map(|fallback| fallback.model)
                .unwrap_or_else(|| model.to_string())
        } else if matches!(route.as_str(), "/v1/alpha/search" | "/alpha/search") {
            routed_config
                .resolve_effort_variant_model_for_search(model, requested_effort.as_deref())
        } else {
            routed_config
                .resolve_effort_variant_model(model, requested_effort.as_deref())
                .unwrap_or_else(|_| model.to_string())
        }
    });
    let mut request_record = (!management_route).then(|| {
        ClientRequestRecord::started(
            request_id.clone(),
            started_at_ms,
            request.method.clone(),
            route.clone(),
            request_protocol(route.as_str(), &request).to_string(),
            routed_config.provider.clone(),
            effective_model,
            local_key_id,
            local_key_label,
        )
    });
    if let Some(record) = request_record.as_ref()
        && let Err(error) = request_diagnostics_service.start(&routed_config, record)
    {
        tracing::warn!(%error, "failed to persist User Client request start");
    }

    let sync_relay_usage = !management_route
        && (route.starts_with("/v1/") || route == "/alpha/search")
        && route != "/v1/models"
        && !route.starts_with("/v1/models/")
        && !matches!(
            route.as_str(),
            "/v1/messages/count_tokens" | "/v1/responses/input_tokens"
        );
    let result = handle_routed_connection(
        &routed_config,
        client_content,
        user_session_service,
        usage_service,
        request_diagnostics_service,
        dashboard_service,
        provider_api_service,
        realtime_service,
        trust_service,
        model_catalog,
        update_manager,
        response_stores,
        stream,
        &request,
        route.as_str(),
        &request_id,
        public_contract,
        body_is_json,
        parsed_json_body,
        request_is_stream,
        request_record.as_mut(),
    );
    if let Err(ref error) = result
        && routed_config.org_gateway_mode
        && (error.http_code() == 401
            || error.http_code() == 403
            || crate::domain::client_policy::rejects_platform_key(error))
    {
        user_session_service.evict_org_gateway_key(&routed_config);
    }
    if sync_relay_usage {
        usage_service.request_sync(&routed_config, false);
    }
    if let Some(record) = request_record.as_mut() {
        let persistence = match result.as_ref() {
            Ok(RoutedConnectionOutcome::Succeeded(status)) => {
                request_diagnostics_service.succeed(&routed_config, record, unix_now_ms(), *status)
            }
            Ok(RoutedConnectionOutcome::Canceled(status)) => request_diagnostics_service.cancel(
                &routed_config,
                record,
                unix_now_ms(),
                Some(*status),
            ),
            Ok(RoutedConnectionOutcome::FailedAfterResponse(error))
                if error.is_downstream_disconnect() =>
            {
                request_diagnostics_service.cancel(
                    &routed_config,
                    record,
                    unix_now_ms(),
                    Some(if is_websocket_upgrade(&request) {
                        101
                    } else {
                        200
                    }),
                )
            }
            Ok(RoutedConnectionOutcome::FailedAfterResponse(error)) => request_diagnostics_service
                .fail(
                    &routed_config,
                    record,
                    error,
                    unix_now_ms(),
                    Some(if is_websocket_upgrade(&request) {
                        101
                    } else {
                        200
                    }),
                ),
            Err(error) if error.is_downstream_disconnect() => {
                request_diagnostics_service.cancel(&routed_config, record, unix_now_ms(), None)
            }
            Err(error) => {
                request_diagnostics_service.fail(&routed_config, record, error, unix_now_ms(), None)
            }
        };
        if let Err(error) = persistence {
            tracing::warn!(%error, "failed to persist User Client request completion");
        }
    }
    result.map(|_| ()).map_err(|error| {
        GatewayConnectionError::from_error(
            Some(request.method.as_str()),
            Some(route.as_str()),
            error,
        )
        .with_request_id(&request_id)
        .with_record_scope(
            (!management_route).then(|| crate::application::usage::scope(&routed_config)),
        )
    })
}

fn request_protocol(route: &str, request: &HttpRequest) -> &'static str {
    if is_websocket_upgrade(request) {
        "websocket"
    } else if route == "/v1/messages" || route.starts_with("/v1/messages/") {
        "anthropic"
    } else {
        "openai"
    }
}

pub(super) fn handle_routed_connection(
    config: &ClientServiceConfig,
    client_content: &crate::application::client_content::ClientContentUseCases,
    user_session_service: &ClientUserSessionService<'_>,
    usage_service: &crate::application::usage::ClientUsageService<'_>,
    request_diagnostics_service: &ClientRequestDiagnosticsService<'_>,
    dashboard_service: &ClientDashboardService<'_>,
    provider_api_service: &ClientProviderApiService<'_>,
    realtime_service: &ClientRealtimeService<'_>,
    trust_service: &ClientTrustService<'_>,
    model_catalog: &dyn ModelCatalogSource,
    update_manager: &UpdateManager,
    response_stores: &ResponseStoreRegistry,
    stream: &mut TcpStream,
    request: &HttpRequest,
    route: &str,
    request_id: &str,
    public_contract: std::sync::Arc<primerouter_public_api::PublicProtocolContract>,
    body_is_json: bool,
    parsed_json_body: Option<serde_json::Value>,
    request_is_stream: bool,
    mut request_record: Option<&mut ClientRequestRecord>,
) -> UserClientResult<RoutedConnectionOutcome> {
    if route.starts_with("/v1/")
        || route == "/v1beta/openai/models"
        || route.starts_with("/v1beta/openai/models/")
        || route == "/alpha/search"
    {
        if let Some(reason) = update_manager.routing_block_reason() {
            match reason {
                primerouter_update::RoutingBlockReason::PolicyCheckPending => {
                    match update_manager.routing_policy_requires_update() {
                        Ok(false) => {}
                        Ok(true) => {
                            return Err(UserClientError::new(
                                UserClientApiStatus::UpdateRequired,
                                "A required PrimeRouter update must be installed before routing requests",
                            ));
                        }
                        Err(error) => {
                            return Err(UserClientError::new(
                                UserClientApiStatus::UpdatePolicyPending,
                                "Client update policy has not been verified yet. Retry shortly",
                            )
                            .with_source(error));
                        }
                    }
                }
                primerouter_update::RoutingBlockReason::UpdateRequired => {
                    return Err(UserClientError::new(
                        UserClientApiStatus::UpdateRequired,
                        "A required PrimeRouter update must be installed before routing requests",
                    ));
                }
            }
        }
    }
    let mut emitted_error = None;

    let catalog = || user_session_service.policy_relay.current_catalog(config);
    if route.starts_with("/_primerouter/client/requests") && catalog()?.managed_by_org {
        return Err(UserClientError::new(UserClientApiStatus::RouteNotFound, "not found"));
    }
    match (request.method.as_str(), route) {
        ("GET", "/_primerouter/client/connection") => {
            write_api_ok(stream, client_dashboard_status(dashboard_service, config)?)
        }
        ("GET", "/_primerouter/client/update") => {
            // The management route has already resolved this session. Its existing
            // poll also refreshes browser retention without a separate request.
            let token = session_cookie(request).expect("authenticated management session");
            let cookie = build_session_cookie(&token, secure_request(request));
            write_api_ok_with_headers(
                stream,
                update_manager.snapshot(),
                &[("set-cookie", &cookie)],
            )
        }
        ("POST", "/_primerouter/client/update/check") => {
            let snapshot = match update_manager.check() {
                Ok(snapshot) => snapshot,
                Err(primerouter_update::UpdateError::Busy(_)) => update_manager.snapshot(),
                Err(error) => {
                    return Err(UserClientError::new(
                        UserClientApiStatus::UpdateCheckFailed,
                        error.to_string(),
                    )
                    .with_source(error));
                }
            };
            write_api_ok(stream, snapshot)
        }
        ("POST", "/_primerouter/client/update/install") => {
            let snapshot = update_manager.install().map_err(|error| {
                UserClientError::new(UserClientApiStatus::UpdateInstallFailed, error.to_string())
                    .with_source(error)
            })?;
            write_api_ok(stream, snapshot)
        }
        ("POST", "/_primerouter/client/update/preferences") => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct UpdatePreferencesRequest {
                auto_update_enabled: bool,
            }
            let preferences: UpdatePreferencesRequest = json_request(request)?;
            let snapshot = update_manager
                .set_auto_update_enabled(preferences.auto_update_enabled)
                .map_err(|error| {
                    UserClientError::new(
                        UserClientApiStatus::UpdateInstallFailed,
                        error.to_string(),
                    )
                    .with_source(error)
                })?;
            write_api_ok(stream, snapshot)
        }
        ("DELETE", "/_primerouter/client/local-data") => {
            let keys = user_session_service.history_keys(&config.user_id)?;
            response_stores.clear_for_user(
                user_session_service.runtime,
                &config.user_id,
                keys.iter().map(String::as_str),
            )?;
            usage_service.forget(&config.user_id);
            if let Err(error) = user_session_service.clear_device_data(&config.user_id) {
                response_stores.activate_user(&config.user_id)?;
                return Err(error);
            }
            let cookie = clear_session_cookie(secure_request(request));
            write_api_ok_with_headers(
                stream,
                serde_json::json!({ "cleared": true }),
                &[("set-cookie", &cookie)],
            )
        }
        ("GET", "/_primerouter/client/agent-models") => {
            let models = crate::application::desktop_tool_config::agent_models(
                user_session_service.policy_relay,
                config,
            )?;
            write_api_ok(stream, serde_json::json!({"apiKeyId": config.api_key_id, "models": models}))
        }
        ("GET", "/_primerouter/client/codex-catalog") => {
            let catalog = crate::application::model_catalog::load_codex_model_list(
                model_catalog, config, None,
            )?;
            write_api_ok(stream, serde_json::json!({"apiKeyId": config.api_key_id, "catalog": catalog}))
        }
        ("POST", "/_primerouter/client/agent-credential") => {
            let credential = user_session_service.agent_gateway_credential(config)?;
            write_api_ok(stream, serde_json::json!({ "credential": credential, "apiKeyId": config.api_key_id }))
        }
        ("GET", "/_primerouter/client/speed-modes") => write_api_ok(stream, config.speed_modes()),
        ("PUT", "/_primerouter/client/speed-modes") => {
            user_session_service.set_speed_modes(config, json_request(request)?)?;
            write_api_ok(stream, config.speed_modes())
        }
        ("GET", "/_primerouter/client/platform-routing/preview") => {
            write_api_ok(stream, dashboard_service.policy_relay.routing_preview(config))
        }
        ("GET", "/_primerouter/client/platform-routing") => {
            write_api_ok(stream, dashboard_service.platform_routing(config)?)
        }
        ("POST", "/_primerouter/client/platform-routing") => {
            let policy = json_request(request)?;
            write_api_ok(
                stream,
                dashboard_service.save_platform_routing(config, &policy)?,
            )
        }
        ("GET", "/_primerouter/client/route-options") => {
            let options = fetch_current_local_key_route_options(dashboard_service, config)?;
            write_api_ok(stream, options)
        }
        ("GET", "/_primerouter/client/policy-sync") => {
            write_api_ok(stream, dashboard_service.policy_sync_status(config))
        }
        ("POST", "/_primerouter/client/policy-sync") => {
            let status = dashboard_service.refresh_policy(config);
            if let Some(error) = status.platform_key_rejection {
                user_session_service.logout(session_cookie(request).as_deref())?;
                return Err(error);
            }
            write_api_ok(stream, status)
        }
        ("GET", "/_primerouter/client/trust") => {
            write_api_ok(stream, client_tee_trust_status(trust_service, config)?)
        }
        ("GET", "/_primerouter/client/trust/history") => {
            let query = ClientTrustReleaseHistoryQuery {
                kind: query_param(&request.path, "kind").unwrap_or_else(|| "all".to_string()),
                status: query_param(&request.path, "status"),
                page_no: u32::try_from(query_u64(&request.path, "pageNo", 1)).unwrap_or(1),
                page_size: u32::try_from(query_u64(&request.path, "pageSize", 20)).unwrap_or(20),
            };
            write_api_ok(
                stream,
                client_trust_release_history_page(trust_service, config, &query)?,
            )
        }
        ("PUT", "/_primerouter/client/trust/policy") => {
            let update: ClientTeeTrustPolicyUpdateRequest = json_request(request)?;
            write_api_ok(
                stream,
                save_client_tee_trust_policy(trust_service, config, update)?,
            )
        }
        ("GET", "/_primerouter/client/content/announcements") => write_api_ok(
            stream,
            client_content.notices(
                &config.user_id,
                &config.client_api_key,
                &query_param(&request.path, "locale").unwrap_or_else(|| "en".into()),
            ),
        ),
        ("GET", "/_primerouter/client/requests") => write_api_ok(
            stream,
            request_diagnostics_service.query(
                &crate::application::usage::scope(config),
                &ClientDiagnosticQuery {
                    page_no: query_u64(&request.path, "pageNo", 1),
                    page_size: query_u64(&request.path, "pageSize", 20),
                    keyword: query_param(&request.path, "keyword"),
                    status: query_param(&request.path, "status"),
                    endpoint: query_param(&request.path, "endpoint"),
                    local_key_id: query_param(&request.path, "localKeyId"),
                    started_from: query_param(&request.path, "startedFrom")
                        .and_then(|s| s.parse().ok()),
                    started_to: query_param(&request.path, "startedTo")
                        .and_then(|s| s.parse().ok()),
                },
            )?,
        ),
        ("GET", "/_primerouter/client/requests/options") => write_api_ok(
            stream,
            request_diagnostics_service.options(&crate::application::usage::scope(config))?,
        ),
        ("GET", path) if path.starts_with("/_primerouter/client/requests/") => {
            let suffix = path
                .strip_prefix("/_primerouter/client/requests/")
                .unwrap_or("");
            write_api_ok(
                stream,
                request_diagnostics_service
                    .get(&crate::application::usage::scope(config), suffix)?,
            )
        }
        ("GET", "/_primerouter/client/usage") => {
            let filters = [
                "keyword",
                "status",
                "llmProviderId",
                "apiKeyId",
                "channelId",
                "model",
                "serviceTier",
                "requestType",
                "routeSourceType",
                "privateSpaceId",
                "createdFrom",
                "createdTo",
            ]
            .into_iter()
            .filter_map(|key| {
                query_param(&request.path, key)
                    .filter(|value| !value.is_empty())
                    .map(|value| (key.to_owned(), value))
            })
            .collect();
            write_api_ok(
                stream,
                usage_service.list(
                    config,
                    catalog()?.workspace_model_names().as_ref(),
                    crate::domain::usage::ClientUsageQuery {
                        page_no: query_u64(&request.path, "pageNo", 1),
                        page_size: query_u64(&request.path, "pageSize", 20),
                        filters,
                        matching_model_ids: Vec::new(),
                    },
                )?,
            )
        }
        ("GET", "/_primerouter/client/instances") => {
            write_api_ok(stream, usage_service.clients(config)?)
        }
        ("GET", "/_primerouter/client/usage/options") => {
            write_api_ok(stream, usage_service.options(config, catalog()?.workspace_model_names().as_ref())?)
        }
        ("POST", "/_primerouter/client/usage/sync") => {
            let force = query_param(&request.path, "force").as_deref() == Some("true");
            usage_service.request_sync(config, force);
            write_api_ok(stream, usage_service.status(config)?)
        }
        ("GET", "/_primerouter/client/usage/sync-status") => {
            write_api_ok(stream, usage_service.status(config)?)
        }
        ("GET", route) if route.starts_with("/_primerouter/client/usage/") => {
            let id = route
                .strip_prefix("/_primerouter/client/usage/")
                .unwrap_or("");
            let refresh = query_param(&request.path, "refresh").as_deref() == Some("true");
            write_api_ok(stream, usage_service.detail(config, id, refresh, catalog()?.workspace_model_names().as_ref())?)
        }
        ("GET", "/v1/models") if is_codex_models_request(&request.path) => {
            let platform = query_param(&request.path, "platform");
            let models = crate::application::model_catalog::load_codex_model_list(
                model_catalog,
                config,
                platform.as_deref(),
            )?;
            super::response::write_conditional_json(
                stream,
                request.headers.get("if-none-match").map(String::as_str),
                &models,
            )
        }
        ("GET", "/v1/responses") if is_websocket_upgrade(request) => {
            let response_store = response_stores.for_config(config)?;
            let mut response_store =
                super::runtime::SharedResponseHistoryStore::new(response_store);
            // Do not attach TcpCompletionCancellation here: handle_responses_websocket owns
            // reading from `stream` via DownstreamWebSocketReader and wires its own reader-backed
            // CompletionCancellation so HTTP bridge cancellation never races with `stream.peek()`.
            let mut ws_config = config.clone();
            let mut on_turn_model = |provider: &str, model: &str| {
                if let Some(record) = request_record.as_deref_mut()
                    && let Err(error) =
                        request_diagnostics_service.update_target(config, record, provider, model)
                {
                    tracing::warn!(%error, "failed to update WebSocket diagnostic target");
                }
            };
            let mut refresh_model_providers =
                |ws_cfg: &mut ClientServiceConfig, model: &str, effort: Option<&str>| {
                    user_session_service.refresh_gateway_model_providers(ws_cfg, model, effort)
                };
            let outcome = handle_responses_websocket(
                provider_api_service,
                realtime_service,
                &mut ws_config,
                &mut response_store,
                request_id,
                request,
                public_contract.clone(),
                stream,
                &mut on_turn_model,
                &mut refresh_model_providers,
            )?;
            match outcome {
                ResponsesWebSocketOutcome::Succeeded => {
                    return Ok(RoutedConnectionOutcome::Succeeded(101));
                }
                ResponsesWebSocketOutcome::Canceled => {
                    return Ok(RoutedConnectionOutcome::Canceled(101));
                }
                ResponsesWebSocketOutcome::Failed(error) => {
                    emitted_error = Some(error);
                }
            }
            Ok(())
        }
        ("GET", "/v1/responses") => Err(UserClientError::new(
            UserClientApiStatus::WebSocketUpgradeRequired,
            "WebSocket upgrade required",
        )),
        _ => {
            response_stores.ensure_user_active(&config.user_id)?;
            let mut provider_request = provider_api_request_from_parsed_http(
                request_id,
                request,
                body_is_json,
                parsed_json_body,
                request_is_stream,
                public_contract.clone(),
                provider_api_service.agent_rules.snapshot(),
            )
            .with_local_loopback(!config.org_gateway_mode && stream_is_loopback(stream));
            let cancellation = super::cancellation::TcpCompletionCancellation::new(stream)
                .map_err(|error| {
                    UserClientError::new(
                        UserClientApiStatus::HttpRequestReadFailed,
                        "Could not observe the Agent connection lifetime",
                    )
                    .with_source(error)
                })?;
            let provider_api_service = &ClientProviderApiService {
                evidence_store: provider_api_service.evidence_store.clone(),
                public_protocol: provider_api_service.public_protocol,
                agent_rules: provider_api_service.agent_rules,
                trust_verifier: provider_api_service.trust_verifier,
                relay: provider_api_service.relay,
                cancellation: Some(std::sync::Arc::new(cancellation)),
                token_counter: provider_api_service.token_counter,
            };
            let route_uses_response_history = matches!(
                (request.method.as_str(), route),
                ("POST", "/v1/chat/completions") | ("POST", "/v1/messages")
            ) || (request.method == "POST"
                && (route == "/v1/responses" || route.starts_with("/v1/responses/")));
            let mut loaded_response_store = None;
            let response_snapshot = if route_uses_response_history
                && ResponseHistorySnapshot::request_references_history(&provider_request)
            {
                let response_store = response_stores.for_config(config)?;
                let snapshot = {
                    let response_store = response_store
                        .lock()
                        .map_err(|_| response_store_unavailable())?;
                    ResponseHistorySnapshot::capture_for_request(
                        &provider_request,
                        response_store.as_ref(),
                    )
                };
                loaded_response_store = Some(response_store);
                snapshot
            } else {
                ResponseHistorySnapshot::default()
            };
            match execute_provider_gateway_route_with_history_reader(
                provider_api_service,
                config,
                model_catalog,
                &response_snapshot,
                &mut provider_request,
                request.method.as_str(),
                route,
            )? {
                Some(ProviderGatewayResponse::BufferedResponsesCompatWithHistory(response)) => {
                    let response_store = match loaded_response_store {
                        Some(store) => store,
                        None => response_stores.for_config(config)?,
                    };
                    let mut response_store =
                        super::runtime::SharedResponseHistoryStore::new(response_store);
                    let response = response.store(&mut response_store);
                    write_provider_gateway_response(
                        stream,
                        &config.provider,
                        request_is_stream,
                        ProviderGatewayResponse::BufferedResponsesCompat(response),
                    )
                }
                Some(ProviderGatewayResponse::CompletionSseStream(response)) => {
                    let outcome = write_completion_sse_stream_response(stream, response)?;
                    if let Some(record) = outcome.history_record {
                        let response_store = match loaded_response_store {
                            Some(store) => store,
                            None => response_stores.for_config(config)?,
                        };
                        let mut response_store =
                            super::runtime::SharedResponseHistoryStore::new(response_store);
                        response_store.insert(record);
                    }
                    if outcome.canceled {
                        return Ok(RoutedConnectionOutcome::Canceled(200));
                    }
                    emitted_error = outcome.terminal_error;
                    Ok(())
                }
                Some(response) => write_provider_gateway_response(
                    stream,
                    &config.provider,
                    request_is_stream,
                    response,
                ),
                None => Err(UserClientError::new(
                    UserClientApiStatus::RouteNotFound,
                    "not found",
                )),
            }
        }
    }?;
    Ok(match emitted_error {
        Some(error) => RoutedConnectionOutcome::FailedAfterResponse(error),
        None => RoutedConnectionOutcome::Succeeded(200),
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClientSessionLoginRequest {
    client_api_key: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClientSessionSwitchRequest {
    user_id: String,
    api_key_id: String,
}

const CLIENT_SESSION_COOKIE: &str = "primerouter_user_session";

fn handle_health(stream: &mut TcpStream) -> UserClientResult<()> {
    write_json(
        stream,
        200,
        &HealthResponse {
            status: "ok",
            service: "primerouter-user-client",
        },
    )
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len() && openssl::memcmp::eq(left, right)
}

fn native_session(service: &ClientUserSessionService<'_>, request: &HttpRequest) -> bool {
    service.runtime.desktop_mode
        && service
            .runtime
            .desktop_capability_hash
            .as_deref()
            .is_some_and(|expected| {
                request.headers.get("x-primerouter-desktop").is_some_and(|value| {
                    let provided = sha256_hex(value);
                    constant_time_eq(provided.as_bytes(), expected.as_bytes())
                })
            })
}

fn validate_management_request(
    runtime: &crate::domain::client_config::ClientRuntimeConfig,
    request: &HttpRequest,
) -> Result<(), &'static str> {
    let require_loopback_host = bind_addr_is_loopback(&runtime.bind_addr);
    let host_header = request.headers.get("host").map(|value| value.trim());
    if require_loopback_host && !host_header.is_some_and(is_loopback_host_header) {
        return Err("management endpoint requires loopback Host header");
    }
    if matches!(
        request.method.as_str(),
        "POST" | "PUT" | "PATCH" | "DELETE"
    ) {
        if let Some(sec_fetch_site) = request.headers.get("sec-fetch-site") {
            let normalized = sec_fetch_site.trim();
            if !normalized.eq_ignore_ascii_case("same-origin")
                && !normalized.eq_ignore_ascii_case("none")
            {
                return Err("cross-site Sec-Fetch-Site rejected");
            }
        }
        if let Some(origin) = request.headers.get("origin") {
            let valid = host_header.is_some_and(|host| {
                origin_matches_host(origin, host, secure_request(request), require_loopback_host)
            });
            if !valid {
                return Err("cross-origin Origin header rejected");
            }
        }
    }
    Ok(())
}

fn bind_addr_is_loopback(bind_addr: &str) -> bool {
    let trimmed = bind_addr.trim();
    if let Ok(addr) = trimmed.parse::<std::net::SocketAddr>() {
        return addr.ip().is_loopback();
    }
    is_loopback_host_header(trimmed)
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

fn handle_session_request(
    service: &ClientUserSessionService<'_>,
    response_stores: &ResponseStoreRegistry,
    stream: &mut TcpStream,
    request: &HttpRequest,
    route: &str,
) -> UserClientResult<()> {
    match (request.method.as_str(), route) {
        ("POST", "/_primerouter/client/session") => {
            let login: ClientSessionLoginRequest = json_request(request)?;
            let created = service.login(&login.client_api_key, unix_now())?;
            response_stores.activate_user(&created.view.user_id)?;
            let cookie = build_session_cookie(&created.raw_token, secure_request(request));
            write_api_ok_with_headers(stream, created.view, &[("set-cookie", &cookie)])
        }
        ("GET", "/_primerouter/client/session") => {
            let token = session_cookie(request).ok_or_else(|| {
                UserClientError::new(
                    UserClientApiStatus::WebSessionExpired,
                    "User Client login is required",
                )
            })?;
            let now = unix_now();
            let config = match service.resolve_session(&token, now) {
                Err(error) if crate::domain::client_policy::rejects_platform_key(&error) => {
                    service.logout(Some(&token))?;
                    return Err(error);
                }
                result => result?,
            };
            let config = service.refresh_session_profile(config, now);
            let cookie = build_session_cookie(&token, secure_request(request));
            write_api_ok_with_headers(
                stream,
                session_view_from_config(&config),
                &[("set-cookie", &cookie)],
            )
        }
        ("DELETE", "/_primerouter/client/session") => {
            service.logout(session_cookie(request).as_deref())?;
            let cookie = clear_session_cookie(secure_request(request));
            write_api_ok_with_headers(
                stream,
                serde_json::json!({ "loggedOut": true }),
                &[("set-cookie", &cookie)],
            )
        }
        ("GET", "/_primerouter/client/session/users")
        | ("POST", "/_primerouter/client/session/add")
        | ("POST", "/_primerouter/client/session/switch")
        | ("DELETE", "/_primerouter/client/session/saved") => {
            let token = session_cookie(request).ok_or_else(|| UserClientError::new(
                UserClientApiStatus::WebSessionExpired, "User Client login is required",
            ))?;
            let now = unix_now();
            let current = service.resolve_session(&token, now)?;
            let desktop = native_session(service, request);
            if request.method == "GET" {
                return write_api_ok(stream, service.stored_users(&token, desktop)?);
            }
            if request.method == "DELETE" {
                let target: ClientSessionSwitchRequest = json_request(request)?;
                if current.api_key_id == target.api_key_id || !service.repository.forget_key(
                    &sha256_hex(&token), &target.user_id, &target.api_key_id, desktop,
                )? {
                    return Err(UserClientError::new(
                        UserClientApiStatus::StoredUserNotFound, "Select a saved inactive key",
                    ));
                }
                return write_api_ok(stream, serde_json::json!({ "removed": true }));
            }
            let created = if route.ends_with("/add") {
                let login: ClientSessionLoginRequest = json_request(request)?;
                service.login(&login.client_api_key, now)?
            } else {
                let target: ClientSessionSwitchRequest = json_request(request)?;
                service.switch_user(&token, desktop, &target.user_id, &target.api_key_id, now)?
            };
            response_stores.activate_user(&created.view.user_id)?;
            service.repository.rotate_session(&sha256_hex(&token), &sha256_hex(&created.raw_token), desktop)?;
            let cookie = build_session_cookie(&created.raw_token, secure_request(request));
            write_api_ok_with_headers(stream, created.view, &[("set-cookie", &cookie)])
        }
        _ => Err(UserClientError::new(
            UserClientApiStatus::RouteNotFound,
            "not found",
        )),
    }
}

fn session_cookie(request: &HttpRequest) -> Option<String> {
    request
        .headers
        .get("cookie")?
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find_map(|(name, value)| {
            (name.trim() == CLIENT_SESSION_COOKIE)
                .then(|| value.trim().to_string())
                .filter(|value| !value.is_empty())
        })
}

fn build_session_cookie(token: &str, secure: bool) -> String {
    cookie::Cookie::build((CLIENT_SESSION_COOKIE, token.to_string()))
        .http_only(true)
        .secure(secure)
        .same_site(cookie::SameSite::Strict)
        .path("/")
        // Persistent across browser restarts; local sessions have no expiry.
        .expires(cookie::time::PrimitiveDateTime::MAX.assume_utc())
        .build()
        .to_string()
}

fn clear_session_cookie(secure: bool) -> String {
    let mut cookie =
        format!("{CLIENT_SESSION_COOKIE}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0");
    if secure {
        cookie.push_str("; Secure");
    }
    cookie
}

fn secure_request(request: &HttpRequest) -> bool {
    request
        .headers
        .get("x-forwarded-proto")
        .is_some_and(|value| value.eq_ignore_ascii_case("https"))
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn unix_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn response_store_unavailable() -> UserClientError {
    UserClientError::new(
        UserClientApiStatus::ResponseStoreLockFailed,
        "response history store lock poisoned",
    )
}

pub(super) fn write_provider_gateway_response(
    stream: &mut TcpStream,
    _provider: &str,
    request_is_stream: bool,
    response: ProviderGatewayResponse,
) -> UserClientResult<()> {
    match response {
        ProviderGatewayResponse::ModelList(models) => write_json(stream, 200, &models),
        ProviderGatewayResponse::Model(model) => write_json(stream, 200, &model),
        ProviderGatewayResponse::TokenCountEstimate {
            request_id,
            estimate,
        } => primerouter_transport::http::response::write_http_response_with_headers(
            stream,
            200,
            "application/json",
            &[
                ("x-primerouter-token-count-source", "local-estimate"),
                ("x-request-id", request_id.as_str()),
            ],
            serde_json::to_string(&estimate)
                .map_err(|error| {
                    UserClientError::new(
                        UserClientApiStatus::CompletionRequestBodySerializationFailed,
                        error.to_string(),
                    )
                    .with_source(error)
                })?
                .as_bytes(),
        )
        .map_err(|error| {
            let disconnected = error.is_peer_disconnect();
            UserClientError::new(
                UserClientApiStatus::JsonUpstreamResponseWriteFailed,
                error.to_string(),
            )
            .with_response_write_failure(200, disconnected)
            .with_source(error)
        }),
        ProviderGatewayResponse::Error {
            status,
            error_type,
            code,
            message,
        } => write_openai_error(stream, status, error_type, code, message),
        ProviderGatewayResponse::BufferedRawCompat(response) => {
            write_raw_upstream_response(stream, request_is_stream, response)
        }
        ProviderGatewayResponse::BufferedChatCompletionsCompat(response) => {
            write_raw_upstream_response(stream, request_is_stream, response)
        }
        ProviderGatewayResponse::BufferedResponsesCompat(response) => {
            write_raw_upstream_response(stream, request_is_stream, response)
        }
        ProviderGatewayResponse::BufferedResponsesCompatWithHistory(_) => {
            Err(UserClientError::new(
                UserClientApiStatus::ResponseHistoryCommitRequired,
                "responses history must be committed before writing provider response",
            ))
        }
        ProviderGatewayResponse::CompletionSseStream(response) => {
            write_completion_sse_stream_response(stream, response).map(|_| ())
        }
        ProviderGatewayResponse::BufferedMessagesCompat(response) => {
            write_raw_upstream_response(stream, request_is_stream, response)
        }
    }
}

struct CompletionSseWriteOutcome {
    history_record: Option<crate::domain::response_store::StoredResponse>,
    canceled: bool,
    terminal_error: Option<UserClientError>,
}

enum CompletionSseTerminal {
    Succeeded,
    Canceled,
    Failed(UserClientError),
}

fn write_completion_sse_stream_response(
    stream: &mut TcpStream,
    response: RelayCompletionGatewaySseStream,
) -> UserClientResult<CompletionSseWriteOutcome> {
    let RelayCompletionGatewaySseStream {
        mut opened,
        inbound_operation,
        content_type,
        idle_timeout,
        keepalive,
        history_capture,
    } = response;
    let mut history_body = history_capture.as_ref().map(|_| Vec::new());
    let response_start_error =
        primerouter_transport::http::response::write_chunked_response_start_with_headers(
            stream,
            200,
            content_type,
            &[("x-request-id", &opened.request_id)],
        )
        .err();
    let mut client_disconnected = response_start_error.is_some();
    let terminal = match write_completion_sse_stream_body(
        stream,
        &mut opened,
        inbound_operation,
        idle_timeout,
        keepalive,
        &mut client_disconnected,
        history_body.as_mut(),
    ) {
        Ok(terminal) => terminal,
        Err(error) => {
            if !client_disconnected && !error.is_downstream_disconnect() {
                let body = user_client_sse_error_body(
                    inbound_operation,
                    &opened.request_id,
                    &opened.model,
                    &error,
                );
                let _ = write_chunked_response_chunk(stream, &body);
                let _ = write_chunked_response_end(stream);
            }
            if error.is_downstream_disconnect() {
                CompletionSseTerminal::Canceled
            } else {
                CompletionSseTerminal::Failed(error)
            }
        }
    };
    let terminal = match response_start_error {
        Some(error) => {
            let disconnected = error.is_peer_disconnect();
            let write_error = UserClientError::new(
                UserClientApiStatus::SseResponseWriteFailed,
                error.to_string(),
            )
            .with_response_write_failure(200, disconnected)
            .with_source(error);
            if disconnected {
                CompletionSseTerminal::Canceled
            } else {
                CompletionSseTerminal::Failed(write_error)
            }
        }
        None => terminal,
    };
    let (history_record, canceled, terminal_error) = match terminal {
        CompletionSseTerminal::Succeeded => (
            history_capture
                .and_then(|capture| capture.finish(history_body.as_deref().unwrap_or(&[]))),
            false,
            None,
        ),
        CompletionSseTerminal::Canceled => {
            opened.finalize_unreceipted_cancel(
                "Agent connection closed before terminal usage receipt",
            );
            (None, true, None)
        }
        CompletionSseTerminal::Failed(error) => {
            opened.finalize_unreceipted_error(&error);
            (None, false, Some(error))
        }
    };
    Ok(CompletionSseWriteOutcome {
        history_record,
        canceled,
        terminal_error,
    })
}

fn write_completion_sse_stream_body(
    stream: &mut TcpStream,
    opened: &mut crate::application::provider_api::RelayCompletionOpenedStream,
    inbound_operation: InboundOperation,
    idle_timeout: Duration,
    keepalive: Option<CompletionSseKeepalive>,
    client_disconnected: &mut bool,
    mut history_body: Option<&mut Vec<u8>>,
) -> UserClientResult<CompletionSseTerminal> {
    let mut payload_accumulator =
        opened
            .prefetched_payload_accumulator
            .take()
            .unwrap_or_else(|| {
                RelayCompletionPayloadAccumulator::streaming()
                    .with_agent_context(&opened.agent_context)
                    .with_request_id(&opened.request_id)
                    .with_anthropic(inbound_operation == InboundOperation::ClaudeMessages)
            });
    let mut claude_keepalive_state = ClaudeKeepaliveState::default();
    let mut last_relay_frame_at = Instant::now();
    for bytes in std::mem::take(&mut opened.prefetched_body_chunks) {
        if let Some(history_body) = history_body.as_deref_mut() {
            history_body.extend_from_slice(&bytes);
        }
        if keepalive == Some(CompletionSseKeepalive::ClaudeCodeNoop) {
            claude_keepalive_state.observe(&bytes);
        }
        write_chunked_response_chunk_if_connected(stream, &bytes, client_disconnected);
    }
    if let Some(error) = opened.prefetched_error.take() {
        let body =
            remote_sse_error_body(inbound_operation, &opened.request_id, &opened.model, &error);
        write_chunked_response_chunk_if_connected(stream, &body, client_disconnected);
        write_chunked_response_end_if_connected(stream, client_disconnected);
        return Ok(CompletionSseTerminal::Failed(
            UserClientError::from_relay_error(Some(error.clone()), error.message().to_string()),
        ));
    }
    if let Some(receipt_json) = opened.prefetched_receipt_json.take() {
        return finish_completion_sse_receipt(
            stream,
            opened,
            inbound_operation,
            &mut payload_accumulator,
            &mut history_body,
            client_disconnected,
            &receipt_json,
        );
    }
    for chunk in std::mem::take(&mut opened.initial_chunks) {
        if let Some(payload) = chunk.payload.as_ref() {
            let payload = opened
                .session
                .decrypt_attested_worker_json(payload)
                .map_err(|error| {
                    UserClientError::new(
                        UserClientApiStatus::InitialStreamingCompletionPayloadDecryptFailed,
                        error.to_string(),
                    )
                    .with_source(error)
                })?;
            let bytes = payload_accumulator.observe_payload(&payload)?;
            if let Some(history_body) = history_body.as_deref_mut() {
                history_body.extend_from_slice(&bytes);
            }
            if keepalive == Some(CompletionSseKeepalive::ClaudeCodeNoop) {
                claude_keepalive_state.observe(&bytes);
            }
            write_chunked_response_chunk_if_connected(stream, &bytes, client_disconnected);
        }
        if let Some(receipt_json) = chunk.usage_receipt_json.as_deref() {
            return finish_completion_sse_receipt(
                stream,
                opened,
                inbound_operation,
                &mut payload_accumulator,
                &mut history_body,
                client_disconnected,
                receipt_json,
            );
        }
    }
    loop {
        if *client_disconnected {
            opened.relay_stream.cancel();
            let drain_deadline = Instant::now() + Duration::from_secs(3);
            while let Some(remaining) = drain_deadline.checked_duration_since(Instant::now())
                && !remaining.is_zero()
            {
                match opened.relay_stream.recv_frame_or_timeout(remaining) {
                    Ok(RelayCompletionFrameRead::Frame(frame)) => {
                        if let Some(receipt_json) = frame.usage_receipt_json.as_deref() {
                            let _ = opened.accept_receipt(receipt_json);
                            break;
                        }
                    }
                    Ok(RelayCompletionFrameRead::Timeout)
                    | Ok(RelayCompletionFrameRead::Closed)
                    | Err(_) => break,
                }
            }
            return Err(UserClientError::new(
                UserClientApiStatus::SseResponseWriteFailed,
                "Agent connection closed; stopped Completion delivery recovery",
            )
            .with_response_write_failure(200, true));
        }
        let wait_timeout = keepalive
            .map(|_| crate::application::provider_api::OPENAI_SSE_KEEPALIVE_INTERVAL)
            .unwrap_or(idle_timeout);
        match opened.relay_stream.recv_frame_or_timeout(wait_timeout)? {
            RelayCompletionFrameRead::Frame(frame) => {
                last_relay_frame_at = Instant::now();
                match frame.kind {
                    RelayCompletionFrameKind::ResponseHandshake => {}
                    RelayCompletionFrameKind::ResponseChunk => {
                        if let Some(payload) = frame.payload.as_ref() {
                            let payload = opened
                                .session
                                .decrypt_attested_worker_json(payload)
                                .map_err(|error| {
                                    UserClientError::new(
                                        UserClientApiStatus::StreamingCompletionPayloadDecryptFailed,
                                        error.to_string(),
                                    ).with_source(error)
                                })?;
                            let bytes = payload_accumulator.observe_payload(&payload)?;
                            if let Some(history_body) = history_body.as_deref_mut() {
                                history_body.extend_from_slice(&bytes);
                            }
                            if keepalive == Some(CompletionSseKeepalive::ClaudeCodeNoop) {
                                claude_keepalive_state.observe(&bytes);
                            }
                            write_chunked_response_chunk_if_connected(
                                stream,
                                &bytes,
                                client_disconnected,
                            );
                        }
                        if let Some(receipt_json) = frame.usage_receipt_json.as_deref() {
                            return finish_completion_sse_receipt(
                                stream,
                                opened,
                                inbound_operation,
                                &mut payload_accumulator,
                                &mut history_body,
                                client_disconnected,
                                receipt_json,
                            );
                        }
                    }
                    RelayCompletionFrameKind::Error => {
                        let (body, error) = match frame.remote_error.as_ref() {
                            Some(error) => (
                                remote_sse_error_body(
                                    inbound_operation,
                                    &opened.request_id,
                                    &opened.model,
                                    error,
                                ),
                                UserClientError::from_relay_error(
                                    Some(error.clone()),
                                    error.message().to_string(),
                                ),
                            ),
                            None => (
                                local_sse_error_body(
                                    inbound_operation,
                                    &opened.request_id,
                                    &opened.model,
                                    UserClientApiStatus::CompletionErrorIdentityMissing,
                                ),
                                UserClientError::new(
                                    UserClientApiStatus::CompletionErrorIdentityMissing,
                                    "Relay completion error frame did not include an error identity",
                                ),
                            ),
                        };
                        write_chunked_response_chunk_if_connected(
                            stream,
                            &body,
                            client_disconnected,
                        );
                        write_chunked_response_end_if_connected(stream, client_disconnected);
                        return Ok(CompletionSseTerminal::Failed(error));
                    }
                    _ => {}
                }
            }
            RelayCompletionFrameRead::Timeout => {
                if last_relay_frame_at.elapsed() >= idle_timeout
                    && !opened.relay_stream.is_recovering()
                {
                    return Err(UserClientError::new(
                        UserClientApiStatus::CompletionStreamIdleTimedOut,
                        format!(
                            "completion relay stream timed out waiting for next frame after {}s",
                            idle_timeout.as_secs()
                        ),
                    ));
                }
                if let Some(bytes) = keepalive.and_then(|mode| match mode {
                    CompletionSseKeepalive::OpenAiComment => Some(b":\n\n".to_vec()),
                    CompletionSseKeepalive::ClaudeCodeNoop => {
                        claude_keepalive_state.keepalive_event()
                    }
                }) {
                    write_chunked_response_chunk_if_connected(stream, &bytes, client_disconnected);
                }
            }
            RelayCompletionFrameRead::Closed => break,
        }
    }
    let body = local_sse_error_body(
        inbound_operation,
        &opened.request_id,
        &opened.model,
        UserClientApiStatus::CompletionStreamClosed,
    );
    write_chunked_response_chunk_if_connected(stream, &body, client_disconnected);
    write_chunked_response_end_if_connected(stream, client_disconnected);
    Ok(CompletionSseTerminal::Failed(UserClientError::new(
        UserClientApiStatus::CompletionStreamClosed,
        "Relay completion stream closed before a terminal receipt",
    )))
}

#[allow(clippy::too_many_arguments)]
fn finish_completion_sse_receipt(
    stream: &mut TcpStream,
    opened: &mut crate::application::provider_api::RelayCompletionOpenedStream,
    inbound_operation: InboundOperation,
    payload_accumulator: &mut RelayCompletionPayloadAccumulator,
    history_body: &mut Option<&mut Vec<u8>>,
    client_disconnected: &mut bool,
    receipt_json: &str,
) -> UserClientResult<CompletionSseTerminal> {
    let outcome = opened.accept_receipt(receipt_json)?;
    if outcome.status == primerouter_trust::UsageReceiptOutcomeStatus::Completed {
        payload_accumulator.ensure_metadata_complete()?;
        flush_directory_response_tail(
            stream,
            payload_accumulator,
            history_body,
            client_disconnected,
        )?;
        write_chunked_response_end_if_connected(stream, client_disconnected);
        return Ok(CompletionSseTerminal::Succeeded);
    }
    let terminal = completion_receipt_terminal(outcome)?;
    if let CompletionSseTerminal::Failed(ref error) = terminal
        && !*client_disconnected
    {
        let withheld = payload_accumulator
            .take_withheld_failure_tail()
            .ok()
            .flatten();
        if let Some(body) = withheld {
            write_chunked_response_chunk_if_connected(stream, &body, client_disconnected);
        } else {
            let body = user_client_sse_error_body(
                inbound_operation,
                &opened.request_id,
                &opened.model,
                error,
            );
            write_chunked_response_chunk_if_connected(stream, &body, client_disconnected);
        }
    }
    write_chunked_response_end_if_connected(stream, client_disconnected);
    Ok(terminal)
}

fn completion_receipt_terminal(
    outcome: primerouter_trust::UsageReceiptOutcome,
) -> UserClientResult<CompletionSseTerminal> {
    match outcome.status {
        primerouter_trust::UsageReceiptOutcomeStatus::Completed => {
            Ok(CompletionSseTerminal::Succeeded)
        }
        primerouter_trust::UsageReceiptOutcomeStatus::Cancelled => {
            Ok(CompletionSseTerminal::Canceled)
        }
        primerouter_trust::UsageReceiptOutcomeStatus::Failed
        | primerouter_trust::UsageReceiptOutcomeStatus::Incomplete => {
            let identity =
                crate::application::provider_api::usage_receipt_error_identity(&outcome)?;
            Ok(CompletionSseTerminal::Failed(
                UserClientError::from_relay_error(
                    Some(identity.clone()),
                    identity.message().to_string(),
                ),
            ))
        }
    }
}

fn flush_directory_response_tail(
    stream: &mut TcpStream,
    accumulator: &mut RelayCompletionPayloadAccumulator,
    history: &mut Option<&mut Vec<u8>>,
    disconnected: &mut bool,
) -> UserClientResult<()> {
    let bytes = accumulator.finish_stream()?;
    if let Some(history) = history.as_deref_mut() {
        history.extend_from_slice(&bytes);
    }
    if !bytes.is_empty() {
        write_chunked_response_chunk_if_connected(stream, &bytes, disconnected);
    }
    Ok(())
}

#[derive(Default)]
struct ClaudeKeepaliveState {
    buffer: Vec<u8>,
    active_block: Option<(u64, &'static str, &'static str)>,
}

impl ClaudeKeepaliveState {
    fn observe(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
        while let Some((event, consumed)) =
            crate::application::provider_api::next_completion_sse_event(&self.buffer)
        {
            self.observe_event(&event);
            self.buffer.drain(..consumed);
        }
    }

    fn keepalive_event(&self) -> Option<Vec<u8>> {
        if !self.buffer.is_empty() {
            return None;
        }
        if let Some((index, delta_type, field)) = self.active_block {
            return Some(
                format!(
                    "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":{index},\"delta\":{{\"type\":\"{delta_type}\",\"{field}\":\"\"}}}}\n\n"
                )
                .into_bytes(),
            );
        }
        Some(b"event: ping\ndata: {\"type\":\"ping\"}\n\n".to_vec())
    }

    fn observe_event(&mut self, event: &[u8]) {
        let text = String::from_utf8_lossy(event);
        let data = text
            .lines()
            .filter_map(|line| line.strip_prefix("data:").map(str::trim_start))
            .collect::<Vec<_>>()
            .join("\n");
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&data) else {
            return;
        };
        let event_type = value.get("type").and_then(serde_json::Value::as_str);
        let index = value
            .get("index")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        match event_type {
            Some("content_block_start") => {
                self.active_block = match value
                    .pointer("/content_block/type")
                    .and_then(serde_json::Value::as_str)
                {
                    Some("text") => Some((index, "text_delta", "text")),
                    Some("tool_use") => Some((index, "input_json_delta", "partial_json")),
                    Some("thinking") => Some((index, "thinking_delta", "thinking")),
                    _ => None,
                };
            }
            Some("content_block_delta") => {
                self.active_block = match value
                    .pointer("/delta/type")
                    .and_then(serde_json::Value::as_str)
                {
                    Some("text_delta") => Some((index, "text_delta", "text")),
                    Some("input_json_delta") => Some((index, "input_json_delta", "partial_json")),
                    Some("thinking_delta") => Some((index, "thinking_delta", "thinking")),
                    _ => self.active_block,
                };
            }
            Some("content_block_stop")
                if self
                    .active_block
                    .is_some_and(|(active, _, _)| active == index) =>
            {
                self.active_block = None;
            }
            Some("message_stop" | "error") => self.active_block = None,
            _ => {}
        }
    }
}

fn write_chunked_response_chunk_if_connected(
    stream: &mut TcpStream,
    bytes: &[u8],
    client_disconnected: &mut bool,
) {
    if *client_disconnected {
        return;
    }
    if write_chunked_response_chunk(stream, bytes).is_err() {
        *client_disconnected = true;
    }
}

fn write_chunked_response_end_if_connected(stream: &mut TcpStream, client_disconnected: &mut bool) {
    if *client_disconnected {
        return;
    }
    if write_chunked_response_end(stream).is_err() {
        *client_disconnected = true;
    }
}

fn user_client_sse_error_body(
    inbound_operation: InboundOperation,
    response_id: &str,
    model: &str,
    error: &UserClientError,
) -> Vec<u8> {
    completion_sse_error_body(
        inbound_operation,
        response_id,
        model,
        error.safe_message(),
        error.error_code(),
        error.biz_code(),
        error.http_code(),
    )
}

fn local_sse_error_body(
    inbound_operation: InboundOperation,
    response_id: &str,
    model: &str,
    status: UserClientApiStatus,
) -> Vec<u8> {
    completion_sse_error_body(
        inbound_operation,
        response_id,
        model,
        status.message(),
        status.error_code(),
        status.biz_code(),
        status.http_code(),
    )
}

fn remote_sse_error_body(
    inbound_operation: InboundOperation,
    response_id: &str,
    model: &str,
    error: &RemoteErrorIdentity,
) -> Vec<u8> {
    completion_sse_error_body(
        inbound_operation,
        response_id,
        model,
        error.message(),
        error.error_code(),
        error.biz_code(),
        error.http_code(),
    )
}

pub(super) fn completion_sse_error_body(
    inbound_operation: InboundOperation,
    response_id: &str,
    model: &str,
    _message: &str,
    _error_code: &str,
    biz_code: i32,
    http_code: u16,
) -> Vec<u8> {
    let error = crate::domain::provider_error::ProviderError::internal(biz_code, http_code);
    let error_type = if inbound_operation == InboundOperation::ClaudeMessages {
        error.anthropic_type
    } else {
        error.openai_type
    };
    let message =
        crate::application::provider_error::message_with_request_id(error.message, response_id);
    let message = message.as_str();
    let code = error.code;
    match inbound_operation {
        InboundOperation::OpenAiResponses => {
            responses_failed_stream_body(response_id, Some(model), error_type, code, message)
                .unwrap_or_else(|_| openai_sse_error_body(message, error_type, code, response_id))
        }
        InboundOperation::ClaudeMessages => {
            anthropic_sse_error_body(message, error_type, code, response_id)
        }
        _ => openai_sse_error_body(message, error_type, code, response_id),
    }
}

fn anthropic_sse_error_body(
    message: &str,
    error_type: &str,
    code: &str,
    request_id: &str,
) -> Vec<u8> {
    let payload = serde_json::json!({
        "type": "error",
        "error": {
            "type": error_type,
            "message": message,
            "code": code,
        }
        , "request_id": request_id
    });
    format!("event: error\ndata: {payload}\n\n").into_bytes()
}

fn openai_sse_error_body(message: &str, error_type: &str, code: &str, request_id: &str) -> Vec<u8> {
    let payload = serde_json::json!({
        "error": {
            "message": message,
            "type": error_type,
            "code": code,
        }
        , "request_id": request_id
    });
    format!("data: {payload}\n\n").into_bytes()
}

pub(crate) fn stream_is_loopback(stream: &TcpStream) -> bool {
    stream.peer_addr().is_ok_and(|addr| match addr.ip() {
        std::net::IpAddr::V4(v4) => v4.is_loopback(),
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    })
}

pub(crate) fn provider_api_request_from_http<'a>(
    request_id: &str,
    request: &'a HttpRequest,
) -> ProviderApiRequest<'a> {
    let body_is_json = request_is_json(request);
    let json_body = request_json_body(request, body_is_json);
    let request_is_stream = json_body.as_ref().is_some_and(request_json_stream_flag);
    let provider_request = ProviderApiRequest::new(
        request_id,
        request
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), value.clone())),
        &request.body,
        json_body,
        body_is_json,
    );
    if request_is_stream {
        provider_request.with_request_type(RelayRequestType::Stream)
    } else {
        provider_request
    }
}

fn provider_api_request_from_parsed_http<'a>(
    request_id: &str,
    request: &'a HttpRequest,
    body_is_json: bool,
    json_body: Option<serde_json::Value>,
    request_is_stream: bool,
    public_contract: std::sync::Arc<primerouter_public_api::PublicProtocolContract>,
    agent_rules: std::sync::Arc<primerouter_agent_context::rules::AgentRuleDocument>,
) -> ProviderApiRequest<'a> {
    let provider_request = ProviderApiRequest::new_with_rules(
        request_id,
        request
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), value.clone())),
        &request.body,
        json_body,
        body_is_json,
        agent_rules,
    )
    .with_public_contract(public_contract);
    if request_is_stream {
        provider_request.with_request_type(RelayRequestType::Stream)
    } else {
        provider_request
    }
}

fn request_json_body(request: &HttpRequest, body_is_json: bool) -> Option<serde_json::Value> {
    if request.body.is_empty() || !body_is_json {
        return None;
    }
    serde_json::from_slice(&request.body).ok()
}

fn request_is_json(request: &HttpRequest) -> bool {
    request
        .headers
        .get("content-type")
        .map(|value| value.to_ascii_lowercase())
        .map(|value| {
            let media_type = value.split(';').next().unwrap_or("").trim();
            media_type == "application/json" || media_type.ends_with("+json")
        })
        .unwrap_or(false)
}

fn request_api_key(request: &HttpRequest, provider_hint: Option<&str>) -> Option<String> {
    let bearer = || {
        request
            .headers
            .get("authorization")
            .and_then(|value| {
                let value = value.trim_start();
                let (scheme, token) = value.split_once(char::is_whitespace)?;
                scheme.eq_ignore_ascii_case("bearer").then_some(token)
            })
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let x_api_key = || {
        request
            .headers
            .get("x-api-key")
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };

    if provider_hint.is_some_and(|provider| provider.eq_ignore_ascii_case("anthropic")) {
        x_api_key().or_else(bearer)
    } else {
        bearer().or_else(x_api_key)
    }
}

fn is_codex_models_request(path: &str) -> bool {
    match query_param(path, "format").as_deref() {
        Some("codex") => true,
        Some(_) => false,
        None => query_param(path, "client_version")
            .as_deref()
            .is_some_and(|version| !version.trim().is_empty()),
    }
}

fn requested_model_hint(
    request: &HttpRequest,
    parsed_body: Option<&serde_json::Value>,
) -> Option<String> {
    query_param(&request.path, "model").or_else(|| request_json_model(parsed_body))
}

fn requested_effort_hint(parsed_body: Option<&serde_json::Value>, route: &str) -> Option<String> {
    let value = parsed_body?;
    let operation = match route {
        "/v1/responses/input_tokens" => InboundOperation::OpenAiResponsesInputTokens,
        route if route == "/v1/responses" || route.starts_with("/v1/responses/") => {
            InboundOperation::OpenAiResponses
        }
        "/v1/chat/completions" => InboundOperation::OpenAiChatCompletions,
        "/v1/messages" => InboundOperation::ClaudeMessages,
        "/v1/messages/count_tokens" => InboundOperation::ClaudeCountTokens,
        "/v1/alpha/search" | "/alpha/search" => InboundOperation::OpenAiAlphaSearch,
        _ => return None,
    };
    crate::application::provider_api::expansion_reasoning_effort(operation, value)
        .ok()
        .flatten()
}

fn route_title_fallback_operation(
    request: &HttpRequest,
    parsed_body: Option<&serde_json::Value>,
    route: &str,
) -> Option<InboundOperation> {
    if request.method != "POST" {
        return None;
    }
    let value = parsed_body?;
    let operation = match route {
        route if route == "/v1/responses" || route.starts_with("/v1/responses/") => {
            InboundOperation::OpenAiResponses
        }
        "/v1/messages" => InboundOperation::ClaudeMessages,
        _ => return None,
    };
    crate::application::provider_api::is_background_title_request(operation, value)
        .then_some(operation)
}

fn query_u64(path: &str, key: &str, default: u64) -> u64 {
    query_param(path, key)
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(default)
}

fn request_json_model(parsed_body: Option<&serde_json::Value>) -> Option<String> {
    parsed_body.and_then(|value| {
        value
            .get("model")
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
    })
}

pub(super) fn json_request<T: DeserializeOwned>(request: &HttpRequest) -> UserClientResult<T> {
    if !request_is_json(request) {
        return Err(UserClientError::new(
            UserClientApiStatus::RequestContentTypeRequired,
            "Content-Type: application/json is required",
        ));
    }
    serde_json::from_slice::<T>(&request.body).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::ManagementRequestBodyJsonInvalid,
            error.to_string(),
        )
        .with_source(error)
    })
}
