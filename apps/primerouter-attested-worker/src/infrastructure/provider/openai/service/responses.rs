use super::*;
use crate::domain::completion_request::CompletionRequest;
use primerouter_compat_contract::request::{
    RecoverRetry, RecoverRetryInput, RetryRecoveryTrigger,
};

pub(super) fn required_source_body(request: &CompletionRequest) -> AttestedWorkerResult<SourceText> {
    request
        .wire
        .body_json
        .as_ref()
        .filter(|body| !body.skeleton().trim().is_empty())
        .cloned()
        .or_else(|| {
            request
                .source()
                .body_json
                .as_ref()
                .filter(|body| !body.trim().is_empty())
                .map(|body| SourceText::from(body.clone()))
        })
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionIngressJsonRequired,
                "read compiled upstream request",
                "compiled JSON request body is required",
            )
        })
}

pub(super) fn retry_openai_body_after_continuation_error_content(
    request: &CompletionRequest,
    channel: ChannelKind,
    status: u16,
    response_body: &[u8],
    body: &SourceText,
) -> AttestedWorkerResult<Option<SourceText>> {
    if !matches!(
        request.upstream_operation(),
        Some(
            AttestedWorkerProviderEndpoint::OpenAiResponses
                | AttestedWorkerProviderEndpoint::ChatGptCodexResponses
        )
    ) {
        return Ok(None);
    }
    if (200..300).contains(&status) {
        return retry_openai_body_after_inline_continuation_error(
            request,
            channel,
            response_body,
            body,
        );
    }
    if status != 400 && status != 404 {
        return Ok(None);
    }
    let error_body = String::from_utf8_lossy(response_body).into_owned();
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<RecoverRetry>(
        request,
        RecoverRetryInput {
            channel,
            protocol: WireProtocol::OpenAiResponses,
            transport: TargetTransportKind::Http,
            body: body.clone(),
            binding: request.binding_context(),
            trigger: RetryRecoveryTrigger::HttpErrorStatus,
            status_code: Some(status),
            error_body: Some(error_body),
        },
    )?;
    if !output.recovered {
        return Ok(None);
    }
    let Some(recovered) = output.body else {
        return Ok(None);
    };
    if source_text_json_eq(&recovered, body) {
        return Ok(None);
    }
    standard_serving::egress_binding_guard(request, &recovered)?;
    Ok(Some(recovered))
}

fn continuation_retry_trigger(
    observation: &crate::infrastructure::provider::error_identity::EventObservation,
) -> Option<RetryRecoveryTrigger> {
    use crate::infrastructure::provider::error_identity::ObservedErrorRecovery;
    match observation.error.as_ref().and_then(|err| err.recovery) {
        Some(ObservedErrorRecovery::ContinuationInvalid) => {
            Some(RetryRecoveryTrigger::ResponsesInvalidEncryptedContent)
        }
        Some(ObservedErrorRecovery::ContinuationMissing) => {
            Some(RetryRecoveryTrigger::ResponsesPreviousNotFound)
        }
        _ => None,
    }
}

fn invoke_responses_http_continuation_retry(
    request: &CompletionRequest,
    channel: ChannelKind,
    body: &SourceText,
    trigger: RetryRecoveryTrigger,
) -> AttestedWorkerResult<Option<SourceText>> {
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<RecoverRetry>(
        request,
        RecoverRetryInput {
            channel,
            protocol: WireProtocol::OpenAiResponses,
            transport: TargetTransportKind::Http,
            body: body.clone(),
            binding: request.binding_context(),
            trigger,
            status_code: None,
            error_body: None,
        },
    )?;
    if !output.recovered {
        return Ok(None);
    }
    let Some(recovered) = output.body else {
        return Ok(None);
    };
    if source_text_json_eq(&recovered, body) {
        return Ok(None);
    }
    standard_serving::egress_binding_guard(request, &recovered)?;
    Ok(Some(recovered))
}

