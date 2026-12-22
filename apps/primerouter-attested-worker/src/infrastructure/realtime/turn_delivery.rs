//! Encrypted turn output and receipt delivery, with explicit checkpoint commits.
use super::*;

pub(super) async fn send_encrypted_realtime_text_with_checkpoint_marker(
    sender: &RealtimeSender,
    start_frame: &EncryptedRealtimeFrame,
    sequence: u64,
    noise_session: &Arc<Mutex<NoiseSession>>,
    enclave_attested_worker: &EnclaveAttestedWorker,
    context: &RealtimeContext,
    turn_request_id: &str,
    text: &str,
    resume_checkpoint_committed: bool,
    turn_latency: Option<&mut RealtimeTurnLatencyState>,
    available_content: Option<Vec<String>>,
) -> RealtimeResult<()> {
    crate::application::observation::measure("realtime.encrypt_queue", async {
    let directory_mapping = realtime_directory_mapping(context)?;
    let payload = serde_json::json!({
        "directoryMappingVersion": primerouter_compat_contract::agent::AGENT_DIRECTORY_MAPPING_VERSION,
        "message": text,
        "directoryMapping": directory_mapping,
        "availableContentHashes": available_content,
    });
    let encrypted = {
        let mut session = noise_session.lock().await;
        session
            .encrypt_attested_worker_large_json(&payload)
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeWorkerFrameEncryptFailed,
                    "encrypt realtime worker frame",
                    error,
                )
            })?
    };
    let latency = turn_latency.map(|state| {
        state.mark_first_emit();
        state.metrics()
    });
    let receipt_delivery = realtime_usage_receipt_json(
        enclave_attested_worker,
        context,
        turn_request_id,
        text,
        latency,
    )?;
    let carries_receipt = receipt_delivery.is_some();
    let (usage_receipt_json, terminal_failure, mut quota_windows) = match receipt_delivery {
        Some(delivery) => (
            Some(delivery.usage_receipt_json),
            delivery.terminal_failure,
            delivery.quota_windows,
        ),
        None => (None, None, Vec::new()),
    };
    if carries_receipt && quota_windows.is_empty() {
        quota_windows = context.upstream_quota_windows.lock().await.clone();
    }
    let codex_turn_state = realtime_codex_turn_state(context).await;
    let mut frame = realtime_frame(
        start_frame,
        sequence,
        RealtimeFrameKind::AttestedWorkerMessage,
        String::new(),
        Some(encrypted),
        None,
        usage_receipt_json,
        codex_turn_state,
        resume_checkpoint_committed,
    );
    frame.turn_request_id = turn_request_id.to_string();
    frame.failure = terminal_failure;
    frame.quota_windows = quota_windows;
    sender.send(Ok(frame)).await.map_err(|error| {
        AttestedWorkerError::runtime(
            crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeWorkerFrameWriteFailed,
            "send realtime worker frame",
            error,
        )
    })?;
    if carries_receipt {
        tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
            observation = "receipt", stage = "realtime.deliver_receipt", state = "queued",
            request.id = turn_request_id, sequence, "Turn receipt enqueued for Relay delivery");
    }
    Ok(())

}).await
}

pub(super) async fn send_realtime_failure_receipt(
    sender: &RealtimeSender,
    start_frame: &EncryptedRealtimeFrame,
    sequence: u64,
    enclave_attested_worker: &EnclaveAttestedWorker,
    context: &RealtimeContext,
    turn_request_id: &str,
    error: &AttestedWorkerError,
    turn_latency: Option<&RealtimeTurnLatencyState>,
) -> RealtimeResult<()> {
    context
        .content_offers
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(turn_request_id);
    let mut delivery = realtime_failure_usage_receipt_json(
        enclave_attested_worker,
        context,
        turn_request_id,
        error,
        turn_latency.map(RealtimeTurnLatencyState::metrics),
    )?;
    if delivery.quota_windows.is_empty() {
        delivery.quota_windows = context.upstream_quota_windows.lock().await.clone();
    }
    let mut frame = realtime_frame(
        start_frame,
        sequence,
        RealtimeFrameKind::AttestedWorkerMessage,
        String::new(),
        None,
        None,
        Some(delivery.usage_receipt_json),
        None,
        false,
    );
    frame.turn_request_id = turn_request_id.to_string();
    frame.failure = delivery.terminal_failure;
    frame.quota_windows = delivery.quota_windows;
    sender.send(Ok(frame)).await.map_err(|source| {
        AttestedWorkerError::runtime(
            crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeFailureReceiptWriteFailed,
            "send realtime failure receipt",
            source,
        )
    })?;
    tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
        observation = "receipt", stage = "realtime.deliver_receipt", state = "queued",
        request.id = turn_request_id, sequence, "Failure receipt enqueued for Relay delivery");
    Ok(())
}

pub(super) fn should_mark_realtime_resume_checkpoint_committed(
    is_responses_endpoint: bool,
    is_success_event: bool,
    is_terminal_event: bool,
) -> bool {
    is_responses_endpoint && is_success_event && is_terminal_event
}
