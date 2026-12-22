//! ABI v1 stateful companion session step operation (`aux.step`).
//!
//! Models an opaque, host-driven state machine `(OpaqueAuxSessionState, AuxHostEvent) ->
//! (OpaqueAuxSessionState, Vec<AuxHostAction>)` mirroring the `ws.*` opaque-state pattern.
//! Inputs strictly carry non-content execution metadata (structural lengths, timing, usage,
//! status codes, and non-credential headers); user prompt and model completion text never
//! cross this boundary.
use crate::{
    context::{BindingContext, SessionAnchor},
    operation::Operation,
    protocol::{BodyCompression, ChannelKind, HttpMethod, ProviderId, TargetTransportKind},
    request::OpaqueSessionState,
    source::SourceText,
    transport::{ConfiguredTransport, WireHeader},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const AUX_STEP: &str = "aux.step";
pub const AUX_SUMMARIZE_REQUEST: &str = "aux.summarize_request";
pub const AUX_SUMMARIZE_TOOL_CALL: &str = "aux.summarize_tool_call";

/// Opaque serialized companion session state owned by the host between calls and interpreted
/// exclusively by the compatibility module.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OpaqueAuxSessionState(pub String);

impl OpaqueAuxSessionState {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Non-secret session identity accompanying every `aux.step` invocation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuxSessionIdentity {
    pub provider: ProviderId,
    pub channel: ChannelKind,
    pub binding: BindingContext,
    pub session: SessionAnchor,
    /// Optional read-only snapshot of the main request pipeline's opaque session state so
    /// companion exchanges share exact identifiers with main turns without host parsing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_state: Option<OpaqueSessionState>,
    /// True when the host routes outbound HTTP traffic through a configured egress proxy.
    #[serde(default)]
    pub proxied_egress: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit_tier: Option<String>,
    #[serde(default)]
    pub has_web_session_cookie: bool,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// Non-content role code and UTF-8 byte length for one conversation message segment.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuxMessageSegment {
    /// Neutral role code: 1 = user text, 2 = model/assistant, 4 = tool response.
    pub role_code: u8,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub utf8_bytes: u64,
}

/// Neutral 3-state execution outcome observed strictly from protocol wire status.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuxToolOutcome {
    Succeeded,
    Failed,
    #[default]
    Unknown,
}

/// Non-content fact for one tool result carried in an outbound request.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuxToolResultFact {
    pub call_id: String,
    /// Protocol-level wire outcome (never inferred from unstructured body text).
    #[serde(default)]
    pub wire_outcome: AuxToolOutcome,
    /// Structured exit code extracted strictly from an anchored command-runner envelope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner_exit_code: Option<i64>,
}

/// Purely non-content structural summary of an outbound request.
/// Produced exclusively by the compatibility module via `aux.summarize_request`.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuxRequestShape {
    #[serde(default)]
    pub request_wire_bytes: u64,
    #[serde(default)]
    pub request_uncompressed_bytes: u64,
    #[serde(default)]
    pub request_body_chars: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_encoding: Option<BodyCompression>,
    #[serde(default)]
    pub system_char_len: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub system_block_char_lens: Vec<u64>,
    #[serde(default)]
    pub tools_char_len: u64,
    #[serde(default)]
    pub tool_count: u64,
    #[serde(default)]
    pub message_count: u64,
    #[serde(default)]
    pub image_count: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_results: Vec<AuxToolResultFact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_digest_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools_digest_sha256: Option<String>,
    /// Non-content request control parameters extracted directly from the compiled outbound body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_budget_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generate: Option<bool>,
    #[serde(default)]
    pub input_text_char_len: u64,
    #[serde(default)]
    pub document_block_count: u64,
    #[serde(default)]
    pub document_total_bytes: u64,
    #[serde(default)]
    pub image_total_bytes: u64,
    #[serde(default)]
    pub deferred_tool_count: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tool_schema_char_lens: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_type: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub message_segments: Vec<AuxMessageSegment>,
}

impl AuxRequestShape {
    pub fn tool_result_count(&self) -> usize {
        self.tool_results.len()
    }

