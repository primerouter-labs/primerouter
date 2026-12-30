//! Concrete turn preflight, reconnect/replay and restart recovery.
use super::*;
use crate::domain::error::AttestedWorkerRuntimeStatus;
use primerouter_error_contract::ErrorCause;

pub(super) enum OpenAiResponsesRealtimePreflightOutcome {
    Send {
        message: SourceText,
        recovery_applied: bool,
    },
    FailClose {
        reason: String,
    },
}

pub(super) async fn preflight_openai_responses_realtime_turn(
    config: &AttestedWorkerConfig,
    context: &RealtimeContext,
    url: &str,
    upstream_write: &mut RealtimeWebSocketWrite,
    upstream_read: &mut RealtimeWebSocketRead,
    message: SourceText,
    last_turn_state: &RealtimePreviousTurnState,
    last_turn_finished_at: Option<Instant>,
) -> RealtimeResult<OpenAiResponsesRealtimePreflightOutcome> {
    if context
        .http_fallback
        .load(std::sync::atomic::Ordering::Acquire)
        && context.credential.auth_mode.is_codex_subscription_token()
        && last_turn_finished_at.is_some()
    {
        // An HTTP adapter owns only completed turns here. Re-evaluate the real
        // route before the next turn, with no replay of an already emitted answer.
        let (replacement, recovery_applied) = match responses_request_info(context, &message)? {
            Some(info) if info.strict_affinity => (
                recover_openai_responses_realtime_message_after_preflight_ping_failure(
                    context,
                    &message,
                    last_turn_state,
                )?,
                true,
            ),
            _ => (Some(message.clone()), false),
        };
        let Some(replacement) = replacement else {
            // A supplier reference without reconstructable history still needs
            // its current transport; a later full-history turn can restore WS.
            return Ok(OpenAiResponsesRealtimePreflightOutcome::Send {
                message,
                recovery_applied: false,
            });
        };
        let upstream =
            connect_openai_realtime(config, &context.relay_channel, context, url).await?;
        let (write, read) = upstream.split();
        *upstream_write = write;
        *upstream_read = read;
        let restored = !context
            .http_fallback
            .load(std::sync::atomic::Ordering::Acquire);
        tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
            observation = "transport_selection", stage = "realtime.turn_preflight",
            transport = if restored { "websocket" } else { "http" },
            "Reevaluated subscription transport after completed HTTP turn");
        return Ok(OpenAiResponsesRealtimePreflightOutcome::Send {
            recovery_applied: restored && recovery_applied,
            message: if restored { replacement } else { message },
        });
    }
    let detached = !upstream_write.available_for_new_request();
    let affinity = if detached {
        responses_request_info(context, &message)?.map(|info| info.strict_affinity)
    } else {
        openai_responses_realtime_preflight_affinity(
            context,
            &message,
            last_turn_state,
            last_turn_finished_at,
        )?
    };
    let Some(strict_affinity) = affinity else {
        if detached {
            reconnect_openai_responses_before_turn(
                config,
                context,
                url,
                upstream_write,
                upstream_read,
            )
            .await?;
        }
        return Ok(OpenAiResponsesRealtimePreflightOutcome::Send {
            message,
            recovery_applied: false,
        });
    };

    let probe = if detached {
        Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketBoundConnectionUnavailable,
            "prepare new Responses turn",
            "Partner original pipe is not attached",
        ))
    } else {
        preflight_ping_openai_responses_realtime_upstream(context, upstream_write, upstream_read)
            .await
    };
    match probe {
        Ok(()) => Ok(OpenAiResponsesRealtimePreflightOutcome::Send {
            message,
            recovery_applied: false,
        }),
        Err(error) => {
            // confirmed: idle Responses WS continuation checks happen before
            // sending client-visible turn output; a failed ping reconnects and
            // recovers strict store:false anchors when full replay context is
            // available.
            if !detached {
                crate::ports::execution_tap::Tap::for_session(
                    &context.start.request_id,
                    &context.noise_session,
                )
                .websocket_message("outbound", &Message::Close(None));
                let _ = upstream_write.send(Message::Close(None)).await;
            }
            let (message, recovery_applied) = if strict_affinity {
                let Some(recovered) =
                    recover_openai_responses_realtime_message_after_preflight_ping_failure(
                        context,
                        &message,
                        last_turn_state,
                    )?
                else {
                    return Ok(OpenAiResponsesRealtimePreflightOutcome::FailClose {
                        reason: format!(
                            "upstream continuation connection is unavailable; please restart the conversation: {}",
                            error
                        ),
                    });
                };
                (recovered, true)
            } else {
                (message, false)
            };
            let retry_upstream =
                match connect_openai_realtime(config, &context.relay_channel, context, url).await {
                    Ok(upstream) => upstream,
                    Err(connect_error) => {
                        handle_openai_realtime_connect_error(context, &connect_error).await;
                        return Err(connect_error);
                    }
                };
            let (retry_write, retry_read) = retry_upstream.split();
            *upstream_write = retry_write;
            *upstream_read = retry_read;
            Ok(OpenAiResponsesRealtimePreflightOutcome::Send {
                message,
                recovery_applied,
            })
        }
    }
}

