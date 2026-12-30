use crate::domain::provider_error::ProviderError;
use crate::domain::realtime::UpstreamErrorKind;
use primerouter_core::responses_websocket::{
    ResponsesItemStatus, ResponsesServerEventKind, ResponsesTerminalEvent,
};
use serde_json::{Value, json};

pub(crate) fn message_with_request_id(message: &str, request_id: &str) -> String {
    let suffix = format!("\nRequest ID: {request_id}");
    // HTTP bridge errors can already carry the same request ID.
    if request_id.is_empty() || message.ends_with(&suffix) {
        message.to_string()
    } else {
        format!("{message}{suffix}")
    }
}

pub(crate) fn error_value(error: ProviderError, anthropic: bool, request_id: &str) -> Value {
    json!({
        "type": if anthropic { error.anthropic_type } else { error.openai_type },
        "code": error.code,
        "message": message_with_request_id(error.message, request_id),
    })
}

pub(crate) fn project_error_value(
    value: &mut Value,
    request_id: &str,
    anthropic_hint: Option<bool>,
) -> bool {
    let event_kind = value
        .get("type")
        .and_then(Value::as_str)
        .and_then(ResponsesServerEventKind::parse);
    let response_failure = event_kind
        == Some(ResponsesServerEventKind::Terminal(
            ResponsesTerminalEvent::Failed,
        ))
        || value
            .get("status")
            .and_then(Value::as_str)
            .map(ResponsesItemStatus::parse)
            == Some(ResponsesItemStatus::Failed);
    let is_type_error = event_kind == Some(ResponsesServerEventKind::Error);
    let source = if response_failure {
        value
            .pointer("/response/error")
            .or_else(|| value.get("error"))
    } else if is_type_error || (value.get("type").is_none() && value.get("choices").is_none()) {
        value.get("error")
    } else {
        None
    };
    let Some(source) = source.filter(|error| error.is_object()) else {
        return false;
    };
    let anthropic = if response_failure {
        false
    } else {
        anthropic_hint.unwrap_or_else(|| {
            is_type_error
                && value.get("status").is_none()
                && value.get("sequence_number").is_none()
                && source.get("code").is_none()
                && source.get("param").is_none()
                && source.get("type").and_then(Value::as_str) != Some("server_error")
        })
    };
    let error = ProviderError::upstream(
        source.get("code").and_then(Value::as_str),
        source.get("type").and_then(Value::as_str),
    );
    let target = error_value(error, anthropic, request_id);
    if response_failure && value.get("response").is_some() {
        value["response"]["error"] = target;
    } else {
        value["error"] = target;
    }
    if !request_id.is_empty() {
        value["request_id"] = json!(request_id);
    }
    true
}

/// Inspect error fields without allocating normal response bodies or stream deltas.
pub(crate) fn annotate_error_json(message: &str, request_id: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct ErrorFields<'a> {
        #[serde(borrow)]
        error: Option<&'a serde_json::value::RawValue>,
    }
    #[derive(serde::Deserialize)]
    struct Envelope<'a> {
        #[serde(borrow)]
        error: Option<&'a serde_json::value::RawValue>,
        #[serde(borrow)]
        response: Option<ErrorFields<'a>>,
    }
    let envelope: Envelope<'_> = serde_json::from_str(message).ok()?;
    if envelope.error.is_none()
        && envelope
            .response
            .and_then(|response| response.error)
            .is_none()
    {
        return None;
    }
    let mut value: Value = serde_json::from_str(message).ok()?;
    let path = if value.pointer("/response/error/message").is_some() {
        "/response/error/message"
    } else {
        "/error/message"
    };
    let text = value.pointer(path)?.as_str()?;
    let text = message_with_request_id(text, request_id);
    *value.pointer_mut(path)? = json!(text);
    value["request_id"] = json!(request_id);
    Some(value.to_string())
}

pub(crate) struct ProviderErrorStream {
    buffer: Vec<u8>,
    request_id: String,
    wait_for_receipt: bool,
    anthropic_hint: Option<bool>,
    terminal: Vec<u8>,
    withheld_failure_event: bool,
    withheld_semantic_error: Option<UpstreamErrorKind>,
}

impl ProviderErrorStream {
    pub(crate) fn new(
        request_id: &str,
        wait_for_receipt: bool,
        anthropic_hint: Option<bool>,
    ) -> Self {
        Self {
            buffer: Vec::new(),
            request_id: request_id.to_string(),
            wait_for_receipt,
            anthropic_hint,
            terminal: Vec::new(),
            withheld_failure_event: false,
            withheld_semantic_error: None,
        }
    }

