use super::*;
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::AttestedWorkerRuntimeStatus;
use primerouter_error_contract::ErrorCause;
use primerouter_transport::tls::TransportFingerprint;
use primerouter_transport::websocket::{
    WebSocketConnectError, WebSocketConnection, connect_websocket_with_timing,
};

pub(super) fn select_realtime_credential(
    partner_credentials: &dyn PartnerCredentialRepository,
    start: &AttestedWorkerRealtimeStart,
    selected_llm_provider_channel_code: &str,
    selected_partner_llm_account_key: &str,
    selected_fence: &crate::domain::credential::PartnerCredentialFence,
) -> RealtimeResult<StoredPartnerCredential> {
    // confirmed: worker must not choose fallback accounts; relay supplies the selected account.
    let selected_llm_provider_channel_code = selected_llm_provider_channel_code.trim();
    let selected_partner_llm_account_key = selected_partner_llm_account_key.trim();
    if selected_partner_llm_account_key.is_empty() {
        // confirmed: missing relay-selected account is a worker error, not a
        // attested-worker-local account selection trigger.
        return Err(AttestedWorkerError::MissingSelectedPartnerCredential {
            llm_provider_code: start.llm_provider_code.clone(),
            model: start.model.clone(),
            realtime: true,
        });
    }

    let credential = partner_credentials
        .get(selected_fence)
        // confirmed: unavailable relay-selected account is surfaced to relay;
        // worker does not choose a replacement account.
        .ok_or_else(
            || AttestedWorkerError::SelectedPartnerCredentialUnavailable {
                llm_provider_code: start.llm_provider_code.clone(),
                model: start.model.clone(),
                partner_llm_account_key: selected_partner_llm_account_key.to_string(),
                realtime: true,
            },
        )?;
    if credential.llm_provider_code != start.llm_provider_code
        || credential.channel_code != selected_llm_provider_channel_code
        || credential.partner_llm_account_key != selected_partner_llm_account_key
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeRouteCredentialIdentityMismatch,
            "validate realtime route credential",
            "credential provider, channel, or account key does not match the realtime route",
        ));
    }
    credential.require_fresh_access_token()?;
    credential.require_execution_route(
        &start.execution_route_policy,
        &start.llm_provider_code,
        &start.model,
        &start.allowed_upstream_domains,
        start.allow_byok_exact_hosts,
    )?;
    Ok(credential)
}

pub(super) async fn connect_openai_realtime(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    context: &RealtimeContext,
    url: &str,
) -> RealtimeResult<RealtimeWebSocket> {
    let subscription_responses = context.credential.auth_mode.is_codex_subscription_token()
        && attested_worker_realtime_inbound_is_responses(&context.start);
    if !subscription_responses {
        return connect_openai_realtime_once(config, relay_channel, context, url, false).await;
    }
    let network = crate::infrastructure::network_route::NetworkContext::new(
        config,
        relay_channel,
        &context.credential,
        &context.upstream_route,
        &context.start.request_id,
    )?
    .with_turn_source(context.transport_turn_id.clone())
    .with_observation_configuration(
        context.start.compatibility_bundle.get().cloned(),
        crate::domain::error_classifier::ObservationProtocol::Responses,
    );
    if network.subscription_http(url).await? {
        context
            .http_fallback
            .store(true, std::sync::atomic::Ordering::Release);
        return Ok(super::responses_http::open(
            config,
            relay_channel,
            context,
            url,
        ));
    }
    let runtime = crate::domain::worker_runtime_policy::current()?;
    let max_retries = runtime.document.network_route.codex_ws_retry_budget.min(1);
    for retry in 0..=max_retries {
        match connect_openai_realtime_once(config, relay_channel, context, url, retry > 0).await {
            Ok(socket) => {
                context
                    .http_fallback
                    .store(false, std::sync::atomic::Ordering::Release);
                return Ok(socket);
            }
            Err(error) => {
                let upgrade = matches!(
                    &error,
                    AttestedWorkerError::UpstreamHttp { status: 426, .. }
                );
                let retryable = matches!(
                    error.status(),
                    AttestedWorkerApiStatus::Transport(_)
                        | AttestedWorkerApiStatus::ProxyUnavailable
                ) || matches!(
                    error.status(),
                    AttestedWorkerApiStatus::Runtime(
                        AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketConnectFailed
                            | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketConnectTimedOut
                    )
                ) || matches!(&error, AttestedWorkerError::RemoteRejected { .. });
                if !upgrade && !retryable {
                    return Err(error);
                }
                if upgrade
                    || retry == max_retries
                    || matches!(&error, AttestedWorkerError::RemoteRejected { .. })
                {
                    context
                        .http_fallback
                        .store(true, std::sync::atomic::Ordering::Release);
                    return Ok(super::responses_http::open(
                        config,
                        relay_channel,
                        context,
                        url,
                    ));
                }
                tokio::time::sleep(Duration::from_millis(
                    runtime.document.network_route.codex_ws_retry_delay_ms,
                ))
                .await;
            }
        }
    }
    unreachable!("retry loop returns on final attempt")
}

