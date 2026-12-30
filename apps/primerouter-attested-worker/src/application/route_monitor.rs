use crate::domain::completion_pipeline::{InternalCompletionPurpose, InternalCompletionRequest};
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::{PartnerCredentialFence, StoredPartnerCredential};
use crate::domain::enclave_attested_worker::{
    AttestedWorkerProviderEndpoint, ServerCompletionPolicy,
};
use crate::domain::error::{AttestedWorkerError, AttestedWorkerRuntimeStatus};
use crate::domain::error_classifier::{ErrorClassifier, UpstreamFailureDecision};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use crate::ports::completion::CompletionUpstreamPort;
use crate::ports::credential::PartnerCredentialRepository;
use futures_util::StreamExt;
use primerouter_compat_contract::{
    ProviderId, ReasoningEffort,
    auxiliary::{AccountProbeKind, AuxObserve, ObserveOpInput, ObserveOpOutput},
};
use primerouter_core::account::{AccountConnectionTestMode, AccountConnectionTestStatus};
use primerouter_error_contract::RemoteErrorIdentity;
use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum RouteMonitorStage {
    Connecting,
    Connected,
    Thinking,
    Streaming,
}

impl RouteMonitorStage {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Connecting => "connecting",
            Self::Connected => "connected",
            Self::Thinking => "thinking",
            Self::Streaming => "streaming",
        }
    }
}

pub(crate) trait RouteMonitorStreamSink: Send + Sync {
    fn emit_stage<'a>(
        &'a self,
        stage: RouteMonitorStage,
        elapsed_millis: u64,
        ping_latency_millis: Option<u64>,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

    fn emit_delta<'a>(
        &'a self,
        text: &'a str,
        elapsed_millis: u64,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
}

