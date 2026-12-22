use crate::domain::completion_ingress::*;
use crate::domain::completion_request::{CompletionRequest, PreparedCompletionContent};
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use primerouter_compat_contract::source::SourceText;
use primerouter_public_api::RequestJson;

pub(crate) fn public_ingress_error(
    operation: &'static str,
    error: primerouter_public_api::PublicRequestValidationError,
) -> AttestedWorkerError {
    let status = AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid;
    AttestedWorkerError::runtime_cause(
        status,
        operation,
        primerouter_error_contract::ErrorCause::typed(error.bind(status)),
    )
}

pub(crate) struct PublicIngressErrorCatalog;
impl primerouter_error_contract::ErrorCatalog for PublicIngressErrorCatalog {
    const DEFINITIONS: &'static [primerouter_error_contract::ErrorDefinition] = &[];
    const REFERENCES: &'static [primerouter_error_contract::ErrorDefinition] =
        &[primerouter_error_contract::ErrorDefinition {
            status: AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid
                .descriptor_value(),
            params: primerouter_public_api::PUBLIC_REQUEST_DIAGNOSTIC_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        }];
}
const _: &[primerouter_error_contract::ErrorDefinition] =
    <PublicIngressErrorCatalog as primerouter_error_contract::ErrorCatalog>::REFERENCES;

fn validate_ingress_request(
    operation: AttestedWorkerProviderEndpoint,
    body: &RequestJson<'_>,
    raw_body: SourceText,
    contract: std::sync::Arc<primerouter_public_api::PublicProtocolContract>,
) -> AttestedWorkerResult<crate::domain::completion_admission::PublicRequestAdmission> {
    contract
        .validate_envelope_projection(operation.wire_name(), body)
        .map_err(|error| public_ingress_error("admit encrypted completion request", error))?;
    crate::domain::completion_admission::PublicRequestAdmission::from_projection(
        operation, body, raw_body,
    )
}

