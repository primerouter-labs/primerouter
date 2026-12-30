use crate::application::model_catalog::{load_model_detail, load_model_list};
use crate::application::provider_api::{
    ClientProviderApiService, IMAGE_STREAM_IDLE_TIMEOUT, ProviderApiRequest,
    RelayCompletionOpenedStream, RelayCompletionPrefetch, RelayCompletionResultWithHistory,
    TEXT_STREAM_IDLE_TIMEOUT, cache_session_key_from_request_json,
    completion_route_hints_with_history, estimate_local_token_count,
    execute_chat_completions_endpoint, execute_completions_endpoint,
    execute_google_generate_content_endpoint, execute_messages_endpoint, execute_raw_body_endpoint,
    execute_raw_json_endpoint, execute_responses_endpoint_with_operation_path_and_history,
    execute_upstream_file_access, execute_upstream_file_upload, extract_referenced_file_ids,
    inbound_operation, multipart_text_field, open_relay_completion,
    resolve_completion_request_model_in_body_tracking, responses_subpath_suffix,
    stored_response_from_upstream_response_with_request,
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

// Keep the HTTP response uncommitted while Relay can still switch accounts or
// return an accurate HTTP error status, without exceeding common reverse-proxy
// TTFB limits (e.g. Nginx 60s / Cloudflare 100s).
const COMPLETION_PREOUTPUT_RETRY_WAIT: Duration = Duration::from_secs(45);

#[derive(Debug)]
pub(crate) enum ProviderGatewayResponse {
    ModelList(ModelList),
    Model(Model),
    JsonValue(serde_json::Value),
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
    pub(crate) keepalive: CompletionSseKeepalive,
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
    Comment,
    AnthropicPing,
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
                primerouter_core::protocol::operation::OPENAI_COMPLETIONS,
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
                primerouter_core::protocol::operation::OPENAI_ALPHA_SEARCH,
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
            execute_raw_json_endpoint(
                service,
                config,
                primerouter_core::protocol::operation::OPENAI_IMAGES_GENERATIONS,
                request,
            )?,
        ),
        ("POST", "/v1/images/edits") => {
            let result = if request.body_is_json() {
                execute_raw_json_endpoint(
                    service,
                    config,
                    primerouter_core::protocol::operation::OPENAI_IMAGES_EDITS,
                    request,
                )?
            } else {
                execute_raw_body_endpoint(
                    service,
                    config,
                    primerouter_core::protocol::operation::OPENAI_IMAGES_EDITS,
                    request,
                )?
            };
            ProviderGatewayResponse::BufferedRawCompat(result)
        }

        ("POST", "/v1/audio/speech") if request_audio_speech_sse_flag(request) => {
            let value = request.take_json_body()?;
            ProviderGatewayResponse::CompletionSseStream(open_json_stream_endpoint(
                service,
                config,
                request,
                None,
                primerouter_core::protocol::operation::OPENAI_AUDIO_SPEECH,
                None,
                value,
            )?)
        }
        ("POST", "/v1/audio/speech") => ProviderGatewayResponse::BufferedRawCompat(
            execute_raw_json_endpoint(
                service,
                config,
                primerouter_core::protocol::operation::OPENAI_AUDIO_SPEECH,
                request,
            )?,
        ),
        ("POST", "/v1/audio/transcriptions") => {
            if request_raw_or_json_stream_flag(request) {
                ProviderGatewayResponse::CompletionSseStream(open_audio_multipart_stream_endpoint(
                    service,
                    config,
                    request,
                    primerouter_core::protocol::operation::OPENAI_AUDIO_TRANSCRIPTIONS,
                )?)
            } else {
                let result = if request.body_is_json() {
                    execute_raw_json_endpoint(
                        service,
                        config,
                        primerouter_core::protocol::operation::OPENAI_AUDIO_TRANSCRIPTIONS,
                        request,
                    )?
                } else {
                    execute_raw_body_endpoint(
                        service,
                        config,
                        primerouter_core::protocol::operation::OPENAI_AUDIO_TRANSCRIPTIONS,
                        request,
                    )?
                };
                ProviderGatewayResponse::BufferedRawCompat(result)
            }
        }
        ("POST", "/v1/audio/translations") => {
            if request_raw_or_json_stream_flag(request) {
                ProviderGatewayResponse::CompletionSseStream(open_audio_multipart_stream_endpoint(
                    service,
                    config,
                    request,
                    primerouter_core::protocol::operation::OPENAI_AUDIO_TRANSLATIONS,
                )?)
            } else {
                let result = if request.body_is_json() {
                    execute_raw_json_endpoint(
                        service,
                        config,
                        primerouter_core::protocol::operation::OPENAI_AUDIO_TRANSLATIONS,
                        request,
                    )?
                } else {
                    execute_raw_body_endpoint(
                        service,
                        config,
                        primerouter_core::protocol::operation::OPENAI_AUDIO_TRANSLATIONS,
                        request,
                    )?
                };
                ProviderGatewayResponse::BufferedRawCompat(result)
            }
        }

        ("GET", "/v1/files") => ProviderGatewayResponse::JsonValue(
            service
                .trust_verifier
                .list_upstream_files(config, request.query.as_deref())?,
        ),
        ("POST", "/v1/files") => ProviderGatewayResponse::BufferedRawCompat(
            execute_upstream_file_upload(service, config, request)?,
        ),
        ("GET", route) if route.starts_with("/v1/files/") => {
            let Some((file_id, content)) = parse_openai_files_route(route) else {
                return Ok(None);
            };
            ProviderGatewayResponse::BufferedRawCompat(execute_upstream_file_access(
                service,
                config,
                request,
                &file_id,
                primerouter_core::protocol::HttpMethod::Get,
                content,
            )?)
        }
        ("DELETE", route) if route.starts_with("/v1/files/") => {
            let Some((file_id, false)) = parse_openai_files_route(route) else {
                return Ok(None);
            };
            ProviderGatewayResponse::BufferedRawCompat(execute_upstream_file_access(
                service,
                config,
                request,
                &file_id,
                primerouter_core::protocol::HttpMethod::Delete,
                false,
            )?)
        }

        ("GET", "/v1beta/models") => {
            let models = load_model_list(model_catalog, config)?;
            let google_models: Vec<serde_json::Value> = models
                .data
                .into_iter()
                .map(|model| {
                    serde_json::json!({
                        "name": format!("models/{}", model.id),
                        "baseModelId": model.id,
                        "displayName": model.id,
                        "supportedGenerationMethods": ["generateContent", "streamGenerateContent"],
                    })
                })
                .collect();
            ProviderGatewayResponse::JsonValue(serde_json::json!({ "models": google_models }))
        }
        ("GET", route)
            if route.starts_with("/v1beta/models/")
                && !route.ends_with(":generateContent")
                && !route.ends_with(":streamGenerateContent") =>
        {
            let model_id = route
                .strip_prefix("/v1beta/models/")
                .unwrap_or("")
                .trim()
                .trim_matches('/');
            let model_id = decode_route_component(model_id).unwrap_or_else(|| model_id.to_string());
            match load_model_detail(model_catalog, config, &model_id)? {
                Some(model) => ProviderGatewayResponse::JsonValue(serde_json::json!({
                    "name": format!("models/{}", model.id),
                    "baseModelId": model.id,
                    "displayName": model.id,
                    "supportedGenerationMethods": ["generateContent", "streamGenerateContent"],
                })),
                None => ProviderGatewayResponse::Error {
                    status: 404,
                    error_type: "invalid_request_error",
                    code: "model_not_found",
                    message: "model not found",
                },
            }
        }
        ("POST", route)
            if route.starts_with("/v1beta/models/") && route.ends_with(":generateContent") =>
        {
            let Some((model, operation_path)) = parse_google_generate_content_route(route, false)
            else {
                return Ok(None);
            };
            ProviderGatewayResponse::BufferedRawCompat(execute_google_generate_content_endpoint(
                service,
                config,
                request,
                &model,
                &operation_path,
            )?)
        }
        ("POST", route)
            if route.starts_with("/v1beta/models/") && route.ends_with(":streamGenerateContent") =>
        {
            let Some((model, operation_path)) = parse_google_generate_content_route(route, true)
            else {
                return Ok(None);
            };
            let value = request.take_json_body()?;
            ProviderGatewayResponse::CompletionSseStream(
                open_google_stream_generate_content_endpoint(
                    service,
                    config,
                    request,
                    &model,
                    &operation_path,
                    value,
                )?,
            )
        }
        ("POST", "/v1beta/interactions") if request_json_stream_flag(request) => {
            let value = request.take_json_body()?;
            ProviderGatewayResponse::CompletionSseStream(open_json_stream_endpoint(
                service,
                config,
                request,
                None,
                primerouter_core::protocol::operation::GOOGLE_INTERACTIONS,
                None,
                value,
            )?)
        }
        ("POST", "/v1beta/interactions") => ProviderGatewayResponse::BufferedRawCompat(
            execute_raw_json_endpoint(
                service,
                config,
                primerouter_core::protocol::operation::GOOGLE_INTERACTIONS,
                request,
            )?,
        ),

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
    let initial_model = if inbound_operation == InboundOperation::GoogleInteractions
        && value.get("model").is_none()
        && let Some(agent) = value
            .get("agent")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
    {
        agent.to_string()
    } else {
        resolve_completion_request_model_in_body_tracking(
            config,
            inbound_operation,
            &mut value,
            &mut body_mutated,
        )?
    };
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
        let body_json = request.bound_json_text_for_operation(
            inbound_operation,
            &value,
            &active_model,
            body_mutated,
        )?;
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
        let referenced_file_ids = if matches!(
            inbound_operation,
            InboundOperation::OpenAiResponses | InboundOperation::OpenAiChatCompletions
        ) {
            extract_referenced_file_ids(&value)
        } else {
            Vec::new()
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
                http_method: None,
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
                referenced_file_ids: referenced_file_ids.as_slice(),
                prepared_route_override: None,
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
        keepalive: completion_sse_keepalive(inbound_operation_name),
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

fn completion_sse_keepalive(inbound_operation_name: &str) -> CompletionSseKeepalive {
    if inbound_operation_name == primerouter_core::protocol::operation::CLAUDE_MESSAGES {
        CompletionSseKeepalive::AnthropicPing
    } else {
        CompletionSseKeepalive::Comment
    }
}

fn request_json_stream_flag(request: &ProviderApiRequest<'_>) -> bool {
    request
        .json_body
        .as_ref()
        .and_then(|value| value.get("stream"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

fn request_audio_speech_sse_flag(request: &ProviderApiRequest<'_>) -> bool {
    request
        .json_body
        .as_ref()
        .and_then(|value| value.get("stream_format"))
        .and_then(serde_json::Value::as_str)
        .is_some_and(|value| value.eq_ignore_ascii_case("sse"))
}

fn request_raw_or_json_stream_flag(request: &ProviderApiRequest<'_>) -> bool {
    if request.body_is_json() {
        return request_json_stream_flag(request);
    }
    request
        .header("content-type")
        .and_then(|ct| multipart_text_field(ct, request.body, "stream"))
        .is_some_and(|val| val.trim().eq_ignore_ascii_case("true"))
}

fn parse_openai_files_route(route: &str) -> Option<(String, bool)> {
    let suffix = route.strip_prefix("/v1/files/")?.trim_end_matches('/');
    if suffix.is_empty() {
        return None;
    }
    let (raw_id, is_content) = if let Some(id) = suffix.strip_suffix("/content") {
        (id, true)
    } else {
        (suffix, false)
    };
    let file_id = decode_route_component(raw_id)?;
    if file_id.is_empty()
        || file_id.len() > 128
        || !file_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return None;
    }
    Some((file_id, is_content))
}

fn parse_google_generate_content_route(route: &str, stream: bool) -> Option<(String, String)> {
    let action = if stream {
        ":streamGenerateContent"
    } else {
        ":generateContent"
    };
    let raw_model = route
        .strip_prefix("/v1beta/models/")?
        .strip_suffix(action)?
        .trim();
    let model = decode_route_component(raw_model)?;
    if model.is_empty()
        || model.contains('/')
        || model.contains('\\')
        || model.contains("..")
        || model.contains('?')
        || model.contains('#')
        || model
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return None;
    }
    Some((model.clone(), format!("/{model}{action}")))
}

fn open_audio_multipart_stream_endpoint(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    request: &ProviderApiRequest<'_>,
    inbound_operation_name: &str,
) -> UserClientResult<RelayCompletionGatewaySseStream> {
    if request.body.is_empty() {
        return Err(UserClientError::new(
            UserClientApiStatus::RequestBodyRequired,
            "request body is required",
        ));
    }
    let content_type = request.header("content-type").ok_or_else(|| {
        UserClientError::new(
            UserClientApiStatus::RequestContentTypeRequired,
            "request content-type is required",
        )
    })?;
    let requested_model =
        multipart_text_field(content_type, request.body, "model").ok_or_else(|| {
            UserClientError::new(
                UserClientApiStatus::MultipartModelRequired,
                "multipart request body model is required",
            )
        })?;
    let inbound_operation = inbound_operation(inbound_operation_name)?;
    let mut agent_context = request.agent_context.clone();
    crate::application::provider_api::populate_local_home_if_missing(
        &mut agent_context,
        request.local_loopback,
    );
    let mut opened = open_relay_completion(
        service,
        crate::application::provider_api::RelayCompletionRequest {
            public_contract: &request.public_contract,
            agent_context: Some(&agent_context),
            config,
            request_id: &request.request_id,
            model: &requested_model,
            cache_session_key: None,
            inbound_operation,
            operation_path: None,
            http_method: None,
            request_characteristics: &[],
            body_json: None,
            body_bytes_base64: Some(request.body),
            body_content_type: Some(content_type),
            upstream_headers: None,
            completion_response_history: None,
            reasoning_content_by_id: None,
            retry_of_request_id: None,
            request_type: crate::domain::provider_api::RelayRequestType::Stream,
            requested_reasoning_effort: None,
            precomputed_reasoning_intent: None,
            precomputed_service_tier: Some(None),
            fallback_from_model: None,
            referenced_file_ids: &[],
            prepared_route_override: None,
        },
    )?;
    match opened.prefetch_first_result(COMPLETION_PREOUTPUT_RETRY_WAIT, inbound_operation_name) {
        Ok(RelayCompletionPrefetch::Ready) => Ok(RelayCompletionGatewaySseStream {
            opened,
            inbound_operation,
            content_type: "text/event-stream; charset=utf-8",
            idle_timeout: TEXT_STREAM_IDLE_TIMEOUT,
            keepalive: CompletionSseKeepalive::Comment,
            history_capture: None,
        }),
        Ok(RelayCompletionPrefetch::Cancelled) => {
            opened.finalize_unreceipted_cancel("Completion request was cancelled");
            let _ = opened.relay_stream.close();
            Err(UserClientError::new(
                UserClientApiStatus::SseResponseWriteFailed,
                "Completion request was cancelled",
            )
            .with_response_write_failure(200, true))
        }
        Ok(RelayCompletionPrefetch::Failed(reason))
        | Ok(RelayCompletionPrefetch::FreshRouteRetryRequired(reason)) => {
            let error = match opened.prefetched_error.take() {
                Some(identity) => UserClientError::from_relay_error(Some(identity), reason),
                None => UserClientError::new(UserClientApiStatus::CompletionStreamClosed, reason),
            };
            opened.finalize_unreceipted_error(&error);
            let _ = opened.relay_stream.close();
            Err(error)
        }
        Err(error) => {
            opened.finalize_unreceipted_error(&error);
            Err(error)
        }
    }
}

fn open_google_stream_generate_content_endpoint(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    request: &ProviderApiRequest<'_>,
    requested_model: &str,
    operation_path: &str,
    value: serde_json::Value,
) -> UserClientResult<RelayCompletionGatewaySseStream> {
    let inbound_operation = InboundOperation::GoogleStreamGenerateContent;
    request
        .public_contract
        .validate_envelope(inbound_operation.as_wire_name(), &value)
        .map_err(crate::application::provider_api::public_request_error)?;
    let resolved_model = config.resolve_effort_variant_model(requested_model, None)?;
    let body_json =
        request.bound_json_text_for_operation(inbound_operation, &value, &resolved_model, false)?;
    let reasoning_intent = primerouter_core::relay::RequestReasoningIntent::from_request(
        inbound_operation.as_wire_name(),
        &value,
    );
    let mut agent_context = request.agent_context.clone();
    crate::application::provider_api::populate_local_home_if_missing(
        &mut agent_context,
        request.local_loopback,
    );
    let effective_operation_path = if resolved_model != requested_model {
        format!("/{resolved_model}:streamGenerateContent")
    } else {
        operation_path.to_string()
    };
    let mut opened = open_relay_completion(
        service,
        crate::application::provider_api::RelayCompletionRequest {
            public_contract: &request.public_contract,
            agent_context: Some(&agent_context),
            config,
            request_id: &request.request_id,
            model: &resolved_model,
            cache_session_key: None,
            inbound_operation,
            operation_path: Some(&effective_operation_path),
            http_method: None,
            request_characteristics: &[],
            body_json: Some(body_json.as_ref()),
            body_bytes_base64: None,
            body_content_type: None,
            upstream_headers: None,
            completion_response_history: None,
            reasoning_content_by_id: None,
            retry_of_request_id: None,
            request_type: crate::domain::provider_api::RelayRequestType::Stream,
            requested_reasoning_effort: None,
            precomputed_reasoning_intent: Some(&reasoning_intent),
            precomputed_service_tier: Some(None),
            fallback_from_model: None,
            referenced_file_ids: &[],
            prepared_route_override: None,
        },
    )?;
    match opened.prefetch_first_result(
        COMPLETION_PREOUTPUT_RETRY_WAIT,
        inbound_operation.as_wire_name(),
    ) {
        Ok(RelayCompletionPrefetch::Ready) => Ok(RelayCompletionGatewaySseStream {
            opened,
            inbound_operation,
            content_type: "text/event-stream; charset=utf-8",
            idle_timeout: TEXT_STREAM_IDLE_TIMEOUT,
            keepalive: CompletionSseKeepalive::Comment,
            history_capture: None,
        }),
        Ok(RelayCompletionPrefetch::Cancelled) => {
            opened.finalize_unreceipted_cancel("Completion request was cancelled");
            let _ = opened.relay_stream.close();
            Err(UserClientError::new(
                UserClientApiStatus::SseResponseWriteFailed,
                "Completion request was cancelled",
            )
            .with_response_write_failure(200, true))
        }
        Ok(RelayCompletionPrefetch::Failed(reason))
        | Ok(RelayCompletionPrefetch::FreshRouteRetryRequired(reason)) => {
            let error = match opened.prefetched_error.take() {
                Some(identity) => UserClientError::from_relay_error(Some(identity), reason),
                None => UserClientError::new(UserClientApiStatus::CompletionStreamClosed, reason),
            };
            opened.finalize_unreceipted_error(&error);
            let _ = opened.relay_stream.close();
            Err(error)
        }
        Err(error) => {
            opened.finalize_unreceipted_error(&error);
            Err(error)
        }
    }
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
