use crate::application::config::AttestedWorkerConfig;
use crate::domain::completion_pipeline::CompiledWireRequest;
use crate::domain::completion_request::{CompletionRequest, PathMappingStatus};
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::infrastructure::http_transport::UpstreamHttpClient;
use crate::infrastructure::message_context::{self, SessionCredentialContext};
use crate::infrastructure::provider::{
    antigravity, claude, completion_adapter, endpoints, openai, standard_serving,
};
use crate::ports::completion::{UpstreamCompletion, UpstreamCompletionStream};
use primerouter_compat_contract::{
    AntigravitySearchApiProvider, ChannelKind, ReasoningEffort, RequestEvent, SessionAnchor,
    TargetTransportKind, ThinkingMode, WireProtocol,
    auxiliary::{AuxSearch, AuxiliaryOperation, EndpointParams, SearchMode, SearchOpInput, SearchOpOutput},
    request::{
        CompileRequest, CompileRequestInput, CompiledRequestOutput, InboundWireRequest,
        ReasoningOverride, TargetSpec,
    },
    source::SourceText,
};
use primerouter_trust::PartnerCredentialAuthMode;
use serde_json::Value;
use tonic::transport::Channel;

pub(crate) use crate::infrastructure::provider::shared::UpstreamAccountProbe;

/// Single canonical ABI v1 `request.compile` call with Relay CAS session continuity,
/// TEE `egress_binding_guard`, and credential-header isolation fence.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn compile_upstream_request(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    credential: &StoredPartnerCredential,
    request: &mut CompletionRequest,
    transport_kind: TargetTransportKind,
    stream: bool,
    stream_include_usage: bool,
    url_override: Option<String>,
    search_api_provider: Option<AntigravitySearchApiProvider>,
) -> AttestedWorkerResult<CompiledRequestOutput> {
    compile_upstream_request_with_body(
        worker_config,
        relay_channel,
        credential,
        request,
        transport_kind,
        stream,
        stream_include_usage,
        url_override,
        search_api_provider,
        None,
    )
    .await
}

/// Same as `compile_upstream_request`, optionally overriding the inbound source body
/// (used by standalone hosted search and realtime HTTP fallback turns).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn compile_upstream_request_with_body(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    credential: &StoredPartnerCredential,
    request: &mut CompletionRequest,
    transport_kind: TargetTransportKind,
    stream: bool,
    stream_include_usage: bool,
    url_override: Option<String>,
    search_api_provider: Option<AntigravitySearchApiProvider>,
    source_body_override: Option<SourceText>,
) -> AttestedWorkerResult<CompiledRequestOutput> {
    let upstream_operation = request
        .upstream_operation()
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionUpstreamOperationMissing,
                "compile upstream request",
                "selected upstream operation is missing",
            )
        })?;
    let target_protocol = upstream_operation.wire_protocol().ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionUpstreamOperationMissing,
            "compile upstream request",
            "upstream operation is not a completion wire protocol",
        )
    })?;
    let inbound_protocol = request
        .inbound_operation()
        .wire_protocol()
        .or_else(|| source_body_override.as_ref().map(|_| target_protocol))
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                "compile upstream request",
                "inbound operation is not a completion wire protocol",
            )
        })?;
    let source_body = match source_body_override {
        Some(body) => body,
        None => request
            .source()
            .body_json
            .as_ref()
            .map(|s| SourceText::from(s.clone()))
            .or_else(|| request.wire.body_json.clone())
            .ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::CompletionIngressJsonRequired,
                    "compile upstream request",
                    "JSON request body is required for compilation",
                )
            })?,
    };
    let channel = if credential.auth_mode == PartnerCredentialAuthMode::ApiKey {
        ChannelKind::ApiKey
    } else {
        endpoints::channel_kind_for_code(&credential.channel_code)?
    };
    let provider = if channel == ChannelKind::ApiKey && super::api_key::config(request).is_some() {
        endpoints::provider_id_for_code(&credential.llm_provider_code)
            .unwrap_or(primerouter_compat_contract::ProviderId::Compatible)
    } else {
        endpoints::provider_id_for_code(&credential.llm_provider_code)?
    };
    let serving_mode = standard_serving::mode(request)?;
    let url = match url_override {
        Some(url) => url,
        None => resolve_target_url(credential, request)?,
    };
    let (reasoning_effort, reasoning_override) = resolve_reasoning_controls(request)?;
    let source_headers = request.source_wire_headers();
    let history = request.completion_history();
    let binding = request.binding_context();
    let server_policy = request
        .server_completion_policy
        .as_ref()
        .map(|policy| policy.to_contract());
    let tap = crate::ports::execution_tap::Tap::for_request(request);
    let now_millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let request_event = RequestEvent {
        id: request.request_id().clone(),
        observed_at_unix_millis: now_millis,
    };

    let output = loop {
        let (revision, session_state, credentials, session) =
            if let Some(context) = request.request_fingerprint.as_ref() {
                let snapshot = message_context::read_session_snapshot(context, channel)?;
                let mut session = context.to_session_anchor(
                    Some(request_event.clone()),
                    search_api_provider,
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
                protocol: inbound_protocol,
                operation_path: request.operation_path().clone(),
                headers: source_headers.clone(),
                body: source_body.clone(),
                history: history.clone(),
            },
            target: TargetSpec {
                serving_mode,
                provider,
                channel,
                protocol: target_protocol,
                transport_kind,
                model: request.model().clone(),
                reasoning_effort,
                reasoning_override: reasoning_override.clone(),
                url: url.clone(),
                stream,
                stream_include_usage,
                server_policy: server_policy.clone(),
            },
            binding: binding.clone(),
            session,
            credentials,
            agent_context: Some(request.agent_context.clone()),
            directory_mapping: request.observed_upstream.mapping(),
            session_state,
        };
        let compiled =
            crate::infrastructure::compatibility::invoke_typed_owned::<CompileRequest>(
                request, input,
            )?;

        if let Some(context) = request.request_fingerprint.as_ref()
            && matches!(channel, ChannelKind::Codex | ChannelKind::AntigravityOauth)
        {
            let accepted = message_context::commit_session_state(
                worker_config,
                relay_channel,
                context,
                channel,
                revision,
                &compiled.session_state,
                compiled.initial_content_facts.as_ref(),
                request.request_id(),
                &tap,
            )
            .await?;
            if !accepted {
                continue;
            }
        }
        break compiled;
    };

    // TEE security fences: verify zero credential headers and billing/model/stream/store integrity.
    standard_serving::verify_no_credential_headers(&output.outbound.headers)?;
    standard_serving::egress_binding_guard(request, &output.outbound.body)?;

    request.wire.body_json = Some(output.outbound.body.clone());
    request.wire.body_bytes = None;
    request.response_plan = Some(output.response_plan.clone());
    if let Some(agent_ctx) = output.agent_context.clone() {
        request.agent_context = agent_ctx.clone();
        request.observed_upstream.set_agent_context(Some(agent_ctx));
    }
    request.observed_upstream.set_mapping(output.path_mapping.clone());
    let path_mapping_status = if output.path_mapping.is_some() {
        PathMappingStatus::Mapped
    } else if request.supports_path_mapping() {
        PathMappingStatus::Unmapped
    } else {
        PathMappingStatus::Unsupported
    };
    request.observed_path_mapping = Some(path_mapping_status);
    request
        .observed_upstream
        .set_path_mapping_status(Some(path_mapping_status));
    request.compiled_request = Some(output.clone());
    if transport_kind == TargetTransportKind::Http
        && let Some(encoding) = output
            .outbound
            .body_encoding
            .or(output.transport.request_body_encoding)
    {
        let compressed =
            crate::infrastructure::provider::fingerprint::compress_source_body(
                &output.outbound.body,
                encoding,
            )?;
        request.set_precompressed_body(output.outbound.body.clone(), encoding, compressed);
    }
    if !request.skip_companion_session {
        let guard = crate::infrastructure::compat_session::on_http_turn_preparing(
            worker_config,
            relay_channel,
            credential,
            request,
            &output,
            transport_kind,
        )
        .await;
        request.attach_compat_turn_guard(guard);
    }
    Ok(output)
}

