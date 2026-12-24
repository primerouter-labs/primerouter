use super::content_transfer::PendingContent;
use crate::application::provider_api::usage_receipt_from_json;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::realtime::RelayRealtimeMessage;
use crate::domain::trust::HistoricalTeeProof;
use crate::domain::usage::UsageScope;
use crate::ports::realtime::{
    RelayErrorIdentityDefect, RelayInboundFrame, RelayOutboundFrame, RelayRealtimePayload,
    RelayRealtimeStream, RelayStreamRead,
};
use crate::ports::usage::ClientRequestEvidenceStore;
use primerouter_agent_context::directory::{ContextAlgorithms, DirectoryResponseMapper};
use primerouter_compat_contract::agent::{
    AGENT_DIRECTORY_MAPPING_VERSION, AgentRequestContext, CwdExtractionStatus,
    DirectoryMappingDescriptor,
};
use primerouter_core::relay::RequestReasoningIntent;
use primerouter_error_contract::ApiStatus;
use primerouter_trust::{AttestationDocument, WireNoisePayload, crypto::NoiseSession};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
pub(crate) struct EvidenceScope {
    pub(crate) evidence_store: Arc<dyn ClientRequestEvidenceStore>,
    pub(crate) record_scope: UsageScope,
}

impl EvidenceScope {
    pub(crate) fn discard_unsent(&self, turn_request_id: &str) {
        if turn_request_id.is_empty() {
            return;
        }
        if let Err(error) = self
            .evidence_store
            .discard_unsent_local_turn(&self.record_scope, turn_request_id)
        {
            tracing::warn!(
                request_id = %turn_request_id,
                error = %error,
                "failed to discard unsent realtime turn"
            );
        }
    }

    pub(crate) fn fail_preparation(&self, turn_request_id: &str, failure: &UserClientError) {
        if turn_request_id.is_empty() {
            return;
        }
        if let Err(error) =
            self.evidence_store
                .fail_preparation(&self.record_scope, turn_request_id, failure)
        {
            tracing::warn!(
                request_id = %turn_request_id,
                error = %error,
                "failed to finalize failed realtime turn"
            );
        }
    }

