use super::*;
use crate::domain::completion_request::CompletionRequest;
use primerouter_compat_contract::ws::{
    BindingKind, OpaqueWsHandshakeState, PreferredBinding, ResponsesRoute,
};
use primerouter_error_contract::ErrorCause;

pub(super) struct OpenAiResponsesWebSocketRequest<'a> {
    pub(super) worker_config: &'a AttestedWorkerConfig,
    pub(super) relay_channel: &'a Channel,
    pub(super) route: ResponsesRoute,
    pub(super) completion_request: &'a mut CompletionRequest,
}

mod connection;
mod driver;
pub(super) mod errors;
mod lifecycle;
mod policy;
mod pool;
pub(super) mod session;
mod stream;
mod turn;

use self::connection::*;
use self::driver::ResponsesWebSocketIo;
use self::errors::*;
use self::lifecycle::*;
use self::policy::*;
use self::pool::*;
use self::session::*;
use self::stream::*;
use self::turn::*;

pub(super) enum WebSocketDelivery {
    Buffered(UpstreamCompletion),
    Streaming(UpstreamCompletionStream),
}

pub(super) async fn post_codex_responses_websocket_with_retry(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: OpenAiResponsesWebSocketRequest<'_>,
) -> Result<UpstreamCompletion, OpenAiResponsesWsError> {
    match codex_delivery_with_retry(http_client, credential, request, false).await? {
        WebSocketDelivery::Buffered(value) => Ok(value),
        WebSocketDelivery::Streaming(_) => unreachable!("buffered WebSocket operation"),
    }
}

pub(super) async fn post_codex_responses_websocket_stream_with_retry(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: OpenAiResponsesWebSocketRequest<'_>,
) -> Result<UpstreamCompletionStream, OpenAiResponsesWsError> {
    match codex_delivery_with_retry(http_client, credential, request, true).await? {
        WebSocketDelivery::Streaming(value) => Ok(value),
        WebSocketDelivery::Buffered(_) => unreachable!("streaming WebSocket operation"),
    }
}

pub(super) fn close_failed_ws_attempt_before_retry(
    request: &CompletionRequest,
    error: &OpenAiResponsesWsError,
) {
    let http_status = error
        .http_status
        .or_else(|| error.source_error.as_deref().and_then(|e| e.upstream_status_code()));
    let error_kind = error
        .upstream_code
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            error
                .source_error
                .as_deref()
                .and_then(|e| e.upstream_code().filter(|s| !s.trim().is_empty()))
        })
        .or_else(|| error.source_error.as_deref().map(|e| e.error_code()))
        .or_else(|| error.failure.map(|f| f.error_code()))
        .unwrap_or("websocket_retry_error");
    crate::infrastructure::compat_session::on_attempt_failed_before_retry(
        request,
        TargetTransportKind::WebSocket,
        http_status,
        error_kind,
    );
}

async fn codex_delivery_with_retry(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: OpenAiResponsesWebSocketRequest<'_>,
    streaming: bool,
) -> Result<WebSocketDelivery, OpenAiResponsesWsError> {
    let runtime = crate::domain::worker_runtime_policy::current()?;
    let OpenAiResponsesWebSocketRequest {
        worker_config,
        relay_channel,
        route,
        completion_request,
    } = request;
    let max_retries = runtime.document.network_route.codex_ws_retry_budget.min(1);
    for retry in 0..=max_retries {
        match post_openai_responses_websocket_phase(
            worker_config,
            relay_channel,
            http_client,
            credential,
            route,
            completion_request,
            retry > 0,
            streaming,
        )
        .await
        {
            Ok(value) => return Ok(value),
            Err(error) => {
                let do_retry = error.http_status != Some(426)
                    && error.can_recover_via_http()
                    && retry < max_retries
                    && !error.source_error.as_deref().is_some_and(|source| {
                        matches!(source, AttestedWorkerError::RemoteRejected { .. })
                    });
                if let Some(source) = error.source_error.as_deref() {
                    crate::application::observation::failure("upstream.websocket.attempt", source);
                }
                tracing::info!(
                    name: "worker.observation",
                    target: crate::application::observation::TARGET,
                    observation = "retry_decision",
                    stage = "upstream.websocket.attempt",
                    retry = do_retry,
                    websocket_attempt = retry + 1,
                    http_status = error.http_status.map(u64::from),
                    error = %error.reason_with_metadata(),
                    "Responses WebSocket attempt ended before output"
                );
                if !do_retry {
                    return Err(error);
                }
                close_failed_ws_attempt_before_retry(completion_request, &error);
                tokio::time::sleep(Duration::from_millis(
                    runtime.document.network_route.codex_ws_retry_delay_ms,
                ))
                .await;
            }
        }
    }
    unreachable!("bounded retry loop returns on its final attempt")
}