fn resolve_target_url(
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<String> {
    if credential.auth_mode == PartnerCredentialAuthMode::ApiKey
        && let Some(config) = super::api_key::config(request)
    {
        let mut url = config.select(request.inbound_operation())?.url.clone();
        if let Some(path) = request.operation_path().as_deref()
            && !path.is_empty()
            && !url.ends_with(path)
        {
            url.push_str(path);
        }
        return Ok(url);
    }
    // Subscription URLs are resolved from BundleStore inside WASM `request.compile` when empty.
    Ok(String::new())
}

fn resolve_reasoning_controls(
    request: &CompletionRequest,
) -> AttestedWorkerResult<(Option<ReasoningEffort>, Option<ReasoningOverride>)> {
    let effort = (!request.reasoning_effort.eq_ignore_ascii_case("UNSPECIFIED"))
        .then(|| ReasoningEffort::parse(&request.reasoning_effort))
        .flatten();
    if request.bound_reasoning_disabled()? == Some(true) {
        return Ok((effort, Some(ReasoningOverride::BoundDisabled)));
    }
    if let Some(thinking_val) = request.bound_thinking()? {
        let thinking = parse_thinking_mode(&thinking_val)?;
        return Ok((effort, Some(ReasoningOverride::BoundThinking { thinking })));
    }
    Ok((effort, None))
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

fn ordinary_completion(op: AttestedWorkerProviderEndpoint) -> bool {
    matches!(
        op,
        AttestedWorkerProviderEndpoint::OpenAiResponses
            | AttestedWorkerProviderEndpoint::OpenAiChatCompletions
            | AttestedWorkerProviderEndpoint::ClaudeMessages
    )
}

pub(crate) async fn complete(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let mut request = prepare_dispatched_request(credential, request)?;
    send_completion(
        worker_config,
        relay_channel,
        http_client,
        credential,
        &mut request,
    )
    .await
}

fn prepare_dispatched_request(
    credential: &StoredPartnerCredential,
    request: CompletionRequest,
) -> AttestedWorkerResult<CompletionRequest> {
    crate::ports::execution_tap::Tap::for_request(&request).input(&request);
    if request.inbound_operation() == AttestedWorkerProviderEndpoint::OpenAiCompletions
        && credential.auth_mode != PartnerCredentialAuthMode::ApiKey
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
            "route legacy Completions request",
            "legacy Completions requires an OpenAI API Key account",
        ));
    }
    let resolved = with_resolved_upstream_operation(credential, request)?;
    let validated = CompiledWireRequest::new(resolved, credential)?.validate()?;
    Ok(validated.request().clone())
}

