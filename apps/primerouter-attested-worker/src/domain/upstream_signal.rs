use crate::domain::moderation_config::ModerationAction;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpstreamRequestPurpose {
    UserRequest,
    AccountProbe,
    Moderation,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SignalObservation {
    pub(crate) error_codes: Vec<String>,
    pub(crate) refusal_categories: Vec<String>,
    pub(crate) error_messages: Vec<String>,
    pub(crate) evidence: Value,
}
pub(crate) trait SignalInterpreter: Send + Sync {
    fn interpret_http_error_text(
        &self,
        text: &str,
    ) -> crate::domain::error::AttestedWorkerResult<SignalObservation>;
    fn interpret(
        &self,
        response: &Value,
    ) -> crate::domain::error::AttestedWorkerResult<SignalObservation>;
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpstreamSignalRule {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) enabled: bool,
    pub(crate) kind: UpstreamSignalKind,
    pub(crate) pattern: String,
    pub(crate) category: String,
    pub(crate) action: ModerationAction,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum UpstreamSignalKind {
    ErrorCode,
    RefusalCategory,
    ErrorMessagePrefix,
}

impl UpstreamSignalRule {
    pub(crate) fn valid(&self) -> bool {
        !self.id.is_empty()
            && self.id.len() <= 64
            && self
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            && !self.name.trim().is_empty()
            && self.name.chars().count() <= 100
            && !self.pattern.trim().is_empty()
            && self.pattern.chars().count() <= 1000
            && !self.category.trim().is_empty()
            && self.category.chars().count() <= 64
            && self.action.is_upstream_signal_action()
    }

    pub(crate) fn matches(&self, observation: &SignalObservation) -> bool {
        self.enabled
            && match self.kind {
                UpstreamSignalKind::ErrorCode => observation
                    .error_codes
                    .iter()
                    .any(|code| code == &self.pattern),
                UpstreamSignalKind::RefusalCategory => observation
                    .refusal_categories
                    .iter()
                    .any(|category| category == &self.pattern),
                UpstreamSignalKind::ErrorMessagePrefix => observation
                    .error_messages
                    .iter()
                    .any(|message| message.starts_with(&self.pattern)),
            }
    }
}

pub(crate) struct UpstreamSignalDecoder {
    sse: bool,
    http_error: bool,
    line: Vec<u8>,
    data: Vec<u8>,
    overflowed: bool,
    line_nonempty: bool,
    after_cr: bool,
    first_line: bool,
    invalid_event: bool,
}

impl UpstreamSignalDecoder {
    pub(crate) fn new(sse: bool, http_error: bool) -> Self {
        Self {
            sse,
            http_error,
            line: Vec::new(),
            data: Vec::new(),
            overflowed: false,
            line_nonempty: false,
            after_cr: false,
            first_line: true,
            invalid_event: false,
        }
    }

    pub(crate) fn push(&mut self, bytes: &[u8]) -> Vec<Value> {
        let max_frame_bytes = crate::domain::worker_runtime_policy::current()
            .expect("Worker runtime policy must remain available")
            .document
            .buffers
            .upstream_signal_frame_max_bytes;
        let mut events = Vec::new();
        for byte in bytes {
            if self.sse && *byte == b'\r' {
                self.finish_line(&mut events);
                self.after_cr = true;
            } else if self.sse && *byte == b'\n' {
                if !self.after_cr {
                    self.finish_line(&mut events);
                }
                self.after_cr = false;
            } else {
                self.after_cr = false;
                if *byte != b'\r' {
                    self.line_nonempty = true;
                }
                if self.overflowed {
                    continue;
                }
                if self.line.len() + self.data.len() >= max_frame_bytes {
                    self.overflowed = true;
                    self.invalid_event = true;
                    self.line.clear();
                    self.data.clear();
                } else {
                    self.line.push(*byte);
                }
            }
        }
        events
    }

    fn finish_line(&mut self, events: &mut Vec<Value>) {
        if self.first_line {
            self.first_line = false;
            if self.line.starts_with(&[0xef, 0xbb, 0xbf]) {
                self.line.drain(..3);
            }
        }
        if self.overflowed && self.line_nonempty {
            self.line.clear();
            self.line_nonempty = false;
            return;
        }
        if self.line.last() == Some(&b'\r') {
            self.line.pop();
        }
        if self.line.is_empty() {
            if !self.overflowed && !self.data.trim_ascii().is_empty() {
                match serde_json::from_slice(&self.data) {
                    Ok(event) => events.push(event),
                    Err(_) => match std::str::from_utf8(&self.data) {
                        Ok(data) => events.push(Value::String(data.to_string())),
                        Err(_) => self.invalid_event = true,
                    },
                }
            }
            self.data.clear();
            self.overflowed = false;
        } else if let Some(data) = self.line.strip_prefix(b"data:") {
            self.data
                .extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
            self.data.push(b'\n');
        }
        self.line.clear();
        self.line_nonempty = false;
    }

    pub(crate) fn finish(&mut self) -> Vec<Value> {
        let mut events = Vec::new();
        if self.sse {
            self.finish_line(&mut events);
            self.finish_line(&mut events);
        } else if !self.overflowed
            && let Ok(event) = serde_json::from_slice(&self.line)
        {
            events.push(event);
        } else if !self.overflowed
            && self.http_error
            && let Ok(text) = std::str::from_utf8(&self.line)
        {
            events.push(Value::String(text.to_string()));
        }
        self.line.clear();
        events
    }

    /// Consumers forwarding protocol events must not silently drop invalid frames.
    /// Signal-only observers may continue ignoring frames they cannot inspect.
    pub(crate) fn has_invalid_event(&self) -> bool {
        self.invalid_event
    }
}
