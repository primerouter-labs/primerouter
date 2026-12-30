use super::{
    InboundOperation, RequestCharacteristic, UserClientApiStatus, UserClientError, UserClientResult,
};
use crate::ports::response_store::ResponseHistoryReader;
use primerouter_core::responses_websocket::{
    ResponsesItemKind, ResponsesMessageRole, ToolOutputKind,
};
use primerouter_public_api::PublicCompletionEndpoint;
use serde_json::Value;
use std::collections::BTreeSet;

pub(crate) struct CompletionRouteHints {
    pub(crate) request_characteristics: Vec<RequestCharacteristic>,
    pub(crate) reasoning_effort: Option<String>,
}

pub(crate) fn admit_completion_request(
    operation: InboundOperation,
    body: &Value,
    contract: std::sync::Arc<primerouter_public_api::PublicProtocolContract>,
) -> UserClientResult<()> {
    let endpoint = match operation {
        InboundOperation::OpenAiResponses => PublicCompletionEndpoint::Responses,
        InboundOperation::OpenAiChatCompletions => PublicCompletionEndpoint::ChatCompletions,
        InboundOperation::ClaudeMessages => PublicCompletionEndpoint::ClaudeMessages,
        InboundOperation::OpenAiCompletions => PublicCompletionEndpoint::Completions,
        _ => return Ok(()),
    };
    primerouter_public_api::admit_public_request_with_contract(endpoint, body, contract)
        .map(|_| ())
        .map_err(crate::application::provider_api::public_request_error)
}

pub(crate) fn completion_route_hints_with_history(
    operation: InboundOperation,
    body: &Value,
    response_reader: Option<&dyn ResponseHistoryReader>,
) -> UserClientResult<CompletionRouteHints> {
    let object = body.as_object().ok_or_else(|| {
        UserClientError::new(
            UserClientApiStatus::RequestBodyObjectRequired,
            "completion request body must be a JSON object",
        )
    })?;
    let reasoning_effort = requested_reasoning_effort(operation, body)?;
    let mut request_characteristics = Vec::new();
    if operation == InboundOperation::OpenAiResponses {
        let mut has_image_generation = object
            .get("tools")
            .and_then(Value::as_array)
            .is_some_and(|tools| tools.iter().any(tool_uses_image_generation));
        let mut has_compaction = false;
        scan_responses_conversation_characteristics(
            body,
            response_reader,
            &mut BTreeSet::new(),
            &mut has_image_generation,
            &mut has_compaction,
        );
        if has_image_generation {
            request_characteristics.push(RequestCharacteristic::ImageGeneration);
        }
        if has_compaction {
            request_characteristics.push(RequestCharacteristic::Compaction);
        }
    }
    Ok(CompletionRouteHints {
        request_characteristics,
        reasoning_effort,
    })
}

