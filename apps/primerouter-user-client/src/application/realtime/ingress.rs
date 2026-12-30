use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::provider_api::{ClientRequestKind, InboundOperation};
use crate::domain::provider_error::{upstream_error_codes, upstream_error_types};
use crate::domain::realtime::{ClassifiedUpstreamError, PrewarmMode, UpstreamErrorKind};
use primerouter_core::responses_websocket::{
    ResponsesClientFrameType, ResponsesItemKind, ResponsesServerEventKind, ResponsesTerminalEvent,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const RESPONSES_WS_HTTP_BRIDGE_THRESHOLD_BYTES: usize = 15 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub(crate) struct HandshakeContext {
    pub(crate) connection_request_id: String,
    pub(crate) query_model: Option<String>,
    /// Normalized lowercase subset: `session_id`, `conversation_id`,
    /// `x-codex-turn-metadata`, `user-agent`, `originator`, `thread-id`,
    /// `x-openai-subagent`, `x-codex-parent-thread-id`, `x-codex-guardian`.
    pub(crate) forwarded_headers: BTreeMap<String, String>,
    pub(crate) header_turn_metadata: Option<String>,
    pub(crate) initial_turn_state: Option<String>,
    pub(crate) local_loopback: bool,
}

impl HandshakeContext {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.forwarded_headers
            .get(name)
            .or_else(|| {
                self.forwarded_headers
                    .iter()
                    .find_map(|(header, value)| header.eq_ignore_ascii_case(name).then_some(value))
            })
            .map(String::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct InputShapeFlags {
    pub(crate) has_item_reference: bool,
    pub(crate) tool_call_context_ids: BTreeSet<String>,
    pub(crate) tool_output_call_ids: BTreeSet<String>,
    pub(crate) has_tool_output_missing_call_id: bool,
}

impl InputShapeFlags {
    pub(crate) fn scan_items(items: &[Value]) -> Self {
        let mut flags = Self::default();
        for item in items {
            scan_value_for_input_shape(item, &mut flags);
        }
        flags
    }

    pub(crate) fn scan_shared_items(items: &[std::sync::Arc<Value>]) -> Self {
        let mut flags = Self::default();
        for item in items {
            scan_value_for_input_shape(item.as_ref(), &mut flags);
        }
        flags
    }

    pub(crate) fn scan_value(value: Option<&Value>) -> Self {
        let mut flags = Self::default();
        if let Some(value) = value {
            scan_value_for_input_shape(value, &mut flags);
        }
        flags
    }

    pub(crate) fn has_tool_output(&self) -> bool {
        !self.tool_output_call_ids.is_empty() || self.has_tool_output_missing_call_id
    }

    pub(crate) fn has_unpaired_tool_output(&self) -> bool {
        self.has_tool_output_missing_call_id
            || self
                .tool_output_call_ids
                .iter()
                .any(|call_id| !self.tool_call_context_ids.contains(call_id))
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ParsedInputShape {
    pub(crate) items: Vec<Value>,
    pub(crate) input_present: bool,
    pub(crate) flags: InputShapeFlags,
}

impl ParsedInputShape {
    pub(crate) fn from_value(input: Option<&Value>) -> Self {
        let (items, input_present) = match input {
            Some(value) => normalize_input_value(value),
            None => (Vec::new(), false),
        };
        let flags = InputShapeFlags::scan_items(&items);
        Self {
            items,
            input_present,
            flags,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedCreateTurn {
    pub(crate) raw_bytes_len: usize,
    /// Already unwrapped from optional nested `"response"` wrapper, with `"type": "response.create"`,
    /// `"background"` removed, `"stream": true`, string `"input"` normalized to user message array,
    /// and handshake `x-codex-turn-metadata` injected (only if body did not already supply one).
    pub(crate) payload: Value,
    pub(crate) requested_model: Option<String>,
    pub(crate) previous_response_id: Option<String>,
    pub(crate) store_disabled: bool,
    pub(crate) prewarm_mode: PrewarmMode,
    pub(crate) prompt_cache_key: Option<String>,
    pub(crate) tools: Option<Vec<Value>>,
    pub(crate) requested_reasoning_effort: Option<String>,
    pub(crate) startup_sandbox_mode: Option<String>,
    pub(crate) input_shape: ParsedInputShape,
}

#[derive(Debug, Clone)]
pub(crate) enum InboundWsFrame {
    Turn(ParsedCreateTurn),
    PrewarmLocal,
    Interrupt { raw_json: String },
    Pong,
    ClientClose,
    ClientDisconnected,
    BinaryUnsupported,
}

#[derive(Debug, Clone)]
pub(crate) struct UpstreamWsEvent {
    pub(crate) raw_json: String,
    pub(crate) kind: ResponsesServerEventKind,
    /// Strictly extracted from `event.response.id` OR (`event.object == "response"` => `event.id`).
    /// NEVER extracts a generic top-level event `id`!
    pub(crate) response_id: Option<String>,
    /// Authoritative `event.response` object on `Terminal(_)` events.
    pub(crate) response_snapshot: Option<Value>,
    /// Authoritative item on `OutputItemDone` only (speculative `OutputItemAdded` is NOT staged!).
    pub(crate) done_item: Option<Value>,
    /// Text delta string on `OutputTextDelta`.
    pub(crate) text_delta: Option<String>,
    /// Classified error when `kind` is `Error` or `Terminal(Failed)`.
    pub(crate) upstream_error: Option<ClassifiedUpstreamError>,
    /// True iff `Terminal(Completed | Done)` with empty `output`, absent `usage` object, absent `error`.
    pub(crate) is_empty_completed: bool,
    /// True iff `response.error.message` or `error.message` is a string and warrants request-ID annotation.
    pub(crate) has_error_field: bool,
}

/// Parse a downstream WebSocket text payload exactly once at ingress.
pub(crate) fn parse_inbound_ws_text(
    raw_json: String,
    handshake: &HandshakeContext,
) -> UserClientResult<InboundWsFrame> {
    let raw_bytes_len = raw_json.len();
    if raw_json.trim().is_empty() {
        return Err(UserClientError::new(
            UserClientApiStatus::ResponsesWebSocketPayloadEmpty,
            "empty websocket request payload",
        ));
    }
    let value: Value = serde_json::from_str(&raw_json).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::ResponsesWebSocketRequestJsonInvalid,
            error.to_string(),
        )
        .with_source(error)
    })?;

    match ResponsesClientFrameType::from_wire(
        value.get("type").and_then(Value::as_str),
        value.is_object(),
    ) {
        Some(ResponsesClientFrameType::ResponseCreate) => {}
        Some(ResponsesClientFrameType::ResponseInterrupt) => {
            return Ok(InboundWsFrame::Interrupt { raw_json });
        }
        Some(ResponsesClientFrameType::ResponseAppend) => {
            return Err(UserClientError::new(
                UserClientApiStatus::ResponsesWebSocketAppendUnsupported,
                "response.append is not supported in ws v2; use response.create with previous_response_id",
            ));
        }
        Some(ResponsesClientFrameType::Unknown(event_type)) => {
            return Err(UserClientError::new(
                UserClientApiStatus::ResponsesWebSocketEventUnsupported,
                format!("unsupported websocket request type: {event_type}"),
            ));
        }
        None => {
            return Err(UserClientError::new(
                UserClientApiStatus::ResponsesWebSocketMessageTypeRequired,
                "websocket message type is required",
            ));
        }
    }

    let mut payload = value
        .get("response")
        .filter(|candidate| candidate.is_object())
        .cloned()
        .unwrap_or(value);

    let codex_metadata = parse_codex_turn_metadata(&payload, handshake.header_turn_metadata.as_deref());
    let generating = payload.get("generate").and_then(Value::as_bool) != Some(false);
    let is_prewarm = codex_metadata
        .as_ref()
        .and_then(|meta| meta.get("request_kind"))
        .and_then(Value::as_str)
        .and_then(ClientRequestKind::parse)
        == Some(ClientRequestKind::Prewarm);
    if !generating && is_prewarm {
        return Ok(InboundWsFrame::PrewarmLocal);
    }
    let prewarm_mode = if generating {
        PrewarmMode::Generate
    } else {
        PrewarmMode::NonGeneratingUpstream
    };
    let startup_sandbox_mode = codex_metadata
        .as_ref()
        .and_then(|meta| meta.get("sandbox_mode"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    {
        let object = payload.as_object_mut().ok_or_else(|| {
            UserClientError::new(
                UserClientApiStatus::ResponsesWebSocketPayloadObjectRequired,
                "response.create payload must be an object",
            )
        })?;
        object.insert(
            "type".to_string(),
            Value::String("response.create".to_string()),
        );
        object.remove("response");
        object.remove("background");
        object.insert("stream".to_string(), Value::Bool(true));

        if let Some(turn_metadata) = handshake
            .header_turn_metadata
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            inject_turn_metadata_if_absent(object, turn_metadata);
        }

        if !object.contains_key("input") {
            object.insert("input".to_string(), Value::Array(Vec::new()));
        } else if let Some(Value::String(text)) = object.get("input") {
            let normalized = normalize_string_input(text);
            object.insert("input".to_string(), Value::Array(normalized));
        }
    }

    let tools = match payload.get("tools") {
        Some(Value::Array(tools)) => Some(tools.clone()),
        Some(_) => {
            return Err(UserClientError::new(
                UserClientApiStatus::ResponsesWebSocketToolsInvalid,
                "response.create tools must be an array",
            ));
        }
        None => None,
    };

    let requested_model = optional_string_field(&payload, "model").map(str::to_string);
    let previous_response_id =
        optional_string_field(&payload, "previous_response_id").map(str::to_string);
    let store_disabled = payload.get("store").and_then(Value::as_bool) == Some(false);
    let prompt_cache_key = optional_string_field(&payload, "prompt_cache_key").map(str::to_string);
    let requested_reasoning_effort = crate::application::provider_api::requested_reasoning_effort(
        InboundOperation::OpenAiResponsesWebsocket,
        &payload,
    )
    .ok()
    .flatten();
    let input_shape = ParsedInputShape::from_value(payload.get("input"));

    Ok(InboundWsFrame::Turn(ParsedCreateTurn {
        raw_bytes_len,
        payload,
        requested_model,
        previous_response_id,
        store_disabled,
        prewarm_mode,
        prompt_cache_key,
        tools,
        requested_reasoning_effort,
        startup_sandbox_mode,
        input_shape,
    }))
}

/// True iff an initial turn without an active Native WS session exceeds the 15 MiB
/// threshold and carries no continuation signals that prevent upfront HTTP bridging.
pub(crate) fn can_use_http_bridge_upfront(turn: &ParsedCreateTurn) -> bool {
    turn.raw_bytes_len >= RESPONSES_WS_HTTP_BRIDGE_THRESHOLD_BYTES
        && turn.previous_response_id.is_none()
        && !turn.input_shape.flags.has_item_reference
        && !turn.input_shape.flags.has_unpaired_tool_output()
}

/// Parse an upstream Responses WebSocket / HTTP Bridge event JSON string exactly once.
/// Returns `None` if `raw_json` is not valid JSON or lacks a non-empty `"type"` field.
pub(crate) fn parse_upstream_event(raw_json: String) -> Option<UpstreamWsEvent> {
    let value = serde_json::from_str::<Value>(&raw_json).ok()?;
    parse_upstream_event_value(raw_json, &value)
}

/// Build an `UpstreamWsEvent` from an already-parsed JSON `Value` and its serialized wire text.
/// Returns `None` if `value` lacks a non-empty `"type"` field.
pub(crate) fn parse_upstream_event_value(raw_json: String, value: &Value) -> Option<UpstreamWsEvent> {
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .and_then(ResponsesServerEventKind::parse)?;

    // Strictly extract response ID from `event.response.id` or an explicit `object == "response"`.
    // NEVER extract a generic top-level event `id`.
    let response_id = value
        .get("response")
        .and_then(|response| optional_string_field(response, "id"))
        .or_else(|| {
            (value.get("object").and_then(Value::as_str) == Some("response"))
                .then(|| optional_string_field(value, "id"))
                .flatten()
        })
        .map(str::to_string);

    let response_snapshot = if matches!(kind, ResponsesServerEventKind::Terminal(_)) {
        value
            .get("response")
            .filter(|response| response.is_object())
            .cloned()
            .or_else(|| {
                (value.get("object").and_then(Value::as_str) == Some("response"))
                    .then(|| value.clone())
            })
    } else {
        None
    };

    let done_item = if kind == ResponsesServerEventKind::OutputItemDone {
        value.get("item").cloned()
    } else {
        None
    };

    let text_delta = if kind == ResponsesServerEventKind::OutputTextDelta {
        value
            .get("delta")
            .and_then(Value::as_str)
            .map(str::to_string)
    } else {
        None
    };

    let upstream_error = if matches!(
        kind,
        ResponsesServerEventKind::Error
            | ResponsesServerEventKind::Terminal(ResponsesTerminalEvent::Failed)
    ) {
        Some(ClassifiedUpstreamError {
            kind: classify_upstream_error(value),
            raw_message: raw_json.clone(),
        })
    } else {
        None
    };

    let is_empty_completed = kind
        .terminal_event()
        .is_some_and(ResponsesTerminalEvent::is_completed_or_done)
        && {
            let response = response_snapshot.as_ref().unwrap_or(value);
            response
                .get("output")
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty)
                && !response.get("usage").is_some_and(Value::is_object)
                && response.get("error").is_none_or(Value::is_null)
        };

    let has_error_field = value
        .pointer("/response/error/message")
        .and_then(Value::as_str)
        .is_some()
        || value
            .pointer("/error/message")
            .and_then(Value::as_str)
            .is_some();

    Some(UpstreamWsEvent {
        raw_json,
        kind,
        response_id,
        response_snapshot,
        done_item,
        text_delta,
        upstream_error,
        is_empty_completed,
        has_error_field,
    })
}

pub(crate) fn optional_string_field<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value
        .get(name)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|field| !field.is_empty())
}

pub(crate) fn extract_normalized_input_items(payload: &Value) -> (Vec<Value>, bool) {
    match payload.get("input") {
        Some(input) => normalize_input_value(input),
        None => (Vec::new(), false),
    }
}

pub(crate) fn take_normalized_input_items(payload: &mut Value) -> (Vec<Value>, bool) {
    let Some(input) = payload
        .as_object_mut()
        .and_then(|object| object.remove("input"))
    else {
        return (Vec::new(), false);
    };
    match input {
        Value::String(text) => (normalize_string_input(&text), true),
        Value::Array(items) => (items, true),
        Value::Null => (Vec::new(), true),
        other => (vec![other], true),
    }
}

fn normalize_input_value(input: &Value) -> (Vec<Value>, bool) {
    match input {
        Value::String(text) => (normalize_string_input(text), true),
        Value::Array(items) => (items.clone(), true),
        Value::Null => (Vec::new(), true),
        other => (vec![other.clone()], true),
    }
}

fn normalize_string_input(text: &str) -> Vec<Value> {
    if text.trim().is_empty() {
        Vec::new()
    } else {
        vec![json!({
            "type": "message",
            "role": "user",
            "content": text,
        })]
    }
}

fn parse_codex_turn_metadata(body: &Value, header_turn_metadata: Option<&str>) -> Option<Value> {
    body.pointer("/client_metadata/x-codex-turn-metadata")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            header_turn_metadata
                .map(str::trim)
                .filter(|value| !value.is_empty())
        })
        .and_then(|metadata| serde_json::from_str(metadata).ok())
}

fn inject_turn_metadata_if_absent(object: &mut Map<String, Value>, turn_metadata: &str) {
    let metadata = object
        .entry("client_metadata".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !metadata.is_object() {
        *metadata = Value::Object(Map::new());
    }
    if let Some(metadata) = metadata.as_object_mut() {
        // A reused connection's handshake may still describe an earlier turn.
        if metadata
            .get("x-codex-turn-metadata")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
        {
            return;
        }
        metadata.insert(
            "x-codex-turn-metadata".to_string(),
            Value::String(turn_metadata.to_string()),
        );
    }
}

fn scan_value_for_input_shape(value: &Value, flags: &mut InputShapeFlags) {
    match value {
        Value::Object(object) => {
            if let Some(item_kind) = object
                .get("type")
                .and_then(Value::as_str)
                .map(ResponsesItemKind::parse)
            {
                match item_kind {
                    ResponsesItemKind::ItemReference => {
                        flags.has_item_reference = true;
                    }
                    ResponsesItemKind::ToolCall(_) => {
                        if let Some(call_id) = optional_string_field(value, "call_id") {
                            flags.tool_call_context_ids.insert(call_id.to_string());
                        }
                    }
                    ResponsesItemKind::ToolOutput(_) => {
                        if let Some(call_id) = optional_string_field(value, "call_id") {
                            flags.tool_output_call_ids.insert(call_id.to_string());
                        } else {
                            flags.has_tool_output_missing_call_id = true;
                        }
                    }
                    ResponsesItemKind::Message
                    | ResponsesItemKind::Reasoning
                    | ResponsesItemKind::AdditionalTools
                    | ResponsesItemKind::Compaction
                    | ResponsesItemKind::ContextCompaction
                    | ResponsesItemKind::CompactionTrigger
                    | ResponsesItemKind::WebSearchCall
                    | ResponsesItemKind::ImageGenerationCall
                    | ResponsesItemKind::Other => {}
                }
            }
            for child in object.values() {
                scan_value_for_input_shape(child, flags);
            }
        }
        Value::Array(items) => {
            for item in items {
                scan_value_for_input_shape(item, flags);
            }
        }
        _ => {}
    }
}

fn classify_upstream_error(value: &Value) -> UpstreamErrorKind {
    let code = upstream_error_field(value, "code");
    let error_type = upstream_error_field(value, "type");
    if code == upstream_error_codes::PREVIOUS_RESPONSE_NOT_FOUND {
        return UpstreamErrorKind::PreviousResponseNotFound;
    }
    if code == upstream_error_codes::INVALID_ENCRYPTED_CONTENT {
        return UpstreamErrorKind::InvalidEncryptedContent;
    }
    if matches!(
        error_type.as_str(),
        upstream_error_types::RATE_LIMIT
            | upstream_error_types::RATE_LIMIT_ERROR
            | upstream_error_types::USAGE_LIMIT
            | upstream_error_types::USAGE_LIMIT_ERROR
    ) || matches!(
        code.as_str(),
        upstream_error_codes::RATE_LIMIT_EXCEEDED
            | upstream_error_codes::USAGE_LIMIT_REACHED
            | upstream_error_codes::INSUFFICIENT_QUOTA
            | upstream_error_codes::TOO_MANY_REQUESTS
    ) {
        return UpstreamErrorKind::RateLimited;
    }
    if matches!(
        error_type.as_str(),
        upstream_error_types::SERVER_ERROR
            | upstream_error_types::OVERLOADED_ERROR
            | upstream_error_types::API_ERROR
    ) || matches!(
        code.as_str(),
        upstream_error_codes::SERVER_ERROR
            | upstream_error_codes::SERVER_IS_OVERLOADED
            | upstream_error_codes::SLOW_DOWN
            | upstream_error_codes::OVERLOADED
            | upstream_error_codes::INTERNAL_ERROR
            | upstream_error_codes::TEMPORARILY_UNAVAILABLE
            | upstream_error_codes::WEBSOCKET_CONNECTION_LIMIT_REACHED
    ) {
        return UpstreamErrorKind::Transient;
    }
    UpstreamErrorKind::Fatal
}

fn upstream_error_field(value: &Value, field: &str) -> String {
    value
        .get("error")
        .and_then(|error| error.get(field))
        .and_then(Value::as_str)
        .or_else(|| {
            value
                .get("response")
                .and_then(|response| response.get("error"))
                .and_then(|error| error.get(field))
                .and_then(Value::as_str)
        })
        .or_else(|| value.get(field).and_then(Value::as_str))
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}
