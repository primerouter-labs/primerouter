use crate::application::model_catalog::{load_model_detail, load_model_list};
use crate::application::provider_api::{
    ClientProviderApiService, IMAGE_STREAM_IDLE_TIMEOUT, ProviderApiRequest,
    RelayCompletionOpenedStream, RelayCompletionPrefetch, RelayCompletionResultWithHistory,
    TEXT_STREAM_IDLE_TIMEOUT, cache_session_key_from_request_json,
    completion_route_hints_with_history, estimate_local_token_count,
    execute_chat_completions_endpoint, execute_completions_endpoint, execute_messages_endpoint,
    execute_raw_body_endpoint, execute_raw_json_endpoint,
    execute_responses_endpoint_with_operation_path_and_history, inbound_operation,
    open_relay_completion, resolve_completion_request_model_in_body_tracking,
    responses_subpath_suffix, stored_response_from_upstream_response_with_request,
};
use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::model_catalog::{Model, ModelList};
use crate::domain::provider_api::{InboundOperation, RelayCompletionResult};
use crate::domain::response_store::StoredResponse;
use crate::ports::model_catalog::ModelCatalogSource;
use crate::ports::response_store::ResponseHistoryReader;
use primerouter_trust::new_request_id;
use std::time::Duration;

// Keep the HTTP response uncommitted until Relay either produces model output or
// explicitly asks the client to prepare a fresh route. AttestedWorker text streams use
// a 180-second idle bound and Relay gets an additional window to finish its
// same-worker account decision.
const COMPLETION_PREOUTPUT_RETRY_WAIT: Duration = Duration::from_secs(200);

#[derive(Debug)]
pub(crate) enum ProviderGatewayResponse {
    ModelList(ModelList),
    Model(Model),
    TokenCountEstimate {
        request_id: String,
        estimate: crate::domain::token_count::TokenCountEstimate,
    },
    Error {
        status: u16,
        error_type: &'static str,
        code: &'static str,
        message: &'static str,
    },
    BufferedRawCompat(RelayCompletionResult),
    BufferedChatCompletionsCompat(RelayCompletionResult),
    BufferedResponsesCompat(RelayCompletionResult),
    BufferedResponsesCompatWithHistory(RelayCompletionResultWithHistory),
    CompletionSseStream(RelayCompletionGatewaySseStream),
    BufferedMessagesCompat(RelayCompletionResult),
}

pub(crate) struct RelayCompletionGatewaySseStream {
    pub(crate) opened: RelayCompletionOpenedStream,
    pub(crate) inbound_operation: InboundOperation,
    pub(crate) content_type: &'static str,
    pub(crate) idle_timeout: Duration,
    pub(crate) keepalive: Option<CompletionSseKeepalive>,
    pub(crate) history_capture: Option<ResponsesSseHistoryCapture>,
}

pub(crate) struct ResponsesSseHistoryCapture {
    platform_request_id: String,
    request_body: serde_json::Value,
    cache_session_key: Option<String>,
}

impl ResponsesSseHistoryCapture {
    pub(crate) fn finish(self, body: &[u8]) -> Option<StoredResponse> {
        let mut record = stored_response_from_upstream_response_with_request(
            body,
            self.request_body,
            self.cache_session_key,
        )?;
        record.platform_request_id = Some(self.platform_request_id);
        Some(record)
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum CompletionSseKeepalive {
    OpenAiComment,
    ClaudeCodeNoop,
}

struct ResponseHistoryAccess<'a>(&'a dyn ResponseHistoryReader);

impl ResponseHistoryAccess<'_> {
    fn reader(&self) -> &dyn ResponseHistoryReader {
        self.0
    }
}

impl std::fmt::Debug for RelayCompletionGatewaySseStream {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RelayCompletionGatewaySseStream")
            .field("request_id", &self.opened.request_id)
            .field("model", &self.opened.model)
            .field("inbound_operation", &self.inbound_operation)
            .field("content_type", &self.content_type)
            .field("idle_timeout", &self.idle_timeout)
            .field("keepalive", &self.keepalive)
            .field("captures_history", &self.history_capture.is_some())
            .finish_non_exhaustive()
    }
}