fn scan_responses_conversation_characteristics(
    request_body: &Value,
    response_reader: Option<&dyn ResponseHistoryReader>,
    visited: &mut BTreeSet<String>,
    has_image_generation: &mut bool,
    has_compaction: &mut bool,
) {
    if *has_image_generation && *has_compaction {
        return;
    }
    if let Some(items) = request_body.get("input").and_then(Value::as_array) {
        for item in items {
            if !*has_image_generation && item_uses_image_generation(item) {
                *has_image_generation = true;
            }
            if !*has_compaction && item_uses_compaction(item) {
                *has_compaction = true;
            }
            if *has_image_generation && *has_compaction {
                return;
            }
            if item
                .get("type")
                .and_then(Value::as_str)
                .map(ResponsesItemKind::parse)
                == Some(ResponsesItemKind::ItemReference)
                && let Some(id) = item.get("id").and_then(Value::as_str)
                && let Some(record) =
                    response_reader.and_then(|reader| reader.response_for_item(id))
            {
                for output in &record.output {
                    if output.get("id").and_then(Value::as_str) == Some(id) {
                        if !*has_image_generation && item_uses_image_generation(output) {
                            *has_image_generation = true;
                        }
                        if !*has_compaction && item_uses_compaction(output) {
                            *has_compaction = true;
                        }
                        if *has_image_generation && *has_compaction {
                            return;
                        }
                    }
                }
            }
        }
    }
    if let Some(id) = request_body
        .get("previous_response_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        && visited.insert(id.to_string())
        && let Some(record) = response_reader.and_then(|reader| reader.get(id))
    {
        for output in &record.output {
            if !*has_image_generation && item_uses_image_generation(output) {
                *has_image_generation = true;
            }
            if !*has_compaction && item_uses_compaction(output) {
                *has_compaction = true;
            }
            if *has_image_generation && *has_compaction {
                return;
            }
        }
        scan_responses_conversation_characteristics(
            &record.request_body,
            response_reader,
            visited,
            has_image_generation,
            has_compaction,
        );
    }
}

pub(crate) fn requested_reasoning_effort(
    operation: InboundOperation,
    body: &Value,
) -> UserClientResult<Option<String>> {
    let Some(object) = body.as_object() else {
        return Err(UserClientError::new(
            UserClientApiStatus::RequestBodyObjectRequired,
            "completion request body must be a JSON object",
        ));
    };
    let value = match operation {
        InboundOperation::OpenAiResponses
        | InboundOperation::OpenAiResponsesWebsocket
        | InboundOperation::OpenAiResponsesInputTokens
        | InboundOperation::OpenAiAlphaSearch => object
            .get("reasoning")
            .and_then(Value::as_object)
            .and_then(|reasoning| reasoning.get("effort")),
        InboundOperation::OpenAiChatCompletions => object.get("reasoning_effort").or_else(|| {
            object
                .get("reasoning")
                .and_then(Value::as_object)
                .and_then(|reasoning| reasoning.get("effort"))
        }),
        InboundOperation::ClaudeMessages | InboundOperation::ClaudeCountTokens => object
            .get("output_config")
            .and_then(Value::as_object)
            .and_then(|output| output.get("effort")),
        _ => None,
    };
    parse_reasoning_effort_value(value)
}

pub(crate) fn expansion_reasoning_effort(
    operation: InboundOperation,
    body: &Value,
) -> UserClientResult<Option<String>> {
    if let Some(effort) = requested_reasoning_effort(operation, body)? {
        return Ok(Some(effort));
    }
    if matches!(
        operation,
        InboundOperation::ClaudeMessages | InboundOperation::ClaudeCountTokens
    ) {
        let Some(object) = body.as_object() else {
            return Ok(None);
        };
        let fallback = object
            .get("reasoning")
            .and_then(Value::as_object)
            .and_then(|reasoning| reasoning.get("effort"));
        return parse_reasoning_effort_value(fallback);
    }
    Ok(None)
}

pub(crate) fn expand_request_model_in_body(
    config: &crate::domain::client_config::ClientServiceConfig,
    operation: InboundOperation,
    value: &mut Value,
) -> UserClientResult<String> {
    let mut mutated = false;
    expand_request_model_in_body_tracking(config, operation, value, &mut mutated)
}

pub(crate) fn extract_referenced_file_ids(body: &Value) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut ids = Vec::new();
    collect_referenced_file_ids(body, &mut seen, &mut ids);
    ids
}