async fn connect_openai_realtime_once(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    context: &RealtimeContext,
    url: &str,
    retry: bool,
) -> RealtimeResult<RealtimeWebSocket> {
    crate::application::observation::observe("upstream.websocket.connect", async {
        let configured = configured_responses_websocket(&context.start, &context.credential)?;
        if let Some((execution, endpoint)) = configured {
            if url != endpoint.url {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                    "bind configured Responses WebSocket URL",
                    "WebSocket destination does not match channel execution configuration",
                ));
            }
            crate::infrastructure::provider::api_key::validate_websocket_url_with_policy(
                url,
                execution.custom_endpoint,
            )?;
        }
        let mut observed_url = reqwest::Url::parse(url).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
                "observe websocket destination",
                error,
            )
        })?;
        tracing::Span::current().record("target_host", observed_url.host_str());
        tracing::Span::current().record("target_port", observed_url.port_or_known_default().map(u64::from));
        tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
            observation = "connection", stage = "upstream.websocket.connect", state = "connecting",
            target_host = observed_url.host_str(), target_port = observed_url.port_or_known_default().map(u64::from),
            route_mode = ?context.upstream_route.mode, retry,
            "Opening upstream WebSocket connection");
        let sent_model = observed_url
            .query_pairs()
            .find(|(key, _)| key == "model")
            .map(|(_, value)| value.to_string());
        observed_url.set_query(None);
        observed_url.set_fragment(None);
        let _ = observed_url.set_username("");
        let _ = observed_url.set_password(None);
        *context
            .observed_upstream
            .lock()
            .unwrap_or_else(|error| error.into_inner()) =
            Some(primerouter_trust::UsageReceiptUpstream {
                url: observed_url.to_string(),
                method: "GET".into(),
                sent_model,
                sent_service_tier: None,
                sent_speed: None,
                sent_service_tier_observed: None,
                thinking: None,
                response_received: false,
                status: None,
                execution_config_sha256: configured
                    .map(|(execution, _)| {
                        serde_json::to_vec(execution).map(|bytes| sha256_hex(&bytes))
                    })
                    .transpose()
                    .map_err(|error| {
                        AttestedWorkerError::runtime(
                            AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                            "observe Responses WebSocket execution configuration",
                            error,
                        )
                    })?,
                allowed_domains: context.credential.allowed_upstream_domains().to_vec(),
            });
        context
            .credential
            .validate_egress_route(&context.upstream_route)?;
        context
            .credential
            .validate_fingerprint(context.start.request_fingerprint.as_ref())?;
        let headers = if let Some((_, endpoint)) = configured {
            configured_responses_websocket_headers(context, endpoint)?
        } else if context.credential.auth_mode.is_codex_subscription_token() {
            if context.start.request_fingerprint.is_none() {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::RealtimeCodexFingerprintMissing,
                    "connect Codex realtime upstream",
                    "Codex request fingerprint context is required",
                ));
            }
            hyper::HeaderMap::new()
        } else {
            let mut headers = hyper::HeaderMap::new();
            apply_openai_realtime_forwarded_headers(&context.start, &mut headers)?;
            let request =
                super::receipt::realtime_receipt_request(context, &context.start.request_id);
            headers.extend(openai_platform::websocket_headers(
                &request.pinned_configuration()?,
                &context.credential.access_token,
            )?);
            headers
        };
        let stored_continuation_token = if context.credential.auth_mode.is_codex_subscription_token()
            && attested_worker_realtime_inbound_is_responses(&context.start)
        {
            context.responses_turn_state.lock().await.clone()
        } else {
            None
        };
        let (headers, native_plan) = super::preparation::handshake(
            context,
            url,
            headers,
            stored_continuation_token,
            retry,
        )?;
        let timing = primerouter_transport::tls::ConnectionTimingObserver::new(Instant::now());
        let http_client = crate::infrastructure::http_transport::UpstreamHttpClient::new(
            config,
            relay_channel.clone(),
            context.upstream_route.clone(),
            context.credential.llm_provider_id.clone(),
            context.credential.effective_proxy()?.cloned(),
        )
        .with_proxy_fence(
            context.credential.credential_registration_id(),
            context.credential.runtime_config_revision(),
        )
        .with_api_key_execution(configured.map(|(execution, _)| execution));
        let http_client = http_client.with_credential_scope(&context.credential);
        let network_context = crate::infrastructure::network_route::NetworkContext::new(
            config,
            relay_channel,
            &context.credential,
            &context.upstream_route,
            &context.start.request_id,
        )?
        .with_observation_configuration(
            context.start.compatibility_bundle.get().cloned(),
            crate::domain::error_classifier::ObservationProtocol::Responses,
        )
        .with_turn_source(context.transport_turn_id.clone());
        let network = network_context
            .begin(url, primerouter_core::relay::NetworkTransportKind::Ws)
            .await?;
        network.register(&context.observed_upstream);
        let (_, stream, diagnostics) =
            http_client.open_route_stream(url).await.map_err(|error| {
                network.failure(
                    crate::infrastructure::network_route::NetworkAttemptPhase::Connect,
                    &error,
                );
                error
            })?;
        let WebSocketConnection {
            websocket,
            response_headers,
        } = match connect_websocket_with_timing(
            url,
            headers,
            stream,
            openai_realtime_transport_profile(context)?,
            timing.clone(),
        )
        .await
        {
            Ok(connection) => connection,
            Err(error) => {
                if error
                    .status()
                    .is_some_and(|status| (300..400).contains(&status))
                {
                    let redirect_error = AttestedWorkerError::upstream_transport(
                        &context.credential.llm_provider_code,
                        primerouter_transport::error::TransportError::new(
                            primerouter_transport::error::TransportErrorCode::UpstreamRedirectBlocked,
                            format!(
                                "upstream websocket redirect HTTP {} is blocked by outbound domain policy",
                                error.status().unwrap_or_default()
                            ),
                        ),
                    );
                    network.failure(
                        crate::infrastructure::network_route::NetworkAttemptPhase::Connect,
                        &redirect_error,
                    );
                    return Err(redirect_error);
                }
                let business_status = error.status().is_some();
                let error =
                    openai_realtime_connect_error_to_attested_worker_error(context, error).await;
                if business_status {
                    network.finish(
                        primerouter_core::relay::NetworkTransportOutcome::Neutral,
                        true,
                        crate::infrastructure::network_route::NetworkAttemptPhase::Headers,
                        None,
                    );
                } else {
                    network.failure(
                        crate::infrastructure::network_route::NetworkAttemptPhase::Connect,
                        &error,
                    );
                }
                return Err(error);
            }
        };
        super::preparation::connected(context, native_plan, &config.worker_incarnation_id);
        *context
            .connection_metrics
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = diagnostics.finish_tls(timing.elapsed_millis());
        tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
            observation = "connection", stage = "upstream.websocket.connect", state = "connected",
            upstream_status_code = 101_u64,
            latency = %serde_json::json!(&*context.connection_metrics.lock().unwrap_or_else(|p| p.into_inner())),
            "Upstream WebSocket handshake completed");
        capture_openai_responses_realtime_turn_state_header(context, &response_headers).await?;
        capture_openai_realtime_rate_limit_headers(context, &response_headers).await;
        if let Some(observed) = context
            .observed_upstream
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_mut()
        {
            observed.response_received = true;
            observed.status = Some(101);
        }
        network.latency(
            context
                .connection_metrics
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .upstream_connect_millis,
        );
        Ok(
            RealtimeWebSocket { socket: Box::pin(crate::infrastructure::network_route::TrackedWebSocket::new(
                websocket,
                network_context,
                url,
                network,
            )), http_body_sender: None, attachment: diagnostics.attachment() },
        )
    })
    .await
}

