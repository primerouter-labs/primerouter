use super::raw_body::{CompletionSseObserver, execute_relay_completion_with_sse_observer};
use super::*;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::realtime::UpstreamErrorKind;
use crate::domain::response_store::{StoredResponse, output_text_from_items};
use crate::ports::response_store::{ResponseHistoryReader, ResponseHistoryStore};
use primerouter_agent_context::directory::ContextAlgorithms;
use primerouter_agent_context::directory::codex::CodexThreadAlgorithms;
use primerouter_core::responses_websocket::{
    ResponsesItemKind, ResponsesMessageRole, ResponsesServerEventKind, ResponsesTerminalEvent,
};
use serde_json::json;
use sha2::{Digest, Sha256};

pub(crate) fn execute_raw_json_endpoint(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    endpoint: &str,
    request: &mut ProviderApiRequest<'_>,
) -> UserClientResult<RelayCompletionResult> {
    let value = request.take_json_body()?;
    execute_non_completion_json_endpoint(service, config, endpoint, request, value)
}

pub(crate) fn estimate_local_token_count(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    operation: InboundOperation,
    response_reader: Option<&dyn ResponseHistoryReader>,
    request: &mut ProviderApiRequest<'_>,
) -> UserClientResult<crate::domain::token_count::TokenCountEstimate> {
    let mut body = request.take_json_body()?;
    request
        .public_contract
        .validate_envelope(operation.as_wire_name(), &body)
        .map_err(crate::application::provider_api::public_request_error)?;
    let resolved_model = expand_request_model_in_body(config, operation, &mut body)?;
    if operation == InboundOperation::OpenAiResponsesInputTokens
        && let Some(reader) = response_reader
    {
        crate::application::realtime::history::expand_previous_response_for_token_count(
            &mut body, reader,
        );
    }
    let mut estimate = service.token_counter.estimate(&resolved_model, &body)?;
    if operation == InboundOperation::OpenAiResponsesInputTokens {
        estimate.object = Some("response.input_tokens");
    }
    Ok(estimate)
}

fn execute_non_completion_json_endpoint(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    endpoint: &str,
    request: &ProviderApiRequest<'_>,
    mut value: serde_json::Value,
) -> UserClientResult<RelayCompletionResult> {
    let inbound_operation = inbound_operation(endpoint)?;
    request
        .public_contract
        .validate_envelope(inbound_operation.as_wire_name(), &value)
        .map_err(crate::application::provider_api::public_request_error)?;
    if matches!(
        inbound_operation,
        InboundOperation::OpenAiChatCompletions
            | InboundOperation::OpenAiCompletions
            | InboundOperation::OpenAiResponses
            | InboundOperation::OpenAiResponsesWebsocket
            | InboundOperation::ClaudeMessages
    ) {
        return Err(UserClientError::new(
            UserClientApiStatus::InboundOperationUnsupported,
            format!("completion operation {endpoint} requires its dedicated encrypted path"),
        ));
    }
    let mut body_mutated = false;
    let (requested_model, reasoning_effort) =
        if inbound_operation == InboundOperation::OpenAiAlphaSearch {
            prepare_alpha_search_model_and_effort_tracking(config, &mut value, &mut body_mutated)?
        } else {
            let reasoning_effort = requested_reasoning_effort(inbound_operation, &value)?;
            let requested_model = expand_request_model_in_body_tracking(
                config,
                inbound_operation,
                &mut value,
                &mut body_mutated,
            )?;
            (requested_model, reasoning_effort)
        };
    let body_json = request.bound_json_text_for_operation(
        inbound_operation,
        &value,
        &requested_model,
        body_mutated,
    )?;
    let upstream_headers = request.native_upstream_headers();
    let reasoning_intent = primerouter_core::relay::RequestReasoningIntent::from_request(
        inbound_operation.as_wire_name(),
        &value,
    );
    let mut agent_context = request.agent_context.clone();
    populate_local_home_if_missing(&mut agent_context, request.local_loopback);
    let requested_service_tier = super::resolve_effective_service_tier(
        config,
        None,
        Some(&value),
        Some(&request.headers),
        &requested_model,
    );
    execute_relay_completion(
        service,
        RelayCompletionRequest {
            public_contract: &request.public_contract,
            agent_context: Some(&agent_context),
            config,
            request_id: &request.request_id,
            model: &requested_model,
            cache_session_key: if inbound_operation == InboundOperation::OpenAiAlphaSearch {
                value.get("id").and_then(serde_json::Value::as_str)
            } else {
                None
            },
            inbound_operation,
            operation_path: None,
            http_method: None,
            request_characteristics: direct_request_characteristics(inbound_operation),
            body_json: Some(body_json.as_ref()),
            body_bytes_base64: None,
            body_content_type: None,
            upstream_headers: upstream_headers.as_ref(),
            completion_response_history: None,
            reasoning_content_by_id: None,
            retry_of_request_id: None,
            request_type: request.request_type,
            requested_reasoning_effort: reasoning_effort.as_deref(),
            precomputed_reasoning_intent: Some(&reasoning_intent),
            precomputed_service_tier: Some(requested_service_tier.as_deref()),
            fallback_from_model: None,
            referenced_file_ids: &[],
            prepared_route_override: None,
        },
    )
}