pub(crate) fn upstream_stream_mode(
    auth_mode: PartnerCredentialAuthMode,
    upstream_operation: Option<AttestedWorkerProviderEndpoint>,
    client_stream: bool,
) -> bool {
    client_stream
        || (auth_mode == PartnerCredentialAuthMode::ClaudeOAuth
            && upstream_operation == Some(AttestedWorkerProviderEndpoint::ClaudeMessages))
        || (auth_mode == PartnerCredentialAuthMode::AntigravityOAuth
            && upstream_operation
                == Some(AttestedWorkerProviderEndpoint::AntigravityStreamGenerateContent))
}

async fn send_completion(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    upstream_request: &mut CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    if upstream_request.inbound_operation() == AttestedWorkerProviderEndpoint::OpenAiAlphaSearch {
        return complete_alpha_search_request(
            worker_config,
            relay_channel,
            http_client,
            credential,
            upstream_request,
        )
        .await;
    }
    if credential.is_cpa_oauth() {
        let mut completion = super::cpa::complete(
            credential,
            upstream_request,
            http_client.signal_observer(),
        )
        .await?;
        completion.executed_operation = upstream_request.upstream_operation();
        return Ok(completion);
    }
    if is_api_key_credential(credential) || super::api_key::config(upstream_request).is_some() {
        if super::api_key::config(upstream_request).is_none() {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                "execute API Key request",
                "channel execution configuration missing",
            ));
        }
        let credential_context =
            SessionCredentialContext::for_request(worker_config, relay_channel, upstream_request);
        if ordinary_completion(upstream_request.inbound_operation()) {
            compile_upstream_request(
                worker_config,
                relay_channel,
                credential,
                upstream_request,
                TargetTransportKind::Http,
                false,
                false,
                None,
                None,
            )
            .await?;
        }
        let mut completion = super::api_key::complete(
            http_client,
            credential,
            upstream_request,
            credential_context,
        )
        .await?;
        completion.executed_operation = upstream_request.upstream_operation();
        crate::ports::execution_tap::Tap::for_request(upstream_request)
            .bytes("client-response", completion.content.as_bytes());
        return Ok(completion);
    }
    if upstream_request
        .llm_provider_code()
        .eq_ignore_ascii_case("openai")
    {
        let credential_context =
            SessionCredentialContext::for_request(worker_config, relay_channel, upstream_request);
        let completion = openai::service::complete_chat_completions(
            worker_config,
            relay_channel,
            http_client,
            credential,
            upstream_request,
        )
        .await?;
        let (mut completion, credentials) =
            completion_adapter::adapt_completion_response_with_credentials(
                upstream_request,
                credential,
                completion,
            )
            .map_err(|error| {
                AttestedWorkerError::upstream_response_failure(
                    AttestedWorkerRuntimeStatus::OpenAiResponseAdaptationFailed,
                    "OpenAI",
                    error,
                )
            })?;
        if let Some(context) = credential_context {
            context.record(credentials).await?;
        }
        completion.executed_operation = upstream_request.upstream_operation();
        return Ok(completion);
    }
    if upstream_request
        .llm_provider_code()
        .eq_ignore_ascii_case("anthropic")
        || upstream_request
            .llm_provider_code()
            .eq_ignore_ascii_case("claude")
    {
        let credential_context =
            SessionCredentialContext::for_request(worker_config, relay_channel, upstream_request);
        let stream = upstream_stream_mode(
            credential.auth_mode,
            upstream_request.upstream_operation(),
            false,
        );
        compile_upstream_request(
            worker_config,
            relay_channel,
            credential,
            upstream_request,
            TargetTransportKind::Http,
            stream,
            false,
            None,
            None,
        )
        .await?;
        let completion = claude::service::chat::complete_messages(
            http_client,
            credential,
            upstream_request,
        )
        .await?;
        let (mut completion, credentials) =
            completion_adapter::adapt_completion_response_with_credentials(
                upstream_request,
                credential,
                completion,
            )
            .map_err(|error| {
                AttestedWorkerError::upstream_response_failure(
                    AttestedWorkerRuntimeStatus::ClaudeResponseAdaptationFailed,
                    "Claude",
                    error,
                )
            })?;
        if let Some(context) = credential_context {
            context.record(credentials).await?;
        }
        completion.executed_operation = upstream_request.upstream_operation();
        return Ok(completion);
    }
    if is_google_provider(upstream_request.llm_provider_code()) {
        let credential_context =
            SessionCredentialContext::for_request(worker_config, relay_channel, upstream_request);
        let stream = upstream_stream_mode(
            credential.auth_mode,
            upstream_request.upstream_operation(),
            false,
        );
        let search_api_provider = credential
            .antigravity_web_search_api_provider(upstream_request.model())
            .and_then(AntigravitySearchApiProvider::parse);
        compile_upstream_request(
            worker_config,
            relay_channel,
            credential,
            upstream_request,
            TargetTransportKind::Http,
            stream,
            false,
            None,
            search_api_provider,
        )
        .await?;
        let completion = antigravity::service::complete_generate(
            http_client,
            credential,
            upstream_request,
        )
        .await?;
        let (mut completion, credentials) =
            completion_adapter::adapt_completion_response_with_credentials(
                upstream_request,
                credential,
                completion,
            )
            .map_err(|error| {
                AttestedWorkerError::upstream_response_failure(
                    AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
                    "Antigravity",
                    error,
                )
            })?;
        if let Some(context) = credential_context {
            context.record(credentials).await?;
        }
        completion.executed_operation = upstream_request.upstream_operation();
        return Ok(completion);
    }
    Err(AttestedWorkerError::UnsupportedLlmProvider {
        llm_provider_code: upstream_request.llm_provider_code().clone(),
        realtime: false,
    })
}