fn openai_realtime_transport_profile(
    context: &RealtimeContext,
) -> RealtimeResult<TransportFingerprint> {
    if context.credential.auth_mode.is_codex_subscription_token() {
        crate::infrastructure::provider::fingerprint::codex::codex_transport_for_context(
            primerouter_compat_contract::auxiliary::AuxiliaryOperation::ResponsesWebSocket,
            Some(&context.start.model),
            context.start.request_fingerprint.as_ref(),
        )
    } else {
        openai_platform::websocket_transport()
    }
}

pub(super) async fn openai_realtime_connect_error_to_attested_worker_error(
    context: &RealtimeContext,
    error: WebSocketConnectError,
) -> AttestedWorkerError {
    let Some(status) = error.status() else {
        return openai_realtime_transport_error(
            context,
            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketConnectFailed,
            ErrorCause::source(error),
        );
    };
    capture_openai_realtime_rate_limit_headers(context, error.headers()).await;
    let body = error.body().unwrap_or_default();
    let request = realtime_receipt_request(context, &context.start.request_id);
    failure_funnel::http_error_with_label(
        Some(&request.observed_upstream),
        openai_realtime_upstream_name(&context.start, &context.credential),
        &HttpFailureContext {
            status,
            body,
            headers: error.headers(),
            auth_mode: context.credential.auth_mode,
            channel_id: &context.credential.channel_id,
            provider_code: &context.credential.llm_provider_code,
            channel_code: &context.credential.channel_code,
            model: Some(context.start.model.as_str()),
            operation: Some(AttestedWorkerProviderEndpoint::OpenAiResponses),
            cpa_error_kind: None,
            extra_headers: None,
            extra_quota_snapshot: None,
            extra_retry_after_ms: None,
            secret_to_redact: Some(context.credential.access_token.as_str()),
            raw_observed_at_transport: false,
            now_millis: now_unix_millis_best_effort(),
            pinned: context.pinned_configuration().ok(),
        },
    )
}