pub(crate) fn execute_google_generate_content_endpoint(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    request: &mut ProviderApiRequest<'_>,
    requested_model: &str,
    operation_path: &str,
) -> UserClientResult<RelayCompletionResult> {
    let value = request.take_json_body()?;
    let inbound_operation = InboundOperation::GoogleGenerateContent;
    request
        .public_contract
        .validate_envelope(inbound_operation.as_wire_name(), &value)
        .map_err(crate::application::provider_api::public_request_error)?;
    let resolved_model = config.resolve_effort_variant_model(requested_model, None)?;
    let body_json = request.bound_json_text_for_operation(
        inbound_operation,
        &value,
        &resolved_model,
        false,
    )?;
    let reasoning_intent = primerouter_core::relay::RequestReasoningIntent::from_request(
        inbound_operation.as_wire_name(),
        &value,
    );
    let mut agent_context = request.agent_context.clone();
    populate_local_home_if_missing(&mut agent_context, request.local_loopback);
    let effective_operation_path = if resolved_model != requested_model {
        format!("/{resolved_model}:generateContent")
    } else {
        operation_path.to_string()
    };
    execute_relay_completion(
        service,
        RelayCompletionRequest {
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
            request_type: RelayRequestType::Sync,
            requested_reasoning_effort: None,
            precomputed_reasoning_intent: Some(&reasoning_intent),
            precomputed_service_tier: Some(None),
            fallback_from_model: None,
            referenced_file_ids: &[],
            prepared_route_override: None,
        },
    )
}

pub(crate) fn responses_subpath_suffix(route: &str) -> Option<String> {
    let route = route.trim().trim_end_matches('/');
    let suffix = route.strip_prefix("/v1/responses")?;
    if suffix.is_empty() || suffix == "/" {
        None
    } else if suffix.starts_with('/') {
        Some(suffix.to_string())
    } else {
        None
    }
}

pub(crate) fn execute_chat_completions_endpoint(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    response_store: Option<&dyn ResponseHistoryReader>,
    request: &mut ProviderApiRequest<'_>,
) -> UserClientResult<RelayCompletionResult> {
    let value = request.take_json_body()?;
    Ok(execute_json_completion_endpoint_with_options(
        service,
        config,
        primerouter_core::protocol::operation::OPENAI_CHAT_COMPLETIONS,
        None,
        response_store,
        request,
        value,
        None,
    )?
    .result)
}

pub(crate) fn execute_completions_endpoint(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    request: &mut ProviderApiRequest<'_>,
) -> UserClientResult<RelayCompletionResult> {
    let value = request.take_json_body()?;
    Ok(execute_json_completion_endpoint_with_options(
        service,
        config,
        primerouter_core::protocol::operation::OPENAI_COMPLETIONS,
        None,
        None,
        request,
        value,
        None,
    )?
    .result)
}

pub(crate) fn execute_messages_endpoint(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    response_store: Option<&dyn ResponseHistoryReader>,
    request: &mut ProviderApiRequest<'_>,
) -> UserClientResult<RelayCompletionResult> {
    let value = request.take_json_body()?;
    Ok(execute_json_completion_endpoint_with_options(
        service,
        config,
        primerouter_core::protocol::operation::CLAUDE_MESSAGES,
        None,
        response_store,
        request,
        value,
        None,
    )?
    .result)
}

pub(crate) fn execute_responses_bridge_endpoint(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    response_reader: &dyn ResponseHistoryReader,
    request: &mut ProviderApiRequest<'_>,
    observe_sse: &mut CompletionSseObserver<'_>,
) -> UserClientResult<RelayCompletionResult> {
    let value = request.take_json_body()?;
    Ok(execute_json_completion_endpoint_with_options(
        service,
        config,
        primerouter_core::protocol::operation::OPENAI_RESPONSES,
        None,
        Some(response_reader),
        request,
        value,
        Some(observe_sse),
    )?
    .result)
}

pub(crate) fn execute_responses_endpoint_with_operation_path_and_history(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    response_reader: &dyn ResponseHistoryReader,
    request: &mut ProviderApiRequest<'_>,
    operation_path: Option<&str>,
) -> UserClientResult<RelayCompletionResultWithHistory> {
    let value = request.take_json_body()?;
    execute_json_completion_endpoint_with_options(
        service,
        config,
        primerouter_core::protocol::operation::OPENAI_RESPONSES,
        operation_path,
        Some(response_reader),
        request,
        value,
        None,
    )
}

#[derive(Debug)]
pub(crate) struct RelayCompletionResultWithHistory {
    pub(crate) result: RelayCompletionResult,
    store_record: Option<StoredResponse>,
}

