//! Observe untouched provider JSON/SSE/WS. No private executable can assign these facts.
use super::{
    BodyObservation, EventObservation, ObservationProtocol, ObservedError, ObservedErrorRecovery,
    PreOutputKind, TerminalObservation,
};
use crate::domain::error::AttestedWorkerApiStatus;
use crate::domain::error_classifier::upstream_identity::completion_event_upstream_error_code;
use crate::domain::upstream_signal::SignalObservation;
use crate::domain::usage_receipt::{ReceiptTerminalEvent, merge_usage_fields};
use primerouter_core::responses_websocket::{
    ResponsesItemKind, ResponsesItemStatus, ResponsesStreamEventKind, ResponsesTerminalEvent,
};
use primerouter_trust::UsageReceiptOutcomeStatus;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

const GEMINI_POLICY_FINISH_REASONS: &[&str] = &[
    "PROHIBITED_CONTENT",
    "IMAGE_PROHIBITED_CONTENT",
    "BLOCKLIST",
    "SPII",
    "MODEL_ARMOR",
    "SAFETY",
    "IMAGE_SAFETY",
];

const GEMINI_ADDITIONAL_CONTENT_STOP_REASONS: &[&str] = &[
    "RECITATION",
    "LANGUAGE",
    "IMAGE_RECITATION",
];

const GEMINI_MAX_TOKENS_FINISH_REASON: &str = "MAX_TOKENS";

const GEMINI_COMPLETED_FINISH_REASONS: &[&str] = &[
    "STOP",
    "OTHER",
    "MALFORMED_FUNCTION_CALL",
    "UNEXPECTED_TOOL_CALL",
    "TOO_MANY_TOOL_CALLS",
    "NO_IMAGE",
];

const GEMINI_UNSPECIFIED_FINISH_REASONS: &[&str] = &["FINISH_REASON_UNSPECIFIED", "UNSPECIFIED"];

fn is_gemini_content_policy_stop_reason(reason: &str) -> bool {
    GEMINI_POLICY_FINISH_REASONS.contains(&reason)
        || GEMINI_ADDITIONAL_CONTENT_STOP_REASONS.contains(&reason)
}