fn collect_referenced_file_ids(
    value: &Value,
    seen: &mut BTreeSet<String>,
    ids: &mut Vec<String>,
) {
    match value {
        Value::Object(map) => {
            if let Some(file_id) = map
                .get("file_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| id.starts_with("file-") && id.len() <= 128)
                && seen.insert(file_id.to_string())
            {
                ids.push(file_id.to_string());
            }
            for child in map.values() {
                collect_referenced_file_ids(child, seen, ids);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_referenced_file_ids(item, seen, ids);
            }
        }
        _ => {}
    }
}

pub(crate) fn expand_request_model_in_body_tracking(
    config: &crate::domain::client_config::ClientServiceConfig,
    operation: InboundOperation,
    value: &mut Value,
    body_mutated: &mut bool,
) -> UserClientResult<String> {
    if operation == InboundOperation::GoogleInteractions
        && value.get("model").is_none()
        && let Some(agent) = value
            .get("agent")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
    {
        return Ok(agent.to_string());
    }
    let requested = super::service::required_model_from_json(value)?.to_string();
    let effort = expansion_reasoning_effort(operation, value)?;
    let resolved = config.resolve_effort_variant_model(&requested, effort.as_deref())?;
    if resolved != requested
        && let Some(object) = value.as_object_mut()
    {
        object.insert("model".to_string(), Value::String(resolved.clone()));
        *body_mutated = true;
    }
    Ok(resolved)
}

const CODEX_TITLE_PROMPT_NEEDLE: &str = "your job is to provide a short title for a task";
const CLAUDE_USER_TITLE_PROMPT_NEEDLE: &str =
    "please write a 5-10 word title for the following conversation:";
const CLAUDE_SYSTEM_TITLE_PROMPT_NEEDLE: &str = "extract a 2-3 word title";

pub(crate) fn is_background_title_request(operation: InboundOperation, body: &Value) -> bool {
    match operation {
        InboundOperation::OpenAiResponses | InboundOperation::OpenAiResponsesWebsocket => {
            let source = body
                .get("response")
                .filter(|candidate| candidate.is_object())
                .unwrap_or(body);
            match source.get("input") {
                Some(Value::String(text)) => contains_ascii_ci(text, CODEX_TITLE_PROMPT_NEEDLE),
                Some(Value::Array(items)) => items.iter().any(|item| {
                    item.get("role")
                        .and_then(Value::as_str)
                        .map(ResponsesMessageRole::parse)
                        == Some(ResponsesMessageRole::User)
                        && content_contains_ascii_ci(item.get("content"), CODEX_TITLE_PROMPT_NEEDLE)
                }),
                _ => false,
            }
        }
        InboundOperation::ClaudeMessages => {
            let user_matches = body
                .get("messages")
                .and_then(Value::as_array)
                .is_some_and(|messages| {
                    messages.iter().any(|message| {
                        message
                            .get("role")
                            .and_then(Value::as_str)
                            .map(ResponsesMessageRole::parse)
                            == Some(ResponsesMessageRole::User)
                            && content_contains_ascii_ci(
                                message.get("content"),
                                CLAUDE_USER_TITLE_PROMPT_NEEDLE,
                            )
                    })
                });
            user_matches
                || content_contains_ascii_ci(body.get("system"), CLAUDE_SYSTEM_TITLE_PROMPT_NEEDLE)
        }
        _ => false,
    }
}

pub(crate) fn resolve_completion_request_model_in_body(
    config: &crate::domain::client_config::ClientServiceConfig,
    operation: InboundOperation,
    value: &mut Value,
) -> UserClientResult<String> {
    let mut mutated = false;
    resolve_completion_request_model_in_body_tracking(config, operation, value, &mut mutated)
}

pub(crate) fn resolve_completion_request_model_in_body_tracking(
    config: &crate::domain::client_config::ClientServiceConfig,
    operation: InboundOperation,
    value: &mut Value,
    body_mutated: &mut bool,
) -> UserClientResult<String> {
    let requested = super::service::required_model_from_json(value)?.to_string();
    let is_title = is_background_title_request(operation, value);
    if is_title
        && !config.catalog_contains_model_or_variant(&requested)
        && let Some(fallback) = config.resolve_title_fallback(Some(operation))
    {
        if let Some(object) = value.as_object_mut() {
            object.insert("model".to_string(), Value::String(fallback.model.clone()));
            downgrade_title_reasoning_in_body(operation, object, &fallback);
            *body_mutated = true;
        }
        tracing::debug!(
            requested_model = %requested,
            fallback_model = %fallback.model,
            operation = operation.as_wire_name(),
            "remapped disallowed background title request to fallback model"
        );
        return Ok(fallback.model);
    }

    let resolved = expand_request_model_in_body_tracking(config, operation, value, body_mutated)?;
    if !is_title
        && matches!(
            operation,
            InboundOperation::OpenAiResponses
                | InboundOperation::OpenAiResponsesWebsocket
                | InboundOperation::ClaudeMessages
                | InboundOperation::OpenAiChatCompletions
        )
    {
        config.record_last_conversation_model(&resolved);
    }
    Ok(resolved)
}

pub(crate) fn prepare_alpha_search_model_and_effort_tracking(
    config: &crate::domain::client_config::ClientServiceConfig,
    value: &mut Value,
    body_mutated: &mut bool,
) -> UserClientResult<(String, Option<String>)> {
    let requested = super::service::required_model_from_json(value)?.to_string();
    let mut effort = requested_reasoning_effort(InboundOperation::OpenAiAlphaSearch, value)?;
    let resolved = config.resolve_effort_variant_model_for_search(&requested, effort.as_deref());
    if resolved != requested
        && let Some(object) = value.as_object_mut()
    {
        object.insert("model".to_string(), Value::String(resolved.clone()));
        *body_mutated = true;
    }
    if let Some(current_effort) = effort.as_deref() {
        let is_openai = config
            .providers_for_model_or_variant(&resolved)
            .iter()
            .any(|provider| {
                primerouter_core::protocol::ProviderId::parse(provider)
                    == Some(primerouter_core::protocol::ProviderId::OpenAi)
            });
        let is_effort_variant =
            resolved != requested || config.effort_variant_group_for(&resolved).is_some();
        let effort_unsupported = config
            .reasoning_capability(
                &resolved,
                primerouter_core::protocol::operation::OPENAI_RESPONSES,
            )
            .is_some_and(|cap| {
                cap.supports_reasoning == Some(false)
                    || (cap.efforts_configured
                        && !cap
                            .supported_efforts
                            .iter()
                            .any(|supported| supported.eq_ignore_ascii_case(current_effort)))
            });
        if !is_openai || is_effort_variant || effort_unsupported {
            if let Some(object) = value.as_object_mut() {
                remove_nested_field(object, "reasoning", "effort");
                *body_mutated = true;
            }
            effort = None;
        }
    }
    Ok((resolved, effort))
}

fn downgrade_title_reasoning_in_body(
    operation: InboundOperation,
    object: &mut serde_json::Map<String, Value>,
    fallback: &crate::domain::client_config::TitleFallbackResolution,
) {
    match operation {
        InboundOperation::OpenAiResponses | InboundOperation::OpenAiResponsesWebsocket => {
            if fallback.is_effort_variant {
                remove_nested_field(object, "reasoning", "effort");
            } else if let Some(effort) = fallback.lowest_effort.as_deref() {
                set_nested_string(object, "reasoning", "effort", effort);
            } else {
                remove_nested_field(object, "reasoning", "effort");
            }
        }
        InboundOperation::ClaudeMessages => {
            object.remove("thinking");
            remove_nested_field(object, "reasoning", "effort");
            if fallback.is_effort_variant {
                remove_nested_field(object, "output_config", "effort");
            } else if let Some(effort) = fallback.lowest_effort.as_deref() {
                set_nested_string(object, "output_config", "effort", effort);
            } else {
                remove_nested_field(object, "output_config", "effort");
            }
        }
        _ => {}
    }
}

fn remove_nested_field(
    object: &mut serde_json::Map<String, Value>,
    parent: &str,
    child: &str,
) {
    let should_remove_parent = object
        .get_mut(parent)
        .and_then(Value::as_object_mut)
        .is_some_and(|nested| {
            nested.remove(child);
            nested.is_empty()
        });
    if should_remove_parent {
        object.remove(parent);
    }
}

fn set_nested_string(
    object: &mut serde_json::Map<String, Value>,
    parent: &str,
    child: &str,
    value: &str,
) {
    let entry = object
        .entry(parent.to_string())
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(serde_json::Map::new());
    }
    if let Some(nested) = entry.as_object_mut() {
        nested.insert(child.to_string(), Value::String(value.to_string()));
    }
}

