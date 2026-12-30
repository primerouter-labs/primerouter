use crate::domain::completion_request::CompletionRequest;
use crate::domain::enclave_attested_worker::AttestedWorkerRequestCharacteristic;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use primerouter_core::CanonicalReasoningEffort;
use primerouter_public_api::RequestJson;
use serde_json::Value;

/// Read selectors frozen at admission, independently of route projections.
pub(crate) fn original_completion_intent(
    request: &CompletionRequest,
) -> AttestedWorkerResult<crate::domain::completion_admission::OriginalCompletionIntent> {
    if let Some(admitted) = request.admitted_public_request.as_ref() {
        return Ok(admitted.intent().clone());
    }
    let body = RequestJson::parse(
        request
            .source()
            .body_json
            .as_deref()
            .map(String::as_str)
            .unwrap_or("null"),
    )
    .map_err(|error| invalid(format!("invalid original completion JSON: {error}")))?;
    crate::domain::completion_admission::OriginalCompletionIntent::from_projection(
        request.inbound_operation(),
        &body,
    )
}

pub(crate) fn projected_reasoning_effort(
    operation: crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint,
    body: &RequestJson<'_>,
) -> AttestedWorkerResult<Option<CanonicalReasoningEffort>> {
    use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
    let value = match operation {
        AttestedWorkerProviderEndpoint::OpenAiResponses
        | AttestedWorkerProviderEndpoint::OpenAiAlphaSearch => body.pointer("/reasoning/effort"),
        AttestedWorkerProviderEndpoint::OpenAiChatCompletions => body
            .get("reasoning_effort")
            .or_else(|| body.pointer("/reasoning/effort")),
        AttestedWorkerProviderEndpoint::ClaudeMessages => body.pointer("/output_config/effort"),
        _ => None,
    };
    let value = value.map(|value| value.to_value());
    parse_reasoning_effort(value.as_ref())
}

fn parse_reasoning_effort(
    value: Option<&Value>,
) -> AttestedWorkerResult<Option<CanonicalReasoningEffort>> {
    // In particular, Claude thinking.type/budget_tokens are not effort values.
    // Absence remains None; the native string "none" remains an explicit effort.
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let value = value
        .as_str()
        .ok_or_else(|| invalid("original reasoning effort must be a string"))?
        .trim();
    if value.is_empty() {
        return Ok(None);
    }
    CanonicalReasoningEffort::parse(value)
        .map(Some)
        .ok_or_else(|| invalid("unsupported original reasoning effort"))
}

pub(crate) fn requested_completion_effort(
    request: &CompletionRequest,
) -> AttestedWorkerResult<Option<CanonicalReasoningEffort>> {
    Ok(original_completion_intent(request)?.effort)
}

pub(crate) fn validate_image_permission(
    body: &Value,
    fallback_model: &str,
    fingerprint: Option<&crate::domain::request_fingerprint::RequestFingerprintContext>,
) -> AttestedWorkerResult<()> {
    validate_image_permission_selectors(
        body.get("model").and_then(Value::as_str),
        body.get("size").and_then(Value::as_str),
        fallback_model,
        fingerprint,
    )
}

pub(crate) fn validate_image_permission_projection(
    body: &RequestJson<'_>,
    fallback_model: &str,
    fingerprint: Option<&crate::domain::request_fingerprint::RequestFingerprintContext>,
) -> AttestedWorkerResult<()> {
    let model = body.get("model").and_then(|value| value.as_str());
    let size = body.get("size").and_then(|value| value.as_str());
    validate_image_permission_selectors(
        model.as_deref(),
        size.as_deref(),
        fallback_model,
        fingerprint,
    )
}

fn validate_image_permission_selectors(
    model: Option<&str>,
    size: Option<&str>,
    fallback_model: &str,
    fingerprint: Option<&crate::domain::request_fingerprint::RequestFingerprintContext>,
) -> AttestedWorkerResult<()> {
    let Some(permissions) =
        fingerprint.and_then(|context| context.image_model_permissions.as_ref())
    else {
        return Ok(());
    };
    let model = model.unwrap_or(fallback_model);
    let size = size.unwrap_or("auto").to_ascii_lowercase();
    let allowed = |size: &str| {
        permissions
            .iter()
            .any(|permission| permission.model == model && permission.size == size)
    };
    let permitted = if size == "auto" {
        ["1k", "2k", "4k"].iter().all(|size| allowed(size))
    } else if let Some((width, height)) = size.split_once('x') {
        match (width.parse::<u32>(), height.parse::<u32>()) {
            (Ok(width), Ok(height)) if width > 0 && height > 0 => {
                allowed(match width.max(height) {
                    0..=1024 => "1k",
                    1025..=2048 => "2k",
                    _ => "4k",
                })
            }
            _ => false,
        }
    } else {
        allowed(&size)
    };
    if !permitted {
        return Err(invalid(
            "The platform API key does not allow this image model or size",
        ));
    }
    Ok(())
}

pub(crate) fn validate_image_prompt(body: &Value) -> AttestedWorkerResult<()> {
    validate_image_prompt_selector(body.get("prompt").and_then(Value::as_str))
}