pub(crate) struct RouteMonitorCommand {
    pub(crate) request_id: String,
    pub(crate) llm_provider_code: String,
    pub(crate) channel_id: String,
    pub(crate) partner_llm_account_key: String,
    pub(crate) fence: PartnerCredentialFence,
    pub(crate) upstream_route: AttestedWorkerUpstreamRoute,
    pub(crate) request_fingerprint: Option<RequestFingerprintContext>,
    pub(crate) model: String,
    pub(crate) reasoning_effort: String,
    pub(crate) prompt: String,
    pub(crate) expected: String,
    pub(crate) api_mode: AccountConnectionTestMode,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RouteMonitorResult {
    #[serde(skip)]
    pub(crate) failure: Option<UpstreamFailureDecision>,
    pub(crate) usage: Option<primerouter_trust::Usage>,
    pub(crate) latency: Option<primerouter_trust::UsageReceiptLatencyMetrics>,
    pub(crate) transport: Option<primerouter_trust::UsageReceiptTransport>,
    pub(crate) service_tier: Option<String>,
    pub(crate) upstream_response_model: Option<String>,
    pub(crate) status: AccountConnectionTestStatus,
    pub(crate) latency_millis: u64,
    pub(crate) first_content_latency_millis: u64,
    pub(crate) ping_latency_millis: Option<u64>,
    pub(crate) error_identity: Option<RemoteErrorIdentity>,
    pub(crate) upstream_error_code: Option<String>,
    pub(crate) response_excerpt: String,
    pub(crate) upstream_status_code: Option<u16>,
    pub(crate) upstream_body: String,
}

pub(crate) async fn run_route_monitor(
    partner_credentials: &dyn PartnerCredentialRepository,
    completion_upstream: &dyn CompletionUpstreamPort,
    command: RouteMonitorCommand,
    stream_sink: Option<&dyn RouteMonitorStreamSink>,
) -> RouteMonitorResult {
    let runtime_policy = crate::domain::worker_runtime_policy::current()
        .expect("Worker runtime policy must be installed before route monitoring");
    let policy = &runtime_policy.document.probe;
    let started = Instant::now();
    let credential = match monitor_credential(partner_credentials, &command) {
        Ok(value) => value,
        Err(error) => return failed_result(started, &error, None),
    };
    let started = Instant::now();
    let is_compact = command.api_mode == AccountConnectionTestMode::Compact;
    let completion_request = monitor_request(&credential, &command);
    let inbound_operation = completion_request.inbound_operation();
    let request = match InternalCompletionRequest::new(
        completion_request,
        InternalCompletionPurpose::AccountProbe,
    ) {
        Ok(request) => request,
        Err(error) => return failed_result(started, &error, None),
    };
    if let Some(sink) = stream_sink {
        sink.emit_stage(RouteMonitorStage::Connecting, 0, None).await;
    }
    let timeout = Duration::from_millis(policy.monitor_timeout_ms);
    if is_compact {
        let completion = tokio::time::timeout(
            timeout,
            completion_upstream.complete_internal(
                command.upstream_route.clone(),
                &credential,
                &request,
            ),
        )
        .await;
        return match completion {
            Err(_) => timeout_result(started),
            Ok(Err(error)) => failed_result(started, &error, None),
            Ok(Ok(completion)) => {
                let ping_latency_millis = completion.latency.upstream_connect_millis;
                if let Some(sink) = stream_sink {
                    sink.emit_stage(
                        RouteMonitorStage::Connected,
                        started.elapsed().as_millis() as u64,
                        ping_latency_millis,
                    )
                    .await;
                }
                finalize_buffered_completion(
                    started,
                    policy,
                    &command,
                    &request,
                    completion.facts.snapshot(),
                    completion.latency,
                    completion.transport,
                    &completion.content,
                    None,
                    stream_sink,
                )
                .await
            }
        };
    }

    let outcome = tokio::time::timeout(timeout, async {
        let mut stream = completion_upstream
            .complete_internal_stream(command.upstream_route.clone(), &credential, &request)
            .await?;
        let ping_latency_millis = stream.latency.upstream_connect_millis;
        if let Some(sink) = stream_sink {
            sink.emit_stage(
                RouteMonitorStage::Connected,
                started.elapsed().as_millis() as u64,
                ping_latency_millis,
            )
            .await;
        }
        let mut raw_body = Vec::new();
        let mut sse_buffer = Vec::new();
        let mut streamed_text = String::new();
        let mut first_content_latency_millis: Option<u64> = None;
        let mut emitted_thinking = false;
        let mut emitted_streaming = false;
        let is_sse = stream
            .content_type
            .as_deref()
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/event-stream"));
        while let Some(chunk_result) = stream.chunks.next().await {
            let chunk = match chunk_result {
                Ok(bytes) => bytes,
                Err(error) => {
                    return Ok(Err((
                        error,
                        ping_latency_millis,
                        stream.facts.snapshot(),
                        stream.latency,
                        stream.transport,
                    )));
                }
            };
            raw_body.extend_from_slice(&chunk);
            if !is_sse {
                continue;
            }
            sse_buffer.extend_from_slice(&chunk);
            while let Some((event, consumed)) = next_sse_event(&sse_buffer) {
                sse_buffer.drain(..consumed);
                let parsed = extract_sse_monitor_event(&event, inbound_operation);
                if parsed.thinking && !emitted_thinking && !emitted_streaming {
                    emitted_thinking = true;
                    if let Some(sink) = stream_sink {
                        sink.emit_stage(
                            RouteMonitorStage::Thinking,
                            started.elapsed().as_millis() as u64,
                            ping_latency_millis,
                        )
                        .await;
                    }
                }
                if !parsed.text.is_empty() {
                    let elapsed = started.elapsed().as_millis() as u64;
                    if first_content_latency_millis.is_none() {
                        first_content_latency_millis = Some(elapsed);
                    }
                    if !emitted_streaming {
                        emitted_streaming = true;
                        if let Some(sink) = stream_sink {
                            sink.emit_stage(
                                RouteMonitorStage::Streaming,
                                elapsed,
                                ping_latency_millis,
                            )
                            .await;
                        }
                    }
                    streamed_text.push_str(&parsed.text);
                    if let Some(sink) = stream_sink {
                        sink.emit_delta(&parsed.text, elapsed).await;
                    }
                }
            }
        }
        if is_sse && !sse_buffer.is_empty() {
            let parsed = extract_sse_monitor_event(&sse_buffer, inbound_operation);
            if !parsed.text.is_empty() {
                let elapsed = started.elapsed().as_millis() as u64;
                if first_content_latency_millis.is_none() {
                    first_content_latency_millis = Some(elapsed);
                }
                streamed_text.push_str(&parsed.text);
                if let Some(sink) = stream_sink {
                    sink.emit_delta(&parsed.text, elapsed).await;
                }
            }
        }
        let mut latency = stream.latency;
        if latency
            .attested_worker_upstream_first_chunk_latency_millis
            .is_none()
        {
            latency.attested_worker_upstream_first_chunk_latency_millis =
                first_content_latency_millis;
        }
        Ok(Ok((
            stream.facts.snapshot(),
            latency,
            stream.transport,
            raw_body,
            streamed_text,
            first_content_latency_millis,
        )))
    })
    .await;

    match outcome {
        Err(_) => timeout_result(started),
        Ok(Err(error)) => failed_result(started, &error, None),
        Ok(Ok(Err((error, ping_latency_millis, facts, latency, transport)))) => {
            let mut result = failed_result(started, &error, ping_latency_millis);
            result.usage = Some(facts.usage());
            result.latency = Some(latency);
            result.transport = transport;
            result.service_tier = facts.service_tier().map(str::to_string);
            result.upstream_response_model = facts.response_model().map(str::to_string);
            result
        }
        Ok(Ok(Ok((
            facts,
            latency,
            transport,
            raw_body,
            streamed_text,
            first_content_latency_millis,
        )))) => {
            if !streamed_text.is_empty() {
                finalize_text_result(
                    started,
                    policy,
                    &command,
                    facts,
                    latency,
                    transport,
                    streamed_text,
                    first_content_latency_millis,
                )
            } else {
                let raw_text = String::from_utf8_lossy(&raw_body).into_owned();
                finalize_buffered_completion(
                    started,
                    policy,
                    &command,
                    &request,
                    facts,
                    latency,
                    transport,
                    &raw_text,
                    first_content_latency_millis,
                    stream_sink,
                )
                .await
            }
        }
    }
}

fn timeout_result(started: Instant) -> RouteMonitorResult {
    RouteMonitorResult {
        usage: None,
        latency: None,
        transport: None,
        service_tier: None,
        upstream_response_model: None,
        status: AccountConnectionTestStatus::Error,
        latency_millis: started.elapsed().as_millis() as u64,
        first_content_latency_millis: 0,
        ping_latency_millis: None,
        error_identity: Some(local_error_identity(
            crate::domain::error::AttestedWorkerApiStatus::RouteMonitorTimedOut,
        )),
        failure: Some(ErrorClassifier::classify_status(
            crate::domain::error::AttestedWorkerApiStatus::RouteMonitorTimedOut,
            String::new(),
        )),
        upstream_error_code: None,
        response_excerpt: String::new(),
        upstream_status_code: None,
        upstream_body: String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
async fn finalize_buffered_completion(
    started: Instant,
    policy: &crate::domain::worker_runtime_policy::ProbePolicy,
    command: &RouteMonitorCommand,
    request: &InternalCompletionRequest,
    facts: crate::domain::upstream_facts::UpstreamFactsSnapshot,
    latency: primerouter_trust::UsageReceiptLatencyMetrics,
    transport: Option<primerouter_trust::UsageReceiptTransport>,
    raw_body: &str,
    observed_first_content_ms: Option<u64>,
    stream_sink: Option<&dyn RouteMonitorStreamSink>,
) -> RouteMonitorResult {
    let latency_millis = started.elapsed().as_millis() as u64;
    let ping_latency_millis = latency.upstream_connect_millis;
    let first_content_latency_millis = observed_first_content_ms
        .or(latency.attested_worker_upstream_first_chunk_latency_millis)
        .or(latency.attested_worker_upstream_headers_latency_millis)
        .unwrap_or(latency_millis);
    let provider =
        crate::infrastructure::provider::endpoints::provider_id_for_code(&command.llm_provider_code)
            .unwrap_or(ProviderId::Compatible);
    let response_text: Option<String> = match crate::infrastructure::compatibility::invoke_typed_owned::<
        AuxObserve,
    >(
        request.request(),
        ObserveOpInput::AccountProbe {
            provider,
            kind: AccountProbeKind::ResponseText {
                body: raw_body.to_string(),
            },
        },
    ) {
        Ok(ObserveOpOutput::AccountText { text }) => text,
        Ok(_) => None,
        Err(error) => {
            let mut result = failed_result(started, &error, ping_latency_millis);
            result.usage = Some(facts.usage());
            result.latency = Some(latency);
            result.transport = transport;
            result.service_tier = facts.service_tier().map(str::to_string);
            result.upstream_response_model = facts.response_model().map(str::to_string);
            return result;
        }
    };
    let Some(response_text) = response_text else {
        let excerpt = truncate(raw_body, policy.response_excerpt_chars);
        return RouteMonitorResult {
            usage: Some(facts.usage()),
            latency: Some(latency),
            transport,
            service_tier: facts.service_tier().map(str::to_string),
            upstream_response_model: facts.response_model().map(str::to_string),
            status: AccountConnectionTestStatus::Failed,
            latency_millis,
            first_content_latency_millis,
            ping_latency_millis,
            error_identity: Some(local_error_identity(
                crate::domain::error::AttestedWorkerApiStatus::RouteMonitorResponseTextMissing,
            )),
            failure: Some(ErrorClassifier::classify_status(
                crate::domain::error::AttestedWorkerApiStatus::RouteMonitorResponseTextMissing,
                String::new(),
            )),
            upstream_error_code: None,
            response_excerpt: excerpt,
            upstream_status_code: None,
            upstream_body: String::new(),
        };
    };
    if let Some(sink) = stream_sink
        && !response_text.is_empty()
    {
        sink.emit_stage(
            RouteMonitorStage::Streaming,
            latency_millis,
            ping_latency_millis,
        )
        .await;
        sink.emit_delta(&response_text, latency_millis).await;
    }
    finalize_text_result(
        started,
        policy,
        command,
        facts,
        latency,
        transport,
        response_text,
        Some(first_content_latency_millis),
    )
}

#[allow(clippy::too_many_arguments)]
fn finalize_text_result(
    started: Instant,
    policy: &crate::domain::worker_runtime_policy::ProbePolicy,
    command: &RouteMonitorCommand,
    facts: crate::domain::upstream_facts::UpstreamFactsSnapshot,
    latency: primerouter_trust::UsageReceiptLatencyMetrics,
    transport: Option<primerouter_trust::UsageReceiptTransport>,
    response_text: String,
    observed_first_content_ms: Option<u64>,
) -> RouteMonitorResult {
    let latency_millis = started.elapsed().as_millis() as u64;
    let ping_latency_millis = latency.upstream_connect_millis;
    let first_content_latency_millis = observed_first_content_ms
        .or(latency.attested_worker_upstream_first_chunk_latency_millis)
        .or(latency.attested_worker_upstream_headers_latency_millis)
        .unwrap_or(latency_millis);
    let excerpt = truncate(&response_text, policy.response_excerpt_chars);
    if !contains_expected_answer(&response_text, &command.expected) {
        return RouteMonitorResult {
            usage: Some(facts.usage()),
            latency: Some(latency),
            transport,
            service_tier: facts.service_tier().map(str::to_string),
            upstream_response_model: facts.response_model().map(str::to_string),
            status: AccountConnectionTestStatus::Failed,
            latency_millis,
            first_content_latency_millis,
            ping_latency_millis,
            error_identity: Some(local_error_identity(
                crate::domain::error::AttestedWorkerApiStatus::RouteMonitorChallengeMismatch,
            )),
            failure: Some(ErrorClassifier::classify_status(
                crate::domain::error::AttestedWorkerApiStatus::RouteMonitorChallengeMismatch,
                String::new(),
            )),
            upstream_error_code: None,
            response_excerpt: excerpt,
            upstream_status_code: None,
            upstream_body: String::new(),
        };
    }
    RouteMonitorResult {
        usage: Some(facts.usage()),
        latency: Some(latency),
        transport,
        service_tier: facts.service_tier().map(str::to_string),
        upstream_response_model: facts.response_model().map(str::to_string),
        status: if ping_latency_millis
            .is_some_and(|connect| connect >= policy.degraded_threshold_ms)
        {
            AccountConnectionTestStatus::Degraded
        } else {
            AccountConnectionTestStatus::Operational
        },
        latency_millis,
        first_content_latency_millis,
        ping_latency_millis,
        error_identity: None,
        failure: None,
        upstream_error_code: None,
        response_excerpt: excerpt,
        upstream_status_code: None,
        upstream_body: String::new(),
    }
}

struct ParsedSseMonitorEvent {
    text: String,
    thinking: bool,
}

fn next_sse_event(buffer: &[u8]) -> Option<(Vec<u8>, usize)> {
    let lf = buffer
        .windows(2)
        .position(|part| part == b"\n\n")
        .map(|index| (index, 2_usize));
    let crlf = buffer
        .windows(4)
        .position(|part| part == b"\r\n\r\n")
        .map(|index| (index, 4_usize));
    let (index, delimiter_len) = match (lf, crlf) {
        (Some(a), Some(b)) => if a.0 <= b.0 { a } else { b },
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return None,
    };
    Some((buffer[..index].to_vec(), index + delimiter_len))
}

fn extract_sse_monitor_event(
    event: &[u8],
    inbound_operation: AttestedWorkerProviderEndpoint,
) -> ParsedSseMonitorEvent {
    let text = String::from_utf8_lossy(event);
    let data = text
        .lines()
        .filter_map(|line| line.strip_prefix("data:").map(str::trim_start))
        .collect::<Vec<_>>()
        .join("\n");
    let trimmed = data.trim();
    if trimmed.is_empty() || trimmed == "[DONE]" {
        return ParsedSseMonitorEvent {
            text: String::new(),
            thinking: false,
        };
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) else {
        return ParsedSseMonitorEvent {
            text: String::new(),
            thinking: false,
        };
    };
    match inbound_operation {
        AttestedWorkerProviderEndpoint::ClaudeMessages => {
            let event_type = value.get("type").and_then(serde_json::Value::as_str);
            if event_type == Some("content_block_delta") {
                let delta_type = value
                    .pointer("/delta/type")
                    .and_then(serde_json::Value::as_str);
                if delta_type == Some("text_delta") {
                    let piece = value
                        .pointer("/delta/text")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    return ParsedSseMonitorEvent {
                        text: piece,
                        thinking: false,
                    };
                }
                if delta_type == Some("thinking_delta") {
                    return ParsedSseMonitorEvent {
                        text: String::new(),
                        thinking: true,
                    };
                }
            } else if event_type == Some("content_block_start")
                && value
                    .pointer("/content_block/type")
                    .and_then(serde_json::Value::as_str)
                    == Some("thinking")
            {
                return ParsedSseMonitorEvent {
                    text: String::new(),
                    thinking: true,
                };
            }
        }
        AttestedWorkerProviderEndpoint::OpenAiChatCompletions => {
            let mut piece = String::new();
            let mut thinking = false;
            if let Some(choices) = value.get("choices").and_then(serde_json::Value::as_array) {
                for choice in choices {
                    if let Some(content) = choice
                        .pointer("/delta/content")
                        .and_then(serde_json::Value::as_str)
                    {
                        piece.push_str(content);
                    }
                    if choice
                        .pointer("/delta/reasoning_content")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|s| !s.is_empty())
                        || choice
                            .pointer("/delta/reasoning")
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|s| !s.is_empty())
                    {
                        thinking = true;
                    }
                }
            }
            return ParsedSseMonitorEvent {
                text: piece,
                thinking,
            };
        }
        _ => {
            use primerouter_core::responses_websocket::ResponsesStreamEventKind;
            match value
                .get("type")
                .and_then(serde_json::Value::as_str)
                .and_then(ResponsesStreamEventKind::parse)
            {
                Some(ResponsesStreamEventKind::OutputTextDelta) => {
                    let piece = value
                        .get("delta")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    return ParsedSseMonitorEvent {
                        text: piece,
                        thinking: false,
                    };
                }
                Some(ResponsesStreamEventKind::ReasoningDelta) => {
                    return ParsedSseMonitorEvent {
                        text: String::new(),
                        thinking: true,
                    };
                }
                _ => {}
            }
        }
    }
    ParsedSseMonitorEvent {
        text: String::new(),
        thinking: false,
    }
}

fn monitor_credential(
    partner_credentials: &dyn PartnerCredentialRepository,
    command: &RouteMonitorCommand,
) -> crate::domain::error::AttestedWorkerResult<StoredPartnerCredential> {
    command.fence.validate().map_err(|field| {
        crate::domain::error::AttestedWorkerError::InvalidCredentialFence { field }
    })?;
    let credential = partner_credentials
        .get_for_maintenance(&command.fence)
        .ok_or_else(|| {
            crate::domain::error::AttestedWorkerError::SelectedPartnerCredentialUnavailable {
                llm_provider_code: command.llm_provider_code.clone(),
                model: command.model.clone(),
                partner_llm_account_key: command.partner_llm_account_key.clone(),
                realtime: false,
            }
        })?;
    if credential.llm_provider_code != command.llm_provider_code
        || credential.channel_id != command.channel_id
        || credential.partner_llm_account_key != command.partner_llm_account_key
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RouteMonitorCredentialIdentityMismatch,
            "validate route monitor credential",
            "credential provider, channel, or account key does not match the monitor request",
        ));
    }
    credential.require_fresh_access_token()?;
    Ok(credential)
}

