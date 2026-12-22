use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use primerouter_trust::WireNoisePayload;

use crate::domain::enclave_attested_worker::EnclaveAttestedWorker;
use crate::domain::error::AttestedWorkerResult;
use crate::domain::error_classifier::{QuotaWindowSnapshot, UpstreamFailureDecision};
use crate::domain::relay_protocol::ModerationExecutionMode;
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use crate::ports::credential::SharedPartnerCredentialRepository;

pub(crate) type RealtimeFuture<'a, T> =
    Pin<Box<dyn Future<Output = AttestedWorkerResult<T>> + Send + 'a>>;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum RealtimeFrameKind {
    Unspecified,
    SessionStart,
    DeliveryAck,
    ClientMessage,
    AttestedWorkerMessage,

    Close,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EncryptedRealtimeFrame {
    pub session_id: String,
    pub request_id: String,
    pub turn_request_id: String,
    pub sequence: u64,
    pub kind: RealtimeFrameKind,
    pub llm_provider_code: String,
    pub model: String,
    pub reasoning_effort: String,
    pub reasoning_policy_json: String,
    pub inbound_operation: String,
    pub selected_partner_llm_account_key: String,
    pub selected_llm_provider_channel_code: String,
    pub selected_reasoning_source_key: String,
    pub upstream_route: Option<AttestedWorkerUpstreamRoute>,
    pub noise_handshake_b64: String,
    pub payload: Option<WireNoisePayload>,
    pub close_reason: String,
    pub usage_receipt_json: String,
    pub codex_turn_state: String,
    pub resume_session: bool,
    pub resume_after_sequence: u64,
    pub received_sequence: u64,
    pub terminal_received: bool,
    pub resume_checkpoint_committed: bool,
    pub session_epoch: u64,
    pub downstream_event_id: String,
    pub selected_runtime_config_revision: u64,
    pub selected_credential_registration_id: String,
    pub selected_credential_binding_id: String,
    pub selected_attested_worker_generation: u64,
    pub selected_moderation_execution_mode: ModerationExecutionMode,
    pub selected_moderation_policy_version: u64,
    pub(crate) selected_moderation_decision_id: String,
    pub(crate) selected_moderation_threshold_scheme_id: String,
    pub request_fingerprint_context_json: String,
    pub(crate) failure: Option<UpstreamFailureDecision>,
    pub(crate) quota_windows: Vec<QuotaWindowSnapshot>,
}

pub(crate) trait RealtimeInbound: Send {
    fn receive(&mut self) -> RealtimeFuture<'_, Option<EncryptedRealtimeFrame>>;
}

pub(crate) trait RealtimeOutbound: Send + Sync {
    fn send(&self, frame: EncryptedRealtimeFrame) -> RealtimeFuture<'_, ()>;
}

pub(crate) trait RealtimeSessionExecutor: Send + Sync {
    fn execute(
        &self,
        enclave_attested_worker: EnclaveAttestedWorker,
        partner_credentials: SharedPartnerCredentialRepository,
        inbound: Box<dyn RealtimeInbound>,
        outbound: Arc<dyn RealtimeOutbound>,
        lease: crate::domain::lifecycle::Lease,
    ) -> RealtimeFuture<'_, ()>;
}

pub(crate) type SharedRealtimeSessionExecutor = Arc<dyn RealtimeSessionExecutor>;