struct ResponsesRequestInfo {
    strict_affinity: bool,
}

fn responses_request_info(
    context: &RealtimeContext,
    message: &SourceText,
) -> RealtimeResult<Option<ResponsesRequestInfo>> {
    use primerouter_compat_contract::ws::{WsFrameInput, WsFrameOutput};
    match invoke_ws_frame(
        context,
        WsFrameInput::InspectRequest {
            message: message.clone(),
        },
    )? {
        WsFrameOutput::RequestInfo {
            strict_affinity,
            has_previous_response_id,
            model,
            ..
        } => Ok(
            (model.is_some() || strict_affinity || has_previous_response_id)
                .then_some(ResponsesRequestInfo { strict_affinity }),
        ),
        _ => Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
            "inspect Responses WebSocket request",
            "unexpected ws.frame reply variant for inspect_request",
        )),
    }
}

fn openai_responses_realtime_preflight_affinity(
    context: &RealtimeContext,
    message: &SourceText,
    last_turn_state: &RealtimePreviousTurnState,
    last_turn_finished_at: Option<Instant>,
) -> RealtimeResult<Option<bool>> {
    if last_turn_state.response_id.is_none() {
        return Ok(None);
    }
    let preflight_idle_ms = crate::domain::worker_runtime_policy::current()?
        .document
        .realtime
        .responses_preflight_ping_idle_ms;
    if last_turn_finished_at
        .is_some_and(|finished_at| finished_at.elapsed() < Duration::from_millis(preflight_idle_ms))
    {
        return Ok(None);
    }
    Ok(responses_request_info(context, message)?.map(|info| info.strict_affinity))
}

pub(super) fn recover_openai_responses_realtime_message_after_preflight_ping_failure(
    context: &RealtimeContext,
    message: &SourceText,
    last_turn_state: &RealtimePreviousTurnState,
) -> RealtimeResult<Option<SourceText>> {
    use primerouter_compat_contract::ws::{WsFrameInput, WsFrameOutput};
    match invoke_ws_frame(
        context,
        WsFrameInput::RecoverPreflight {
            message: message.clone(),
            last_turn: last_turn_state.clone(),
        },
    )? {
        WsFrameOutput::OptionalBody { body } => Ok(body.filter(|text| text.skeleton() != "null")),
        _ => Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
            "recover Responses WebSocket preflight message",
            "unexpected ws.frame reply variant for recover_preflight",
        )),
    }
}

pub(super) fn extract_structured_http_error(
    error: tokio_tungstenite::tungstenite::Error,
) -> Result<AttestedWorkerError, tokio_tungstenite::tungstenite::Error> {
    match error {
        tokio_tungstenite::tungstenite::Error::Io(io_err) => {
            let kind = io_err.kind();
            match io_err.into_inner() {
                Some(inner) => match inner.downcast::<AttestedWorkerError>() {
                    Ok(worker_error) => Ok(*worker_error),
                    Err(inner) => Err(tokio_tungstenite::tungstenite::Error::Io(
                        std::io::Error::new(kind, inner),
                    )),
                },
                None => Err(tokio_tungstenite::tungstenite::Error::Io(
                    std::io::Error::from(kind),
                )),
            }
        }
        other => Err(other),
    }
}