fn monitor_request(
    credential: &StoredPartnerCredential,
    command: &RouteMonitorCommand,
) -> CompletionRequest {
    let is_anthropic = crate::infrastructure::provider::endpoints::provider_id_for_code(
        &credential.llm_provider_code,
    )
    .ok()
        == Some(primerouter_compat_contract::ProviderId::Anthropic);
    let inbound_operation = if command.api_mode == AccountConnectionTestMode::Messages
        || (is_anthropic
            && credential.auth_mode != primerouter_trust::PartnerCredentialAuthMode::ApiKey)
    {
        AttestedWorkerProviderEndpoint::ClaudeMessages
    } else if command.api_mode == AccountConnectionTestMode::ChatCompletions {
        AttestedWorkerProviderEndpoint::OpenAiChatCompletions
    } else {
        AttestedWorkerProviderEndpoint::OpenAiResponses
    };
    let instructions =
        (inbound_operation == AttestedWorkerProviderEndpoint::OpenAiResponses).then(|| {
            if command.expected.trim().is_empty() {
                "Respond briefly to the user.".to_string()
            } else {
                "Answer the arithmetic challenge exactly and briefly.".to_string()
            }
        });
    let is_compact = command.api_mode == AccountConnectionTestMode::Compact;
    let effort = ReasoningEffort::parse(&command.reasoning_effort);
    let user_role = primerouter_core::responses_websocket::ResponsesMessageRole::User
        .as_str()
        .expect("user role wire name");
    let message_item = primerouter_core::responses_websocket::ResponsesItemKind::Message
        .as_str()
        .expect("message item wire name");
    let body_json = match inbound_operation {
        AttestedWorkerProviderEndpoint::ClaudeMessages => {
            let mut body = serde_json::json!({
                "model": command.model,
                "max_tokens": 256,
                "stream": true,
                "messages": [{
                    "role": user_role,
                    "content": command.prompt,
                }],
            });
            if let Some(effort) = effort {
                body["output_config"] = serde_json::json!({ "effort": effort.as_str() });
            }
            serde_json::to_string(&body).expect("route monitor Claude body serializes")
        }
        AttestedWorkerProviderEndpoint::OpenAiChatCompletions => {
            let mut body = serde_json::json!({
                "model": command.model,
                "stream": true,
                "messages": [{
                    "role": user_role,
                    "content": command.prompt,
                }],
            });
            if let Some(effort) = effort {
                body["reasoning_effort"] = serde_json::json!(effort.as_str());
            }
            serde_json::to_string(&body).expect("route monitor Chat body serializes")
        }
        _ => {
            let mut body = serde_json::json!({
                "model": command.model,
                "input": [{
                    "type": message_item,
                    "role": user_role,
                    "content": [{
                        "type": "input_text",
                        "text": command.prompt,
                    }],
                }],
            });
            if !is_compact {
                body["stream"] = serde_json::json!(true);
                if let Some(effort) = effort {
                    body["reasoning"] = serde_json::json!({ "effort": effort.as_str() });
                }
            }
            serde_json::to_string(&body).expect("route monitor Responses body serializes")
        }
    };
    let mut request_fingerprint = command.request_fingerprint.clone();
    if let Some(context) = &mut request_fingerprint {
        credential.bind_antigravity_project(context);
    }
    {
        let mut request = CompletionRequest::from_source(
            crate::domain::enclave_attested_worker::AttestedWorkerCompletionRequest {
                public_contract_hash: String::new(),
                agent_context: Default::default(),
                request_id: command.request_id.clone(),
                llm_provider_code: command.llm_provider_code.clone(),
                model: command.model.clone(),
                execution_route_policy: Default::default(),
                reasoning_effort: command.reasoning_effort.to_ascii_lowercase(),
                channel_code: Some(credential.channel_code.clone()),
                partner_llm_account_key: Some(credential.partner_llm_account_key.clone()),
                partner_llm_account_key_type: Some(credential.partner_llm_account_key_type.clone()),
                inbound_operation,
                operation_path: is_compact.then(|| "/compact".to_string()),
                http_method: None,
                request_characteristics: Vec::new(),
                body_json: Some(std::sync::Arc::new(body_json)),
                body_bytes: None,
                body_content_type: Some("application/json".to_string()),
                upstream_headers: None,
                request_fingerprint,
                completion_response_history: Default::default(),
                reasoning_content_by_id: Default::default(),
                allowed_upstream_domains: Vec::new(),
                allow_byok_exact_hosts: false,
            },
        );
        request.compatibility_bundle = Default::default();
        request.observed_upstream = Default::default();
        request.observed_path_mapping = None;
        request.reasoning_policy_sha256 = None;
        request.reasoning_policy_json = String::new();
        request.public_contract = primerouter_public_api::baseline_public_contract();
        request.admitted_public_request = None;
        request.client_response_stream = !is_compact;
        request.server_completion_policy = Some(ServerCompletionPolicy {
            instructions,
            max_output_tokens: Some(256),
            ..ServerCompletionPolicy::default()
        });
        request
    }
}

