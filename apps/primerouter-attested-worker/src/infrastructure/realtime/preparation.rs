//! Native message preparation on the actual Responses socket. Never handles fixtures.
use super::*;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::error::AttestedWorkerRuntimeStatus;
use primerouter_compat_contract::{
    SessionAnchor,
    request::SealedWireRequest,
    source::SourceText,
    ws::{
        ResponsesRoute, ResponsesWsAction, ResponsesWsPhase, ResponsesWsStatus,
        WsConnectionFlags, WsConnectionSnapshot, WsFeedbackKind, WsRequestUpdate, WsTurn,
        WsTurnAction, WsTurnInput, WsTurnOutput, WsTurnState,
    },
};
use primerouter_error_contract::ErrorCause;
use serde_json::Value;

pub(super) struct ConnectionState {
    connection: WsConnectionSnapshot,
    wire: SealedWireRequest,
    session: SessionAnchor,
    state: WsTurnState,
}

/// Read the actual preparation state after selection; this is not a connect event.
pub(super) fn observed_connection(context: &RealtimeContext) -> Value {
    let state = context
        .native_preparation
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let http = context
        .http_fallback
        .load(std::sync::atomic::Ordering::Acquire);
    serde_json::json!({
        "transportKind": if http { "http" } else { "websocket" },
        "connectionId": state
            .as_ref()
            .filter(|data| !http && data.connection.open)
            .map(|data| &data.connection.connection_id),
        "observation": "current-preparation-state",
    })
}

/// The existing native continuation owner, borrowed only during content preparation.
pub(super) fn retained_content(context: &RealtimeContext) -> Option<SourceText> {
    context
        .native_preparation
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .and_then(|data| data.state.history.clone())
}

fn invalid(message: impl Into<String>) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
        "execute native Responses websocket preparation",
        message,
    )
}

mod connection;
pub(super) use self::connection::{connected, handshake};

struct ActivePreparation<'a> {
    request: &'a CompletionRequest,
    data: Option<ConnectionState>,
}
impl Drop for ActivePreparation<'_> {
    fn drop(&mut self) {
        if let Some(data) = self.data.as_mut() {
            let _ = feedback(self.request, data, WsFeedbackKind::Cancelled);
        }
    }
}

fn feedback(
    request: &CompletionRequest,
    data: &mut ConnectionState,
    kind: WsFeedbackKind,
) -> RealtimeResult<ResponsesWsStatus> {
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<WsTurn>(
        request,
        WsTurnInput {
            route: ResponsesRoute::ChatGptCodexBackend,
            binding: request.binding_context(),
            connection: data.connection.clone(),
            action: WsTurnAction::Feedback {
                progress: data.state.progress.take(),
                feedback: kind,
            },
        },
    )?;
    let WsTurnOutput::Feedback { status, progress } = output else {
        return Err(invalid(
            "ws.turn(feedback) returned an unexpected action output",
        ));
    };
    data.state.progress = progress;
    if status == ResponsesWsStatus::Failed {
        data.state.history = None;
    }
    Ok(status)
}

pub(super) fn observe(
    context: &RealtimeContext,
    request: &CompletionRequest,
    text: &str,
) -> RealtimeResult<()> {
    if context
        .http_fallback
        .load(std::sync::atomic::Ordering::Acquire)
    {
        return Ok(());
    }
    let mut stored = context
        .native_preparation
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some(data) = stored.as_mut() {
        feedback(
            request,
            data,
            WsFeedbackKind::Message {
                body_text: text.into(),
            },
        )?;
        let observed = crate::infrastructure::provider::error_identity::observe_frame(
            &request.pinned_configuration()?,
            crate::domain::error_classifier::ObservationProtocol::Responses,
            text,
        )?;
        if observed
            .terminal
            .as_ref()
            .is_some_and(|terminal| {
                terminal.status == primerouter_trust::UsageReceiptOutcomeStatus::Completed
            })
        {
            data.connection.phase = ResponsesWsPhase::Idle;
        }
    }
    Ok(())
}

pub(super) fn send_transport_failure(error: &AttestedWorkerError) -> bool {
    matches!(
        error.status(),
        AttestedWorkerApiStatus::Transport(_)
            | AttestedWorkerApiStatus::ProxyUnavailable
            | AttestedWorkerApiStatus::Runtime(
                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteFailed
                    | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketReadFailed
                    | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketReadTimedOut
                    | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteTimedOut
                    | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketStreamClosed
            )
    )
}