impl RelayCompletionResultWithHistory {
    pub(crate) fn store(
        self,
        response_store: &mut dyn ResponseHistoryStore,
    ) -> RelayCompletionResult {
        if let Some(record) = self.store_record {
            response_store.insert(record);
        }
        self.result
    }
}

fn execute_json_completion_endpoint_with_options(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    inbound_operation_name: &str,
    operation_path: Option<&str>,
    response_reader: Option<&dyn ResponseHistoryReader>,
    request: &ProviderApiRequest<'_>,
    mut value: serde_json::Value,
    observe_sse: Option<&mut CompletionSseObserver<'_>>,
) -> UserClientResult<RelayCompletionResultWithHistory> {
    let inbound_operation = inbound_operation(inbound_operation_name)?;
    super::routing::admit_completion_request(
        inbound_operation,
        &value,
        request.public_contract.clone(),
    )?;
    if operation_path == Some("/compact") {
        request
            .public_contract
            .validate_envelope(
                primerouter_core::protocol::operation::OPENAI_RESPONSES_COMPACT,
                &value,
            )
            .map_err(crate::application::provider_api::public_request_error)?;
    }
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
    let allow_semantic_retry =
        inbound_operation == InboundOperation::OpenAiResponses && observe_sse.is_none();
    let allow_model_fallback = observe_sse.is_none() && !fallback_candidates.is_empty();
    let mut observe_sse = observe_sse;
    let mut retried_previous_response_not_found = false;
    let mut retried_invalid_encrypted_content = false;
    let mut attempt_request_id = request.request_id.clone();
    let mut retry_of_request_id: Option<String> = None;

    let (request_id, cache_session_key, result) = loop {
        let route_hints =
            completion_route_hints_with_history(inbound_operation, &value, response_reader)?;
        let mut cache_session_key =
            cache_session_key_from_request_json(request, &value, response_reader);
        let body_json = request.bound_json_text(&value, &active_model, body_mutated)?;
        let request_id = attempt_request_id.clone();
        let request_characteristics = route_hints.request_characteristics;
        let requested_reasoning_effort = route_hints.reasoning_effort.as_deref();
        let history_records =
            completion_response_history_items(&value, Some(&request.headers), response_reader);
        let response_history = borrow_response_history_items(&history_records);
        let mut agent_context =
            agent_context_with_history(request, Some(&value), &response_history);
        bind_codex_parent_request(&mut agent_context, &value, response_reader);
        if let Some(thread) = agent_context
            .codex_thread
            .as_ref()
            .filter(|thread| thread.guardian)
        {
            cache_session_key = Some(format!("codex-review:{}", thread.thread_id));
        }
        let reasoning_content_by_id =
            crate::application::response_store::reasoning_content_by_id(&value, response_reader);
        let upstream_headers = request.native_upstream_headers();
        let reasoning_intent = primerouter_core::relay::RequestReasoningIntent::from_request(
            inbound_operation.as_wire_name(),
            &value,
        );
        let requested_service_tier = super::resolve_effective_service_tier(
            config,
            operation_path,
            Some(&value),
            Some(&request.headers),
            &active_model,
        );
        let referenced_file_ids = if matches!(
            inbound_operation,
            InboundOperation::OpenAiResponses | InboundOperation::OpenAiChatCompletions
        ) {
            super::routing::extract_referenced_file_ids(&value)
        } else {
            Vec::new()
        };
        let attempt_result = execute_relay_completion_with_sse_observer(
            service,
            RelayCompletionRequest {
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
                request_type: request.request_type,
                requested_reasoning_effort,
                precomputed_reasoning_intent: Some(&reasoning_intent),
                precomputed_service_tier: Some(requested_service_tier.as_deref()),
                fallback_from_model: fallback_from_model.as_deref(),
                referenced_file_ids: referenced_file_ids.as_slice(),
                prepared_route_override: None,
            },
            observe_sse.as_deref_mut(),
        );
        if allow_semantic_retry {
            let semantic_kind = match &attempt_result {
                Err(error) => semantic_error_kind_from_error(error),
                Ok(result) => detect_inline_responses_semantic_error(&result.content_bytes),
            };
            if let Some(kind) = semantic_kind {
                let already_tried = match kind {
                    UpstreamErrorKind::PreviousResponseNotFound => {
                        retried_previous_response_not_found
                    }
                    UpstreamErrorKind::InvalidEncryptedContent => retried_invalid_encrypted_content,
                    _ => true,
                };
                if !already_tried
                    && crate::application::realtime::history::try_http_responses_semantic_recovery(
                        &mut value,
                        kind,
                        response_reader,
                    )
                {
                    match kind {
                        UpstreamErrorKind::PreviousResponseNotFound => {
                            retried_previous_response_not_found = true;
                        }
                        UpstreamErrorKind::InvalidEncryptedContent => {
                            retried_invalid_encrypted_content = true;
                        }
                        _ => {}
                    }
                    body_mutated = true;
                    retry_of_request_id = Some(request_id);
                    attempt_request_id = new_request_id();
                    continue;
                }
            }
        }
        if allow_model_fallback
            && let Err(ref error) = attempt_result
            && super::is_model_fallback_eligible_error(error)
        {
            let mut advanced = false;
            while fallback_index < fallback_candidates.len() {
                let candidate = fallback_candidates[fallback_index].trim().to_string();
                fallback_index += 1;
                if candidate.is_empty() || candidate == active_model {
                    continue;
                }
                if let Some(object) = value.as_object_mut() {
                    object.insert(
                        "model".to_string(),
                        serde_json::Value::String(candidate.clone()),
                    );
                }
                active_model = candidate;
                fallback_from_model = Some(initial_model.clone());
                body_mutated = true;
                retry_of_request_id = None;
                attempt_request_id = new_request_id();
                advanced = true;
                break;
            }
            if advanced {
                continue;
            }
        }
        break (request_id, cache_session_key, attempt_result?);
    };

    let mut store_record = if response_reader.is_some() {
        stored_response_from_upstream_response_with_request(
            &result.content_bytes,
            value,
            cache_session_key,
        )
    } else {
        None
    };
    if let Some(record) = store_record.as_mut() {
        record.platform_request_id = result
            .response_headers
            .get("x-request-id")
            .cloned()
            .or(Some(request_id));
    }
    Ok(RelayCompletionResultWithHistory {
        result,
        store_record,
    })
}

