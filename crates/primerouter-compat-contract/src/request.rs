//! ABI v1 request compilation, retry recovery, and token estimation operations
//! (`request.compile`, `request.recover_retry`, `request.estimate_tokens`).
use crate::{
    agent::{AgentRequestContext, DirectoryMappingDescriptor},
    context::{BindingContext, CredentialLedger, InitialContentFacts, PlanContext, SessionAnchor},
    history::CompletionHistory,
    operation::Operation,
    protocol::{
        BodyCompression, ChannelKind, HttpMethod, ProviderId, ReasoningEffort, ServingMode,
        TargetTransportKind, ThinkingMode, WireProtocol,
    },
    source::SourceText,
    transport::{ConfiguredTransport, WireHeader},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const COMPILE_REQUEST: &str = "request.compile";
pub const RECOVER_RETRY: &str = "request.recover_retry";
pub const ESTIMATE_TOKENS: &str = "request.estimate_tokens";

/// Opaque session continuity state returned by `request.compile` and threaded across turns
/// (compact base64 MessagePack; contains zero raw request bodies).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OpaqueSessionState(pub String);

impl OpaqueSessionState {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Opaque response/stream translation plan emitted by Stage 2 inside `request.compile`
/// (holds reverse `ToolAliasTable`, citation/safeguard flags, protocol routing metadata).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OpaqueResponsePlan(pub String);

impl OpaqueResponsePlan {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InboundWireRequest<Body = SourceText> {
    pub protocol: WireProtocol,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<WireHeader>,
    pub body: Body,
    #[serde(default)]
    pub history: CompletionHistory,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ReasoningOverride {
    BoundDisabled,
    BoundThinking { thinking: ThinkingMode },
    BoundEffort { effort: ReasoningEffort },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StructuredOutputRequirement {
    pub name: String,
    pub schema: Value,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerCompletionPolicy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forced_tool_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_format: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured_output: Option<StructuredOutputRequirement>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TargetSpec {
    pub serving_mode: ServingMode,
    pub provider: ProviderId,
    pub channel: ChannelKind,
    pub protocol: WireProtocol,
    #[serde(default)]
    pub transport_kind: TargetTransportKind,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_override: Option<ReasoningOverride>,
    pub url: String,
    #[serde(default)]
    pub stream: bool,
    #[serde(default)]
    pub stream_include_usage: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_policy: Option<ServerCompletionPolicy>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompileRequestInput<Body = SourceText> {
    pub source: InboundWireRequest<Body>,
    pub target: TargetSpec,
    #[serde(default)]
    pub binding: BindingContext,
    pub session: SessionAnchor,
    #[serde(default)]
    pub credentials: CredentialLedger,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_context: Option<AgentRequestContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory_mapping: Option<DirectoryMappingDescriptor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_state: Option<OpaqueSessionState>,
}

/// Final sealed outbound HTTP or WebSocket request bytes ready for wire transmission.
/// Host applies only `body_encoding` compression and `ConfiguredTransport.runtime_headers` secrets.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SealedWireRequest<Body = SourceText> {
    pub method: HttpMethod,
    pub url: String,
    pub headers: Vec<WireHeader>,
    pub body: Body,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_encoding: Option<BodyCompression>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompileDiagnostics {
    #[serde(default)]
    pub plan_context: PlanContext,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_profile_id: Option<String>,
    #[serde(default)]
    pub passthrough_response_eligible: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompiledRequestOutput<Body = SourceText> {
    pub outbound: SealedWireRequest<Body>,
    pub transport: ConfiguredTransport,
    pub response_plan: OpaqueResponsePlan,
    pub session_state: OpaqueSessionState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_content_facts: Option<InitialContentFacts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_mapping: Option<DirectoryMappingDescriptor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_context: Option<AgentRequestContext>,
    #[serde(default)]
    pub diagnostics: CompileDiagnostics,
}

/// Operation #4: `request.compile` — single-pass 5-stage typestate request compiler.
pub struct CompileRequest;
impl Operation for CompileRequest {
    const NAME: &'static str = COMPILE_REQUEST;
    type Input = CompileRequestInput;
    type Output = CompiledRequestOutput;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetryRecoveryTrigger {
    ClaudeThinkingSignatureInvalid,
    ClaudeToolSignatureInvalid,
    ResponsesPreviousNotFound,
    ResponsesInvalidEncryptedContent,
    HttpErrorStatus,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecoverRetryInput<Body = SourceText> {
    pub channel: ChannelKind,
    pub protocol: WireProtocol,
    #[serde(default)]
    pub transport: TargetTransportKind,
    pub body: Body,
    #[serde(default)]
    pub binding: BindingContext,
    pub trigger: RetryRecoveryTrigger,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_body: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    deny_unknown_fields,
    bound(deserialize = "Body: Deserialize<'de>")
)]
pub struct RecoverRetryOutput<Body = SourceText> {
    pub recovered: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
}

/// Operation #5: `request.recover_retry` — unified Claude thinking/tool signature & Responses continuation retry recovery.
pub struct RecoverRetry;
impl Operation for RecoverRetry {
    const NAME: &'static str = RECOVER_RETRY;
    type Input = RecoverRetryInput;
    type Output = RecoverRetryOutput;
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TokenEstimationInput<Body = SourceText> {
    pub protocol: WireProtocol,
    pub body: Body,
    #[serde(default)]
    pub history: CompletionHistory,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_policy: Option<ServerCompletionPolicy>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InputTokenPart {
    pub text: String,
    pub additional_tokens: u64,
    pub minimum_tokens: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InputTokenProjection {
    pub parts: Vec<InputTokenPart>,
}

/// Operation #6: `request.estimate_tokens` — projects wire payload into neutral host-tokenized parts.
pub struct EstimateTokens;
impl Operation for EstimateTokens {
    const NAME: &'static str = ESTIMATE_TOKENS;
    type Input = TokenEstimationInput;
    type Output = InputTokenProjection;
}