pub(super) fn signal_observation(response: &Value) -> SignalObservation {
    if matches!(
        response.get("type").and_then(Value::as_str).map(str::trim),
        Some("response.interrupt.accepted" | "response.interrupt.failed")
    ) {
        return SignalObservation::default();
    }
    if let Some(items) = response.as_array() {
        for item in items {
            let observed = signal_observation(item);
            if !observed.error_codes.is_empty()
                || !observed.refusal_categories.is_empty()
                || !observed.error_messages.is_empty()
            {
                return observed;
            }
        }
        return SignalObservation::default();
    }
    let mut signal = SignalObservation::default();
    fn fields(node: &Value, signal: &mut SignalObservation) -> Value {
        let mut value = Map::new();
        if let Some(error) = node.get("error").and_then(Value::as_object) {
            let mut selected: Map<_, _> = ["code", "type", "message"]
                .into_iter()
                .filter_map(|key| error.get(key).map(|v| (key.to_string(), v.clone())))
                .collect();
            for key in ["code", "type"] {
                if let Some(code) = error.get(key).and_then(Value::as_str) {
                    signal.error_codes.push(code.to_string());
                }
            }
            if let Some(message) = error.get("message").and_then(Value::as_str) {
                signal.error_messages.push(message.to_string());
            }
            if let Some(details) = error.get("details").and_then(Value::as_array) {
                let mut detail_evidence = Vec::new();
                for detail in details {
                    if let Some(reason) = detail
                        .get("reason")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|reason| !reason.is_empty())
                    {
                        signal.error_codes.push(reason.to_string());
                        detail_evidence.push(json!({"reason": reason}));
                    }
                }
                if !detail_evidence.is_empty() {
                    selected.insert("details".into(), Value::Array(detail_evidence));
                }
            }
            value.insert("error".into(), Value::Object(selected));
        } else {
            let aws_type = node
                .get("__type")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty());
            let top_reason = node
                .get("reason")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty());
            let top_message = node
                .get("message")
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty());
            if let Some(aws_type) = aws_type {
                signal.error_codes.push(aws_type.to_string());
                if let Some((_, suffix)) = aws_type.rsplit_once('#')
                    && !suffix.is_empty()
                {
                    signal.error_codes.push(suffix.to_string());
                }
                value.insert("__type".into(), json!(aws_type));
            }
            if let Some(reason) = top_reason
                && (aws_type.is_some() || top_message.is_some())
            {
                signal.error_codes.push(reason.to_string());
                value.insert("reason".into(), json!(reason));
            }
            if let Some(message) = top_message
                && (aws_type.is_some() || top_reason.is_some())
            {
                signal.error_messages.push(message.to_string());
                value.insert("message".into(), json!(message));
            }
        }
        if node["stop_reason"].as_str() == Some("refusal") {
            if let Some(category) = node
                .pointer("/stop_details/category")
                .and_then(Value::as_str)
            {
                signal.refusal_categories.push(category.to_string());
            }
            value.insert("stop_reason".into(), json!("refusal"));
            value.insert("stop_details".into(),json!({"category":node["stop_details"]["category"],"explanation":node["stop_details"]["explanation"]}));
        }
        if node
            .pointer("/incomplete_details/reason")
            .and_then(Value::as_str)
            == Some("content_filter")
        {
            signal.refusal_categories.push("content_filter".to_string());
            value.insert(
                "incomplete_details".into(),
                json!({"reason": "content_filter"}),
            );
        }
        if let Some(choices) = node.get("choices").and_then(Value::as_array) {
            let filtered: Vec<Value> = choices
                .iter()
                .filter(|choice| choice["finish_reason"].as_str() == Some("content_filter"))
                .map(|_| {
                    signal.refusal_categories.push("content_filter".to_string());
                    json!({"finish_reason": "content_filter"})
                })
                .collect();
            if !filtered.is_empty() {
                value.insert("choices".into(), Value::Array(filtered));
            }
        }
        if let Some(block_reason) = node
            .pointer("/promptFeedback/blockReason")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
        {
            signal.refusal_categories.push(block_reason.to_string());
            let mut feedback = Map::new();
            feedback.insert("blockReason".into(), json!(block_reason));
            if let Some(message) = node
                .pointer("/promptFeedback/blockReasonMessage")
                .and_then(Value::as_str)
                .filter(|m| !m.is_empty())
            {
                feedback.insert("blockReasonMessage".into(), json!(message));
            }
            value.insert("promptFeedback".into(), Value::Object(feedback));
        }
        if let Some(candidates) = node.get("candidates").and_then(Value::as_array) {
            let mut policy_candidates = Vec::new();
            for candidate in candidates {
                if let Some(reason) = candidate["finishReason"].as_str()
                    && GEMINI_POLICY_FINISH_REASONS.contains(&reason)
                {
                    signal.refusal_categories.push(reason.to_string());
                    let mut entry = Map::new();
                    entry.insert("finishReason".into(), json!(reason));
                    if let Some(message) = candidate
                        .get("finishMessage")
                        .and_then(Value::as_str)
                        .filter(|m| !m.is_empty())
                    {
                        entry.insert("finishMessage".into(), json!(message));
                    }
                    policy_candidates.push(Value::Object(entry));
                }
            }
            if !policy_candidates.is_empty() {
                value.insert("candidates".into(), Value::Array(policy_candidates));
            }
        }
        Value::Object(value)
    }
    let mut evidence = fields(response, &mut signal);
    for key in ["response", "message", "delta"] {
        let fields = fields(&response[key], &mut signal);
        if fields.as_object().is_some_and(|v| !v.is_empty()) {
            evidence[key] = fields;
        }
    }
    signal.evidence = evidence;
    signal
}
fn observed_error(value: &Value) -> Option<ObservedError> {
    let error = value
        .get("error")
        .filter(|v| !v.is_null())
        .or_else(|| value.pointer("/response/error").filter(|v| !v.is_null()));
    let code = error
        .and_then(|v| v.get("code"))
        .or_else(|| value.get("code"))
        .and_then(Value::as_str);
    let error_type = error.and_then(|v| v.get("type")).and_then(Value::as_str);
    let message = error
        .and_then(|v| v.get("message"))
        .and_then(Value::as_str)
        .or_else(|| value.get("message").and_then(Value::as_str));
    let mut rpc_reasons = Vec::new();
    for details in [error.and_then(|v| v.get("details")), value.get("details")]
        .into_iter()
        .flatten()
        .filter_map(Value::as_array)
    {
        for detail in details {
            if let Some(reason) = detail
                .get("reason")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|reason| !reason.is_empty())
            {
                rpc_reasons.push(reason.to_string());
            }
        }
    }
    let rpc_status = error
        .and_then(|v| v.get("status"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|status| !status.is_empty());
    let numeric_status = error
        .and_then(|v| v.get("status"))
        .or_else(|| value.get("status"))
        .and_then(Value::as_u64)
        .or_else(|| {
            error
                .and_then(|v| v.get("code"))
                .or_else(|| value.get("code"))
                .and_then(Value::as_u64)
        })
        .and_then(|v| u16::try_from(v).ok())
        .filter(|code| (100..=599).contains(code));
    if error.is_none() && code.is_none() {
        return None;
    }
    let recovery = [code, error_type]
        .into_iter()
        .flatten()
        .find_map(|code| match code {
            "upgrade_required" => Some(ObservedErrorRecovery::Upgrade),
            "websocket_not_supported" | "websocket_unsupported" => {
                Some(ObservedErrorRecovery::UnsupportedTransport)
            }
            "websocket_connection_limit_reached" => Some(ObservedErrorRecovery::ConnectionLimit),
            "invalid_encrypted_content" => Some(ObservedErrorRecovery::ContinuationInvalid),
            "previous_response_not_found" => Some(ObservedErrorRecovery::ContinuationMissing),
            "server_error" => Some(ObservedErrorRecovery::Server),
            _ => None,
        });
    Some(ObservedError {
        recovery,
        code: code
            .or(error_type)
            .map(str::to_string)
            .or_else(|| rpc_reasons.into_iter().next())
            .or_else(|| rpc_status.map(str::to_string))
            .or_else(|| completion_event_upstream_error_code(code, error_type, message)),
        message: message.map(str::to_string),
        status: numeric_status,
    })
}
// The original response must contain a completed compaction output. Request
// markers, replayed history and item-added frames do not establish completion.
fn has_compaction_output(event: &Value, kind: Option<&str>) -> bool {
    let completed = |item: &Value| {
        matches!(
            item.get("type")
                .and_then(Value::as_str)
                .map(ResponsesItemKind::parse),
            Some(ResponsesItemKind::Compaction | ResponsesItemKind::ContextCompaction)
        ) && item
            .get("encrypted_content")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
            && item
                .get("status")
                .and_then(Value::as_str)
                .is_none_or(|s| ResponsesItemStatus::parse(s) == ResponsesItemStatus::Completed)
    };
    match kind.and_then(ResponsesStreamEventKind::parse) {
        Some(ResponsesStreamEventKind::OutputItemDone) => event.get("item").is_some_and(completed),
        Some(ResponsesStreamEventKind::Terminal(
            ResponsesTerminalEvent::Completed | ResponsesTerminalEvent::Done,
        ))
        | None
            if kind.is_none() || kind.and_then(ResponsesStreamEventKind::parse).is_some() =>
        {
            event
                .get("response")
                .unwrap_or(event)
                .get("output")
                .and_then(Value::as_array)
                .is_some_and(|items| items.iter().any(completed))
        }
        _ => false,
    }
}

fn is_responses_interrupt_ack(protocol: ObservationProtocol, kind: Option<&str>) -> bool {
    protocol == ObservationProtocol::Responses
        && matches!(
            kind.map(str::trim),
            Some("response.interrupt.accepted" | "response.interrupt.failed")
        )
}