pub(crate) fn semantic_error_kind_from_biz_code(biz_code: i32) -> Option<UpstreamErrorKind> {
    match biz_code {
        crate::domain::error_codes::ATTESTED_WORKER_UPSTREAM_CONTINUATION_CONTENT_INVALID => {
            Some(UpstreamErrorKind::InvalidEncryptedContent)
        }
        crate::domain::error_codes::ATTESTED_WORKER_UPSTREAM_PREVIOUS_RESPONSE_NOT_FOUND => {
            Some(UpstreamErrorKind::PreviousResponseNotFound)
        }
        _ => None,
    }
}

pub(crate) fn semantic_error_kind_from_error(error: &UserClientError) -> Option<UpstreamErrorKind> {
    error
        .remote_error()
        .and_then(|remote| semantic_error_kind_from_biz_code(remote.biz_code()))
}

fn detect_inline_responses_semantic_error(body: &[u8]) -> Option<UpstreamErrorKind> {
    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) {
        let is_error_body = value.get("error").is_some_and(|e| !e.is_null())
            || value
                .get("type")
                .and_then(serde_json::Value::as_str)
                .and_then(ResponsesServerEventKind::parse)
                == Some(ResponsesServerEventKind::Terminal(
                    primerouter_core::responses_websocket::ResponsesTerminalEvent::Failed,
                ))
            || value
                .get("status")
                .and_then(serde_json::Value::as_str)
                .map(primerouter_core::responses_websocket::ResponsesItemStatus::parse)
                == Some(primerouter_core::responses_websocket::ResponsesItemStatus::Failed);
        if is_error_body {
            return crate::application::provider_error::semantic_error_kind_from_value(&value);
        }
        return None;
    }
    let text = std::str::from_utf8(body).ok()?;
    for data in sse_data_payloads(text) {
        if data.trim() == "[DONE]" {
            continue;
        }
        let Ok(event) = serde_json::from_str::<serde_json::Value>(&data) else {
            continue;
        };
        let kind = event
            .get("type")
            .and_then(serde_json::Value::as_str)
            .and_then(ResponsesServerEventKind::parse);
        match kind {
            Some(
                ResponsesServerEventKind::Error
                | ResponsesServerEventKind::Terminal(ResponsesTerminalEvent::Failed),
            ) => {
                return crate::application::provider_error::semantic_error_kind_from_value(&event);
            }
            Some(
                ResponsesServerEventKind::OutputTextDelta
                | ResponsesServerEventKind::ReasoningDelta
                | ResponsesServerEventKind::OutputDelta
                | ResponsesServerEventKind::Terminal(_),
            ) => {
                return None;
            }
            _ if event.get("error").is_some_and(|e| !e.is_null()) => {
                return crate::application::provider_error::semantic_error_kind_from_value(&event);
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn recover_agent_context_from_history<'a>(
    context: &mut primerouter_compat_contract::agent::AgentRequestContext,
    headers: &BTreeMap<String, String>,
    agent_rules: &primerouter_agent_context::rules::AgentRuleDocument,
    history_requests: impl DoubleEndedIterator<Item = &'a serde_json::Value>,
) {
    if (context.real_cwd.is_none() && !context.cwd_recovery_blocked)
        || (context.real_plan_directory.is_none() && !context.plan_recovery_blocked)
    {
        let mut cwd_history_stopped = context.cwd_recovery_blocked;
        for request_body in history_requests.rev() {
            let mut prior =
                primerouter_compat_contract::agent::AgentRequestContext::from_request_with_rules(
                    headers,
                    Some(request_body),
                    agent_rules,
                );
            cwd_history_stopped |= prior.cwd_recovery_blocked;
            prior.cwd_recovery_blocked = cwd_history_stopped;
            context.recover_cwd_from(&prior);
            if (context.real_cwd.is_some() || context.cwd_recovery_blocked || cwd_history_stopped)
                && (context.real_plan_directory.is_some()
                    || context.plan_recovery_blocked
                    || !primerouter_agent_context::directory::is_claude_native_source(
                        &context.source,
                    ))
            {
                break;
            }
        }
    }
}

pub(crate) fn agent_context_with_history(
    request: &ProviderApiRequest<'_>,
    current_body: Option<&serde_json::Value>,
    history: &[crate::domain::provider_api::LocalAttestedWorkerCompletionResponseHistoryItem<'_>],
) -> primerouter_compat_contract::agent::AgentRequestContext {
    let mut context = request.agent_context.clone();
    recover_agent_context_from_history(
        &mut context,
        &request.headers,
        &request.agent_rules,
        history.iter().map(|item| item.request_body),
    );
    populate_local_home_if_missing(&mut context, request.local_loopback);
    let mut execution = primerouter_compat_contract::agent::AgentRequestContext::default();
    for item in history {
        execution.observe_execution(item.request_body);
        execution.observe_execution(&serde_json::json!({"output":item.output}));
    }
    if let Some(body) = current_body.or(request.json_body.as_ref()) {
        execution.observe_execution(body);
    }
    context.remote_tool_calls = execution.remote_tool_calls;
    context.remote_tool_sessions = execution.remote_tool_sessions;
    context
}

pub(crate) fn completion_response_history_items(
    request_body: &serde_json::Value,
    headers: Option<&BTreeMap<String, String>>,
    response_reader: Option<&dyn ResponseHistoryReader>,
) -> Vec<StoredResponse> {
    let Some(response_reader) = response_reader else {
        return Vec::new();
    };
    let mut records = Vec::new();
    let mut visited = std::collections::BTreeSet::new();
    collect_response_history(
        request_body,
        headers,
        response_reader,
        &mut visited,
        &mut records,
    );
    records
}

pub(crate) fn bind_codex_parent_request(
    context: &mut primerouter_compat_contract::agent::AgentRequestContext,
    body: &serde_json::Value,
    reader: Option<&dyn ResponseHistoryReader>,
) {
    let Some(thread) = context
        .codex_thread
        .as_mut()
        .filter(|thread| thread.guardian)
    else {
        return;
    };
    let body = body
        .get("response")
        .filter(|body| body.is_object())
        .unwrap_or(body);
    thread.parent_request_id = body
        .pointer("/client_metadata/parent_response_id")
        .and_then(serde_json::Value::as_str)
        .and_then(|id| reader.and_then(|reader| reader.platform_request_id_for_response(id)));
}

pub(crate) fn borrow_response_history_items<T: std::borrow::Borrow<StoredResponse>>(
    records: &[T],
) -> Vec<LocalAttestedWorkerCompletionResponseHistoryItem<'_>> {
    records
        .iter()
        .map(|record| {
            let record = record.borrow();
            LocalAttestedWorkerCompletionResponseHistoryItem {
                id: record.id.as_str(),
                model: record.model.as_str(),
                created_at: record.created_at,
                cache_session_key: record.cache_session_key.as_deref(),
                request_body: &record.request_body,
                output_text: record.output_text.as_str(),
                output: record.output.as_slice(),
            }
        })
        .collect()
}

fn collect_response_history(
    request_body: &serde_json::Value,
    headers: Option<&BTreeMap<String, String>>,
    response_reader: &dyn ResponseHistoryReader,
    visited: &mut std::collections::BTreeSet<String>,
    records: &mut Vec<StoredResponse>,
) {
    let empty_headers = BTreeMap::new();
    let previous_response_id = request_body
        .get("previous_response_id")
        .or_else(|| {
            primerouter_compat_contract::agent::CodexThreadContext::from_request(
                headers.unwrap_or(&empty_headers),
                request_body,
            )
            .filter(|thread| thread.guardian)
            .and_then(|_| request_body.pointer("/client_metadata/parent_response_id"))
        })
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty());
    if let Some(record) = previous_response_id.and_then(|id| response_reader.get(id)) {
        collect_local_response_record(record, response_reader, visited, records);
    }
    for item in request_body
        .get("input")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        if item
            .get("type")
            .and_then(serde_json::Value::as_str)
            .map(ResponsesItemKind::parse)
            == Some(ResponsesItemKind::ItemReference)
            && let Some(record) = item["id"]
                .as_str()
                .and_then(|id| response_reader.response_for_item(id))
        {
            collect_local_response_record(record, response_reader, visited, records);
        }
    }
}

