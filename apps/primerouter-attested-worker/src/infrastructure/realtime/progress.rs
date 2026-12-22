//! Existing session counters, replay context and turn queue shared by concrete event handlers.
//! No attempt identity, metering store or transport scheduler is introduced here.
use super::*;
use crate::domain::error::AttestedWorkerRuntimeStatus;

pub(super) enum SessionControl {
    Continue,
    Close,
    Finished,
}

pub(super) struct SessionProgress {
    pub(super) content_transfer:
        primerouter_transport::content_transfer::Receiver<super::content_transfer::Incoming>,
    pub(super) pending_content_frame: Option<EncryptedRealtimeFrame>,
    pub(super) outgoing_sequence: u64,
    pub(super) client_messages_sent: u64,
    pub(super) first_client_message: Option<SourceText>,
    pub(super) last_client_message_sent: Option<SourceText>,
    pub(super) upstream_signal_observer: Option<(
        String,
        crate::application::upstream_signal::UpstreamSignalObserver,
    )>,
    pub(super) current_turn_downstream_messages_sent: u64,
    pub(super) current_turn_semantic_output_sent: bool,
    pub(super) current_turn_pre_output_buffer: std::collections::VecDeque<Arc<String>>,
    pub(super) current_turn_recovery_tried: bool,
    pub(super) current_turn_transport_retry_tried: bool,
    pub(super) downstream_attested_worker_messages_sent: u64,
    pub(super) network_recovery_tried: bool,
    pub(super) last_response_id: Option<String>,
    pub(super) last_responses_turn_state: RealtimePreviousTurnState,
    pub(super) last_responses_turn_finished_at: Option<Instant>,
    pub(super) current_responses_turn_response_id: Option<String>,
    pub(super) current_responses_turn_previous_replay: RealtimeReplayState,
    pub(super) current_responses_turn_replay_context: Vec<serde_json::Value>,
    pub(super) current_responses_turn_credentials: primerouter_compat_contract::CredentialLedger,
    pub(super) pending_responses_client_messages: RealtimeTurnQueue,
    pub(super) current_responses_turn_latency: Option<RealtimeTurnLatencyState>,
    pub(super) current_turn_registration_guard:
        Option<crate::infrastructure::compat_session::TurnRegistrationGuard>,
}

impl SessionProgress {
    pub(super) fn new() -> Self {
        Self {
            content_transfer: Default::default(),
            pending_content_frame: None,
            outgoing_sequence: 1,
            client_messages_sent: 0,
            first_client_message: None,
            last_client_message_sent: None,
            upstream_signal_observer: None,
            current_turn_downstream_messages_sent: 0,
            current_turn_semantic_output_sent: false,
            current_turn_pre_output_buffer: std::collections::VecDeque::new(),
            current_turn_recovery_tried: false,
            current_turn_transport_retry_tried: false,
            downstream_attested_worker_messages_sent: 0,
            network_recovery_tried: false,
            last_response_id: None,
            last_responses_turn_state: Default::default(),
            last_responses_turn_finished_at: None,
            current_responses_turn_response_id: None,
            current_responses_turn_previous_replay: Default::default(),
            current_responses_turn_replay_context: Vec::new(),
            current_responses_turn_credentials: Default::default(),
            pending_responses_client_messages: Default::default(),
            current_responses_turn_latency: None,
            current_turn_registration_guard: None,
        }
    }

    pub(super) fn reset_current_turn_output_state(&mut self) {
        self.current_turn_semantic_output_sent = false;
        self.current_turn_pre_output_buffer.clear();
        self.current_responses_turn_credentials = Default::default();
    }
}

pub(super) fn reopen_realtime_turn(queue: &mut RealtimeTurnQueue) -> RealtimeResult<()> {
    queue.reopen_current().map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::RealtimeTurnQueueRestoreFailed,
            "reopen Responses WebSocket turn",
            error,
        )
    })
}