fn execute_provider_gateway_route_with_history(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    model_catalog: &dyn ModelCatalogSource,
    response_history: ResponseHistoryAccess<'_>,
    request: &mut ProviderApiRequest<'_>,
    method: &str,
    route: &str,
) -> UserClientResult<Option<ProviderGatewayResponse>> {
    let response = match (method, route) {
        ("GET", "/v1/models") | ("GET", "/v1beta/openai/models") => {
            ProviderGatewayResponse::ModelList(load_model_list(model_catalog, config)?)
        }
        ("GET", route)
            if route.starts_with("/v1/models/") || route.starts_with("/v1beta/openai/models/") =>
        {
            let model_id = route
                .strip_prefix("/v1/models/")
                .or_else(|| route.strip_prefix("/v1beta/openai/models/"))
                .unwrap_or("")
                .trim()
                .trim_matches('/');
            let model_id = decode_route_component(model_id).unwrap_or_else(|| model_id.to_string());
            match load_model_detail(model_catalog, config, &model_id)? {
                Some(model) => ProviderGatewayResponse::Model(model),
                None => ProviderGatewayResponse::Error {
                    status: 404,
                    error_type: "invalid_request_error",
                    code: "model_not_found",
                    message: "model not found",
                },
            }
        }

        ("POST", "/v1/chat/completions") if request_json_stream_flag(request) => {
            ProviderGatewayResponse::CompletionSseStream(open_chat_completions_stream_endpoint(
                service,
                config,
                request,
                Some(response_history.reader()),
            )?)
        }
        ("POST", "/v1/chat/completions") => ProviderGatewayResponse::BufferedChatCompletionsCompat(
            execute_chat_completions_endpoint(
                service,
                config,
                Some(response_history.reader()),
                request,
            )?,
        ),
        ("POST", "/v1/completions") if request_json_stream_flag(request) => {
            let value = request.take_json_body()?;
            ProviderGatewayResponse::CompletionSseStream(open_json_stream_endpoint(
                service,
                config,
                request,
                None,
                "openai.completions",
                None,
                value,
            )?)
        }
        ("POST", "/v1/completions") => ProviderGatewayResponse::BufferedRawCompat(
            execute_completions_endpoint(service, config, request)?,
        ),
        ("POST", "/v1/alpha/search") | ("POST", "/alpha/search") => {
            ProviderGatewayResponse::BufferedRawCompat(execute_raw_json_endpoint(
                service,
                config,
                "openai.alpha_search",
                request,
            )?)
        }
        ("POST", "/v1/responses/input_tokens") => ProviderGatewayResponse::TokenCountEstimate {
            request_id: request.request_id.clone(),
            estimate: estimate_local_token_count(
                service,
                config,
                InboundOperation::OpenAiResponsesInputTokens,
                Some(response_history.reader()),
                request,
            )?,
        },
        ("POST", route) if route == "/v1/responses" || route.starts_with("/v1/responses/") => {
            let operation_path = responses_subpath_suffix(route);
            if request_json_stream_flag(request) {
                ProviderGatewayResponse::CompletionSseStream(open_responses_stream_endpoint(
                    service,
                    config,
                    Some(response_history.reader()),
                    request,
                    operation_path.as_deref(),
                )?)
            } else {
                ProviderGatewayResponse::BufferedResponsesCompatWithHistory(
                    execute_responses_endpoint_with_operation_path_and_history(
                        service,
                        config,
                        response_history.reader(),
                        request,
                        operation_path.as_deref(),
                    )?,
                )
            }
        }
        ("POST", "/v1/messages") if request_json_stream_flag(request) => {
            ProviderGatewayResponse::CompletionSseStream(open_messages_stream_endpoint(
                service,
                config,
                request,
                Some(response_history.reader()),
            )?)
        }
        ("POST", "/v1/messages") => ProviderGatewayResponse::BufferedMessagesCompat(
            execute_messages_endpoint(service, config, Some(response_history.reader()), request)?,
        ),
        ("POST", "/v1/messages/count_tokens") => ProviderGatewayResponse::TokenCountEstimate {
            request_id: request.request_id.clone(),
            estimate: estimate_local_token_count(
                service,
                config,
                InboundOperation::ClaudeCountTokens,
                None,
                request,
            )?,
        },

        ("POST", "/v1/images/generations") => ProviderGatewayResponse::BufferedRawCompat(
            execute_raw_json_endpoint(service, config, "openai.images_generations", request)?,
        ),
        ("POST", "/v1/images/edits") => {
            let result = if request.body_is_json() {
                execute_raw_json_endpoint(service, config, "openai.images_edits", request)?
            } else {
                execute_raw_body_endpoint(service, config, "openai.images_edits", request)?
            };
            ProviderGatewayResponse::BufferedRawCompat(result)
        }

        _ => return Ok(None),
    };
    Ok(Some(response))
}