fn collect_local_response_record(
    record: StoredResponse,
    response_reader: &dyn ResponseHistoryReader,
    visited: &mut std::collections::BTreeSet<String>,
    records: &mut Vec<StoredResponse>,
) {
    if !visited.insert(record.id.clone()) {
        return;
    }
    collect_response_history(
        &record.request_body,
        None,
        response_reader,
        visited,
        records,
    );
    records.push(record);
}

pub(crate) fn required_model_from_json(value: &serde_json::Value) -> UserClientResult<&str> {
    value
        .get("model")
        .and_then(serde_json::Value::as_str)
        .filter(|model| !model.trim().is_empty())
        .ok_or_else(|| {
            UserClientError::new(
                UserClientApiStatus::RequestModelRequired,
                "request body model is required",
            )
        })
}

pub(crate) fn cache_session_key_from_request_json<R: ResponseHistoryReader + ?Sized>(
    request: &ProviderApiRequest<'_>,
    value: &serde_json::Value,
    response_store: Option<&R>,
) -> Option<String> {
    claude_code_cache_session_key_from_request_or_json(request, value)
        .or_else(|| explicit_cache_session_key_from_request_or_json(request, value))
        .or_else(|| cache_session_key_for_previous_response(value, response_store))
        .or_else(|| antigravity_cache_session_key_from_json(value))
        .or_else(|| conversation_prefix_cache_session_key_from_json(value))
}

