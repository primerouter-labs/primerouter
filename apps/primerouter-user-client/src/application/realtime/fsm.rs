use super::history::{BridgeExpansion, HistoryResolver};
use super::http_bridge::{
    BridgeStreamItem, BridgeTerminal, HttpBridgeRequestContext, HttpBridgeTurnOutcome,
    execute_http_bridge_turn,
};
use super::ingress::{
    HandshakeContext, InboundWsFrame, ParsedCreateTurn, UpstreamWsEvent,
    can_use_http_bridge_upfront, parse_inbound_ws_text, parse_upstream_event,
};
use super::ledger::TurnLedger;
use super::relay_session::{
    ActiveRelaySession, EvidenceScope, SessionContext, relay_error_identity_defect_error,
};
use super::{ClientRealtimeService, SendClientMessageOutcome, SessionStartOutcome};
use crate::application::provider_api::{ClientProviderApiService, usage_receipt_error_identity};
use crate::application::provider_error::annotate_error_json;
use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::error_codes;
use crate::domain::provider_api::InboundOperation;
use crate::domain::realtime::{
    ClassifiedUpstreamError, PrewarmMode, RelayErrorDisposition, TransportMode, UpstreamErrorKind,
    WsCloseDisposition,
};
use crate::ports::realtime::{RelayInboundFrame, RelayStreamRead};
use crate::ports::response_store::ResponseHistoryStore;
use primerouter_agent_context::rules::AgentRuleDocument;
use primerouter_compat_contract::history::RealtimeClientEnvelope;
use primerouter_core::responses_websocket::{
    ResponsesServerEventKind, RollbackReason, TerminalOutcome,
};
use primerouter_error_contract::{ApiStatus, RemoteErrorIdentity};
use primerouter_public_api::PublicProtocolContract;
use primerouter_trust::UsageReceiptOutcomeStatus;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

const REALTIME_CLIENT_DISCONNECT_DRAIN_IDLE_TIMEOUT: Duration = Duration::from_secs(180);
const REALTIME_IDLE_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
const IN_FLIGHT_UPSTREAM_WAIT: Duration = Duration::from_millis(25);
const IDLE_SESSION_DOWNSTREAM_WAIT: Duration = Duration::from_millis(250);
const LOCAL_PREWARM_COMPLETED_JSON: &str =
    r#"{"type":"response.completed","response":{"id":"","status":"completed","output":[]}}"#;
const EMPTY_COMPLETED_MESSAGE: &str =
    "upstream returned response.completed without output, usage, or error";

pub(crate) type RefreshModelProviders<'a> =
    dyn FnMut(&mut ClientServiceConfig, &str, Option<&str>) -> UserClientResult<()> + 'a;

pub(crate) enum DownstreamRawFrame {
    Text(String),
    Binary,
    Close,
    Pong,
}

pub(crate) enum DownstreamPoll {
    Frame(DownstreamRawFrame),
    Empty,
    Disconnected,
}

pub(crate) trait DownstreamSource {
    fn try_next(&mut self) -> UserClientResult<DownstreamPoll>;
    fn recv_next(&mut self) -> UserClientResult<DownstreamPoll>;
    fn recv_next_timeout(&mut self, timeout: Duration) -> UserClientResult<DownstreamPoll>;
}

pub(crate) trait DownstreamSink {
    fn accept_turn(&mut self);
    fn complete_turn(&mut self);
    fn write_text(&mut self, message: &str) -> UserClientResult<()>;
    fn write_turn_terminal(&mut self, message: &str) -> UserClientResult<()>;
    fn write_error(&mut self, error: &UserClientError) -> UserClientResult<()>;
    fn write_upstream_error(
        &mut self,
        annotated_json: &str,
        close_reason: &str,
        error: &UserClientError,
    ) -> UserClientResult<()>;
    fn write_structured_error(
        &mut self,
        request_id: &str,
        error: &RemoteErrorIdentity,
    ) -> UserClientResult<()>;
    fn write_close(&mut self, code: u16, reason: &str) -> UserClientResult<()>;
    fn mark_disconnected(&mut self);
    fn is_disconnected(&self) -> bool;
    fn record_failure(&mut self, error: UserClientError);
    fn record_failure_if_none(&mut self, error: UserClientError);
}

pub(crate) enum OutputGate {
    /// No output delta or terminal frame written to downstream yet.
    Buffering { early_events: Vec<UpstreamWsEvent> },
    /// Early events flushed and downstream output started; pre-output recovery forbidden.
    Committed,
    /// Downstream client disconnected; suppress all writes while draining for billing receipt.
    DownstreamGone,
}