pub(crate) async fn complete_stream(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    let mut request = prepare_dispatched_request(credential, request)?;
    send_completion_stream(
        worker_config,
        relay_channel,
        http_client,
        credential,
        &mut request,
    )
    .await
}

async fn send_completion_stream(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    upstream_request: &mut CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    if upstream_request.inbound_operation() == AttestedWorkerProviderEndpoint::OpenAiAlphaSearch {
        let recorder = upstream_request.observed_upstream.recorder().clone();
        return complete_alpha_search_request(
            worker_config,
            relay_channel,
            http_client,
            credential,
            upstream_request,
        )
        .await
        .map(|completion| UpstreamCompletionStream::from_completion(completion, recorder));
    }
    if credential.is_cpa_oauth() {
        let mut completion = super::cpa::stream(
            credential,
            upstream_request,
            http_client.signal_observer().cloned(),
        )
        .await?;
        completion.executed_operation = upstream_request.upstream_operation();
        return Ok(completion);
    }
    if is_api_key_credential(credential) || super::api_key::config(upstream_request).is_some() {
        if super::api_key::config(upstream_request).is_none() {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                "execute API Key request",
                "channel execution configuration missing",
            ));
        }
        let credential_context =
            SessionCredentialContext::for_request(worker_config, relay_channel, upstream_request);
        if ordinary_completion(upstream_request.inbound_operation()) {
            let stream_include_usage = upstream_request
                .admitted_public_request
                .as_ref()
                .is_some_and(|admitted| admitted.stream_include_usage())
                || upstream_request.upstream_operation()
                    == Some(AttestedWorkerProviderEndpoint::OpenAiChatCompletions);
            compile_upstream_request(
                worker_config,
                relay_channel,
                credential,
                upstream_request,
                TargetTransportKind::Http,
                true,
                stream_include_usage,
                None,
                None,
            )
            .await?;
        }
        let mut completion = super::api_key::stream(
            http_client,
            credential,
            upstream_request,
            credential_context,
        )
        .await?;
        completion.executed_operation = upstream_request.upstream_operation();
        completion.chunks = crate::ports::execution_tap::Tap::for_request(upstream_request)
            .stream("client-response", completion.chunks);
        return Ok(completion);
    }
    if upstream_request
        .llm_provider_code()
        .eq_ignore_ascii_case("openai")
    {
        let credential_context =
            SessionCredentialContext::for_request(worker_config, relay_channel, upstream_request);
        let completion = openai::service::complete_chat_completions_stream(
            worker_config,
            relay_channel,
            http_client,
            credential,
            upstream_request,
        )
        .await?;
        let mut completion = completion_adapter::adapt_completion_stream_from_upstream(
            upstream_request,
            credential,
            completion,
            credential_context,
        )
        .map_err(|error| {
            AttestedWorkerError::upstream_response_failure(
                AttestedWorkerRuntimeStatus::OpenAiStreamAdaptationFailed,
                "OpenAI",
                error,
            )
        })?;
        completion.executed_operation = upstream_request.upstream_operation();
        return Ok(completion);
    }
    if upstream_request
        .llm_provider_code()
        .eq_ignore_ascii_case("anthropic")
        || upstream_request
            .llm_provider_code()
            .eq_ignore_ascii_case("claude")
    {
        let credential_context =
            SessionCredentialContext::for_request(worker_config, relay_channel, upstream_request);
        compile_upstream_request(
            worker_config,
            relay_channel,
            credential,
            upstream_request,
            TargetTransportKind::Http,
            true,
            false,
            None,
            None,
        )
        .await?;
        let completion = claude::service::chat::complete_messages_stream(
            http_client,
            credential,
            upstream_request,
        )
        .await?;
        let mut completion = completion_adapter::adapt_completion_stream_from_upstream(
            upstream_request,
            credential,
            completion,
            credential_context,
        )
        .map_err(|error| {
            AttestedWorkerError::upstream_response_failure(
                AttestedWorkerRuntimeStatus::ClaudeStreamAdaptationFailed,
                "Claude",
                error,
            )
        })?;
        completion.executed_operation = upstream_request.upstream_operation();
        return Ok(completion);
    }
    if is_google_provider(upstream_request.llm_provider_code()) {
        let credential_context =
            SessionCredentialContext::for_request(worker_config, relay_channel, upstream_request);
        let search_api_provider = credential
            .antigravity_web_search_api_provider(upstream_request.model())
            .and_then(AntigravitySearchApiProvider::parse);
        compile_upstream_request(
            worker_config,
            relay_channel,
            credential,
            upstream_request,
            TargetTransportKind::Http,
            true,
            false,
            None,
            search_api_provider,
        )
        .await?;
        let completion = antigravity::service::complete_generate_stream(
            http_client,
            credential,
            upstream_request,
        )
        .await?;
        let mut completion = completion_adapter::adapt_completion_stream_from_upstream(
            upstream_request,
            credential,
            completion,
            credential_context,
        )
        .map_err(|error| {
            AttestedWorkerError::upstream_response_failure(
                AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
                "Antigravity",
                error,
            )
        })?;
        completion.executed_operation = upstream_request.upstream_operation();
        return Ok(completion);
    }
    let recorder = upstream_request.observed_upstream.recorder().clone();
    send_completion(
        worker_config,
        relay_channel,
        http_client,
        credential,
        upstream_request,
    )
    .await
    .map(|completion| UpstreamCompletionStream::from_completion(completion, recorder))
}