    pub(crate) fn cancel_local(&self, turn_request_id: &str, reason: Option<&str>) {
        if turn_request_id.is_empty() {
            return;
        }
        if let Err(error) =
            self.evidence_store
                .cancel_local_record(&self.record_scope, turn_request_id, reason)
        {
            tracing::warn!(
                request_id = %turn_request_id,
                error = %error,
                "failed to cancel unreceipted realtime turn"
            );
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct SessionContext {
    pub(crate) agent_context: AgentRequestContext,
    pub(crate) relay_model: String,
    pub(crate) cache_session_key: Option<String>,
    pub(crate) reasoning_effort: Option<String>,
    pub(crate) reasoning_intent: Option<RequestReasoningIntent>,
    pub(crate) startup_sandbox_mode: Option<String>,
    pub(crate) service_tier: Option<String>,
}

impl SessionContext {
    pub(crate) fn matches(&self, desired: &Self) -> bool {
        self.relay_model == desired.relay_model
            && self.cache_session_key == desired.cache_session_key
            && self.reasoning_effort == desired.reasoning_effort
            && self.reasoning_intent == desired.reasoning_intent
            && self.startup_sandbox_mode == desired.startup_sandbox_mode
            && self.service_tier == desired.service_tier
            && agent_context_matches_session(&self.agent_context, &desired.agent_context)
    }

    pub(crate) fn recover_cwd_into(
        &self,
        target: &mut AgentRequestContext,
        cache_session_key: Option<&str>,
    ) {
        if self.cache_session_key.as_deref() == cache_session_key {
            target.recover_cwd_from(&self.agent_context);
        }
    }
}

fn agent_context_matches_session(
    left: &AgentRequestContext,
    right: &AgentRequestContext,
) -> bool {
    use CwdExtractionStatus::{Extracted, Recovered};

    let cwd_status_matches = left.cwd_extraction_status == right.cwd_extraction_status
        || matches!(
            (left.cwd_extraction_status, right.cwd_extraction_status),
            (Some(Extracted), Some(Recovered)) | (Some(Recovered), Some(Extracted))
        );
    // Ignore per-turn Codex thread fields (`turn_id`, `turn_started_at_unix_ms`,
    // `parent_turn_id`, `root_turn_id`, `warmup`, `parent_request_id`,
    // `parent_response_id`) and per-turn tool execution sets (`remote_tool_calls`,
    // `remote_tool_sessions`) so warm sessions are not torn down on every turn.
    let codex_thread_matches = match (&left.codex_thread, &right.codex_thread) {
        (Some(a), Some(b)) => {
            a.thread_id == b.thread_id
                && a.parent_thread_id == b.parent_thread_id
                && a.guardian == b.guardian
        }
        (None, None) => true,
        _ => false,
    };
    codex_thread_matches
        && left.source == right.source
        && left.source_version == right.source_version
        && left.coding_agent == right.coding_agent
        && left.client_operating_system == right.client_operating_system
        && left.command_shell == right.command_shell
        && left.real_cwd == right.real_cwd
        && left.real_home == right.real_home
        && left.real_plan_directory == right.real_plan_directory
        && left.plan_recovery_blocked == right.plan_recovery_blocked
        && cwd_status_matches
        && left.cwd_recovery_blocked == right.cwd_recovery_blocked
}

pub(crate) struct ActiveRelaySession {
    pub(crate) evidence_scope: EvidenceScope,
    pub(crate) record_template: serde_json::Value,
    pub(crate) context: SessionContext,
    directory_mapper: Option<DirectoryResponseMapper>,
    directory_descriptor: Option<DirectoryMappingDescriptor>,
    directory_turn: String,
    directory_mapping_seen: bool,
    pub(crate) session_id: String,
    pub(crate) request_id: String,
    pub(crate) attestation: AttestationDocument,
    pub(crate) tee_proof: HistoricalTeeProof,
    pub(crate) expected_allowed_upstream_domains:
        crate::domain::allowed_domains::BuyerAllowedDomainsResolution,
    pub(crate) sequence: u64,
    pub(super) noise_session: NoiseSession,
    pub(super) available_content_hashes: Vec<String>,
    pub(super) pending_content: BTreeMap<String, PendingContent>,
    pub(crate) stream: RelayRealtimeStream,
    unreceipted_turns: BTreeSet<String>,
}

impl ActiveRelaySession {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        evidence_scope: EvidenceScope,
        record_template: serde_json::Value,
        context: SessionContext,
        session_id: String,
        request_id: String,
        attestation: AttestationDocument,
        tee_proof: HistoricalTeeProof,
        expected_allowed_upstream_domains:
            crate::domain::allowed_domains::BuyerAllowedDomainsResolution,
        noise_session: NoiseSession,
        stream: RelayRealtimeStream,
    ) -> Self {
        Self {
            evidence_scope,
            record_template,
            context,
            directory_mapper: None,
            directory_descriptor: None,
            directory_turn: String::new(),
            directory_mapping_seen: false,
            session_id,
            request_id,
            attestation,
            tee_proof,
            expected_allowed_upstream_domains,
            sequence: 2,
            noise_session,
            available_content_hashes: Vec::new(),
            pending_content: BTreeMap::new(),
            stream,
            unreceipted_turns: BTreeSet::new(),
        }
    }

    pub(crate) fn matches_context(&self, desired: &SessionContext) -> bool {
        self.context.matches(desired)
    }

    pub(crate) fn is_remote_ended(&self) -> bool {
        self.stream.is_remote_ended()
    }

    pub(crate) fn drain_available_frames(&self) -> UserClientResult<Vec<RelayInboundFrame>> {
        self.stream.drain_available_frames()
    }

    pub(crate) fn recv_frame(&self, idle_timeout: Duration) -> UserClientResult<RelayStreamRead> {
        self.stream.recv_frame(idle_timeout)
    }

    pub(crate) fn track_unreceipted_turn(&mut self, turn_request_id: &str) {
        if !turn_request_id.is_empty() {
            self.unreceipted_turns.insert(turn_request_id.to_string());
        }
    }

    pub(crate) fn has_unreceipted_turns(&self) -> bool {
        !self.unreceipted_turns.is_empty()
    }

    pub(crate) fn mark_turn_finalized(&mut self, turn_request_id: &str) -> bool {
        self.unreceipted_turns.remove(turn_request_id)
    }

    pub(crate) fn flush_directory_mapper(&mut self) -> UserClientResult<Vec<String>> {
        let Some(mapper) = self.directory_mapper.as_mut() else {
            return Ok(Vec::new());
        };
        mapper
            .flush_events()
            .into_iter()
            .map(|event| {
                serde_json::to_string(&event).map_err(|error| {
                    UserClientError::new(
                        UserClientApiStatus::CompletionMetadataEndPayloadInvalid,
                        error.to_string(),
                    )
                    .with_source(error)
                })
            })
            .collect()
    }

    pub(crate) fn discard_unsent_turn(&mut self, turn_request_id: &str) {
        self.unreceipted_turns.remove(turn_request_id);
        self.pending_content.remove(turn_request_id);
        self.evidence_scope.discard_unsent(turn_request_id);
    }

    pub(crate) fn fail_turn(&mut self, turn_request_id: &str, failure: &UserClientError) {
        self.unreceipted_turns.remove(turn_request_id);
        self.pending_content.remove(turn_request_id);
        self.evidence_scope
            .fail_preparation(turn_request_id, failure);
    }

    pub(crate) fn clear_pending_content(&mut self) {
        self.pending_content.clear();
    }

    pub(crate) fn validate_usage_receipt(
        &mut self,
        receipt_json: &str,
        turn_request_id: &str,
    ) -> UserClientResult<primerouter_trust::UsageReceiptOutcome> {
        let outcome = usage_receipt_from_json(
            receipt_json,
            &self.attestation,
            turn_request_id,
            &self.expected_allowed_upstream_domains,
        )?;
        self.evidence_scope.evidence_store.save_receipt(
            &self.evidence_scope.record_scope,
            turn_request_id,
            receipt_json,
        )?;
        self.unreceipted_turns.remove(turn_request_id);
        self.finish_content_send(turn_request_id);
        if matches!(
            outcome.status,
            primerouter_trust::UsageReceiptOutcomeStatus::Failed
                | primerouter_trust::UsageReceiptOutcomeStatus::Incomplete
        ) {
            let _ = crate::application::provider_api::usage_receipt_error_identity(&outcome)?;
        }
        Ok(outcome)
    }

    pub(crate) fn decrypt_worker_messages(
        &mut self,
        payload: &RelayRealtimePayload,
        turn_request_id: &str,
    ) -> UserClientResult<Vec<String>> {
        let plaintext = self
            .noise_session
            .decrypt_attested_worker_bytes(&WireNoisePayload {
                message: payload.message.clone(),
            })
            .map_err(realtime_payload_decrypt_error)?;
        if let Some(control) =
            primerouter_transport::content_transfer::decode(&plaintext).map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::RealtimePayloadDecryptFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?
        {
            match control {
                primerouter_transport::content_transfer::Frame::Need { id, hashes }
                    if id == turn_request_id =>
                {
                    self.fill_client_content(&id, &hashes)?;
                    return Ok(Vec::new());
                }
                _ => {
                    return Err(UserClientError::new(
                        UserClientApiStatus::RealtimePayloadDecryptFailed,
                        "unexpected content response",
                    ));
                }
            }
        }
        let RelayRealtimeMessage {
            directory_mapping_version,
            message,
            directory_mapping: descriptor,
            available_content_hashes,
        } = serde_json::from_slice(&plaintext).map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::RealtimePayloadDecryptFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
        self.finish_content_send(turn_request_id);
        if let Some(hashes) = available_content_hashes {
            self.available_content_hashes = hashes;
        }
        if directory_mapping_version != AGENT_DIRECTORY_MAPPING_VERSION {
            return Err(UserClientError::new(
                UserClientApiStatus::CompletionMetadataEndPayloadInvalid,
                "WebSocket mapping protocol version is unsupported",
            ));
        }
        if self.directory_turn != turn_request_id && !turn_request_id.is_empty() {
            self.directory_turn = turn_request_id.to_string();
            self.directory_mapper = None;
            self.directory_descriptor = None;
            self.directory_mapping_seen = false;
        }
        if self.directory_mapping_seen && self.directory_descriptor != descriptor {
            return Err(UserClientError::new(
                UserClientApiStatus::CompletionMetadataEndPayloadInvalid,
                "WebSocket directory mapping changed during a turn",
            ));
        }
        self.directory_mapping_seen = true;
        if let Some(descriptor) = descriptor
            && self.directory_descriptor.is_none()
        {
            let mapping = match self
                .context
                .agent_context
                .mapping_from_descriptor(&descriptor)
            {
                Ok(mapping) => Some(mapping),
                Err(reason) => {
                    let fallback = self
                        .context
                        .agent_context
                        .best_effort_mapping_from_descriptor(&descriptor);
                    tracing::warn!(
                        turn_request_id,
                        reason,
                        partial_restore = fallback.is_some(),
                        "Worker WebSocket directory mapping did not fully match local Agent context; continuing turn delivery"
                    );
                    fallback
                }
            };
            if let Some(mapping) = mapping {
                self.directory_mapper = Some(DirectoryResponseMapper::new(mapping, false));
            }
            self.directory_descriptor = Some(descriptor);
        }
        let Some(mapper) = self.directory_mapper.as_mut() else {
            return Ok(vec![message]);
        };
        let event = serde_json::from_str::<serde_json::Value>(&message).map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::CompletionMetadataEndPayloadInvalid,
                error.to_string(),
            )
            .with_source(error)
        })?;
        mapper
            .map_event(event)
            .map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::CompletionMetadataEndPayloadInvalid,
                    error,
                )
            })?
            .into_iter()
            .map(|event| {
                serde_json::to_string(&event).map_err(|error| {
                    UserClientError::new(
                        UserClientApiStatus::CompletionMetadataEndPayloadInvalid,
                        error.to_string(),
                    )
                    .with_source(error)
                })
            })
            .collect()
    }

    pub(crate) fn send_close(
        &mut self,
        code: u16,
        reason: &str,
    ) -> UserClientResult<Vec<RelayInboundFrame>> {
        let frame = RelayOutboundFrame::Close {
            session_id: self.session_id.clone(),
            request_id: self.request_id.clone(),
            sequence: self.sequence,
            code,
            reason: reason.to_string(),
        };
        self.sequence += 1;
        if let Err(error) = self.stream.send_frame(frame) {
            if error.biz_code() == UserClientApiStatus::CompletionStreamClosed.biz_code() {
                return self.stream.drain_available_frames();
            }
            return Err(error);
        }
        self.stream.drain_available_frames()
    }

    /// Send a close frame and incrementally drain trailing frames until Relay closes
    /// cleanly, an idle interval elapses without receiving any frame, or the stream errors.
    /// Each frame is validated/persisted immediately as it arrives so an already-received
    /// `usage_receipt_json` is never lost if a subsequent read errors.
    pub(crate) fn close_and_drain(
        &mut self,
        code: u16,
        reason: &str,
        idle_timeout: Duration,
    ) -> (Vec<String>, Option<UserClientError>) {
        let mut turn_states = Vec::new();
        match self.send_close(code, reason) {
            Ok(frames) => {
                for frame in frames {
                    self.consume_closing_frame(frame, &mut turn_states);
                }
            }
            Err(error) => {
                if let Ok(frames) = self.stream.drain_available_frames() {
                    for frame in frames {
                        self.consume_closing_frame(frame, &mut turn_states);
                    }
                }
                return (turn_states, Some(error));
            }
        }
        // Keep the response stream alive until Relay accepts Worker's terminal
        // frame and its ACK, resetting the idle timeout on every received frame.
        if idle_timeout.is_zero() {
            return (turn_states, None);
        }
        loop {
            match self.stream.recv_frame(idle_timeout) {
                Ok(RelayStreamRead::Frame(frame)) => {
                    self.consume_closing_frame(frame, &mut turn_states);
                }
                Ok(RelayStreamRead::CleanEof | RelayStreamRead::Timeout) => {
                    if let Ok(frames) = self.stream.drain_available_frames() {
                        for frame in frames {
                            self.consume_closing_frame(frame, &mut turn_states);
                        }
                    }
                    return (turn_states, None);
                }
                Err(error) => {
                    if let Ok(frames) = self.stream.drain_available_frames() {
                        for frame in frames {
                            self.consume_closing_frame(frame, &mut turn_states);
                        }
                    }
                    return (turn_states, Some(error));
                }
            }
        }
    }

    /// Process trailing frames during session teardown: validate & persist any
    /// usage receipts, decrypt Noise payloads in order to keep nonces aligned,
    /// and return any observed `x-codex-turn-state` values.
    pub(crate) fn consume_closing_frames(&mut self, frames: Vec<RelayInboundFrame>) -> Vec<String> {
        let mut turn_states = Vec::new();
        for frame in frames {
            self.consume_closing_frame(frame, &mut turn_states);
        }
        turn_states
    }

    fn consume_closing_frame(&mut self, frame: RelayInboundFrame, turn_states: &mut Vec<String>) {
        match frame {
            RelayInboundFrame::WorkerMessage {
                turn_request_id,
                payload,
                usage_receipt_json,
                codex_turn_state,
                ..
            } => {
                if let Some(turn_state) = codex_turn_state
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                {
                    turn_states.push(turn_state.to_string());
                }
                if let Some(receipt_json) = usage_receipt_json.as_deref()
                    && let Err(error) = self.validate_usage_receipt(receipt_json, &turn_request_id)
                {
                    tracing::warn!(
                        request_id = %turn_request_id,
                        error = %error,
                        "failed to validate trailing realtime usage receipt during close"
                    );
                }
                if let Some(payload) = payload.as_ref()
                    && let Err(error) = self.decrypt_worker_messages(payload, &turn_request_id)
                {
                    tracing::warn!(
                        request_id = %turn_request_id,
                        error = %error,
                        "failed to decrypt trailing realtime payload during close"
                    );
                }
            }
            RelayInboundFrame::Close { .. }
            | RelayInboundFrame::Error { .. }
            | RelayInboundFrame::HttpBridgeRequired => {
                self.clear_pending_content();
            }
            RelayInboundFrame::SessionReady { .. } => {}
        }
    }
}

