use super::*;
use crate::domain::completion_admission::PublicRequestAdmission;
use crate::domain::completion_request::PathMappingStatus;
use crate::domain::enclave_attested_worker::{
    AttestedWorkerCompletionResponseHistoryItem, AttestedWorkerProviderEndpoint,
};
use crate::domain::error::AttestedWorkerRuntimeStatus;
use crate::domain::realtime::RealtimePublicBody;
use primerouter_compat_contract::{
    ChannelKind, ReasoningEffort, RequestEvent, ServingMode, SessionAnchor, TargetTransportKind,
    ThinkingMode, WireHeader, WireProtocol,
    history::CompletionHistory,
    request::{
        CompileRequest, CompileRequestInput, InboundWireRequest, ReasoningOverride, TargetSpec,
    },
    ws::{WsFrame, WsFrameInput, WsFrameOutput},
};
use serde_json::Value;

pub(super) fn record_realtime_client_message_sent(
    message: SourceText,
    progress: &mut super::progress::SessionProgress,
) {
    if progress.client_messages_sent <= 1 {
        progress.first_client_message = Some(message.clone());
    }
    progress.last_client_message_sent = Some(message);
    progress.current_turn_downstream_messages_sent = 0;
    progress.reset_current_turn_output_state();
    progress.current_turn_recovery_tried = false;
    progress.current_turn_transport_retry_tried = false;
    progress.current_responses_turn_response_id = None;
    progress.current_responses_turn_previous_replay =
        progress.last_responses_turn_state.replay.clone();
    progress.current_responses_turn_replay_context.clear();
}

pub(super) fn collect_responses_realtime_credentials(
    text: &str,
    credentials: &mut primerouter_compat_contract::CredentialLedger,
) {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return;
    };
    let mut record_item = |item: &Value| {
        let Some(kind) = item.get("type").and_then(Value::as_str) else {
            return;
        };
        if !matches!(kind, "reasoning" | "compaction" | "context_compaction") {
            return;
        }
        if let Some(enc) = item
            .get("encrypted_content")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            credentials
                .verified_reasoning_hashes
                .insert(sha256_hex(enc.as_bytes()));
        }
    };
    match value.get("type").and_then(Value::as_str) {
        Some("response.output_item.done" | "response.output_item.added") => {
            if let Some(item) = value.get("item") {
                record_item(item);
            }
        }
        Some("response.completed" | "response.done" | "response.incomplete") => {
            if let Some(items) = value.pointer("/response/output").and_then(Value::as_array) {
                for item in items {
                    record_item(item);
                }
            }
        }
        _ => {}
    }
}

/// Only content/replay DTOs cross the private ABI; the session pin stays in the host.
pub(super) fn invoke_ws_frame(
    context: &RealtimeContext,
    input: WsFrameInput,
) -> RealtimeResult<WsFrameOutput> {
    crate::infrastructure::compatibility::invoke_pinned_typed_owned::<WsFrame>(
        context.pinned_configuration()?,
        input,
    )
}

pub(super) fn complete_openai_responses_realtime_turn_state(
    context: &RealtimeContext,
    last_client_message_sent: Option<&SourceText>,
    current_response_id: &mut Option<String>,
    current_previous_replay: &RealtimeReplayState,
    current_replay_context: &mut Vec<Value>,
    last_turn_state: &mut RealtimePreviousTurnState,
) -> RealtimeResult<()> {
    if let Some(client_message) = last_client_message_sent {
        let output = invoke_ws_frame(
            context,
            WsFrameInput::CompleteTurn {
                client_message: client_message.clone(),
                response_id: current_response_id.clone(),
                previous_replay: current_previous_replay.clone(),
                replay_context: current_replay_context.clone(),
            },
        )?;
        let WsFrameOutput::PreviousTurn { state } = output else {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
                "complete Responses WebSocket turn state",
                "ws.frame(complete_turn) returned an unexpected output variant",
            ));
        };
        *last_turn_state = state;
        *current_response_id = None;
    }
    current_replay_context.clear();
    Ok(())
}

