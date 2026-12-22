use super::*;
use crate::domain::completion_request::CompletionRequest;
use crate::infrastructure::http_transport::UpstreamHttpStreamingResponse;

fn codex_http_headers_and_transport(
    credential: &StoredPartnerCredential,
    compiled: &CompiledRequestOutput,
    request: &CompletionRequest,
) -> AttestedWorkerResult<(HeaderMap, UpstreamTransportFingerprint)> {
    let context = codex_fingerprint_context(request)?;
    let account_id = chatgpt_subscription_account_id(credential, request);
    let mut headers = headers_from_wire(&compiled.outbound.headers)?;
    bind_runtime_headers(
        &compiled.transport,
        Some(&credential.access_token),
        account_id.as_deref(),
        None,
        &mut headers,
    )?;
    let pinned = request.pinned_configuration()?;
    let transport = compile_configured_transport(
        &pinned.0,
        ProviderId::OpenAi,
        ChannelKind::Codex,
        AuxiliaryOperation::ResponsesHttp,
        Some(request.model()),
        context.platform,
        Some(context.client_surface()),
        &compiled.transport,
    )?;
    Ok((headers, transport))
}

fn platform_headers(
    credential: &StoredPartnerCredential,
    compiled: &CompiledRequestOutput,
    request: &CompletionRequest,
) -> AttestedWorkerResult<HeaderMap> {
    let mut headers = openai_forwarded_headers(request)?;
    headers.extend(headers_from_wire(&compiled.outbound.headers)?);
    bind_runtime_headers(
        &compiled.transport,
        Some(&credential.access_token),
        None,
        None,
        &mut headers,
    )?;
    Ok(headers)
}

pub(super) async fn post_openai_platform_compiled_json(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    upstream_name: &str,
    url: &str,
    compiled: &CompiledRequestOutput,
    request: &CompletionRequest,
    response_shape: ResponseShape,
) -> AttestedWorkerResult<UpstreamCompletion> {
    observe_openai_http_completion(
        async {
            let target_url = if compiled.outbound.url.is_empty() {
                url
            } else {
                compiled.outbound.url.as_str()
            };
            let headers = platform_headers(credential, compiled, request)?;
            let body_encoding = compiled
                .outbound
                .body_encoding
                .or(compiled.transport.request_body_encoding);
            let encoded = encode_source_body_for_request(request, &compiled.outbound.body, body_encoding)?;
            let response = http_client
                .send(
                    UpstreamHttpRequest::post(target_url.to_string())
                        .headers(headers.clone())
                        .bearer_auth(&credential.access_token)?
                        .encoded_body(encoded),
                )
                .await?;
            match retry_openai_body_after_continuation_error_content(
                request,
                ChannelKind::ApiKey,
                response.status(),
                response.bytes(),
                &compiled.outbound.body,
            )? {
                Some(retry_body) => {
                    let retry_encoded = encode_source_body(&retry_body, body_encoding)?;
                    let retry_response = http_client
                        .send(
                            UpstreamHttpRequest::post(target_url.to_string())
                                .headers(headers)
                                .bearer_auth(&credential.access_token)?
                                .encoded_body(retry_encoded),
                        )
                        .await?;
                    completion_from_response_with_credential(
                        upstream_name,
                        retry_response,
                        credential,
                        request,
                        response_shape,
                    )
                    .await
                }
                None => {
                    completion_from_response_with_credential(
                        upstream_name,
                        response,
                        credential,
                        request,
                        response_shape,
                    )
                    .await
                }
            }
        }
        .await,
    )
}

pub(super) async fn post_openai_platform_source_json(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    upstream_name: &str,
    url: &str,
    body: &SourceText,
    request: &CompletionRequest,
    response_shape: ResponseShape,
) -> AttestedWorkerResult<UpstreamCompletion> {
    observe_openai_http_completion(
        async {
            standard_serving::egress_binding_guard(request, body)?;
            let response = http_client
                .send(
                    UpstreamHttpRequest::post(url.to_string())
                        .bearer_auth(&credential.access_token)?
                        .headers(openai_forwarded_headers(request)?)
                        .json_source(body)?,
                )
                .await?;
            completion_from_response_with_credential(
                upstream_name,
                response,
                credential,
                request,
                response_shape,
            )
            .await
        }
        .await,
    )
}