pub(super) fn observe_event(protocol: ObservationProtocol, value: &Value) -> EventObservation {
    if let Some(text) = value.as_str() {
        if text.trim() == "[DONE]" {
            return EventObservation {
                valid: true,
                done: true,
                ..Default::default()
            };
        }
        return EventObservation::default();
    }
    if let Some(items) = value.as_array() {
        if let Some(error_item) = items.iter().find(|item| {
            item.get("error").is_some_and(|v| !v.is_null())
                || item
                    .pointer("/response/error")
                    .is_some_and(|v| !v.is_null())
        }) {
            return observe_event(protocol, error_item);
        }
        if let Some(first) = items.first() {
            return observe_event(protocol, first);
        }
        return EventObservation::default();
    }
    if !value.is_object() {
        return EventObservation::default();
    }
    let kind = value
        .get("type")
        .or_else(|| value.get("event_type"))
        .and_then(Value::as_str);
    let responses_event = kind.and_then(ResponsesStreamEventKind::parse);
    let interrupt_ack = is_responses_interrupt_ack(protocol, kind);
    let rate_limit_event = protocol == ObservationProtocol::Responses
        && kind
            .map(str::trim)
            .is_some_and(|k| k.ends_with(".rate_limits") || k == "rate_limits.updated");
    let response_terminal = matches!(
        responses_event,
        Some(ResponsesStreamEventKind::Terminal(_))
    ) || matches!(
        kind.map(str::trim),
        Some("speech.audio.done" | "transcript.text.done" | "interaction.complete")
    );
    let terminal_model = response_terminal || kind == Some("message_stop");
    let model = [
        "/response/model",
        "/message/model",
        "/interaction/model",
        "/model",
        "/data/response/model",
        "/data/model",
        "/response/modelVersion",
        "/modelVersion",
    ]
    .into_iter()
    .filter_map(|path| value.pointer(path).and_then(Value::as_str))
    .find(|model| !model.is_empty())
    .map(str::to_string);
    let mut observation = EventObservation {
        is_error_event: responses_event == Some(ResponsesStreamEventKind::Error),
        rate_limit_event,
        compaction_output: protocol == ObservationProtocol::Responses
            && has_compaction_output(value, kind),
        response_id: value
            .pointer("/response/id")
            .and_then(Value::as_str)
            .or_else(|| value.pointer("/message/id").and_then(Value::as_str))
            .or_else(|| value.pointer("/interaction/id").and_then(Value::as_str))
            .or_else(|| value.get("id").and_then(Value::as_str))
            .or_else(|| {
                value
                    .pointer("/response/responseId")
                    .and_then(Value::as_str)
            })
            .or_else(|| value.get("responseId").and_then(Value::as_str))
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        response_snapshot: response_terminal
            || matches!(
                responses_event,
                Some(
                    ResponsesStreamEventKind::ResponseCreated
                        | ResponsesStreamEventKind::ResponseInProgress
                )
            )
            || matches!(kind, Some("message_start" | "message"))
            || (matches!(
                protocol,
                ObservationProtocol::Responses
                    | ObservationProtocol::Chat
                    | ObservationProtocol::GoogleInteractions
            ) && kind.is_none())
            || matches!(
                protocol,
                ObservationProtocol::Antigravity | ObservationProtocol::Google
            ),
        response_terminal,
        valid: true,
        model: crate::domain::upstream_response_model::ResponseModelObservation {
            model,
            model_terminal: kind.is_none() || kind == Some("message") || terminal_model,
        },
        error: if interrupt_ack {
            None
        } else {
            observed_error(value)
        },
        ..Default::default()
    };
    observation.usage = [
        "/usage",
        "/message/usage",
        "/response/usage",
        "/interaction/usage",
        "/data/usage",
        "/data/response/usage",
        "/response/usageMetadata",
        "/usageMetadata",
    ]
    .into_iter()
    .find_map(|path| {
        value
            .pointer(path)
            .filter(|v| v.as_object().is_some_and(|usage| !usage.is_empty()))
            .cloned()
    });
    if observation.usage.is_none()
        && protocol == ObservationProtocol::OpenAiAudio
        && let Some(seconds) = value
            .get("duration")
            .and_then(Value::as_f64)
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
    {
        observation.usage = Some(json!({
            "type": "duration",
            "seconds": seconds,
        }));
    }
    if protocol == ObservationProtocol::Messages {
        observation.speed = value
            .pointer("/message/usage/speed")
            .or_else(|| value.pointer("/usage/speed"))
            .and_then(Value::as_str)
            .map(str::to_owned);
    }
    observation.service_tier = (if protocol == ObservationProtocol::Messages {
        value
            .pointer("/message/usage/service_tier")
            .or_else(|| value.pointer("/usage/service_tier"))
            .or_else(|| value.get("service_tier"))
    } else {
        value
            .pointer("/response/service_tier")
            .or_else(|| value.get("service_tier"))
    })
    .and_then(Value::as_str)
    .map(str::trim)
    .filter(|v| !v.is_empty())
    .map(str::to_string);
    if let Some(choices) = value.get("choices").and_then(Value::as_array) {
        for choice in choices {
            if let Some(index) = choice.get("index").and_then(Value::as_u64) {
                observation.choices.insert(
                    index,
                    choice
                        .get("finish_reason")
                        .and_then(Value::as_str)
                        .is_some_and(|v| !v.is_empty()),
                );
            }
        }
    }
    fn search(item: &Value, calls: &mut BTreeMap<String, bool>) {
        if item
            .get("type")
            .and_then(Value::as_str)
            .map(ResponsesItemKind::parse)
            != Some(ResponsesItemKind::WebSearchCall)
        {
            return;
        }
        let Some(id) = item
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            return;
        };
        let status = item
            .get("status")
            .and_then(Value::as_str)
            .map(ResponsesItemStatus::parse);
        let action = item.pointer("/action/type").and_then(Value::as_str);
        if matches!(
            status,
            Some(
                ResponsesItemStatus::Completed
                    | ResponsesItemStatus::Failed
                    | ResponsesItemStatus::Incomplete
            )
        ) && matches!(action, Some("search" | "open_page" | "find_in_page"))
        {
            calls.insert(
                id.to_string(),
                status == Some(ResponsesItemStatus::Completed) && action == Some("search"),
            );
        }
    }
    if responses_event == Some(ResponsesStreamEventKind::OutputItemDone) {
        search(&value["item"], &mut observation.searches);
    }
    for item in value
        .get("response")
        .unwrap_or(value)
        .get("output")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        search(item, &mut observation.searches);
    }
    for candidate in value
        .get("response")
        .unwrap_or(value)
        .get("candidates")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(grounding) = candidate
            .get("groundingMetadata")
            .and_then(Value::as_object)
        {
            let has_queries = grounding
                .get("webSearchQueries")
                .and_then(Value::as_array)
                .is_some_and(|queries| !queries.is_empty());
            let has_chunks = grounding
                .get("groundingChunks")
                .and_then(Value::as_array)
                .is_some_and(|chunks| !chunks.is_empty());
            if has_queries || has_chunks {
                observation
                    .searches
                    .insert("antigravity_web_search".to_string(), true);
            }
        }
    }
    let response_status = value
        .pointer("/response/status")
        .or_else(|| value.pointer("/interaction/status"))
        .or_else(|| value.get("status"))
        .and_then(Value::as_str)
        .and_then(UsageReceiptOutcomeStatus::from_wire_name);
    let status = if interrupt_ack {
        None
    } else if value.get("error").is_some_and(|v| !v.is_null())
        || value
            .pointer("/response/error")
            .is_some_and(|v| !v.is_null())
        || value
            .pointer("/interaction/error")
            .is_some_and(|v| !v.is_null())
    {
        Some(UsageReceiptOutcomeStatus::Failed)
    } else if matches!(
        protocol,
        ObservationProtocol::Responses | ObservationProtocol::GoogleInteractions
    ) && kind.is_none()
    {
        response_status
    } else {
        match responses_event {
            Some(ResponsesStreamEventKind::Terminal(
                ResponsesTerminalEvent::Completed | ResponsesTerminalEvent::Done,
            )) => Some(response_status.unwrap_or(UsageReceiptOutcomeStatus::Completed)),
            Some(ResponsesStreamEventKind::Terminal(ResponsesTerminalEvent::Incomplete)) => {
                Some(UsageReceiptOutcomeStatus::Incomplete)
            }
            Some(
                ResponsesStreamEventKind::Terminal(ResponsesTerminalEvent::Failed)
                | ResponsesStreamEventKind::Error,
            ) => Some(UsageReceiptOutcomeStatus::Failed),
            Some(ResponsesStreamEventKind::Terminal(ResponsesTerminalEvent::Cancelled)) => {
                Some(UsageReceiptOutcomeStatus::Cancelled)
            }
            _ => match kind {
                Some(
                    "image_generation.completed"
                    | "image_edit.completed"
                    | "speech.audio.done"
                    | "transcript.text.done"
                    | "interaction.complete",
                ) => Some(response_status.unwrap_or(UsageReceiptOutcomeStatus::Completed)),
                Some("message_stop") if protocol == ObservationProtocol::Messages => {
                    Some(UsageReceiptOutcomeStatus::Completed)
                }
                Some("message")
                    if protocol == ObservationProtocol::Messages
                        && value["stop_reason"].is_string() =>
                {
                    Some(UsageReceiptOutcomeStatus::Completed)
                }
                _ => None,
            },
        }
    };
    if let Some(status) = status {
        let incomplete_reason = value
            .pointer("/response/incomplete_details/reason")
            .or_else(|| value.pointer("/incomplete_details/reason"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|reason| !reason.is_empty());
        let normalized_status = if status == UsageReceiptOutcomeStatus::Incomplete
            && incomplete_reason == Some("interrupted")
            && observation.error.is_none()
        {
            UsageReceiptOutcomeStatus::Completed
        } else {
            status
        };
        let (identity, code, is_error) = match normalized_status {
            UsageReceiptOutcomeStatus::Completed => (None, None, false),
            UsageReceiptOutcomeStatus::Failed => (
                Some(AttestedWorkerApiStatus::UpstreamErrorUnclassified),
                observation.error.as_ref().and_then(|e| e.code.clone()),
                true,
            ),
            UsageReceiptOutcomeStatus::Incomplete => {
                let identity = match incomplete_reason {
                    Some("max_output_tokens" | "max_tokens" | "length") => {
                        Some(AttestedWorkerApiStatus::UpstreamOutputTokenLimitReached)
                    }
                    Some("model_context_window_exceeded") => {
                        Some(AttestedWorkerApiStatus::UpstreamContextLengthExceeded)
                    }
                    Some("content_filter") => {
                        Some(AttestedWorkerApiStatus::UpstreamContentPolicyViolation)
                    }
                    _ => None,
                };
                (
                    identity,
                    incomplete_reason
                        .map(str::to_string)
                        .or_else(|| observation.error.as_ref().and_then(|e| e.code.clone())),
                    observation.error.is_some(),
                )
            }
            UsageReceiptOutcomeStatus::Cancelled => (None, None, false),
        };
        observation.terminal = Some(TerminalObservation {
            status: normalized_status,
            identity,
            code,
            event: kind.unwrap_or(ReceiptTerminalEvent::HttpBody.as_str()).into(),
            error: is_error,
            upstream_status: observation.error.as_ref().and_then(|error| error.status),
        });
    }
    // Buffered Chat/Completions have real per-choice finish markers; direct
    // image JSON and compaction have their own finite response envelope.
    // This is source parsing, not a success default attached by a converter.
    if observation.terminal.is_none()
        && ((protocol == ObservationProtocol::Chat
            && kind.is_none()
            && value
                .get("choices")
                .and_then(Value::as_array)
                .is_some_and(|choices| {
                    !choices.is_empty()
                        && choices
                            .iter()
                            .all(|choice| choice["finish_reason"].is_string())
                }))
            || (matches!(
                protocol,
                ObservationProtocol::Antigravity | ObservationProtocol::Google
            )
                && value
                    .get("response")
                    .unwrap_or(value)
                    .get("candidates")
                    .and_then(Value::as_array)
                    .is_some_and(|candidates| {
                        !candidates.is_empty()
                            && candidates.iter().any(|candidate| {
                                candidate["finishReason"]
                                    .as_str()
                                    .is_some_and(|reason| GEMINI_COMPLETED_FINISH_REASONS.contains(&reason))
                            })
                            && candidates.iter().all(|candidate| {
                                candidate["finishReason"]
                                    .as_str()
                                    .is_none_or(|reason| !GEMINI_UNSPECIFIED_FINISH_REASONS.contains(&reason))
                            })
                    }))
            || (protocol == ObservationProtocol::GoogleInteractions
                && kind.is_none()
                && (value.get("outputs").is_some_and(Value::is_array)
                    || value
                        .get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| !id.is_empty())))
            || (protocol == ObservationProtocol::OpenAiAudio
                && kind.is_none()
                && (value.get("text").is_some() || value.get("usage").is_some()))
            || kind == Some("response.compaction")
            || (kind.is_none() && value.get("data").is_some_and(Value::is_array)))
    {
        observation.terminal = Some(TerminalObservation {
            status: UsageReceiptOutcomeStatus::Completed,
            identity: None,
            code: None,
            event: ReceiptTerminalEvent::HttpBody.as_str().into(),
            error: false,
            upstream_status: None,
        });
    }
    let stop_reason = if protocol == ObservationProtocol::Messages {
        value
            .pointer("/delta/stop_reason")
            .or_else(|| value.get("stop_reason"))
            .and_then(Value::as_str)
    } else if protocol == ObservationProtocol::Chat {
        value
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|choices| {
                choices
                    .iter()
                    .filter_map(|choice| choice["finish_reason"].as_str())
                    .find(|reason| matches!(*reason, "length" | "content_filter"))
            })
    } else if matches!(
        protocol,
        ObservationProtocol::Antigravity | ObservationProtocol::Google
    ) {
        let root = value.get("response").unwrap_or(value);
        root.get("candidates")
            .and_then(Value::as_array)
            .and_then(|candidates| {
                candidates
                    .iter()
                    .filter_map(|candidate| candidate["finishReason"].as_str())
                    .find(|reason| {
                        *reason == GEMINI_MAX_TOKENS_FINISH_REASON
                            || is_gemini_content_policy_stop_reason(reason)
                    })
            })
            .or_else(|| {
                root.pointer("/promptFeedback/blockReason")
                    .and_then(Value::as_str)
                    .filter(|reason| !reason.is_empty())
            })
    } else {
        None
    };
    let stop_identity = match stop_reason {
        Some("max_tokens" | "length" | GEMINI_MAX_TOKENS_FINISH_REASON) => {
            Some(AttestedWorkerApiStatus::UpstreamOutputTokenLimitReached)
        }
        Some("model_context_window_exceeded") => {
            Some(AttestedWorkerApiStatus::UpstreamContextLengthExceeded)
        }
        Some(reason) if reason == "content_filter" || is_gemini_content_policy_stop_reason(reason) => {
            Some(AttestedWorkerApiStatus::UpstreamContentPolicyViolation)
        }
        _ if matches!(
            protocol,
            ObservationProtocol::Antigravity | ObservationProtocol::Google
        ) && value
            .get("response")
            .unwrap_or(value)
            .pointer("/promptFeedback/blockReason")
            .and_then(Value::as_str)
            .is_some_and(|reason| !reason.is_empty()) =>
        {
            Some(AttestedWorkerApiStatus::UpstreamContentPolicyViolation)
        }
        _ => None,
    };
    if let Some(identity) = stop_identity {
        observation.terminal = Some(TerminalObservation {
            status: UsageReceiptOutcomeStatus::Incomplete,
            identity: Some(identity),
            code: stop_reason.map(str::to_string),
            event: kind.unwrap_or(ReceiptTerminalEvent::HttpBody.as_str()).into(),
            error: false,
            upstream_status: None,
        });
    }
    observe_images(
        protocol,
        value,
        value.get("data").is_some_and(Value::is_array)
            || matches!(
                kind,
                Some("image_generation.completed" | "image_edit.completed")
            ),
        &mut observation.image_outputs,
        &mut observation.image_metadata,
    );
    observation.image_output = !observation.image_outputs.is_empty();
    observation.completed_has_result = value
        .pointer("/response/output")
        .or_else(|| value.get("output"))
        .and_then(Value::as_array)
        .is_some_and(|v| !v.is_empty())
        || value
            .pointer("/response/candidates")
            .or_else(|| value.get("candidates"))
            .and_then(Value::as_array)
            .is_some_and(|v| !v.is_empty())
        || value
            .pointer("/response/usage")
            .is_some_and(Value::is_object)
        || value.get("usage").is_some_and(Value::is_object)
        || value
            .pointer("/response/usageMetadata")
            .is_some_and(Value::is_object)
        || value.get("usageMetadata").is_some_and(Value::is_object)
        || value.pointer("/response/error").is_some()
        || value.get("error").is_some();
    let empty_block = || {
        let Some(block) = value.get("content_block") else {
            return true;
        };
        match block.get("type").and_then(Value::as_str) {
            Some("text" | "thinking" | "redacted_thinking") => !block
                .get("text")
                .or_else(|| block.get("thinking"))
                .and_then(Value::as_str)
                .is_some_and(|text| !text.is_empty()),
            Some(_) => false,
            None => true,
        }
    };
    observation.pre_output_kind = match protocol {
        ObservationProtocol::Messages => {
            if observation.is_failure_event() {
                PreOutputKind::Failure
            } else {
                match kind {
                    Some("ping" | "message_start" | "") | None => PreOutputKind::Wait,
                    Some("content_block_start") if empty_block() => PreOutputKind::Wait,
                    Some("error") => PreOutputKind::Failure,
                    _ => PreOutputKind::Release,
                }
            }
        }
        ObservationProtocol::Responses => {
            if observation.is_failure_event() {
                PreOutputKind::Failure
            } else {
                match responses_event {
                    Some(ResponsesStreamEventKind::Terminal(
                        ResponsesTerminalEvent::Completed | ResponsesTerminalEvent::Done,
                    )) => PreOutputKind::Completed,
                    Some(
                        ResponsesStreamEventKind::Terminal(ResponsesTerminalEvent::Failed)
                        | ResponsesStreamEventKind::Error,
                    ) => PreOutputKind::Failure,
                    Some(ResponsesStreamEventKind::Terminal(
                        ResponsesTerminalEvent::Incomplete | ResponsesTerminalEvent::Cancelled,
                    )) => PreOutputKind::Release,
                    Some(
                        ResponsesStreamEventKind::ResponseCreated
                        | ResponsesStreamEventKind::ResponseQueued
                        | ResponsesStreamEventKind::ResponseInProgress,
                    )
                    | None => PreOutputKind::Wait,
                    _ => match kind.map(str::trim) {
                        Some("response.interrupt.accepted" | "response.interrupt.failed") => {
                            PreOutputKind::Release
                        }
                        Some(
                            "response.metadata"
                            | "codex.response.metadata"
                            | "codex.rate_limits"
                            | "responsesapi.websocket_timing"
                            | "ping",
                        ) => PreOutputKind::Wait,
                        _ => PreOutputKind::Release,
                    },
                }
            }
        }
        ObservationProtocol::Chat => {
            if observation.error.is_some() || observation.is_failure_event() {
                PreOutputKind::Failure
            } else if value
                .get("choices")
                .and_then(Value::as_array)
                .is_some_and(|choices| {
                    choices.iter().any(|choice| {
                        choice["finish_reason"]
                            .as_str()
                            .is_some_and(|reason| !reason.is_empty())
                            || choice
                                .get("text")
                                .and_then(Value::as_str)
                                .is_some_and(|text| !text.is_empty())
                            || choice
                                .get("delta")
                                .and_then(Value::as_object)
                                .is_some_and(|delta| {
                                    delta
                                        .get("content")
                                        .and_then(Value::as_str)
                                        .is_some_and(|text| !text.is_empty())
                                        || delta
                                            .get("reasoning_content")
                                            .or_else(|| delta.get("reasoning"))
                                            .and_then(Value::as_str)
                                            .is_some_and(|text| !text.is_empty())
                                        || delta
                                            .get("refusal")
                                            .and_then(Value::as_str)
                                            .is_some_and(|text| !text.is_empty())
                                        || delta
                                            .get("tool_calls")
                                            .and_then(Value::as_array)
                                            .is_some_and(|calls| !calls.is_empty())
                                        || delta.get("function_call").is_some_and(Value::is_object)
                                })
                    })
                })
            {
                PreOutputKind::Release
            } else {
                PreOutputKind::Wait
            }
        }
        ObservationProtocol::Antigravity | ObservationProtocol::Google => {
            let root = value.get("response").unwrap_or(value);
            if observation.error.is_some() || observation.is_failure_event() {
                PreOutputKind::Failure
            } else if root
                .get("candidates")
                .and_then(Value::as_array)
                .is_some_and(|candidates| {
                    candidates.iter().any(|candidate| {
                        candidate["finishReason"].as_str().is_some_and(|v| {
                            !v.is_empty() && !GEMINI_UNSPECIFIED_FINISH_REASONS.contains(&v)
                        }) || candidate
                            .pointer("/content/parts")
                            .and_then(Value::as_array)
                            .is_some_and(|parts| !parts.is_empty())
                    })
                })
                || root.pointer("/promptFeedback/blockReason").is_some()
            {
                PreOutputKind::Release
            } else {
                PreOutputKind::Wait
            }
        }
        ObservationProtocol::GoogleInteractions => {
            if observation.error.is_some() || observation.is_failure_event() {
                PreOutputKind::Failure
            } else {
                match kind.map(str::trim) {
                    Some("interaction.complete") => PreOutputKind::Completed,
                    Some("error") => PreOutputKind::Failure,
                    Some("interaction.start" | "interaction.in_progress" | "ping" | "") => {
                        PreOutputKind::Wait
                    }
                    _ => PreOutputKind::Release,
                }
            }
        }
        ObservationProtocol::OpenAiAudio => {
            if observation.error.is_some() || observation.is_failure_event() {
                PreOutputKind::Failure
            } else {
                match kind.map(str::trim) {
                    Some("speech.audio.done" | "transcript.text.done") => PreOutputKind::Completed,
                    Some("error") => PreOutputKind::Failure,
                    _ => PreOutputKind::Release,
                }
            }
        }
        ObservationProtocol::OpenAiFiles | ObservationProtocol::Other => PreOutputKind::Release,
    };
    observation.pre_output_wait = observation.pre_output_kind == PreOutputKind::Wait;
    observation.semantic = observation.pre_output_kind == PreOutputKind::Release;
    observation
}
pub(super) fn observe_body(protocol: ObservationProtocol, body: &str) -> BodyObservation {
    let values: Vec<(Value, Option<String>)> = serde_json::from_str::<Value>(body)
        .map(|v| match v {
            Value::Array(items) => items.into_iter().map(|item| (item, None)).collect(),
            other => vec![(other, None)],
        })
        .unwrap_or_else(|_| {
            sse_data_payloads(body)
                .filter_map(|data| {
                    serde_json::from_str::<Value>(&data)
                        .ok()
                        .map(|v| (v, Some(data)))
                })
                .collect()
        });
    let mut result = BodyObservation::default();
    for (value, raw_frame) in values {
        let event = observe_event(protocol, &value);
        // Buffered HTTP Responses have a direct response envelope without an
        // event type; SSE bodies carry the same raw response snapshots as WS.
        // Item/tool/event identifiers never stand in for a response identity.
        if event.response_snapshot
            && event.response_id.is_some()
            && (result.response_id.is_none()
                || event.response_terminal
                || event.terminal.is_some())
        {
            result.response_id = event.response_id.clone();
        }
        if let Some(usage) = event.usage.and_then(|v| v.as_object().cloned()) {
            merge_usage_fields(
                result
                    .usage
                    .get_or_insert_with(|| json!({}))
                    .as_object_mut()
                    .expect("usage object"),
                &usage,
            );
        }
        if event.model.model.is_some() && (result.model.is_none() || event.model.model_terminal) {
            result.model = event.model.model;
        }
        if event.service_tier.is_some() {
            result.service_tier = event.service_tier;
        }
        if event.speed.is_some() {
            result.speed = event.speed;
        }
        result.searches.extend(event.searches);
        for (identity, image_value) in event.image_outputs {
            match (
                result.image_outputs.get_mut(&identity),
                image_value.as_object(),
            ) {
                (Some(Value::Object(current)), Some(update)) => {
                    merge_usage_fields(current, update);
                }
                _ => {
                    result.image_outputs.insert(identity, image_value);
                }
            }
        }
        result.image_metadata.extend(event.image_metadata);
        if let Some(terminal) = event.terminal {
            if result
                .terminal
                .as_ref()
                .is_none_or(|previous| previous.status == UsageReceiptOutcomeStatus::Completed)
                || terminal.status != UsageReceiptOutcomeStatus::Completed
            {
                if terminal.error || event.error.is_some() || event.is_error_event {
                    result.terminal_error_payload = raw_frame.or_else(|| Some(body.to_string()));
                }
                result.terminal = Some(terminal);
            }
        }
    }
    if result.usage.is_some() {
        result.usage_format = Some(protocol.usage_format().as_str().into());
    }
    result
}
fn sse_data_payloads(body: &str) -> impl Iterator<Item = String> + '_ {
    let mut data = Vec::new();
    // SSE permits CR, LF and CRLF, multiline data and a BOM on the first line.
    body.strip_prefix('\u{feff}')
        .unwrap_or(body)
        .split_inclusive(['\r', '\n'])
        .scan(false, |after_cr, segment| {
            let skip = *after_cr && segment == "\n";
            *after_cr = segment.ends_with('\r');
            Some((skip, segment.trim_end_matches(['\r', '\n'])))
        })
        .filter_map(|(skip, line)| (!skip).then_some(line))
        .chain(std::iter::once(""))
        .filter_map(move |line| {
            if line.is_empty() {
                let payload = std::mem::take(&mut data).join("\n");
                return (!payload.is_empty() && payload != "[DONE]").then_some(payload);
            }
            if line == "data" {
                data.push("");
            } else if let Some(value) = line.strip_prefix("data:") {
                data.push(value.strip_prefix(' ').unwrap_or(value));
            }
            None
        })
}