pub(super) fn cancel(context: &RealtimeContext) {
    let mut stored = context
        .native_preparation
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some(mut data) = stored.take() {
        let turn_id = context
            .transport_turn_id
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let request = realtime_receipt_request(context, &turn_id);
        let _ = feedback(&request, &mut data, WsFeedbackKind::Cancelled);
    }
}

pub(super) fn sent(context: &RealtimeContext) {
    if !context
        .http_fallback
        .load(std::sync::atomic::Ordering::Acquire)
    {
        let turn_id = context
            .transport_turn_id
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(upstream) = context
            .observed_upstream
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        {
            turn_recorder(context, &turn_id)
                .record_upstream(|facts| facts.upstream = Some(upstream));
        }
    }

    if let Some(data) = context
        .native_preparation
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_mut()
    {
        data.connection.has_previous_request = true;
    }
}

fn validate(
    wire: &SealedWireRequest,
    candidate: &SealedWireRequest,
    context: &RealtimeContext,
) -> RealtimeResult<Value> {
    if wire.method != candidate.method
        || wire.url != candidate.url
        || wire.headers != candidate.headers
        || wire.body_encoding.is_some()
    {
        return Err(invalid(
            "native message changed authenticated websocket transport",
        ));
    }
    let body = primerouter_public_api::RequestJson::parse_source(&wire.body)
        .map_err(|error| invalid(error.to_string()))?;
    validate_realtime_body_model_json(&body, &context.start.model)?;
    let control = |key: &str| body.get(key).map(|value| value.to_value());
    Ok(serde_json::json!({
        "model": control("model"),
        "thinking": control("thinking"),
        "enable_thinking": control("enable_thinking"),
        "thinking_budget": control("thinking_budget"),
    }))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn prepare(
    context: &RealtimeContext,
    config: &AttestedWorkerConfig,
    upstream_write: &mut RealtimeWebSocketWrite,
    upstream_read: &mut RealtimeWebSocketRead,
    text: SourceText,
    retry: bool,
) -> RealtimeResult<SourceText> {
    if context
        .http_fallback
        .load(std::sync::atomic::Ordering::Acquire)
        || !context.credential.auth_mode.is_codex_subscription_token()
    {
        return Ok(text);
    }
    let turn_id = context
        .transport_turn_id
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    let request = realtime_receipt_request(context, &turn_id);
    let data = context
        .native_preparation
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
        .ok_or_else(|| invalid("native preparation has no authenticated physical connection"))?;
    let mut active = ActivePreparation {
        request: &request,
        data: Some(data),
    };
    let data = active
        .data
        .as_mut()
        .expect("active preparation owns connection state");
    if retry {
        data.connection.phase = ResponsesWsPhase::Retry;
    }
    let mut candidate = data.wire.clone();
    candidate.body = text;
    let session = if data.connection.has_previous_request {
        connection::session_anchor(&request)?
    } else {
        // New connection preparation shares the actual handshake's session snapshot.
        data.session.clone()
    };
    let previous_history = data.state.history.take();
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<WsTurn>(
        &request,
        WsTurnInput {
            route: ResponsesRoute::ChatGptCodexBackend,
            binding: request.binding_context(),
            connection: data.connection.clone(),
            action: WsTurnAction::Prepare {
                session,
                request: candidate.clone(),
                state: std::mem::take(&mut data.state),
            },
        },
    )?;
    let WsTurnOutput::Prepare {
        ws_action,
        request: prepared_request,
        state: next_state,
        reason: _,
        history_update,
    } = output
    else {
        return Err(invalid(
            "ws.turn(prepare) returned an unexpected action output",
        ));
    };
    data.state = next_state;
    crate::domain::compatibility::apply_responses_history_update(
        &mut data.state,
        previous_history,
        candidate.body.clone(),
        history_update,
    );
    if ws_action == ResponsesWsAction::Send {
        let tap = crate::ports::execution_tap::Tap::for_session(
            &context.start.request_id,
            &context.noise_session,
        )
        .attempt("websocket-preparation");
        let mut capture = tap.lifecycle("upstream-websocket-preparation");
        let wire = prepared_request
            .ok_or_else(|| invalid("native preparation omitted send message"))?;
        let _ = validate(&wire, &candidate, context)?;
        data.connection.preparation_in_flight = true;
        let runtime = crate::domain::worker_runtime_policy::current()?;
        let policy = &runtime.document.codex_responses_websocket;
        let read_timeout = Duration::from_millis(policy.read_timeout_ms);
        let write_timeout = Duration::from_millis(policy.write_timeout_ms);
        let interpreter =
            crate::infrastructure::provider::error_identity::signal_interpreter(&request)?;
        let signal_observer = context.moderation_reporter.as_ref().and_then(|reporter| {
            crate::application::upstream_signal::UpstreamSignalObserver::new(
                &turn_id,
                candidate.body.clone(),
                reporter.clone(),
                interpreter,
            )
        });
        let mut can_http_fallback = false;
        let preparation_text = wire.body;
        let result = tokio::time::timeout(read_timeout, async {
            tokio::time::timeout(
                write_timeout,
                upstream_write.send_body(preparation_text.clone()),
            )
            .await
            .map_err(|_| {
                openai_realtime_transport_error(
                    context,
                    AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteTimedOut,
                    ErrorCause::message("native preparation write timed out"),
                )
            })?
            .map_err(|error| {
                openai_realtime_transport_error(
                    context,
                    AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteFailed,
                    ErrorCause::source(error),
                )
            })?;
            tap.websocket_source_sent(&preparation_text);
            data.connection.has_previous_request = true;
            loop {
                let message = upstream_read
                    .next()
                    .await
                    .ok_or_else(|| {
                        openai_realtime_transport_error(
                            context,
                            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketStreamClosed,
                            ErrorCause::message("native preparation socket closed"),
                        )
                    })?
                    .map_err(|error| {
                        openai_realtime_transport_error(
                            context,
                            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketReadFailed,
                            ErrorCause::source(error),
                        )
                    })?;
                tap.websocket_message("upstream", &message);
                let raw =
                    match message {
                        Message::Text(text) => text,
                        Message::Binary(bytes) => {
                            String::from_utf8(bytes).map_err(|error| invalid(error.to_string()))?
                        }
                        Message::Ping(bytes) => {
                            tokio::time::timeout(
                                write_timeout,
                                upstream_write.send(Message::Pong(bytes)),
                            )
                            .await
                            .map_err(|_| {
                                openai_realtime_transport_error(context,
                            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteTimedOut,
                            ErrorCause::message("native preparation pong timed out"))
                            })?
                            .map_err(|error| {
                                openai_realtime_transport_error(context,
                            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteFailed,
                            ErrorCause::source(error))
                            })?;
                            continue;
                        }
                        Message::Pong(_) => continue,
                        Message::Close(close) => {
                            if let Some(error) =
                                crate::infrastructure::upstream_websocket::service_restart(
                                    close.as_ref(),
                                )
                            {
                                return Err(error);
                            }
                            return Err(openai_realtime_transport_error(
                                context,
                                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketStreamClosed,
                                ErrorCause::message("native preparation closed before completion"),
                            ));
                        }
                        _ => continue,
                    };
                // Do not enter the formal-response delivery/turn-queue path or
                // record internal prewarm tokens into the user turn's billing facts.
                let observed = crate::infrastructure::provider::error_identity::observe_frame(
                    &request.pinned_configuration()?,
                    crate::domain::error_classifier::ObservationProtocol::Responses,
                    &raw,
                )?;
                let matched_signal = if let Some(observer) = signal_observer.as_ref() {
                    observer.observe_json(raw.as_bytes()).await
                } else {
                    false
                };
                let status = feedback(
                    &request,
                    data,
                    WsFeedbackKind::Message {
                        body_text: raw.clone(),
                    },
                )?;
                if observed.is_failure_event() {
                    use crate::infrastructure::provider::error_identity::ObservedErrorRecovery;
                    can_http_fallback = observed
                        .error
                        .as_ref()
                        .and_then(|error| error.recovery)
                        .is_some_and(|kind| {
                            matches!(
                                kind,
                                ObservedErrorRecovery::Upgrade
                                    | ObservedErrorRecovery::UnsupportedTransport
                                    | ObservedErrorRecovery::ConnectionLimit
                                    | ObservedErrorRecovery::Server
                            )
                        });
                    if matched_signal {
                        can_http_fallback = false;
                    }
                    let response_headers = context.upstream_response_headers.lock().await.clone();
                    let mut error = failure_funnel::stream_event_error_with_label(
                        None,
                        CHATGPT_CODEX_RESPONSES_WS_UPSTREAM_NAME,
                        &StreamEventFailureContext {
                            protocol: UpstreamProtocol::Responses,
                            raw_frame: &raw,
                            canonical: None,
                            response_headers: response_headers.as_ref(),
                            auth_mode: context.credential.auth_mode,
                            channel_id: &context.credential.channel_id,
                            provider_code: &context.credential.llm_provider_code,
                            channel_code: &context.credential.channel_code,
                            model: Some(context.start.model.as_str()),
                            http_status_hint: observed.error.as_ref().and_then(|err| err.status),
                            secret_to_redact: Some(context.credential.access_token.as_str()),
                            now_millis: now_unix_millis_best_effort(),
                            pinned: context.pinned_configuration().ok(),
                        },
                    );
                    if matched_signal {
                        error = error.with_upstream_failure(
                            AttestedWorkerApiStatus::UpstreamContentPolicyViolation,
                        );
                    }
                    return Err(error);
                }
                if status == ResponsesWsStatus::Failed {
                    return Err(invalid("native preparation baseline failed"));
                }
                if observed.response_terminal {
                    if status == ResponsesWsStatus::Ready
                        && observed
                            .terminal
                            .as_ref()
                            .is_some_and(|terminal| {
                                terminal.status
                                    == primerouter_trust::UsageReceiptOutcomeStatus::Completed
                            })
                    {
                        return Ok(());
                    }
                    return Err(invalid(
                        "native preparation ended without real successful completion",
                    ));
                }
            }
        })
        .await;
        data.connection.preparation_in_flight = false;
        let result = match result {
            Ok(result) => result,
            Err(_) => {
                can_http_fallback = true;
                Err(openai_realtime_transport_error(
                    context,
                    AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketReadTimedOut,
                    ErrorCause::message("native preparation completion timed out"),
                ))
            }
        };
        if let Err(error) = result {
            let _ = feedback(&request, data, WsFeedbackKind::TransportFailure);
            let error_quota_windows = ErrorClassifier::quota_windows_from_worker_error(&error);
            if !error_quota_windows.is_empty() {
                *context.upstream_quota_windows.lock().await = error_quota_windows;
            }
            if can_http_fallback || send_transport_failure(&error) {
                let url = data.wire.url.clone();
                let socket =
                    super::responses_http::open(config, &context.relay_channel, context, &url);
                let (write, read) = socket.split();
                *upstream_write = write;
                *upstream_read = read;
                context
                    .http_fallback
                    .store(true, std::sync::atomic::Ordering::Release);
                // Drop the failed physical connection state. The HTTP adapter
                // records a distinct real send using this turn's same recorder.
                active.data.take();
                return Ok(candidate.body);
            }
            // Internal prewarm aborted the whole turn: propagate upstream
            // failure and quota signals to Relay with zero billed tokens.
            request
                .observed_upstream
                .recorder()
                .record_upstream_failure(&error);
            if let Some(signal) = realtime_upstream_status_signal_from_attested_worker_error(&error)
            {
                report_realtime_upstream_status_signal(context, &turn_id, &signal).await;
            }
            return Err(error);
        }
        capture.finish("completed");
    }
    let previous_history = data.state.history.clone();
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<WsTurn>(
        &request,
        WsTurnInput {
            route: ResponsesRoute::ChatGptCodexBackend,
            binding: request.binding_context(),
            connection: data.connection.clone(),
            action: WsTurnAction::Finalize {
                request: candidate.clone(),
                state: std::mem::take(&mut data.state),
                retain_history: true,
                allow_input_reuse: true,
            },
        },
    )?;
    let WsTurnOutput::Finalize {
        request_update,
        state: next_state,
        continued: _,
        history_update,
    } = output
    else {
        return Err(invalid(
            "ws.turn(finalize) returned an unexpected action output",
        ));
    };
    let finalized_request = match request_update {
        WsRequestUpdate::Input => candidate.clone(),
        WsRequestUpdate::Replace { request } => request,
    };
    let _ = validate(&finalized_request, &candidate, context)?;
    data.state = next_state;
    crate::domain::compatibility::apply_responses_history_update(
        &mut data.state,
        previous_history,
        candidate.body.clone(),
        history_update,
    );
    data.connection.phase = ResponsesWsPhase::Active;
    // Restore only completed preparation/pending formal state on this socket.
    *context
        .native_preparation
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = active.data.take();
    Ok(finalized_request.body)
}