pub(crate) fn execute_provider_gateway_route_with_history_reader(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    model_catalog: &dyn ModelCatalogSource,
    response_reader: &dyn ResponseHistoryReader,
    request: &mut ProviderApiRequest<'_>,
    method: &str,
    route: &str,
) -> UserClientResult<Option<ProviderGatewayResponse>> {
    execute_provider_gateway_route_with_history(
        service,
        config,
        model_catalog,
        ResponseHistoryAccess(response_reader),
        request,
        method,
        route,
    )
}

fn open_responses_stream_endpoint(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    response_store: Option<&dyn crate::ports::response_store::ResponseHistoryReader>,
    request: &mut ProviderApiRequest<'_>,
    operation_path: Option<&str>,
) -> UserClientResult<RelayCompletionGatewaySseStream> {
    let value = request.take_json_body()?;
    open_json_stream_endpoint(
        service,
        config,
        request,
        response_store,
        primerouter_core::protocol::operation::OPENAI_RESPONSES,
        operation_path,
        value,
    )
}

fn open_chat_completions_stream_endpoint(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    request: &mut ProviderApiRequest<'_>,
    response_store: Option<&dyn crate::ports::response_store::ResponseHistoryReader>,
) -> UserClientResult<RelayCompletionGatewaySseStream> {
    let value = request.take_json_body()?;
    open_json_stream_endpoint(
        service,
        config,
        request,
        response_store,
        primerouter_core::protocol::operation::OPENAI_CHAT_COMPLETIONS,
        None,
        value,
    )
}

fn open_messages_stream_endpoint(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    request: &mut ProviderApiRequest<'_>,
    response_store: Option<&dyn crate::ports::response_store::ResponseHistoryReader>,
) -> UserClientResult<RelayCompletionGatewaySseStream> {
    let value = request.take_json_body()?;
    open_json_stream_endpoint(
        service,
        config,
        request,
        response_store,
        primerouter_core::protocol::operation::CLAUDE_MESSAGES,
        None,
        value,
    )
}