pub(super) fn collect_openai_responses_realtime_tool_call_replay_context(
    context: &RealtimeContext,
    message: SourceText,
    replay_context: &mut Vec<Value>,
) -> RealtimeResult<()> {
    let output = invoke_ws_frame(
        context,
        WsFrameInput::CollectReplay {
            message,
            replay_context: replay_context.clone(),
        },
    )?;
    let WsFrameOutput::ReplayContext { items } = output else {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
            "collect Responses WebSocket replay context",
            "ws.frame(collect_replay) returned an unexpected output variant",
        ));
    };
    *replay_context = items;
    Ok(())
}

/// Pure-Rust ingress admission for Responses WebSocket turns (zero WASM calls).
pub(super) fn admit_responses_realtime_client_message(
    context: &RealtimeContext,
    message: &Arc<String>,
    history: CompletionHistory<AttestedWorkerCompletionResponseHistoryItem, String>,
) -> AttestedWorkerResult<(BoundRealtimeRequest, Option<PublicRequestAdmission>)> {
    if message.trim().is_empty() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeWebSocketPayloadEmpty,
            "admit Responses WebSocket request",
            "empty websocket request payload",
        ));
    }
    let json = primerouter_public_api::RequestJson::parse(message).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::RealtimeWebSocketPayloadJsonInvalid,
            "parse Responses WebSocket ingress request",
            error,
        )
    })?;
    context
        .start
        .public_contract
        .validate_envelope_projection("openai.responses.websocket", &json)
        .map_err(|error| {
            crate::infrastructure::completion_ingress::public_ingress_error(
                "admit Responses WebSocket ingress request",
                error,
            )
        })?;
    let wrapped = json.get("response").filter(|body| body.is_object());
    let body = wrapped.as_ref().unwrap_or(&json);
    let body_slice = crate::infrastructure::completion_ingress::realtime_body(message, &json);
    let base = crate::infrastructure::completion_ingress::offset_in(message, body_slice);
    primerouter_public_api::validate_raw_json_model_binding(body_slice, &context.start.model)
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                "validate Responses WebSocket raw JSON model binding",
                error,
            )
        })?;
    validate_realtime_body_model_json(body, &context.start.model)?;
    let original_effort = crate::domain::completion_ingress::projected_reasoning_effort(
        AttestedWorkerProviderEndpoint::OpenAiResponses,
        body,
    )?;
    let invalid = |error| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionReasoningEffortMismatch,
            "validate WebSocket reasoning policy",
            error,
        )
    };
    let policy = context.selected_reasoning_policy()?;
    policy.validate_websocket_target().map_err(invalid)?;
    let actual_reasoning = crate::domain::completion_admission::reasoning_from_projection(
        "openai.responses.websocket",
        body,
    );
    policy
        .validate_original_intent(&actual_reasoning)
        .map_err(invalid)?;
    if policy.api_key_route
        != (context.credential.auth_mode == primerouter_trust::PartnerCredentialAuthMode::ApiKey)
        || policy.source_protocol
            != crate::domain::reasoning_policy::ReasoningPolicyProtocol::OpenAi
        || policy.target_protocol
            != crate::domain::reasoning_policy::ReasoningPolicyProtocol::OpenAi
        || policy.provider_code != context.start.llm_provider_code
        || policy.model != context.start.model
        || !policy
            .resolve(original_effort)
            .map_err(invalid)?
            .eq_ignore_ascii_case(&context.start.reasoning_effort)
    {
        return Err(invalid(
            "WebSocket reasoning policy does not match session binding".to_string(),
        ));
    }
    crate::domain::completion_ingress::validate_bound_reasoning_effort(
        &context.start.reasoning_effort,
    )?;
    let raw_source = SourceText::from(Arc::clone(message));
    let is_responses_endpoint = attested_worker_realtime_inbound_is_responses(&context.start);
    let (public_body, admission) = if is_responses_endpoint {
        let public_body = RealtimePublicBody::new(raw_source.clone(), base..base + body_slice.len());
        let admission = PublicRequestAdmission::from_projection(
            AttestedWorkerProviderEndpoint::OpenAiResponses,
            body,
            raw_source.clone(),
        )?;
        (Some(public_body), Some(admission))
    } else {
        (None, None)
    };
    let bound = BoundRealtimeRequest::new(raw_source, public_body, Arc::new(history), original_effort);
    Ok((bound, admission))
}

