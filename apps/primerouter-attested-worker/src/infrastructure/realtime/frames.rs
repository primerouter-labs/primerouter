use super::*;
use crate::domain::error::AttestedWorkerRuntimeStatus;

pub(super) fn ensure_session_start_frame(frame: &EncryptedRealtimeFrame) -> RealtimeResult<()> {
    if frame.kind != RealtimeFrameKind::SessionStart {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeSessionStartFrameKindInvalid,
            "validate realtime session start frame",
            "first realtime frame must be session_start",
        ));
    }
    if frame.session_id.trim().is_empty() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeSessionIdMissing,
            "validate realtime session start frame",
            "realtime session_id is required",
        ));
    }
    if frame.request_id.trim().is_empty() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeRequestIdMissing,
            "validate realtime session start frame",
            "realtime request_id is required",
        ));
    }
    if frame.noise_handshake_b64.trim().is_empty() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeNoiseHandshakeMissing,
            "validate realtime session start frame",
            "realtime noise_handshake_b64 is required",
        ));
    }
    if frame.inbound_operation.trim().is_empty() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeInboundOperationMissing,
            "validate realtime session start frame",
            "realtime inbound_operation is required",
        ));
    }
    Ok(())
}

pub(super) fn ensure_frame_matches_start(
    frame: &EncryptedRealtimeFrame,
    start: &AttestedWorkerRealtimeStart,
) -> RealtimeResult<()> {
    if frame.request_id != start.request_id {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeFrameRequestIdMismatch,
            "validate realtime frame",
            "frame request id does not match session start",
        ));
    }
    if frame.llm_provider_code != start.llm_provider_code {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeFrameProviderMismatch,
            "validate realtime frame",
            "frame provider does not match session start",
        ));
    }
    if frame.model != start.model {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeFrameModelMismatch,
            "validate realtime frame",
            "frame model does not match session start",
        ));
    }
    if crate::domain::realtime::RealtimeInboundOperation::from_wire_name(&frame.inbound_operation)
        != Some(start.inbound_operation)
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeFrameInboundOperationMismatch,
            "validate realtime frame",
            "frame inbound operation does not match session start",
        ));
    }
    Ok(())
}

pub(super) fn realtime_frame(
    start_frame: &EncryptedRealtimeFrame,
    sequence: u64,
    kind: RealtimeFrameKind,
    noise_handshake_b64: String,
    payload: Option<WireNoisePayload>,
    close_reason: Option<String>,
    usage_receipt_json: Option<String>,
    codex_turn_state: Option<String>,
    resume_checkpoint_committed: bool,
) -> EncryptedRealtimeFrame {
    EncryptedRealtimeFrame {
        session_id: start_frame.session_id.clone(),
        request_id: start_frame.request_id.clone(),
        turn_request_id: String::new(),
        sequence,
        kind,
        llm_provider_code: String::new(),
        model: String::new(),
        reasoning_effort: String::new(),
        reasoning_policy_json: String::new(),
        inbound_operation: String::new(),
        selected_partner_llm_account_key: String::new(),
        selected_llm_provider_channel_code: String::new(),
        selected_reasoning_source_key: String::new(),
        upstream_route: None,
        noise_handshake_b64,
        payload,
        close_reason: close_reason.unwrap_or_default(),
        usage_receipt_json: usage_receipt_json.unwrap_or_default(),
        codex_turn_state: codex_turn_state.unwrap_or_default(),
        resume_session: false,
        resume_after_sequence: 0,
        received_sequence: 0,
        terminal_received: false,
        resume_checkpoint_committed,
        session_epoch: start_frame.session_epoch,
        downstream_event_id: realtime_downstream_event_id(start_frame, sequence),
        selected_runtime_config_revision: 0,
        selected_credential_registration_id: String::new(),
        selected_credential_binding_id: String::new(),
        selected_attested_worker_generation: 0,
        selected_moderation_execution_mode:
            crate::domain::relay_protocol::ModerationExecutionMode::Disabled,
        selected_moderation_policy_version: 0,
        selected_moderation_decision_id: String::new(),
        selected_moderation_threshold_scheme_id: String::new(),
        request_fingerprint_context_json: String::new(),
        failure: None,
        quota_windows: Vec::new(),
    }
}

pub(super) fn realtime_error_frame(
    start_frame: &EncryptedRealtimeFrame,
    sequence: u64,
    error: &AttestedWorkerError,
) -> EncryptedRealtimeFrame {
    let decision = ErrorClassifier::classify_worker_error(error);
    let mut frame = realtime_frame(
        start_frame,
        sequence,
        RealtimeFrameKind::Error,
        String::new(),
        None,
        Some(decision.canonical_error_code.clone()),
        None,
        None,
        false,
    );
    frame.failure = Some(decision);
    frame
}

pub(super) fn realtime_downstream_event_id(
    start_frame: &EncryptedRealtimeFrame,
    sequence: u64,
) -> String {
    format!(
        "{}:{}:{}",
        start_frame.session_id, start_frame.session_epoch, sequence
    )
}
