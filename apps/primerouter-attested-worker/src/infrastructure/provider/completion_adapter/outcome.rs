use crate::domain::compatibility::PinnedFingerprintBundle;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{
    CanonicalUpstreamError as DomainCanonicalUpstreamError, ErrorClassifier,
    StreamEventFailureContext, UpstreamProtocol, now_unix_millis_best_effort,
};
use crate::infrastructure::http_transport::observation::{
    RawHttpStreamObserver, next_sse_event, sse_data,
};
use crate::ports::completion::{CompletionStreamFailureRenderer, UpstreamCompletionStream};
use bytes::Bytes;
use futures_util::{StreamExt, stream};
use primerouter_compat_contract::{
    CanonicalUpstreamError, WireProtocol,
    response::{RenderStreamError, RenderStreamErrorInput},
};
use primerouter_trust::{PartnerCredentialAuthMode, UsageReceiptOutcomeStatus};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct StreamFailureMeta {
    pub(super) auth_mode: PartnerCredentialAuthMode,
    pub(super) channel_id: String,
    pub(super) provider_code: String,
    pub(super) channel_code: String,
    pub(super) model: Option<String>,
    pub(super) response_headers: HeaderMap,
    pub(super) secret_to_redact: Option<String>,
    pub(super) pinned: Option<PinnedFingerprintBundle>,
}

impl StreamFailureMeta {
    pub(super) fn new(
        request: &CompletionRequest,
        credential: &StoredPartnerCredential,
        response_headers: Option<&BTreeMap<String, String>>,
    ) -> Self {
        Self::with_header_map(request, credential, header_map_from_btree(response_headers))
    }

    pub(super) fn with_header_map(
        request: &CompletionRequest,
        credential: &StoredPartnerCredential,
        response_headers: HeaderMap,
    ) -> Self {
        Self {
            auth_mode: credential.auth_mode,
            channel_id: credential.channel_id.clone(),
            provider_code: credential.llm_provider_code.clone(),
            channel_code: credential.channel_code.clone(),
            model: Some(request.model().clone()),
            response_headers,
            secret_to_redact: (!credential.access_token.is_empty())
                .then(|| credential.access_token.clone()),
            pinned: request.pinned_configuration().ok(),
        }
    }
}

pub(super) fn classify_raw_upstream_error(
    meta: &StreamFailureMeta,
    protocol: WireProtocol,
    raw_frame: &str,
    http_status_hint: Option<u16>,
) -> AttestedWorkerError {
    let provider_label = protocol_provider_label(Some(protocol));
    let ctx = StreamEventFailureContext {
        protocol: upstream_protocol(protocol),
        raw_frame,
        canonical: None,
        response_headers: Some(&meta.response_headers),
        auth_mode: meta.auth_mode,
        channel_id: &meta.channel_id,
        provider_code: &meta.provider_code,
        channel_code: &meta.channel_code,
        model: meta.model.as_deref(),
        http_status_hint,
        secret_to_redact: meta.secret_to_redact.as_deref(),
        now_millis: now_unix_millis_best_effort(),
        pinned: meta.pinned.as_ref(),
    };
    let classified = ErrorClassifier::classify_stream_event_failure(&ctx);
    let reason = if classified.decision.safe_message.trim().is_empty() {
        "upstream returned an error response".to_string()
    } else {
        classified.decision.safe_message.clone()
    };
    AttestedWorkerError::from_classified_event(provider_label, reason, classified)
}

pub(super) fn classify_canonical_upstream_error(
    meta: &StreamFailureMeta,
    protocol: WireProtocol,
    err: &CanonicalUpstreamError,
) -> AttestedWorkerError {
    let provider_label = protocol_provider_label(Some(protocol));
    let domain_err = DomainCanonicalUpstreamError::from(err);
    let raw_frame = serde_json::to_string(err).unwrap_or_else(|_| err.message.clone());
    let ctx = StreamEventFailureContext {
        protocol: upstream_protocol(protocol),
        raw_frame: &raw_frame,
        canonical: Some(&domain_err),
        response_headers: Some(&meta.response_headers),
        auth_mode: meta.auth_mode,
        channel_id: &meta.channel_id,
        provider_code: &meta.provider_code,
        channel_code: &meta.channel_code,
        model: meta.model.as_deref(),
        http_status_hint: err.http_status,
        secret_to_redact: meta.secret_to_redact.as_deref(),
        now_millis: now_unix_millis_best_effort(),
        pinned: meta.pinned.as_ref(),
    };
    let classified = ErrorClassifier::classify_stream_event_failure(&ctx);
    let reason = if err.message.trim().is_empty() {
        "upstream emitted a stream error".to_string()
    } else {
        err.message.clone()
    };
    AttestedWorkerError::from_classified_event(provider_label, reason, classified)
}