pub(super) struct CompiledRealtimeClientMessage {
    pub(super) body: SourceText,
    pub(super) outbound_headers: Vec<WireHeader>,
    pub(super) session_state: primerouter_compat_contract::request::OpaqueSessionState,
}

/// Compile an admitted Responses WebSocket turn in a single ABI v1 `request.compile` call,
/// with Codex Relay CAS session continuity and TEE egress security checks.
pub(super) async fn compile_responses_realtime_client_message(
    config: &AttestedWorkerConfig,
    context: &RealtimeContext,
    turn_request_id: &str,
    request: &BoundRealtimeRequest,
) -> AttestedWorkerResult<CompiledRealtimeClientMessage> {
    let policy = context.selected_reasoning_policy()?;
    if policy.preserve_native_request && request.public_body().is_none() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
            "bind original native realtime request",
            "original public body is missing",
        ));
    }
    let body_source = request
        .public_body()
        .map(RealtimePublicBody::source)
        .unwrap_or_else(|| request.raw_message());
    let parsed_body =
        primerouter_public_api::RequestJson::parse_source(body_source).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::RealtimeWebSocketPayloadJsonInvalid,
                "read original realtime request",
                error,
            )
        })?;
    let wrapped = parsed_body
        .get("response")
        .filter(|value| value.is_object());
    let body = wrapped.as_ref().unwrap_or(&parsed_body);
    validate_realtime_body_model_json(body, &context.start.model)?;
    let original_effort = crate::domain::completion_ingress::projected_reasoning_effort(
        AttestedWorkerProviderEndpoint::OpenAiResponses,
        body,
    )?;
    if original_effort != request.original_effort() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionReasoningEffortMismatch,
            "bind original realtime reasoning choice",
            "admitted effort differs from the original turn",
        ));
    }
    let actual_reasoning = crate::domain::completion_admission::reasoning_from_projection(
        "openai.responses.websocket",
        body,
    );
    policy
        .validate_original_intent(&actual_reasoning)
        .map_err(|message| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionReasoningEffortMismatch,
                "bind original queued realtime intent",
                message,
            )
        })?;
    if !policy
        .resolve(request.original_effort())
        .map_err(|message| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionReasoningEffortMismatch,
                "bind queued realtime target",
                message,
            )
        })?
        .eq_ignore_ascii_case(&context.start.reasoning_effort)
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionReasoningEffortMismatch,
            "bind queued realtime target",
            "queued original effort differs from its selected target",
        ));
    }

    let request_fingerprint = context.fingerprint_for_turn(turn_request_id);
    *context
        .current_responses_source_request
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(RealtimeActiveRequest {
        request_id: turn_request_id.to_string(),
        request: request.clone(),
        request_fingerprint: request_fingerprint.clone(),
        mapping_context: None,
        mapping_status: None,
        directory_mapping: None,
    }));

    let codex_backend = context.credential.auth_mode.is_codex_subscription_token();
    let pinned = match request_fingerprint.as_ref() {
        Some(fingerprint) => fingerprint.pinned_compatibility()?,
        None => context.pinned_configuration()?.clone(),
    };
    let channel = if codex_backend {
        ChannelKind::Codex
    } else if context.credential.auth_mode == primerouter_trust::PartnerCredentialAuthMode::ApiKey {
        ChannelKind::ApiKey
    } else {
        crate::infrastructure::provider::endpoints::channel_kind_for_code(
            &context.credential.channel_code,
        )?
    };
    let provider = crate::infrastructure::provider::endpoints::provider_id_for_code(
        &context.credential.llm_provider_code,
    )?;
    let serving_mode = if codex_backend {
        ServingMode::CodexOauth
    } else if context.start.llm_provider_code.eq_ignore_ascii_case("openai") {
        ServingMode::OpenAiApi
    } else {
        crate::infrastructure::provider::standard_serving::serving_mode_for_channel(
            &context.start.llm_provider_code,
            &context.credential.channel_code,
        )
    };
    let reasoning_effort = (!context.start.reasoning_effort.eq_ignore_ascii_case("UNSPECIFIED"))
        .then(|| ReasoningEffort::parse(&context.start.reasoning_effort))
        .flatten();
    let reasoning_override = if policy.bound_reasoning_disabled == Some(true) {
        Some(ReasoningOverride::BoundDisabled)
    } else if let Some(thinking_val) = policy.bound_thinking.as_ref() {
        Some(ReasoningOverride::BoundThinking {
            thinking: parse_thinking_mode(thinking_val)?,
        })
    } else {
        None
    };
    let url = if codex_backend {
        String::new()
    } else {
        openai_realtime_url(&context.start, &context.credential)?
    };
    let source_headers: Vec<WireHeader> = context
        .start
        .upstream_headers
        .iter()
        .flat_map(|headers| headers.iter())
        .filter(|(name, _)| !crate::domain::fingerprint_bundle::headers::credential_header(name))
        .map(|(name, value)| WireHeader::new(name.clone(), value.clone()))
        .collect();
    let history = request.completion_history();
    let binding = request_fingerprint
        .as_ref()
        .map(|fingerprint| fingerprint.binding.clone())
        .unwrap_or_default();
    let now_millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let request_event = RequestEvent {
        id: turn_request_id.to_string(),
        observed_at_unix_millis: now_millis,
    };
    let tap = crate::ports::execution_tap::Tap::for_session(
        &context.start.request_id,
        &context.noise_session,
    );

    let output = loop {
        let (revision, session_state, credentials, session) =
            if let Some(fingerprint) = request_fingerprint.as_ref() {
                let snapshot = crate::infrastructure::message_context::read_session_snapshot(
                    fingerprint,
                    channel,
                )?;
                let mut session = fingerprint.to_session_anchor(
                    Some(request_event.clone()),
                    None,
                    None,
                );
                if session.identity.initial_content_facts.is_none() {
                    session.identity.initial_content_facts = snapshot.initial_content_facts;
                }
                (
                    snapshot.revision,
                    snapshot.session_state,
                    snapshot.credentials,
                    session,
                )
            } else {
                (0, None, Default::default(), SessionAnchor::default())
            };

        let input = CompileRequestInput {
            source: InboundWireRequest {
                protocol: WireProtocol::OpenAiResponses,
                operation_path: None,
                headers: source_headers.clone(),
                body: request.raw_message().clone(),
                history: history.clone(),
            },
            target: TargetSpec {
                serving_mode,
                provider,
                channel,
                protocol: WireProtocol::OpenAiResponses,
                transport_kind: TargetTransportKind::WebSocket,
                model: context.start.model.clone(),
                reasoning_effort,
                reasoning_override: reasoning_override.clone(),
                url: url.clone(),
                stream: codex_backend,
                stream_include_usage: false,
                server_policy: None,
            },
            binding: binding.clone(),
            session,
            credentials,
            agent_context: Some(context.start.agent_context.clone()),
            directory_mapping: context.observed_upstream.mapping(),
            session_state,
        };
        let compiled = crate::infrastructure::compatibility::invoke_pinned_typed_owned::<
            CompileRequest,
        >(&pinned, input)?;

        if let Some(fingerprint) = request_fingerprint.as_ref()
            && channel == ChannelKind::Codex
        {
            let accepted = crate::infrastructure::message_context::commit_session_state(
                config,
                &context.relay_channel,
                fingerprint,
                channel,
                revision,
                &compiled.session_state,
                compiled.initial_content_facts.as_ref(),
                turn_request_id,
                &tap,
            )
            .await?;
            if !accepted {
                continue;
            }
        }
        break compiled;
    };

    crate::infrastructure::provider::standard_serving::verify_no_credential_headers(
        &output.outbound.headers,
    )?;
    let outbound_headers = output.outbound.headers;
    let session_state = output.session_state;
    let projected = output.outbound.body;
    if !codex_backend {
        crate::domain::protocol_schema::validate_public_wire_source(
            &context.start.public_contract,
            "openai.responses.websocket",
            &projected,
        )?;
    }
    let projected_json =
        primerouter_public_api::RequestJson::parse_source(&projected).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::RealtimeWebSocketPayloadJsonInvalid,
                "validate realtime model binding",
                error,
            )
        })?;
    let projected_wrapped = projected_json
        .get("response")
        .filter(|value| value.is_object());
    validate_realtime_body_model_json(
        projected_wrapped.as_ref().unwrap_or(&projected_json),
        &context.start.model,
    )?;

    let effective_agent_context = output
        .agent_context
        .unwrap_or_else(|| context.start.agent_context.clone());
    let directory_mapping = output.path_mapping;
    let mapping_status = if directory_mapping.is_some() {
        PathMappingStatus::Mapped
    } else if codex_backend
        && (effective_agent_context.source != primerouter_compat_contract::agent::UNKNOWN_AGENT
            || effective_agent_context.real_home.is_some())
    {
        PathMappingStatus::Unmapped
    } else {
        PathMappingStatus::Unsupported
    };
    context
        .observed_upstream
        .set_mapping(directory_mapping.clone());
    *context
        .current_responses_source_request
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(RealtimeActiveRequest {
        request_id: turn_request_id.to_string(),
        request: request.clone(),
        request_fingerprint,
        mapping_context: Some(effective_agent_context),
        mapping_status: Some(mapping_status),
        directory_mapping,
    }));
    context
        .path_mapping_statuses
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(turn_request_id.to_string(), mapping_status);
    Ok(CompiledRealtimeClientMessage {
        body: projected,
        outbound_headers,
        session_state,
    })
}

