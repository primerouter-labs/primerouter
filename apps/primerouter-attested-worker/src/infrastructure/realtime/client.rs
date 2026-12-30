use super::progress::{SessionControl, SessionProgress};
use super::*;
use crate::domain::error::AttestedWorkerRuntimeStatus;

pub(super) async fn handle(
    inbound_frame: RealtimeResult<Option<EncryptedRealtimeFrame>>,
    tap: &crate::ports::execution_tap::Tap,
    context: &mut RealtimeContext,
    config: &AttestedWorkerConfig,
    enclave_attested_worker: &EnclaveAttestedWorker,
    partner_credentials: &SharedPartnerCredentialRepository,
    completion_upstream: &SharedCompletionUpstreamPort,
    moderation_reporter: &SharedModerationResultReporter,
    sender: &RealtimeSender,
    start_frame: &EncryptedRealtimeFrame,
    selected_fence: &crate::domain::credential::PartnerCredentialFence,
    url: &str,
    noise_session: &Arc<Mutex<NoiseSession>>,
    upstream_write: &mut RealtimeWebSocketWrite,
    upstream_read: &mut RealtimeWebSocketRead,
    stream_observation: &mut crate::application::observation::StreamObservation,
    progress: &mut SessionProgress,
) -> RealtimeResult<SessionControl> {
    let frame = inbound_frame.map_err(|error| {
        AttestedWorkerError::runtime(
            crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeClientFrameReadFailed,
            "receive realtime client frame",
            error,
        )
    })?;
    let Some(frame) = frame else {
        stream_observation.finish(primerouter_core::observation::ObservationOutcome::Cancelled);
        crate::application::observation::outcome(
            primerouter_core::observation::ObservationOutcome::Cancelled,
        );
        tap.websocket_message("outbound", &Message::Close(None));
        super::preparation::cancel(context);
        let _ = upstream_write.send(Message::Close(None)).await;
        if progress.pending_responses_client_messages.in_flight()
            && let Some(turn_id) = progress
                .pending_responses_client_messages
                .current_request_id()
        {
            let request = realtime_receipt_request(context, turn_id.as_str());
            request
                .observed_upstream
                .recorder()
                .record_delivery_cancellation();
            let facts = request.observed_upstream.facts().snapshot();
            let latency = progress
                .current_responses_turn_latency
                .as_ref()
                .map(RealtimeTurnLatencyState::metrics)
                .unwrap_or_default()
                .with_connection_metrics(
                    &context
                        .connection_metrics
                        .lock()
                        .unwrap_or_else(|p| p.into_inner()),
                );
            if let Some(fp) = context.fingerprint_for_turn(turn_id.as_str()) {
                crate::infrastructure::compat_session::on_realtime_turn_completed(
                    &fp.binding.binding_id,
                    &fp.identity.session_id,
                    turn_id.as_str().to_owned(),
                    context.start.model.clone(),
                    &facts,
                    Some(&latency),
                );
            }
        }
        return Ok(SessionControl::Close);
    };
    match frame.kind {
        RealtimeFrameKind::ClientMessage => {
            let current = partner_credentials.get(selected_fence).ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::CompletionRouteCredentialIdentityMismatch,
                    "authorize realtime turn",
                    "active credential binding is unavailable",
                )
            })?;
            current.require_execution_route(
                &context.start.execution_route_policy,
                &context.start.llm_provider_code,
                &context.start.model,
                &context.start.allowed_upstream_domains,
                context.start.allow_byok_exact_hosts,
            )?;
            if current.token_revision() >= context.credential.token_revision() {
                context.credential = current;
            } else {
                context.credential.account_tier = current.account_tier.clone();
            }

            let mut frame = frame;
            let payload = frame.payload.take().ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::RealtimeClientMessagePayloadMissing,
                    "receive realtime client message",
                    "missing encrypted request content",
                )
            })?;
            let bytes = noise_session
                .lock()
                .await
                .decrypt_attested_worker_bytes(&payload)
                .map_err(|error| {
                    AttestedWorkerError::runtime(
                        AttestedWorkerRuntimeStatus::RealtimeClientFrameDecryptFailed,
                        "decrypt realtime client frame",
                        error,
                    )
                })?;
            drop(payload);
            let Some((frame, incoming)) = super::content_transfer::receive(
                bytes,
                frame,
                context,
                progress,
                sender,
                start_frame,
                noise_session,
            )
            .await?
            else {
                return Ok(SessionControl::Continue);
            };
            let super::content_transfer::Incoming {
                message: plaintext,
                history,
            } = incoming;
            let turn_request_id = frame.turn_request_id.trim().to_string();
            let turn_request_id_for_tap = turn_request_id.clone();
            tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
                observation = "turn", stage = "realtime.turn", state = "received",
                request.id = crate::application::observation::correlation_id(&frame.turn_request_id));
            let plaintext = Arc::new(plaintext);
            tap.select_payload(&plaintext);
            sender
                .execution
                .observe_selected_context(context, &turn_request_id_for_tap);
            tap.metadata_json("realtime-context", || {
                serde_json::json!({
                    "requestId": context.start.request_id,
                    "turnRequestId": turn_request_id_for_tap,
                    "sessionId": start_frame.session_id,
                    "agentContext": context.start.agent_context,
                })
            });
            tap.bytes("client-request", plaintext.as_bytes());
            let is_responses_endpoint =
                attested_worker_realtime_inbound_is_responses(&context.start);
            if is_responses_endpoint
                && let Some(wire_text) =
                    sanitize_responses_websocket_interrupt_message(&plaintext)?
            {
                if !context
                    .http_fallback
                    .load(std::sync::atomic::Ordering::Acquire)
                {
                    tap.websocket_message("outbound", &Message::Text(wire_text.clone()));
                    upstream_write
                        .send(Message::Text(wire_text))
                        .await
                        .map_err(|error| {
                            openai_realtime_transport_error(
                                context,
                                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteFailed,
                                primerouter_error_contract::ErrorCause::source(error),
                            )
                        })?;
                }
                return Ok(SessionControl::Continue);
            }
            let (bound_request, admitted_responses) =
                admit_responses_realtime_client_message(context, &plaintext, history)?;
            // Keep the authenticated source for failure receipts too, before
            // moderation can finish the turn. Queued turns must not replace
            // the active turn's recovery source.
            if !progress.pending_responses_client_messages.in_flight() {
                let request_fingerprint = context.fingerprint_for_turn(&turn_request_id);
                *context
                    .current_responses_source_request
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()) =
                    Some(Arc::new(RealtimeActiveRequest {
                        request_id: turn_request_id.clone(),
                        request: bound_request.clone(),
                        request_fingerprint,
                        mapping_context: None,
                        mapping_status: None,
                        directory_mapping: None,
                    }));
            }
            let execution_id = format!(
                "rt-{}",
                sha256_hex(
                    format!(
                        "{}:{}:{}",
                        &context.start.request_id, turn_request_id, frame.sequence
                    )
                    .as_bytes()
                )
            );
            crate::application::upstream_signal::require_policy_version(
                frame.selected_moderation_policy_version,
            )?;
            if frame.selected_moderation_execution_mode
                != crate::domain::relay_protocol::ModerationExecutionMode::Disabled
            {
                if let Err(error) = crate::application::moderation::moderate_realtime_message(
                    partner_credentials.clone(),
                    Arc::clone(completion_upstream),
                    Arc::clone(moderation_reporter),
                    if turn_request_id.is_empty() {
                        &context.start.request_id
                    } else {
                        &turn_request_id
                    },
                    &execution_id,
                    &context.start.llm_provider_code,
                    &context.start.model,
                    &context.credential.channel_code,
                    &plaintext,
                    admitted_responses.as_ref(),
                    context.start.public_contract.clone(),
                    context.start.request_fingerprint.clone(),
                    frame.selected_moderation_execution_mode,
                    frame.selected_moderation_policy_version,
                    &frame.selected_moderation_decision_id,
                    &frame.selected_moderation_threshold_scheme_id,
                )
                .await
                {
                    if is_responses_endpoint && !turn_request_id.is_empty() {
                        if let Some(inflight_turn_id) = progress
                            .pending_responses_client_messages
                            .current_request_id()
                            .map(|id| id.as_str().to_owned())
                            .filter(|id| id != &turn_request_id)
                        {
                            // Turn 2 moderation rejection terminates the session while Turn 1
                            // is still in flight; settle Turn 1's failure receipt first.
                            super::preparation::cancel(context);
                            send_realtime_failure_receipt(
                                sender,
                                start_frame,
                                progress.outgoing_sequence,
                                enclave_attested_worker,
                                context,
                                &inflight_turn_id,
                                &error,
                                progress.current_responses_turn_latency.as_ref(),
                            )
                            .await?;
                            progress.outgoing_sequence =
                                progress.outgoing_sequence.saturating_add(1);
                        }
                        send_realtime_failure_receipt(
                            sender,
                            start_frame,
                            progress.outgoing_sequence,
                            enclave_attested_worker,
                            context,
                            &turn_request_id,
                            &error,
                            None,
                        )
                        .await?;
                        progress.outgoing_sequence =
                            progress.outgoing_sequence.saturating_add(1);
                        return Ok(SessionControl::Finished);
                    }
                    return Err(error);
                }
            }
            if is_responses_endpoint && progress.pending_responses_client_messages.in_flight() {
                let turn_request_id =
                    RealtimeTurnRequestId::parse(turn_request_id).map_err(|error| {
                        AttestedWorkerError::runtime(
                            AttestedWorkerRuntimeStatus::RealtimeTurnRequestIdInvalid,
                            "parse queued realtime turn request id",
                            error,
                        )
                    })?;
                progress
                    .pending_responses_client_messages
                    .enqueue(turn_request_id, bound_request);
                return Ok(SessionControl::Continue);
            }
            {
                let turn_request_id = RealtimeTurnRequestId::parse(turn_request_id.as_str())
                    .map_err(|error| {
                        AttestedWorkerError::runtime(
                            AttestedWorkerRuntimeStatus::RealtimeTurnRequestIdInvalid,
                            "parse realtime turn request id",
                            error,
                        )
                    })?;
                progress
                    .pending_responses_client_messages
                    .begin(turn_request_id)
                    .map_err(|error| {
                        AttestedWorkerError::runtime(
                            AttestedWorkerRuntimeStatus::RealtimeTurnQueueRestoreFailed,
                            "begin Responses WebSocket turn",
                            error,
                        )
                    })?;
                if let Some(id) = progress
                    .pending_responses_client_messages
                    .current_request_id()
                {
                    crate::application::observation::activate_turn(id.as_str());
                }
                progress.current_responses_turn_latency = Some(RealtimeTurnLatencyState::new());
            }
            let compiled = compile_responses_realtime_client_message(
                config,
                context,
                &turn_request_id,
                &bound_request,
            )
            .await?;
            if let Some(turn_id) = progress
                .pending_responses_client_messages
                .current_request_id()
            {
                *context
                    .transport_turn_id
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()) = turn_id.as_str().to_owned();
            }
            let (plaintext, preflight_recovery_applied) = {
                match preflight_openai_responses_realtime_turn(
                    config,
                    context,
                    url,
                    upstream_write,
                    upstream_read,
                    compiled.body,
                    &progress.last_responses_turn_state,
                    progress.last_responses_turn_finished_at,
                )
                .await?
                {
                    OpenAiResponsesRealtimePreflightOutcome::Send {
                        message,
                        recovery_applied,
                    } => (message, recovery_applied),
                    OpenAiResponsesRealtimePreflightOutcome::FailClose { reason } => {
                        let error = AttestedWorkerError::upstream_response_failure_message(
                            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketBoundConnectionUnavailable,
                            OPENAI_RESPONSES_WS_UPSTREAM_NAME,
                            reason.clone(),
                        );
                        if send_inflight_transport_receipt(
                            sender,
                            start_frame,
                            progress.outgoing_sequence,
                            enclave_attested_worker,
                            context,
                            &progress.pending_responses_client_messages,
                            &error,
                            progress.current_responses_turn_latency.as_ref(),
                        )
                        .await?
                        {
                            progress.outgoing_sequence =
                                progress.outgoing_sequence.saturating_add(1);
                        }
                        sender
                                        .send(Ok(realtime_frame(
                                            start_frame,
                                            progress.outgoing_sequence,
                                            RealtimeFrameKind::Close,
                                            String::new(),
                                            None,
                                            Some(reason),
                                            None,
                                            None,
                                            false,
                                        )))
                                        .await
                                        .map_err(|error| {
                                            AttestedWorkerError::runtime(
                                                crate::domain::error::AttestedWorkerRuntimeStatus::RealtimePreflightFailureCloseFrameWriteFailed,
                                                "send realtime preflight failure close frame",
                                                error,
                                            )
                                        })?;
                        return Ok(SessionControl::Close);
                    }
                }
            };
            let transport_retry_message = is_responses_endpoint.then(|| plaintext.clone());
            if let Some(turn_latency) = progress.current_responses_turn_latency.as_mut() {
                turn_latency.mark_upstream_started();
            }
            if let Err(error) = send_realtime_client_text_and_record(
                context,
                config,
                upstream_write,
                upstream_read,
                plaintext,
                compiled.outbound_headers,
                compiled.session_state,
                progress,
            )
            .await
            {
                {
                    let retry_text = if super::preparation::send_transport_failure(&error) {
                        openai_responses_realtime_transport_retry_message(
                            context,
                            RealtimeIoStage::WriteUpstream,
                            progress.current_turn_semantic_output_sent,
                            progress.current_turn_transport_retry_tried,
                            transport_retry_message.as_ref(),
                        )?
                        .cloned()
                    } else {
                        None
                    };
                    if let Some(retry_text) = retry_text {
                        if preflight_recovery_applied {
                            progress.current_turn_recovery_tried = true;
                        }
                        reconnect_openai_responses_realtime_transport_retry(
                            config,
                            context,
                            url,
                            upstream_write,
                            upstream_read,
                            &retry_text,
                            progress,
                        )
                        .await?;
                        return Ok(SessionControl::Continue);
                    }
                }
                return Err(error);
            }
            if preflight_recovery_applied {
                progress.current_turn_recovery_tried = true;
            }
        }
        RealtimeFrameKind::Close => {
            tap.websocket_message("outbound", &Message::Close(None));
            super::preparation::cancel(context);
            // Close the actual transport before selecting the cancellation snapshot. In the
            // HTTP alternative this aborts and joins the original upstream task as well.
            let close_timeout = crate::domain::worker_runtime_policy::current()?
                .document
                .codex_responses_websocket
                .write_timeout_ms;
            let _ =
                tokio::time::timeout(Duration::from_millis(close_timeout), upstream_write.close())
                    .await;
            if progress.pending_responses_client_messages.in_flight()
                && let Some(turn_id) = progress
                    .pending_responses_client_messages
                    .current_request_id()
            {
                send_realtime_cancellation_receipt(
                    sender,
                    start_frame,
                    progress.outgoing_sequence,
                    enclave_attested_worker,
                    context,
                    turn_id.as_str(),
                    progress.current_responses_turn_latency.as_ref(),
                )
                .await?;
                progress.outgoing_sequence = progress.outgoing_sequence.saturating_add(1);
            }
            sender
                            .send(Ok(realtime_frame(
                                start_frame,
                                progress.outgoing_sequence,
                                RealtimeFrameKind::Close,
                                String::new(),
                                None,
                                frame.close_reason.trim().to_string().into(),
                                None,
                                None,
                                false,
                            )))
                            .await
                            .map_err(|error| {
                                AttestedWorkerError::runtime(
                                    crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeCloseFrameWriteFailed,
                                    "send realtime close frame",
                                    error,
                                )
                            })?;
            return Ok(SessionControl::Close);
        }
        other => {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::RealtimeClientFrameKindUnexpected,
                "receive realtime client frame",
                format!("unexpected realtime client frame kind {:?}", other),
            ));
        }
    }
    Ok(SessionControl::Continue)
}

#[derive(serde::Serialize)]
struct OutboundResponsesInterrupt<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    response_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<&'a str>,
}

fn sanitize_responses_websocket_interrupt_message(
    plaintext: &str,
) -> AttestedWorkerResult<Option<String>> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(plaintext) else {
        return Ok(None);
    };
    let Some(object) = value.as_object() else {
        return Ok(None);
    };
    if object
        .get("type")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        != Some("response.interrupt")
    {
        return Ok(None);
    }
    let response_id = object
        .get("response_id")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::RealtimeWebSocketPayloadJsonInvalid,
                "sanitize Responses WebSocket interrupt frame",
                "response.interrupt requires a non-empty string response_id",
            )
        })?;
    let mode = object
        .get("mode")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let wire_text = serde_json::to_string(&OutboundResponsesInterrupt {
        kind: "response.interrupt",
        response_id,
        mode,
    })
    .map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketRequestSerializationFailed,
            "serialize Responses WebSocket interrupt frame",
            error,
        )
    })?;
    Ok(Some(wire_text))
}
