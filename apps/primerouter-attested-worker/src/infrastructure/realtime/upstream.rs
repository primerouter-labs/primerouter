use super::progress::{SessionControl, SessionProgress, reopen_realtime_turn};
use super::*;
use crate::domain::error::AttestedWorkerRuntimeStatus;
use primerouter_error_contract::ErrorCause;

mod text;

pub(super) async fn handle(
    upstream_message: Option<Result<Message, tokio_tungstenite::tungstenite::Error>>,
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
    let Some(upstream_message) = upstream_message else {
        {
            match openai_responses_realtime_transport_close_action(
                context,
                "read_upstream",
                progress.current_turn_semantic_output_sent,
                progress.current_turn_transport_retry_tried,
                progress.last_client_message_sent.as_ref(),
                progress.pending_responses_client_messages.in_flight(),
            )? {
                OpenAiResponsesRealtimeTransportCloseAction::RetryTurn(retry_text) => {
                    let retry_text = retry_text.clone();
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
                OpenAiResponsesRealtimeTransportCloseAction::CloseDownstream => {}
            }
        }
        progress.reset_current_turn_output_state();
        let error = openai_realtime_transport_error(
            context,
            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketStreamClosed,
            ErrorCause::message("upstream websocket closed before terminal response"),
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
            progress.outgoing_sequence = progress.outgoing_sequence.saturating_add(1);
        }
        sender
                        .send(Ok(realtime_frame(
                            start_frame,
                            progress.outgoing_sequence,
                            RealtimeFrameKind::Close,
                            String::new(),
                            None,
                            Some("upstream websocket closed".to_string()),
                            None,
                            None,
                            false,
                        )))
                        .await
                        .map_err(|error| {
                            AttestedWorkerError::runtime(
                                crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeUpstreamEndedCloseFrameWriteFailed,
                                "send realtime upstream close frame",
                                error,
                            )
                        })?;
        return Ok(SessionControl::Close);
    };
    let upstream_message = match upstream_message {
        Ok(message) => message,
        Err(error) => {
            stream_observation.event("read_error");
            match extract_structured_http_error(error) {
                Ok(worker_error) => {
                    if super::preparation::send_transport_failure(&worker_error)
                        && let OpenAiResponsesRealtimeTransportCloseAction::RetryTurn(retry_text) =
                            openai_responses_realtime_transport_close_action(
                                context,
                                "read_upstream",
                                progress.current_turn_semantic_output_sent,
                                progress.current_turn_transport_retry_tried,
                                progress.last_client_message_sent.as_ref(),
                                progress.pending_responses_client_messages.in_flight(),
                            )?
                    {
                        let retry_text = retry_text.clone();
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
                    if let Some(signal) =
                        realtime_upstream_status_signal_from_attested_worker_error(&worker_error)
                    {
                        report_realtime_upstream_status_signal(
                            context,
                            &start_frame.request_id,
                            &signal,
                        )
                        .await;
                    }
                    progress.reset_current_turn_output_state();
                    if send_inflight_transport_receipt(
                        sender,
                        start_frame,
                        progress.outgoing_sequence,
                        enclave_attested_worker,
                        context,
                        &progress.pending_responses_client_messages,
                        &worker_error,
                        progress.current_responses_turn_latency.as_ref(),
                    )
                    .await?
                    {
                        return Ok(SessionControl::Finished);
                    }
                    return Err(worker_error);
                }
                Err(error) => {
                    match openai_responses_realtime_transport_close_action(
                        context,
                        "read_upstream",
                        progress.current_turn_semantic_output_sent,
                        progress.current_turn_transport_retry_tried,
                        progress.last_client_message_sent.as_ref(),
                        progress.pending_responses_client_messages.in_flight(),
                    )? {
                        OpenAiResponsesRealtimeTransportCloseAction::RetryTurn(retry_text) => {
                            let retry_text = retry_text.clone();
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
                        OpenAiResponsesRealtimeTransportCloseAction::CloseDownstream => {}
                    }
                    if progress.last_responses_turn_finished_at.is_some()
                        && !progress.pending_responses_client_messages.in_flight()
                        && is_upstream_disconnect(&error)
                    {
                        send_idle_close(sender, start_frame, progress.outgoing_sequence).await?;
                        return Ok(SessionControl::Close);
                    }
                    let error = openai_realtime_transport_error(
                        context,
                        AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketReadFailed,
                        ErrorCause::source(error),
                    );
                    progress.reset_current_turn_output_state();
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
                        return Ok(SessionControl::Finished);
                    }
                    return Err(error);
                }
            }
        }
    };
    tap.websocket_message("upstream", &upstream_message);
    match upstream_message {
        Message::Text(text) => {
            return text::handle(
                text,
                tap,
                context,
                config,
                enclave_attested_worker,
                moderation_reporter,
                sender,
                start_frame,
                url,
                noise_session,
                upstream_write,
                upstream_read,
                stream_observation,
                progress,
            )
            .await;
        }

        Message::Ping(bytes) => {
            tap.websocket_message("outbound", &Message::Pong(bytes.clone()));
            upstream_write
                            .send(Message::Pong(bytes))
                            .await
                            .map_err(|error| {
                                openai_realtime_transport_error(
                                    context,
                                    crate::domain::error::AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketPongWriteFailed,ErrorCause::source(error),
                                )
                            })?;
        }
        Message::Pong(_) => {}
        Message::Close(close) => {
            let service_restart =
                crate::infrastructure::upstream_websocket::service_restart(close.as_ref());
            let reason = close
                .map(|frame| frame.reason.to_string())
                .filter(|reason| !reason.trim().is_empty());
            {
                match openai_responses_realtime_transport_close_action(
                    context,
                    "read_upstream",
                    progress.current_turn_semantic_output_sent,
                    progress.current_turn_transport_retry_tried,
                    progress.last_client_message_sent.as_ref(),
                    progress.pending_responses_client_messages.in_flight(),
                )? {
                    OpenAiResponsesRealtimeTransportCloseAction::RetryTurn(retry_text) => {
                        let retry_text = retry_text.clone();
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
                    OpenAiResponsesRealtimeTransportCloseAction::CloseDownstream => {}
                }
            }
            progress.reset_current_turn_output_state();
            let error = service_restart.unwrap_or_else(|| {
                openai_realtime_transport_error(
                    context,
                    AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketStreamClosed,
                    ErrorCause::message("upstream websocket closed before terminal response"),
                )
            });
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
                progress.outgoing_sequence = progress.outgoing_sequence.saturating_add(1);
            }
            sender
                            .send(Ok(realtime_frame(
                                start_frame,
                                progress.outgoing_sequence,
                                RealtimeFrameKind::Close,
                                String::new(),
                                None,
                                reason,
                                None,
                                None,
                                false,
                            )))
                            .await
                            .map_err(|error| {
                                AttestedWorkerError::runtime(
                                    crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeUpstreamCloseMessageFrameWriteFailed,
                                    "send realtime upstream close frame",
                                    error,
                                )
                            })?;
            return Ok(SessionControl::Close);
        }
        Message::Binary(_) | Message::Frame(_) => {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::RealtimeUpstreamMessageTypeUnsupported,
                "receive OpenAI realtime message",
                "OpenAI realtime returned an unsupported non-text websocket message",
            ));
        }
    }
    Ok(SessionControl::Continue)
}


fn is_upstream_disconnect(error: &tokio_tungstenite::tungstenite::Error) -> bool {
    use tokio_tungstenite::tungstenite::{Error, error::ProtocolError};

    match error {
        Error::ConnectionClosed | Error::Protocol(ProtocolError::ResetWithoutClosingHandshake) => true,
        Error::Io(source) => matches!(
            source.kind(),
            std::io::ErrorKind::UnexpectedEof
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::BrokenPipe
                | std::io::ErrorKind::NotConnected
        ),
        _ => false,
    }
}

pub(super) async fn send_idle_close(
    sender: &RealtimeSender,
    start_frame: &EncryptedRealtimeFrame,
    sequence: u64,
) -> RealtimeResult<()> {
    sender
        .send(Ok(realtime_frame(
            start_frame,
            sequence,
            RealtimeFrameKind::Close,
            String::new(),
            None,
            None,
            None,
            None,
            false,
        )))
        .await
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::RealtimeUpstreamEndedCloseFrameWriteFailed,
                "deliver closed idle upstream session",
                error,
            )
        })?;
    Ok(())
}
