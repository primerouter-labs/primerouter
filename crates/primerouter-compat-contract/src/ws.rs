//! ABI v1 Responses WebSocket lifecycle and wire-frame operations
//! (`ws.plan_session`, `ws.handshake`, `ws.turn`, `ws.frame`).
use crate::{
    context::{BindingContext, SessionAnchor},
    operation::Operation,
    protocol::ReasoningEffort,
    request::SealedWireRequest,
    source::SourceText,
    transport::WireHeader,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const WS_PLAN_SESSION: &str = "ws.plan_session";
pub const WS_HANDSHAKE: &str = "ws.handshake";
pub const WS_TURN: &str = "ws.turn";
pub const WS_FRAME: &str = "ws.frame";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ResponsesRoute {
    OpenAiPlatform,
    ChatGptCodexBackend,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponsesWsPhase {
    Startup,
    Idle,
    Active,
    Retry,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponsesWsAction {
    Skip,
    Send,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponsesWsStatus {
    Pending,
    Ready,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BindingKind {
    Response,
    Session,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreferredBinding {
    pub kind: BindingKind,
    pub key: String,
    pub force: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OpaqueWsHandshakeState(pub String);

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OpaqueWsContinuationState(pub String);

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OpaqueWsProgressState(pub String);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WsConnectionFlags {
    pub websocket_enabled: bool,
    pub http_fallback: bool,
    pub shutting_down: bool,
}

/// Actual host socket observations, never inferred from provider-private metadata.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WsConnectionSnapshot {
    pub connection_id: String,
    /// Nonsecret credential incarnation. Never contains the actual credential.
    pub credential_generation: String,
    /// Pinned effective configuration identity, independent of revision ordering.
    pub configuration_id: String,
    #[serde(default)]
    pub has_previous_request: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handshake_state: Option<OpaqueWsHandshakeState>,
    pub open: bool,
    pub flags: WsConnectionFlags,
    #[serde(default)]
    pub preparation_in_flight: bool,
    pub phase: ResponsesWsPhase,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    deny_unknown_fields,
    bound(deserialize = "History: Deserialize<'de>")
)]
pub struct WsTurnState<History = SourceText> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<OpaqueWsContinuationState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<OpaqueWsProgressState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<History>,
}

impl<History> Default for WsTurnState<History> {
    fn default() -> Self {
        Self {
            continuation: None,
            progress: None,
            history: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WsHistoryUpdate<Body = SourceText> {
    Retain,
    Clear,
    InputRequest,
    Replace { body: Body },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WsRequestUpdate<Body = SourceText> {
    Input,
    Replace { request: SealedWireRequest<Body> },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WsFeedbackKind {
    Message { body_text: String },
    TransportFailure,
    Cancelled,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WsPlanSessionInput<Body = SourceText> {
    pub route: ResponsesRoute,
    #[serde(default)]
    pub binding: BindingContext,
    pub body: Body,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forwarded_headers: Vec<WireHeader>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<WireHeader>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// Neutral routing instructions; live pool/account/credential decisions remain in host.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResponsesSessionPlan {
    pub remove_headers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub association_key: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preferred_bindings: Vec<PreferredBinding>,
    pub isolate_unbound_chain: bool,
    pub reuse_partition: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<WireHeader>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WsSessionPlanOutput {
    pub websocket_supported: bool,
    pub plan: ResponsesSessionPlan,
}

/// Operation #12: `ws.plan_session` — plans Responses WS pool affinity and verifies WS support.
pub struct WsPlanSession;
impl Operation for WsPlanSession {
    const NAME: &'static str = WS_PLAN_SESSION;
    type Input = WsPlanSessionInput;
    type Output = WsSessionPlanOutput;
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    deny_unknown_fields,
    bound(deserialize = "Body: Deserialize<'de>")
)]
pub struct WsHandshakeInput<Body = SourceText> {
    pub route: ResponsesRoute,
    #[serde(default)]
    pub binding: BindingContext,
    pub session: SessionAnchor,
    pub target_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
    pub phase: ResponsesWsPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<SealedWireRequest<Body>>,
    pub flags: WsConnectionFlags,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WsHandshakeOutput {
    pub headers: Vec<WireHeader>,
    pub handshake_state: OpaqueWsHandshakeState,
}

/// Operation #13: `ws.handshake` — renders noncredential WS handshake headers and pins handshake state.
pub struct WsHandshake;
impl Operation for WsHandshake {
    const NAME: &'static str = WS_HANDSHAKE;
    type Input = WsHandshakeInput;
    type Output = WsHandshakeOutput;
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields,
    bound(deserialize = "Body: Deserialize<'de>")
)]
pub enum WsTurnAction<Body = SourceText> {
    Prepare {
        session: SessionAnchor,
        request: SealedWireRequest<Body>,
        #[serde(default)]
        state: WsTurnState<Body>,
    },
    Feedback {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progress: Option<OpaqueWsProgressState>,
        feedback: WsFeedbackKind,
    },
    Finalize {
        request: SealedWireRequest<Body>,
        #[serde(default)]
        state: WsTurnState<Body>,
        #[serde(default = "default_true")]
        retain_history: bool,
        #[serde(default)]
        allow_input_reuse: bool,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WsTurnInput<Body = SourceText> {
    pub route: ResponsesRoute,
    #[serde(default)]
    pub binding: BindingContext,
    pub connection: WsConnectionSnapshot,
    pub action: WsTurnAction<Body>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields,
    bound(deserialize = "Body: Deserialize<'de>")
)]
pub enum WsTurnOutput<Body = SourceText> {
    Prepare {
        ws_action: ResponsesWsAction,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<SealedWireRequest<Body>>,
        state: WsTurnState<Body>,
        reason: String,
        history_update: WsHistoryUpdate<Body>,
    },
    Feedback {
        status: ResponsesWsStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progress: Option<OpaqueWsProgressState>,
    },
    Finalize {
        request_update: WsRequestUpdate<Body>,
        state: WsTurnState<Body>,
        continued: bool,
        history_update: WsHistoryUpdate<Body>,
    },
}

/// Operation #14: `ws.turn` — connection-pinned Responses WS Prepare / Feedback / Finalize lifecycle.
pub struct WsTurn;
impl Operation for WsTurn {
    const NAME: &'static str = WS_TURN;
    type Input = WsTurnInput;
    type Output = WsTurnOutput;
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RealtimeReplayState {
    #[serde(default)]
    pub full_input: Vec<Value>,
    #[serde(default)]
    pub input_exists: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RealtimePreviousTurnState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub non_input_comparable: Option<Value>,
    #[serde(default)]
    pub replay: RealtimeReplayState,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "op",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields,
    bound(deserialize = "Body: Deserialize<'de>")
)]
pub enum WsFrameInput<Body = SourceText> {
    CreatePayload {
        body: Body,
        #[serde(default)]
        force_stream: bool,
    },
    ToHttpBody {
        message: Body,
    },
    FromHttpEvent {
        event: Value,
    },
    InspectRequest {
        message: Body,
    },
    InspectEvent {
        event: Value,
    },
    AggregateResponse {
        events: Vec<String>,
        stream_requested: bool,
    },
    CollectReplay {
        message: Body,
        replay_context: Vec<Value>,
    },
    CompleteTurn {
        client_message: Body,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        response_id: Option<String>,
        previous_replay: RealtimeReplayState,
        replay_context: Vec<Value>,
    },
    RecoverPreflight {
        message: Body,
        last_turn: RealtimePreviousTurnState,
    },
    RetryMessage {
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_message: Option<Body>,
        last_turn: RealtimePreviousTurnState,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "op",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields,
    bound(deserialize = "Body: Deserialize<'de>")
)]
pub enum WsFrameOutput<Body = SourceText> {
    Body {
        body: Body,
    },
    OptionalBody {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<Body>,
    },
    Event {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        event: Option<Value>,
    },
    RequestInfo {
        strict_affinity: bool,
        #[serde(default)]
        has_previous_response_id: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        previous_response_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        generate: Option<bool>,
    },
    EventInfo {
        event_type: String,
        terminal: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        response_id: Option<String>,
    },
    AggregatedResponse {
        body: String,
        content_type: String,
    },
    ReplayContext {
        items: Vec<Value>,
    },
    PreviousTurn {
        state: RealtimePreviousTurnState,
    },
}

/// Operation #15: `ws.frame` — consolidated live Worker WS frame inspection, conversion, and aggregation.
pub struct WsFrame;
impl Operation for WsFrame {
    const NAME: &'static str = WS_FRAME;
    type Input = WsFrameInput;
    type Output = WsFrameOutput;
}

const fn default_true() -> bool {
    true
}
