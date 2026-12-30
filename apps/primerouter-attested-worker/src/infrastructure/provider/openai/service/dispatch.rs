use super::responses_ws::session::responses_websocket_supported;
use super::responses_ws::{
    OpenAiResponsesWebSocketRequest, close_failed_ws_attempt_before_retry,
    post_codex_responses_websocket_stream_with_retry, post_codex_responses_websocket_with_retry,
    post_openai_responses_websocket,
};
use super::*;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::error_classifier::ErrorClassifier;
use crate::infrastructure::provider::error_identity::ObservationSource;
use primerouter_compat_contract::ws::ResponsesRoute;
use std::future::Future;
use std::pin::Pin;

fn complete_provider_request<'a>(
    worker_config: &'a AttestedWorkerConfig,
    relay_channel: &'a Channel,
    http_client: &'a UpstreamHttpClient,
    credential: &'a StoredPartnerCredential,
    request: &'a mut CompletionRequest,
) -> Pin<Box<dyn Future<Output = AttestedWorkerResult<UpstreamCompletion>> + Send + 'a>> {
    let endpoint = endpoint_or_default(credential, request);
    if let Err(error) = ensure_codex_endpoint_supported(credential, endpoint) {
        return Box::pin(std::future::ready(Err(error)));
    }
    match endpoint {
        AttestedWorkerProviderEndpoint::OpenAiResponses
        | AttestedWorkerProviderEndpoint::ChatGptCodexResponses => {
            Box::pin(complete_responses_request(
                worker_config,
                relay_channel,
                http_client,
                credential,
                request,
                endpoint,
            ))
        }
        AttestedWorkerProviderEndpoint::OpenAiImagesGenerations => Box::pin(
            complete_images_generation_request(
                worker_config,
                relay_channel,
                http_client,
                credential,
                request,
            ),
        ),
        AttestedWorkerProviderEndpoint::OpenAiImagesEdits => Box::pin(
            complete_images_edit_request(
                worker_config,
                relay_channel,
                http_client,
                credential,
                request,
            ),
        ),
        _ => Box::pin(complete_non_responses_provider_request(
            worker_config,
            relay_channel,
            http_client,
            credential,
            request,
        )),
    }
}

