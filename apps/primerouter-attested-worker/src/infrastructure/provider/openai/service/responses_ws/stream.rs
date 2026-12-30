use super::*;
use crate::domain::error_classifier::{
    extract_quota_windows_from_headers, now_unix_millis_best_effort,
};
use crate::ports::completion::CompletionStreamDelivery;
use primerouter_compat_contract::ws::WsFeedbackKind;

pub(super) enum TurnDelivery {
    Buffered(OpenAiResponsesWsTurn),
    Streaming(StreamingTurn),
}

pub(super) struct StreamingTurn {
    lifecycle: LifecycleSession,
    pending: std::collections::VecDeque<(
        String,
        crate::infrastructure::provider::error_identity::EventObservation,
    )>,
    response_id: Option<String>,
    quota_windows: Vec<crate::domain::error_classifier::QuotaWindowSnapshot>,
    tap: crate::ports::execution_tap::Tap,
    capture: crate::ports::execution_tap::TapLifecycle,
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_delivery(
    lease: &mut OpenAiResponsesWsLease,
    http_client: &UpstreamHttpClient,
    route: ResponsesRoute,
    credential: &StoredPartnerCredential,
    payload: SourceText,
    retry: bool,
    stream_requested: bool,
    request: &CompletionRequest,
    streaming: bool,
) -> Result<TurnDelivery, OpenAiResponsesWsError> {
    if !streaming {
        return openai_responses_ws_run_prepared_turn(
            lease,
            http_client,
            route,
            credential,
            payload,
            retry,
            stream_requested,
            http_client.signal_observer(),
            request,
        )
        .await
        .map(TurnDelivery::Buffered);
    }
    let mut prepared = prepare_turn(
        lease,
        http_client,
        route,
        credential,
        payload,
        retry,
        http_client.signal_observer(),
        request,
    )
    .await?;
    let tap = crate::ports::execution_tap::Tap::for_request(request).attempt("websocket-turn");
    let capture = tap.lifecycle("upstream-websocket-turn");
    tap.input(request);
    if let Ok(headers) = lease.response_headers() {
        tap.json("upstream-websocket-connection", || {
            json!({
                "connectionId": lease.conn_id(),
                "responseHeaders": tap.headers(headers),
                "captureLayer": "leased-connection",
            })
        });
    }
    if tap.is_enabled() {
        tap.bytes(
            "upstream-websocket-request",
            prepared.wire.body.as_str().as_bytes(),
        );
    }

    // Owned preparation leaves only private progress during delivery.
    let first = async {
        send_turn(
            lease,
            std::mem::take(&mut prepared.wire.body),
            &prepared.sent_facts,
            prepared.start_new_call,
            request,
            &tap,
        )
        .await?;
        let mut pending = std::collections::VecDeque::new();
        let mut quota_windows = Vec::new();
        loop {
            let event = receive_event(lease, http_client.signal_observer(), &tap).await?;
            feedback(
                prepared.lifecycle.route,
                &prepared.lifecycle.binding,
                &mut prepared.lifecycle.protocol,
                &prepared.lifecycle.connection,
                &mut prepared.lifecycle.state,
                WsFeedbackKind::Message {
                    body_text: event.0.clone(),
                },
            )?;
            let pinned = request.pinned_configuration().ok();
            if event.1.rate_limit_event
                && let Some(pinned) = pinned.as_ref()
                && let Ok(obs) = crate::domain::error_classifier::extract_vendor_quota_snapshot(
                    pinned,
                    crate::domain::error_classifier::VendorQuotaSource::CodexWham,
                    &event.0,
                    &reqwest::header::HeaderMap::new(),
                    now_unix_millis_best_effort(),
                )
                && !obs.windows.is_empty()
            {
                quota_windows = obs.windows;
            }
            if let Some(error) = event_error(
                &event.1,
                &event.0,
                credential.auth_mode,
                &credential.channel_id,
                &credential.llm_provider_code,
                &credential.channel_code,
                Some(request.model().as_str()),
                Some(credential.access_token.as_str()),
                lease.response_headers().ok(),
                pinned.as_ref(),
            ) {
                return Err(error);
            }
            let waiting = event.1.pre_output_wait;
            let terminal = event.1.response_terminal;
            pending.push_back(event);
            if !waiting && (terminal || !lease.is_socket_closed()) {
                return Ok((pending, quota_windows));
            }
        }
    }
    .await;
    match first {
        Ok((pending, quota_windows)) => Ok(TurnDelivery::Streaming(StreamingTurn {
            lifecycle: prepared.lifecycle,
            pending,
            response_id: None,
            quota_windows,
            tap,
            capture,
        })),
        Err(error) => {
            finish_turn_lifecycle(lease, &mut prepared.lifecycle, request, Some(&error)).await;
            Err(error)
        }
    }
}

pub(super) async fn bind_completed_turn(
    lease: &mut OpenAiResponsesWsLease,
    response_id: Option<&str>,
    session_key: Option<&str>,
) {
    if let Some(id) = response_id {
        openai_responses_ws_pool()
            .bind_response(lease.pool_key(), id, lease.conn_id())
            .await;
    }
    if let Some(key) = session_key {
        openai_responses_ws_pool()
            .bind_session(lease.pool_key(), key, lease.conn_id())
            .await;
    }
}

pub(super) async fn finish_delivery(
    mut lease: OpenAiResponsesWsLease,
    delivery: TurnDelivery,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    session_key: Option<String>,
) -> Result<WebSocketDelivery, OpenAiResponsesWsError> {
    let pinned = request.pinned_configuration().ok();
    let quota_windows = extract_quota_windows_from_headers(
        pinned.as_ref(),
        lease.response_headers()?,
        now_unix_millis_best_effort(),
    );
    let response_headers = openai_response_headers_for_client(
        request,
        &credential.channel_code,
        lease.response_headers()?,
    )?;
    let latency = lease
        .conn
        .as_ref()
        .map(|conn| conn.latency.clone())
        .unwrap_or_default();
    match delivery {
        TurnDelivery::Buffered(turn) => {
            let quota_windows = if turn.quota_windows.is_empty() {
                quota_windows
            } else {
                turn.quota_windows
            };
            bind_completed_turn(
                &mut lease,
                turn.response_id.as_deref(),
                session_key.as_deref(),
            )
            .await;
            lease.release(true).await;
            Ok(WebSocketDelivery::Buffered(
                UpstreamCompletion::text_with_content_type(
                    turn.body,
                    Some(turn.content_type),
                    request.observed_upstream.facts(),
                    quota_windows,
                )
                .with_latency(latency)
                .with_response_headers(response_headers),
            ))
        }
        TurnDelivery::Streaming(mut turn) => {
            let quota_windows = if turn.quota_windows.is_empty() {
                quota_windows
            } else {
                std::mem::take(&mut turn.quota_windows)
            };
            // Initial delivery has crossed the real retry/output boundary. The
            // remaining callbacks use only pinned protocol identity and raw facts.
            let mut delivery_request = request.clone();
            delivery_request.wire.body_json = None;
            delivery_request.wire.body_bytes = None;
            delivery_request.compiled_request = None;
            delivery_request.response_plan = None;
            let owned_request = std::sync::Arc::new(delivery_request);
            let client = http_client.clone();
            let auth_mode = credential.auth_mode;
            let channel_id = credential.channel_id.clone();
            let provider_code = credential.llm_provider_code.clone();
            let channel_code = credential.channel_code.clone();
            let secret_to_redact = (!credential.access_token.is_empty())
                .then(|| credential.access_token.clone());
            let chunks = futures_util::stream::try_unfold(Some((lease, turn)), move |state| {
                let request = owned_request.clone();
                let client = client.clone();
                let session_key = session_key.clone();
                let channel_id = channel_id.clone();
                let provider_code = provider_code.clone();
                let channel_code = channel_code.clone();
                let secret_to_redact = secret_to_redact.clone();
                async move {
                    let Some((mut lease, mut turn)) = state else {
                        return Ok(None);
                    };
                    let result = async {
                        let (raw, observed) = match turn.pending.pop_front() {
                            Some(event) => event,
                            None => {
                                let event = receive_event(
                                    &mut lease,
                                    client.signal_observer(),
                                    &turn.tap,
                                )
                                .await?;
                                feedback(
                                    turn.lifecycle.route,
                                    &turn.lifecycle.binding,
                                    &mut turn.lifecycle.protocol,
                                    &turn.lifecycle.connection,
                                    &mut turn.lifecycle.state,
                                    WsFeedbackKind::Message {
                                        body_text: event.0.clone(),
                                    },
                                )?;
                                event
                            }
                        };
                        if observed.rate_limit_event
                            && let Ok(pinned) = request.pinned_configuration()
                            && let Ok(obs) =
                                crate::domain::error_classifier::extract_vendor_quota_snapshot(
                                    &pinned,
                                    crate::domain::error_classifier::VendorQuotaSource::CodexWham,
                                    &raw,
                                    &reqwest::header::HeaderMap::new(),
                                    now_unix_millis_best_effort(),
                                )
                            && !obs.windows.is_empty()
                        {
                            request.observed_upstream.recorder().record_upstream(|facts| {
                                facts.observe_quota_windows(obs.windows);
                            });
                        }
                        if observed.is_failure_event() {
                            let pinned = request.pinned_configuration().ok();
                            if let Some(error) = event_error(
                                &observed,
                                &raw,
                                auth_mode,
                                &channel_id,
                                &provider_code,
                                &channel_code,
                                Some(request.model().as_str()),
                                secret_to_redact.as_deref(),
                                lease.response_headers().ok(),
                                pinned.as_ref(),
                            ) {
                                return Err(error);
                            }
                        }
                        if observed.response_snapshot
                            && let Some(id) = observed.response_id
                        {
                            turn.response_id = Some(id);
                        }
                        let value: Value = serde_json::from_str(&raw)
                            .map_err(|error| lifecycle_error(error.to_string()))?;
                        let event_type = value
                            .get("type")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|kind| !kind.is_empty())
                            .unwrap_or("message");
                        let mut bytes = Vec::new();
                        primerouter_transport::http::sse::push_sse_event(
                            &mut bytes,
                            event_type,
                            &value,
                        )
                        .map_err(|error| lifecycle_error(error.to_string()))?;
                        Ok((bytes::Bytes::from(bytes), observed.response_terminal))
                    }
                    .await;
                    match result {
                        Ok((bytes, terminal)) => {
                            if terminal {
                                turn.capture.finish("terminal_event");
                                finish_turn_lifecycle(
                                    &mut lease,
                                    &mut turn.lifecycle,
                                    &request,
                                    None,
                                )
                                .await;
                                bind_completed_turn(
                                    &mut lease,
                                    turn.response_id.as_deref(),
                                    session_key.as_deref(),
                                )
                                .await;
                                lease.release(true).await;
                                Ok(Some((bytes, None)))
                            } else {
                                Ok(Some((bytes, Some((lease, turn)))))
                            }
                        }
                        Err(error) => {
                            turn.capture.finish("error");
                            finish_turn_lifecycle(
                                &mut lease,
                                &mut turn.lifecycle,
                                &request,
                                Some(&error),
                            )
                            .await;
                            lease.release(false).await;
                            let reason = error.reason_with_metadata();
                            Err(error.into_attested_worker_error("OpenAI", reason))
                        }
                    }
                }
            });
            Ok(WebSocketDelivery::Streaming(UpstreamCompletionStream {
                observe_raw_chunks: true,
                raw_observed_at_transport: true,
                executed_operation: None,
                content_type: Some("text/event-stream; charset=utf-8".into()),
                quota_windows,
                response_headers,
                facts: request.observed_upstream.facts(),
                latency,
                transport: None,
                proxy_display_name: None,
                delivery: CompletionStreamDelivery::new(
                    request.observed_upstream.recorder().clone(),
                ),
                chunks: Box::pin(chunks),
            }))
        }
    }
}