fn with_resolved_upstream_operation(
    credential: &StoredPartnerCredential,
    request: CompletionRequest,
) -> AttestedWorkerResult<CompletionRequest> {
    let upstream_operation = resolve_upstream_operation(credential, &request)?;
    if request
        .upstream_operation()
        .is_some_and(|selected| selected != upstream_operation)
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionRouteCredentialIdentityMismatch,
            "bind upstream completion operation",
            "attempt upstream operation does not match the selected credential",
        ));
    }
    let mut resolved = request;
    resolved.bind_account(credential, upstream_operation);
    crate::domain::reasoning_policy::bind_completion_attempt(
        &mut resolved,
        credential,
        upstream_operation,
    )?;
    Ok(resolved)
}

pub(crate) fn resolve_upstream_operation(
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<AttestedWorkerProviderEndpoint> {
    use AttestedWorkerProviderEndpoint as Operation;

    if credential.is_cpa_oauth() {
        if !matches!(
            request.inbound_operation(),
            Operation::OpenAiChatCompletions | Operation::OpenAiResponses | Operation::ClaudeMessages
        ) {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                "select CPA endpoint",
                "CPA OAuth channels support chat_completions, responses, and messages endpoints only",
            ));
        }
        return Ok(request.inbound_operation());
    }

    if is_api_key_credential(credential) || super::api_key::config(request).is_some() {
        let config = super::api_key::config(request).ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                "select API Key endpoint",
                "channel execution configuration missing",
            )
        })?;
        super::api_key::validate_config(config)?;
        if request.inbound_operation() == Operation::OpenAiAlphaSearch {
            if credential.llm_provider_code.eq_ignore_ascii_case("openai") {
                return config
                    .select_protocol(crate::domain::api_key_execution::ApiKeyProtocol::Responses)?
                    .operation();
            }
            if credential
                .llm_provider_code
                .eq_ignore_ascii_case("anthropic")
                || credential.llm_provider_code.eq_ignore_ascii_case("claude")
            {
                return config
                    .select_protocol(crate::domain::api_key_execution::ApiKeyProtocol::Messages)?
                    .operation();
            }
        }
        return config.select(request.inbound_operation())?.operation();
    }

    let is_alpha_search = request.inbound_operation() == Operation::OpenAiAlphaSearch;
    let text_ingress = matches!(
        request.inbound_operation(),
        Operation::OpenAiChatCompletions | Operation::OpenAiResponses | Operation::ClaudeMessages
    );
    let upstream_operation = if credential.llm_provider_code.eq_ignore_ascii_case("openai") {
        if text_ingress && credential.auth_mode.is_codex_subscription_token() {
            Operation::ChatGptCodexResponses
        } else {
            request.inbound_operation()
        }
    } else if credential
        .llm_provider_code
        .eq_ignore_ascii_case("anthropic")
        || credential.llm_provider_code.eq_ignore_ascii_case("claude")
    {
        if text_ingress || is_alpha_search {
            Operation::ClaudeMessages
        } else {
            request.inbound_operation()
        }
    } else if is_google_provider(&credential.llm_provider_code) {
        if is_alpha_search {
            Operation::AntigravityGenerateContent
        } else if text_ingress {
            Operation::AntigravityStreamGenerateContent
        } else {
            request.inbound_operation()
        }
    } else {
        return Err(AttestedWorkerError::UnsupportedLlmProvider {
            llm_provider_code: credential.llm_provider_code.clone(),
            realtime: false,
        });
    };
    Ok(upstream_operation)
}