pub(crate) fn retry_openai_body_after_inline_continuation_error(
    request: &CompletionRequest,
    channel: ChannelKind,
    response_body: &[u8],
    body: &SourceText,
) -> AttestedWorkerResult<Option<SourceText>> {
    let Ok(pinned) = request.pinned_configuration() else {
        return Ok(None);
    };
    let text = String::from_utf8_lossy(response_body);
    let mut trigger = None;
    if serde_json::from_str::<Value>(&text).is_ok() {
        let obs = crate::infrastructure::provider::error_identity::observe_frame(
            &pinned,
            crate::domain::error_classifier::ObservationProtocol::Responses,
            &text,
        )?;
        trigger = continuation_retry_trigger(&obs);
    } else {
        let mut cursor = response_body.to_vec();
        while let Some((event, consumed)) =
            crate::infrastructure::http_transport::observation::next_sse_event(&cursor)
        {
            cursor.drain(..consumed);
            if let Some(data) =
                crate::infrastructure::http_transport::observation::sse_data(&event)
            {
                let obs = crate::infrastructure::provider::error_identity::observe_frame(
                    &pinned,
                    crate::domain::error_classifier::ObservationProtocol::Responses,
                    &data,
                )?;
                if obs.pre_output_wait {
                    continue;
                }
                trigger = continuation_retry_trigger(&obs);
                break;
            }
        }
        if trigger.is_none()
            && !cursor.is_empty()
            && let Some(data) =
                crate::infrastructure::http_transport::observation::sse_data(&cursor)
        {
            let obs = crate::infrastructure::provider::error_identity::observe_frame(
                &pinned,
                crate::domain::error_classifier::ObservationProtocol::Responses,
                &data,
            )?;
            trigger = continuation_retry_trigger(&obs);
        }
    }
    match trigger {
        Some(trigger) => invoke_responses_http_continuation_retry(request, channel, body, trigger),
        None => Ok(None),
    }
}

pub(crate) enum ResponsesPreOutputPeek {
    Retry(SourceText),
    Stream(UpstreamCompletionStream),
}

pub(crate) async fn peek_responses_stream_continuation_retry(
    request: &CompletionRequest,
    channel: ChannelKind,
    original_body: &SourceText,
    mut completion: UpstreamCompletionStream,
) -> AttestedWorkerResult<ResponsesPreOutputPeek> {
    use crate::infrastructure::http_transport::observation::{next_sse_event, sse_data};
    use futures_util::stream;
    use std::collections::VecDeque;

    let pinned = request.pinned_configuration()?;
    let mut buffered: VecDeque<bytes::Bytes> = VecDeque::new();
    let mut inspection_buffer: Vec<u8> = Vec::new();
    let mut trailing_error: Option<AttestedWorkerError> = None;

    'peek: loop {
        match completion.chunks.next().await {
            Some(Ok(bytes)) if bytes.is_empty() => continue,
            Some(Ok(bytes)) => {
                buffered.push_back(bytes.clone());
                inspection_buffer.extend_from_slice(&bytes);
                while let Some((event, consumed)) = next_sse_event(&inspection_buffer) {
                    inspection_buffer.drain(..consumed);
                    let Some(data) = sse_data(&event) else {
                        continue;
                    };
                    let obs = crate::infrastructure::provider::error_identity::observe_frame(
                        &pinned,
                        crate::domain::error_classifier::ObservationProtocol::Responses,
                        &data,
                    )?;
                    if obs.done {
                        continue;
                    }
                    if !obs.valid {
                        break 'peek;
                    }
                    if obs.pre_output_wait {
                        continue;
                    }
                    if let Some(trigger) = continuation_retry_trigger(&obs)
                        && let Some(retry_body) = invoke_responses_http_continuation_retry(
                            request,
                            channel,
                            original_body,
                            trigger,
                        )?
                    {
                        return Ok(ResponsesPreOutputPeek::Retry(retry_body));
                    }
                    break 'peek;
                }
                if let Ok(text) = std::str::from_utf8(&inspection_buffer)
                    && text.trim_start().starts_with('{')
                    && serde_json::from_str::<Value>(text.trim()).is_ok()
                {
                    let obs = crate::infrastructure::provider::error_identity::observe_frame(
                        &pinned,
                        crate::domain::error_classifier::ObservationProtocol::Responses,
                        text.trim(),
                    )?;
                    if let Some(trigger) = continuation_retry_trigger(&obs)
                        && let Some(retry_body) = invoke_responses_http_continuation_retry(
                            request,
                            channel,
                            original_body,
                            trigger,
                        )?
                    {
                        return Ok(ResponsesPreOutputPeek::Retry(retry_body));
                    }
                    break 'peek;
                }
            }
            Some(Err(err)) => {
                trailing_error = Some(err);
                break 'peek;
            }
            None => {
                if !inspection_buffer.is_empty()
                    && let Some(data) = sse_data(&inspection_buffer).or_else(|| {
                        let text = std::str::from_utf8(&inspection_buffer).ok()?.trim();
                        (text.starts_with('{') && serde_json::from_str::<Value>(text).is_ok())
                            .then(|| text.to_string())
                    })
                {
                    let obs = crate::infrastructure::provider::error_identity::observe_frame(
                        &pinned,
                        crate::domain::error_classifier::ObservationProtocol::Responses,
                        &data,
                    )?;
                    if let Some(trigger) = continuation_retry_trigger(&obs)
                        && let Some(retry_body) = invoke_responses_http_continuation_retry(
                            request,
                            channel,
                            original_body,
                            trigger,
                        )?
                    {
                        return Ok(ResponsesPreOutputPeek::Retry(retry_body));
                    }
                }
                break 'peek;
            }
        }
    }

    let mut prefix: Vec<AttestedWorkerResult<bytes::Bytes>> =
        buffered.into_iter().map(Ok).collect();
    if let Some(err) = trailing_error {
        prefix.push(Err(err));
    }
    completion.chunks = Box::pin(stream::iter(prefix).chain(completion.chunks));
    Ok(ResponsesPreOutputPeek::Stream(completion))
}