pub(super) fn track_completion_stream_outcome(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    protocol: Option<WireProtocol>,
    mut completion: UpstreamCompletionStream,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    let renderer = ProtocolFailureRenderer {
        // Error frames are emitted by the final delivery layer, after any
        // cross-protocol bridge, so they use the caller's protocol.
        protocol: request
            .inbound_operation()
            .wire_protocol()
            .unwrap_or(WireProtocol::OpenAiResponses),
        pinned: request.pinned_configuration()?,
    };
    let content_is_sse = completion
        .content_type
        .as_deref()
        .is_some_and(|value| value.to_ascii_lowercase().contains("text/event-stream"));
    completion.delivery.set_failure_renderer(Arc::new(renderer));
    if !completion.observe_raw_chunks {
        return Ok(completion);
    }
    completion.observe_raw_chunks = false;

    let meta = StreamFailureMeta::new(request, credential, completion.response_headers.as_ref());
    let provider_label = protocol_provider_label(protocol);

    // Buffer original bytes until semantic output commits the attempt. Supplier
    // failures before that boundary must still reach Relay for account retry,
    // including native API Key and subscription streams.
    let chunks = completion.chunks;
    completion.chunks = Box::pin(stream::unfold(
        OutcomeStreamState {
            observer: if completion.raw_observed_at_transport {
                None
            } else {
                use crate::infrastructure::provider::error_identity::ObservationSource;
                let proto = match protocol {
                    Some(_) => observation_protocol(protocol),
                    None => request.response_protocol(),
                };
                Some(RawHttpStreamObserver::for_request(
                    request,
                    credential,
                    proto,
                    completion.content_type.as_deref().unwrap_or(""),
                    meta.response_headers.clone(),
                )?)
            },
            recorder: request.observed_upstream.recorder().clone(),
            provider: provider_label,
            chunks,
            finished: false,
        },
        |mut state| async move {
            if state.finished {
                return None;
            }
            match state.chunks.next().await {
                Some(Ok(bytes)) => {
                    if let Some(observer) = &mut state.observer
                        && let Err(error) = observer.push(&bytes)
                    {
                        state.finished = true;
                        return Some((Err(error), state));
                    }
                    Some((Ok(bytes), state))
                }
                Some(Err(error)) => {
                    if let Some(observer) = &state.observer {
                        observer.failure(&error);
                    }
                    state.finished = true;
                    Some((Err(error), state))
                }
                None => {
                    state.finished = true;
                    if let Some(observer) = &mut state.observer
                        && let Err(error) = observer.finish()
                    {
                        return Some((Err(error), state));
                    }
                    let facts = state.recorder.handle().snapshot();
                    if let Some(outcome) = facts.upstream_outcome()
                        && outcome.terminal_event.as_deref() == Some("unexpected_eof")
                        && outcome.status != UsageReceiptOutcomeStatus::Completed
                    {
                        return Some((
                            Err(AttestedWorkerError::upstream_response_failure_message(
                                AttestedWorkerRuntimeStatus::UpstreamStreamIncomplete,
                                state.provider,
                                outcome.message.clone().unwrap_or_else(|| {
                                    "upstream stream ended before a terminal event".into()
                                }),
                            )),
                            state,
                        ));
                    }
                    None
                }
            }
        },
    ));
    completion.chunks = match protocol {
        Some(WireProtocol::OpenAiResponses) => guard_pre_output(
            completion.chunks,
            "responses",
            "OpenAI Responses",
            content_is_sse,
            request.pinned_configuration()?,
            meta,
        ),
        Some(WireProtocol::AnthropicMessages) => guard_pre_output(
            completion.chunks,
            "messages",
            "Anthropic Messages",
            content_is_sse,
            request.pinned_configuration()?,
            meta,
        ),
        Some(WireProtocol::GeminiCcpa) => guard_pre_output(
            completion.chunks,
            "antigravity",
            "Antigravity",
            content_is_sse,
            request.pinned_configuration()?,
            meta,
        ),
        Some(WireProtocol::OpenAiChatCompletions) => guard_pre_output(
            completion.chunks,
            "chat",
            "Chat Completions",
            content_is_sse,
            request.pinned_configuration()?,
            meta,
        ),
        None => completion.chunks,
    };
    Ok(completion)
}