async fn complete_responses_request(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &mut CompletionRequest,
    endpoint: AttestedWorkerProviderEndpoint,
) -> AttestedWorkerResult<UpstreamCompletion> {
    if endpoint == AttestedWorkerProviderEndpoint::ChatGptCodexResponses
        || credential.auth_mode.is_codex_subscription_token()
    {
        let (upstream_name, url) = required_codex_route(
            chatgpt_codex_responses_route(endpoint, request)?,
            if endpoint == AttestedWorkerProviderEndpoint::ChatGptCodexResponses {
                "ChatGPT Codex responses"
            } else {
                "OpenAI responses"
            },
        )?;
        return post_chatgpt_codex_json_with_websocket_fallback(
            worker_config,
            relay_channel,
            http_client,
            credential,
            upstream_name,
            url.as_str(),
            request,
        )
        .await;
    }

    let default_url = openai_responses_default_url(request)?;
    let mut websocket_failure_reason = None;
    if credential.auth_mode != PartnerCredentialAuthMode::ApiKey
        && responses_websocket_supported(ResponsesRoute::OpenAiPlatform, request)?
    {
        match post_openai_responses_websocket(
            http_client,
            credential,
            OpenAiResponsesWebSocketRequest {
                worker_config,
                relay_channel,
                route: ResponsesRoute::OpenAiPlatform,
                completion_request: request,
            },
        )
        .await
        {
            Ok(completion) => {
                return Ok(completion.with_transport(Some(openai_responses_transport(
                    primerouter_trust::ReceiptTransportPolicyMode::WsThenHttp,
                    primerouter_trust::ReceiptTransportKind::Websocket,
                    primerouter_trust::ReceiptTransportKind::Websocket,
                    Some(primerouter_trust::ReceiptWebSocketOutcome::Success),
                    None,
                ))));
            }
            Err(error) if error.can_recover_via_http() => {
                close_failed_ws_attempt_before_retry(request, &error);
                websocket_failure_reason = Some(error.receipt_reason());
            }
            Err(error) => {
                let reason = error.reason_with_metadata();
                let transport = openai_responses_transport(
                    primerouter_trust::ReceiptTransportPolicyMode::WsThenHttp,
                    primerouter_trust::ReceiptTransportKind::Websocket,
                    primerouter_trust::ReceiptTransportKind::Websocket,
                    Some(primerouter_trust::ReceiptWebSocketOutcome::Failure),
                    Some(error.receipt_reason()),
                );
                return Err(error
                    .into_attested_worker_error("OpenAI", reason)
                    .with_observed_transport(transport));
            }
        }
    }
    let transport = match websocket_failure_reason {
        Some(reason) => openai_responses_transport(
            primerouter_trust::ReceiptTransportPolicyMode::WsThenHttp,
            primerouter_trust::ReceiptTransportKind::Websocket,
            primerouter_trust::ReceiptTransportKind::Http,
            Some(primerouter_trust::ReceiptWebSocketOutcome::Fallback),
            Some(reason),
        ),
        None => openai_responses_transport(
            primerouter_trust::ReceiptTransportPolicyMode::HttpOnly,
            primerouter_trust::ReceiptTransportKind::None,
            primerouter_trust::ReceiptTransportKind::Http,
            Some(primerouter_trust::ReceiptWebSocketOutcome::Skipped),
            None,
        ),
    };
    let compiled = crate::infrastructure::provider::dispatch::compile_upstream_request(
        worker_config,
        relay_channel,
        credential,
        request,
        TargetTransportKind::Http,
        false,
        false,
        Some(default_url.clone()),
        None,
    )
    .await?;
    post_openai_platform_compiled_json(
        http_client,
        credential,
        "OpenAI responses",
        default_url.as_str(),
        &compiled,
        request,
        response_shape_for_request(request, ResponseShape::ResponsesText),
    )
    .await
    .map(|completion| completion.with_transport(Some(transport.clone())))
    .map_err(|error| error.with_observed_transport(transport))
}

fn openai_responses_transport(
    policy_mode: primerouter_trust::ReceiptTransportPolicyMode,
    attempted: primerouter_trust::ReceiptTransportKind,
    final_transport: primerouter_trust::ReceiptTransportKind,
    websocket_outcome: Option<primerouter_trust::ReceiptWebSocketOutcome>,
    websocket_failure_reason: Option<String>,
) -> UsageReceiptTransport {
    UsageReceiptTransport::new(
        primerouter_trust::ReceiptTransportFamily::OpenAiResponses,
        policy_mode,
        attempted,
        Some(final_transport),
        websocket_outcome,
        websocket_failure_reason,
    )
}

async fn complete_images_generation_request(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let body = image_request_body(request)?;
    if credential.auth_mode.is_codex_subscription_token() {
        return post_chatgpt_codex_image_request(
            worker_config,
            relay_channel,
            http_client,
            credential,
            body,
            Vec::new(),
            request,
            ImageAction::Generate,
        )
        .await;
    }
    let url = endpoints::request_url(request, AuxiliaryOperation::ImagesGenerations)?;
    post_openai_platform_source_json(
        http_client,
        credential,
        "OpenAI images generations",
        &url,
        &body,
        request,
        ResponseShape::RawJson,
    )
    .await
}

