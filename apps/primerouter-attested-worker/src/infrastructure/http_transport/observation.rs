//! Synchronous original HTTP observation, before signal reporting can suspend.
//! This is the former completion stream parser using the same attempt recorder.
use crate::domain::compatibility::PinnedFingerprintBundle;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::{
    AttestedWorkerApiStatus, AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{
    ErrorClassifier, HttpFailureContext, ObservationProtocol, StreamEventFailureContext,
    UpstreamProtocol, now_unix_millis_best_effort,
};
use crate::domain::outbound_observation::OutboundObservation;
use crate::domain::upstream_facts::UpstreamFactsRecorder;
use crate::domain::usage_receipt::{UsageFormat, outcome_from_attested_worker_error};
use crate::infrastructure::provider::error_identity::{
    EventObservation, ObservationSource, observe_event, observe_frame,
};
use primerouter_trust::{
    PartnerCredentialAuthMode, UsageReceiptOutcome, UsageReceiptOutcomeStatus,
};
use reqwest::header::HeaderMap;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use zeroize::Zeroize;

#[derive(Clone)]
pub(crate) struct RawHttpResponseObservation {
    pinned: PinnedFingerprintBundle,
    source: OutboundObservation,
    protocol: ObservationProtocol,
    auth_mode: PartnerCredentialAuthMode,
    channel_id: String,
    provider_code: String,
    channel_code: String,
    model: Option<String>,
    operation: Option<AttestedWorkerProviderEndpoint>,
    secret_to_redact: Option<String>,
    audio_input_characters: Option<u64>,
}

impl fmt::Debug for RawHttpResponseObservation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawHttpResponseObservation")
            .field("protocol", &self.protocol)
            .field("auth_mode", &self.auth_mode)
            .field("channel_id", &self.channel_id)
            .field("provider_code", &self.provider_code)
            .field("channel_code", &self.channel_code)
            .field("model", &self.model)
            .field("operation", &self.operation)
            .field(
                "secret_to_redact",
                &self.secret_to_redact.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

impl Drop for RawHttpResponseObservation {
    fn drop(&mut self) {
        if let Some(secret) = &mut self.secret_to_redact {
            secret.zeroize();
        }
    }
}

impl ObservationSource for RawHttpResponseObservation {
    fn observation_configuration(&self) -> AttestedWorkerResult<PinnedFingerprintBundle> {
        Ok(self.pinned.clone())
    }
    fn response_protocol(&self) -> ObservationProtocol {
        self.protocol
    }
    fn upstream_facts(&self) -> Option<&OutboundObservation> {
        Some(&self.source)
    }
}

impl RawHttpResponseObservation {
    pub(super) fn new(
        request: &CompletionRequest,
        credential: &StoredPartnerCredential,
    ) -> AttestedWorkerResult<Self> {
        Ok(Self {
            pinned: request.pinned_configuration()?,
            source: request.observed_upstream.clone(),
            protocol: request.response_protocol(),
            auth_mode: credential.auth_mode,
            channel_id: credential.channel_id.clone(),
            provider_code: credential.llm_provider_code.clone(),
            channel_code: credential.channel_code.clone(),
            model: Some(request.model().clone()),
            operation: request.upstream_operation(),
            secret_to_redact: (!credential.access_token.is_empty())
                .then(|| credential.access_token.clone()),
            audio_input_characters: extract_tts_input_characters(request),
        })
    }

    pub(super) fn begin_upstream_call(&self) {
        self.source.recorder().begin_upstream_call();
    }

    pub(super) fn call_failure(&self, error: &AttestedWorkerError) {
        let decision = ErrorClassifier::classify_worker_error(error);
        self.source.recorder().record_upstream(|raw| {
            raw.observe_outcome(outcome_from_attested_worker_error(error, false));
            raw.observe_terminal_failure(decision);
        });
    }

    pub(super) fn stream(
        &self,
        content_type: &str,
        status: u16,
        headers: HeaderMap,
    ) -> AttestedWorkerResult<RawHttpStreamObserver> {
        let lower_ct = content_type.to_ascii_lowercase();
        let media = lower_ct.split(';').next().unwrap_or("").trim();
        let content_is_sse = lower_ct.contains("text/event-stream");
        let content_is_json = lower_ct.contains("application/json");
        let content_is_opaque = !content_is_sse
            && !content_is_json
            && (media.starts_with("audio/")
                || media.starts_with("video/")
                || media.starts_with("image/")
                || matches!(
                    media,
                    "application/octet-stream"
                        | "text/plain"
                        | "text/vtt"
                        | "application/x-subrip"
                        | "text/srt"
                )
                || (self.protocol == ObservationProtocol::OpenAiFiles && status < 400));
        let observer = RawHttpStreamObserver {
            pinned: self.pinned.clone(),
            recorder: self.source.recorder().clone(),
            protocol: self.protocol,
            auth_mode: self.auth_mode,
            channel_id: self.channel_id.clone(),
            provider_code: self.provider_code.clone(),
            channel_code: self.channel_code.clone(),
            model: self.model.clone(),
            operation: self.operation,
            secret_to_redact: self.secret_to_redact.clone(),
            audio_input_characters: self.audio_input_characters,
            headers,
            content_is_sse,
            content_is_json,
            content_is_opaque,
            inspection_buffer: Vec::new(),
            choice_finishes: BTreeMap::new(),
            tool_blocks: BTreeMap::new(),
            antigravity_observed_output: false,
            observation_error: None,
            http_status: status,
            buffered: false,
            json_observed: false,
        };
        observer.recorder.record_upstream(|facts| {
            facts.http_status = Some(status);
        });
        if status >= 400 {
            // The status is a real header fact even if a body/report is interrupted.
            observer.record_http_error(b"");
        }
        Ok(observer)
    }
}

pub(crate) struct RawHttpStreamObserver {
    pinned: PinnedFingerprintBundle,
    recorder: UpstreamFactsRecorder,
    protocol: ObservationProtocol,
    auth_mode: PartnerCredentialAuthMode,
    channel_id: String,
    provider_code: String,
    channel_code: String,
    model: Option<String>,
    operation: Option<AttestedWorkerProviderEndpoint>,
    secret_to_redact: Option<String>,
    audio_input_characters: Option<u64>,
    headers: HeaderMap,
    content_is_sse: bool,
    content_is_json: bool,
    content_is_opaque: bool,
    inspection_buffer: Vec<u8>,
    choice_finishes: BTreeMap<u64, bool>,
    tool_blocks: BTreeMap<u64, String>,
    antigravity_observed_output: bool,
    observation_error: Option<AttestedWorkerError>,
    http_status: u16,
    buffered: bool,
    json_observed: bool,
}

impl Drop for RawHttpStreamObserver {
    fn drop(&mut self) {
        if let Some(secret) = &mut self.secret_to_redact {
            secret.zeroize();
        }
    }
}

impl RawHttpStreamObserver {
    fn record_http_error(&self, raw: &[u8]) {
        let body = String::from_utf8_lossy(raw);
        let ctx = HttpFailureContext {
            status: self.http_status,
            body: &body,
            headers: &self.headers,
            auth_mode: self.auth_mode,
            channel_id: &self.channel_id,
            provider_code: &self.provider_code,
            channel_code: &self.channel_code,
            model: self.model.as_deref(),
            operation: self.operation,
            cpa_error_kind: None,
            extra_headers: None,
            extra_quota_snapshot: None,
            extra_retry_after_ms: None,
            secret_to_redact: self.secret_to_redact.as_deref(),
            raw_observed_at_transport: true,
            now_millis: now_unix_millis_best_effort(),
            pinned: Some(&self.pinned),
        };
        let classified = ErrorClassifier::classify_http_failure(&ctx);
        let outcome = UsageReceiptOutcome {
            status: UsageReceiptOutcomeStatus::Failed,
            error_code: Some(classified.decision.canonical_error_code.clone()),
            biz_code: Some(classified.decision.canonical_biz_code),
            http_code: Some(classified.decision.canonical_http_code),
            message: Some(classified.decision.safe_message.clone()),
            diagnostic: None,
            upstream_error_code: classified.upstream_error_code.clone(),
            upstream_status_code: Some(self.http_status),
            error_event_emitted: false,
            terminal_event: Some(
                crate::domain::usage_receipt::ReceiptTerminalEvent::HttpError
                    .as_str()
                    .into(),
            ),
        };
        self.recorder.record_classified_upstream_failure(
            outcome,
            classified.decision,
            classified.quota_windows,
        );
    }

    pub(crate) fn for_request(
        request: &CompletionRequest,
        credential: &StoredPartnerCredential,
        protocol: ObservationProtocol,
        content_type: &str,
        headers: HeaderMap,
    ) -> AttestedWorkerResult<Self> {
        let mut scope = RawHttpResponseObservation::new(request, credential)?;
        scope.protocol = protocol;
        scope.stream(content_type, 200, headers)
    }

    pub(super) fn buffered(&mut self) {
        self.buffered = true;
    }

    pub(crate) fn push(&mut self, bytes: &[u8]) -> AttestedWorkerResult<()> {
        self.observe(bytes);
        if let Some(error) = self.observation_error.take() {
            self.recorder.record_delivery_failure(&error, false, None);
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn failure(&self, error: &AttestedWorkerError) {
        let decision = ErrorClassifier::classify_worker_error(error);
        self.recorder.record_upstream(|facts| {
            facts.observe_terminal_failure(decision);
            if facts.outcome.is_none() {
                facts.observe_outcome(outcome_from_attested_worker_error(error, false));
            }
        });
    }

    pub(crate) fn finish(&mut self) -> AttestedWorkerResult<()> {
        if !self.content_is_sse {
            if !self.json_observed && !self.inspection_buffer.is_empty() {
                let raw_body = std::mem::take(&mut self.inspection_buffer);
                if let Ok(value) = serde_json::from_slice::<Value>(&raw_body) {
                    self.content_is_json = true;
                    self.inspect_value(&value, &raw_body);
                    self.json_observed = true;
                } else {
                    if self.http_status >= 400 {
                        self.record_http_error(&raw_body);
                    }
                    self.inspect_event(&raw_body);
                }
            }
        } else if !self.inspection_buffer.is_empty() {
            // A real usage trailer may follow the terminal event,
            // including a final frame without a blank delimiter.
            let remaining = std::mem::take(&mut self.inspection_buffer);
            self.inspect_event(&remaining);
        }
        if let Some(error) = self.observation_error.take() {
            self.recorder.record_delivery_failure(&error, false, None);
            return Err(error);
        }
        if self
            .recorder
            .handle()
            .snapshot()
            .upstream_outcome()
            .is_none()
            && self.protocol == ObservationProtocol::Chat
            && !self.choice_finishes.is_empty()
            && self.choice_finishes.values().all(|finished| *finished)
        {
            // At EOF all observed choices have a real finish_reason.
            // Some native Completions providers omit the [DONE] frame.
            self.recorder.record_upstream_outcome(UsageReceiptOutcome::completed(
                crate::domain::usage_receipt::ReceiptTerminalEvent::FinishReason.as_str(),
            ));
        } else if self
            .recorder
            .handle()
            .snapshot()
            .upstream_outcome()
            .is_none()
            && matches!(
                self.protocol,
                ObservationProtocol::Antigravity | ObservationProtocol::Google
            )
            && self.antigravity_observed_output
        {
            // Antigravity/Gemini tool-call SSE streams can reach clean EOF without
            // emitting a final finishReason once valid content/tool calls/usage arrived.
            self.recorder.record_upstream_outcome(UsageReceiptOutcome::completed(
                crate::domain::usage_receipt::ReceiptTerminalEvent::StreamEof.as_str(),
            ));
        }

        if self.protocol == ObservationProtocol::OpenAiAudio
            && self.http_status < 400
            && let Some(chars) = self.audio_input_characters
        {
            self.recorder.record_upstream(|facts| {
                let current = facts.usage.get_or_insert_with(|| serde_json::json!({}));
                if let Some(map) = current.as_object_mut() {
                    map.entry("input_characters").or_insert_with(|| serde_json::json!(chars));
                }
                facts.format = Some(UsageFormat::OpenAiAudio.as_str().into());
            });
        }

        if self
            .recorder
            .handle()
            .snapshot()
            .upstream_outcome()
            .is_none()
        {
            let outcome = if self.content_is_sse {
                incomplete_outcome()
            } else {
                UsageReceiptOutcome::completed(
                    crate::domain::usage_receipt::ReceiptTerminalEvent::HttpBody.as_str(),
                )
            };
            self.recorder.record_upstream_outcome(outcome);
        }
        Ok(())
    }
}

fn incomplete_outcome() -> UsageReceiptOutcome {
    let status =
        AttestedWorkerApiStatus::Runtime(AttestedWorkerRuntimeStatus::UpstreamStreamIncomplete);
    UsageReceiptOutcome {
        status: UsageReceiptOutcomeStatus::Incomplete,
        error_code: Some(status.error_code().into()),
        biz_code: Some(status.biz_code()),
        http_code: Some(status.http_code()),
        message: Some(status.message().into()),
        diagnostic: None,
        upstream_error_code: None,
        upstream_status_code: None,
        error_event_emitted: false,
        terminal_event: Some(
            crate::domain::usage_receipt::ReceiptTerminalEvent::UnexpectedEof
                .as_str()
                .into(),
        ),
    }
}

impl RawHttpStreamObserver {
    fn observe(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let chunk_len = bytes.len() as u64;
        self.recorder.record_upstream(|facts| {
            facts.response_wire_bytes = facts.response_wire_bytes.saturating_add(chunk_len);
        });
        if self.json_observed || self.content_is_opaque {
            return;
        }
        let prev_len = self.inspection_buffer.len();
        self.inspection_buffer.extend_from_slice(bytes);

        if !self.content_is_json && !self.content_is_sse {
            let search_start = prev_len.saturating_sub(4);
            self.content_is_sse = self.inspection_buffer[search_start..]
                .windows(5)
                .any(|part| part == b"data:");
        }
        if self.content_is_sse {
            while let Some((event, consumed)) = next_sse_event(&self.inspection_buffer) {
                self.inspect_event(&event);
                self.inspection_buffer.drain(..consumed);
            }
        }
    }

    fn inspect_event(&mut self, event: &[u8]) {
        let Some(data) = sse_data(event) else {
            return;
        };
        if data.trim() == "[DONE]" {
            self.recorder.record_upstream(|facts| {
                facts.stream_event_count = facts.stream_event_count.saturating_add(1);
            });
            match observe_frame(&self.pinned, self.protocol, &data) {
                Ok(observed) => self.inspect_observation(observed, event),
                Err(error) => self.observation_error = Some(error),
            }
            return;
        }
        match serde_json::from_str::<Value>(&data) {
            Ok(value) => {
                self.record_neutral_frame_summary(&value, true);
                match observe_event(&self.pinned, self.protocol, &value) {
                    Ok(observed) => self.inspect_observation(observed, event),
                    Err(error) => self.observation_error = Some(error),
                }
            }
            Err(_) => {
                self.recorder.record_upstream(|facts| {
                    facts.stream_event_count = facts.stream_event_count.saturating_add(1);
                });
                self.inspect_observation(EventObservation::default(), event);
            }
        }
    }

    fn inspect_value(&mut self, value: &Value, raw: &[u8]) {
        self.record_neutral_frame_summary(value, false);
        let observation = match observe_event(&self.pinned, self.protocol, value) {
            Ok(observed) => observed,
            Err(error) => {
                self.observation_error = Some(error);
                return;
            }
        };
        self.inspect_observation(observation, raw);
        if self.http_status >= 400 {
            self.record_http_error(raw);
        }
    }

    fn record_neutral_frame_summary(&mut self, value: &Value, is_sse: bool) {
        record_neutral_frame_summary(
            &self.recorder,
            value,
            is_sse,
            None,
            Some(&mut self.tool_blocks),
            Some(&self.pinned),
            &self.provider_code,
            &self.channel_code,
        );
    }

    fn inspect_observation(&mut self, mut observation: EventObservation, raw: &[u8]) {
        if self.http_status >= 400 {
            if let Some(terminal) = &mut observation.terminal {
                terminal.upstream_status = Some(self.http_status);
            }
            if let Some(error) = &mut observation.error {
                error.status = Some(self.http_status);
            }
        }

        let classified_event = if observation.error.is_some() || observation.is_failure_event() {
            let raw_str = String::from_utf8_lossy(raw);
            let payload = sse_data(raw).unwrap_or_else(|| raw_str.into_owned());
            let http_status_hint = (self.http_status >= 400)
                .then_some(self.http_status)
                .or_else(|| observation.error.as_ref().and_then(|e| e.status));
            let ctx = StreamEventFailureContext {
                protocol: UpstreamProtocol::from_observation(self.protocol),
                raw_frame: &payload,
                canonical: None,
                response_headers: Some(&self.headers),
                auth_mode: self.auth_mode,
                channel_id: &self.channel_id,
                provider_code: &self.provider_code,
                channel_code: &self.channel_code,
                model: self.model.as_deref(),
                http_status_hint,
                secret_to_redact: self.secret_to_redact.as_deref(),
                now_millis: now_unix_millis_best_effort(),
                pinned: Some(&self.pinned),
            };
            Some(ErrorClassifier::classify_stream_event_failure(&ctx))
        } else {
            None
        };

        self.recorder.record_upstream(|facts| {
            crate::infrastructure::provider::error_identity::accumulate_event(
                facts,
                self.protocol,
                &observation,
            );
            if self.buffered && facts.usage.is_some() {
                facts.format = Some(self.protocol.usage_format().as_str().into());
            }
            if self.protocol == ObservationProtocol::OpenAiAudio
                && self.http_status < 400
                && let Some(chars) = self.audio_input_characters
                && observation
                    .terminal
                    .as_ref()
                    .is_some_and(|t| t.status == UsageReceiptOutcomeStatus::Completed)
            {
                let current = facts.usage.get_or_insert_with(|| serde_json::json!({}));
                if let Some(map) = current.as_object_mut() {
                    map.insert("input_characters".into(), serde_json::json!(chars));
                }
                facts.format = Some(UsageFormat::OpenAiAudio.as_str().into());
            }
            if let Some(classified) = classified_event {
                let terminal_event = observation
                    .terminal
                    .as_ref()
                    .map(|t| t.event.clone())
                    .unwrap_or_else(|| {
                        crate::domain::usage_receipt::ReceiptTerminalEvent::Error
                            .as_str()
                            .to_string()
                    });
                let outcome = UsageReceiptOutcome {
                    status: UsageReceiptOutcomeStatus::Failed,
                    error_code: Some(classified.decision.canonical_error_code.clone()),
                    biz_code: Some(classified.decision.canonical_biz_code),
                    http_code: Some(classified.decision.canonical_http_code),
                    message: Some(classified.decision.safe_message.clone()),
                    diagnostic: None,
                    upstream_error_code: classified.upstream_error_code.clone(),
                    upstream_status_code: classified.upstream_status_code,
                    error_event_emitted: false,
                    terminal_event: Some(terminal_event),
                };
                facts.observe_outcome(outcome);
                facts.observe_terminal_failure(classified.decision);
                facts.observe_quota_windows(classified.quota_windows);
            }
        });
        for (index, finished) in &observation.choices {
            *self.choice_finishes.entry(*index).or_default() |= finished;
        }
        if matches!(
            self.protocol,
            ObservationProtocol::Antigravity | ObservationProtocol::Google
        ) && !observation.is_failure_event()
            && observation.error.is_none()
            && (observation.semantic || observation.usage.is_some())
        {
            self.antigravity_observed_output = true;
        }
    }
}

fn extract_tts_input_characters(request: &CompletionRequest) -> Option<u64> {
    if request.inbound_operation() != AttestedWorkerProviderEndpoint::OpenAiAudioSpeech {
        return None;
    }
    let raw = request.wire.body_json.as_ref()?;
    let json = primerouter_public_api::RequestJson::parse_source(raw).ok()?;
    let input = json.get("input")?.as_str()?;
    Some(input.chars().count() as u64)
}

fn is_responses_builtin_tool_type(item_type: Option<&str>) -> bool {
    matches!(
        item_type,
        Some(
            "local_shell_call"
                | "shell_call"
                | "computer_call"
                | "web_search_call"
                | "image_generation_call"
                | "video_metadata_call"
                | "video_read_call"
        )
    )
}

fn is_responses_tool_type(item_type: Option<&str>) -> bool {
    matches!(
        item_type,
        Some("function_call" | "custom_tool_call" | "mcp_call")
    ) || is_responses_builtin_tool_type(item_type)
}

fn responses_tool_name<'a>(
    obj: &'a serde_json::Map<String, Value>,
    item_type: Option<&'a str>,
) -> Option<&'a str> {
    obj.get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            is_responses_builtin_tool_type(item_type)
                .then_some(item_type)
                .flatten()
        })
}