pub(crate) async fn probe_account(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request_fingerprint: Option<&RequestFingerprintContext>,
    progress: Option<&dyn crate::ports::probe_progress::ProbeProgress>,
) -> Option<UpstreamAccountProbe> {
    if credential.is_cpa_oauth() {
        return Some(super::cpa::probe_for_upstream_adapter(credential).await);
    }
    if is_api_key_credential(credential)
        || request_fingerprint.is_some_and(|context| context.execution.is_some())
    {
        return None;
    }
    if is_api_key_credential(credential)
        || request_fingerprint.is_some_and(|context| context.execution.is_some())
    {
        return Some(
            match request_fingerprint.filter(|context| context.execution.is_some()) {
                Some(context) => super::api_key::probe(http_client, credential, context).await,
                None => {
                    UpstreamAccountProbe::network_failure(AttestedWorkerError::runtime_message(
                        AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                        "probe configured API Key channel",
                        "channel execution configuration missing",
                    ))
                }
            },
        );
    }
    if let Err(error) = crate::domain::protocol_schema::ensure_active_bundle_set_consistency() {
        return Some(UpstreamAccountProbe::network_failure(error));
    }
    if credential.llm_provider_code.eq_ignore_ascii_case("openai") {
        return Some(
            openai::service::probe_account(http_client, credential, request_fingerprint, progress)
                .await,
        );
    }
    if credential
        .llm_provider_code
        .eq_ignore_ascii_case("anthropic")
        || credential.llm_provider_code.eq_ignore_ascii_case("claude")
    {
        return Some(
            claude::service::chat::probe_account(
                http_client,
                credential,
                request_fingerprint,
                progress,
            )
            .await,
        );
    }
    if is_google_provider(&credential.llm_provider_code) {
        return Some(
            antigravity::service::probe_account(
                http_client,
                credential,
                request_fingerprint,
                progress,
            )
            .await,
        );
    }
    None
}

pub(crate) async fn probe_account_usage(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request_fingerprint: Option<&RequestFingerprintContext>,
) -> Option<UpstreamAccountProbe> {
    if credential.is_cpa_oauth() {
        return Some(super::cpa::probe_for_upstream_adapter(credential).await);
    }
    if is_api_key_credential(credential)
        || request_fingerprint.is_some_and(|context| context.execution.is_some())
    {
        return None;
    }
    if let Err(error) = crate::domain::protocol_schema::ensure_active_bundle_set_consistency() {
        return Some(UpstreamAccountProbe::network_failure(error));
    }
    let probe = if credential.llm_provider_code.eq_ignore_ascii_case("openai") {
        openai::service::probe_account_usage(http_client, credential, request_fingerprint).await
    } else if credential
        .llm_provider_code
        .eq_ignore_ascii_case("anthropic")
        || credential.llm_provider_code.eq_ignore_ascii_case("claude")
    {
        claude::service::chat::probe_account_usage(http_client, credential, request_fingerprint)
            .await
    } else if is_google_provider(&credential.llm_provider_code) {
        antigravity::service::probe_account_usage(http_client, credential, request_fingerprint)
            .await
    } else {
        return None;
    };
    Some(probe)
}

fn is_api_key_credential(credential: &StoredPartnerCredential) -> bool {
    credential.auth_mode == PartnerCredentialAuthMode::ApiKey
        || credential.channel_code.eq_ignore_ascii_case("api_key")
}

fn is_google_provider(provider_code: &str) -> bool {
    provider_code.eq_ignore_ascii_case("google")
        || provider_code.eq_ignore_ascii_case("antigravity")
}