struct ProtocolFailureRenderer {
    protocol: WireProtocol,
    pinned: crate::domain::compatibility::PinnedFingerprintBundle,
}

impl CompletionStreamFailureRenderer for ProtocolFailureRenderer {
    fn render_failure(&self, error: &AttestedWorkerError) -> AttestedWorkerResult<Vec<u8>> {
        let reply = crate::infrastructure::compatibility::invoke_pinned_typed::<RenderStreamError>(
            &self.pinned,
            &RenderStreamErrorInput {
                protocol: self.protocol,
                canonical_error_code: error.error_code().to_string(),
                message: error.safe_message().to_string(),
            },
        )?;
        Ok(reply.bytes)
    }
}

struct OutcomeStreamState {
    observer: Option<RawHttpStreamObserver>,
    recorder: crate::domain::upstream_facts::UpstreamFactsRecorder,
    provider: &'static str,
    chunks: std::pin::Pin<
        Box<dyn futures_util::Stream<Item = AttestedWorkerResult<Bytes>> + Send + 'static>,
    >,
    finished: bool,
}

struct PreOutputGuardState {
    chunks: std::pin::Pin<
        Box<dyn futures_util::Stream<Item = Result<Bytes, AttestedWorkerError>> + Send + 'static>,
    >,
    buffered: VecDeque<Bytes>,
    inspection_buffer: Vec<u8>,
    protocol: &'static str,
    provider: &'static str,
    content_is_sse: bool,
    pinned: crate::domain::compatibility::PinnedFingerprintBundle,
    meta: StreamFailureMeta,
    released: bool,
    finished: bool,
}

enum PreOutputDecision {
    Continue,
    Release,
    Reject(AttestedWorkerError),
}

fn guard_pre_output(
    chunks: std::pin::Pin<
        Box<dyn futures_util::Stream<Item = Result<Bytes, AttestedWorkerError>> + Send + 'static>,
    >,
    protocol: &'static str,
    provider: &'static str,
    content_is_sse: bool,
    pinned: crate::domain::compatibility::PinnedFingerprintBundle,
    meta: StreamFailureMeta,
) -> std::pin::Pin<
    Box<dyn futures_util::Stream<Item = Result<Bytes, AttestedWorkerError>> + Send + 'static>,
> {
    Box::pin(stream::unfold(
        PreOutputGuardState {
            chunks,
            protocol,
            provider,
            content_is_sse,
            pinned,
            meta,
            buffered: VecDeque::new(),
            inspection_buffer: Vec::new(),
            released: false,
            finished: false,
        },
        |mut state| async move {
            loop {
                if state.finished {
                    return None;
                }
                if state.released {
                    if let Some(bytes) = state.buffered.pop_front() {
                        return Some((Ok(bytes), state));
                    }
                    return state.chunks.next().await.map(|item| (item, state));
                }
                let decision = match state.chunks.next().await {
                    Some(Ok(bytes)) if bytes.is_empty() => continue,
                    Some(Ok(bytes)) => {
                        state.buffered.push_back(bytes.clone());
                        state.observe(&bytes)
                    }
                    Some(Err(error)) => PreOutputDecision::Reject(error),
                    None => {
                        let remaining = std::mem::take(&mut state.inspection_buffer);
                        match state.inspect_event(&remaining) {
                            PreOutputDecision::Continue => {
                                if !state.content_is_sse && !state.buffered.is_empty() {
                                    PreOutputDecision::Release
                                } else {
                                    PreOutputDecision::Reject(
                                        AttestedWorkerError::upstream_response_failure_message(
                                            AttestedWorkerRuntimeStatus::UpstreamStreamIncomplete,
                                            state.provider,
                                            "upstream stream ended before semantic output or a terminal event",
                                        ),
                                    )
                                }
                            }
                            decision => decision,
                        }
                    }
                };
                match decision {
                    PreOutputDecision::Continue => continue,
                    PreOutputDecision::Release => state.released = true,
                    PreOutputDecision::Reject(error) => {
                        state.buffered.clear();
                        state.finished = true;
                        return Some((Err(error), state));
                    }
                }
            }
        },
    ))
}