fn contains_ascii_ci(haystack: &str, needle_lower: &str) -> bool {
    let needle = needle_lower.as_bytes();
    if needle.is_empty() {
        return true;
    }
    let hay = haystack.as_bytes();
    if hay.len() < needle.len() {
        return false;
    }
    let first = needle[0].to_ascii_lowercase();
    let first_upper = first.to_ascii_uppercase();
    let limit = hay.len() - needle.len();
    let mut index = 0;
    while index <= limit {
        let byte = hay[index];
        if (byte == first || byte == first_upper)
            && hay[index + 1..index + needle.len()]
                .iter()
                .zip(&needle[1..])
                .all(|(h, n)| h.to_ascii_lowercase() == n.to_ascii_lowercase())
        {
            return true;
        }
        index += 1;
    }
    false
}

fn content_contains_ascii_ci(content: Option<&Value>, needle_lower: &str) -> bool {
    match content {
        Some(Value::String(text)) => contains_ascii_ci(text, needle_lower),
        Some(Value::Array(parts)) => parts.iter().any(|part| {
            part.as_str()
                .is_some_and(|text| contains_ascii_ci(text, needle_lower))
                || part
                    .get("text")
                    .and_then(Value::as_str)
                    .is_some_and(|text| contains_ascii_ci(text, needle_lower))
        }),
        _ => false,
    }
}

fn parse_reasoning_effort_value(value: Option<&Value>) -> UserClientResult<Option<String>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let effort = value.as_str().map(str::trim).ok_or_else(|| {
        UserClientError::new(
            UserClientApiStatus::CompletionRouteHintInvalid,
            "completion reasoning effort must be a string",
        )
    })?;
    let effort = effort.to_ascii_lowercase();
    Ok((!effort.is_empty()).then_some(effort))
}

fn tool_uses_image_generation(tool: &Value) -> bool {
    let Some(object) = tool.as_object() else {
        return false;
    };
    match object.get("type").and_then(Value::as_str) {
        Some("image_generation") => true,
        Some("namespace") => object
            .get("tools")
            .and_then(Value::as_array)
            .is_some_and(|tools| tools.iter().any(tool_uses_image_generation)),
        _ => false,
    }
}

fn item_uses_image_generation(item: &Value) -> bool {
    let kind = item
        .get("type")
        .and_then(Value::as_str)
        .map(ResponsesItemKind::parse);
    let role = item
        .get("role")
        .and_then(Value::as_str)
        .map(ResponsesMessageRole::parse);
    (kind == Some(ResponsesItemKind::ToolOutput(ToolOutputKind::ToolSearchOutput))
        || (kind == Some(ResponsesItemKind::AdditionalTools)
            && role == Some(ResponsesMessageRole::Developer)))
        && item
            .get("tools")
            .and_then(Value::as_array)
            .is_some_and(|tools| tools.iter().any(tool_uses_image_generation))
}

fn item_uses_compaction(item: &Value) -> bool {
    matches!(
        item.get("type")
            .and_then(Value::as_str)
            .map(ResponsesItemKind::parse),
        Some(ResponsesItemKind::Compaction | ResponsesItemKind::CompactionTrigger)
    )
}