async fn complete_alpha_search_request(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let provider = request.llm_provider_code();
    let session_for = |search_api_provider: Option<AntigravitySearchApiProvider>| {
        request
            .request_fingerprint
            .as_ref()
            .map(|ctx| ctx.to_session_anchor(None, search_api_provider, None))
            .unwrap_or_default()
    };

    if provider.eq_ignore_ascii_case("openai") {
        if credential.auth_mode == PartnerCredentialAuthMode::ApiKey
            && super::api_key::config(request).is_some()
        {
            let source = alpha_search_body(request)?;
            let prepared = prepare_search_body(
                request,
                SearchMode::HostedWebSearch,
                session_for(None),
                source,
            )?;
            let finalized = finalize_search_body(request, prepared)?;
            let mut body_value: Value =
                serde_json::from_str(finalized.as_str()).map_err(|error| {
                    AttestedWorkerError::runtime(
                        AttestedWorkerRuntimeStatus::OpenAiResponsesRequestJsonInvalid,
                        "decode hosted search request",
                        error,
                    )
                })?;
            body_value["stream"] = Value::Bool(false);
            let mut rendered = request.clone();
            rendered.client_response_stream = false;
            let serialized = SourceText::from(serde_json::to_string(&body_value).map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::UpstreamJsonRequestSerializationFailed,
                    "serialize hosted search request",
                    error,
                )
            })?);
            standard_serving::egress_binding_guard(&rendered, &serialized)?;
            rendered.wire.body_json = Some(serialized);
            let completion =
                super::api_key::complete_raw(
                    http_client,
                    credential,
                    &rendered,
                    crate::domain::api_key_execution::ApiKeyProtocol::Responses,
                )
                    .await?;
            return project_alpha_search_response(
                request,
                credential,
                completion,
                AttestedWorkerProviderEndpoint::OpenAiResponses,
            );
        }
        if !credential.auth_mode.is_codex_subscription_token() {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                "dispatch OpenAI standalone search",
                "OpenAI search requires a Codex subscription or configured API Key credential",
            ));
        }
        return openai::service::complete_search_request(
            worker_config,
            relay_channel,
            http_client,
            credential,
            request,
        )
        .await;
    }

    if is_google_provider(provider) {
        if is_api_key_credential(credential) || super::api_key::config(request).is_some() {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                "dispatch Google standalone search",
                "Google API Key credentials do not use Antigravity OAuth standalone search",
            ));
        }
        let source = alpha_search_body(request)?;
        let selection = select_antigravity_web_search_model(request, credential);
        let search_api_provider = selection
            .api_provider
            .as_deref()
            .and_then(AntigravitySearchApiProvider::parse);
        let prepared = prepare_search_body(
            request,
            SearchMode::AntigravityWebSearch,
            session_for(search_api_provider),
            source,
        )?;
        let body_text = if selection.model != request.model().as_str() {
            let mut body_value: Value = serde_json::from_str(prepared.as_str()).map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::CompletionIngressJsonRequired,
                    "decode Antigravity search request",
                    error,
                )
            })?;
            body_value["model"] = Value::String(selection.model.clone());
            serde_json::to_string(&body_value)
                .map_err(|error| {
                    AttestedWorkerError::runtime(
                        AttestedWorkerRuntimeStatus::UpstreamJsonRequestSerializationFailed,
                        "serialize Antigravity search request",
                        error,
                    )
                })?
                .into()
        } else {
            prepared
        };
        let mut rendered = request.with_execution_model(selection.model);
        standard_serving::egress_binding_guard(&rendered, &body_text)?;
        rendered.wire.body_json = Some(body_text);
        let completion = antigravity::service::complete_web_search(
            worker_config,
            relay_channel,
            http_client,
            credential,
            &rendered,
            selection.use_web_search_profile,
        )
        .await?;
        return project_alpha_search_response(
            request,
            credential,
            completion,
            AttestedWorkerProviderEndpoint::AntigravityGenerateContent,
        );
    }

    if provider.eq_ignore_ascii_case("anthropic") || provider.eq_ignore_ascii_case("claude") {
        let source = alpha_search_body(request)?;
        let prepared = prepare_search_body(
            request,
            SearchMode::ClaudeWebSearch,
            session_for(None),
            source,
        )?;
        let mut rendered = request.clone();
        if credential.auth_mode == PartnerCredentialAuthMode::ApiKey
            && super::api_key::config(request).is_some()
        {
            rendered.client_response_stream = false;
            standard_serving::egress_binding_guard(&rendered, &prepared)?;
            rendered.wire.body_json = Some(prepared);
            let completion =
                super::api_key::complete_raw(
                    http_client,
                    credential,
                    &rendered,
                    crate::domain::api_key_execution::ApiKeyProtocol::Messages,
                )
                    .await?;
            return project_alpha_search_response(
                request,
                credential,
                completion,
                AttestedWorkerProviderEndpoint::ClaudeMessages,
            );
        }
        compile_upstream_request_with_body(
            worker_config,
            relay_channel,
            credential,
            &mut rendered,
            TargetTransportKind::Http,
            true,
            false,
            None,
            None,
            Some(prepared),
        )
        .await?;
        let completion =
            claude::service::chat::complete_messages(http_client, credential, &rendered).await?;
        let completion = completion_adapter::aggregate_native_search_response(
            &rendered,
            credential,
            WireProtocol::AnthropicMessages,
            completion,
        )?;
        return project_alpha_search_response(
            request,
            credential,
            completion,
            AttestedWorkerProviderEndpoint::ClaudeMessages,
        );
    }

    Err(AttestedWorkerError::UnsupportedLlmProvider {
        llm_provider_code: request.llm_provider_code().clone(),
        realtime: false,
    })
}

fn prepare_search_body(
    request: &CompletionRequest,
    mode: SearchMode,
    session: SessionAnchor,
    body: SourceText,
) -> AttestedWorkerResult<SourceText> {
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<AuxSearch>(
        request,
        SearchOpInput::Prepare {
            mode,
            binding: request.binding_context(),
            session,
            body,
        },
    )?;
    match output {
        SearchOpOutput::Body { body } => Ok(body),
        SearchOpOutput::NormalizedSearch { .. } => Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
            "prepare standalone search request",
            "unexpected search response variant",
        )),
    }
}

fn finalize_search_body(
    request: &CompletionRequest,
    body: SourceText,
) -> AttestedWorkerResult<SourceText> {
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<AuxSearch>(
        request,
        SearchOpInput::Finalize { body },
    )?;
    match output {
        SearchOpOutput::Body { body } => Ok(body),
        SearchOpOutput::NormalizedSearch { .. } => Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
            "finalize standalone search request",
            "unexpected search finalization variant",
        )),
    }
}

fn alpha_search_body(request: &CompletionRequest) -> AttestedWorkerResult<SourceText> {
    request
        .wire
        .body_json
        .as_ref()
        .filter(|value| !value.as_str().trim().is_empty())
        .cloned()
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionIngressJsonRequired,
                "read standalone search request",
                "JSON search request body is required",
            )
        })
}

fn project_alpha_search_response(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    mut completion: UpstreamCompletion,
    executed_operation: AttestedWorkerProviderEndpoint,
) -> AttestedWorkerResult<UpstreamCompletion> {
    if let Some(protocol) = executed_operation.wire_protocol() {
        completion_adapter::check_buffered_upstream_failure(
            request,
            credential,
            protocol,
            &completion,
        )?;
    }
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<AuxSearch>(
        request,
        SearchOpInput::Response {
            body: SourceText::from(std::mem::take(&mut completion.content)),
        },
    )?;
    let SearchOpOutput::NormalizedSearch { output, results } = output else {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
            "decode standalone search response",
            "unexpected search response variant",
        ));
    };
    completion.content = serde_json::to_string(&serde_json::json!({
        "output": output,
        "results": results,
    }))
    .map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::UpstreamJsonRequestSerializationFailed,
            "serialize standalone search response",
            error,
        )
    })?;
    completion.content_type = Some("application/json".into());
    completion.executed_operation = Some(executed_operation);
    Ok(completion)
}