impl OutputGate {
    fn is_buffering(&self) -> bool {
        matches!(self, Self::Buffering { .. })
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum TurnEvidenceState {
    NotStarted,
    SubmittedUnreached,
    WorkerReached,
    Finalized,
}

pub(crate) enum PreOutputFailure {
    SessionStartFailed(UserClientError),
    TransportError(UserClientError),
    SendRejectedRemoteEnded {
        reason: String,
    },
    UpstreamError {
        classified: ClassifiedUpstreamError,
        relay_identity: Option<RemoteErrorIdentity>,
    },
    HttpBridgeRequired {
        identity: RemoteErrorIdentity,
    },
    EmptyCompleted,
    RetryableClose {
        reason: String,
    },
    CleanEof,
    RecoverableRelayError {
        identity: RemoteErrorIdentity,
    },
}

#[derive(Debug, Clone, Copy, Default, Eq, PartialEq)]
pub(crate) struct RecoveryBudget {
    pub(crate) transport_tried: bool,
    pub(crate) previous_response_not_found_tried: bool,
    pub(crate) invalid_encrypted_content_tried: bool,
}

impl RecoveryBudget {
    fn semantic_tried(&self, kind: UpstreamErrorKind) -> bool {
        match kind {
            UpstreamErrorKind::PreviousResponseNotFound => self.previous_response_not_found_tried,
            UpstreamErrorKind::InvalidEncryptedContent => self.invalid_encrypted_content_tried,
            _ => true,
        }
    }

    fn with_semantic_tried(mut self, kind: UpstreamErrorKind) -> Self {
        match kind {
            UpstreamErrorKind::PreviousResponseNotFound => {
                self.previous_response_not_found_tried = true;
            }
            UpstreamErrorKind::InvalidEncryptedContent => {
                self.invalid_encrypted_content_tried = true;
            }
            _ => {}
        }
        self
    }

    fn with_transport_tried(mut self) -> Self {
        self.transport_tried = true;
        self
    }
}

pub(crate) enum CloseReason {
    ClientCleanClose,
    ClientDisconnected,
    DownstreamWriteFailed(Option<UserClientError>),
    ProtocolError(UserClientError),
    UpstreamErrorEvent {
        annotated_json: String,
        close_reason: &'static str,
        error: UserClientError,
    },
    StructuredRelayError {
        request_id: String,
        error: RemoteErrorIdentity,
    },
    ForwardUpstreamClose {
        code: u16,
        reason: String,
    },
}

pub(crate) enum QueuedTurn {
    Create(Box<ParsedCreateTurn>),
    PrewarmLocal,
}

pub(crate) struct ActiveNativeTurn {
    pub(crate) turn_request_id: Option<String>,
    pub(crate) session_context: SessionContext,
    pub(crate) output_gate: OutputGate,
    pub(crate) evidence: TurnEvidenceState,
    pub(crate) recovery_budget: RecoveryBudget,
    pub(crate) eof_pending: bool,
}

impl ActiveNativeTurn {
    fn unstarted(session_context: SessionContext, recovery_budget: RecoveryBudget) -> Self {
        Self {
            turn_request_id: None,
            session_context,
            output_gate: OutputGate::Buffering {
                early_events: Vec::new(),
            },
            evidence: TurnEvidenceState::NotStarted,
            recovery_budget,
            eof_pending: false,
        }
    }

    fn submitted(
        turn_request_id: String,
        session_context: SessionContext,
        recovery_budget: RecoveryBudget,
    ) -> Self {
        Self {
            turn_request_id: Some(turn_request_id),
            session_context,
            output_gate: OutputGate::Buffering {
                early_events: Vec::new(),
            },
            evidence: TurnEvidenceState::SubmittedUnreached,
            recovery_budget,
            eof_pending: false,
        }
    }
}

pub(crate) struct ActiveBridgeTurn {
    pub(crate) body_json: Value,
    pub(crate) cache_session_key: Option<String>,
}

pub(crate) enum TransportState {
    Idle {
        mode: TransportMode,
        warm_session: Option<Box<ActiveRelaySession>>,
    },
    PrewarmLocal {
        mode: TransportMode,
        warm_session: Option<Box<ActiveRelaySession>>,
    },
    InFlightNativeWs {
        session: Box<ActiveRelaySession>,
        turn: Box<ActiveNativeTurn>,
    },
    InFlightHttpBridge {
        turn: ActiveBridgeTurn,
    },
    RecoveringPreOutput {
        failure: Box<PreOutputFailure>,
        previous_turn: Box<ActiveNativeTurn>,
        evidence_scope: Option<EvidenceScope>,
    },
    Closing {
        reason: Box<CloseReason>,
        active_session: Option<(Box<ActiveRelaySession>, bool)>,
    },
}

impl TransportState {
    fn closing(
        reason: CloseReason,
        active_session: Option<(Box<ActiveRelaySession>, bool)>,
    ) -> Self {
        Self::Closing {
            reason: Box::new(reason),
            active_session,
        }
    }

    fn recovering(
        failure: PreOutputFailure,
        previous_turn: Box<ActiveNativeTurn>,
        evidence_scope: Option<EvidenceScope>,
    ) -> Self {
        Self::RecoveringPreOutput {
            failure: Box::new(failure),
            previous_turn,
            evidence_scope,
        }
    }
}

pub(crate) struct RealtimeTransportFsm {
    handshake: HandshakeContext,
    public_contract: Arc<PublicProtocolContract>,
    agent_rules: Arc<AgentRuleDocument>,
    ledger: TurnLedger,
    turn_queue: VecDeque<QueuedTurn>,
    pending_relay_frames: VecDeque<RelayInboundFrame>,
    last_session_context: Option<SessionContext>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_responses_websocket_fsm(
    provider_api_service: &ClientProviderApiService<'_>,
    realtime_service: &ClientRealtimeService<'_>,
    config: &mut ClientServiceConfig,
    response_store: &mut dyn ResponseHistoryStore,
    handshake: HandshakeContext,
    public_contract: Arc<PublicProtocolContract>,
    source: &mut dyn DownstreamSource,
    sink: &mut dyn DownstreamSink,
    on_turn_model: &mut dyn FnMut(&str, &str),
    refresh_model_providers: &mut RefreshModelProviders<'_>,
) {
    let agent_rules = provider_api_service.agent_rules.snapshot();
    let mut fsm = RealtimeTransportFsm::new(handshake, public_contract, agent_rules);
    fsm.run(
        provider_api_service,
        realtime_service,
        config,
        response_store,
        source,
        sink,
        on_turn_model,
        refresh_model_providers,
    );
}

impl RealtimeTransportFsm {
    pub(crate) fn new(
        handshake: HandshakeContext,
        public_contract: Arc<PublicProtocolContract>,
        agent_rules: Arc<AgentRuleDocument>,
    ) -> Self {
        let ledger = TurnLedger::new(&handshake);
        Self {
            handshake,
            public_contract,
            agent_rules,
            ledger,
            turn_queue: VecDeque::new(),
            pending_relay_frames: VecDeque::new(),
            last_session_context: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run(
        &mut self,
        provider_api_service: &ClientProviderApiService<'_>,
        realtime_service: &ClientRealtimeService<'_>,
        config: &mut ClientServiceConfig,
        response_store: &mut dyn ResponseHistoryStore,
        source: &mut dyn DownstreamSource,
        sink: &mut dyn DownstreamSink,
        on_turn_model: &mut dyn FnMut(&str, &str),
        refresh_model_providers: &mut RefreshModelProviders<'_>,
    ) {
        let mut state = TransportState::Idle {
            mode: TransportMode::NativeWs,
            warm_session: None,
        };
        loop {
            state = match state {
                TransportState::Idle { mode, warm_session } => self.step_idle(
                    mode,
                    warm_session,
                    realtime_service,
                    config,
                    response_store,
                    source,
                    sink,
                    on_turn_model,
                    refresh_model_providers,
                ),
                TransportState::PrewarmLocal { mode, warm_session } => {
                    self.step_prewarm_local(mode, warm_session, sink)
                }
                TransportState::InFlightNativeWs { session, turn } => self.step_in_flight_native_ws(
                    session,
                    turn,
                    realtime_service,
                    response_store,
                    source,
                    sink,
                ),
                TransportState::InFlightHttpBridge { turn } => self.step_in_flight_http_bridge(
                    turn,
                    provider_api_service,
                    config,
                    response_store,
                    source,
                    sink,
                ),
                TransportState::RecoveringPreOutput {
                    failure,
                    previous_turn,
                    evidence_scope,
                } => self.step_recovering_pre_output(
                    *failure,
                    previous_turn,
                    evidence_scope,
                    realtime_service,
                    config,
                    response_store,
                ),
                TransportState::Closing {
                    reason,
                    active_session,
                } => {
                    self.finish_closing(*reason, active_session, response_store, sink);
                    return;
                }
            };
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn step_idle(
        &mut self,
        mut mode: TransportMode,
        mut warm_session: Option<Box<ActiveRelaySession>>,
        realtime_service: &ClientRealtimeService<'_>,
        config: &mut ClientServiceConfig,
        response_store: &mut dyn ResponseHistoryStore,
        source: &mut dyn DownstreamSource,
        sink: &mut dyn DownstreamSink,
        on_turn_model: &mut dyn FnMut(&str, &str),
        refresh_model_providers: &mut RefreshModelProviders<'_>,
    ) -> TransportState {
        if sink.is_disconnected() {
            return TransportState::closing(
                CloseReason::ClientDisconnected,
                warm_session.map(|session| (session, false)),
            );
        }

        // 1. Drain any buffered or immediately available Relay frames on a warm session.
        if warm_session.is_some() {
            if self.pending_relay_frames.is_empty()
                && let Some(session) = warm_session.as_ref()
            {
                match session.drain_available_frames() {
                    Ok(frames) => self.pending_relay_frames.extend(frames),
                    Err(error) => {
                        tracing::debug!(
                            error = %error,
                            "dropping idle realtime session after drain error"
                        );
                        if let Some(session) = warm_session.take() {
                            self.teardown_warm_session(
                                session,
                                "responses idle session drain error",
                                response_store,
                            );
                        }
                    }
                }
            }

            if let Some(closing) =
                self.drain_idle_relay_frames(&mut mode, &mut warm_session, response_store, sink)
            {
                return closing;
            }

            if let Some(session) = warm_session.as_ref()
                && session.is_remote_ended()
            {
                if let Ok(more) = session.drain_available_frames()
                    && !more.is_empty()
                {
                    self.pending_relay_frames.extend(more);
                    if let Some(closing) = self.drain_idle_relay_frames(
                        &mut mode,
                        &mut warm_session,
                        response_store,
                        sink,
                    ) {
                        return closing;
                    }
                }
                // Remote closed cleanly while idle — drain any pending receipt before dropping.
                if let Some(session) = warm_session.take() {
                    self.teardown_warm_session(
                        session,
                        "responses idle session remote ended",
                        response_store,
                    );
                }
            }
        } else {
            self.pending_relay_frames.clear();
        }

        // 2. Dispatch next queued turn if available.
        if let Some(queued) = self.turn_queue.pop_front() {
            return match queued {
                QueuedTurn::PrewarmLocal => TransportState::PrewarmLocal { mode, warm_session },
                QueuedTurn::Create(parsed) => self.dispatch_create_turn(
                    *parsed,
                    mode,
                    warm_session,
                    realtime_service,
                    config,
                    response_store,
                    sink,
                    on_turn_model,
                    refresh_model_providers,
                ),
            };
        }

        // 3. Poll downstream client for next frame.
        let poll = if warm_session.is_some() {
            source.recv_next_timeout(IDLE_SESSION_DOWNSTREAM_WAIT)
        } else {
            source.recv_next()
        };
        let inbound = match self.decode_downstream_poll(poll) {
            Ok(Some(frame)) => frame,
            Ok(None) => return TransportState::Idle { mode, warm_session },
            Err(error) => {
                return TransportState::closing(
                    CloseReason::ProtocolError(error),
                    warm_session.map(|session| (session, false)),
                );
            }
        };

        match inbound {
            InboundWsFrame::Turn(parsed) => {
                sink.accept_turn();
                self.dispatch_create_turn(
                    parsed,
                    mode,
                    warm_session,
                    realtime_service,
                    config,
                    response_store,
                    sink,
                    on_turn_model,
                    refresh_model_providers,
                )
            }
            InboundWsFrame::PrewarmLocal => {
                sink.accept_turn();
                TransportState::PrewarmLocal { mode, warm_session }
            }
            InboundWsFrame::Interrupt { raw_json } => {
                if let Some(session) = warm_session.as_mut()
                    && !session.is_remote_ended()
                {
                    let envelope = RealtimeClientEnvelope {
                        message: raw_json,
                        history: Default::default(),
                    };
                    match realtime_service.send_control_message(session, &envelope) {
                        Ok(SendClientMessageOutcome::Sent {
                            immediate_frames, ..
                        }) => {
                            self.pending_relay_frames.extend(immediate_frames);
                        }
                        Ok(SendClientMessageOutcome::RemoteEnded {
                            remaining_frames, ..
                        }) => {
                            self.pending_relay_frames.extend(remaining_frames);
                            if let Some(closing) = self.drain_idle_relay_frames(
                                &mut mode,
                                &mut warm_session,
                                response_store,
                                sink,
                            ) {
                                return closing;
                            }
                            warm_session = None;
                        }
                        Err(error) => {
                            return TransportState::closing(
                                CloseReason::ProtocolError(error),
                                warm_session.map(|s| (s, false)),
                            );
                        }
                    }
                }
                TransportState::Idle { mode, warm_session }
            }
            InboundWsFrame::Pong => TransportState::Idle { mode, warm_session },
            InboundWsFrame::ClientClose => TransportState::closing(
                CloseReason::ClientCleanClose,
                warm_session.map(|session| (session, false)),
            ),
            InboundWsFrame::ClientDisconnected => TransportState::closing(
                CloseReason::ClientDisconnected,
                warm_session.map(|session| (session, false)),
            ),
            InboundWsFrame::BinaryUnsupported => TransportState::closing(
                CloseReason::ProtocolError(binary_unsupported_error()),
                warm_session.map(|session| (session, false)),
            ),
        }
    }

    fn drain_idle_relay_frames(
        &mut self,
        mode: &mut TransportMode,
        warm_session: &mut Option<Box<ActiveRelaySession>>,
        response_store: &mut dyn ResponseHistoryStore,
        sink: &mut dyn DownstreamSink,
    ) -> Option<TransportState> {
        while let Some(frame) = self.pending_relay_frames.pop_front() {
            let Some(session) = warm_session.as_mut() else {
                self.pending_relay_frames.clear();
                return None;
            };
            match frame {
                RelayInboundFrame::WorkerMessage {
                    request_id,
                    turn_request_id,
                    payload,
                    usage_receipt_json,
                    codex_turn_state,
                } => {
                    let err_req_id = if !turn_request_id.is_empty() {
                        turn_request_id.as_str()
                    } else {
                        request_id.as_str()
                    };
                    if let Some(turn_state) = codex_turn_state.as_deref() {
                        self.ledger.record_session_turn_state(
                            session.context.cache_session_key.as_deref(),
                            turn_state,
                            response_store,
                        );
                    }
                    if let Some(receipt_json) = usage_receipt_json.as_deref()
                        && let Err(error) =
                            session.validate_usage_receipt(receipt_json, &turn_request_id)
                    {
                        self.pending_relay_frames.clear();
                        return Some(TransportState::closing(
                            CloseReason::ProtocolError(error.with_request_id(err_req_id)),
                            warm_session.take().map(|s| (s, false)),
                        ));
                    }
                    let Some(payload) = payload.as_ref() else {
                        continue;
                    };
                    let messages = match session.decrypt_worker_messages(payload, &turn_request_id)
                    {
                        Ok(messages) => messages,
                        Err(error) => {
                            self.pending_relay_frames.clear();
                            return Some(TransportState::closing(
                                CloseReason::ProtocolError(error.with_request_id(err_req_id)),
                                warm_session.take().map(|s| (s, false)),
                            ));
                        }
                    };
                    for raw_msg in messages {
                        let parsed = parse_upstream_event(raw_msg.clone());
                        if let Some(event) = &parsed
                            && event.kind == ResponsesServerEventKind::Error
                        {
                            if event
                                .upstream_error
                                .as_ref()
                                .is_some_and(|err| err.kind == UpstreamErrorKind::Transient)
                            {
                                session.clear_pending_content();
                                if let Some(mut session) = warm_session.take() {
                                    self.consume_remaining_before_drop(&mut session, response_store);
                                }
                                return None;
                            }
                            let annotated = annotate_error_json(&raw_msg, err_req_id)
                                .unwrap_or_else(|| raw_msg.clone());
                            let error = UserClientError::new(
                                UserClientApiStatus::ResponsesWebSocketTransportFailed,
                                &raw_msg,
                            )
                            .with_request_id(err_req_id);
                            self.pending_relay_frames.clear();
                            return Some(TransportState::closing(
                                CloseReason::UpstreamErrorEvent {
                                    annotated_json: annotated,
                                    close_reason: "upstream websocket error event",
                                    error,
                                },
                                warm_session.take().map(|s| (s, false)),
                            ));
                        }
                        let needs_annotate =
                            parsed.as_ref().is_none_or(|event| event.has_error_field);
                        let annotated = needs_annotate
                            .then(|| annotate_error_json(&raw_msg, err_req_id))
                            .flatten();
                        let outgoing = annotated.as_deref().unwrap_or(&raw_msg);
                        if let Err(write_err) = sink.write_text(outgoing) {
                            self.pending_relay_frames.clear();
                            return Some(TransportState::closing(
                                downstream_write_close_reason(write_err),
                                warm_session.take().map(|s| (s, false)),
                            ));
                        }
                    }
                }
                RelayInboundFrame::HttpBridgeRequired => {
                    session.clear_pending_content();
                    if let Some(mut session) = warm_session.take() {
                        self.consume_remaining_before_drop(&mut session, response_store);
                    }
                    *mode = TransportMode::HttpBridge;
                    return None;
                }
                RelayInboundFrame::Close { code, reason, .. } => {
                    session.clear_pending_content();
                    if let Some(mut session) = warm_session.take() {
                        self.consume_remaining_before_drop(&mut session, response_store);
                    }
                    match WsCloseDisposition::classify(code) {
                        WsCloseDisposition::RetryableTransport => {
                            return None;
                        }
                        WsCloseDisposition::TerminalForward { code } => {
                            return Some(TransportState::closing(
                                CloseReason::ForwardUpstreamClose {
                                    code,
                                    reason: reason.unwrap_or_default(),
                                },
                                None,
                            ));
                        }
                    }
                }
                RelayInboundFrame::Error {
                    request_id,
                    identity,
                } => {
                    session.clear_pending_content();
                    if let Some(mut session) = warm_session.take() {
                        self.consume_remaining_before_drop(&mut session, response_store);
                    }
                    match identity {
                        Ok(remote) => match RelayErrorDisposition::classify(remote.biz_code()) {
                            Some(RelayErrorDisposition::HttpBridgeRequired) => {
                                *mode = TransportMode::HttpBridge;
                                return None;
                            }
                            Some(RelayErrorDisposition::Retryable(_)) => {
                                return None;
                            }
                            _ => {
                                return Some(TransportState::closing(
                                    CloseReason::StructuredRelayError {
                                        request_id,
                                        error: remote,
                                    },
                                    None,
                                ));
                            }
                        },
                        Err(defect) => {
                            return Some(TransportState::closing(
                                CloseReason::ProtocolError(
                                    relay_error_identity_defect_error(&defect)
                                        .with_request_id(&request_id),
                                ),
                                None,
                            ));
                        }
                    }
                }
                RelayInboundFrame::SessionReady { .. } => {}
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_create_turn(
        &mut self,
        parsed: ParsedCreateTurn,
        mode: TransportMode,
        mut warm_session: Option<Box<ActiveRelaySession>>,
        realtime_service: &ClientRealtimeService<'_>,
        config: &mut ClientServiceConfig,
        response_store: &mut dyn ResponseHistoryStore,
        sink: &mut dyn DownstreamSink,
        on_turn_model: &mut dyn FnMut(&str, &str),
        refresh_model_providers: &mut RefreshModelProviders<'_>,
    ) -> TransportState {
        if let Err(error) = self.refresh_and_notify_turn_model(
            &parsed,
            config,
            on_turn_model,
            refresh_model_providers,
        ) {
            return TransportState::closing(
                CloseReason::ProtocolError(error),
                warm_session.map(|session| (session, false)),
            );
        }

        if mode == TransportMode::HttpBridge
            && parsed.prewarm_mode == PrewarmMode::NonGeneratingUpstream
        {
            return TransportState::PrewarmLocal { mode, warm_session };
        }

        let upfront_bridge = warm_session.is_none() && can_use_http_bridge_upfront(&parsed);
        let prepared = {
            let resolver = HistoryResolver::new(self.ledger.committed(), response_store);
            resolver.prepare_turn(
                parsed,
                &self.handshake,
                &self.ledger,
                warm_session.is_some(),
                config,
                &self.public_contract,
                &self.agent_rules,
            )
        };
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                return TransportState::closing(
                    CloseReason::ProtocolError(error),
                    warm_session.map(|session| (session, false)),
                );
            }
        };

        self.ledger
            .begin_turn(prepared.pending, prepared.next_defaults);

        let mut session_context = SessionContext {
            agent_context: prepared.agent_context,
            relay_model: prepared.relay_model,
            cache_session_key: prepared.cache_session_key,
            reasoning_effort: prepared.reasoning_effort,
            reasoning_intent: prepared.reasoning_intent,
            startup_sandbox_mode: prepared.startup_sandbox_mode,
            service_tier: prepared.service_tier,
        };
        if let Some(previous) = warm_session
            .as_ref()
            .map(|session| &session.context)
            .or(self.last_session_context.as_ref())
        {
            previous.recover_cwd_into(
                &mut session_context.agent_context,
                session_context.cache_session_key.as_deref(),
            );
        }
        crate::application::provider_api::populate_local_home_if_missing(
            &mut session_context.agent_context,
            self.handshake.local_loopback,
        );

        if mode == TransportMode::HttpBridge || upfront_bridge {
            if let Some(old_session) = warm_session.take() {
                self.teardown_warm_session(old_session, "responses http bridge mode", response_store);
            }
            return self.enter_http_bridge_for_pending(session_context.cache_session_key);
        }

        // Native WS path: try reusing warm session if context matches and session is still healthy.
        let mut reusable_session = None;
        if let Some(mut session) = warm_session.take() {
            if session.matches_context(&session_context) {
                match self.verify_warm_session_reusable(&mut session, response_store, sink) {
                    WarmSessionCheck::Reusable => {
                        reusable_session = Some(session);
                    }
                    WarmSessionCheck::HttpBridgeRequired => {
                        self.teardown_warm_session(
                            session,
                            "responses http bridge required",
                            response_store,
                        );
                        let req_id = self.handshake.connection_request_id.clone();
                        return self.fallback_to_http_bridge_or_fail_close(
                            session_context.cache_session_key,
                            &req_id,
                        );
                    }
                    WarmSessionCheck::Closed => {
                        self.teardown_warm_session(
                            session,
                            "responses warm session closed",
                            response_store,
                        );
                    }
                    WarmSessionCheck::Closing {
                        reason,
                        keep_session_for_close,
                    } => {
                        let reason = *reason;
                        let rollback_reason = match &reason {
                            CloseReason::DownstreamWriteFailed(_) => RollbackReason::Cancelled,
                            CloseReason::ProtocolError(_)
                            | CloseReason::UpstreamErrorEvent { .. } => {
                                RollbackReason::ProtocolError
                            }
                            _ => RollbackReason::TransportError,
                        };
                        self.ledger.rollback(rollback_reason);
                        let active = if keep_session_for_close {
                            Some((session, false))
                        } else {
                            self.teardown_warm_session(
                                session,
                                "responses warm session terminated",
                                response_store,
                            );
                            None
                        };
                        return TransportState::closing(reason, active);
                    }
                }
            } else {
                self.teardown_warm_session(
                    session,
                    "responses turn context changed",
                    response_store,
                );
            }
        }

        if let Some(session) = reusable_session {
            self.submit_turn_on_session(
                session,
                Vec::new(),
                session_context,
                RecoveryBudget::default(),
                realtime_service,
                response_store,
            )
        } else {
            // Never send `store: false` + `previous_response_id` on a freshly opened WS
            // when L1/L2 history can be inlined.
            if let Some(pending) = self.ledger.pending_mut()
                && pending.requires_strict_affinity
            {
                let _ = HistoryResolver::try_semantic_recovery(
                    pending,
                    UpstreamErrorKind::PreviousResponseNotFound,
                );
            }
            self.open_and_submit_native_ws(
                session_context,
                RecoveryBudget::default(),
                realtime_service,
                config,
                response_store,
            )
        }
    }

    fn verify_warm_session_reusable(
        &mut self,
        session: &mut ActiveRelaySession,
        response_store: &mut dyn ResponseHistoryStore,
        sink: &mut dyn DownstreamSink,
    ) -> WarmSessionCheck {
        let mut frames = VecDeque::new();
        frames.append(&mut self.pending_relay_frames);
        match session.drain_available_frames() {
            Ok(available) => frames.extend(available),
            Err(_) => return WarmSessionCheck::Closed,
        }
        let mut saw_http_bridge = false;
        let mut saw_terminal = false;
        while let Some(frame) = frames.pop_front() {
            match frame {
                RelayInboundFrame::WorkerMessage {
                    request_id,
                    turn_request_id,
                    payload,
                    usage_receipt_json,
                    codex_turn_state,
                } => {
                    let err_req_id = if !turn_request_id.is_empty() {
                        turn_request_id.as_str()
                    } else {
                        request_id.as_str()
                    };
                    if let Some(turn_state) = codex_turn_state.as_deref() {
                        self.ledger.record_session_turn_state(
                            session.context.cache_session_key.as_deref(),
                            turn_state,
                            response_store,
                        );
                    }
                    if let Some(receipt_json) = usage_receipt_json.as_deref()
                        && let Err(error) =
                            session.validate_usage_receipt(receipt_json, &turn_request_id)
                    {
                        self.pending_relay_frames.extend(frames);
                        return WarmSessionCheck::Closing {
                            reason: Box::new(CloseReason::ProtocolError(
                                error.with_request_id(err_req_id),
                            )),
                            keep_session_for_close: true,
                        };
                    }
                    let Some(payload) = payload.as_ref() else {
                        continue;
                    };
                    let messages = match session.decrypt_worker_messages(payload, &turn_request_id)
                    {
                        Ok(messages) => messages,
                        Err(error) => {
                            self.pending_relay_frames.extend(frames);
                            return WarmSessionCheck::Closing {
                                reason: Box::new(CloseReason::ProtocolError(
                                    error.with_request_id(err_req_id),
                                )),
                                keep_session_for_close: true,
                            };
                        }
                    };
                    for raw_msg in messages {
                        let parsed = parse_upstream_event(raw_msg.clone());
                        if let Some(event) = &parsed
                            && event.kind == ResponsesServerEventKind::Error
                        {
                            if event
                                .upstream_error
                                .as_ref()
                                .is_some_and(|err| err.kind == UpstreamErrorKind::Transient)
                            {
                                saw_terminal = true;
                                break;
                            }
                            let annotated = annotate_error_json(&raw_msg, err_req_id)
                                .unwrap_or_else(|| raw_msg.clone());
                            let error = UserClientError::new(
                                UserClientApiStatus::ResponsesWebSocketTransportFailed,
                                &raw_msg,
                            )
                            .with_request_id(err_req_id);
                            self.pending_relay_frames.extend(frames);
                            return WarmSessionCheck::Closing {
                                reason: Box::new(CloseReason::UpstreamErrorEvent {
                                    annotated_json: annotated,
                                    close_reason: "upstream websocket error event",
                                    error,
                                }),
                                keep_session_for_close: true,
                            };
                        }
                        let needs_annotate =
                            parsed.as_ref().is_none_or(|event| event.has_error_field);
                        let annotated = needs_annotate
                            .then(|| annotate_error_json(&raw_msg, err_req_id))
                            .flatten();
                        let outgoing = annotated.as_deref().unwrap_or(&raw_msg);
                        if let Err(write_err) = sink.write_text(outgoing) {
                            self.pending_relay_frames.extend(frames);
                            return WarmSessionCheck::Closing {
                                reason: Box::new(downstream_write_close_reason(write_err)),
                                keep_session_for_close: true,
                            };
                        }
                    }
                }
                RelayInboundFrame::HttpBridgeRequired => {
                    session.clear_pending_content();
                    saw_http_bridge = true;
                }
                RelayInboundFrame::Close { code, reason, .. } => {
                    session.clear_pending_content();
                    match WsCloseDisposition::classify(code) {
                        WsCloseDisposition::RetryableTransport => {
                            saw_terminal = true;
                        }
                        WsCloseDisposition::TerminalForward { code } => {
                            self.pending_relay_frames.extend(frames);
                            return WarmSessionCheck::Closing {
                                reason: Box::new(CloseReason::ForwardUpstreamClose {
                                    code,
                                    reason: reason.unwrap_or_default(),
                                }),
                                keep_session_for_close: false,
                            };
                        }
                    }
                }
                RelayInboundFrame::Error {
                    request_id,
                    identity,
                } => {
                    session.clear_pending_content();
                    match identity {
                        Ok(remote) => match RelayErrorDisposition::classify(remote.biz_code()) {
                            Some(RelayErrorDisposition::HttpBridgeRequired) => {
                                saw_http_bridge = true;
                            }
                            Some(RelayErrorDisposition::Retryable(_)) => {
                                saw_terminal = true;
                            }
                            _ => {
                                self.pending_relay_frames.extend(frames);
                                return WarmSessionCheck::Closing {
                                    reason: Box::new(CloseReason::StructuredRelayError {
                                        request_id,
                                        error: remote,
                                    }),
                                    keep_session_for_close: false,
                                };
                            }
                        },
                        Err(defect) => {
                            self.pending_relay_frames.extend(frames);
                            return WarmSessionCheck::Closing {
                                reason: Box::new(CloseReason::ProtocolError(
                                    relay_error_identity_defect_error(&defect)
                                        .with_request_id(&request_id),
                                )),
                                keep_session_for_close: false,
                            };
                        }
                    }
                }
                RelayInboundFrame::SessionReady { .. } => {}
            }
        }
        if saw_http_bridge {
            return WarmSessionCheck::HttpBridgeRequired;
        }
        if saw_terminal || session.is_remote_ended() {
            return WarmSessionCheck::Closed;
        }
        WarmSessionCheck::Reusable
    }

    fn open_and_submit_native_ws(
        &mut self,
        session_context: SessionContext,
        recovery_budget: RecoveryBudget,
        realtime_service: &ClientRealtimeService<'_>,
        config: &ClientServiceConfig,
        response_store: &mut dyn ResponseHistoryStore,
    ) -> TransportState {
        let turn_state = self
            .ledger
            .resolve_session_turn_state(session_context.cache_session_key.as_deref(), response_store);
        match realtime_service.start_responses_websocket_session(
            config,
            &session_context,
            &self.handshake,
            turn_state.as_deref(),
        ) {
            Ok(SessionStartOutcome::HttpBridgeRequired) => {
                let req_id = self.handshake.connection_request_id.clone();
                self.fallback_to_http_bridge_or_fail_close(
                    session_context.cache_session_key,
                    &req_id,
                )
            }
            Ok(SessionStartOutcome::Closed { code, reason }) => {
                let trimmed_reason = reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty());
                match WsCloseDisposition::classify(code) {
                    WsCloseDisposition::RetryableTransport => TransportState::recovering(
                        PreOutputFailure::RetryableClose {
                            reason: trimmed_reason
                                .unwrap_or("upstream websocket closed before handshake")
                                .to_string(),
                        },
                        Box::new(ActiveNativeTurn::unstarted(
                            session_context,
                            recovery_budget,
                        )),
                        None,
                    ),
                    WsCloseDisposition::TerminalForward { code } => {
                        self.ledger.rollback(RollbackReason::TransportError);
                        TransportState::closing(
                            CloseReason::ForwardUpstreamClose {
                                code,
                                reason: trimmed_reason.unwrap_or("").to_string(),
                            },
                            None,
                        )
                    }
                }
            }
            Ok(SessionStartOutcome::Started {
                session,
                initial_frames,
            }) => {
                self.last_session_context = Some(session.context.clone());
                self.submit_turn_on_session(
                    Box::new(session),
                    initial_frames,
                    session_context,
                    recovery_budget,
                    realtime_service,
                    response_store,
                )
            }
            Err(error) => TransportState::recovering(
                PreOutputFailure::SessionStartFailed(error),
                Box::new(ActiveNativeTurn::unstarted(
                    session_context,
                    recovery_budget,
                )),
                None,
            ),
        }
    }

    fn submit_turn_on_session(
        &mut self,
        mut session: Box<ActiveRelaySession>,
        initial_frames: Vec<RelayInboundFrame>,
        session_context: SessionContext,
        recovery_budget: RecoveryBudget,
        realtime_service: &ClientRealtimeService<'_>,
        response_store: &mut dyn ResponseHistoryStore,
    ) -> TransportState {
        let initial_has_terminal = initial_frames.iter().any(|frame| {
            matches!(
                frame,
                RelayInboundFrame::HttpBridgeRequired
                    | RelayInboundFrame::Close { .. }
                    | RelayInboundFrame::Error { .. }
            )
        });
        if initial_has_terminal {
            self.pending_relay_frames.extend(initial_frames);
            return TransportState::InFlightNativeWs {
                session,
                turn: Box::new(ActiveNativeTurn::unstarted(
                    session_context,
                    recovery_budget,
                )),
            };
        }

        let envelope = {
            let Some(pending) = self.ledger.pending() else {
                return TransportState::closing(
                    CloseReason::ProtocolError(UserClientError::new(
                        UserClientApiStatus::ResponsesWebSocketSessionNotStarted,
                        "pending turn missing during realtime submission",
                    )),
                    Some((session, false)),
                );
            };
            let resolver = HistoryResolver::new(self.ledger.committed(), response_store);
            resolver.build_client_envelope(pending, &self.handshake.forwarded_headers)
        };
        let envelope = match envelope {
            Ok(envelope) => envelope,
            Err(error) => {
                self.ledger.rollback(RollbackReason::ProtocolError);
                return TransportState::closing(
                    CloseReason::ProtocolError(error),
                    Some((session, false)),
                );
            }
        };

        self.pending_relay_frames.extend(initial_frames);
        match realtime_service.send_billable_turn(&mut session, &envelope) {
            Ok(SendClientMessageOutcome::Sent {
                turn_request_id,
                immediate_frames,
            }) => {
                self.last_session_context = Some(session.context.clone());
                self.pending_relay_frames.extend(immediate_frames);
                TransportState::InFlightNativeWs {
                    session,
                    turn: Box::new(ActiveNativeTurn::submitted(
                        turn_request_id,
                        session_context,
                        recovery_budget,
                    )),
                }
            }
            Ok(SendClientMessageOutcome::RemoteEnded {
                reason,
                remaining_frames,
            }) => {
                self.pending_relay_frames.extend(remaining_frames);
                let drained: Vec<_> = self.pending_relay_frames.drain(..).collect();
                let saw_http_bridge = drained
                    .iter()
                    .any(|frame| matches!(frame, RelayInboundFrame::HttpBridgeRequired));
                self.consume_closing_frames(&mut session, drained, response_store);
                drop(session);
                if saw_http_bridge {
                    let req_id = self.handshake.connection_request_id.clone();
                    return self.fallback_to_http_bridge_or_fail_close(
                        session_context.cache_session_key,
                        &req_id,
                    );
                }
                TransportState::recovering(
                    PreOutputFailure::SendRejectedRemoteEnded { reason },
                    Box::new(ActiveNativeTurn::unstarted(
                        session_context,
                        recovery_budget,
                    )),
                    None,
                )
            }
            Err(error) => {
                self.ledger.rollback(RollbackReason::TransportError);
                TransportState::closing(CloseReason::ProtocolError(error), Some((session, false)))
            }
        }
    }

    fn try_prepare_http_bridge_transition(
        &mut self,
        cache_session_key: Option<String>,
    ) -> Option<TransportState> {
        let expansion = self
            .ledger
            .pending()
            .map(HistoryResolver::expand_for_http_bridge)
            .unwrap_or(BridgeExpansion::Unavailable);
        match expansion {
            BridgeExpansion::InterceptAsLocalPrewarm => {
                self.ledger.rollback(RollbackReason::LocalPrewarm);
                Some(TransportState::PrewarmLocal {
                    mode: TransportMode::HttpBridge,
                    warm_session: None,
                })
            }
            BridgeExpansion::Ready {
                body_json,
                inlined_wire_payload,
            } => {
                if let Some(pending) = self.ledger.pending_mut() {
                    if let Some(inlined) = inlined_wire_payload {
                        pending.wire_payload = inlined;
                    }
                    pending.clear_staged_observations();
                }
                Some(TransportState::InFlightHttpBridge {
                    turn: ActiveBridgeTurn {
                        body_json,
                        cache_session_key,
                    },
                })
            }
            BridgeExpansion::Unavailable => None,
        }
    }

    fn enter_http_bridge_for_pending(
        &mut self,
        cache_session_key: Option<String>,
    ) -> TransportState {
        self.try_prepare_http_bridge_transition(cache_session_key)
            .unwrap_or_else(|| {
                self.ledger.rollback(RollbackReason::ProtocolError);
                TransportState::closing(
                    CloseReason::ProtocolError(UserClientError::new(
                        UserClientApiStatus::ResponsesWebSocketBridgeReplayUnavailable,
                        "responses websocket turn cannot be replayed through HTTP bridge",
                    )),
                    None,
                )
            })
    }

    fn step_prewarm_local(
        &mut self,
        mode: TransportMode,
        warm_session: Option<Box<ActiveRelaySession>>,
        sink: &mut dyn DownstreamSink,
    ) -> TransportState {
        // Codex treats an empty response ID as an absent continuation baseline.
        // TurnLedger::committed stays completely untouched.
        if let Err(write_err) = sink.write_turn_terminal(LOCAL_PREWARM_COMPLETED_JSON) {
            return TransportState::closing(
                downstream_write_close_reason(write_err),
                warm_session.map(|session| (session, false)),
            );
        }
        TransportState::Idle { mode, warm_session }
    }

    fn step_in_flight_native_ws(
        &mut self,
        mut session: Box<ActiveRelaySession>,
        mut turn: Box<ActiveNativeTurn>,
        realtime_service: &ClientRealtimeService<'_>,
        response_store: &mut dyn ResponseHistoryStore,
        source: &mut dyn DownstreamSource,
        sink: &mut dyn DownstreamSink,
    ) -> TransportState {
        if sink.is_disconnected() {
            turn.output_gate = OutputGate::DownstreamGone;
            self.ledger.rollback(RollbackReason::Cancelled);
            return TransportState::closing(CloseReason::ClientDisconnected, Some((session, true)));
        }

        // 1. Non-blocking downstream poll for queued turns, interrupts, or disconnect.
        match self.decode_downstream_poll(source.try_next()) {
            Ok(Some(InboundWsFrame::Turn(parsed))) => {
                sink.accept_turn();
                self.turn_queue
                    .push_back(QueuedTurn::Create(Box::new(parsed)));
                return TransportState::InFlightNativeWs { session, turn };
            }
            Ok(Some(InboundWsFrame::PrewarmLocal)) => {
                sink.accept_turn();
                self.turn_queue.push_back(QueuedTurn::PrewarmLocal);
                return TransportState::InFlightNativeWs { session, turn };
            }
            Ok(Some(InboundWsFrame::Interrupt { raw_json })) => {
                let envelope = RealtimeClientEnvelope {
                    message: raw_json,
                    history: Default::default(),
                };
                match realtime_service.send_control_message(&mut session, &envelope) {
                    Ok(SendClientMessageOutcome::Sent {
                        immediate_frames, ..
                    }) => {
                        self.pending_relay_frames.extend(immediate_frames);
                    }
                    Ok(SendClientMessageOutcome::RemoteEnded {
                        remaining_frames, ..
                    }) => {
                        self.pending_relay_frames.extend(remaining_frames);
                        turn.eof_pending = true;
                    }
                    Err(error) => {
                        finalize_active_turn_fail(&mut session, &mut turn, &error);
                        self.ledger.rollback(RollbackReason::TransportError);
                        return TransportState::closing(
                            CloseReason::ProtocolError(error),
                            Some((session, true)),
                        );
                    }
                }
                return TransportState::InFlightNativeWs { session, turn };
            }
            Ok(Some(InboundWsFrame::ClientClose | InboundWsFrame::ClientDisconnected)) => {
                sink.mark_disconnected();
                turn.output_gate = OutputGate::DownstreamGone;
                self.ledger.rollback(RollbackReason::Cancelled);
                return TransportState::closing(
                    CloseReason::ClientDisconnected,
                    Some((session, true)),
                );
            }
            Ok(Some(InboundWsFrame::BinaryUnsupported)) => {
                self.ledger.rollback(RollbackReason::ProtocolError);
                return TransportState::closing(
                    CloseReason::ProtocolError(binary_unsupported_error()),
                    Some((session, true)),
                );
            }
            Ok(Some(InboundWsFrame::Pong)) | Ok(None) => {}
            Err(error) => {
                self.ledger.rollback(RollbackReason::ProtocolError);
                return TransportState::closing(
                    CloseReason::ProtocolError(error),
                    Some((session, true)),
                );
            }
        }

        // 2. Ensure `pending_relay_frames` has work, or handle CleanEof / Timeout.
        if self.pending_relay_frames.is_empty() {
            if turn.eof_pending {
                return self.handle_in_flight_clean_eof(session, turn, sink);
            }
            match session.drain_available_frames() {
                Ok(frames) if !frames.is_empty() => {
                    self.pending_relay_frames.extend(frames);
                }
                Ok(_) => match session.recv_frame(IN_FLIGHT_UPSTREAM_WAIT) {
                    Ok(RelayStreamRead::Frame(first)) => {
                        self.pending_relay_frames.push_back(first);
                        if let Ok(more) = session.drain_available_frames() {
                            self.pending_relay_frames.extend(more);
                        }
                    }
                    Ok(RelayStreamRead::Timeout) => {
                        return TransportState::InFlightNativeWs { session, turn };
                    }
                    Ok(RelayStreamRead::CleanEof) => {
                        if let Ok(more) = session.drain_available_frames() {
                            self.pending_relay_frames.extend(more);
                        }
                        turn.eof_pending = true;
                        if self.pending_relay_frames.is_empty() {
                            return self.handle_in_flight_clean_eof(session, turn, sink);
                        }
                    }
                    Err(error) => {
                        return self.fail_in_flight_transport(
                            session,
                            turn,
                            error,
                            response_store,
                            sink,
                        );
                    }
                },
                Err(error) => {
                    return self.fail_in_flight_transport(
                        session,
                        turn,
                        error,
                        response_store,
                        sink,
                    );
                }
            }
        }

        // 3. Process the next Relay frame in strict FIFO order.
        let Some(frame) = self.pending_relay_frames.pop_front() else {
            return TransportState::InFlightNativeWs { session, turn };
        };

        match frame {
            RelayInboundFrame::WorkerMessage {
                request_id,
                turn_request_id,
                payload,
                usage_receipt_json,
                codex_turn_state,
            } => {
                let err_req_id = if !turn_request_id.is_empty() {
                    turn_request_id.clone()
                } else {
                    turn.turn_request_id.clone().unwrap_or(request_id)
                };
                if let Some(turn_state) = codex_turn_state.as_deref() {
                    self.ledger.record_session_turn_state(
                        session.context.cache_session_key.as_deref(),
                        turn_state,
                        response_store,
                    );
                }
                let mut failed_receipt_identity: Option<UserClientResult<RemoteErrorIdentity>> =
                    None;
                if let Some(receipt_json) = usage_receipt_json.as_deref() {
                    let outcome = match session.validate_usage_receipt(receipt_json, &turn_request_id)
                    {
                        Ok(outcome) => outcome,
                        Err(error) => {
                            let error = error.with_request_id(&err_req_id);
                            finalize_active_turn_fail(&mut session, &mut turn, &error);
                            self.ledger.rollback(RollbackReason::ProtocolError);
                            self.pending_relay_frames.clear();
                            return TransportState::closing(
                                CloseReason::ProtocolError(error),
                                Some((session, true)),
                            );
                        }
                    };
                    let active_turn_receipt = turn_request_id.is_empty()
                        || turn.turn_request_id.as_deref() == Some(turn_request_id.as_str());
                    if !turn_request_id.is_empty()
                        && turn.turn_request_id.as_deref() == Some(turn_request_id.as_str())
                    {
                        turn.evidence = TurnEvidenceState::Finalized;
                    }
                    if active_turn_receipt
                        && matches!(
                            outcome.status,
                            UsageReceiptOutcomeStatus::Failed
                                | UsageReceiptOutcomeStatus::Incomplete
                        )
                    {
                        failed_receipt_identity = Some(usage_receipt_error_identity(&outcome));
                    }
                }
                if payload.is_none() && usage_receipt_json.is_some() {
                    if let Some(identity) = failed_receipt_identity {
                        return self.handle_relay_error_in_flight(
                            session,
                            turn,
                            err_req_id,
                            identity,
                            response_store,
                            sink,
                        );
                    }
                    return TransportState::InFlightNativeWs { session, turn };
                }
                let Some(payload) = payload.as_ref() else {
                    let error = UserClientError::new(
                        UserClientApiStatus::RealtimeWorkerPayloadMissing,
                        "realtime worker message missing encrypted payload",
                    )
                    .with_request_id(&err_req_id);
                    finalize_active_turn_fail(&mut session, &mut turn, &error);
                    self.ledger.rollback(RollbackReason::ProtocolError);
                    self.pending_relay_frames.clear();
                    return TransportState::closing(
                        CloseReason::ProtocolError(error),
                        Some((session, true)),
                    );
                };

                let messages = match session.decrypt_worker_messages(payload, &turn_request_id) {
                    Ok(messages) => messages,
                    Err(error) => {
                        let error = error.with_request_id(&err_req_id);
                        finalize_active_turn_fail(&mut session, &mut turn, &error);
                        self.ledger.rollback(RollbackReason::ProtocolError);
                        self.pending_relay_frames.clear();
                        return TransportState::closing(
                            CloseReason::ProtocolError(error),
                            Some((session, true)),
                        );
                    }
                };

                for raw_msg in messages {
                    if turn.evidence == TurnEvidenceState::SubmittedUnreached
                        && (turn_request_id.is_empty()
                            || turn.turn_request_id.as_deref() == Some(turn_request_id.as_str()))
                    {
                        turn.evidence = TurnEvidenceState::WorkerReached;
                    }

                    let Some(event) = parse_upstream_event(raw_msg.clone()) else {
                        if let Err(write_err) = self.flush_early_events(&mut turn, &err_req_id, sink)
                        {
                            self.ledger.rollback(RollbackReason::Cancelled);
                            return TransportState::closing(
                                downstream_write_close_reason(write_err),
                                Some((session, true)),
                            );
                        }
                        let outgoing =
                            annotate_error_json(&raw_msg, &err_req_id).unwrap_or(raw_msg);
                        if let Err(write_err) = sink.write_text(&outgoing) {
                            turn.output_gate = OutputGate::DownstreamGone;
                            self.ledger.rollback(RollbackReason::Cancelled);
                            return TransportState::closing(
                                downstream_write_close_reason(write_err),
                                Some((session, true)),
                            );
                        }
                        continue;
                    };

                    let is_non_generating = self.ledger.pending().is_some_and(|pending| {
                        pending.prewarm_mode == PrewarmMode::NonGeneratingUpstream
                    }) || is_guardian_warmup(&turn.session_context);
                    if event.is_empty_completed
                        && turn.output_gate.is_buffering()
                        && !is_non_generating
                    {
                        let scope = self.detach_session_for_recovery(
                            session,
                            &mut turn,
                            response_store,
                        );
                        return TransportState::recovering(
                            PreOutputFailure::EmptyCompleted,
                            turn,
                            Some(scope),
                        );
                    }

                    if let Some(classified) = event.upstream_error {
                        if turn.output_gate.is_buffering() {
                            let scope = self.detach_session_for_recovery(
                                session,
                                &mut turn,
                                response_store,
                            );
                            return TransportState::recovering(
                                PreOutputFailure::UpstreamError {
                                    classified,
                                    relay_identity: None,
                                },
                                turn,
                                Some(scope),
                            );
                        }
                        let annotated = annotate_error_json(&event.raw_json, &err_req_id)
                            .unwrap_or_else(|| event.raw_json.clone());
                        let error = UserClientError::new(
                            UserClientApiStatus::ResponsesWebSocketTransportFailed,
                            &event.raw_json,
                        )
                        .with_request_id(&err_req_id);
                        finalize_active_turn_fail(&mut session, &mut turn, &error);
                        self.ledger.rollback(RollbackReason::ProtocolError);
                        self.pending_relay_frames.clear();
                        return TransportState::closing(
                            CloseReason::UpstreamErrorEvent {
                                annotated_json: annotated,
                                close_reason: "upstream websocket error event",
                                error,
                            },
                            Some((session, true)),
                        );
                    }

                    if event.kind.is_bufferable_early()
                        && let OutputGate::Buffering { early_events } = &mut turn.output_gate
                    {
                        early_events.push(event);
                        continue;
                    }

                    if let Err(write_err) = self.flush_early_events(&mut turn, &err_req_id, sink) {
                        self.ledger.rollback(RollbackReason::Cancelled);
                        return TransportState::closing(
                            downstream_write_close_reason(write_err),
                            Some((session, true)),
                        );
                    }

                    let annotated = event
                        .has_error_field
                        .then(|| annotate_error_json(&event.raw_json, &err_req_id))
                        .flatten();
                    let outgoing = annotated.as_deref().unwrap_or(&event.raw_json);
                    if let Some(terminal) = event.kind.terminal_event() {
                        if let Err(write_err) = sink.write_turn_terminal(outgoing) {
                            turn.output_gate = OutputGate::DownstreamGone;
                            self.ledger.rollback(RollbackReason::Cancelled);
                            return TransportState::closing(
                                downstream_write_close_reason(write_err),
                                Some((session, true)),
                            );
                        }
                        self.ledger.observe_event(&event);
                        match terminal.outcome() {
                            TerminalOutcome::Completed(_) => {
                                let platform_req_id = turn
                                    .turn_request_id
                                    .as_deref()
                                    .or(Some(session.request_id.as_str()));
                                self.ledger.commit(platform_req_id, response_store);
                            }
                            TerminalOutcome::Rollback(reason) => {
                                self.ledger.rollback(reason);
                            }
                        }
                        // Any remaining drained Relay frames stay in `pending_relay_frames`
                        // and will be consumed in-order by `Idle`.
                        return TransportState::Idle {
                            mode: TransportMode::NativeWs,
                            warm_session: Some(session),
                        };
                    }

                    if let Err(write_err) = sink.write_text(outgoing) {
                        turn.output_gate = OutputGate::DownstreamGone;
                        self.ledger.rollback(RollbackReason::Cancelled);
                        return TransportState::closing(
                            downstream_write_close_reason(write_err),
                            Some((session, true)),
                        );
                    }
                    self.ledger.observe_event(&event);
                }

                if let Some(identity) = failed_receipt_identity {
                    return self.handle_relay_error_in_flight(
                        session,
                        turn,
                        err_req_id,
                        identity,
                        response_store,
                        sink,
                    );
                }

                TransportState::InFlightNativeWs { session, turn }
            }
            RelayInboundFrame::HttpBridgeRequired => {
                session.clear_pending_content();
                let err_req_id = turn
                    .turn_request_id
                    .as_deref()
                    .unwrap_or(&self.handshake.connection_request_id)
                    .to_string();
                if turn.output_gate.is_buffering() {
                    let scope =
                        self.detach_session_for_recovery(session, &mut turn, response_store);
                    finalize_superseded_evidence(Some(&scope), &mut turn, None);
                    return self.fallback_to_http_bridge_or_fail_close(
                        turn.session_context.cache_session_key,
                        &err_req_id,
                    );
                }
                flush_session_directory_mapper_to_sink(&mut session, &turn, &err_req_id, sink);
                let error = UserClientError::new(
                    UserClientApiStatus::ResponsesWebSocketActiveTurnClosed,
                    "Relay requested HTTP bridge after downstream output started",
                )
                .with_request_id(&err_req_id);
                finalize_active_turn_fail(&mut session, &mut turn, &error);
                self.ledger.rollback(RollbackReason::TransportError);
                self.consume_remaining_before_drop(&mut session, response_store);
                TransportState::closing(CloseReason::ProtocolError(error), None)
            }
            RelayInboundFrame::Close {
                request_id,
                code,
                reason,
            } => {
                session.clear_pending_content();
                let err_req_id = turn
                    .turn_request_id
                    .as_deref()
                    .unwrap_or(&request_id)
                    .to_string();
                let trimmed_reason = reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty());
                match WsCloseDisposition::classify(code) {
                    WsCloseDisposition::RetryableTransport if turn.output_gate.is_buffering() => {
                        let scope =
                            self.detach_session_for_recovery(session, &mut turn, response_store);
                        TransportState::recovering(
                            PreOutputFailure::RetryableClose {
                                reason: trimmed_reason
                                    .unwrap_or("upstream websocket closed before response")
                                    .to_string(),
                            },
                            turn,
                            Some(scope),
                        )
                    }
                    WsCloseDisposition::RetryableTransport => {
                        flush_session_directory_mapper_to_sink(
                            &mut session,
                            &turn,
                            &err_req_id,
                            sink,
                        );
                        let error = UserClientError::new(
                            UserClientApiStatus::ResponsesWebSocketActiveTurnClosed,
                            trimmed_reason
                                .unwrap_or("upstream websocket closed after partial response"),
                        )
                        .with_request_id(&err_req_id);
                        finalize_active_turn_fail(&mut session, &mut turn, &error);
                        self.ledger.rollback(RollbackReason::TransportError);
                        self.consume_remaining_before_drop(&mut session, response_store);
                        TransportState::closing(CloseReason::ProtocolError(error), None)
                    }
                    WsCloseDisposition::TerminalForward { code } => {
                        flush_session_directory_mapper_to_sink(
                            &mut session,
                            &turn,
                            &err_req_id,
                            sink,
                        );
                        if let Some(turn_id) = turn.turn_request_id.as_deref() {
                            let message = trimmed_reason.map(str::to_string).unwrap_or_else(|| {
                                format!("upstream websocket closed with code {code}")
                            });
                            let error = UserClientError::new(
                                UserClientApiStatus::ResponsesWebSocketActiveTurnClosed,
                                message,
                            )
                            .with_request_id(turn_id);
                            finalize_active_turn_fail(&mut session, &mut turn, &error);
                        }
                        self.ledger.rollback(RollbackReason::TransportError);
                        self.consume_remaining_before_drop(&mut session, response_store);
                        TransportState::closing(
                            CloseReason::ForwardUpstreamClose {
                                code,
                                reason: trimmed_reason.unwrap_or("").to_string(),
                            },
                            None,
                        )
                    }
                }
            }
            RelayInboundFrame::Error {
                request_id,
                identity,
            } => {
                session.clear_pending_content();
                let err_req_id = turn
                    .turn_request_id
                    .as_deref()
                    .unwrap_or(&request_id)
                    .to_string();
                self.handle_relay_error_in_flight(
                    session,
                    turn,
                    err_req_id,
                    identity.map_err(|defect| relay_error_identity_defect_error(&defect)),
                    response_store,
                    sink,
                )
            }
            RelayInboundFrame::SessionReady { .. } => {
                TransportState::InFlightNativeWs { session, turn }
            }
        }
    }

    fn handle_relay_error_in_flight(
        &mut self,
        mut session: Box<ActiveRelaySession>,
        mut turn: Box<ActiveNativeTurn>,
        err_req_id: String,
        identity: UserClientResult<RemoteErrorIdentity>,
        response_store: &mut dyn ResponseHistoryStore,
        sink: &mut dyn DownstreamSink,
    ) -> TransportState {
        session.clear_pending_content();
        match identity {
            Ok(remote) if turn.output_gate.is_buffering() => {
                match RelayErrorDisposition::classify(remote.biz_code()) {
                    Some(RelayErrorDisposition::Semantic(kind)) => {
                        let scope =
                            self.detach_session_for_recovery(session, &mut turn, response_store);
                        let raw_message = remote.message().to_string();
                        TransportState::recovering(
                            PreOutputFailure::UpstreamError {
                                classified: ClassifiedUpstreamError { kind, raw_message },
                                relay_identity: Some(remote),
                            },
                            turn,
                            Some(scope),
                        )
                    }
                    Some(RelayErrorDisposition::HttpBridgeRequired) => {
                        let scope =
                            self.detach_session_for_recovery(session, &mut turn, response_store);
                        TransportState::recovering(
                            PreOutputFailure::HttpBridgeRequired { identity: remote },
                            turn,
                            Some(scope),
                        )
                    }
                    Some(RelayErrorDisposition::Retryable(_)) => {
                        let scope =
                            self.detach_session_for_recovery(session, &mut turn, response_store);
                        TransportState::recovering(
                            PreOutputFailure::RecoverableRelayError { identity: remote },
                            turn,
                            Some(scope),
                        )
                    }
                    None => {
                        let error = UserClientError::from_relay_error(
                            Some(remote.clone()),
                            remote.message(),
                        )
                        .with_request_id(&err_req_id);
                        finalize_active_turn_fail(&mut session, &mut turn, &error);
                        self.ledger.rollback(RollbackReason::TransportError);
                        self.consume_remaining_before_drop(&mut session, response_store);
                        TransportState::closing(
                            CloseReason::StructuredRelayError {
                                request_id: err_req_id,
                                error: remote,
                            },
                            None,
                        )
                    }
                }
            }
            Ok(remote) => {
                flush_session_directory_mapper_to_sink(&mut session, &turn, &err_req_id, sink);
                let error = UserClientError::from_relay_error(Some(remote.clone()), remote.message())
                    .with_request_id(&err_req_id);
                finalize_active_turn_fail(&mut session, &mut turn, &error);
                self.ledger.rollback(RollbackReason::TransportError);
                self.consume_remaining_before_drop(&mut session, response_store);
                TransportState::closing(
                    CloseReason::StructuredRelayError {
                        request_id: err_req_id,
                        error: remote,
                    },
                    None,
                )
            }
            Err(error) => {
                flush_session_directory_mapper_to_sink(&mut session, &turn, &err_req_id, sink);
                let error = error.with_request_id(&err_req_id);
                finalize_active_turn_fail(&mut session, &mut turn, &error);
                self.ledger.rollback(RollbackReason::ProtocolError);
                self.consume_remaining_before_drop(&mut session, response_store);
                TransportState::closing(CloseReason::ProtocolError(error), None)
            }
        }
    }

    fn fail_in_flight_transport(
        &mut self,
        mut session: Box<ActiveRelaySession>,
        mut turn: Box<ActiveNativeTurn>,
        error: UserClientError,
        response_store: &mut dyn ResponseHistoryStore,
        sink: &mut dyn DownstreamSink,
    ) -> TransportState {
        let err_req_id = turn
            .turn_request_id
            .as_deref()
            .unwrap_or(&self.handshake.connection_request_id)
            .to_string();
        let error = error.with_request_id(&err_req_id);
        if turn.output_gate.is_buffering() {
            let scope = self.detach_session_for_recovery(session, &mut turn, response_store);
            return TransportState::recovering(
                PreOutputFailure::TransportError(error),
                turn,
                Some(scope),
            );
        }
        flush_session_directory_mapper_to_sink(&mut session, &turn, &err_req_id, sink);
        finalize_active_turn_fail(&mut session, &mut turn, &error);
        self.ledger.rollback(RollbackReason::TransportError);
        TransportState::closing(CloseReason::ProtocolError(error), Some((session, true)))
    }

    fn handle_in_flight_clean_eof(
        &mut self,
        mut session: Box<ActiveRelaySession>,
        mut turn: Box<ActiveNativeTurn>,
        sink: &mut dyn DownstreamSink,
    ) -> TransportState {
        if turn.output_gate.is_buffering() {
            if let Some(id) = turn.turn_request_id.as_deref()
                && !session.mark_turn_finalized(id)
            {
                turn.evidence = TurnEvidenceState::Finalized;
            }
            let scope = session.evidence_scope.clone();
            drop(session);
            return TransportState::recovering(PreOutputFailure::CleanEof, turn, Some(scope));
        }
        let err_req_id = turn
            .turn_request_id
            .as_deref()
            .unwrap_or(&self.handshake.connection_request_id)
            .to_string();
        flush_session_directory_mapper_to_sink(&mut session, &turn, &err_req_id, sink);
        let error = UserClientError::new(
            UserClientApiStatus::ResponsesWebSocketActiveTurnClosed,
            "upstream websocket closed after partial response",
        )
        .with_request_id(&err_req_id);
        finalize_active_turn_fail(&mut session, &mut turn, &error);
        self.ledger.rollback(RollbackReason::CleanEof);
        TransportState::closing(CloseReason::ProtocolError(error), None)
    }

    fn flush_early_events(
        &mut self,
        turn: &mut ActiveNativeTurn,
        err_req_id: &str,
        sink: &mut dyn DownstreamSink,
    ) -> UserClientResult<()> {
        let early_events = match std::mem::replace(&mut turn.output_gate, OutputGate::Committed) {
            OutputGate::Buffering { early_events } => early_events,
            OutputGate::Committed => return Ok(()),
            OutputGate::DownstreamGone => {
                turn.output_gate = OutputGate::DownstreamGone;
                return Ok(());
            }
        };
        for event in early_events {
            let annotated = event
                .has_error_field
                .then(|| annotate_error_json(&event.raw_json, err_req_id))
                .flatten();
            let outgoing = annotated.as_deref().unwrap_or(&event.raw_json);
            if let Err(write_err) = sink.write_text(outgoing) {
                turn.output_gate = OutputGate::DownstreamGone;
                return Err(write_err);
            }
            self.ledger.observe_event(&event);
        }
        Ok(())
    }

    fn detach_session_for_recovery(
        &mut self,
        mut session: Box<ActiveRelaySession>,
        turn: &mut ActiveNativeTurn,
        response_store: &mut dyn ResponseHistoryStore,
    ) -> EvidenceScope {
        self.consume_remaining_before_drop(&mut session, response_store);
        if let Some(id) = turn.turn_request_id.as_deref()
            && !session.mark_turn_finalized(id)
        {
            turn.evidence = TurnEvidenceState::Finalized;
        }
        session.evidence_scope.clone()
    }

    fn consume_closing_frames(
        &mut self,
        session: &mut ActiveRelaySession,
        frames: Vec<RelayInboundFrame>,
        response_store: &mut dyn ResponseHistoryStore,
    ) {
        let turn_states = session.consume_closing_frames(frames);
        self.record_turn_states(session, turn_states, response_store);
    }

    fn record_turn_states(
        &mut self,
        session: &ActiveRelaySession,
        turn_states: Vec<String>,
        response_store: &mut dyn ResponseHistoryStore,
    ) {
        for turn_state in turn_states {
            self.ledger.record_session_turn_state(
                session.context.cache_session_key.as_deref(),
                &turn_state,
                response_store,
            );
        }
    }

    fn teardown_warm_session(
        &mut self,
        mut session: Box<ActiveRelaySession>,
        reason: &str,
        response_store: &mut dyn ResponseHistoryStore,
    ) {
        self.consume_remaining_before_drop(&mut session, response_store);
        if session.has_unreceipted_turns() {
            let (turn_states, error) =
                session.close_and_drain(1000, reason, REALTIME_IDLE_CLOSE_TIMEOUT);
            self.record_turn_states(&session, turn_states, response_store);
            if let Some(error) = error {
                tracing::warn!(
                    error = %error,
                    reason,
                    "failed to drain unreceipted warm realtime session during teardown"
                );
            }
        } else if !session.is_remote_ended()
            && let Ok(frames) = session.send_close(1000, reason)
        {
            self.consume_closing_frames(&mut session, frames, response_store);
        }
        drop(session);
    }

    fn consume_remaining_before_drop(
        &mut self,
        session: &mut ActiveRelaySession,
        response_store: &mut dyn ResponseHistoryStore,
    ) {
        if let Ok(more) = session.drain_available_frames() {
            self.pending_relay_frames.extend(more);
        }
        let remaining: Vec<_> = self.pending_relay_frames.drain(..).collect();
        if !remaining.is_empty() {
            self.consume_closing_frames(session, remaining, response_store);
        }
    }

    fn step_recovering_pre_output(
        &mut self,
        failure: PreOutputFailure,
        mut previous_turn: Box<ActiveNativeTurn>,
        evidence_scope: Option<EvidenceScope>,
        realtime_service: &ClientRealtimeService<'_>,
        config: &ClientServiceConfig,
        response_store: &mut dyn ResponseHistoryStore,
    ) -> TransportState {
        let err_req_id = previous_turn
            .turn_request_id
            .as_deref()
            .unwrap_or(&self.handshake.connection_request_id)
            .to_string();
        let superseded_error = failure_to_superseded_error(&failure, &err_req_id);

        // Priority 1: Semantic retry on fresh Native WS (`previous_response_not_found`,
        // `invalid_encrypted_content`). Each semantic error kind has its own budget
        // independent of transport retries so transport -> semantic and 330428 -> 330427
        // chains can both succeed.
        if let PreOutputFailure::UpstreamError {
            classified: ref upstream_error,
            ..
        } = failure
            && matches!(
                upstream_error.kind,
                UpstreamErrorKind::PreviousResponseNotFound
                    | UpstreamErrorKind::InvalidEncryptedContent
            )
            && !previous_turn
                .recovery_budget
                .semantic_tried(upstream_error.kind)
            && let Some(pending) = self.ledger.pending_mut()
            && HistoryResolver::try_semantic_recovery(pending, upstream_error.kind).is_some()
        {
            // Never send `store: false` + `previous_response_id` on a fresh WS if
            // history is available to inline.
            if pending.requires_strict_affinity {
                let _ = HistoryResolver::try_semantic_recovery(
                    pending,
                    UpstreamErrorKind::PreviousResponseNotFound,
                );
            }
            if !pending.requires_strict_affinity {
                let next_budget = previous_turn
                    .recovery_budget
                    .with_semantic_tried(upstream_error.kind);
                finalize_superseded_evidence(
                    evidence_scope.as_ref(),
                    &mut previous_turn,
                    Some(&superseded_error),
                );
                return self.open_and_submit_native_ws(
                    previous_turn.session_context,
                    next_budget,
                    realtime_service,
                    config,
                    response_store,
                );
            }
        }

        // Priority 2: Transport / transient retry on fresh Native WS.
        let transport_retryable = match &failure {
            PreOutputFailure::SessionStartFailed(error)
            | PreOutputFailure::TransportError(error) => transport_error_is_retryable(error),
            PreOutputFailure::SendRejectedRemoteEnded { .. }
            | PreOutputFailure::RetryableClose { .. }
            | PreOutputFailure::CleanEof
            | PreOutputFailure::EmptyCompleted
            | PreOutputFailure::RecoverableRelayError { .. }
            | PreOutputFailure::UpstreamError {
                classified:
                    ClassifiedUpstreamError {
                        kind: UpstreamErrorKind::RateLimited | UpstreamErrorKind::Transient,
                        ..
                    },
                ..
            } => true,
            PreOutputFailure::HttpBridgeRequired { .. }
            | PreOutputFailure::UpstreamError { .. } => false,
        };
        if !previous_turn.recovery_budget.transport_tried
            && transport_retryable
            && let Some(pending) = self.ledger.pending_mut()
        {
            // If this turn relied on same-connection `store: false` + `previous_response_id`,
            // inline L1/L2 history before opening a fresh WS so reconnect never fails with 330428.
            if pending.requires_strict_affinity {
                let _ = HistoryResolver::try_semantic_recovery(
                    pending,
                    UpstreamErrorKind::PreviousResponseNotFound,
                );
            }
            if !pending.requires_strict_affinity {
                let next_budget = previous_turn.recovery_budget.with_transport_tried();
                pending.clear_staged_observations();
                finalize_superseded_evidence(
                    evidence_scope.as_ref(),
                    &mut previous_turn,
                    Some(&superseded_error),
                );
                return self.open_and_submit_native_ws(
                    previous_turn.session_context,
                    next_budget,
                    realtime_service,
                    config,
                    response_store,
                );
            }
        }

        // Priority 3: HTTP Bridge fallback (only for transport/bridgeable failures; fatal
        // local/trust/auth/billing/model/suspension/policy errors fail fast).
        let allow_http_bridge_fallback = match &failure {
            PreOutputFailure::SessionStartFailed(error)
            | PreOutputFailure::TransportError(error) => {
                session_start_error_allows_http_bridge_fallback(error)
            }
            PreOutputFailure::UpstreamError {
                classified:
                    ClassifiedUpstreamError {
                        kind: UpstreamErrorKind::Fatal,
                        ..
                    },
                ..
            } => false,
            _ => true,
        };
        if allow_http_bridge_fallback
            && let Some(next_state) = self.try_prepare_http_bridge_transition(
                previous_turn.session_context.cache_session_key.take(),
            )
        {
            finalize_superseded_evidence(
                evidence_scope.as_ref(),
                &mut previous_turn,
                Some(&superseded_error),
            );
            return next_state;
        }

        // Priority 4: Fail-Close preserving exact original error.
        let rollback_reason = match &failure {
            PreOutputFailure::CleanEof => RollbackReason::CleanEof,
            PreOutputFailure::UpstreamError { .. } | PreOutputFailure::EmptyCompleted => {
                RollbackReason::ProtocolError
            }
            _ => RollbackReason::TransportError,
        };
        self.ledger.rollback(rollback_reason);

        let (final_error_for_evidence, close_reason) = match failure {
            PreOutputFailure::UpstreamError {
                relay_identity: Some(identity),
                ..
            } => {
                let error =
                    UserClientError::from_relay_error(Some(identity.clone()), identity.message())
                        .with_request_id(&err_req_id);
                (
                    error,
                    CloseReason::StructuredRelayError {
                        request_id: err_req_id,
                        error: identity,
                    },
                )
            }
            PreOutputFailure::UpstreamError {
                classified: err,
                relay_identity: None,
            } => {
                let annotated = annotate_error_json(&err.raw_message, &err_req_id)
                    .unwrap_or_else(|| err.raw_message.clone());
                let error = UserClientError::new(
                    UserClientApiStatus::ResponsesWebSocketTransportFailed,
                    &err.raw_message,
                )
                .with_request_id(&err_req_id);
                (
                    error.clone(),
                    CloseReason::UpstreamErrorEvent {
                        annotated_json: annotated,
                        close_reason: "upstream websocket error event",
                        error,
                    },
                )
            }
            PreOutputFailure::EmptyCompleted => {
                let error = UserClientError::new(
                    UserClientApiStatus::ResponsesWebSocketTransportFailed,
                    EMPTY_COMPLETED_MESSAGE,
                )
                .with_request_id(&err_req_id);
                (error.clone(), CloseReason::ProtocolError(error))
            }
            PreOutputFailure::HttpBridgeRequired { identity }
            | PreOutputFailure::RecoverableRelayError { identity } => {
                let error =
                    UserClientError::from_relay_error(Some(identity.clone()), identity.message())
                        .with_request_id(&err_req_id);
                (
                    error,
                    CloseReason::StructuredRelayError {
                        request_id: err_req_id,
                        error: identity,
                    },
                )
            }
            PreOutputFailure::SessionStartFailed(error)
            | PreOutputFailure::TransportError(error) => {
                (error.clone(), CloseReason::ProtocolError(error))
            }
            PreOutputFailure::SendRejectedRemoteEnded { reason }
            | PreOutputFailure::RetryableClose { reason } => {
                let error = UserClientError::new(
                    UserClientApiStatus::ResponsesWebSocketTransportFailed,
                    reason,
                )
                .with_request_id(&err_req_id);
                (error.clone(), CloseReason::ProtocolError(error))
            }
            PreOutputFailure::CleanEof => {
                let error = UserClientError::new(
                    UserClientApiStatus::ResponsesWebSocketTransportFailed,
                    "upstream websocket closed before response",
                )
                .with_request_id(&err_req_id);
                (error.clone(), CloseReason::ProtocolError(error))
            }
        };

        finalize_failed_evidence(
            evidence_scope.as_ref(),
            &mut previous_turn,
            &final_error_for_evidence,
        );
        TransportState::closing(close_reason, None)
    }

    fn fallback_to_http_bridge_or_fail_close(
        &mut self,
        cache_session_key: Option<String>,
        err_req_id: &str,
    ) -> TransportState {
        self.try_prepare_http_bridge_transition(cache_session_key)
            .unwrap_or_else(|| {
                self.ledger.rollback(RollbackReason::TransportError);
                let error = UserClientError::new(
                    UserClientApiStatus::ResponsesWebSocketBridgeFallbackUnavailable,
                    "upstream websocket transport failed before response and no HTTP bridge fallback payload was available",
                )
                .with_request_id(err_req_id);
                TransportState::closing(CloseReason::ProtocolError(error), None)
            })
    }

    fn step_in_flight_http_bridge(
        &mut self,
        turn: ActiveBridgeTurn,
        provider_api_service: &ClientProviderApiService<'_>,
        config: &ClientServiceConfig,
        response_store: &mut dyn ResponseHistoryStore,
        source: &mut dyn DownstreamSource,
        sink: &mut dyn DownstreamSink,
    ) -> TransportState {
        if let Err(error) =
            poll_downstream_for_http_bridge(source, sink, &mut self.turn_queue, &self.handshake)
        {
            self.ledger.rollback(RollbackReason::Cancelled);
            if error.is_downstream_disconnect() {
                sink.mark_disconnected();
                return TransportState::closing(CloseReason::ClientDisconnected, None);
            }
            return TransportState::closing(CloseReason::ProtocolError(error), None);
        }

        let turn_state = self
            .ledger
            .resolve_session_turn_state(turn.cache_session_key.as_deref(), response_store);
        let handshake = &self.handshake;
        let bridge_context = HttpBridgeRequestContext {
            handshake,
            cache_session_key: turn.cache_session_key.as_deref(),
            turn_state: turn_state.as_deref(),
            agent_rules: self.agent_rules.clone(),
        };

        let result = {
            let turn_queue = &mut self.turn_queue;
            let ledger_cell = RefCell::new(&mut self.ledger);
            execute_http_bridge_turn(
                provider_api_service,
                config,
                response_store,
                &bridge_context,
                turn.body_json,
                |item| {
                    poll_downstream_for_http_bridge(source, sink, turn_queue, handshake)?;
                    match item {
                        BridgeStreamItem::Event(event) => {
                            if event.kind.terminal_event().is_some() {
                                sink.write_turn_terminal(&event.raw_json)?;
                            } else {
                                sink.write_text(&event.raw_json)?;
                            }
                            ledger_cell.borrow_mut().observe_event(event);
                            Ok(())
                        }
                        BridgeStreamItem::UntypedText(raw) => sink.write_text(raw),
                    }
                },
                |classified| {
                    let mut ledger = ledger_cell.borrow_mut();
                    let pending = ledger.pending_mut()?;
                    HistoryResolver::try_semantic_recovery(pending, classified.kind)?;
                    match HistoryResolver::expand_for_http_bridge(pending) {
                        BridgeExpansion::Ready {
                            body_json,
                            inlined_wire_payload,
                        } => {
                            if let Some(inlined) = inlined_wire_payload {
                                pending.wire_payload = inlined;
                            }
                            Some(body_json)
                        }
                        BridgeExpansion::InterceptAsLocalPrewarm
                        | BridgeExpansion::Unavailable => None,
                    }
                },
            )
        };

        match result {
            Ok(HttpBridgeTurnOutcome::Finished {
                bridge_request_id,
                terminal,
                turn_state,
            }) => {
                if let Some(ts) = turn_state.as_deref() {
                    self.ledger.record_session_turn_state(
                        turn.cache_session_key.as_deref(),
                        ts,
                        response_store,
                    );
                }
                match terminal {
                    BridgeTerminal::Explicit(terminal_event) => match terminal_event.outcome() {
                        TerminalOutcome::Completed(_) => {
                            self.ledger
                                .commit(Some(&bridge_request_id), response_store);
                        }
                        TerminalOutcome::Rollback(reason) => {
                            self.ledger.rollback(reason);
                        }
                    },
                    BridgeTerminal::SseDone => {
                        // Clean SSE `[DONE]` after typed events without explicit terminal event.
                        sink.complete_turn();
                        self.ledger
                            .commit(Some(&bridge_request_id), response_store);
                    }
                }
                TransportState::Idle {
                    mode: TransportMode::HttpBridge,
                    warm_session: None,
                }
            }
            Ok(HttpBridgeTurnOutcome::UpstreamError {
                bridge_request_id,
                event,
                failure,
            }) => {
                self.ledger.rollback(RollbackReason::ProtocolError);
                let annotated = annotate_error_json(&event.raw_json, &bridge_request_id)
                    .unwrap_or(event.raw_json);
                let error = failure.unwrap_or_else(|| {
                    UserClientError::new(
                        UserClientApiStatus::ResponsesWebSocketTransportFailed,
                        &annotated,
                    )
                    .with_request_id(&bridge_request_id)
                });
                TransportState::closing(
                    CloseReason::UpstreamErrorEvent {
                        annotated_json: annotated,
                        close_reason: "upstream http bridge error event",
                        error,
                    },
                    None,
                )
            }
            Ok(HttpBridgeTurnOutcome::TerminalFollowedByError {
                bridge_request_id,
                terminal,
                failure,
            }) => {
                match terminal.outcome() {
                    TerminalOutcome::Completed(_) => {
                        self.ledger
                            .commit(Some(&bridge_request_id), response_store);
                    }
                    TerminalOutcome::Rollback(reason) => {
                        self.ledger.rollback(reason);
                    }
                }
                // Terminal event was already delivered; record failure and close cleanly.
                sink.record_failure(failure);
                TransportState::closing(CloseReason::ClientCleanClose, None)
            }
            Err(error) => {
                self.ledger.rollback(RollbackReason::TransportError);
                if error.is_downstream_disconnect() {
                    sink.mark_disconnected();
                    TransportState::closing(CloseReason::ClientDisconnected, None)
                } else if error.is_response_write_failure() {
                    TransportState::closing(CloseReason::DownstreamWriteFailed(Some(error)), None)
                } else {
                    TransportState::closing(CloseReason::ProtocolError(error), None)
                }
            }
        }
    }

    fn finish_closing(
        &mut self,
        reason: CloseReason,
        active_session: Option<(Box<ActiveRelaySession>, bool)>,
        response_store: &mut dyn ResponseHistoryStore,
        sink: &mut dyn DownstreamSink,
    ) {
        // 1. Roll back any remaining pending turn in TurnLedger.
        let rollback_reason = match &reason {
            CloseReason::ClientCleanClose
            | CloseReason::ClientDisconnected
            | CloseReason::DownstreamWriteFailed(_) => RollbackReason::Cancelled,
            CloseReason::ProtocolError(_) | CloseReason::UpstreamErrorEvent { .. } => {
                RollbackReason::ProtocolError
            }
            CloseReason::StructuredRelayError { .. } | CloseReason::ForwardUpstreamClose { .. } => {
                RollbackReason::TransportError
            }
        };
        self.ledger.rollback(rollback_reason);

        // 2. Gracefully close and drain any active Relay session to preserve billing receipts.
        if let Some((mut session, has_active_turn)) = active_session {
            let buffered: Vec<_> = self.pending_relay_frames.drain(..).collect();
            if !buffered.is_empty() {
                self.consume_closing_frames(&mut session, buffered, response_store);
            }
            let (close_reason, drain_timeout) = if has_active_turn {
                ("client canceled", REALTIME_CLIENT_DISCONNECT_DRAIN_IDLE_TIMEOUT)
            } else {
                ("", REALTIME_IDLE_CLOSE_TIMEOUT)
            };
            let (turn_states, error) = session.close_and_drain(1000, close_reason, drain_timeout);
            self.record_turn_states(&session, turn_states, response_store);
            if let Some(error) = error
                && has_active_turn
            {
                tracing::warn!(
                    error = %error,
                    "failed to drain active realtime session during close"
                );
                sink.record_failure_if_none(error);
            }
            // Drop cancels any still-unreceipted turn IDs via `ActiveRelaySession::Drop`.
            drop(session);
        } else {
            self.pending_relay_frames.clear();
        }

        // 3. Emit terminal downstream wire frame / close action.
        match reason {
            CloseReason::ClientCleanClose => {
                if !sink.is_disconnected() {
                    let _ = sink.write_close(1000, "");
                }
            }
            CloseReason::ClientDisconnected => {
                sink.mark_disconnected();
            }
            CloseReason::DownstreamWriteFailed(error) => {
                sink.mark_disconnected();
                if let Some(error) = error {
                    sink.record_failure_if_none(error);
                }
            }
            CloseReason::ProtocolError(error) => {
                if !sink.is_disconnected() && !error.is_response_write_failure() {
                    let _ = sink.write_error(&error);
                } else {
                    sink.record_failure(error);
                }
            }
            CloseReason::UpstreamErrorEvent {
                annotated_json,
                close_reason,
                error,
            } => {
                if !sink.is_disconnected() {
                    let _ = sink.write_upstream_error(&annotated_json, close_reason, &error);
                } else {
                    sink.record_failure(error);
                }
            }
            CloseReason::StructuredRelayError { request_id, error } => {
                if !sink.is_disconnected() {
                    let _ = sink.write_structured_error(&request_id, &error);
                } else {
                    sink.record_failure(
                        UserClientError::from_relay_error(Some(error.clone()), error.message())
                            .with_request_id(&request_id),
                    );
                }
            }
            CloseReason::ForwardUpstreamClose { code, reason } => {
                if !sink.is_disconnected() {
                    let _ = sink.write_close(code, &reason);
                }
            }
        }
    }

    fn decode_downstream_poll(
        &self,
        poll: UserClientResult<DownstreamPoll>,
    ) -> UserClientResult<Option<InboundWsFrame>> {
        match poll {
            Ok(DownstreamPoll::Empty) => Ok(None),
            Ok(DownstreamPoll::Disconnected) => Ok(Some(InboundWsFrame::ClientDisconnected)),
            Ok(DownstreamPoll::Frame(DownstreamRawFrame::Close)) => {
                Ok(Some(InboundWsFrame::ClientClose))
            }
            Ok(DownstreamPoll::Frame(DownstreamRawFrame::Pong)) => Ok(Some(InboundWsFrame::Pong)),
            Ok(DownstreamPoll::Frame(DownstreamRawFrame::Binary)) => {
                Ok(Some(InboundWsFrame::BinaryUnsupported))
            }
            Ok(DownstreamPoll::Frame(DownstreamRawFrame::Text(raw))) => {
                parse_inbound_ws_text(raw, &self.handshake).map(Some)
            }
            Err(error) if error.is_downstream_disconnect() => {
                Ok(Some(InboundWsFrame::ClientDisconnected))
            }
            Err(error) => Err(error),
        }
    }

    fn refresh_and_notify_turn_model(
        &self,
        parsed: &ParsedCreateTurn,
        config: &mut ClientServiceConfig,
        on_turn_model: &mut dyn FnMut(&str, &str),
        refresh_model_providers: &mut RefreshModelProviders<'_>,
    ) -> UserClientResult<()> {
        let Some(model) = parsed
            .requested_model
            .as_deref()
            .or_else(|| self.ledger.connection_model())
        else {
            return Ok(());
        };
        let effort = parsed.requested_reasoning_effort.as_deref();
        if !config.catalog_contains_model_or_variant(model)
            || (!config.model_providers.contains_key(model)
                && config.resolve_effort_variant_model(model, effort).is_err())
        {
            refresh_model_providers(config, model, effort)?;
        }
        let diagnostic_model = if !config.catalog_contains_model_or_variant(model)
            && crate::application::provider_api::is_background_title_request(
                InboundOperation::OpenAiResponsesWebsocket,
                &parsed.payload,
            )
            && let Some(fallback) =
                config.resolve_title_fallback(Some(InboundOperation::OpenAiResponsesWebsocket))
        {
            fallback.model
        } else {
            config
                .resolve_effort_variant_model(model, effort)
                .unwrap_or_else(|_| model.to_string())
        };
        let provider = config
            .provider_for_model(&diagnostic_model)
            .unwrap_or(config.provider.as_str());
        on_turn_model(provider, &diagnostic_model);
        Ok(())
    }
}

enum WarmSessionCheck {
    Reusable,
    HttpBridgeRequired,
    Closed,
    Closing {
        reason: Box<CloseReason>,
        keep_session_for_close: bool,
    },
}

fn transport_error_is_retryable(error: &UserClientError) -> bool {
    if let Some(remote) = error.remote_error() {
        return matches!(
            RelayErrorDisposition::classify(remote.biz_code()),
            Some(RelayErrorDisposition::Retryable(_))
        );
    }
    if (400..500).contains(&error.http_code()) {
        return false;
    }
    let biz_code = error.biz_code();
    biz_code == UserClientApiStatus::RealtimeGrpcConnectFailed.biz_code()
        || biz_code == UserClientApiStatus::RealtimeRouteGrpcConnectFailed.biz_code()
        || biz_code == UserClientApiStatus::RealtimeInitialFramesTimedOut.biz_code()
        || biz_code == UserClientApiStatus::RealtimeInitialStreamDisconnected.biz_code()
        || biz_code == UserClientApiStatus::RealtimeStreamIdleTimedOut.biz_code()
        || biz_code == UserClientApiStatus::RealtimeHandshakeMissing.biz_code()
        || biz_code == UserClientApiStatus::CompletionGrpcConnectFailed.biz_code()
        || biz_code == UserClientApiStatus::CompletionInitialFramesTimedOut.biz_code()
        || biz_code == UserClientApiStatus::CompletionInitialStreamDisconnected.biz_code()
        || biz_code == UserClientApiStatus::CompletionRequestBodySendTimedOut.biz_code()
        || biz_code == UserClientApiStatus::CompletionStreamClosed.biz_code()
        || biz_code == UserClientApiStatus::CompletionRecoveryExpired.biz_code()
}

fn session_start_error_allows_http_bridge_fallback(error: &UserClientError) -> bool {
    if let Some(remote) = error.remote_error() {
        return matches!(
            RelayErrorDisposition::classify(remote.biz_code()),
            Some(RelayErrorDisposition::Retryable(_) | RelayErrorDisposition::HttpBridgeRequired)
        ) || matches!(
            remote.biz_code(),
            error_codes::REALTIME_INBOUND_OPERATION_UNSUPPORTED
                | error_codes::REALTIME_FRAME_PAYLOAD_TOO_LARGE
        );
    }
    transport_error_is_retryable(error)
}

fn flush_session_directory_mapper_to_sink(
    session: &mut ActiveRelaySession,
    turn: &ActiveNativeTurn,
    err_req_id: &str,
    sink: &mut dyn DownstreamSink,
) {
    if !matches!(turn.output_gate, OutputGate::Committed) || sink.is_disconnected() {
        return;
    }
    match session.flush_directory_mapper() {
        Ok(messages) => {
            for raw_msg in messages {
                let outgoing = annotate_error_json(&raw_msg, err_req_id).unwrap_or(raw_msg);
                if sink.write_text(&outgoing).is_err() {
                    break;
                }
            }
        }
        Err(error) => {
            tracing::warn!(
                request_id = %err_req_id,
                error = %error,
                "failed to flush realtime directory response mapper before close"
            );
        }
    }
}

fn poll_downstream_for_http_bridge(
    source: &mut dyn DownstreamSource,
    sink: &mut dyn DownstreamSink,
    turn_queue: &mut VecDeque<QueuedTurn>,
    handshake: &HandshakeContext,
) -> UserClientResult<()> {
    if sink.is_disconnected() {
        return Err(
            UserClientError::new(
                UserClientApiStatus::SseResponseWriteFailed,
                "Agent WebSocket connection already closed",
            )
            .with_response_write_failure(101, true),
        );
    }
    loop {
        let inbound = match source.try_next() {
            Ok(DownstreamPoll::Empty) => return Ok(()),
            Ok(DownstreamPoll::Disconnected) => InboundWsFrame::ClientDisconnected,
            Ok(DownstreamPoll::Frame(DownstreamRawFrame::Close)) => InboundWsFrame::ClientClose,
            Ok(DownstreamPoll::Frame(DownstreamRawFrame::Pong)) => InboundWsFrame::Pong,
            Ok(DownstreamPoll::Frame(DownstreamRawFrame::Binary)) => {
                InboundWsFrame::BinaryUnsupported
            }
            Ok(DownstreamPoll::Frame(DownstreamRawFrame::Text(raw))) => {
                parse_inbound_ws_text(raw, handshake)?
            }
            Err(error) if error.is_downstream_disconnect() => InboundWsFrame::ClientDisconnected,
            Err(error) => return Err(error),
        };
        match inbound {
            InboundWsFrame::Turn(parsed) => {
                sink.accept_turn();
                turn_queue.push_back(QueuedTurn::Create(Box::new(parsed)));
            }
            InboundWsFrame::PrewarmLocal => {
                sink.accept_turn();
                turn_queue.push_back(QueuedTurn::PrewarmLocal);
            }
            InboundWsFrame::Pong | InboundWsFrame::Interrupt { .. } => {}
            InboundWsFrame::ClientClose | InboundWsFrame::ClientDisconnected => {
                sink.mark_disconnected();
                return Err(
                    UserClientError::new(
                        UserClientApiStatus::SseResponseWriteFailed,
                        "Agent WebSocket connection closed",
                    )
                    .with_response_write_failure(101, true),
                );
            }
            InboundWsFrame::BinaryUnsupported => return Err(binary_unsupported_error()),
        }
    }
}

fn is_guardian_warmup(context: &SessionContext) -> bool {
    context
        .agent_context
        .codex_thread
        .as_ref()
        .is_some_and(|thread| thread.guardian && thread.warmup)
}

fn binary_unsupported_error() -> UserClientError {
    UserClientError::new(
        UserClientApiStatus::WebSocketBinaryMessageUnsupported,
        "binary websocket messages are not supported",
    )
}

fn downstream_write_close_reason(error: UserClientError) -> CloseReason {
    if error.is_downstream_disconnect() {
        CloseReason::DownstreamWriteFailed(None)
    } else {
        CloseReason::DownstreamWriteFailed(Some(error))
    }
}

fn finalize_active_turn_fail(
    session: &mut ActiveRelaySession,
    turn: &mut ActiveNativeTurn,
    error: &UserClientError,
) {
    if matches!(
        turn.evidence,
        TurnEvidenceState::SubmittedUnreached | TurnEvidenceState::WorkerReached
    ) && let Some(turn_id) = turn.turn_request_id.as_deref()
    {
        session.fail_turn(turn_id, error);
    }
    turn.evidence = TurnEvidenceState::Finalized;
}

fn finalize_superseded_evidence(
    evidence_scope: Option<&EvidenceScope>,
    turn: &mut ActiveNativeTurn,
    superseded_error: Option<&UserClientError>,
) {
    let Some(scope) = evidence_scope else {
        turn.evidence = TurnEvidenceState::Finalized;
        return;
    };
    let Some(turn_id) = turn.turn_request_id.as_deref().filter(|id| !id.is_empty()) else {
        turn.evidence = TurnEvidenceState::Finalized;
        return;
    };
    match turn.evidence {
        TurnEvidenceState::SubmittedUnreached => {
            scope.discard_unsent(turn_id);
        }
        TurnEvidenceState::WorkerReached => {
            if let Some(error) = superseded_error {
                scope.fail_preparation(turn_id, error);
            } else {
                scope.cancel_local(
                    turn_id,
                    Some("Superseded by WebSocket retry or HTTP bridge fallback"),
                );
            }
        }
        TurnEvidenceState::NotStarted | TurnEvidenceState::Finalized => {}
    }
    turn.evidence = TurnEvidenceState::Finalized;
}

fn finalize_failed_evidence(
    evidence_scope: Option<&EvidenceScope>,
    turn: &mut ActiveNativeTurn,
    error: &UserClientError,
) {
    let Some(scope) = evidence_scope else {
        turn.evidence = TurnEvidenceState::Finalized;
        return;
    };
    let Some(turn_id) = turn.turn_request_id.as_deref().filter(|id| !id.is_empty()) else {
        turn.evidence = TurnEvidenceState::Finalized;
        return;
    };
    if matches!(
        turn.evidence,
        TurnEvidenceState::SubmittedUnreached | TurnEvidenceState::WorkerReached
    ) {
        scope.fail_preparation(turn_id, error);
    }
    turn.evidence = TurnEvidenceState::Finalized;
}

fn failure_to_superseded_error(
    failure: &PreOutputFailure,
    request_id: &str,
) -> UserClientError {
    match failure {
        PreOutputFailure::SessionStartFailed(error)
        | PreOutputFailure::TransportError(error) => error.clone(),
        PreOutputFailure::SendRejectedRemoteEnded { reason }
        | PreOutputFailure::RetryableClose { reason } => UserClientError::new(
            UserClientApiStatus::ResponsesWebSocketTransportFailed,
            reason,
        )
        .with_request_id(request_id),
        PreOutputFailure::UpstreamError {
            relay_identity: Some(identity),
            ..
        } => UserClientError::from_relay_error(Some(identity.clone()), identity.message())
            .with_request_id(request_id),
        PreOutputFailure::UpstreamError {
            classified: error,
            relay_identity: None,
        } => UserClientError::new(
            UserClientApiStatus::ResponsesWebSocketTransportFailed,
            &error.raw_message,
        )
        .with_request_id(request_id),
        PreOutputFailure::EmptyCompleted => UserClientError::new(
            UserClientApiStatus::ResponsesWebSocketTransportFailed,
            EMPTY_COMPLETED_MESSAGE,
        )
        .with_request_id(request_id),
        PreOutputFailure::CleanEof => UserClientError::new(
            UserClientApiStatus::ResponsesWebSocketTransportFailed,
            "upstream websocket closed before response",
        )
        .with_request_id(request_id),
        PreOutputFailure::HttpBridgeRequired { identity }
        | PreOutputFailure::RecoverableRelayError { identity } => {
            UserClientError::from_relay_error(Some(identity.clone()), identity.message())
                .with_request_id(request_id)
        }
    }
}
