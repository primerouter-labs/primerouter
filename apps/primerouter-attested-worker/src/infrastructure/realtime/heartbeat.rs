use super::progress::{SessionControl, SessionProgress};
use super::*;

pub(super) async fn handle(
    context: &RealtimeContext,
    config: &AttestedWorkerConfig,
    enclave_attested_worker: &EnclaveAttestedWorker,
    sender: &RealtimeSender,
    start_frame: &EncryptedRealtimeFrame,
    url: &str,
    upstream_write: &mut RealtimeWebSocketWrite,
    upstream_read: &mut RealtimeWebSocketRead,
    progress: &mut SessionProgress,
) -> RealtimeResult<SessionControl> {
    if let Err(error) = ping_openai_realtime_upstream(context, upstream_write).await {
        if progress.last_responses_turn_finished_at.is_some()
            && !progress.pending_responses_client_messages.in_flight()
        {
            super::upstream::send_idle_close(sender, start_frame, progress.outgoing_sequence)
                .await?;
            return Ok(SessionControl::Close);
        }
        if let Some(retry_text) = realtime_network_replay_message(
            progress.client_messages_sent,
            progress.downstream_attested_worker_messages_sent,
            progress.current_turn_semantic_output_sent,
            progress.network_recovery_tried,
            progress.first_client_message.as_ref(),
        )
        .cloned()
        {
            progress.network_recovery_tried = true;
            progress.reset_current_turn_output_state();
            let (retry_write, retry_read) =
                reconnect_openai_realtime_and_replay(config, context, url, &retry_text).await?;
            *upstream_write = retry_write;
            *upstream_read = retry_read;
            record_realtime_client_message_sent(retry_text, progress);

            return Ok(SessionControl::Continue);
        }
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
                            Some(format!(
                                "upstream websocket ping failed: {}",
                                error
                            )),
                            None,
                            None,
                            false,
                        )))
                        .await
                        .map_err(|error| {
                            AttestedWorkerError::runtime(
                                crate::domain::error::AttestedWorkerRuntimeStatus::RealtimePingCloseFrameWriteFailed,
                                "send realtime upstream ping close frame",
                                error,
                            )
                        })?;
        return Ok(SessionControl::Close);
    }
    Ok(SessionControl::Continue)
}