async fn complete_images_edit_request(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    if credential.auth_mode.is_codex_subscription_token() {
        let (body, multipart_parts) = if request.wire.body_bytes.is_some() {
            let (raw_bytes, content_type) = request_raw_body(request)?;
            let parts =
                codex_image_edit_parts_from_multipart(&raw_bytes, content_type.as_str(), request)?;
            (SourceText::from("{}"), parts)
        } else {
            (image_request_body(request)?, Vec::new())
        };
        return post_chatgpt_codex_image_request(
            worker_config,
            relay_channel,
            http_client,
            credential,
            body,
            multipart_parts,
            request,
            ImageAction::Edit,
        )
        .await;
    }
    let url = endpoints::request_url(request, AuxiliaryOperation::ImagesEdits)?;
    if request.wire.body_bytes.is_some() {
        let (body, content_type) = request_raw_body(request)?;
        validate_multipart_image_prompt(&body, &content_type)?;
        validate_multipart_image_permission(&body, &content_type, request)?;
        return post_openai_platform_raw_body(
            http_client,
            credential,
            "OpenAI images edits",
            &url,
            request,
            ResponseShape::RawJson,
        )
        .await;
    }
    let body = image_request_body(request)?;
    post_openai_platform_source_json(
        http_client,
        credential,
        "OpenAI images edits",
        &url,
        &body,
        request,
        ResponseShape::RawJson,
    )
    .await
}

async fn complete_non_responses_provider_request(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &mut CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    Box::pin(async move {
        let endpoint = endpoint_or_default(credential, request);
        match endpoint {
            AttestedWorkerProviderEndpoint::OpenAiChatCompletions => {
                let compiled = crate::infrastructure::provider::dispatch::compile_upstream_request(
                    worker_config,
                    relay_channel,
                    credential,
                    request,
                    TargetTransportKind::Http,
                    false,
                    false,
                    None,
                    None,
                )
                .await?;
                let url = compiled.outbound.url.clone();
                if url.trim().is_empty() {
                    return Err(AttestedWorkerError::runtime_message(
                        AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
                        "resolve upstream endpoint",
                        "the fixed channel configuration has no endpoint for this operation",
                    ));
                }
                post_openai_platform_compiled_json(
                    http_client,
                    credential,
                    "OpenAI chat completions",
                    url.as_str(),
                    &compiled,
                    request,
                    response_shape_for_request(request, ResponseShape::ChatText),
                )
                .await
            }
            AttestedWorkerProviderEndpoint::OpenAiModels => {
                if credential.auth_mode.is_codex_subscription_token() {
                    return get_chatgpt_codex_models_json(http_client, credential, request).await;
                }
                if codex_models_manifest_requested(request) {
                    return get_openai_platform_codex_models_json(http_client, credential, request)
                        .await;
                }
                let url = openai_models_url(request)?;
                get_openai_platform_json(
                    http_client,
                    credential,
                    "OpenAI models",
                    url.as_str(),
                    request,
                )
                .await
            }
            AttestedWorkerProviderEndpoint::ChatGptWhamUsage => {
                get_chatgpt_wham_usage_json(http_client, credential, request).await
            }
            endpoint => Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::OpenAiEndpointUnsupported,
                "dispatch OpenAI request",
                format!("unsupported OpenAI endpoint {endpoint:?}"),
            )),
        }
    })
    .await
}

fn ensure_codex_endpoint_supported(
    credential: &StoredPartnerCredential,
    endpoint: AttestedWorkerProviderEndpoint,
) -> AttestedWorkerResult<()> {
    if !credential.auth_mode.is_codex_subscription_token() || codex_endpoint_supported(endpoint) {
        return Ok(());
    }
    Err(AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::CodexEndpointUnsupported,
        "validate Codex endpoint",
        format!("Codex OAuth credential does not support endpoint {endpoint:?}"),
    ))
}

fn codex_endpoint_supported(endpoint: AttestedWorkerProviderEndpoint) -> bool {
    matches!(
        endpoint,
        AttestedWorkerProviderEndpoint::OpenAiChatCompletions
            | AttestedWorkerProviderEndpoint::OpenAiResponses
            | AttestedWorkerProviderEndpoint::OpenAiImagesGenerations
            | AttestedWorkerProviderEndpoint::OpenAiImagesEdits
            | AttestedWorkerProviderEndpoint::OpenAiModels
            | AttestedWorkerProviderEndpoint::ChatGptCodexResponses
            | AttestedWorkerProviderEndpoint::ChatGptWhamUsage
    )
}