fn open_json_stream_endpoint(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    request: &ProviderApiRequest<'_>,
    response_store: Option<&dyn crate::ports::response_store::ResponseHistoryReader>,
    inbound_operation_name: &str,
    operation_path: Option<&str>,
    mut value: serde_json::Value,
) -> UserClientResult<RelayCompletionGatewaySseStream> {
    let inbound_operation = inbound_operation(inbound_operation_name)?;
    crate::application::provider_api::admit_completion_request(
        inbound_operation,
        &value,
        request.public_contract.clone(),
    )?;
    let mut body_mutated = false;
    let initial_model = resolve_completion_request_model_in_body_tracking(
        config,
        inbound_operation,
        &mut value,
        &mut body_mutated,
    )?;
    let mut active_model = initial_model.clone();
    let fallback_candidates = config.fallback_models_for(&initial_model);
    let mut fallback_index = 0_usize;
    let mut fallback_from_model: Option<String> = None;
    let allow_semantic_retry = inbound_operation == InboundOperation::OpenAiResponses;
    let mut retried_previous_response_not_found = false;
    let mut retried_invalid_encrypted_content = false;
    let mut retry_of_request_id: Option<String> = None;
    let mut attempt_request_id = request.request_id.clone();

    let (opened, cache_session_key, request_characteristics) = loop {
        let route_hints =
            completion_route_hints_with_history(inbound_operation, &value, response_store)?;
        let body_json = request.bound_json_text(&value, &active_model, body_mutated)?;
        let mut cache_session_key =
            cache_session_key_from_request_json(request, &value, response_store);
        if let Some(thread) = request
            .agent_context
            .codex_thread
            .as_ref()
            .filter(|thread| thread.guardian)
        {
            cache_session_key = Some(format!("codex-review:{}", thread.thread_id));
        }
        let request_characteristics = route_hints.request_characteristics;
        let requested_reasoning_effort = route_hints.reasoning_effort.as_deref();
        let history_records = crate::application::provider_api::completion_response_history_items(
            &value,
            Some(&request.headers),
            response_store,
        );
        let response_history =
            crate::application::provider_api::borrow_response_history_items(&history_records);
        let reasoning_content_by_id =
            crate::application::response_store::reasoning_content_by_id(&value, response_store);
        let mut agent_context = crate::application::provider_api::agent_context_with_history(
            request,
            Some(&value),
            &response_history,
        );
        crate::application::provider_api::bind_codex_parent_request(
            &mut agent_context,
            &value,
            response_store,
        );
        let upstream_headers = request.native_upstream_headers();
        let reasoning_intent = primerouter_core::relay::RequestReasoningIntent::from_request(
            inbound_operation.as_wire_name(),
            &value,
        );
        let requested_service_tier =
            crate::application::provider_api::resolve_effective_service_tier(
                config,
                operation_path,
                Some(&value),
                Some(&request.headers),
                &active_model,
            );
        let request_id = attempt_request_id.clone();
        let try_advance_model_fallback = |error: &UserClientError,
                                          active_model: &mut String,
                                          fallback_index: &mut usize,
                                          fallback_from_model: &mut Option<String>,
                                          value: &mut serde_json::Value|
         -> bool {
            if !crate::application::provider_api::is_model_fallback_eligible_error(error)
                || request_characteristics
                    .contains(&crate::domain::provider_api::RequestCharacteristic::ImageGeneration)
            {
                return false;
            }
            while *fallback_index < fallback_candidates.len() {
                let candidate = fallback_candidates[*fallback_index].trim().to_string();
                *fallback_index += 1;
                if candidate.is_empty() || candidate == *active_model {
                    continue;
                }
                if let Some(object) = value.as_object_mut() {
                    object.insert(
                        "model".to_string(),
                        serde_json::Value::String(candidate.clone()),
                    );
                }
                *active_model = candidate;
                *fallback_from_model = Some(initial_model.clone());
                return true;
            }
            false
        };
        let mut opened = match open_relay_completion(
            service,
            crate::application::provider_api::RelayCompletionRequest {
                public_contract: &request.public_contract,
                agent_context: Some(&agent_context),
                config,
                request_id: &request_id,
                model: &active_model,
                cache_session_key: cache_session_key.as_deref(),
                inbound_operation,
                operation_path,
                request_characteristics: request_characteristics.as_slice(),
                body_json: Some(body_json.as_ref()),
                body_bytes_base64: None,
                body_content_type: None,
                upstream_headers: upstream_headers.as_ref(),
                completion_response_history: (!response_history.is_empty())
                    .then_some(response_history.as_slice()),
                reasoning_content_by_id: (!reasoning_content_by_id.is_empty())
                    .then_some(&reasoning_content_by_id),
                retry_of_request_id: retry_of_request_id.as_deref(),
                request_type: crate::domain::provider_api::RelayRequestType::Stream,
                requested_reasoning_effort,
                precomputed_reasoning_intent: Some(&reasoning_intent),
                precomputed_service_tier: Some(requested_service_tier.as_deref()),
                fallback_from_model: fallback_from_model.as_deref(),
            },
        ) {
            Ok(opened) => opened,
            Err(error) => {
                if allow_semantic_retry
                    && let Some(kind) =
                        crate::application::provider_api::semantic_error_kind_from_error(&error)
                    && try_consume_http_semantic_retry(
                        kind,
                        &mut value,
                        response_store,
                        &mut retried_previous_response_not_found,
                        &mut retried_invalid_encrypted_content,
                    )
                {
                    body_mutated = true;
                    retry_of_request_id = Some(request_id);
                    attempt_request_id = new_request_id();
                    continue;
                }
                if try_advance_model_fallback(
                    &error,
                    &mut active_model,
                    &mut fallback_index,
                    &mut fallback_from_model,
                    &mut value,
                ) {
                    body_mutated = true;
                    retry_of_request_id = None;
                    attempt_request_id = new_request_id();
                    continue;
                }
                return Err(error);
            }
        };
        match opened.prefetch_first_result(COMPLETION_PREOUTPUT_RETRY_WAIT, inbound_operation_name)
        {
            Err(error) => {
                opened.finalize_unreceipted_error(&error);
                if allow_semantic_retry
                    && let Some(kind) =
                        crate::application::provider_api::semantic_error_kind_from_error(&error)
                    && try_consume_http_semantic_retry(
                        kind,
                        &mut value,
                        response_store,
                        &mut retried_previous_response_not_found,
                        &mut retried_invalid_encrypted_content,
                    )
                {
                    let _ = opened.relay_stream.close();
                    body_mutated = true;
                    retry_of_request_id = Some(request_id);
                    attempt_request_id = new_request_id();
                    continue;
                }
                if try_advance_model_fallback(
                    &error,
                    &mut active_model,
                    &mut fallback_index,
                    &mut fallback_from_model,
                    &mut value,
                ) {
                    let _ = opened.relay_stream.close();
                    body_mutated = true;
                    retry_of_request_id = None;
                    attempt_request_id = new_request_id();
                    continue;
                }
                return Err(error);
            }
            Ok(RelayCompletionPrefetch::Ready) => {
                if allow_semantic_retry
                    && let Some(kind) = opened.prefetched_inline_semantic_error.take()
                    && try_consume_http_semantic_retry(
                        kind,
                        &mut value,
                        response_store,
                        &mut retried_previous_response_not_found,
                        &mut retried_invalid_encrypted_content,
                    )
                {
                    let _ = opened.relay_stream.close();
                    body_mutated = true;
                    retry_of_request_id = Some(request_id);
                    attempt_request_id = new_request_id();
                    continue;
                }
                break (opened, cache_session_key, request_characteristics);
            }
            Ok(RelayCompletionPrefetch::FreshRouteRetryRequired(reason))
                if !request_characteristics.contains(
                    &crate::domain::provider_api::RequestCharacteristic::ImageGeneration,
                ) =>
            {
                let retry_error = match opened.prefetched_error.take() {
                    Some(identity) => UserClientError::from_relay_error(Some(identity), reason),
                    None => UserClientError::new(
                        UserClientApiStatus::RelayFreshRouteRetryFailed,
                        reason,
                    ),
                };
                opened.finalize_unreceipted_error(&retry_error);
                let _ = opened.relay_stream.close();
                retry_of_request_id = Some(request_id);
                attempt_request_id = new_request_id();
            }
            Ok(RelayCompletionPrefetch::FreshRouteRetryRequired(reason)) => {
                let error = match opened.prefetched_error.take() {
                    Some(identity) => UserClientError::from_relay_error(Some(identity), reason),
                    None => UserClientError::new(
                        UserClientApiStatus::RelayFreshRouteRetryFailed,
                        reason,
                    ),
                };
                opened.finalize_unreceipted_error(&error);
                let _ = opened.relay_stream.close();
                return Err(error);
            }
            Ok(RelayCompletionPrefetch::Cancelled) => {
                opened.finalize_unreceipted_cancel("Completion request was cancelled");
                let _ = opened.relay_stream.close();
                return Err(UserClientError::new(
                    UserClientApiStatus::SseResponseWriteFailed,
                    "Completion request was cancelled",
                )
                .with_response_write_failure(200, true));
            }
            Ok(RelayCompletionPrefetch::Failed(reason)) => {
                let _ = opened.relay_stream.close();
                let semantic_kind = opened
                    .prefetched_error
                    .as_ref()
                    .and_then(|identity| {
                        crate::application::provider_api::semantic_error_kind_from_biz_code(
                            identity.biz_code(),
                        )
                    })
                    .or(opened.prefetched_inline_semantic_error.take());
                let error = match opened.prefetched_error.take() {
                    Some(identity) => UserClientError::from_relay_error(Some(identity), reason),
                    None => {
                        UserClientError::new(UserClientApiStatus::CompletionStreamClosed, reason)
                    }
                };
                opened.finalize_unreceipted_error(&error);
                if allow_semantic_retry
                    && let Some(kind) = semantic_kind
                    && try_consume_http_semantic_retry(
                        kind,
                        &mut value,
                        response_store,
                        &mut retried_previous_response_not_found,
                        &mut retried_invalid_encrypted_content,
                    )
                {
                    body_mutated = true;
                    retry_of_request_id = Some(request_id);
                    attempt_request_id = new_request_id();
                    continue;
                }
                if try_advance_model_fallback(
                    &error,
                    &mut active_model,
                    &mut fallback_index,
                    &mut fallback_from_model,
                    &mut value,
                ) {
                    body_mutated = true;
                    retry_of_request_id = None;
                    attempt_request_id = new_request_id();
                    continue;
                }
                return Err(error);
            }
        }
    };
    let history_capture = (inbound_operation_name
        == primerouter_core::protocol::operation::OPENAI_RESPONSES)
        .then(|| ResponsesSseHistoryCapture {
            platform_request_id: opened.request_id.clone(),
            request_body: value,
            cache_session_key,
        });
    let idle_timeout = if request_characteristics
        .contains(&crate::domain::provider_api::RequestCharacteristic::ImageGeneration)
    {
        IMAGE_STREAM_IDLE_TIMEOUT
    } else {
        TEXT_STREAM_IDLE_TIMEOUT
    };
    Ok(RelayCompletionGatewaySseStream {
        opened,
        inbound_operation,
        content_type: "text/event-stream; charset=utf-8",
        idle_timeout,
        keepalive: completion_sse_keepalive(inbound_operation_name, request),
        history_capture,
    })
}