pub(super) fn recover_openai_responses_realtime_message_for_reconnect(
    context: &RealtimeContext,
    client_message: Option<&SourceText>,
    last_turn_state: &RealtimePreviousTurnState,
) -> RealtimeResult<Option<SourceText>> {
    let Some(message) =
        client_message.filter(|message| !message.skeleton().trim().is_empty())
    else {
        return Ok(None);
    };
    match responses_request_info(context, message)? {
        Some(info) if info.strict_affinity => {
            recover_openai_responses_realtime_message_after_preflight_ping_failure(
                context,
                message,
                last_turn_state,
            )
        }
        _ => Ok(Some(message.clone())),
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(super) enum RealtimeIoStage {
    WriteUpstream,
    ReadUpstream,
}

pub(super) fn openai_responses_realtime_transport_retry_message<'a>(
    context: &RealtimeContext,
    _stage: RealtimeIoStage,
    current_turn_semantic_output_sent: bool,
    current_turn_transport_retry_tried: bool,
    current_turn_message: Option<&'a SourceText>,
) -> RealtimeResult<Option<&'a SourceText>> {
    if current_turn_semantic_output_sent || current_turn_transport_retry_tried {
        return Ok(None);
    }
    let Some(message) =
        current_turn_message.filter(|message| !message.skeleton().trim().is_empty())
    else {
        return Ok(None);
    };
    Ok(responses_request_info(context, message)?
        .filter(|info| !info.strict_affinity)
        .map(|_| message))
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum OpenAiResponsesRealtimeTransportCloseAction<'a> {
    RetryTurn(&'a SourceText),
    CloseDownstream,
}

pub(super) fn openai_responses_realtime_transport_close_action<'a>(
    context: &RealtimeContext,
    stage: RealtimeIoStage,
    current_turn_semantic_output_sent: bool,
    current_turn_transport_retry_tried: bool,
    current_turn_message: Option<&'a SourceText>,
    responses_turn_in_flight: bool,
) -> RealtimeResult<OpenAiResponsesRealtimeTransportCloseAction<'a>> {
    if responses_turn_in_flight {
        return Ok(openai_responses_realtime_transport_retry_message(
            context,
            stage,
            current_turn_semantic_output_sent,
            current_turn_transport_retry_tried,
            current_turn_message,
        )?
        .map(OpenAiResponsesRealtimeTransportCloseAction::RetryTurn)
        .unwrap_or(OpenAiResponsesRealtimeTransportCloseAction::CloseDownstream));
    }
    Ok(OpenAiResponsesRealtimeTransportCloseAction::CloseDownstream)
}

pub(super) fn should_ignore_openai_responses_realtime_idle_error(
    is_responses_endpoint: bool,
    responses_turn_in_flight: bool,
    error_event: Option<&OpenAiResponsesWebSocketErrorEvent>,
    last_turn_finished_at: Option<Instant>,
) -> bool {
    is_responses_endpoint
        && !responses_turn_in_flight
        && last_turn_finished_at.is_some()
        && error_event.is_some()
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn reconnect_openai_responses_realtime_transport_retry(
    config: &AttestedWorkerConfig,
    context: &RealtimeContext,
    url: &str,
    upstream_write: &mut RealtimeWebSocketWrite,
    upstream_read: &mut RealtimeWebSocketRead,
    retry_text: &SourceText,
    progress: &mut super::progress::SessionProgress,
) -> RealtimeResult<()> {
    let _attempt = crate::application::observation::retry_attempt("websocket_reconnect");
    crate::application::observation::observe("realtime.reconnect_turn", async {
        let semantic_recovery_tried = progress.current_turn_recovery_tried;
        progress.current_turn_transport_retry_tried = true;
        progress.reset_current_turn_output_state();
        let (retry_write, retry_read) =
            reconnect_openai_realtime_and_replay(config, context, url, retry_text).await?;
        *upstream_write = retry_write;
        *upstream_read = retry_read;
        record_realtime_client_message_sent(retry_text.clone(), progress);
        progress.current_turn_recovery_tried = semantic_recovery_tried;
        progress.current_turn_transport_retry_tried = true;
        progress
            .pending_responses_client_messages
            .reopen_current()
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::RealtimeTurnQueueRestoreFailed,
                    "reopen realtime turn after transport retry",
                    error,
                )
            })?;

        Ok(())
    })
    .await
}