impl Drop for ActiveRelaySession {
    fn drop(&mut self) {
        for turn_id in std::mem::take(&mut self.unreceipted_turns) {
            self.evidence_scope.cancel_local(
                &turn_id,
                Some("Responses WebSocket ended before terminal usage receipt"),
            );
        }
    }
}

pub(crate) fn relay_error_identity_defect_error(
    defect: &RelayErrorIdentityDefect,
) -> UserClientError {
    match defect {
        RelayErrorIdentityDefect::Missing => UserClientError::new(
            UserClientApiStatus::ResponsesWebSocketErrorIdentityMissing,
            "Responses WebSocket error frame did not include an error identity",
        ),
        RelayErrorIdentityDefect::Incomplete(error) => UserClientError::new(
            UserClientApiStatus::ResponsesWebSocketErrorIdentityIncomplete,
            error.to_string(),
        ),
        RelayErrorIdentityDefect::Invalid(error) => UserClientError::new(
            UserClientApiStatus::ResponsesWebSocketErrorIdentityInvalid,
            error.to_string(),
        ),
    }
}

pub(super) fn realtime_session_preparation_error(
    error: primerouter_trust::TrustError,
) -> UserClientError {
    realtime_trust_error(UserClientApiStatus::RealtimeSessionPreparationFailed, error)
}

pub(super) fn realtime_session_handshake_error(
    error: primerouter_trust::TrustError,
) -> UserClientError {
    realtime_trust_error(UserClientApiStatus::RealtimeSessionHandshakeFailed, error)
}

pub(super) fn realtime_payload_encrypt_error(
    error: primerouter_trust::TrustError,
) -> UserClientError {
    realtime_trust_error(UserClientApiStatus::RealtimePayloadEncryptFailed, error)
}

pub(super) fn realtime_payload_decrypt_error(
    error: primerouter_trust::TrustError,
) -> UserClientError {
    realtime_trust_error(UserClientApiStatus::RealtimePayloadDecryptFailed, error)
}

fn realtime_trust_error(
    status: UserClientApiStatus,
    error: primerouter_trust::TrustError,
) -> UserClientError {
    UserClientError::new(status, error.to_string()).with_local_error(error)
}
