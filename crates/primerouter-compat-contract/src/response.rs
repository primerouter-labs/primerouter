//! ABI v1 Star response & SSE stream translation operations
//! (`response.translate`, `stream.open`, `stream.push`, `stream.finish`, `stream.render_error`).
use crate::{
    context::CredentialLedger,
    error::CanonicalUpstreamError,
    operation::Operation,
    protocol::WireProtocol,
    request::OpaqueResponsePlan,
    source::SourceText,
    transport::WireHeader,
};
use serde::{Deserialize, Serialize};

pub const RESPONSE_TRANSLATE: &str = "response.translate";
pub const STREAM_OPEN: &str = "stream.open";
pub const STREAM_PUSH: &str = "stream.push";
pub const STREAM_FINISH: &str = "stream.finish";
pub const STREAM_RENDER_ERROR: &str = "stream.render_error";

/// Opaque Star response stream decoder+encoder state carried by the host between chunks.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OpaqueStreamState(pub String);

impl OpaqueStreamState {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BufferedProjection {
    #[default]
    RawJson,
    ChatText,
    CompletionsText,
    ResponsesText,
    ClaudeText,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResponseTranslateInput<Body = SourceText> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_plan: Option<OpaqueResponsePlan>,
    pub upstream_protocol: WireProtocol,
    pub downstream_protocol: WireProtocol,
    #[serde(default)]
    pub content_is_sse: bool,
    pub body: Body,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub response_headers: Vec<WireHeader>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffered_projection: Option<BufferedProjection>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResponseTranslateOutput<Body = SourceText> {
    pub body: Body,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    pub modified: bool,
    #[serde(default, skip_serializing_if = "CredentialLedger::is_empty")]
    pub extracted_credentials: CredentialLedger,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_error: Option<CanonicalUpstreamError>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forward_headers: Vec<WireHeader>,
}

/// Operation #7: `response.translate` — single-pass non-stream & forced-SSE response translator.
pub struct ResponseTranslate;
impl Operation for ResponseTranslate {
    const NAME: &'static str = RESPONSE_TRANSLATE;
    type Input = ResponseTranslateInput;
    type Output = ResponseTranslateOutput;
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StreamOpenInput {
    pub response_plan: OpaqueResponsePlan,
    pub content_is_sse: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "mode",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum StreamOpenOutput {
    Passthrough,
    Active { state: OpaqueStreamState },
}

/// Operation #8: `stream.open` — initializes Star stream pipeline or short-circuits to passthrough.
pub struct StreamOpen;
impl Operation for StreamOpen {
    const NAME: &'static str = STREAM_OPEN;
    type Input = StreamOpenInput;
    type Output = StreamOpenOutput;
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StreamPushInput {
    pub state: OpaqueStreamState,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StreamPushOutput {
    pub state: OpaqueStreamState,
    pub chunks: Vec<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_failure: Option<CanonicalUpstreamError>,
}

/// Operation #9: `stream.push` — feeds upstream stream chunk through Star decoder -> encoder FSM.
pub struct StreamPush;
impl Operation for StreamPush {
    const NAME: &'static str = STREAM_PUSH;
    type Input = StreamPushInput;
    type Output = StreamPushOutput;
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StreamFinishInput {
    pub state: OpaqueStreamState,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StreamFinishOutput {
    pub chunks: Vec<Vec<u8>>,
    #[serde(default, skip_serializing_if = "CredentialLedger::is_empty")]
    pub extracted_credentials: CredentialLedger,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_error: Option<CanonicalUpstreamError>,
}

/// Operation #10: `stream.finish` — flushes EOF frame, returns extracted continuation credentials & terminal error.
pub struct StreamFinish;
impl Operation for StreamFinish {
    const NAME: &'static str = STREAM_FINISH;
    type Input = StreamFinishInput;
    type Output = StreamFinishOutput;
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenderStreamErrorInput {
    pub protocol: WireProtocol,
    pub canonical_error_code: String,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenderStreamErrorOutput {
    pub bytes: Vec<u8>,
}

/// Operation #11: `stream.render_error` — formats platform post-output SSE error frame for all 4 protocols.
pub struct RenderStreamError;
impl Operation for RenderStreamError {
    const NAME: &'static str = STREAM_RENDER_ERROR;
    type Input = RenderStreamErrorInput;
    type Output = RenderStreamErrorOutput;
}
