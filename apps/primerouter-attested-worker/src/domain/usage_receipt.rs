use crate::domain::error::AttestedWorkerError;
use primerouter_trust::{Usage, UsageReceiptOutcome, UsageReceiptOutcomeStatus};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum ReceiptTerminalEvent {
    OutcomeMissing,
    HttpError,
    HttpBody,
    FinishReason,
    StreamEof,
    UnexpectedEof,
    Error,
    ClientCancelled,
    TransportError,
}

impl ReceiptTerminalEvent {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::OutcomeMissing => "outcome_missing",
            Self::HttpError => "http_error",
            Self::HttpBody => "http_body",
            Self::FinishReason => "finish_reason",
            Self::StreamEof => "stream_eof",
            Self::UnexpectedEof => "unexpected_eof",
            Self::Error => "error",
            Self::ClientCancelled => "client_cancelled",
            Self::TransportError => "transport_error",
        }
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw {
            "outcome_missing" => Some(Self::OutcomeMissing),
            "http_error" => Some(Self::HttpError),
            "http_body" => Some(Self::HttpBody),
            "finish_reason" => Some(Self::FinishReason),
            "stream_eof" => Some(Self::StreamEof),
            "unexpected_eof" => Some(Self::UnexpectedEof),
            "error" => Some(Self::Error),
            "client_cancelled" => Some(Self::ClientCancelled),
            "transport_error" => Some(Self::TransportError),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum UsageFormat {
    AnthropicMessages,
    OpenAiResponses,
    OpenAiChatCompletion,
    GoogleAntigravity,
    OpenAiAudio,
    OpenAiFiles,
    Google,
    GoogleInteractions,
    Synthetic,
    SyntheticLegacy,
    Unknown,
}

impl UsageFormat {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::AnthropicMessages => "anthropic.messages.usage",
            Self::OpenAiResponses => "openai.responses.usage",
            Self::OpenAiChatCompletion => "openai.chat_completion.usage",
            Self::GoogleAntigravity => "google.antigravity.usage",
            Self::OpenAiAudio => "openai_audio",
            Self::OpenAiFiles => "openai_files",
            Self::Google => "google",
            Self::GoogleInteractions => "google_interactions",
            Self::Synthetic => primerouter_trust::SYNTHETIC_USAGE_FORMAT,
            Self::SyntheticLegacy => "primerouter.synthetic.usage",
            Self::Unknown => "primerouter.unknown.usage",
        }
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "anthropic.messages.usage" => Some(Self::AnthropicMessages),
            "openai.responses.usage" => Some(Self::OpenAiResponses),
            "openai.chat_completion.usage" => Some(Self::OpenAiChatCompletion),
            "google.antigravity.usage" => Some(Self::GoogleAntigravity),
            "openai_audio" => Some(Self::OpenAiAudio),
            "openai_files" => Some(Self::OpenAiFiles),
            "google" => Some(Self::Google),
            "google_interactions" => Some(Self::GoogleInteractions),
            primerouter_trust::SYNTHETIC_USAGE_FORMAT => Some(Self::Synthetic),
            "primerouter.synthetic.usage" => Some(Self::SyntheticLegacy),
            "primerouter.unknown.usage" => Some(Self::Unknown),
            _ => None,
        }
    }

    pub(crate) const fn is_synthetic_or_unknown(self) -> bool {
        matches!(self, Self::Synthetic | Self::SyntheticLegacy | Self::Unknown)
    }
}

/// A signature authenticates the receipt, not the provenance of estimated tokens.
/// Keep independently observed output/search units from legacy synthetic envelopes.
pub(crate) fn receipt_usage(usage: Usage) -> Usage {
    if !UsageFormat::parse(usage.usage_format()).is_some_and(UsageFormat::is_synthetic_or_unknown) {
        return usage;
    }
    let mut measured = serde_json::json!({"measurement_status": "unknown"});
    if let Ok(raw) = serde_json::from_str::<Value>(usage.as_str()) {
        for key in [
            "primerouter_image",
            "primerouter_search",
            "server_tool_use",
            "primerouter_upstream_attempts",
            "measurement_scope",
            "meteringEvent",
            "meteringEvents",
        ] {
            if let Some(value) = raw.get(key) {
                measured[key] = value.clone();
            }
        }
    }
    Usage::with_format(UsageFormat::Unknown.as_str(), measured.to_string())
}

pub(crate) fn merge_usage_fields(current: &mut Map<String, Value>, update: &Map<String, Value>) {
    for (key, value) in update {
        if let (Some(current_child), Some(update_child)) = (
            current.get_mut(key).and_then(Value::as_object_mut),
            value.as_object(),
        ) {
            merge_usage_fields(current_child, update_child);
        } else if !value.is_null() {
            let would_clobber_positive = value.as_u64() == Some(0)
                && current
                    .get(key)
                    .and_then(Value::as_u64)
                    .is_some_and(|existing| existing > 0);
            if !would_clobber_positive {
                current.insert(key.clone(), value.clone());
            }
        }
    }
}

pub(crate) fn outcome_from_attested_worker_error(
    error: &AttestedWorkerError,
    error_event_emitted: bool,
) -> UsageReceiptOutcome {
    UsageReceiptOutcome {
        status: UsageReceiptOutcomeStatus::Failed,
        error_code: Some(error.error_code().to_string()),
        biz_code: Some(error.biz_code()),
        http_code: Some(error.http_code()),
        message: Some(error.safe_message().to_string()),
        diagnostic: Some(error.internal_diagnostic()),
        upstream_error_code: error.upstream_code().map(sanitize_error_code),
        upstream_status_code: error.upstream_status_code(),
        error_event_emitted,
        terminal_event: Some(ReceiptTerminalEvent::TransportError.as_str().to_string()),
    }
}

fn sanitize_error_code(code: &str) -> String {
    code.trim().chars().take(128).collect()
}

/// Count independently observed outputs once even when terminal snapshots repeat them.
pub(crate) fn enrich_image_usage(
    value: &mut Value,
    outputs: &std::collections::BTreeMap<String, Value>,
    metadata: &Map<String, Value>,
) {
    if outputs.is_empty() {
        return;
    }
    let mut image = metadata.clone();
    image.insert("count".into(), serde_json::json!(outputs.len()));
    image.insert(
        "outputs".into(),
        Value::Array(outputs.values().cloned().collect()),
    );
    value["primerouter_image"] = Value::Object(image);
}