async fn post_chatgpt_codex_json_with_websocket_fallback(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    upstream_name: &str,
    url: &str,
    request: &mut CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let mut selection = CodexResponsesTransport::default();
    if responses_websocket_supported(ResponsesRoute::ChatGptCodexBackend, request)? {
        if http_client
            .subscription_transport(credential, request.request_id(), url)
            .await?
        {
            selection.http_reason = Some("route_health_http");
        }
        if selection.http_reason.is_none() {
            match post_codex_responses_websocket_with_retry(
                http_client,
                credential,
                OpenAiResponsesWebSocketRequest {
                    worker_config,
                    relay_channel,
                    route: ResponsesRoute::ChatGptCodexBackend,
                    completion_request: request,
                },
            )
            .await
            {
                Ok(completion) => {
                    return Ok(
                        completion.with_transport(Some(selection.websocket_success_transport()))
                    );
                }
                Err(error) if error.can_recover_via_http() => {
                    close_failed_ws_attempt_before_retry(request, &error);
                    if let Some(source) = error.source_error.as_deref() {
                        crate::application::observation::failure(
                            "upstream.websocket.fallback",
                            source,
                        );
                    }
                    let transport = selection.websocket_fallback_transport(error.receipt_reason());
                    let compiled =
                        crate::infrastructure::provider::dispatch::compile_upstream_request(
                            worker_config,
                            relay_channel,
                            credential,
                            request,
                            TargetTransportKind::Http,
                            true,
                            false,
                            Some(url.to_string()),
                            None,
                        )
                        .await?;
                    return post_chatgpt_codex_json_with_url(
                        http_client,
                        credential,
                        upstream_name,
                        url,
                        &compiled,
                        request,
                    )
                    .await
                    .map(|completion| completion.with_transport(Some(transport.clone())))
                    .map_err(|error| error.with_observed_transport(transport));
                }
                Err(error) => {
                    let websocket_reason = error.reason_with_metadata();
                    let transport = selection.websocket_failure_transport(error.receipt_reason());
                    let reason = selection.websocket_failure_reason(websocket_reason);
                    return Err(error
                        .into_attested_worker_error("OpenAI", reason)
                        .with_observed_transport(transport));
                }
            }
        }
    }
    let transport = selection.http_transport();
    let compiled = crate::infrastructure::provider::dispatch::compile_upstream_request(
        worker_config,
        relay_channel,
        credential,
        request,
        TargetTransportKind::Http,
        true,
        false,
        Some(url.to_string()),
        None,
    )
    .await?;
    post_chatgpt_codex_json_with_url(
        http_client,
        credential,
        upstream_name,
        url,
        &compiled,
        request,
    )
    .await
    .map(|completion| completion.with_transport(Some(transport.clone())))
    .map_err(|error| error.with_observed_transport(transport))
}