pub(super) fn openai_realtime_transport_error(
    context: &RealtimeContext,
    status: AttestedWorkerRuntimeStatus,
    reason: ErrorCause,
) -> AttestedWorkerError {
    match context.credential.effective_proxy() {
        Ok(Some(proxy)) => {
            AttestedWorkerError::proxy_unavailable_cause(proxy.display_name.clone(), reason)
        }
        Ok(None) => AttestedWorkerError::upstream_response_failure_cause(
            status,
            openai_realtime_upstream_name(&context.start, &context.credential),
            reason,
        ),
        Err(error) => error,
    }
}

pub(super) async fn capture_openai_responses_realtime_turn_state_header(
    context: &RealtimeContext,
    headers: &tokio_tungstenite::tungstenite::http::HeaderMap,
) -> RealtimeResult<()> {
    if !context.credential.auth_mode.is_codex_subscription_token()
        || !attested_worker_realtime_inbound_is_responses(&context.start)
    {
        return Ok(());
    }
    if context
        .start
        .request_fingerprint
        .as_ref()
        .is_some_and(|ctx| ctx.binding.mode == primerouter_compat_contract::BindingMode::Rebuild)
    {
        return Ok(());
    }
    let request = super::receipt::realtime_receipt_request(context, &context.start.request_id);
    let filtered = crate::infrastructure::provider::fingerprint::configured_response_headers(
        &request,
        primerouter_compat_contract::ProviderId::OpenAi,
        primerouter_compat_contract::ChannelKind::Codex,
        headers,
    )?;
    if let Some(token) = filtered
        .into_values()
        .map(|value| value.trim().to_string())
        .find(|value| !value.is_empty())
    {
        *context.responses_turn_state.lock().await = Some(token);
    }
    Ok(())
}

pub(super) async fn capture_openai_realtime_rate_limit_headers(
    context: &RealtimeContext,
    headers: &tokio_tungstenite::tungstenite::http::HeaderMap,
) {
    *context.upstream_response_headers.lock().await = Some(headers.clone());
    context
        .observed_upstream
        .set_response_headers(headers.clone());
    let windows = extract_quota_windows_from_headers(
        context.pinned_configuration().ok(),
        headers,
        now_unix_millis_best_effort(),
    );
    if !windows.is_empty() {
        *context.upstream_quota_windows.lock().await = windows;
    }
}

pub(super) fn apply_openai_realtime_forwarded_headers(
    start: &AttestedWorkerRealtimeStart,
    headers: &mut tokio_tungstenite::tungstenite::http::HeaderMap,
) -> RealtimeResult<()> {
    for (name, value) in start
        .upstream_headers
        .iter()
        .flat_map(|headers| headers.iter())
    {
        let normalized = name.trim().to_ascii_lowercase();
        if normalized.is_empty()
            || crate::domain::fingerprint_bundle::headers::credential_header(&normalized)
            || matches!(
                normalized.as_str(),
                "host" | "connection" | "content-length" | "transfer-encoding" | "upgrade"
            )
            || normalized.starts_with("sec-websocket-")
        {
            continue;
        }
        let Ok(name) = hyper::header::HeaderName::from_bytes(normalized.as_bytes()) else {
            continue;
        };
        headers.insert(name, HeaderValue::from_str(value.trim())?);
    }
    Ok(())
}