fn cache_session_key_for_previous_response<R: ResponseHistoryReader + ?Sized>(
    value: &serde_json::Value,
    response_store: Option<&R>,
) -> Option<String> {
    let previous_response_id = value
        .get("previous_response_id")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let store = response_store?;
    store
        .cache_session_key_for_response(previous_response_id)
        .or_else(|| {
            store
                .get(previous_response_id)
                .map(|record| record.cache_session_key().to_string())
        })
}

fn explicit_cache_session_key_from_request_or_json(
    request: &ProviderApiRequest<'_>,
    value: &serde_json::Value,
) -> Option<String> {
    explicit_cache_session_key_from_request(request)
        .or_else(|| explicit_cache_session_key_from_json(value))
}

fn explicit_cache_session_key_from_request(request: &ProviderApiRequest<'_>) -> Option<String> {
    ["session_id", "conversation_id"]
        .into_iter()
        .find_map(|key| request.header(key).map(str::to_string))
}

fn explicit_cache_session_key_from_json(value: &serde_json::Value) -> Option<String> {
    ["prompt_cache_key", "session_id", "conversation_id"]
        .into_iter()
        .find_map(|key| json_string_field(value, key))
}

fn claude_code_cache_session_key_from_request_or_json(
    request: &ProviderApiRequest<'_>,
    value: &serde_json::Value,
) -> Option<String> {
    request
        .header("x-claude-code-session-id")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| claude_code_metadata_user_id_session_id(value))
}

fn claude_code_metadata_user_id_session_id(value: &serde_json::Value) -> Option<String> {
    value
        .get("metadata")
        .and_then(|metadata| metadata.get("user_id"))
        .and_then(serde_json::Value::as_str)
        .and_then(parse_claude_code_metadata_user_id_session_id)
}

fn parse_claude_code_metadata_user_id_session_id(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.starts_with('{') {
        let value = serde_json::from_str::<serde_json::Value>(raw).ok()?;
        let device_id = value
            .get("device_id")
            .and_then(serde_json::Value::as_str)?
            .trim();
        let session_id = value
            .get("session_id")
            .and_then(serde_json::Value::as_str)?
            .trim();
        if device_id.is_empty() || session_id.is_empty() {
            return None;
        }
        return Some(session_id.to_string());
    }
    let rest = raw.strip_prefix("user_")?;
    let (device_id, rest) = rest.split_once("_account_")?;
    let (account_uuid, session_id) = rest.split_once("_session_")?;
    if device_id.len() == 64
        && device_id.chars().all(|ch| ch.is_ascii_hexdigit())
        && account_uuid
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() || ch == '-')
        && session_id.len() == 36
        && session_id
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() || ch == '-')
    {
        Some(session_id.to_string())
    } else {
        None
    }
}