pub(super) fn validate_responses_wire_message(
    context: &RealtimeContext,
    message: SourceText,
) -> RealtimeResult<SourceText> {
    let _ = context.pinned_configuration()?;
    if !context.credential.auth_mode.is_codex_subscription_token() {
        crate::domain::protocol_schema::validate_public_wire_source(
            &context.start.public_contract,
            "openai.responses.websocket",
            &message,
        )?;
    }
    let parsed = primerouter_public_api::RequestJson::parse_source(&message).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::RealtimeWebSocketPayloadJsonInvalid,
            "validate Responses WebSocket wire event",
            error,
        )
    })?;
    let wrapped = parsed.get("response").filter(|value| value.is_object());
    validate_realtime_body_model_json(wrapped.as_ref().unwrap_or(&parsed), &context.start.model)?;
    Ok(message)
}

pub(super) fn validate_realtime_body_model_json(
    body: &primerouter_public_api::RequestJson<'_>,
    model: &str,
) -> RealtimeResult<()> {
    if body
        .get("model")
        .and_then(|value| value.as_str())
        .as_deref()
        != Some(model)
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
            "validate realtime model binding",
            "actual event model must match the bound execution model",
        ));
    }
    Ok(())
}

fn parse_thinking_mode(value: &Value) -> AttestedWorkerResult<ThinkingMode> {
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let display = value
        .get("display")
        .and_then(Value::as_str)
        .map(str::to_string);
    let budget_tokens = value.get("budget_tokens").and_then(Value::as_u64);
    match kind.as_str() {
        "disabled" => Ok(ThinkingMode::Disabled),
        "adaptive" => Ok(ThinkingMode::Adaptive { display }),
        "enabled" => Ok(ThinkingMode::Enabled {
            budget_tokens,
            display,
        }),
        "between_tools" => Ok(ThinkingMode::BetweenTools { display }),
        _ => Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionReasoningEffortMismatch,
            "parse bound thinking mode",
            format!("unsupported bound thinking mode {kind:?}"),
        )),
    }
}