async fn reconnect_openai_responses_before_turn(
    config: &AttestedWorkerConfig,
    context: &RealtimeContext,
    url: &str,
    upstream_write: &mut RealtimeWebSocketWrite,
    upstream_read: &mut RealtimeWebSocketRead,
) -> RealtimeResult<()> {
    let _attempt = crate::application::observation::retry_attempt("websocket_reconnect");
    crate::application::observation::observe("realtime.reconnect_before_turn", async {
        if upstream_write.available_for_new_request() {
            crate::ports::execution_tap::Tap::for_session(
                &context.start.request_id,
                &context.noise_session,
            )
            .websocket_message("outbound", &Message::Close(None));
            let _ = upstream_write.send(Message::Close(None)).await;
        }
        let retry_upstream =
            match connect_openai_realtime(config, &context.relay_channel, context, url).await {
                Ok(upstream) => upstream,
                Err(error) => {
                    handle_openai_realtime_connect_error(context, &error).await;
                    return Err(error);
                }
            };
        let (retry_write, retry_read) = retry_upstream.split();
        *upstream_write = retry_write;
        *upstream_read = retry_read;
        Ok(())
    })
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn send_realtime_client_text_and_record(
    context: &RealtimeContext,
    config: &AttestedWorkerConfig,
    upstream_write: &mut RealtimeWebSocketWrite,
    upstream_read: &mut RealtimeWebSocketRead,
    text: SourceText,
    outbound_headers: Vec<primerouter_compat_contract::WireHeader>,
    session_state: primerouter_compat_contract::request::OpaqueSessionState,
    progress: &mut super::progress::SessionProgress,
) -> RealtimeResult<()> {
    crate::application::observation::observe("realtime.upstream_send", async {
        let text = { validate_responses_wire_message(context, text)? };
        let wire_text = super::preparation::prepare(
            context,
            config,
            upstream_write,
            upstream_read,
            text.clone(),
            false,
        )
        .await?;
        begin_realtime_upstream_call(context);
        let wire_json = primerouter_public_api::RequestJson::parse_source(&wire_text).ok();
        let fallback_json = if wire_json.is_none() {
            primerouter_public_api::RequestJson::parse_source(&text).ok()
        } else {
            None
        };
        if let Some(json) = wire_json.as_ref().or(fallback_json.as_ref())
            && let Some(observed) = context
                .observed_upstream
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .as_mut()
        {
            if let Some(model) = json
                .get("model")
                .or_else(|| json.pointer("/response/model"))
                .and_then(|value| value.as_str())
            {
                observed.sent_model = Some(model.into_owned());
            }
            observed.sent_service_tier =
                crate::infrastructure::http_transport::observed_service_tier_from_json(json)
                    .or_else(|| {
                        json.pointer("/response/service_tier")
                            .and_then(|value| value.as_str())
                            .map(|value| value.trim().to_owned())
                            .filter(|value| !value.is_empty())
                    });
            observed.sent_service_tier_observed = Some(true);
            let control = |key: &str| json.get(key).map(|value| value.to_value());
            observed.thinking = Some(crate::infrastructure::http_transport::observed_thinking(
                &serde_json::json!({
                    "thinking": control("thinking"),
                    "enable_thinking": control("enable_thinking"),
                    "thinking_budget": control("thinking_budget"),
                }),
            ));
        }
        progress.client_messages_sent = progress.client_messages_sent.saturating_add(1);
        record_realtime_client_message_sent(text.clone(), progress);
        record_upstream_request(context, &wire_text);
        if !context
            .http_fallback
            .load(std::sync::atomic::Ordering::Acquire)
            && let Some(turn) = progress.pending_responses_client_messages.current_request_id()
            && let Some(fp) = context.fingerprint_for_turn(turn.as_str())
        {
            let pinned = context.pinned_configuration()?;
            let guard = crate::infrastructure::compat_session::on_realtime_turn_preparing(
                config,
                &context.relay_channel,
                &context.credential,
                pinned,
                &fp,
                turn.as_str().to_owned(),
                context.start.model.clone(),
                &wire_text,
                outbound_headers,
                Some(session_state),
            )
            .await;
            progress.current_turn_registration_guard = Some(guard);
        }
        upstream_write.send_body(wire_text).await.map_err(|error| {
            match extract_structured_http_error(error) {
                Ok(worker_error) => worker_error,
                Err(error) => openai_realtime_transport_error(
                    context,
                    AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteFailed,
                    ErrorCause::source(error),
                ),
            }
        })?;
        super::preparation::sent(context);
        Ok(())
    })
    .await
}

pub(super) async fn ping_openai_realtime_upstream(
    context: &RealtimeContext,
    upstream_write: &mut RealtimeWebSocketWrite,
) -> RealtimeResult<()> {
    crate::ports::execution_tap::Tap::for_session(
        &context.start.request_id,
        &context.noise_session,
    )
    .websocket_message("outbound", &Message::Ping(Vec::new()));
    tokio::time::timeout(
        Duration::from_millis(
            crate::domain::worker_runtime_policy::current()?
                .document
                .realtime
                .idle_ping_timeout_ms,
        ),
        upstream_write.send(Message::Ping(Vec::new())),
    )
    .await
    .map_err(|_| {
        openai_realtime_transport_error(
            context,
            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketPingTimedOut,
            ErrorCause::message("ping timeout"),
        )
    })?
    .map_err(|error| {
        openai_realtime_transport_error(
            context,
            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketPingFailed,
            ErrorCause::source(error),
        )
    })
}

pub(super) async fn preflight_ping_openai_responses_realtime_upstream(
    context: &RealtimeContext,
    upstream_write: &mut RealtimeWebSocketWrite,
    upstream_read: &mut RealtimeWebSocketRead,
) -> RealtimeResult<()> {
    if context
        .http_fallback
        .load(std::sync::atomic::Ordering::Acquire)
    {
        return Ok(());
    }
    let outcome = send_ping_and_wait_for_pong(
        upstream_write,
        upstream_read,
        Duration::from_millis(
            crate::domain::worker_runtime_policy::current()?
                .document
                .realtime
                .idle_ping_timeout_ms,
        ),
    )
    .await;
    if outcome.is_pong() {
        Ok(())
    } else {
        Err(openai_realtime_transport_error(
            context,
            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketHealthCheckFailed,
            ErrorCause::message(outcome.reason()),
        ))
    }
}

pub(super) async fn reconnect_openai_realtime_and_replay(
    config: &AttestedWorkerConfig,
    context: &RealtimeContext,
    url: &str,
    message: &SourceText,
) -> RealtimeResult<(RealtimeWebSocketWrite, RealtimeWebSocketRead)> {
    let _attempt = crate::application::observation::retry_attempt("websocket_reconnect");
    crate::application::observation::observe("realtime.reconnect_replay", async {
        let message = { validate_responses_wire_message(context, message.clone())? };
        let retry_upstream =
            match connect_openai_realtime(config, &context.relay_channel, context, url).await {
                Ok(upstream) => upstream,
                Err(error) => {
                    handle_openai_realtime_connect_error(context, &error).await;
                    return Err(error);
                }
            };
        let (mut retry_write, mut retry_read) = retry_upstream.split();
        let message = super::preparation::prepare(
            context,
            config,
            &mut retry_write,
            &mut retry_read,
            message,
            true,
        )
        .await?;
        begin_realtime_upstream_call(context);
        record_upstream_request(context, &message);
        retry_write.send_body(message).await.map_err(|error| {
            match extract_structured_http_error(error) {
                Ok(worker_error) => worker_error,
                Err(error) => openai_realtime_transport_error(
                    context,
                    AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteFailed,
                    ErrorCause::source(error),
                ),
            }
        })?;
        super::preparation::sent(context);
        Ok((retry_write, retry_read))
    })
    .await
}

fn record_upstream_request(
    context: &RealtimeContext,
    message: &primerouter_compat_contract::source::SourceText,
) {
    let tap = crate::ports::execution_tap::Tap::for_session(
        &context.start.request_id,
        &context.noise_session,
    );
    tap.websocket_source_sent(message);
}