fn json_value_utf16_len(value: &Value) -> u64 {
    match value {
        Value::String(s) => s.encode_utf16().count() as u64,
        Value::Null => 0,
        other => serde_json::to_string(other)
            .map(|s| s.encode_utf16().count() as u64)
            .unwrap_or(0),
    }
}

/// Single unified frame-level extractor for neutral response shape and emitted tool calls.
/// Shared by HTTP SSE/JSON (`ResponseObserver`), `responses_ws`, and `realtime` WebSocket paths
/// so no transport can silently drop tool calls, reasoning/text counts, stop reasons, or framing metrics.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record_neutral_frame_summary(
    recorder: &UpstreamFactsRecorder,
    value: &Value,
    is_sse: bool,
    wire_bytes: Option<u64>,
    mut tool_blocks: Option<&mut BTreeMap<u64, String>>,
    pinned: Option<&PinnedFingerprintBundle>,
    provider_code: &str,
    channel_code: &str,
) {
    let index = value.get("index").and_then(Value::as_u64);
    if let (Some(blocks), Some(i), Some(name)) = (
        tool_blocks.as_deref_mut(),
        index,
        value.pointer("/content_block/name").and_then(Value::as_str),
    ) {
        blocks.insert(i, name.to_string());
    }
    let tool = tool_blocks
        .as_deref()
        .and_then(|blocks| index.and_then(|i| blocks.get(&i).cloned()));
    let arguments = value.pointer("/delta/partial_json").and_then(Value::as_str);
    let mut tool_arg_chars: Vec<(String, u64)> = Vec::new();
    let mut reasoning_chars = value
        .pointer("/delta/thinking")
        .and_then(Value::as_str)
        .map_or(0_u64, |t| t.encode_utf16().count() as u64);
    let mut text_chars = 0_u64;
    if is_sse {
        if let (Some(name), Some(args)) = (tool.as_ref(), arguments) {
            tool_arg_chars.push((name.clone(), args.encode_utf16().count() as u64));
        }
        // Anthropic Messages SSE: incremental text delta and optional non-empty initial block.
        if let Some(t) = value.pointer("/delta/text").and_then(Value::as_str) {
            text_chars = text_chars.saturating_add(t.encode_utf16().count() as u64);
        }
        if let Some(block) = value.get("content_block").and_then(Value::as_object) {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(t) = block
                        .get("text")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        text_chars = text_chars.saturating_add(t.encode_utf16().count() as u64);
                    }
                }
                Some("thinking") => {
                    if let Some(t) = block
                        .get("thinking")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        reasoning_chars =
                            reasoning_chars.saturating_add(t.encode_utf16().count() as u64);
                    }
                }
                _ => {}
            }
        }
        // OpenAI Responses SSE / WebSocket: count only incremental text and reasoning deltas so
        // summary events (`response.completed`, `*.done`) are never double-counted. Tool argument
        // lengths are counted once on `response.output_item.done`.
        match value.get("type").and_then(Value::as_str) {
            Some("response.output_text.delta") => {
                if let Some(t) = value.get("delta").and_then(Value::as_str) {
                    text_chars = text_chars.saturating_add(t.encode_utf16().count() as u64);
                }
            }
            Some("response.reasoning_summary_text.delta" | "response.reasoning_text.delta") => {
                if let Some(t) = value.get("delta").and_then(Value::as_str) {
                    reasoning_chars =
                        reasoning_chars.saturating_add(t.encode_utf16().count() as u64);
                }
            }
            Some("response.output_item.done") => {
                if let Some(item) = value.get("item").and_then(Value::as_object) {
                    let item_type = item.get("type").and_then(Value::as_str);
                    if is_responses_tool_type(item_type)
                        && let Some(name) = responses_tool_name(item, item_type)
                        && let Some(arg_val) = item
                            .get("arguments")
                            .or_else(|| item.get("input"))
                            .or_else(|| item.get("action"))
                            .filter(|v| !v.is_null())
                    {
                        tool_arg_chars.push((name.to_string(), json_value_utf16_len(arg_val)));
                    }
                }
            }
            _ => {}
        }
        // OpenAI Chat Completions SSE: delta content.
        if let Some(t) = value
            .pointer("/choices/0/delta/content")
            .and_then(Value::as_str)
        {
            text_chars = text_chars.saturating_add(t.encode_utf16().count() as u64);
        }
    } else {
        // Buffered Anthropic Messages: `/content[*]` text, thinking, and tool_use input blocks.
        if let Some(items) = value.pointer("/content").and_then(Value::as_array) {
            for item in items {
                let Some(obj) = item.as_object() else {
                    continue;
                };
                match obj.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = obj.get("text").and_then(Value::as_str) {
                            text_chars = text_chars.saturating_add(t.encode_utf16().count() as u64);
                        }
                    }
                    Some("thinking") => {
                        if let Some(t) = obj.get("thinking").and_then(Value::as_str) {
                            reasoning_chars =
                                reasoning_chars.saturating_add(t.encode_utf16().count() as u64);
                        }
                    }
                    Some("tool_use") => {
                        if let Some(name) = obj
                            .get("name")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            && let Some(input) = obj.get("input").filter(|v| !v.is_null())
                        {
                            tool_arg_chars.push((name.to_string(), json_value_utf16_len(input)));
                        }
                    }
                    _ => {}
                }
            }
        }
        // Buffered OpenAI Responses: `/output[*]/content[*]/text` (excluding reasoning parts)
        // and tool item argument/input lengths.
        if let Some(items) = value
            .pointer("/output")
            .or_else(|| value.pointer("/response/output"))
            .and_then(Value::as_array)
        {
            for item in items {
                if let Some(obj) = item.as_object() {
                    let item_type = obj.get("type").and_then(Value::as_str);
                    if is_responses_tool_type(item_type)
                        && let Some(name) = responses_tool_name(obj, item_type)
                        && let Some(arg_val) = obj
                            .get("arguments")
                            .or_else(|| obj.get("input"))
                            .or_else(|| obj.get("action"))
                            .filter(|v| !v.is_null())
                    {
                        tool_arg_chars.push((name.to_string(), json_value_utf16_len(arg_val)));
                    }
                }
                if let Some(contents) = item.get("content").and_then(Value::as_array) {
                    for part in contents {
                        if matches!(
                            part.get("type").and_then(Value::as_str),
                            None | Some("output_text" | "text")
                        ) && let Some(t) = part.get("text").and_then(Value::as_str)
                        {
                            text_chars = text_chars.saturating_add(t.encode_utf16().count() as u64);
                        }
                    }
                }
            }
        }
        // Buffered OpenAI Chat Completions: `/choices/0/message/content`.
        if let Some(t) = value
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
        {
            text_chars = text_chars.saturating_add(t.encode_utf16().count() as u64);
        }
    }
    let mut stop_reason: Option<String> = None;
    let mut tool_calls: Vec<primerouter_compat_contract::session_step::AuxToolCallRef> = Vec::new();
    for ptr in [
        "/delta/stop_reason",
        "/stop_reason",
        "/response/status",
        "/status",
        "/choices/0/finish_reason",
        "/response/candidates/0/finishReason",
        "/candidates/0/finishReason",
    ] {
        if let Some(reason) = value
            .pointer(ptr)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            stop_reason = Some(reason.to_string());
            break;
        }
    }
    let summarize_provider =
        primerouter_compat_contract::protocol::ProviderId::parse(provider_code);
    let summarize_channel =
        primerouter_compat_contract::protocol::ChannelKind::parse(channel_code);
    let mut push_call =
        |id: Option<&str>, name: Option<&str>, namespace: Option<&str>, custom_input: Option<&str>| {
            if let (Some(id), Some(name)) = (id, name)
                && !id.is_empty()
                && !name.is_empty()
            {
                let invoked_tools = match (pinned, summarize_provider, summarize_channel, custom_input)
                {
                    (Some(pinned), Some(provider), Some(channel), Some(payload))
                        if !payload.trim().is_empty() =>
                    {
                        crate::infrastructure::compat_session::summarize_tool_call_via_module(
                            pinned, provider, channel, name, payload,
                        )
                    }
                    _ => Vec::new(),
                };
                tool_calls.push(primerouter_compat_contract::session_step::AuxToolCallRef {
                    call_id: id.to_string(),
                    tool_name: name.to_string(),
                    tool_namespace: namespace.filter(|s| !s.is_empty()).map(str::to_owned),
                    invoked_tools,
                });
            }
        };
    if let Some(block) = value.get("content_block").and_then(Value::as_object)
        && block.get("type").and_then(Value::as_str) == Some("tool_use")
    {
        push_call(
            block.get("id").and_then(Value::as_str),
            block.get("name").and_then(Value::as_str),
            None,
            None,
        );
    }
    if let Some(item) = value.get("item").and_then(Value::as_object) {
        let item_type = item.get("type").and_then(Value::as_str);
        if is_responses_tool_type(item_type) {
            push_call(
                item.get("call_id")
                    .or_else(|| item.get("id"))
                    .and_then(Value::as_str),
                responses_tool_name(item, item_type),
                item.get("namespace").and_then(Value::as_str),
                (item_type == Some("custom_tool_call"))
                    .then(|| item.get("input").and_then(Value::as_str))
                    .flatten(),
            );
        }
    }
    for arr_ptr in ["/content", "/output", "/response/output"] {
        if let Some(items) = value.pointer(arr_ptr).and_then(Value::as_array) {
            for item in items {
                let Some(obj) = item.as_object() else {
                    continue;
                };
                let item_type = obj.get("type").and_then(Value::as_str);
                if item_type == Some("tool_use") || is_responses_tool_type(item_type) {
                    push_call(
                        obj.get("call_id")
                            .or_else(|| obj.get("id"))
                            .and_then(Value::as_str),
                        responses_tool_name(obj, item_type),
                        obj.get("namespace").and_then(Value::as_str),
                        (item_type == Some("custom_tool_call"))
                            .then(|| obj.get("input").and_then(Value::as_str))
                            .flatten(),
                    );
                }
            }
        }
    }
    if let Some(cands) = value
        .pointer("/response/candidates")
        .or_else(|| value.pointer("/candidates"))
        .and_then(Value::as_array)
    {
        for cand in cands {
            if let Some(parts) = cand.pointer("/content/parts").and_then(Value::as_array) {
                for part in parts {
                    if let Some(fc) = part.get("functionCall").and_then(Value::as_object) {
                        let name = fc.get("name").and_then(Value::as_str);
                        let id = fc
                            .get("id")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .or(name);
                        push_call(id, name, None, None);
                    }
                    if let Some(t) = part.get("text").and_then(Value::as_str) {
                        let chars = t.encode_utf16().count() as u64;
                        if part.get("thought").and_then(Value::as_bool) == Some(true) {
                            reasoning_chars = reasoning_chars.saturating_add(chars);
                        } else {
                            text_chars = text_chars.saturating_add(chars);
                        }
                    }
                }
            }
        }
    }
    recorder.record_upstream(|facts| {
        if reasoning_chars > 0 {
            facts.response_shape.reasoning_chars = facts
                .response_shape
                .reasoning_chars
                .saturating_add(reasoning_chars);
        }
        if text_chars > 0 {
            facts.response_shape.text_chars = facts
                .response_shape
                .text_chars
                .saturating_add(text_chars);
        }
        for (name, chars) in tool_arg_chars {
            *facts
                .response_shape
                .tool_argument_chars
                .entry(name)
                .or_default() += chars;
        }
        if is_sse {
            facts.stream_event_count = facts.stream_event_count.saturating_add(1);
        }
        if let Some(bytes) = wire_bytes {
            facts.response_wire_bytes = facts.response_wire_bytes.saturating_add(bytes);
        }
        if let Some(reason) = stop_reason {
            facts.stop_reason = Some(reason);
        }
        for call in tool_calls {
            if let Some(existing) = facts
                .emitted_tool_calls
                .iter_mut()
                .find(|existing| existing.call_id == call.call_id)
            {
                if existing.tool_namespace.is_none() {
                    existing.tool_namespace = call.tool_namespace;
                }
                if existing.invoked_tools.is_empty() && !call.invoked_tools.is_empty() {
                    existing.invoked_tools = call.invoked_tools;
                }
            } else {
                facts.emitted_tool_calls.push(call);
            }
        }
    });
}

pub(crate) fn next_sse_event(buffer: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut line_start = 0;
    let mut cursor = 0;
    while cursor < buffer.len() {
        let byte = buffer[cursor];
        if byte != b'\r' && byte != b'\n' {
            cursor += 1;
            continue;
        }
        if byte == b'\r' && cursor + 1 == buffer.len() {
            return None; // the next network read may complete CRLF
        }
        let end = cursor
            + if byte == b'\r' && buffer.get(cursor + 1) == Some(&b'\n') {
                2
            } else {
                1
            };
        if cursor == line_start {
            return Some((buffer[..cursor].to_vec(), end));
        }
        cursor = end;
        line_start = end;
    }
    None
}

pub(crate) fn sse_data(event: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(event);
    let data = text
        .split(['\r', '\n'])
        .filter_map(|line| {
            if line == "data" {
                return Some("");
            }
            line.strip_prefix("data:")
                .map(|value| value.strip_prefix(' ').unwrap_or(value))
        })
        .collect::<Vec<_>>()
        .join("\n");
    (!data.is_empty()).then_some(data)
}