fn json_string_field(value: &serde_json::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn antigravity_cache_session_key_from_json(value: &serde_json::Value) -> Option<String> {
    let request = value.get("request").unwrap_or(value);
    json_string_field(request, "sessionId").or_else(|| {
        request
            .get("labels")
            .and_then(|labels| json_string_field(labels, "cascade_id"))
    })
}

/// Derive a conversation-stable opaque session key (`conv:<32-hex>`) from the
/// leading user turn when a stateless HTTP caller omits explicit session headers
/// or fields. Keeps account affinity, upstream session identity, prompt-cache
/// prefixes, and OAuth tool aliases stable across multi-turn tool loops without
/// exposing any plaintext to Relay.
pub(crate) fn conversation_prefix_cache_session_key_from_json(
    value: &serde_json::Value,
) -> Option<String> {
    if let Some(messages) = value.get("messages").and_then(serde_json::Value::as_array) {
        let mut leading_users = Vec::new();
        for message in messages {
            let role = message.get("role").and_then(serde_json::Value::as_str);
            match role {
                Some("system" | "developer") if leading_users.is_empty() => continue,
                Some("user") => {
                    if let Some(content) = message.get("content") {
                        leading_users.push(content);
                    }
                }
                _ => break,
            }
        }
        if !leading_users.is_empty() {
            return Some(hash_conversation_prefix("messages", &leading_users));
        }
    }

    if let Some(input) = value.get("input") {
        if let Some(text) = input
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            let text_val = serde_json::Value::String(text.to_string());
            return Some(hash_conversation_prefix("responses-str", &[&text_val]));
        }
        if let Some(items) = input.as_array() {
            let mut leading_users = Vec::new();
            for item in items {
                let item_kind = item
                    .get("type")
                    .and_then(serde_json::Value::as_str)
                    .map(ResponsesItemKind::parse);
                let role = item
                    .get("role")
                    .and_then(serde_json::Value::as_str)
                    .map(ResponsesMessageRole::parse);
                if leading_users.is_empty()
                    && (matches!(
                        role,
                        Some(ResponsesMessageRole::System | ResponsesMessageRole::Developer)
                    ) || item_kind == Some(ResponsesItemKind::AdditionalTools))
                {
                    continue;
                }
                if role == Some(ResponsesMessageRole::User) {
                    leading_users.push(item.get("content").unwrap_or(item));
                } else {
                    break;
                }
            }
            if !leading_users.is_empty() {
                return Some(hash_conversation_prefix("responses", &leading_users));
            }
        }
    }

    let contents = value
        .get("contents")
        .or_else(|| value.pointer("/request/contents"))
        .and_then(serde_json::Value::as_array);
    if let Some(contents) = contents {
        let mut leading_users = Vec::new();
        for turn in contents {
            let role = turn
                .get("role")
                .and_then(serde_json::Value::as_str)
                .map(ResponsesMessageRole::parse);
            if !matches!(role, None | Some(ResponsesMessageRole::User)) {
                break;
            }
            let Some(parts) = turn.get("parts") else {
                break;
            };
            let has_fn_resp = parts.as_array().is_some_and(|arr| {
                arr.iter()
                    .any(|part| part.get("functionResponse").is_some())
            });
            if has_fn_resp {
                break;
            }
            leading_users.push(parts);
        }
        if !leading_users.is_empty() {
            return Some(hash_conversation_prefix("contents", &leading_users));
        }
    }

    None
}

