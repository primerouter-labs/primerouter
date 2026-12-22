use super::*;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::error::AttestedWorkerError;
use crate::domain::error_classifier::{
    HttpFailureContext, extract_quota_windows_from_headers, now_unix_millis_best_effort,
};
use crate::infrastructure::http_transport::UpstreamHttpStreamingResponse;
use bytes::Bytes;
use futures_util::StreamExt;
use primerouter_compat_contract::response::{
    BufferedProjection, ResponseTranslate, ResponseTranslateInput,
};

pub(super) async fn completion_from_response_with_credential(
    upstream_name: &str,
    response: UpstreamHttpResponse,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    response_shape: ResponseShape,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let raw_observed_at_transport = response.raw_observed_at_transport();
    let latency = response.latency().clone();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.text()?;
    let pinned = request.pinned_configuration().ok();
    let channel_code = credential.channel_code.as_str();
    if !response.is_success() {
        let ctx = HttpFailureContext {
            status,
            body: &body,
            headers: &headers,
            auth_mode: credential.auth_mode,
            channel_id: &credential.channel_id,
            provider_code: &credential.llm_provider_code,
            channel_code,
            model: Some(request.model().as_str()),
            operation: request.upstream_operation(),
            cpa_error_kind: None,
            extra_headers: None,
            extra_quota_snapshot: None,
            extra_retry_after_ms: None,
            secret_to_redact: (!credential.access_token.is_empty())
                .then_some(credential.access_token.as_str()),
            raw_observed_at_transport,
            now_millis: now_unix_millis_best_effort(),
            pinned: pinned.as_ref(),
        };
        return Err(failure_funnel::http_error_with_label(
            Some(&request.observed_upstream),
            upstream_name,
            &ctx,
        ));
    }

    if !raw_observed_at_transport {
        request.observed_upstream.set_response_headers(headers.clone());
        crate::infrastructure::provider::error_identity::observe_body(
            request,
            observation_protocol(request),
            &body,
        )?;
    }
    record_image_request_context(request)?;
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);

    // Record usage/tier/model from the untouched provider body above. Private
    // aggregation and text projection must never become metering evidence.
    // For ordinary compiled completions with ResponseShape::RawJson, defer SSE
    // aggregation + downstream translation to `completion_adapter` so forced-SSE
    // OAuth non-stream calls execute in ONE single `response.translate` pass.
    let defer_to_adapter = response_shape == ResponseShape::RawJson
        && request.response_plan.is_some()
        && request.inbound_operation().wire_protocol().is_some();
    let (content, converted_content_type) = if defer_to_adapter {
        (body, content_type)
    } else {
        let is_sse = content_type
            .as_deref()
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/event-stream"))
            || (serde_json::from_str::<Value>(&body).is_err()
                && body.lines().any(|line| line.starts_with("data:")));
        if response_shape == ResponseShape::RawJson && !is_sse {
            (body, content_type)
        } else {
            let (translated, ct) =
                buffered_response(request, credential, &headers, response_shape, is_sse, body)?;
            (translated, ct.or(content_type))
        }
    };
    Ok(UpstreamCompletion::text_with_content_type(
        content,
        converted_content_type,
        request.observed_upstream.facts(),
        extract_quota_windows_from_headers(pinned.as_ref(), &headers, now_unix_millis_best_effort()),
    )
    .with_latency(latency)
    .with_response_headers(openai_response_headers_for_client(
        request,
        channel_code,
        &headers,
    )?))
}

fn buffered_response(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    response_headers: &HeaderMap,
    shape: ResponseShape,
    content_is_sse: bool,
    body: String,
) -> AttestedWorkerResult<(String, Option<String>)> {
    let projection = match shape {
        ResponseShape::RawJson => BufferedProjection::RawJson,
        ResponseShape::ChatText => BufferedProjection::ChatText,
        ResponseShape::ResponsesText => BufferedProjection::ResponsesText,
    };
    let upstream_protocol = request
        .upstream_operation()
        .and_then(|op| op.wire_protocol())
        .unwrap_or(WireProtocol::OpenAiResponses);
    let downstream_protocol = request
        .inbound_operation()
        .wire_protocol()
        .unwrap_or(upstream_protocol);
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<ResponseTranslate>(
        request,
        ResponseTranslateInput {
            response_plan: request.response_plan.clone(),
            upstream_protocol,
            downstream_protocol,
            content_is_sse,
            body: SourceText::from(body),
            response_headers: Vec::new(),
            buffered_projection: Some(projection),
        },
    )?;
    if let Some(err) = output.upstream_error.as_ref() {
        return Err(
            crate::infrastructure::provider::completion_adapter::classify_canonical_upstream_error_with_headers(
                request,
                credential,
                response_headers.clone(),
                upstream_protocol,
                err,
            ),
        );
    }
    Ok((output.body.as_str().to_string(), output.content_type))
}