impl PreOutputGuardState {
    fn observe(&mut self, bytes: &[u8]) -> PreOutputDecision {
        self.inspection_buffer.extend_from_slice(bytes);
        if !self.content_is_sse
            && self
                .inspection_buffer
                .windows(5)
                .any(|part| part == b"data:")
        {
            self.content_is_sse = true;
        }
        while let Some((event, consumed)) = next_sse_event(&self.inspection_buffer) {
            let decision = self.inspect_event(&event);
            self.inspection_buffer.drain(..consumed);
            if !matches!(decision, PreOutputDecision::Continue) {
                return decision;
            }
        }
        if raw_json_error_payload(&self.inspection_buffer).is_some() {
            let payload = std::mem::take(&mut self.inspection_buffer);
            return self.inspect_event(&payload);
        }
        if !self.content_is_sse
            && serde_json::from_slice::<Value>(&self.inspection_buffer).is_ok()
        {
            return PreOutputDecision::Release;
        }
        PreOutputDecision::Continue
    }

    fn inspect_event(&mut self, event: &[u8]) -> PreOutputDecision {
        let Some(data) = sse_data(event).or_else(|| raw_json_error_payload(event)) else {
            return PreOutputDecision::Continue;
        };
        let observation = match crate::infrastructure::provider::error_identity::observe_frame(
            &self.pinned,
            self.protocol,
            &data,
        ) {
            Ok(observation) => observation,
            Err(error) => return PreOutputDecision::Reject(error),
        };
        if observation.done {
            return PreOutputDecision::Continue;
        }
        if !observation.valid {
            return PreOutputDecision::Release;
        }
        match observation.pre_output_kind.as_str() {
            "wait" => PreOutputDecision::Continue,
            "completed" | "release" => PreOutputDecision::Release,
            "failure" => {
                let ctx = StreamEventFailureContext {
                    protocol: UpstreamProtocol::from_wire_str(self.protocol),
                    raw_frame: &data,
                    canonical: None,
                    response_headers: Some(&self.meta.response_headers),
                    auth_mode: self.meta.auth_mode,
                    channel_id: &self.meta.channel_id,
                    provider_code: &self.meta.provider_code,
                    channel_code: &self.meta.channel_code,
                    model: self.meta.model.as_deref(),
                    http_status_hint: observation.error.as_ref().and_then(|e| e.status),
                    secret_to_redact: self.meta.secret_to_redact.as_deref(),
                    now_millis: now_unix_millis_best_effort(),
                    pinned: Some(&self.pinned),
                };
                let classified = ErrorClassifier::classify_stream_event_failure(&ctx);
                if !classified.decision.allows_account_retry() {
                    PreOutputDecision::Release
                } else {
                    let reason = observation
                        .error
                        .as_ref()
                        .and_then(|e| e.message.as_deref())
                        .unwrap_or("upstream emitted a failure before producing output")
                        .to_string();
                    PreOutputDecision::Reject(AttestedWorkerError::from_classified_event(
                        self.provider,
                        reason,
                        classified,
                    ))
                }
            }
            _ => PreOutputDecision::Reject(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
                "decode pre-output compatibility decision",
                "unknown transport action",
            )),
        }
    }
}