fn hash_conversation_prefix(kind: &str, items: &[&serde_json::Value]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"pr-conv-v1\0");
    hasher.update(kind.as_bytes());
    hasher.update(b"\0");
    for item in items {
        hash_canonical_json(&mut hasher, item);
        hasher.update(b"\x1e");
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(5 + 32);
    out.push_str("conv:");
    for byte in &digest[..16] {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn hash_canonical_json(hasher: &mut Sha256, value: &serde_json::Value) {
    match value {
        serde_json::Value::Null => hasher.update(b"N"),
        serde_json::Value::Bool(b) => hasher.update(if *b { b"T" } else { b"F" }),
        serde_json::Value::Number(n) => {
            hasher.update(b"D");
            hasher.update(n.to_string().as_bytes());
            hasher.update(b";");
        }
        serde_json::Value::String(s) => {
            hasher.update(b"S");
            hasher.update((s.len() as u64).to_le_bytes());
            hasher.update(s.as_bytes());
        }
        serde_json::Value::Array(items) => {
            hasher.update(b"A");
            hasher.update((items.len() as u64).to_le_bytes());
            for item in items {
                hash_canonical_json(hasher, item);
            }
        }
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&str> = map
                .keys()
                .map(String::as_str)
                .filter(|key| *key != "cache_control")
                .collect();
            keys.sort_unstable();
            hasher.update(b"O");
            hasher.update((keys.len() as u64).to_le_bytes());
            for key in keys {
                hasher.update((key.len() as u64).to_le_bytes());
                hasher.update(key.as_bytes());
                hash_canonical_json(hasher, &map[key]);
            }
        }
    }
}

pub(crate) fn stored_response_from_upstream_response_with_request(
    body: &[u8],
    request_body: serde_json::Value,
    cache_session_key: Option<String>,
) -> Option<StoredResponse> {
    if let Some(record) =
        stored_response_from_json_body(body, request_body.clone(), cache_session_key.clone())
    {
        return Some(record);
    }
    let text = std::str::from_utf8(body).ok()?;
    stored_response_from_sse_body(text, request_body, cache_session_key)
}

fn stored_response_from_json_body(
    body: &[u8],
    request_body: serde_json::Value,
    cache_session_key: Option<String>,
) -> Option<StoredResponse> {
    let value = serde_json::from_slice::<serde_json::Value>(body).ok()?;
    stored_response_from_responses_value(&value, request_body, cache_session_key)
}

fn stored_response_from_sse_body(
    body: &str,
    request_body: serde_json::Value,
    cache_session_key: Option<String>,
) -> Option<StoredResponse> {
    let mut response = serde_json::Map::new();
    let mut output_text = String::new();
    let mut output_items = Vec::new();
    let mut failed_or_cancelled = false;
    for data in sse_data_payloads(body) {
        if data.trim() == "[DONE]" {
            continue;
        }
        let Ok(event) = serde_json::from_str::<serde_json::Value>(&data) else {
            continue;
        };
        if let Some(nested) = event.get("response").and_then(serde_json::Value::as_object) {
            for (key, value) in nested {
                if !value.is_null() {
                    response.insert(key.clone(), value.clone());
                }
            }
        }
        match event
            .get("type")
            .and_then(serde_json::Value::as_str)
            .and_then(ResponsesServerEventKind::parse)
        {
            Some(ResponsesServerEventKind::OutputTextDelta) => {
                if let Some(delta) = event.get("delta").and_then(serde_json::Value::as_str) {
                    output_text.push_str(delta);
                }
            }
            Some(ResponsesServerEventKind::OutputItemDone) => {
                if let Some(item) = event.get("item").cloned() {
                    output_items.push(item);
                }
            }
            Some(ResponsesServerEventKind::Terminal(
                ResponsesTerminalEvent::Failed | ResponsesTerminalEvent::Cancelled,
            )) => {
                failed_or_cancelled = true;
            }
            _ => {}
        }
    }
    if failed_or_cancelled {
        return None;
    }
    if !output_text.is_empty() && !response.contains_key("output_text") {
        response.insert(
            "output_text".to_string(),
            serde_json::Value::String(output_text),
        );
    }
    let response_output_is_empty = response
        .get("output")
        .and_then(serde_json::Value::as_array)
        .is_none_or(Vec::is_empty);
    if response_output_is_empty && !output_items.is_empty() {
        response.insert("output".to_string(), serde_json::Value::Array(output_items));
    }
    stored_response_from_responses_value(
        &serde_json::Value::Object(response),
        request_body,
        cache_session_key,
    )
}

fn stored_response_from_responses_value(
    value: &serde_json::Value,
    request_body: serde_json::Value,
    cache_session_key: Option<String>,
) -> Option<StoredResponse> {
    if matches!(
        value
            .get("status")
            .and_then(serde_json::Value::as_str)
            .map(str::trim),
        Some("failed" | "cancelled" | "canceled")
    ) {
        return None;
    }
    let id = value
        .get("id")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_string();
    let model = value
        .get("model")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    let created_at = value
        .get("created_at")
        .or_else(|| value.get("created"))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or_else(unix_now);
    let output = value
        .get("output")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let output_text = value
        .get("output_text")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| output_text_from_items(&output));

    Some(StoredResponse {
        platform_request_id: None,
        id,
        model,
        created_at,
        cache_session_key,
        request_body,
        output_text,
        output,
    })
}

pub(crate) fn sse_data_payloads(body: &str) -> Vec<String> {
    let mut payloads = Vec::new();
    let mut current = Vec::new();
    for line in body.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                payloads.push(current.join("\n"));
                current.clear();
            }
            continue;
        }
        if let Some(data) = line.strip_prefix("data:") {
            current.push(data.trim_start().to_string());
        }
    }
    if !current.is_empty() {
        payloads.push(current.join("\n"));
    }
    payloads
}

pub(crate) fn responses_failed_stream_body(
    response_id: &str,
    model: Option<&str>,
    error_type: &str,
    code: &str,
    message: &str,
) -> UserClientResult<Vec<u8>> {
    let mut response = json!({
        "id": response_id,
        "object": "response",
        "status": "failed",
        "output": [],
        "error": {
            "type": error_type,
            "code": code,
            "message": message
        }
    });
    if let Some(model) = model.filter(|model| !model.trim().is_empty()) {
        if let Some(object) = response.as_object_mut() {
            object.insert("model".to_string(), json!(model));
        }
    }

    let mut body = Vec::new();
    let failed_event =
        primerouter_core::responses_websocket::ResponsesTerminalEvent::Failed.as_wire_type();
    push_sse_event(
        &mut body,
        failed_event,
        &json!({
            "type": failed_event,
            "response": response,
            "request_id": response_id
        }),
    )?;
    Ok(body)
}

fn push_sse_event(
    body: &mut Vec<u8>,
    event: &str,
    value: &serde_json::Value,
) -> UserClientResult<()> {
    body.extend_from_slice(format!("event: {event}\n").as_bytes());
    body.extend_from_slice(b"data: ");
    let payload = serde_json::to_string(value).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::ProviderSseEventSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    body.extend_from_slice(payload.as_bytes());
    body.extend_from_slice(b"\n\n");
    Ok(())
}