async fn post_chatgpt_codex_json_stream_with_websocket_fallback(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    upstream_name: &str,
    url: &str,
    request: &mut CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    let mut selection = CodexResponsesTransport::default();
    if responses_websocket_supported(ResponsesRoute::ChatGptCodexBackend, request)? {
        if http_client
            .subscription_transport(credential, request.request_id(), url)
            .await?
        {
            selection.http_reason = Some("route_health_http");
        }
        if selection.http_reason.is_none() {
            match post_codex_responses_websocket_stream_with_retry(
                http_client,
                credential,
                OpenAiResponsesWebSocketRequest {
                    worker_config,
                    relay_channel,
                    route: ResponsesRoute::ChatGptCodexBackend,
                    completion_request: request,
                },
            )
            .await
            {
                Ok(completion) => {
                    let mut completion = completion;
                    completion.transport = Some(selection.websocket_success_transport());
                    return Ok(completion);
                }
                Err(error) if error.can_recover_via_http() => {
                    close_failed_ws_attempt_before_retry(request, &error);
                    if let Some(source) = error.source_error.as_deref() {
                        crate::application::observation::failure(
                            "upstream.websocket.fallback",
                            source,
                        );
                    }
                    let transport = selection.websocket_fallback_transport(error.receipt_reason());
                    let compiled =
                        crate::infrastructure::provider::dispatch::compile_upstream_request(
                            worker_config,
                            relay_channel,
                            credential,
                            request,
                            TargetTransportKind::Http,
                            true,
                            false,
                            Some(url.to_string()),
                            None,
                        )
                        .await?;
                    return post_chatgpt_codex_json_stream_with_url(
                        http_client,
                        credential,
                        upstream_name,
                        url,
                        &compiled,
                        request,
                    )
                    .await
                    .map(|mut completion| {
                        completion.transport = Some(transport.clone());
                        completion
                    })
                    .map_err(|error| error.with_observed_transport(transport));
                }
                Err(error) => {
                    let websocket_reason = error.reason_with_metadata();
                    let transport = selection.websocket_failure_transport(error.receipt_reason());
                    let reason = selection.websocket_failure_reason(websocket_reason);
                    return Err(error
                        .into_attested_worker_error("OpenAI", reason)
                        .with_observed_transport(transport));
                }
            }
        }
    }
    let transport = selection.http_transport();
    let compiled = crate::infrastructure::provider::dispatch::compile_upstream_request(
        worker_config,
        relay_channel,
        credential,
        request,
        TargetTransportKind::Http,
        true,
        false,
        Some(url.to_string()),
        None,
    )
    .await?;
    post_chatgpt_codex_json_stream_with_url(
        http_client,
        credential,
        upstream_name,
        url,
        &compiled,
        request,
    )
    .await
    .map(|mut completion| {
        completion.transport = Some(transport.clone());
        completion
    })
    .map_err(|error| error.with_observed_transport(transport))
}

// The Worker owns transport selection. Relay supplies no transport preference.
#[derive(Debug, Clone, Default)]
struct CodexResponsesTransport {
    http_reason: Option<&'static str>,
}

impl CodexResponsesTransport {
    fn websocket_success_transport(&self) -> UsageReceiptTransport {
        self.transport(
            primerouter_trust::ReceiptTransportKind::Websocket,
            primerouter_trust::ReceiptTransportKind::Websocket,
            Some(primerouter_trust::ReceiptWebSocketOutcome::Success),
            None,
        )
    }

    fn websocket_fallback_transport(&self, reason: String) -> UsageReceiptTransport {
        self.transport(
            primerouter_trust::ReceiptTransportKind::Websocket,
            primerouter_trust::ReceiptTransportKind::Http,
            Some(primerouter_trust::ReceiptWebSocketOutcome::Fallback),
            Some(reason),
        )
    }

    fn websocket_failure_transport(&self, reason: String) -> UsageReceiptTransport {
        self.transport(
            primerouter_trust::ReceiptTransportKind::Websocket,
            primerouter_trust::ReceiptTransportKind::Websocket,
            Some(primerouter_trust::ReceiptWebSocketOutcome::Failure),
            Some(reason),
        )
    }

    fn http_transport(&self) -> UsageReceiptTransport {
        self.transport(
            primerouter_trust::ReceiptTransportKind::Http,
            primerouter_trust::ReceiptTransportKind::Http,
            Some(primerouter_trust::ReceiptWebSocketOutcome::Skipped),
            Some(
                self.http_reason
                    .unwrap_or("websocket_not_supported")
                    .to_string(),
            ),
        )
    }

    fn websocket_failure_reason(&self, reason: String) -> String {
        format!("codex_responses_ws failure recoverable=false reason={reason}")
    }