fn observe_images(
    protocol: ObservationProtocol,
    value: &Value,
    direct: bool,
    outputs: &mut BTreeMap<String, Value>,
    metadata: &mut Map<String, Value>,
) {
    {
        let root = value.get("response").unwrap_or(value);
        if let Some(data) = root.get("data").and_then(Value::as_array) {
            for (index, item) in data.iter().enumerate() {
                if item
                    .get("b64_json")
                    .or_else(|| item.get("url"))
                    .and_then(Value::as_str)
                    .is_some_and(|v| !v.is_empty())
                {
                    let identity = format!("data:{index}");
                    record_image_output(outputs, identity, item, root);
                    image_output_metadata(item, metadata);
                }
            }
        }
        if let Some(output) = root.get("output").and_then(Value::as_array) {
            for item in output {
                if item
                    .get("type")
                    .and_then(Value::as_str)
                    .map(ResponsesItemKind::parse)
                    == Some(ResponsesItemKind::ImageGenerationCall)
                    && item["result"].as_str().is_some_and(|v| !v.is_empty())
                {
                    let identity = image_output_identity(item, "result");
                    record_image_output(outputs, identity, item, root);
                    image_output_metadata(item, metadata);
                }
            }
        }
        if value
            .get("type")
            .and_then(Value::as_str)
            .and_then(ResponsesStreamEventKind::parse)
            == Some(ResponsesStreamEventKind::OutputItemDone)
        {
            let item = &value["item"];
            if item
                .get("type")
                .and_then(Value::as_str)
                .map(ResponsesItemKind::parse)
                == Some(ResponsesItemKind::ImageGenerationCall)
                && item["result"].as_str().is_some_and(|v| !v.is_empty())
            {
                let identity = image_output_identity(item, "result");
                record_image_output(outputs, identity, item, root);
                image_output_metadata(item, metadata);
            }
        }
        if matches!(
            value["type"].as_str(),
            Some("image_generation.completed" | "image_edit.completed")
        ) && value["b64_json"].as_str().is_some_and(|v| !v.is_empty())
        {
            let identity = image_output_identity(value, "b64_json");
            record_image_output(outputs, identity, value, root);
            image_output_metadata(value, metadata);
        }
        if direct {
            image_output_metadata(root, metadata);
        }
        // Google Gemini generated images in candidates[].content.parts[].inlineData
        if matches!(
            protocol,
            ObservationProtocol::Google | ObservationProtocol::Antigravity
        ) && let Some(candidates) = root.get("candidates").and_then(Value::as_array)
        {
            let gemini_model = root
                .get("modelVersion")
                .or_else(|| root.get("model"))
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty());
            for candidate in candidates {
                if let Some(parts) = candidate.pointer("/content/parts").and_then(Value::as_array) {
                    for part in parts {
                        if let Some(inline) = part
                            .get("inlineData")
                            .or_else(|| part.get("inline_data"))
                        {
                            let mime = inline
                                .get("mimeType")
                                .or_else(|| inline.get("mime_type"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let data = inline
                                .get("data")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            if mime.to_ascii_lowercase().starts_with("image/") && !data.is_empty() {
                                use sha2::{Digest, Sha256};
                                let identity =
                                    format!("gemini-inline:{:x}", Sha256::digest(data.as_bytes()));
                                let mut synthetic = json!({ "b64_json": data });
                                if let Some(model) = gemini_model {
                                    synthetic["model"] = json!(model);
                                }
                                record_image_output(outputs, identity, &synthetic, root);
                                if let Some(model) = gemini_model {
                                    metadata
                                        .entry("actualModel".to_string())
                                        .or_insert_with(|| json!(model));
                                }
                            }
                        }
                    }
                }
            }
        }
        // Google Interactions generated images in outputs[] / interaction.outputs[] / delta / output_image
        if protocol == ObservationProtocol::GoogleInteractions {
            for interaction_root in [
                Some(root),
                root.get("interaction"),
                value.get("interaction"),
            ]
            .into_iter()
            .flatten()
            {
                if let Some(items) = interaction_root.get("outputs").and_then(Value::as_array) {
                    for (index, item) in items.iter().enumerate() {
                        observe_interaction_image_item(
                            item,
                            index,
                            interaction_root,
                            false,
                            outputs,
                            metadata,
                        );
                    }
                }
                if let Some(output_image) = interaction_root.get("output_image") {
                    observe_interaction_image_item(
                        output_image,
                        0,
                        interaction_root,
                        true,
                        outputs,
                        metadata,
                    );
                }
            }
            if let Some(delta) = value.get("delta") {
                observe_interaction_image_item(delta, 0, root, false, outputs, metadata);
            }
        }
    }
}

fn observe_interaction_image_item(
    item: &Value,
    index: usize,
    root: &Value,
    allow_bare_string: bool,
    outputs: &mut BTreeMap<String, Value>,
    metadata: &mut Map<String, Value>,
) {
    let item_type = item.get("type").and_then(Value::as_str);
    let is_image_item = item.is_object()
        && (matches!(item_type, Some("image" | "output_image"))
            || item
                .get("mime_type")
                .or_else(|| item.get("mimeType"))
                .and_then(Value::as_str)
                .is_some_and(|mime| mime.to_ascii_lowercase().starts_with("image/")));
    if !is_image_item && !(allow_bare_string && item.as_str().is_some()) {
        return;
    }
    let interaction_model = item
        .get("model")
        .or_else(|| root.get("model"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty());
    let data = if allow_bare_string {
        item.as_str()
    } else {
        None
    }
    .or_else(|| item.get("data").and_then(Value::as_str))
    .or_else(|| item.get("b64_json").and_then(Value::as_str))
    .or_else(|| item.pointer("/image/data").and_then(Value::as_str))
    .or_else(|| item.get("uri").and_then(Value::as_str))
    .or_else(|| item.get("url").and_then(Value::as_str));
    let Some(data) = data.filter(|value| !value.is_empty()) else {
        if matches!(item_type, Some("image" | "output_image")) {
            let identity = item
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("interaction-image:{index}"));
            record_image_output(outputs, identity, item, root);
            if let Some(model) = interaction_model {
                metadata
                    .entry("actualModel".to_string())
                    .or_insert_with(|| json!(model));
            }
        }
        return;
    };
    use sha2::{Digest, Sha256};
    let identity = item
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("interaction-image:{:x}", Sha256::digest(data.as_bytes())));
    let mut synthetic = json!({ "b64_json": data });
    if let Some(model) = interaction_model {
        synthetic["model"] = json!(model);
    }
    record_image_output(outputs, identity, &synthetic, root);
    if let Some(model) = interaction_model {
        metadata
            .entry("actualModel".to_string())
            .or_insert_with(|| json!(model));
    }
}