fn try_consume_http_semantic_retry(
    kind: crate::domain::realtime::UpstreamErrorKind,
    value: &mut serde_json::Value,
    response_store: Option<&dyn ResponseHistoryReader>,
    retried_previous_response_not_found: &mut bool,
    retried_invalid_encrypted_content: &mut bool,
) -> bool {
    let budget = match kind {
        crate::domain::realtime::UpstreamErrorKind::PreviousResponseNotFound => {
            retried_previous_response_not_found
        }
        crate::domain::realtime::UpstreamErrorKind::InvalidEncryptedContent => {
            retried_invalid_encrypted_content
        }
        _ => return false,
    };
    if *budget {
        return false;
    }
    if crate::application::realtime::history::try_http_responses_semantic_recovery(
        value,
        kind,
        response_store,
    ) {
        *budget = true;
        true
    } else {
        false
    }
}

fn completion_sse_keepalive(
    inbound_operation_name: &str,
    request: &ProviderApiRequest<'_>,
) -> Option<CompletionSseKeepalive> {
    if inbound_operation_name.starts_with("openai.") {
        return Some(CompletionSseKeepalive::OpenAiComment);
    }
    (inbound_operation_name == primerouter_core::protocol::operation::CLAUDE_MESSAGES
        && request
            .header("user-agent")
            .is_some_and(claude_code_supports_noop_delta_keepalive))
    .then_some(CompletionSseKeepalive::ClaudeCodeNoop)
}

fn claude_code_supports_noop_delta_keepalive(user_agent: &str) -> bool {
    let normalized = user_agent.trim().to_ascii_lowercase();
    let Some(version) = normalized
        .strip_prefix("claude-cli/")
        .and_then(|value| value.split_whitespace().next())
    else {
        return false;
    };
    let mut parts = version.split('.').map(str::parse::<u64>);
    let (Some(Ok(major)), Some(Ok(minor)), Some(Ok(patch))) =
        (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    (major, minor, patch) >= (2, 1, 193)
}

fn request_json_stream_flag(request: &ProviderApiRequest<'_>) -> bool {
    request
        .json_body
        .as_ref()
        .and_then(|value| value.get("stream"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

fn decode_route_component(value: &str) -> Option<String> {
    let mut output = Vec::with_capacity(value.len());
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let high = hex_value(bytes[index + 1])?;
                let low = hex_value(bytes[index + 2])?;
                output.push((high << 4) | low);
                index += 3;
            }
            b'%' => return None,
            byte => {
                output.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(output).ok()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