pub(super) async fn post_openai_responses_websocket(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: OpenAiResponsesWebSocketRequest<'_>,
) -> Result<UpstreamCompletion, OpenAiResponsesWsError> {
    let OpenAiResponsesWebSocketRequest {
        worker_config,
        relay_channel,
        route,
        completion_request,
    } = request;
    match post_openai_responses_websocket_phase(
        worker_config,
        relay_channel,
        http_client,
        credential,
        route,
        completion_request,
        false,
        false,
    )
    .await?
    {
        WebSocketDelivery::Buffered(value) => Ok(value),
        WebSocketDelivery::Streaming(_) => unreachable!("buffered WebSocket operation"),
    }
}

#[allow(clippy::too_many_arguments)]
async fn post_openai_responses_websocket_phase(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    route: ResponsesRoute,
    completion_request: &mut CompletionRequest,
    retry: bool,
    streaming: bool,
) -> Result<WebSocketDelivery, OpenAiResponsesWsError> {
    let ws_url = endpoints::request_url(completion_request, AuxiliaryOperation::ResponsesWebSocket)
        .map_err(|error| {
            OpenAiResponsesWsError::attested_worker(
                "build OpenAI responses websocket URL",
                error,
                false,
            )
        })?;
    http_client.validate_endpoint(&ws_url).map_err(|error| {
        OpenAiResponsesWsError::attested_worker(
            "authorize pooled Responses websocket",
            error,
            false,
        )
    })?;

    let stream_requested = source_stream_requested(completion_request);
    let compiled = crate::infrastructure::provider::dispatch::compile_upstream_request(
        worker_config,
        relay_channel,
        credential,
        completion_request,
        TargetTransportKind::WebSocket,
        streaming || matches!(route, ResponsesRoute::ChatGptCodexBackend),
        false,
        Some(ws_url.clone()),
        None,
    )
    .await
    .map_err(|error| {
        OpenAiResponsesWsError::attested_worker(
            "compile OpenAI responses websocket payload",
            error,
            false,
        )
    })?;

    let mut runtime_policy = OpenAiResponsesWsRuntimePolicy::default();
    if matches!(route, ResponsesRoute::ChatGptCodexBackend) {
        // Native setup needs a selected full request and matching handshake.
        // Anonymous transport preconnects cannot establish that preparation.
        runtime_policy.prewarm_enabled = false;
    }
    let transport_profile = transport_profile_for_compiled(route, &compiled, completion_request)?;
    let (headers, handshake_state, pool_key, session_key, preferred_conn, force_new_conn) =
        prepare_ws_connection_plan(
            route,
            &ws_url,
            &compiled,
            &compiled.outbound.body,
            credential,
            http_client,
            &transport_profile,
            completion_request,
            retry,
        )
        .await?;

    let tap = crate::ports::execution_tap::Tap::for_request(completion_request);
    tap.json("upstream-websocket-headers", || tap.headers(&headers));
    completion_request
        .observed_upstream
        .recorder()
        .begin_upstream_call();
    let mut lease = openai_responses_ws_pool()
        .acquire(
            http_client,
            pool_key,
            ws_url.clone(),
            headers,
            handshake_state,
            transport_profile.clone(),
            preferred_conn,
            force_new_conn,
            runtime_policy,
        )
        .await
        .map_err(|error| {
            let failure = OpenAiResponsesWsError::acquire(
                completion_request,
                credential,
                connect_operation(route),
                error,
            );
            if let Some(source) = failure.source_error.as_deref() {
                completion_request
                    .observed_upstream
                    .recorder()
                    .record_upstream_failure(source);
            }
            failure
        })?;

    lease
        .network
        .register(&completion_request.observed_upstream);
    match run_delivery(
        &mut lease,
        http_client,
        route,
        credential,
        compiled.outbound.body.clone(),
        retry,
        stream_requested,
        completion_request,
        streaming,
    )
    .await
    {
        Ok(delivery) => {
            finish_delivery(
                lease,
                delivery,
                http_client,
                credential,
                completion_request,
                session_key,
            )
            .await
        }
        Err(error) => {
            lease.release(false).await;
            let channel = match route {
                ResponsesRoute::ChatGptCodexBackend => ChannelKind::Codex,
                ResponsesRoute::OpenAiPlatform => ChannelKind::ApiKey,
            };
            let retry_compiled_and_body = match error.continuation_error {
                Some(continuation_error) => {
                    if retry_openai_body_after_ws_continuation_error(
                        completion_request,
                        channel,
                        continuation_error,
                        &compiled.outbound.body,
                    )?
                    .is_some()
                    {
                        close_failed_ws_attempt_before_retry(completion_request, &error);
                        let retry_compiled =
                            crate::infrastructure::provider::dispatch::compile_upstream_request(
                                worker_config,
                                relay_channel,
                                credential,
                                completion_request,
                                TargetTransportKind::WebSocket,
                                streaming || matches!(route, ResponsesRoute::ChatGptCodexBackend),
                                false,
                                Some(ws_url.clone()),
                                None,
                            )
                            .await?;
                        retry_openai_body_after_ws_continuation_error(
                            completion_request,
                            channel,
                            continuation_error,
                            &retry_compiled.outbound.body,
                        )?
                        .map(|recovered_body| (retry_compiled, recovered_body))
                    } else {
                        None
                    }
                }
                None => None,
            };
            if let Some((retry_compiled, retry_body)) = retry_compiled_and_body {
                let (
                    retry_headers,
                    retry_handshake_state,
                    retry_pool_key,
                    retry_session_key,
                    retry_preferred_conn,
                    retry_force_new,
                ) = prepare_ws_connection_plan(
                    route,
                    &ws_url,
                    &retry_compiled,
                    &retry_body,
                    credential,
                    http_client,
                    &transport_profile,
                    completion_request,
                    true,
                )
                .await?;
                completion_request
                    .observed_upstream
                    .recorder()
                    .begin_upstream_call();
                let mut retry_lease = openai_responses_ws_pool()
                    .acquire(
                        http_client,
                        retry_pool_key,
                        ws_url,
                        retry_headers,
                        retry_handshake_state,
                        transport_profile,
                        retry_preferred_conn,
                        retry_force_new,
                        runtime_policy,
                    )
                    .await
                    .map_err(|error| {
                        let failure = OpenAiResponsesWsError::acquire(
                            completion_request,
                            credential,
                            retry_connect_operation(route),
                            error,
                        );
                        if let Some(source) = failure.source_error.as_deref() {
                            completion_request
                                .observed_upstream
                                .recorder()
                                .record_upstream_failure(source);
                        }
                        failure
                    })?;
                retry_lease
                    .network
                    .register(&completion_request.observed_upstream);
                let retry_result = run_delivery(
                    &mut retry_lease,
                    http_client,
                    route,
                    credential,
                    retry_body,
                    true,
                    stream_requested,
                    completion_request,
                    streaming,
                )
                .await;
                match retry_result {
                    Ok(delivery) => {
                        return finish_delivery(
                            retry_lease,
                            delivery,
                            http_client,
                            credential,
                            completion_request,
                            retry_session_key,
                        )
                        .await;
                    }
                    Err(retry_error) => {
                        retry_lease.release(false).await;
                        return Err(retry_error);
                    }
                }
            }
            Err(error)
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
async fn prepare_ws_connection_plan(
    route: ResponsesRoute,
    ws_url: &str,
    compiled: &CompiledRequestOutput,
    body: &SourceText,
    credential: &StoredPartnerCredential,
    http_client: &UpstreamHttpClient,
    transport_profile: &UpstreamTransportFingerprint,
    completion_request: &CompletionRequest,
    retry: bool,
) -> Result<
    (
        HeaderMap,
        OpaqueWsHandshakeState,
        String,
        Option<String>,
        Option<OpenAiResponsesWsPreferredConn>,
        bool,
    ),
    OpenAiResponsesWsError,
> {
    let mut headers = ws_headers_from_compiled(route, credential, compiled, completion_request)
        .map_err(|error| {
            OpenAiResponsesWsError::attested_worker(
                "build OpenAI responses websocket headers",
                error,
                false,
            )
        })?;
    let session =
        plan_responses_ws_session(route, body.clone(), completion_request, &headers)?.plan;
    let pool_key = format!(
        "{}|{}|{}|{}",
        openai_responses_ws_pool_key(ws_url, credential, http_client, transport_profile),
        session.reuse_partition,
        configuration_identity(completion_request)?,
        if matches!(route, ResponsesRoute::ChatGptCodexBackend) {
            session
                .association_key
                .as_deref()
                .unwrap_or(completion_request.request_id())
        } else {
            ""
        },
    );
    for name in &session.remove_headers {
        if !crate::domain::fingerprint_bundle::headers::credential_header(name) {
            headers.remove(name.as_str());
        }
    }
    standard_serving::verify_no_credential_headers(&session.headers)?;
    headers.extend(headers_from_wire(&session.headers)?);
    record_image_request_content(completion_request, body)?;
    // Only a newly opened physical socket uses these selected Headers. The
    // pooled lease retains its actual original handshake for all later turns.
    let (selected_headers, handshake_state) = handshake_headers(
        route,
        ws_url,
        body,
        headers,
        &compiled.transport,
        completion_request,
        credential,
        retry,
    )?;
    let session_key = session.association_key;
    let preferred_conn = openai_responses_ws_pool()
        .preferred_conn(&pool_key, &session.preferred_bindings)
        .await;
    let idle_conn_bound_to_other_chain = match session_key.as_deref() {
        Some(session_key) => {
            openai_responses_ws_pool()
                .has_idle_conn_bound_to_other_chain(&pool_key, session_key)
                .await
        }
        None => false,
    };
    let force_new_conn =
        session.isolate_unbound_chain && preferred_conn.is_none() && idle_conn_bound_to_other_chain;
    Ok((
        selected_headers,
        handshake_state,
        pool_key,
        session_key,
        preferred_conn,
        force_new_conn,
    ))
}