struct AntigravityWebSearchSelection {
    model: String,
    api_provider: Option<String>,
    use_web_search_profile: bool,
}

fn is_gemini_model_id(model: &str) -> bool {
    model.trim().to_ascii_lowercase().starts_with("gemini-")
}

fn has_antigravity_web_search_profile(request: &CompletionRequest) -> bool {
    let Some(context) = request.request_fingerprint.as_ref() else {
        return false;
    };
    endpoints::resolve_context(
        context,
        ChannelKind::AntigravityOauth,
        AuxiliaryOperation::WebSearch,
        None,
        EndpointParams::default(),
    )
    .is_ok()
}

fn has_verified_antigravity_profile(request: &CompletionRequest, candidate: &str) -> bool {
    let Some(context) = request.request_fingerprint.as_ref() else {
        return false;
    };
    endpoints::resolve_context(
        context,
        ChannelKind::AntigravityOauth,
        AuxiliaryOperation::GenerateContent,
        Some(candidate),
        EndpointParams::default(),
    )
    .is_ok()
}

fn pick_antigravity_web_search_candidate(
    requested_model: &str,
    candidates: &[&str],
) -> Option<String> {
    if is_gemini_model_id(requested_model) {
        if let Some(exact) = candidates
            .iter()
            .find(|candidate| candidate.eq_ignore_ascii_case(requested_model))
        {
            return Some((*exact).to_string());
        }
        let requested_lower = requested_model.to_ascii_lowercase();
        if let Some(matched) = candidates.iter().find(|candidate| {
            let cand_lower = candidate.to_ascii_lowercase();
            let family = cand_lower
                .rsplit_once('-')
                .map(|(prefix, _)| prefix)
                .unwrap_or(cand_lower.as_str());
            !family.is_empty() && requested_lower.starts_with(family)
        }) {
            return Some((*matched).to_string());
        }
    }
    if let Some(default_flash) = candidates
        .iter()
        .find(|candidate| candidate.eq_ignore_ascii_case("gemini-helium-low"))
    {
        return Some((*default_flash).to_string());
    }
    candidates.first().copied().map(str::to_string)
}

fn select_antigravity_web_search_model(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
) -> AntigravityWebSearchSelection {
    const DEFAULT_WEB_SEARCH_MODELS: [&str; 3] = [
        "gemini-helium-low",
        "gemini-4-hydrogen-low",
        "gemini-4-neon-low",
    ];
    let requested_model = request.model().as_str();
    let use_web_search_profile = has_antigravity_web_search_profile(request);

    if use_web_search_profile
        && let Some(selected) = credential
            .antigravity_web_search_model_ids
            .iter()
            .map(|candidate| candidate.trim())
            .find(|candidate| !candidate.is_empty())
    {
        return AntigravityWebSearchSelection {
            model: selected.to_string(),
            api_provider: credential
                .antigravity_web_search_api_provider(selected)
                .map(str::to_string),
            use_web_search_profile: true,
        };
    }

    if !use_web_search_profile {
        let verified_account_candidates: Vec<&str> = credential
            .antigravity_web_search_model_ids
            .iter()
            .map(String::as_str)
            .filter(|candidate| {
                is_gemini_model_id(candidate) && has_verified_antigravity_profile(request, candidate)
            })
            .collect();
        if let Some(selected) =
            pick_antigravity_web_search_candidate(requested_model, &verified_account_candidates)
        {
            let api_provider = credential
                .antigravity_web_search_api_provider(&selected)
                .map(str::to_string);
            return AntigravityWebSearchSelection {
                model: selected,
                api_provider,
                use_web_search_profile: false,
            };
        }
    }

    let mut fallback_pool: Vec<&str> = Vec::with_capacity(DEFAULT_WEB_SEARCH_MODELS.len() + 1);
    for candidate in DEFAULT_WEB_SEARCH_MODELS {
        fallback_pool.push(candidate);
    }
    if is_gemini_model_id(requested_model)
        && !fallback_pool
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(requested_model))
    {
        fallback_pool.push(requested_model);
    }
    let verified_fallbacks: Vec<&str> = fallback_pool
        .into_iter()
        .filter(|candidate| {
            use_web_search_profile || has_verified_antigravity_profile(request, candidate)
        })
        .collect();
    let selected = pick_antigravity_web_search_candidate(requested_model, &verified_fallbacks)
        .unwrap_or_else(|| {
            if is_gemini_model_id(requested_model) {
                requested_model.to_string()
            } else {
                DEFAULT_WEB_SEARCH_MODELS[0].to_string()
            }
        });
    let api_provider = credential
        .antigravity_web_search_api_provider(&selected)
        .map(str::to_string);
    AntigravityWebSearchSelection {
        model: selected,
        api_provider,
        use_web_search_profile,
    }
}