    fn transport(
        &self,
        attempted: primerouter_trust::ReceiptTransportKind,
        final_transport: primerouter_trust::ReceiptTransportKind,
        websocket_outcome: Option<primerouter_trust::ReceiptWebSocketOutcome>,
        websocket_failure_reason: Option<String>,
    ) -> UsageReceiptTransport {
        UsageReceiptTransport::new(
            primerouter_trust::ReceiptTransportFamily::CodexResponses,
            primerouter_trust::ReceiptTransportPolicyMode::WsThenHttp,
            attempted,
            Some(final_transport),
            websocket_outcome,
            websocket_failure_reason.map(|reason| truncate_transport_reason(reason.as_str())),
        )
    }
}

fn truncate_transport_reason(reason: &str) -> String {
    let max_chars = crate::domain::worker_runtime_policy::current()
        .expect("Worker runtime policy must remain available")
        .document
        .buffers
        .transport_reason_max_chars;
    reason.chars().take(max_chars).collect()
}

pub(crate) async fn complete_chat_completions(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &mut CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    complete_provider_request(worker_config, relay_channel, http_client, credential, request).await
}

pub(crate) fn complete_chat_completions_stream<'a>(
    worker_config: &'a AttestedWorkerConfig,
    relay_channel: &'a Channel,
    http_client: &'a UpstreamHttpClient,
    credential: &'a StoredPartnerCredential,
    request: &'a mut CompletionRequest,
) -> Pin<Box<dyn Future<Output = AttestedWorkerResult<UpstreamCompletionStream>> + Send + 'a>> {
    let endpoint = endpoint_or_default(credential, request);
    if let Err(error) = ensure_codex_endpoint_supported(credential, endpoint) {
        return Box::pin(std::future::ready(Err(error)));
    }
    match endpoint {
        AttestedWorkerProviderEndpoint::OpenAiResponses
        | AttestedWorkerProviderEndpoint::ChatGptCodexResponses => {
            Box::pin(complete_responses_stream(
                worker_config,
                relay_channel,
                http_client,
                credential,
                request,
                endpoint,
            ))
        }
        _ => Box::pin(complete_non_responses_stream(
            worker_config,
            relay_channel,
            http_client,
            credential,
            request,
        )),
    }
}

async fn complete_responses_stream(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &mut CompletionRequest,
    endpoint: AttestedWorkerProviderEndpoint,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    if !source_stream_requested(request) {
        return Ok(UpstreamCompletionStream::from_completion(
            complete_provider_request(
                worker_config,
                relay_channel,
                http_client,
                credential,
                request,
            )
            .await?,
            request.observed_upstream.recorder().clone(),
        ));
    }
    if endpoint == AttestedWorkerProviderEndpoint::ChatGptCodexResponses
        || credential.auth_mode.is_codex_subscription_token()
    {
        let (upstream_name, url) = required_codex_route(
            chatgpt_codex_responses_route(endpoint, request)?,
            if endpoint == AttestedWorkerProviderEndpoint::ChatGptCodexResponses {
                "ChatGPT Codex responses"
            } else {
                "OpenAI responses"
            },
        )?;
        return post_chatgpt_codex_json_stream_with_websocket_fallback(
            worker_config,
            relay_channel,
            http_client,
            credential,
            upstream_name,
            url.as_str(),
            request,
        )
        .await;
    }
    let default_url = openai_responses_default_url(request)?;
    let compiled = crate::infrastructure::provider::dispatch::compile_upstream_request(
        worker_config,
        relay_channel,
        credential,
        request,
        TargetTransportKind::Http,
        true,
        false,
        Some(default_url.clone()),
        None,
    )
    .await?;
    post_openai_platform_compiled_json_stream(
        http_client,
        credential,
        "OpenAI responses",
        default_url.as_str(),
        &compiled,
        request,
    )
    .await
}