fn failed_result(
    started: Instant,
    error: &crate::domain::error::AttestedWorkerError,
    ping_latency_millis: Option<u64>,
) -> RouteMonitorResult {
    crate::application::observation::failure("maintenance.route_monitor", error);
    let decision = ErrorClassifier::classify_worker_error(error);
    let upstream_status_code =
        (decision.upstream_status_code > 0).then_some(decision.upstream_status_code);
    let upstream_error_code =
        (!decision.upstream_error_code.is_empty()).then(|| decision.upstream_error_code.clone());
    let upstream_body = decision.audit_upstream_body.clone();
    RouteMonitorResult {
        usage: None,
        latency: None,
        transport: None,
        service_tier: None,
        upstream_response_model: None,
        status: AccountConnectionTestStatus::Error,
        latency_millis: started.elapsed().as_millis() as u64,
        first_content_latency_millis: 0,
        ping_latency_millis,
        error_identity: Some(
            RemoteErrorIdentity::new(
                decision.canonical_error_code.clone(),
                decision.canonical_biz_code,
                decision.canonical_http_code,
                None,
                decision.safe_message.clone(),
            )
            .expect("Attested Worker errors must produce valid identities"),
        ),
        failure: Some(decision),
        upstream_error_code,
        response_excerpt: String::new(),
        upstream_status_code,
        upstream_body,
    }
}

fn local_error_identity(
    status: crate::domain::error::AttestedWorkerApiStatus,
) -> RemoteErrorIdentity {
    RemoteErrorIdentity::new(
        status.error_code().to_string(),
        status.biz_code(),
        status.http_code(),
        None,
        status.message().to_string(),
    )
    .expect("Attested Worker status identities must be valid")
}

fn contains_expected_answer(content: &str, expected: &str) -> bool {
    if expected.trim().is_empty() {
        return !content.trim().is_empty();
    }
    content
        .split(|ch: char| !(ch.is_ascii_digit() || ch == '-'))
        .any(|token| token == expected)
}

fn truncate(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}