fn record_image_output(
    outputs: &mut std::collections::BTreeMap<String, Value>,
    identity: String,
    item: &Value,
    root: &Value,
) {
    let next = image_output_dimensions(item, root);
    let previous = outputs.entry(identity).or_insert_with(|| json!({}));
    if let (Some(previous), Some(next)) = (previous.as_object_mut(), next.as_object()) {
        previous.extend(next.clone());
    }
}

fn image_output_dimensions(item: &Value, root: &Value) -> Value {
    let mut output = json!({});
    use base64::Engine as _;
    let measured = item
        .get("b64_json")
        .or_else(|| item.get("result"))
        .and_then(Value::as_str)
        .and_then(|encoded| {
            base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .ok()
        })
        .and_then(|bytes| imagesize::blob_size(&bytes).ok())
        .map(|size| (size.width as u64, size.height as u64));
    let reported = item
        .get("size")
        .or_else(|| root.get("size"))
        .and_then(Value::as_str)
        .and_then(|size| {
            let (w, h) = size.split_once('x')?;
            Some((w.parse::<u64>().ok()?, h.parse::<u64>().ok()?))
        });
    if let Some((width, height)) = measured.or(reported).filter(|(w, h)| *w > 0 && *h > 0) {
        output["width"] = json!(width);
        output["height"] = json!(height);
    }
    if item["usage"].is_object() {
        output["generationUsage"] = item["usage"].clone();
    }
    if item["model"].is_string() {
        output["model"] = item["model"].clone();
    }
    output
}

fn image_output_identity(item: &Value, field: &str) -> String {
    use sha2::{Digest, Sha256};
    if let Some(index) = item.get("image_index").and_then(Value::as_u64) {
        return format!("image-index:{index}");
    }
    item.get("id")
        .or_else(|| item.get("generation_id"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            format!(
                "{:x}",
                Sha256::digest(item[field].as_str().unwrap_or_default().as_bytes())
            )
        })
}

fn image_output_metadata(source: &Value, metadata: &mut Map<String, Value>) {
    for (field, target) in [
        ("model", "actualModel"),
        ("size", "actualSize"),
        ("quality", "actualQuality"),
        ("background", "actualBackground"),
        ("output_format", "actualOutputFormat"),
    ] {
        if let Some(value) = source
            .get(field)
            .filter(|value| value.as_str().is_some_and(|value| !value.is_empty()))
        {
            metadata.insert(target.to_string(), value.clone());
        }
    }
    if source["usage"].is_object() {
        metadata.insert("generationUsage".to_string(), source["usage"].clone());
    }
}