async fn complete_non_responses_stream(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &mut CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    let endpoint = endpoint_or_default(credential, request);
    match endpoint {
        AttestedWorkerProviderEndpoint::OpenAiChatCompletions => {
            if !source_stream_requested(request) {
                return Ok(UpstreamCompletionStream::from_completion(
                    Box::pin(complete_provider_request(
                        worker_config,
                        relay_channel,
                        http_client,
                        credential,
                        request,
                    ))
                    .await?,
                    request.observed_upstream.recorder().clone(),
                ));
            }
            // Always request usage on streamed OpenAI Chat Completions for billing receipts.
            let compiled = crate::infrastructure::provider::dispatch::compile_upstream_request(
                worker_config,
                relay_channel,
                credential,
                request,
                TargetTransportKind::Http,
                true,
                true,
                None,
                None,
            )
            .await?;
            let url = compiled.outbound.url.clone();
            if url.trim().is_empty() {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
                    "resolve upstream endpoint",
                    "the fixed channel configuration has no endpoint for this operation",
                ));
            }
            post_openai_platform_compiled_json_stream(
                http_client,
                credential,
                "OpenAI chat completions",
                url.as_str(),
                &compiled,
                request,
            )
            .await
        }
        AttestedWorkerProviderEndpoint::OpenAiImagesGenerations
        | AttestedWorkerProviderEndpoint::OpenAiImagesEdits
            if credential.auth_mode.is_codex_subscription_token() =>
        {
            let action = if endpoint == AttestedWorkerProviderEndpoint::OpenAiImagesEdits {
                ImageAction::Edit
            } else {
                ImageAction::Generate
            };
            let (body, multipart_parts) = if action == ImageAction::Edit
                && request.wire.body_bytes.is_some()
            {
                let (bytes, content_type) = request_raw_body(request)?;
                let parts =
                    codex_image_edit_parts_from_multipart(&bytes, &content_type, request)?;
                (SourceText::from("{}"), parts)
            } else {
                (image_request_body(request)?, Vec::new())
            };
            Ok(UpstreamCompletionStream::from_completion(
                post_chatgpt_codex_image_request(
                    worker_config,
                    relay_channel,
                    http_client,
                    credential,
                    body,
                    multipart_parts,
                    request,
                    action,
                )
                .await?,
                request.observed_upstream.recorder().clone(),
            ))
        }
        AttestedWorkerProviderEndpoint::OpenAiImagesGenerations
            if source_stream_requested(request) =>
        {
            let body = image_request_body(request)?;
            let url = endpoints::request_url(request, AuxiliaryOperation::ImagesGenerations)?;
            post_openai_platform_source_json_stream(
                http_client,
                credential,
                "OpenAI images generations",
                &url,
                &body,
                request,
            )
            .await
        }
        AttestedWorkerProviderEndpoint::OpenAiImagesEdits if source_stream_requested(request) => {
            let url = endpoints::request_url(request, AuxiliaryOperation::ImagesEdits)?;
            if request.wire.body_bytes.is_some() {
                let (body, content_type) = request_raw_body(request)?;
                validate_multipart_image_prompt(&body, &content_type)?;
                validate_multipart_image_permission(&body, &content_type, request)?;
                return post_openai_platform_raw_body_stream(
                    http_client,
                    credential,
                    "OpenAI images edits",
                    &url,
                    request,
                )
                .await;
            }
            let body = image_request_body(request)?;
            post_openai_platform_source_json_stream(
                http_client,
                credential,
                "OpenAI images edits",
                &url,
                &body,
                request,
            )
            .await
        }
        _ => Ok(UpstreamCompletionStream::from_completion(
            Box::pin(complete_provider_request(
                worker_config,
                relay_channel,
                http_client,
                credential,
                request,
            ))
            .await?,
            request.observed_upstream.recorder().clone(),
        )),
    }
}