fn configured_responses_websocket<'a>(
    start: &'a AttestedWorkerRealtimeStart,
    credential: &StoredPartnerCredential,
) -> RealtimeResult<
    Option<(
        &'a crate::domain::api_key_execution::ApiKeyExecutionConfig,
        &'a crate::domain::api_key_execution::ApiKeyProtocolEndpoint,
    )>,
> {
    if credential.auth_mode != primerouter_trust::PartnerCredentialAuthMode::ApiKey {
        return Ok(None);
    }
    let execution = start
        .request_fingerprint
        .as_ref()
        .and_then(|context| context.execution.as_ref())
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                "select API Key Responses WebSocket endpoint",
                "channel execution configuration missing",
            )
        })?;
    crate::infrastructure::provider::api_key::validate_config(execution)?;
    Ok(Some((execution, execution.responses_websocket_endpoint()?)))
}

fn configured_responses_websocket_headers(
    context: &RealtimeContext,
    endpoint: &crate::domain::api_key_execution::ApiKeyProtocolEndpoint,
) -> RealtimeResult<hyper::HeaderMap> {
    let mut headers = hyper::HeaderMap::new();
    for (name, value) in context
        .start
        .upstream_headers
        .iter()
        .flat_map(|headers| headers.iter())
    {
        let name = name.trim().to_ascii_lowercase();
        if crate::domain::fingerprint_bundle::headers::credential_header(&name)
            || matches!(
                name.as_str(),
                "host" | "connection" | "content-length" | "transfer-encoding" | "upgrade"
            )
            || name.starts_with("sec-websocket-")
        {
            continue;
        }
        let Ok(name) = hyper::header::HeaderName::from_bytes(name.as_bytes()) else {
            continue;
        };
        headers.insert(name, HeaderValue::from_str(value.trim())?);
    }
    // The upgrade manages transport headers. Supplier credentials always replace caller credentials.
    let (name, value) = match endpoint.auth {
        crate::domain::api_key_execution::ApiKeyEndpointAuth::Bearer => (
            "authorization",
            format!("Bearer {}", context.credential.access_token),
        ),
        crate::domain::api_key_execution::ApiKeyEndpointAuth::XApiKey => {
            ("x-api-key", context.credential.access_token.clone())
        }
        crate::domain::api_key_execution::ApiKeyEndpointAuth::XGoogApiKey => {
            ("x-goog-api-key", context.credential.access_token.clone())
        }
        crate::domain::api_key_execution::ApiKeyEndpointAuth::ApiKey => {
            ("api-key", context.credential.access_token.clone())
        }
        crate::domain::api_key_execution::ApiKeyEndpointAuth::None
        | crate::domain::api_key_execution::ApiKeyEndpointAuth::CpaSidecar => {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::UpstreamHeaderInvalid,
                "authenticate configured Responses WebSocket",
                "unsupported authentication mode",
            ));
        }
    };
    headers.insert(name, HeaderValue::from_str(&value)?);
    headers
        .entry("openai-beta")
        .or_insert(HeaderValue::from_static("responses_websockets=2026-02-06"));
    Ok(headers)
}

pub(super) fn openai_realtime_url(
    start: &AttestedWorkerRealtimeStart,
    credential: &StoredPartnerCredential,
) -> RealtimeResult<String> {
    if let Some((_, endpoint)) = configured_responses_websocket(start, credential)? {
        return Ok(endpoint.url.clone());
    }
    let context = start.request_fingerprint.as_ref().ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CodexFingerprintContextMissing,
            "resolve WebSocket endpoint",
            "subscription WebSocket requires the fixed fingerprint context",
        )
    })?;
    crate::infrastructure::provider::endpoints::credential_url(
        credential,
        Some(context),
        primerouter_compat_contract::auxiliary::AuxiliaryOperation::ResponsesWebSocket,
    )
}

pub(super) fn attested_worker_realtime_inbound_is_responses(
    start: &AttestedWorkerRealtimeStart,
) -> bool {
    start.inbound_operation.is_responses_websocket()
}

pub(super) fn openai_realtime_upstream_name(
    _start: &AttestedWorkerRealtimeStart,
    credential: &StoredPartnerCredential,
) -> &'static str {
    if credential.auth_mode.is_codex_subscription_token() {
        CHATGPT_CODEX_RESPONSES_WS_UPSTREAM_NAME
    } else {
        OPENAI_RESPONSES_WS_UPSTREAM_NAME
    }
}