    pub(crate) fn has_withheld_failure_event(&self) -> bool {
        self.withheld_failure_event && !self.terminal.is_empty()
    }

    pub(crate) fn withheld_semantic_error(&self) -> Option<UpstreamErrorKind> {
        self.withheld_semantic_error
    }

    pub(crate) fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.buffer.extend_from_slice(bytes);
        let mut output = Vec::new();
        while let Some((end, size)) = event_boundary(&self.buffer) {
            let frame: Vec<_> = self.buffer.drain(..end + size).collect();
            let Ok(text) = std::str::from_utf8(&frame[..end]) else {
                if self.terminal.is_empty() {
                    output.extend_from_slice(&frame);
                } else {
                    self.terminal.extend_from_slice(&frame);
                }
                continue;
            };
            let data = text
                .lines()
                .filter_map(|line| line.strip_prefix("data:").map(str::trim_start))
                .collect::<Vec<_>>()
                .join("\n");
            if self.wait_for_receipt && data.trim() == "[DONE]" {
                self.terminal.extend_from_slice(&frame);
                continue;
            }
            let Ok(mut value) = serde_json::from_str::<Value>(&data) else {
                if self.terminal.is_empty() {
                    output.extend_from_slice(&frame);
                } else {
                    self.terminal.extend_from_slice(&frame);
                }
                continue;
            };
            let event_type = value.get("type").and_then(Value::as_str);
            let event_kind = event_type.and_then(ResponsesServerEventKind::parse);
            let is_failure_event = matches!(
                event_kind,
                Some(
                    ResponsesServerEventKind::Terminal(
                        ResponsesTerminalEvent::Failed | ResponsesTerminalEvent::Incomplete
                    ) | ResponsesServerEventKind::Error
                )
            ) || value.get("error").is_some_and(|error| !error.is_null());
            let terminal = is_failure_event
                || matches!(
                    event_kind,
                    Some(ResponsesServerEventKind::Terminal(
                        ResponsesTerminalEvent::Completed
                            | ResponsesTerminalEvent::Done
                            | ResponsesTerminalEvent::Cancelled
                    ))
                )
                || event_type == Some("message_stop");
            let withhold = !self.terminal.is_empty() || (self.wait_for_receipt && terminal);
            if withhold && is_failure_event {
                self.withheld_failure_event = true;
                if self.withheld_semantic_error.is_none() {
                    self.withheld_semantic_error = semantic_error_kind_from_value(&value);
                }
            }
            let output = if withhold {
                &mut self.terminal
            } else {
                &mut output
            };
            if !project_error_value(&mut value, &self.request_id, self.anthropic_hint) {
                output.extend_from_slice(&frame);
                continue;
            }
            let newline = if size == 4 { "\r\n" } else { "\n" };
            for line in text.lines().filter(|line| !line.starts_with("data:")) {
                output.extend_from_slice(line.as_bytes());
                output.extend_from_slice(newline.as_bytes());
            }
            output.extend_from_slice(b"data: ");
            output.extend_from_slice(value.to_string().as_bytes());
            output.extend_from_slice(newline.as_bytes());
            output.extend_from_slice(newline.as_bytes());
        }
        output
    }

    pub(crate) fn finish(&mut self) -> Vec<u8> {
        self.withheld_failure_event = false;
        let mut output = std::mem::take(&mut self.terminal);
        output.append(&mut self.buffer);
        output
    }
}

pub(crate) fn semantic_error_kind_from_value(value: &Value) -> Option<UpstreamErrorKind> {
    use crate::domain::provider_error::upstream_error_codes;
    let code = value
        .pointer("/error/code")
        .or_else(|| value.pointer("/response/error/code"))
        .or_else(|| value.get("code"))
        .and_then(Value::as_str)
        .map(str::trim)?;
    if code.eq_ignore_ascii_case(upstream_error_codes::PREVIOUS_RESPONSE_NOT_FOUND) {
        Some(UpstreamErrorKind::PreviousResponseNotFound)
    } else if code.eq_ignore_ascii_case(upstream_error_codes::INVALID_ENCRYPTED_CONTENT) {
        Some(UpstreamErrorKind::InvalidEncryptedContent)
    } else {
        None
    }
}

fn event_boundary(bytes: &[u8]) -> Option<(usize, usize)> {
    let lf = bytes
        .windows(2)
        .position(|part| part == b"\n\n")
        .map(|end| (end, 2));
    let crlf = bytes
        .windows(4)
        .position(|part| part == b"\r\n\r\n")
        .map(|end| (end, 4));
    match (lf, crlf) {
        (Some(lf), Some(crlf)) => Some(if lf.0 <= crlf.0 { lf } else { crlf }),
        (lf, crlf) => lf.or(crlf),
    }
}