pub(super) fn retry_openai_body_after_ws_continuation_error(
    request: &CompletionRequest,
    channel: ChannelKind,
    continuation_error: OpenAiContinuationError,
    body: &SourceText,
) -> AttestedWorkerResult<Option<SourceText>> {
    let trigger = match continuation_error {
        OpenAiContinuationError::PreviousResponseUnavailable => {
            RetryRecoveryTrigger::ResponsesPreviousNotFound
        }
        OpenAiContinuationError::InvalidEncryptedContent => {
            RetryRecoveryTrigger::ResponsesInvalidEncryptedContent
        }
    };
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<RecoverRetry>(
        request,
        RecoverRetryInput {
            channel,
            protocol: WireProtocol::OpenAiResponses,
            transport: TargetTransportKind::WebSocket,
            body: body.clone(),
            binding: request.binding_context(),
            trigger,
            status_code: None,
            error_body: None,
        },
    )?;
    if !output.recovered {
        return Ok(None);
    }
    let Some(recovered) = output.body else {
        return Ok(None);
    };
    if source_text_json_eq(&recovered, body) {
        return Ok(None);
    }
    standard_serving::egress_binding_guard(request, &recovered)?;
    Ok(Some(recovered))
}

/// Image JSON stays in its source through model-binding validation and final rendering.
pub(super) fn image_request_body(request: &CompletionRequest) -> AttestedWorkerResult<SourceText> {
    let body = required_source_body(request)?;
    let projection = primerouter_public_api::RequestJson::parse_source(&body).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
            "read the image request body",
            error,
        )
    })?;
    if projection
        .get("model")
        .is_some_and(|model| model.as_str().as_deref() != Some(request.model().as_str()))
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
            "validate image model binding",
            "actual image model differs from the bound execution model",
        ));
    }
    Ok(body)
}

pub(super) fn source_stream_requested(request: &CompletionRequest) -> bool {
    if let Some(source) = request.source().body_json.as_ref()
        && let Ok(parsed) = primerouter_public_api::RequestJson::parse(source)
        && let Some(stream) = parsed.get("stream").and_then(|v| v.as_bool())
    {
        return stream;
    }
    request.client_response_stream
}

/// The raw body of the request as the bytes it came in: shared, not decoded or copied.
pub(super) fn request_raw_body(
    request: &CompletionRequest,
) -> AttestedWorkerResult<(bytes::Bytes, String)> {
    let body = request
        .wire
        .body_bytes
        .clone()
        .filter(|body| !body.is_empty())
        .ok_or_else(|| {
            crate::domain::error::AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::RawUpstreamBodyMissing,
                "validate provider request",
                "raw upstream body is required",
            )
        })?;
    let content_type = request
        .wire
        .body_content_type
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            crate::domain::error::AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::RawUpstreamContentTypeMissing,
                "validate provider request",
                "raw upstream body content type is required",
            )
        })?;
    Ok((body, content_type.to_string()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum OpenAiContinuationError {
    PreviousResponseUnavailable,
    InvalidEncryptedContent,
}

/// Check the real body before and after every content projection. The current
/// request has one execution model; historical capsule provenance is separate.
pub(super) fn validate_responses_model_binding(
    body: &Value,
    request: &CompletionRequest,
) -> AttestedWorkerResult<()> {
    if body.get("model").and_then(Value::as_str) != Some(request.model().as_str()) {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
            "validate Responses model binding",
            "actual body model must match the bound execution model",
        ));
    }
    Ok(())
}