pub(crate) fn bind_request(
    mut request: CompletionRequest,
) -> AttestedWorkerResult<CompletionRequest> {
    if !request.cpa_passthrough() {
        request = super::compatibility::bind_request(request)?;
    }
    // Check the decrypted text before Value parsing or history projection can
    // collapse conflicting duplicate top-level model fields.
    if let Some(body) = request.source().body_json.as_ref() {
        primerouter_public_api::validate_raw_json_model_binding(body, request.model()).map_err(
            |error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::CompletionStartModelMismatch,
                    "validate decrypted raw JSON model binding",
                    error,
                )
            },
        )?;
    }
    if matches!(
        request.inbound_operation(),
        AttestedWorkerProviderEndpoint::OpenAiImagesGenerations
            | AttestedWorkerProviderEndpoint::OpenAiImagesEdits
    ) {
        if let Some(body) = request.wire.body_json.as_ref() {
            let body = RequestJson::parse_source(body)
                .map_err(|error| invalid(format!("Images request is invalid JSON: {error}")))?;
            request
                .public_contract
                .validate_envelope_projection(request.inbound_operation().wire_name(), &body)
                .map_err(|error| public_ingress_error("admit image request", error))?;
            if body
                .get("model")
                .and_then(|value| value.as_str())
                .as_deref()
                != Some(request.model().as_str())
            {
                return Err(invalid("Images model does not match the exact route model"));
            }
            validate_image_prompt_projection(&body)?;
            validate_image_permission_projection(
                &body,
                request.model(),
                request.request_fingerprint.as_ref(),
            )?;
            request.client_response_stream = body
                .get("stream")
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
        }
        return Ok(request);
    }
    if request.inbound_operation() == AttestedWorkerProviderEndpoint::OpenAiCompletions {
        let raw_body = request
            .wire
            .body_json
            .clone()
            .ok_or_else(|| invalid("Completions request body is missing"))?;
        let body = RequestJson::parse_source(&raw_body).map_err(|error| {
            invalid(format!("Completions request body is invalid JSON: {error}"))
        })?;
        let admitted = validate_ingress_request(
            request.inbound_operation(),
            &body,
            raw_body.clone(),
            request.public_contract.clone(),
        )?;
        if request.model().as_str() != admitted.model() {
            return Err(invalid(
                "Completions model does not match the selected route",
            ));
        }
        request.client_response_stream = admitted.stream();
        request.admitted_public_request = Some(admitted);
        request.wire.body_json = Some(raw_body);
        return Ok(request);
    }
    if !matches!(
        request.inbound_operation(),
        AttestedWorkerProviderEndpoint::OpenAiResponses
            | AttestedWorkerProviderEndpoint::OpenAiChatCompletions
            | AttestedWorkerProviderEndpoint::ClaudeMessages
    ) {
        return Ok(request);
    }
    let raw_body = request
        .wire
        .body_json
        .clone()
        .ok_or_else(|| invalid("completion JSON missing"))?;
    let body = RequestJson::parse_source(&raw_body).map_err(|error| invalid(error.to_string()))?;
    if request.inbound_operation() == AttestedWorkerProviderEndpoint::OpenAiResponses {
        let mut has_image_tool = false;
        if let Some(tools) = body.get("tools").and_then(|value| value.array()) {
            for tool in tools.iter().filter(|tool| {
                tool.get("type").and_then(|value| value.as_str()).as_deref()
                    == Some("image_generation")
            }) {
                has_image_tool = true;
                validate_image_permission_projection(
                    tool,
                    "gpt-image-2",
                    request.request_fingerprint.as_ref(),
                )?;
            }
        }
        let image_choice = body.get("tool_choice").is_some_and(|choice| {
            choice.as_str().as_deref() == Some("image_generation")
                || choice
                    .get("type")
                    .and_then(|value| value.as_str())
                    .as_deref()
                    == Some("image_generation")
        });
        if image_choice && !has_image_tool {
            validate_image_permission_projection(
                &RequestJson::parse("{}").expect("empty image selector object"),
                "gpt-image-2",
                request.request_fingerprint.as_ref(),
            )?;
        }
    }
    let admitted = validate_ingress_request(
        request.inbound_operation(),
        &body,
        raw_body.clone(),
        request.public_contract.clone(),
    )?;
    if admitted.model() != request.model().as_str() {
        return Err(invalid(
            "original request model does not match the exact route model",
        ));
    }
    request.client_response_stream = admitted.stream();
    request.admitted_public_request = Some(admitted);
    validate_bound_reasoning_effort(&request.reasoning_effort)?;
    if !request.cpa_passthrough() {
        validate_native_api_scope(&request, &body)?;
    }
    drop(body);
    request.wire.body_json = Some(raw_body);
    Ok(request)
}

fn invalid(message: impl Into<String>) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
        "admit encrypted completion request",
        message.into(),
    )
}

/// The body of a Responses WebSocket message: the message itself, or the object it carries as
/// `response`. It is a part of the message text, so no copy is made.
pub(crate) fn realtime_body<'a>(message: &'a str, json: &RequestJson<'a>) -> &'a str {
    json.get("response")
        .filter(|value| value.is_object())
        .map(|value| match value.raw_text() {
            std::borrow::Cow::Borrowed(text) => text,
            std::borrow::Cow::Owned(_) => {
                unreachable!("realtime_body reads the original frame text")
            }
        })
        .unwrap_or(message)
}

/// Where `part`, a part of `message`, begins.
pub(crate) fn offset_in(message: &str, part: &str) -> usize {
    part.as_ptr() as usize - message.as_ptr() as usize
}

pub(crate) fn prepare_attempt(
    mut attempt: crate::domain::completion_pipeline::AccountAttempt,
) -> AttestedWorkerResult<crate::domain::completion_pipeline::AccountAttempt> {
    // Preparation works on a local content draft. Directory mapping and session
    // continuity now execute inside ABI v1 `request.compile`.
    let mut draft = attempt.take_content_draft();
    if draft.admitted_public_request.is_none()
        && matches!(
            draft.inbound_operation(),
            AttestedWorkerProviderEndpoint::OpenAiResponses
                | AttestedWorkerProviderEndpoint::OpenAiChatCompletions
                | AttestedWorkerProviderEndpoint::ClaudeMessages
        )
    {
        draft = bind_request(draft)?;
    }
    Ok(attempt.with_prepared_content(PreparedCompletionContent::from_draft(draft)))
}