pub(crate) fn record_image_request_context(
    request: &CompletionRequest,
) -> AttestedWorkerResult<()> {
    if let Some(text) = request.wire.body_json.as_ref() {
        return record_image_request_content(request, text);
    }
    let request_body = (|| {
        multipart_image_metadata(
            request.wire.body_bytes.as_deref()?,
            request.wire.body_content_type.as_deref()?,
            request.model(),
        )
        .ok()
    })()
    .unwrap_or_else(|| json!({"model":request.model()}));
    record_image_request_body(request, &request_body);
    Ok(())
}

pub(super) fn record_image_request_body(request: &CompletionRequest, request_body: &Value) {
    let direct = matches!(
        request.inbound_operation(),
        AttestedWorkerProviderEndpoint::OpenAiImagesGenerations
            | AttestedWorkerProviderEndpoint::OpenAiImagesEdits
    );
    let options = if direct {
        Some(request_body)
    } else {
        request_body
            .get("tools")
            .and_then(Value::as_array)
            .and_then(|tools| tools.iter().find(|tool| tool["type"] == "image_generation"))
    };
    let options = options.and_then(Value::as_object);
    let count = options.map_or(0, |options| {
        u64::from(options.contains_key("image"))
            + options
                .get("images")
                .and_then(Value::as_array)
                .map_or(0, |images| images.len() as u64)
    });
    record_image_request_options(request, options, count);
}

const IMAGE_REQUEST_OPTION_FIELDS: &[&str] = &[
    "model",
    "size",
    "quality",
    "background",
    "output_format",
    "output_compression",
    "partial_images",
    "style",
    "input_fidelity",
];

fn record_image_request_options(
    request: &CompletionRequest,
    options: Option<&serde_json::Map<String, Value>>,
    count: u64,
) {
    let direct = matches!(
        request.inbound_operation(),
        AttestedWorkerProviderEndpoint::OpenAiImagesGenerations
            | AttestedWorkerProviderEndpoint::OpenAiImagesEdits
    );
    let mut image = serde_json::Map::new();
    image.insert("direct".into(), json!(direct));
    image.insert(
        "action".into(),
        json!(
            if request.inbound_operation() == AttestedWorkerProviderEndpoint::OpenAiImagesEdits {
                "edit"
            } else {
                "generate"
            }
        ),
    );
    // Request options remain request context; actual output facts come only from the response.
    if let Some(options) = options {
        image.insert("inputImageCount".into(), json!(count));
        for &field in IMAGE_REQUEST_OPTION_FIELDS {
            if let Some(value) = options.get(field) {
                image.insert(field.into(), value.clone());
            }
        }
    }
    request
        .observed_upstream
        .recorder()
        .record_upstream(|facts| {
            // Actual response metadata wins over request context. Output counts and
            // dimensions remain exclusively the independently observed raw outputs.
            for (key, value) in image {
                facts.image_request_context.insert(key, value);
            }
        });
}

pub(super) fn record_image_request_content(
    request: &CompletionRequest,
    text: &SourceText,
) -> AttestedWorkerResult<()> {
    let invalid = |error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::OpenAiResponsesRequestJsonInvalid,
            "read image request context",
            error,
        )
    };
    let root = primerouter_public_api::RequestJson::parse_source(text).map_err(invalid)?;
    let direct = matches!(
        request.inbound_operation(),
        AttestedWorkerProviderEndpoint::OpenAiImagesGenerations
            | AttestedWorkerProviderEndpoint::OpenAiImagesEdits
    );
    let selected = if direct {
        Some(root)
    } else {
        root.get("tools")
            .and_then(|tools| tools.array())
            .and_then(|tools| {
                tools.into_iter().find(|tool| {
                    tool.get("type").and_then(|kind| kind.as_str()).as_deref()
                        == Some("image_generation")
                })
            })
    };
    let mut values = serde_json::Map::new();
    let mut count = 0;
    if let Some(fields) = &selected {
        count = u64::from(fields.get("image").is_some());
        count += fields
            .get("images")
            .and_then(|images| images.array())
            .map_or(0, |images| images.len() as u64);
        for &field in IMAGE_REQUEST_OPTION_FIELDS {
            if let Some(value) = fields.get(field) {
                values.insert(field.into(), value.to_value());
            }
        }
    }
    record_image_request_options(request, selected.as_ref().map(|_| &values), count);
    Ok(())
}

