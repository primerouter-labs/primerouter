//! Original upstream observation, content projection and delivery of the current turn.
use super::*;

pub(super) async fn handle(
    text: String,
    tap: &crate::ports::execution_tap::Tap,
    context: &RealtimeContext,
    config: &AttestedWorkerConfig,
    enclave_attested_worker: &EnclaveAttestedWorker,
    moderation_reporter: &SharedModerationResultReporter,
    sender: &RealtimeSender,
    start_frame: &EncryptedRealtimeFrame,
    url: &str,
    noise_session: &Arc<Mutex<NoiseSession>>,
    upstream_write: &mut RealtimeWebSocketWrite,
    upstream_read: &mut RealtimeWebSocketRead,
    stream_observation: &mut crate::application::observation::StreamObservation,
    progress: &mut SessionProgress,
) -> RealtimeResult<SessionControl> {
    let text = Arc::new(text);
    stream_observation.received(text.len(), "text");
    let execution_id = progress
        .pending_responses_client_messages
        .current_request_id()
        .map(|id| id.as_str().to_owned())
        .unwrap_or_else(|| {
            format!(
                "{}:{}",
                &context.start.request_id, progress.client_messages_sent
            )
        });
    let upstream_observation = observe_realtime_usage(context, &execution_id, &text)?;
    if upstream_observation.rate_limit_event
        && let Ok(pinned) = context.pinned_configuration()
        && let Ok(obs) = crate::domain::error_classifier::extract_vendor_quota_snapshot(
            pinned,
            crate::domain::error_classifier::VendorQuotaSource::CodexWham,
            &text,
            &reqwest::header::HeaderMap::new(),
            now_unix_millis_best_effort(),
        )
        && !obs.windows.is_empty()
    {
        *context.upstream_quota_windows.lock().await = obs.windows;
    }
    if progress
        .upstream_signal_observer
        .as_ref()
        .is_none_or(|(id, _)| *id != execution_id)
    {
        progress.upstream_signal_observer =
            crate::application::upstream_signal::UpstreamSignalObserver::new(
                progress
                    .pending_responses_client_messages
                    .current_request_id()
                    .map(RealtimeTurnRequestId::as_str)
                    .unwrap_or(&context.start.request_id),
                progress
                    .last_client_message_sent
                    .clone()
                    .unwrap_or_default(),
                Arc::clone(moderation_reporter),
                crate::infrastructure::provider::error_identity::signal_interpreter(
                    &realtime_receipt_request(context, &execution_id),
                )?,
            )
            .map(|observer| (execution_id.clone(), observer.for_execution(&execution_id)));
    }
    let matched_signal = if let Some((_, observer)) = &progress.upstream_signal_observer {
        observer.observe_json(text.as_bytes()).await
    } else {
        false
    };
    let response_headers = context.upstream_response_headers.lock().await.clone();
    let mut error_event = classify_openai_realtime_error_event(
        &upstream_observation,
        &text,
        context,
        response_headers.as_ref(),
    )?;
    if matched_signal && let Some(error) = error_event.as_mut() {
        error.override_content_policy_violation();
    }
    if !upstream_observation.valid {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeWebSocketPayloadJsonInvalid,
            "decode upstream realtime event",
            "upstream realtime event is invalid",
        ));
    }
    let is_terminal_event = upstream_observation.response_terminal;
    let is_responses_endpoint = attested_worker_realtime_inbound_is_responses(&context.start);
    {
        if let Some(turn_latency) = progress.current_responses_turn_latency.as_mut() {
            turn_latency.mark_upstream_first_event();
        }
    }
    if should_ignore_openai_responses_realtime_idle_error(
        is_responses_endpoint,
        progress.pending_responses_client_messages.in_flight(),
        error_event.as_ref(),
        progress.last_responses_turn_finished_at,
    ) {
        return Ok(SessionControl::Continue);
    }
    if error_event.is_none() {
        if let Some(response_id) = upstream_observation.response_id.clone() {
            progress.last_response_id = Some(response_id.clone());
            {
                progress.current_responses_turn_response_id = Some(response_id);
            }
        }
        collect_responses_realtime_credentials(
            &text,
            &mut progress.current_responses_turn_credentials,
        );
        {
            collect_openai_responses_realtime_tool_call_replay_context(
                context,
                SourceText::from(Arc::clone(&text)),
                &mut progress.current_responses_turn_replay_context,
            )?;
        }
        if is_terminal_event && is_responses_endpoint {
            complete_openai_responses_realtime_turn_state(
                context,
                progress.last_client_message_sent.as_ref(),
                &mut progress.current_responses_turn_response_id,
                &progress.current_responses_turn_previous_replay,
                &mut progress.current_responses_turn_replay_context,
                &mut progress.last_responses_turn_state,
            )?;
            progress.last_responses_turn_finished_at = Some(Instant::now());
        }
    }
    if let Some(error_event) = error_event.as_ref() {
        if !error_event.classified.quota_windows.is_empty() {
            *context.upstream_quota_windows.lock().await =
                error_event.classified.quota_windows.clone();
        }
        let retry_text = if !progress.current_turn_semantic_output_sent
            && !progress.current_turn_recovery_tried
        {
            let compat_retry = retry_openai_responses_realtime_client_message_after_error_event(
                context,
                error_event.reason,
                progress.last_client_message_sent.as_ref(),
                &progress.last_responses_turn_state,
            )?;
            if compat_retry.is_some() {
                compat_retry
            } else if error_event.reason == RealtimeRecoveryReason::WsConnectionLimitReached {
                recover_openai_responses_realtime_message_for_reconnect(
                    context,
                    progress.last_client_message_sent.as_ref(),
                    &progress.last_responses_turn_state,
                )?
            } else {
                None
            }
        } else {
            None
        };
        if (error_event.reason != RealtimeRecoveryReason::WsConnectionLimitReached
            || retry_text.is_none())
            && let Some(signal) = realtime_upstream_status_signal(error_event)
        {
            report_realtime_upstream_status_signal(context, &start_frame.request_id, &signal).await;
        }
        // Discard any buffered bootstrap frames and uncommitted credentials
        // from the failed upstream attempt.
        progress.reset_current_turn_output_state();
        if let Some(retry_text) = retry_text {
            {
                progress.current_turn_recovery_tried = true;
            }
            tap.websocket_message("outbound", &Message::Close(None));
            let _ = upstream_write.send(Message::Close(None)).await;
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
            let retry_text = { validate_responses_wire_message(context, retry_text)? };
            let wire_text = super::super::preparation::prepare(
                context,
                config,
                upstream_write,
                upstream_read,
                retry_text.clone(),
                true,
            )
            .await?;
            tap.websocket_source_sent(&wire_text);
            begin_realtime_upstream_call(context);
            upstream_write
                                    .send_body(wire_text)
                                    .await
                                    .map_err(|error| {
                                        openai_realtime_transport_error(
                                            context,
                                            crate::domain::error::AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteFailed,ErrorCause::source(error),
                                        )
                                    })?;
            super::super::preparation::sent(context);
            record_realtime_client_message_sent(retry_text, progress);
            {
                reopen_realtime_turn(&mut progress.pending_responses_client_messages)?;
                progress.current_turn_recovery_tried = true;
            }

            return Ok(SessionControl::Continue);
        }
        let provider = { OPENAI_RESPONSES_WS_UPSTREAM_NAME };
        let error = error_event.to_attested_worker_error(provider);
        if is_responses_endpoint
            && let Some(turn_request_id) = progress
                .pending_responses_client_messages
                .current_request_id()
                .map(RealtimeTurnRequestId::as_str)
        {
            send_realtime_failure_receipt(
                sender,
                start_frame,
                progress.outgoing_sequence,
                enclave_attested_worker,
                context,
                turn_request_id,
                &error,
                progress.current_responses_turn_latency.as_ref(),
            )
            .await?;
            return Ok(SessionControl::Finished);
        }
        return Err(error);
    }
    if is_responses_endpoint
        && progress.pending_responses_client_messages.in_flight()
        && !progress.current_turn_semantic_output_sent
        && upstream_observation.pre_output_wait
        && !is_terminal_event
    {
        progress
            .current_turn_pre_output_buffer
            .push_back(Arc::clone(&text));
        return Ok(SessionControl::Continue);
    }
    let turn_request_id = progress
        .pending_responses_client_messages
        .current_request_id()
        .map(|id| id.as_str().to_owned())
        .unwrap_or_default();
    while let Some(buffered_text) = progress.current_turn_pre_output_buffer.pop_front() {
        tap.bytes("client-response", buffered_text.as_bytes());
        send_encrypted_realtime_text_with_checkpoint_marker(
            sender,
            start_frame,
            progress.outgoing_sequence,
            noise_session,
            enclave_attested_worker,
            context,
            &turn_request_id,
            &buffered_text,
            false,
            progress.current_responses_turn_latency.as_mut(),
            None,
        )
        .await?;
        stream_observation.sent(buffered_text.len());
        progress.current_turn_downstream_messages_sent = progress
            .current_turn_downstream_messages_sent
            .saturating_add(1);
        progress.downstream_attested_worker_messages_sent = progress
            .downstream_attested_worker_messages_sent
            .saturating_add(1);
        progress.outgoing_sequence += 1;
    }
    if is_responses_endpoint && progress.pending_responses_client_messages.in_flight() {
        progress.current_turn_semantic_output_sent = true;
    }
    let commits_resume_checkpoint = should_mark_realtime_resume_checkpoint_committed(
        is_responses_endpoint,
        error_event.is_none(),
        is_terminal_event,
    );
    if commits_resume_checkpoint {
        progress
            .pending_responses_client_messages
            .mark_terminal()
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::RealtimeTurnQueueRestoreFailed,
                    "commit Responses WebSocket terminal event",
                    error,
                )
            })?;
    }
    tap.bytes("client-response", text.as_bytes());
    let available_content = if commits_resume_checkpoint {
        Some(super::super::content_transfer::retained_for_turn(
            context,
            progress,
            &turn_request_id,
        )?)
    } else {
        None
    };
    send_encrypted_realtime_text_with_checkpoint_marker(
        sender,
        start_frame,
        progress.outgoing_sequence,
        noise_session,
        enclave_attested_worker,
        context,
        &turn_request_id,
        &text,
        commits_resume_checkpoint,
        progress.current_responses_turn_latency.as_mut(),
        available_content,
    )
    .await?;
    stream_observation.sent(text.len());
    progress.current_turn_downstream_messages_sent = progress
        .current_turn_downstream_messages_sent
        .saturating_add(1);
    progress.downstream_attested_worker_messages_sent = progress
        .downstream_attested_worker_messages_sent
        .saturating_add(1);
    progress.outgoing_sequence += 1;
    if commits_resume_checkpoint {
        // Persist verified encrypted_content hashes into the binding-scoped
        // session credential ledger before dropping the completed turn's source.
        let turn_credentials = std::mem::take(&mut progress.current_responses_turn_credentials);
        if !turn_credentials.is_empty() {
            let turn_fingerprint = context
                .current_responses_source_request
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .as_ref()
                .and_then(|active| active.request_fingerprint.clone())
                .or_else(|| context.start.request_fingerprint.clone());
            if let Some(fp) = turn_fingerprint.as_ref()
                && let Some(cred_ctx) =
                    crate::infrastructure::message_context::SessionCredentialContext::for_fingerprint_context(
                        config,
                        &context.relay_channel,
                        fp,
                    )
                && let Err(error) = cred_ctx.record(turn_credentials).await
            {
                tracing::warn!(%error, "Failed to persist realtime session credential ledger");
            }
        }
        progress.reset_current_turn_output_state();
        // Ciphertext and the signed receipt have been enqueued. Recovery keeps
        // those exact frames/facts; the completed turn needs no plaintext DOMs.
        context
            .current_responses_source_request
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(next_turn) = progress
            .pending_responses_client_messages
            .complete_and_advance()
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::RealtimeTurnQueueRestoreFailed,
                    "advance Responses WebSocket turn",
                    error,
                )
            })?
        {
            progress.current_responses_turn_latency = Some(RealtimeTurnLatencyState::new());
            let (queued_request_id, queued_request) = next_turn.into_parts();
            crate::application::observation::activate_turn(queued_request_id.as_str());
            let compiled = compile_responses_realtime_client_message(
                config,
                context,
                queued_request_id.as_str(),
                &queued_request,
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
            let (next_message, preflight_recovery_applied) =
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
                                                    crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeQueuedPreflightCloseFrameWriteFailed,
                                                    "send queued realtime preflight failure close frame",
                                                    error,
                                                )
                                            })?;
                        return Ok(SessionControl::Close);
                    }
                };
            let queued_transport_retry_message = next_message.clone();
            if let Some(turn_latency) = progress.current_responses_turn_latency.as_mut() {
                turn_latency.mark_upstream_started();
            }
            if let Err(error) = send_realtime_client_text_and_record(
                context,
                config,
                upstream_write,
                upstream_read,
                next_message,
                compiled.outbound_headers,
                compiled.session_state,
                progress,
            )
            .await
            {
                let retry_text = if super::super::preparation::send_transport_failure(&error) {
                    openai_responses_realtime_transport_retry_message(
                        context,
                        RealtimeIoStage::WriteUpstream,
                        progress.current_turn_semantic_output_sent,
                        progress.current_turn_transport_retry_tried,
                        Some(&queued_transport_retry_message),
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
                return Err(error);
            }
            if preflight_recovery_applied {
                progress.current_turn_recovery_tried = true;
            }
        } else {
            progress.current_responses_turn_latency = None;
        }
    }
    if let Some(error_event) = error_event {
        sender
                                .send(Ok(realtime_frame(
                                    start_frame,
                                    progress.outgoing_sequence,
                                    RealtimeFrameKind::Close,
                                    String::new(),
                                    None,
                                    Some(format!(
                                        "upstream error event: {} recoverable={}",
                                        error_event.reason, error_event.recoverable
                                    )),
                                    None,
                                    None,
                                    false,
                                )))
                                .await
                                .map_err(|error| {
                                    AttestedWorkerError::runtime(
                                        crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeUpstreamErrorCloseFrameWriteFailed,
                                        "send realtime upstream error close frame",
                                        error,
                                    )
                                })?;
        return Ok(SessionControl::Close);
    }
    Ok(SessionControl::Continue)
}