pub(super) async fn post_openai_platform_source_json_stream(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    upstream_name: &str,
    url: &str,
    body: &SourceText,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    observe_openai_http_stream(
        async {
            standard_serving::egress_binding_guard(request, body)?;
            let response = http_client
                .send_stream(
                    UpstreamHttpRequest::post(url.to_string())
                        .bearer_auth(&credential.access_token)?
                        .headers(openai_forwarded_headers(request)?)
                        .json_source(body)?,
                )
                .await?;
            streaming_completion_from_response(upstream_name, response, credential, request).await
        }
        .await,
    )
}

pub(super) async fn post_openai_platform_raw_body_stream(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    upstream_name: &str,
    default_url: &str,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    observe_openai_http_stream(
        async {
            let (body, content_type) = request_raw_body(request)?;
            let response = http_client
                .send_stream(
                    UpstreamHttpRequest::post(default_url.to_string())
                        .bearer_auth(&credential.access_token)?
                        .header("content-type", &content_type)?
                        .bytes_body(body),
                )
                .await?;
            streaming_completion_from_response(upstream_name, response, credential, request).await
        }
        .await,
    )
}

pub(super) async fn post_openai_platform_raw_body(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    upstream_name: &str,
    default_url: &str,
    request: &CompletionRequest,
    response_shape: ResponseShape,
) -> AttestedWorkerResult<UpstreamCompletion> {
    observe_openai_http_completion(
        async {
            let (body, content_type) = request_raw_body(request)?;
            let response = http_client
                .send(
                    UpstreamHttpRequest::post(default_url.to_string())
                        .bearer_auth(&credential.access_token)?
                        .header("content-type", &content_type)?
                        .bytes_body(body),
                )
                .await?;
            completion_from_response_with_credential(
                upstream_name,
                response,
                credential,
                request,
                response_shape,
            )
            .await
        }
        .await,
    )
}

pub(super) async fn post_chatgpt_codex_json_with_url(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    upstream_name: &str,
    url: &str,
    compiled: &CompiledRequestOutput,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let target_url = if compiled.outbound.url.is_empty() {
        url
    } else {
        compiled.outbound.url.as_str()
    };
    let (headers, transport) = codex_http_headers_and_transport(credential, compiled, request)?;
    let body_encoding = compiled
        .outbound
        .body_encoding
        .or(compiled.transport.request_body_encoding);
    record_image_request_content(request, &compiled.outbound.body)?;
    let encoded = encode_source_body_for_request(request, &compiled.outbound.body, body_encoding)?;
    let response = http_client
        .send(
            UpstreamHttpRequest::post(target_url.to_string())
                .headers(headers.clone())
                .bearer_auth(&credential.access_token)?
                .encoded_body(encoded)
                .transport_profile(transport.clone())
                .fingerprint_pool_partition_for_credential(credential),
        )
        .await?;
    match retry_openai_body_after_continuation_error_content(
        request,
        ChannelKind::Codex,
        response.status(),
        response.bytes(),
        &compiled.outbound.body,
    )? {
        Some(retry_body) => {
            let retry_encoded = encode_source_body(&retry_body, body_encoding)?;
            let retry_response = http_client
                .send(
                    UpstreamHttpRequest::post(target_url.to_string())
                        .headers(headers)
                        .bearer_auth(&credential.access_token)?
                        .encoded_body(retry_encoded)
                        .transport_profile(transport)
                        .fingerprint_pool_partition_for_credential(credential),
                )
                .await?;
            completion_from_response_with_credential(
                upstream_name,
                retry_response,
                credential,
                request,
                response_shape_for_request(request, ResponseShape::ResponsesText),
            )
            .await
        }
        None => {
            completion_from_response_with_credential(
                upstream_name,
                response,
                credential,
                request,
                response_shape_for_request(request, ResponseShape::ResponsesText),
            )
            .await
        }
    }
}