pub(super) async fn streaming_completion_from_response(
    upstream_name: &str,
    response: UpstreamHttpStreamingResponse,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    record_image_request_context(request)?;
    let status = response.status();
    let headers = response.headers().clone();
    let raw_observed_at_transport = response.raw_observed_at_transport();
    let latency = response.latency().clone();
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let pinned = request.pinned_configuration().ok();
    let quota_windows = extract_quota_windows_from_headers(
        pinned.as_ref(),
        &headers,
        now_unix_millis_best_effort(),
    );
    let response_headers =
        openai_response_headers_for_client(request, &credential.channel_code, &headers)?;
    let proxy_display_name = response.proxy_display_name().map(str::to_string);
    let mut body = response.into_body();
    if !(200..300).contains(&status) {
        let mut bytes = Vec::new();
        while let Some(chunk) = body.next().await {
            let chunk = chunk.map_err(|error| match proxy_display_name.as_ref() {
                Some(proxy) => AttestedWorkerError::proxy_unavailable(proxy.clone(), error),
                None => AttestedWorkerError::upstream_transport(upstream_name, error),
            })?;
            bytes.extend_from_slice(chunk.as_ref());
        }
        let body_text = String::from_utf8_lossy(&bytes);
        return Err(failure_funnel::http_error_for_request(
            request,
            credential,
            upstream_name,
            status,
            &body_text,
            &headers,
            raw_observed_at_transport,
        ));
    }
    let upstream_name = upstream_name.to_string();
    let stream_proxy_display_name = proxy_display_name.clone();
    let chunks = body.map(move |chunk| {
        chunk.map_err(|error| match stream_proxy_display_name.as_ref() {
            Some(proxy) => AttestedWorkerError::proxy_unavailable(proxy.clone(), error),
            None => AttestedWorkerError::upstream_transport(upstream_name.clone(), error),
        })
    });
    let completion = normalize_missing_stream_content_type(UpstreamCompletionStream {
        observe_raw_chunks: true,
        raw_observed_at_transport,
        executed_operation: None,
        content_type,
        quota_windows,
        response_headers,
        facts: request.observed_upstream.facts(),
        latency,
        transport: None,
        proxy_display_name,
        delivery: crate::ports::completion::CompletionStreamDelivery::new(
            request.observed_upstream.recorder().clone(),
        ),
        chunks: Box::pin(chunks),
    })
    .await?;
    Ok(completion)
}

pub(super) async fn normalize_missing_stream_content_type(
    mut completion: UpstreamCompletionStream,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    if completion.content_type.is_some() {
        return Ok(completion);
    }
    let mut prefix = Vec::new();
    while let Some(chunk) = completion.chunks.next().await {
        prefix.extend_from_slice(&chunk?);
        let start = prefix
            .iter()
            .position(|byte| !matches!(byte, b'\r' | b'\n'))
            .unwrap_or(prefix.len());
        let beginning = &prefix[start..];
        if [b"data:".as_slice(), b"event:", b":"]
            .iter()
            .any(|candidate| beginning.starts_with(candidate))
        {
            completion.content_type = Some("text/event-stream".to_string());
            break;
        }
        if prefix.len() >= 1024
            || ![b"data:".as_slice(), b"event:", b":"]
                .iter()
                .any(|candidate| candidate.starts_with(beginning))
        {
            break;
        }
    }
    if !prefix.is_empty() {
        completion.chunks = Box::pin(
            futures_util::stream::once(async { Ok(Bytes::from(prefix)) }).chain(completion.chunks),
        );
    }
    Ok(completion)
}

pub(super) fn openai_response_headers_for_client(
    request: &CompletionRequest,
    channel_code: &str,
    headers: &HeaderMap,
) -> AttestedWorkerResult<Option<BTreeMap<String, String>>> {
    let channel = endpoints::channel_kind_for_code(channel_code).unwrap_or(ChannelKind::ApiKey);
    let mut response_headers =
        crate::infrastructure::provider::fingerprint::configured_response_headers(
            request,
            ProviderId::OpenAi,
            channel,
            headers,
        )?;
    let pinned = request.pinned_configuration().ok();
    response_headers.extend(
        crate::infrastructure::provider::shared::rate_limit_response_headers(
            pinned.as_ref(),
            headers,
        ),
    );
    Ok((!response_headers.is_empty()).then_some(response_headers))
}

fn observation_protocol(request: &CompletionRequest) -> &'static str {
    match request
        .upstream_operation()
        .unwrap_or(request.inbound_operation())
    {
        AttestedWorkerProviderEndpoint::ClaudeMessages => "messages",
        AttestedWorkerProviderEndpoint::OpenAiChatCompletions
        | AttestedWorkerProviderEndpoint::OpenAiCompletions => "chat",
        _ => "responses",
    }
}