pub(crate) async fn probe_account(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request_fingerprint: Option<&RequestFingerprintContext>,
    progress: Option<&dyn crate::ports::probe_progress::ProbeProgress>,
) -> UpstreamAccountProbe {
    use crate::ports::probe_progress::{ProbeStage, ProbeState, finish, report};
    if credential.auth_mode.is_codex_subscription_token() {
        report(progress, ProbeStage::Quota, ProbeState::Running).await;
        let health = probe_chatgpt_wham_usage(http_client, credential, request_fingerprint).await;
        finish(
            progress,
            ProbeStage::Quota,
            health.successful,
            health.failure.as_ref(),
        )
        .await;
        if !health.successful {
            return health;
        }
        report(progress, ProbeStage::Capabilities, ProbeState::Running).await;
        let mut capabilities =
            probe_chatgpt_models(http_client, credential, request_fingerprint).await;
        finish(
            progress,
            ProbeStage::Capabilities,
            capabilities.successful,
            capabilities.failure.as_ref(),
        )
        .await;
        if !health.quota_windows.is_empty() {
            capabilities.quota_windows = health.quota_windows;
            capabilities.quota_windows_authoritative = health.quota_windows_authoritative;
        }
        if health.observed_account_tier.is_some() {
            capabilities.observed_account_tier = health.observed_account_tier;
        }
        return capabilities;
    }
    report(progress, ProbeStage::Quota, ProbeState::Skipped).await;
    report(progress, ProbeStage::Capabilities, ProbeState::Running).await;
    let pinned = match request_fingerprint.observation_configuration() {
        Ok(pinned) => pinned,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let url = match endpoints::credential_url(
        credential,
        request_fingerprint,
        AuxiliaryOperation::Models,
    ) {
        Ok(url) => url,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };

    let request = match UpstreamHttpRequest::get(url).bearer_auth(&credential.access_token) {
        Ok(request) => request,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let response = match http_client.send_probe(request).await {
        Ok(response) => response,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let result = account_probe_from_response_with_capabilities(
        Some(&pinned),
        &credential.channel_id,
        &credential.llm_provider_code,
        &credential.channel_code,
        credential.auth_mode,
        Some(credential.access_token.as_str()),
        response,
        |body| {
            use crate::domain::api_key_execution::ModelCapabilityEndpoint;
            model_capability_snapshot_json(
                &pinned,
                body,
                primerouter_compat_contract::ProviderId::OpenAi.as_str(),
                "openai_models",
                &[
                    ModelCapabilityEndpoint::ChatCompletions,
                    ModelCapabilityEndpoint::Completions,
                    ModelCapabilityEndpoint::Responses,
                    ModelCapabilityEndpoint::ResponsesWebsocket,
                    ModelCapabilityEndpoint::ImagesGenerations,
                    ModelCapabilityEndpoint::ImagesEdits,
                    ModelCapabilityEndpoint::ImagesVariations,
                    ModelCapabilityEndpoint::ImagesPartial,
                    ModelCapabilityEndpoint::Embeddings,
                    ModelCapabilityEndpoint::Audio,
                    ModelCapabilityEndpoint::Models,
                ],
            )
        },
    )
    .await;
    finish(
        progress,
        ProbeStage::Capabilities,
        result.successful,
        result.failure.as_ref(),
    )
    .await;
    result
}

pub(crate) async fn probe_account_usage(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request_fingerprint: Option<&RequestFingerprintContext>,
) -> UpstreamAccountProbe {
    if credential.auth_mode.is_codex_subscription_token() {
        return probe_chatgpt_wham_usage(http_client, credential, request_fingerprint).await;
    }
    UpstreamAccountProbe::from_failure_decision(
        ErrorClassifier::classify_status(
            AttestedWorkerApiStatus::Runtime(
                AttestedWorkerRuntimeStatus::AccountUsageProbeUnsupported,
            ),
            "The upstream account does not expose a queryable usage endpoint",
        ),
        Vec::new(),
        false,
    )
}

fn required_codex_route(
    route: Option<(&'static str, String)>,
    endpoint_name: &str,
) -> AttestedWorkerResult<(&'static str, String)> {
    route.ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CodexUpstreamRouteMissing,
            "resolve Codex upstream route",
            format!("{endpoint_name} does not have a Codex upstream route"),
        )
    })
}