async fn read_stream_error_body(
    upstream_name: &str,
    response: UpstreamHttpStreamingResponse,
) -> AttestedWorkerResult<(
    u16,
    reqwest::header::HeaderMap,
    bool,
    Vec<u8>,
)> {
    let status = response.status();
    let headers = response.headers().clone();
    let raw_observed_at_transport = response.raw_observed_at_transport();
    let proxy_display_name = response.proxy_display_name().map(str::to_string);
    let mut body = response.into_body();
    let mut bytes = Vec::new();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|error| match proxy_display_name.as_ref() {
            Some(proxy) => AttestedWorkerError::proxy_unavailable(proxy.clone(), error),
            None => AttestedWorkerError::upstream_transport(upstream_name, error),
        })?;
        bytes.extend_from_slice(chunk.as_ref());
    }
    Ok((status, headers, raw_observed_at_transport, bytes))
}

pub(crate) async fn post_chatgpt_codex_json_stream_with_url(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    upstream_name: &str,
    url: &str,
    compiled: &CompiledRequestOutput,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    let target_url = if compiled.outbound.url.is_empty() {
        url
    } else {
        compiled.outbound.url.as_str()
    };
    let (headers, transport) = codex_http_headers_and_transport(credential, compiled, request)?;
    let body_encoding = compiled
        .outbound
        .body_encoding
        .or(compiled.transport.request_body_encoding);
    record_image_request_content(request, &compiled.outbound.body)?;
    let encoded = encode_source_body_for_request(request, &compiled.outbound.body, body_encoding)?;
    let response = http_client
        .send_stream(
            UpstreamHttpRequest::post(target_url.to_string())
                .headers(headers.clone())
                .bearer_auth(&credential.access_token)?
                .encoded_body(encoded)
                .transport_profile(transport.clone())
                .fingerprint_pool_partition_for_credential(credential),
        )
        .await?;
    if response.status() == 400 || response.status() == 404 {
        let (status, response_headers, raw_observed_at_transport, error_bytes) =
            read_stream_error_body(upstream_name, response).await?;
        if let Some(retry_body) = retry_openai_body_after_continuation_error_content(
            request,
            ChannelKind::Codex,
            status,
            &error_bytes,
            &compiled.outbound.body,
        )? {
            let retry_encoded = encode_source_body(&retry_body, body_encoding)?;
            let retry_response = http_client
                .send_stream(
                    UpstreamHttpRequest::post(target_url.to_string())
                        .headers(headers)
                        .bearer_auth(&credential.access_token)?
                        .encoded_body(retry_encoded)
                        .transport_profile(transport)
                        .fingerprint_pool_partition_for_credential(credential),
                )
                .await?;
            return streaming_completion_from_response(
                upstream_name,
                retry_response,
                credential,
                request,
            )
            .await;
        }
        let body_text = String::from_utf8_lossy(&error_bytes);
        return Err(failure_funnel::http_error_for_request(
            request,
            credential,
            upstream_name,
            status,
            &body_text,
            &response_headers,
            raw_observed_at_transport,
        ));
    }
    let stream =
        streaming_completion_from_response(upstream_name, response, credential, request).await?;
    match peek_responses_stream_continuation_retry(
        request,
        ChannelKind::Codex,
        &compiled.outbound.body,
        stream,
    )
    .await?
    {
        ResponsesPreOutputPeek::Stream(stream) => Ok(stream),
        ResponsesPreOutputPeek::Retry(retry_body) => {
            let retry_encoded = encode_source_body(&retry_body, body_encoding)?;
            let retry_response = http_client
                .send_stream(
                    UpstreamHttpRequest::post(target_url.to_string())
                        .headers(headers)
                        .bearer_auth(&credential.access_token)?
                        .encoded_body(retry_encoded)
                        .transport_profile(transport)
                        .fingerprint_pool_partition_for_credential(credential),
                )
                .await?;
            streaming_completion_from_response(upstream_name, retry_response, credential, request)
                .await
        }
    }
}