pub(super) fn chat_stream_error_event(
    meta: &StreamFailureMeta,
    value: &Value,
) -> AttestedWorkerError {
    let raw = value.to_string();
    let ctx = StreamEventFailureContext {
        protocol: UpstreamProtocol::Chat,
        raw_frame: &raw,
        canonical: None,
        response_headers: Some(&meta.response_headers),
        auth_mode: meta.auth_mode,
        channel_id: &meta.channel_id,
        provider_code: &meta.provider_code,
        channel_code: &meta.channel_code,
        model: meta.model.as_deref(),
        http_status_hint: None,
        secret_to_redact: meta.secret_to_redact.as_deref(),
        now_millis: now_unix_millis_best_effort(),
        pinned: meta.pinned.as_ref(),
    };
    let classified = ErrorClassifier::classify_stream_event_failure(&ctx);
    let reason = value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .unwrap_or("upstream emitted a failure before producing output")
        .to_string();
    AttestedWorkerError::from_classified_event("Chat Completions", reason, classified)
}

pub(super) fn completion_outcome_protocol(
    request: &CompletionRequest,
    upstream: Option<WireProtocol>,
) -> Option<WireProtocol> {
    if request.upstream_operation() == Some(AttestedWorkerProviderEndpoint::OpenAiCompletions) {
        return Some(WireProtocol::OpenAiChatCompletions);
    }
    if matches!(
        request.inbound_operation(),
        AttestedWorkerProviderEndpoint::OpenAiImagesGenerations
            | AttestedWorkerProviderEndpoint::OpenAiImagesEdits
    ) {
        Some(WireProtocol::OpenAiResponses)
    } else {
        upstream
    }
}

fn header_map_from_btree(headers: Option<&BTreeMap<String, String>>) -> HeaderMap {
    let mut map = HeaderMap::new();
    if let Some(headers) = headers {
        for (name, value) in headers {
            if let (Ok(header_name), Ok(header_value)) = (
                HeaderName::from_bytes(name.as_bytes()),
                HeaderValue::from_str(value),
            ) {
                map.insert(header_name, header_value);
            }
        }
    }
    map
}

fn value_is_json_error(value: &Value) -> bool {
    value.get("error").is_some_and(|v| !v.is_null())
        || value
            .pointer("/response/error")
            .is_some_and(|v| !v.is_null())
        || value.get("type").and_then(Value::as_str) == Some("error")
}

fn raw_json_error_payload(bytes: &[u8]) -> Option<String> {
    let trimmed = std::str::from_utf8(bytes).ok()?.trim();
    if !trimmed.starts_with('{') && !trimmed.starts_with('[') {
        return None;
    }
    let value = serde_json::from_str::<Value>(trimmed).ok()?;
    let is_error = if let Some(items) = value.as_array() {
        items.iter().any(value_is_json_error)
    } else {
        value_is_json_error(&value)
    };
    is_error.then(|| trimmed.to_owned())
}

fn upstream_protocol(protocol: WireProtocol) -> UpstreamProtocol {
    match protocol {
        WireProtocol::AnthropicMessages => UpstreamProtocol::Messages,
        WireProtocol::OpenAiChatCompletions => UpstreamProtocol::Chat,
        WireProtocol::OpenAiResponses => UpstreamProtocol::Responses,
        WireProtocol::GeminiCcpa => UpstreamProtocol::Antigravity,
    }
}

fn protocol_provider_label(protocol: Option<WireProtocol>) -> &'static str {
    match protocol {
        Some(WireProtocol::OpenAiResponses) => "OpenAI Responses",
        Some(WireProtocol::AnthropicMessages) => "Anthropic Messages",
        Some(WireProtocol::OpenAiChatCompletions) => "Chat Completions",
        Some(WireProtocol::GeminiCcpa) => "Antigravity",
        None => "Upstream",
    }
}

fn observation_protocol(protocol: Option<WireProtocol>) -> &'static str {
    match protocol {
        Some(WireProtocol::OpenAiResponses) => "responses",
        Some(WireProtocol::AnthropicMessages) => "messages",
        Some(WireProtocol::OpenAiChatCompletions) => "chat",
        Some(WireProtocol::GeminiCcpa) => "antigravity",
        None => "other",
    }
}