pub(crate) fn validate_image_prompt_projection(body: &RequestJson<'_>) -> AttestedWorkerResult<()> {
    let prompt = body.get("prompt").and_then(|value| value.as_str());
    validate_image_prompt_selector(prompt.as_deref())
}

fn validate_image_prompt_selector(prompt: Option<&str>) -> AttestedWorkerResult<()> {
    let prompt = prompt
        .filter(|prompt| !prompt.trim().is_empty())
        .ok_or_else(|| invalid("Images prompt is required"))?;
    if prompt.chars().count() > 32_000 {
        return Err(invalid(
            "Images prompt exceeds the platform admission limit of 32000 characters",
        ));
    }
    Ok(())
}

pub(crate) fn reasoning_effort_adjustment(request: &CompletionRequest) -> Option<String> {
    // An omitted effort does not prove that a model lacks reasoning. Record only
    // the adjustment actually frozen by Relay for this route.
    let snapshot = request.reasoning_policy_snapshot().ok()??;
    snapshot
        .for_source(
            &request.selected_reasoning_source_key,
            request.channel_code()?,
        )
        .ok()?
        .bound_adjustment
        .clone()
}

pub(crate) fn validate_bound_reasoning_effort(effort: &str) -> AttestedWorkerResult<()> {
    use crate::domain::reasoning_policy::BoundReasoningEffort;
    match BoundReasoningEffort::parse(effort) {
        Some(BoundReasoningEffort::Unspecified | BoundReasoningEffort::Canonical(_)) => Ok(()),
        _ => Err(invalid(format!(
            "prepared route has unsupported reasoning effort {effort:?}"
        ))),
    }
}

fn invalid(message: impl Into<String>) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
        "admit encrypted completion request",
        message.into(),
    )
}

/// Public protocol facts used for admission without requiring WASM canonicalization.
pub(crate) fn public_request_characteristics(
    operation: crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint,
    body: &RequestJson<'_>,
) -> Vec<AttestedWorkerRequestCharacteristic> {
    use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
    if operation != AttestedWorkerProviderEndpoint::OpenAiResponses {
        return Vec::new();
    }
    fn image_tool(tool: &RequestJson<'_>) -> bool {
        match tool.get("type").and_then(|value| value.as_str()).as_deref() {
            Some("image_generation") => true,
            Some("namespace") => tool
                .get("tools")
                .and_then(|tools| tools.array())
                .is_some_and(|tools| tools.iter().any(image_tool)),
            _ => false,
        }
    }
    use primerouter_core::responses_websocket::{
        ResponsesItemKind, ResponsesMessageRole, ToolOutputKind,
    };
    let input = body.get("input").and_then(|value| value.array());
    let images = body
        .get("tools")
        .and_then(|value| value.array())
        .is_some_and(|tools| tools.iter().any(image_tool))
        || input.as_ref().is_some_and(|items| {
            items.iter().any(|item| {
                let kind = item
                    .get("type")
                    .and_then(|value| value.as_str())
                    .as_deref()
                    .map(ResponsesItemKind::parse);
                let role = item
                    .get("role")
                    .and_then(|value| value.as_str())
                    .as_deref()
                    .map(ResponsesMessageRole::parse);
                (kind == Some(ResponsesItemKind::ToolOutput(ToolOutputKind::ToolSearchOutput))
                    || (kind == Some(ResponsesItemKind::AdditionalTools)
                        && role == Some(ResponsesMessageRole::Developer)))
                    && item
                        .get("tools")
                        .and_then(|value| value.array())
                        .is_some_and(|tools| tools.iter().any(image_tool))
            })
        });
    let compaction = input.is_some_and(|items| {
        items.iter().any(|item| {
            matches!(
                item.get("type")
                    .and_then(|value| value.as_str())
                    .as_deref()
                    .map(ResponsesItemKind::parse),
                Some(ResponsesItemKind::Compaction | ResponsesItemKind::CompactionTrigger)
            )
        })
    });
    let mut result = Vec::new();
    if images {
        result.push(AttestedWorkerRequestCharacteristic::ImageGeneration);
    }
    if compaction {
        result.push(AttestedWorkerRequestCharacteristic::Compaction);
    }
    result
}

pub(crate) fn validate_native_api_scope(
    request: &CompletionRequest,
    body: &RequestJson<'_>,
) -> AttestedWorkerResult<()> {
    use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
    let mut derived = public_request_characteristics(request.inbound_operation(), body);
    let mut prepared = request.request_characteristics().clone();
    derived.sort_unstable();
    prepared.sort_unstable();
    if derived != prepared {
        return Err(invalid(
            "public request characteristics do not match the prepared route",
        ));
    }
    if let Some(effort) = projected_reasoning_effort(request.inbound_operation(), body)? {
        if request.inbound_operation() == AttestedWorkerProviderEndpoint::ClaudeMessages
            && matches!(
                effort,
                CanonicalReasoningEffort::None
                    | CanonicalReasoningEffort::Minimal
                    | CanonicalReasoningEffort::Disabled
            )
        {
            return Err(invalid("Claude does not accept this effort"));
        }
    }
    Ok(())
}