pub(super) async fn post_openai_platform_compiled_json_stream(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    upstream_name: &str,
    url: &str,
    compiled: &CompiledRequestOutput,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    observe_openai_http_stream(
        async {
            let target_url = if compiled.outbound.url.is_empty() {
                url
            } else {
                compiled.outbound.url.as_str()
            };
            let headers = platform_headers(credential, compiled, request)?;
            let body_encoding = compiled
                .outbound
                .body_encoding
                .or(compiled.transport.request_body_encoding);
            let encoded = encode_source_body_for_request(request, &compiled.outbound.body, body_encoding)?;
            let response = http_client
                .send_stream(
                    UpstreamHttpRequest::post(target_url.to_string())
                        .headers(headers.clone())
                        .bearer_auth(&credential.access_token)?
                        .encoded_body(encoded),
                )
                .await?;
            if response.status() == 400 || response.status() == 404 {
                let (status, response_headers, raw_observed_at_transport, error_bytes) =
                    read_stream_error_body(upstream_name, response).await?;
                if let Some(retry_body) = retry_openai_body_after_continuation_error_content(
                    request,
                    ChannelKind::ApiKey,
                    status,
                    &error_bytes,
                    &compiled.outbound.body,
                )? {
                    let retry_encoded = encode_source_body(&retry_body, body_encoding)?;
                    let retry_response = http_client
                        .send_stream(
                            UpstreamHttpRequest::post(target_url.to_string())
                                .headers(headers)
                                .bearer_auth(&credential.access_token)?
                                .encoded_body(retry_encoded),
                        )
                        .await?;
                    return streaming_completion_from_response(
                        upstream_name,
                        retry_response,
                        credential,
                        request,
                    )
                    .await;
                }
                let body_text = String::from_utf8_lossy(&error_bytes);
                return Err(failure_funnel::http_error_for_request(
                    request,
                    credential,
                    upstream_name,
                    status,
                    &body_text,
                    &response_headers,
                    raw_observed_at_transport,
                ));
            }
            let stream =
                streaming_completion_from_response(upstream_name, response, credential, request)
                    .await?;
            if !matches!(
                request.upstream_operation(),
                Some(
                    AttestedWorkerProviderEndpoint::OpenAiResponses
                        | AttestedWorkerProviderEndpoint::ChatGptCodexResponses
                )
            ) {
                return Ok(stream);
            }
            match peek_responses_stream_continuation_retry(
                request,
                ChannelKind::ApiKey,
                &compiled.outbound.body,
                stream,
            )
            .await?
            {
                ResponsesPreOutputPeek::Stream(stream) => Ok(stream),
                ResponsesPreOutputPeek::Retry(retry_body) => {
                    let retry_encoded = encode_source_body(&retry_body, body_encoding)?;
                    let retry_response = http_client
                        .send_stream(
                            UpstreamHttpRequest::post(target_url.to_string())
                                .headers(headers)
                                .bearer_auth(&credential.access_token)?
                                .encoded_body(retry_encoded),
                        )
                        .await?;
                    streaming_completion_from_response(
                        upstream_name,
                        retry_response,
                        credential,
                        request,
                    )
                    .await
                }
            }
        }
        .await,
    )
}

pub(super) async fn get_openai_platform_json(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    upstream_name: &str,
    default_url: &str,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    observe_openai_http_completion(
        async {
            let response = http_client
                .send(
                    UpstreamHttpRequest::get(default_url.to_string())
                        .bearer_auth(&credential.access_token)?,
                )
                .await?;
            completion_from_response_with_credential(
                upstream_name,
                response,
                credential,
                request,
                ResponseShape::RawJson,
            )
            .await
        }
        .await,
    )
}

fn observe_openai_http_completion(
    result: AttestedWorkerResult<UpstreamCompletion>,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let transport = openai_http_transport();
    result
        .map(|completion| completion.with_transport(Some(transport.clone())))
        .map_err(|error| error.with_observed_transport(transport))
}

fn observe_openai_http_stream(
    result: AttestedWorkerResult<UpstreamCompletionStream>,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    let transport = openai_http_transport();
    result
        .map(|mut completion| {
            completion.transport = Some(transport.clone());
            completion
        })
        .map_err(|error| error.with_observed_transport(transport))
}

pub(super) fn openai_http_transport() -> UsageReceiptTransport {
    UsageReceiptTransport {
        family: "openai_http".to_string(),
        policy_mode: "http_only".to_string(),
        attempted: "http".to_string(),
        final_transport: "http".to_string(),
        http_version: None,
        response_content_type: None,
        websocket_outcome: Some("skipped".to_string()),
        websocket_failure_reason: None,
    }
}