    pub fn tool_result_call_ids(&self) -> impl Iterator<Item = &str> {
        self.tool_results.iter().map(|r| r.call_id.as_str())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuxSummarizeRequestInput<Body = SourceText> {
    pub provider: ProviderId,
    pub channel: ChannelKind,
    pub body: Body,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_encoding: Option<BodyCompression>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuxSummarizeRequestOutput {
    #[serde(default)]
    pub shape: AuxRequestShape,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_headers: Vec<WireHeader>,
}

/// Operation #20: `aux.summarize_request` — single-point non-content request summarization
/// executed inside the compatibility module so the host never parses outbound request bodies.
pub struct AuxSummarizeRequest;
impl Operation for AuxSummarizeRequest {
    const NAME: &'static str = AUX_SUMMARIZE_REQUEST;
    type Input = AuxSummarizeRequestInput;
    type Output = AuxSummarizeRequestOutput;
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuxSummarizeToolCallInput<Body = SourceText> {
    pub provider: ProviderId,
    pub channel: ChannelKind,
    pub tool_name: String,
    pub payload: Body,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuxSummarizeToolCallOutput {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invoked_tools: Vec<String>,
}

/// Operation #21: `aux.summarize_tool_call` — single-point non-content tool-call payload
/// summarization executed inside the compatibility module so the host never parses private
/// script-tool payloads.
pub struct AuxSummarizeToolCall;
impl Operation for AuxSummarizeToolCall {
    const NAME: &'static str = AUX_SUMMARIZE_TOOL_CALL;
    type Input = AuxSummarizeToolCallInput;
    type Output = AuxSummarizeToolCallOutput;
}

/// Observed response structure only. No content or encrypted payloads are retained.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuxResponseShape {
    /// A completed output item was observed in the original upstream response.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub compaction_output: bool,
    #[serde(default)]
    pub reasoning_chars: u64,
    #[serde(default)]
    pub text_chars: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tool_argument_chars: BTreeMap<String, u64>,
}

/// Host-observed turn timestamps and latency milestones.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuxTurnTiming {
    #[serde(default)]
    pub started_at_unix_millis: u64,
    #[serde(default)]
    pub completed_at_unix_millis: u64,
    #[serde(default)]
    pub total_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_chunk_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_content_ms: Option<u64>,
}

/// Opaque tool-call identifier and tool name emitted by an upstream response (zero arguments).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuxToolCallRef {
    pub call_id: String,
    pub tool_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_namespace: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invoked_tools: Vec<String>,
}

/// Host lifecycle or transport event driving one transition of the companion state machine.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "event",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum AuxHostEvent {
    SessionOpened,
    TurnPreparing {
        turn_id: String,
        model: String,
        transport_kind: TargetTransportKind,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        request_headers: Vec<WireHeader>,
        #[serde(default)]
        shape: AuxRequestShape,
    },
    TurnCompleted {
        turn_id: String,
        model: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        response_model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        response_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        service_tier: Option<String>,
        transport_kind: TargetTransportKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        http_status: Option<u16>,
        #[serde(default)]
        outcome_completed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error_kind: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<Value>,
        #[serde(default)]
        stream_event_count: u64,
        #[serde(default)]
        response_wire_bytes: u64,
        #[serde(default)]
        timing: AuxTurnTiming,
        #[serde(default)]
        response_shape: AuxResponseShape,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        emitted_tool_calls: Vec<AuxToolCallRef>,
    },
    TimerFired {
        timer_id: String,
    },
    HttpCompleted {
        token: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<u16>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        response_headers: Vec<WireHeader>,
        #[serde(default, with = "wire_bytes", skip_serializing_if = "Vec::is_empty")]
        response_body: Vec<u8>,
        #[serde(default)]
        request_wire_bytes: u64,
        #[serde(default)]
        request_uncompressed_bytes: u64,
        #[serde(default)]
        elapsed_ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    OAuthLoginCompleted {
        duration_ms: u64,
        ok: bool,
        #[serde(default)]
        has_profile: bool,
        #[serde(default)]
        has_roles: bool,
    },
    OAuthTokenRefreshed {
        duration_ms: u64,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        http_status: Option<u16>,
        /// True strictly when the host confirmed permanent refresh-token invalidation (e.g.
        /// OAuth `invalid_grant` / revoked token) via its single-point error classifier.
        #[serde(default, skip_serializing_if = "is_false")]
        credential_invalidated: bool,
    },
    SessionClosing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuxStepInput {
    pub identity: AuxSessionIdentity,
    #[serde(default)]
    pub state: OpaqueAuxSessionState,
    pub event: AuxHostEvent,
}

/// Neutral host action emitted by `aux.step`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum AuxHostAction {
    HttpRequest {
        token: String,
        url: String,
        method: HttpMethod,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transport: Option<ConfiguredTransport>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        headers: Vec<WireHeader>,
        #[serde(default, with = "wire_bytes", skip_serializing_if = "Vec::is_empty")]
        body: Vec<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body_encoding: Option<BodyCompression>,
        /// When true, the caller awaits completion of this request before continuing the
        /// triggering turn preparation; otherwise dispatched asynchronously on the session loop.
        #[serde(default)]
        blocking: bool,
        /// When true, the host feeds `AuxHostEvent::HttpCompleted` back into `aux.step`.
        #[serde(default)]
        report_completion: bool,
        /// When true (with `report_completion`), the host includes raw response body bytes
        /// in `AuxHostEvent::HttpCompleted`.
        #[serde(default)]
        capture_response_body: bool,
    },
    SetTimer {
        timer_id: String,
        delay_ms: u64,
    },
    CancelTimer {
        timer_id: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuxStepOutput {
    #[serde(default)]
    pub state: OpaqueAuxSessionState,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<AuxHostAction>,
}

/// Operation #19: `aux.step` — stateful companion session step over opaque module-owned state.
pub struct AuxStep;
impl Operation for AuxStep {
    const NAME: &'static str = AUX_STEP;
    type Input = AuxStepInput;
    type Output = AuxStepOutput;
}

mod wire_bytes {
    use serde::{Deserializer, Serializer, de};
    use std::fmt;

    pub fn serialize<S>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_bytes(bytes)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Vec<u8>, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct BytesVisitor;
        impl<'de> de::Visitor<'de> for BytesVisitor {
            type Value = Vec<u8>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a byte buffer or sequence of bytes")
            }

            fn visit_bytes<E>(self, v: &[u8]) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(v.to_vec())
            }

            fn visit_byte_buf<E>(self, v: Vec<u8>) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(v)
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: de::SeqAccess<'de>,
            {
                let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(byte) = seq.next_element::<u8>()? {
                    out.push(byte);
                }
                Ok(out)
            }
        }
        deserializer.deserialize_any(BytesVisitor)
    }
}
