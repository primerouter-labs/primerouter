use super::ingress::{
    HandshakeContext, UpstreamWsEvent, parse_upstream_event, parse_upstream_event_value,
};
use crate::application::provider_api::{
    ClientProviderApiService, CompletionSseEvent, ProviderApiRequest,
    execute_responses_bridge_endpoint, next_completion_sse_event, sse_data_payloads,
};
use crate::application::provider_error::message_with_request_id;
use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::provider_api::{RelayCompletionResult, RelayRequestType};
use crate::domain::provider_error::ProviderError;
use crate::domain::realtime::{ClassifiedUpstreamError, UpstreamErrorKind};
use crate::ports::response_store::ResponseHistoryReader;
use primerouter_agent_context::rules::AgentRuleDocument;
use primerouter_core::responses_websocket::{ResponsesServerEventKind, ResponsesTerminalEvent};
use serde_json::{Map, Number, Value, json};
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) struct HttpBridgeRequestContext<'a> {
    pub(crate) handshake: &'a HandshakeContext,
    pub(crate) cache_session_key: Option<&'a str>,
    pub(crate) turn_state: Option<&'a str>,
    pub(crate) agent_rules: Arc<AgentRuleDocument>,
}

pub(crate) enum BridgeStreamItem<'a> {
    Event(&'a UpstreamWsEvent),
    UntypedText(&'a str),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum BridgeTerminal {
    Explicit(ResponsesTerminalEvent),
    SseDone,
}

pub(crate) enum HttpBridgeTurnOutcome {
    /// Bridge stream finished with a terminal Responses event or clean `[DONE]`
    /// after at least one typed event. Every emitted event was already streamed
    /// to downstream and observed by the caller during execution.
    Finished {
        bridge_request_id: String,
        terminal: BridgeTerminal,
        turn_state: Option<String>,
    },
    /// Upstream emitted an `"error"` event (via SSE, JSON error body, or
    /// synthesized from a bridge execution error). It has NOT been written to
    /// downstream yet; caller writes it and closes the connection.
    UpstreamError {
        bridge_request_id: String,
        event: UpstreamWsEvent,
        failure: Option<UserClientError>,
    },
    /// A terminal event had already been streamed to downstream before the
    /// bridge execution returned an error (e.g. post-terminal receipt error).
    TerminalFollowedByError {
        bridge_request_id: String,
        terminal: ResponsesTerminalEvent,
        failure: UserClientError,
    },
}

/// Single-parse SSE collector for the HTTP bridge transport.
///
/// Parses each SSE `data:` JSON event at most once via `parse_upstream_event`
/// while streaming chunks live to downstream and `TurnLedger::observe_event`.
/// Defers `"error"` events so pre-output semantic recovery can retry
/// transparently before anything reaches the client.
#[derive(Default)]
pub(crate) struct BridgeSseCollector {
    pending: Vec<u8>,
    observed_bytes: usize,
    written_count: usize,
    typed_events: usize,
    saw_done: bool,
    terminal: Option<ResponsesTerminalEvent>,
    early_events: Vec<UpstreamWsEvent>,
    deferred_error: Option<UpstreamWsEvent>,
}

impl BridgeSseCollector {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn observed_bytes(&self) -> usize {
        self.observed_bytes
    }

    pub(crate) fn wrote_downstream(&self) -> bool {
        self.written_count > 0
    }

    pub(crate) fn saw_terminal(&self) -> Option<ResponsesTerminalEvent> {
        self.terminal
    }

    pub(crate) fn has_any_event(&self) -> bool {
        self.written_count > 0 || !self.early_events.is_empty() || self.deferred_error.is_some()
    }

    pub(crate) fn bridge_terminal(&self) -> Option<BridgeTerminal> {
        if let Some(terminal) = self.terminal {
            Some(BridgeTerminal::Explicit(terminal))
        } else if self.saw_done && self.typed_events > 0 {
            Some(BridgeTerminal::SseDone)
        } else {
            None
        }
    }

    pub(crate) fn take_deferred_error(&mut self) -> Option<UpstreamWsEvent> {
        self.deferred_error.take()
    }

    fn flush_early_events<F>(&mut self, on_item: &mut F) -> UserClientResult<()>
    where
        F: FnMut(BridgeStreamItem<'_>) -> UserClientResult<()>,
    {
        if self.early_events.is_empty() {
            return Ok(());
        }
        let early = std::mem::take(&mut self.early_events);
        for event in early {
            on_item(BridgeStreamItem::Event(&event))?;
            self.written_count += 1;
            self.typed_events += 1;
        }
        Ok(())
    }

    pub(crate) fn push_stream_chunk<F>(
        &mut self,
        bytes: &[u8],
        on_item: &mut F,
    ) -> UserClientResult<bool>
    where
        F: FnMut(BridgeStreamItem<'_>) -> UserClientResult<()>,
    {
        self.observed_bytes += bytes.len();
        self.push_sse_bytes(bytes, on_item)
    }

    pub(crate) fn push_sse_bytes<F>(
        &mut self,
        bytes: &[u8],
        on_item: &mut F,
    ) -> UserClientResult<bool>
    where
        F: FnMut(BridgeStreamItem<'_>) -> UserClientResult<()>,
    {
        if self.terminal.is_some() || self.deferred_error.is_some() {
            return Ok(self.wrote_downstream());
        }
        self.pending.extend_from_slice(bytes);
        while let Some((event_bytes, consumed)) = next_completion_sse_event(&self.pending) {
            self.pending.drain(..consumed);
            self.process_sse_block(&String::from_utf8_lossy(&event_bytes), on_item)?;
            if self.terminal.is_some() || self.deferred_error.is_some() {
                return Ok(self.wrote_downstream());
            }
        }
        Ok(self.wrote_downstream())
    }

    pub(crate) fn finish_sse<F>(&mut self, on_item: &mut F) -> UserClientResult<()>
    where
        F: FnMut(BridgeStreamItem<'_>) -> UserClientResult<()>,
    {
        if self.terminal.is_some() || self.deferred_error.is_some() {
            return Ok(());
        }
        if !self.pending.is_empty() {
            let remaining = std::mem::take(&mut self.pending);
            self.process_sse_block(&String::from_utf8_lossy(&remaining), on_item)?;
        }
        if self.saw_done
            && self.terminal.is_none()
            && self.deferred_error.is_none()
            && !self.early_events.is_empty()
        {
            self.flush_early_events(on_item)?;
        }
        Ok(())
    }

    fn process_sse_block<F>(&mut self, block: &str, on_item: &mut F) -> UserClientResult<()>
    where
        F: FnMut(BridgeStreamItem<'_>) -> UserClientResult<()>,
    {
        for payload in sse_data_payloads(block) {
            if payload.trim() == "[DONE]" {
                self.saw_done = true;
                continue;
            }
            self.handle_message(&payload, on_item)?;
            if self.terminal.is_some() || self.deferred_error.is_some() {
                return Ok(());
            }
        }
        Ok(())
    }

    pub(crate) fn handle_message<F>(
        &mut self,
        raw_message: &str,
        on_item: &mut F,
    ) -> UserClientResult<()>
    where
        F: FnMut(BridgeStreamItem<'_>) -> UserClientResult<()>,
    {
        if self.terminal.is_some() || self.deferred_error.is_some() {
            return Ok(());
        }
        if let Some(event) = parse_upstream_event(raw_message.to_string()) {
            self.record_parsed_event(event, on_item)
        } else {
            self.flush_early_events(on_item)?;
            on_item(BridgeStreamItem::UntypedText(raw_message))?;
            self.written_count += 1;
            Ok(())
        }
    }

    pub(crate) fn handle_value<F>(
        &mut self,
        raw_message: String,
        value: &Value,
        on_item: &mut F,
    ) -> UserClientResult<()>
    where
        F: FnMut(BridgeStreamItem<'_>) -> UserClientResult<()>,
    {
        if self.terminal.is_some() || self.deferred_error.is_some() {
            return Ok(());
        }
        if value
            .get("type")
            .and_then(Value::as_str)
            .and_then(ResponsesServerEventKind::parse)
            .is_some()
        {
            if let Some(event) = parse_upstream_event_value(raw_message, value) {
                return self.record_parsed_event(event, on_item);
            }
            return Ok(());
        }
        self.flush_early_events(on_item)?;
        on_item(BridgeStreamItem::UntypedText(&raw_message))?;
        self.written_count += 1;
        Ok(())
    }

    fn record_parsed_event<F>(
        &mut self,
        event: UpstreamWsEvent,
        on_item: &mut F,
    ) -> UserClientResult<()>
    where
        F: FnMut(BridgeStreamItem<'_>) -> UserClientResult<()>,
    {
        if event.upstream_error.is_some() {
            self.deferred_error = Some(event);
            return Ok(());
        }
        // Buffer pre-output bootstrap events (e.g. `response.created`, `response.in_progress`,
        // `codex.rate_limits`, `codex.response.metadata`) matching `OutputGate`, so an error
        // arriving before semantic output can still trigger transparent semantic retry.
        if self.written_count == 0 && event.kind.is_bufferable_early() {
            self.early_events.push(event);
            return Ok(());
        }
        self.flush_early_events(on_item)?;
        on_item(BridgeStreamItem::Event(&event))?;
        self.written_count += 1;
        self.typed_events += 1;
        if let Some(terminal) = event.kind.terminal_event() {
            self.terminal = Some(terminal);
        }
        Ok(())
    }
}

pub(crate) fn build_http_bridge_headers(
    handshake: &HandshakeContext,
    cache_session_key: Option<&str>,
    turn_state: Option<&str>,
) -> HashMap<String, String> {
    let mut headers = HashMap::new();
    headers.insert("content-type".to_string(), "application/json".to_string());
    for name in [
        "user-agent",
        "originator",
        "thread-id",
        "x-openai-subagent",
        "x-codex-parent-thread-id",
        "x-codex-guardian",
    ] {
        if let Some(value) = handshake.header(name) {
            headers.insert(name.to_string(), value.to_string());
        }
    }
    if let Some(session_key) = cache_session_key
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| handshake.header("session_id"))
    {
        headers.insert("session_id".to_string(), session_key.to_string());
    }
    if let Some(turn_state) = turn_state.map(str::trim).filter(|value| !value.is_empty()) {
        headers.insert("x-codex-turn-state".to_string(), turn_state.to_string());
    }
    headers
}

pub(crate) fn execute_http_bridge_turn<F, R>(
    provider_api_service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    response_reader: &dyn ResponseHistoryReader,
    context: &HttpBridgeRequestContext<'_>,
    initial_body: Value,
    mut on_item: F,
    mut try_semantic_retry: R,
) -> UserClientResult<HttpBridgeTurnOutcome>
where
    F: FnMut(BridgeStreamItem<'_>) -> UserClientResult<()>,
    R: FnMut(&ClassifiedUpstreamError) -> Option<Value>,
{
    let headers = build_http_bridge_headers(
        context.handshake,
        context.cache_session_key,
        context.turn_state,
    );
    let mut current_body = initial_body;
    let mut retried_previous_response_not_found = false;
    let mut retried_invalid_encrypted_content = false;

    loop {
        let bridge_request_id = primerouter_trust::new_request_id();
        let body_bytes = serde_json::to_vec(&current_body).map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::HttpBridgeRequestBodyJsonInvalid,
                error.to_string(),
            )
            .with_source(error)
        })?;
        let mut bridge_request = ProviderApiRequest::new_with_rules(
            &bridge_request_id,
            headers
                .iter()
                .map(|(name, value)| (name.clone(), value.clone())),
            &body_bytes,
            Some(current_body),
            true,
            context.agent_rules.clone(),
        )
        .with_public_contract(provider_api_service.public_protocol.snapshot())
        .with_request_type(RelayRequestType::Websocket)
        .with_local_loopback(context.handshake.local_loopback);

        let mut collector = BridgeSseCollector::new();
        let mut socket_error: Option<UserClientError> = None;
        let response = match execute_responses_bridge_endpoint(
            provider_api_service,
            config,
            response_reader,
            &mut bridge_request,
            &mut |event| match event {
                CompletionSseEvent::RetryReset => {
                    if !collector.wrote_downstream() {
                        collector.reset();
                    }
                    Ok(false)
                }
                CompletionSseEvent::Chunk(bytes) => {
                    let mut wrapped_item = |item: BridgeStreamItem<'_>| {
                        on_item(item).inspect_err(|error| socket_error = Some(error.clone()))
                    };
                    collector.push_stream_chunk(bytes, &mut wrapped_item)
                }
            },
        ) {
            Ok(response) => response,
            Err(error) => {
                if let Some(socket_err) = socket_error {
                    return Err(socket_err);
                }
                if error.is_downstream_disconnect() {
                    return Err(error);
                }
                tracing::warn!(
                    request_id = %bridge_request_id,
                    error = %error,
                    "responses websocket HTTP bridge failed"
                );
                if let Some(terminal) = collector.saw_terminal() {
                    let failure = error.with_request_id(&bridge_request_id);
                    return Ok(HttpBridgeTurnOutcome::TerminalFollowedByError {
                        bridge_request_id,
                        terminal,
                        failure,
                    });
                }
                let deferred_error = match collector.take_deferred_error() {
                    Some(event) => event,
                    None => upstream_error_event_from_bridge_error(&error, &bridge_request_id)?,
                };
                if !collector.wrote_downstream()
                    && let Some(next_body) = semantic_retry_body(
                        &deferred_error,
                        &mut retried_previous_response_not_found,
                        &mut retried_invalid_encrypted_content,
                        &mut try_semantic_retry,
                    )
                {
                    current_body = next_body;
                    continue;
                }
                let failure = Some(error.with_request_id(&bridge_request_id));
                return Ok(HttpBridgeTurnOutcome::UpstreamError {
                    bridge_request_id,
                    event: deferred_error,
                    failure,
                });
            }
        };

        let turn_state = response
            .response_headers
            .get("x-codex-turn-state")
            .map(String::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);

        if is_sse_response(&response) {
            if collector.observed_bytes() < response.content_bytes.len() {
                let tail = &response.content_bytes[collector.observed_bytes()..];
                collector.push_sse_bytes(tail, &mut on_item)?;
            } else if collector.observed_bytes() > response.content_bytes.len() {
                if !collector.wrote_downstream() {
                    collector.reset();
                    collector.push_sse_bytes(&response.content_bytes, &mut on_item)?;
                } else {
                    tracing::warn!(
                        request_id = %bridge_request_id,
                        observed_bytes = collector.observed_bytes(),
                        response_bytes = response.content_bytes.len(),
                        "HTTP bridge observed more SSE bytes than final response buffer after downstream writes; skipping replay"
                    );
                }
            }
            collector.finish_sse(&mut on_item)?;
        } else {
            process_non_sse_json_response(
                &response,
                &bridge_request_id,
                &mut collector,
                &mut on_item,
            )?;
        }

        if let Some(deferred_error) = collector.take_deferred_error() {
            if !collector.wrote_downstream()
                && let Some(next_body) = semantic_retry_body(
                    &deferred_error,
                    &mut retried_previous_response_not_found,
                    &mut retried_invalid_encrypted_content,
                    &mut try_semantic_retry,
                )
            {
                current_body = next_body;
                continue;
            }
            return Ok(HttpBridgeTurnOutcome::UpstreamError {
                bridge_request_id,
                event: deferred_error,
                failure: None,
            });
        }

        if !collector.has_any_event() {
            return Err(UserClientError::new(
                UserClientApiStatus::ResponsesWebSocketBridgeEventsMissing,
                "upstream http bridge response did not contain websocket events",
            )
            .with_request_id(&bridge_request_id));
        }

        let Some(terminal) = collector.bridge_terminal() else {
            return Err(UserClientError::new(
                UserClientApiStatus::ResponsesWebSocketBridgeStreamIncomplete,
                "upstream http bridge stream ended before terminal event",
            )
            .with_request_id(&bridge_request_id));
        };

        return Ok(HttpBridgeTurnOutcome::Finished {
            bridge_request_id,
            terminal,
            turn_state,
        });
    }
}

fn semantic_retry_body<R>(
    event: &UpstreamWsEvent,
    retried_previous_response_not_found: &mut bool,
    retried_invalid_encrypted_content: &mut bool,
    try_semantic_retry: &mut R,
) -> Option<Value>
where
    R: FnMut(&ClassifiedUpstreamError) -> Option<Value>,
{
    let classified = event.upstream_error.as_ref()?;
    let budget = match classified.kind {
        UpstreamErrorKind::PreviousResponseNotFound => retried_previous_response_not_found,
        UpstreamErrorKind::InvalidEncryptedContent => retried_invalid_encrypted_content,
        _ => return None,
    };
    if *budget {
        return None;
    }
    let next = try_semantic_retry(classified)?;
    *budget = true;
    Some(next)
}

fn process_non_sse_json_response<F>(
    response: &RelayCompletionResult,
    request_id: &str,
    collector: &mut BridgeSseCollector,
    on_item: &mut F,
) -> UserClientResult<()>
where
    F: FnMut(BridgeStreamItem<'_>) -> UserClientResult<()>,
{
    let value: Value = serde_json::from_slice(&response.content_bytes).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::HttpBridgeResponseJsonInvalid,
            error.to_string(),
        )
        .with_source(error)
    })?;
    if let Some((raw_json, error_value)) = upstream_error_event_from_value(&value, request_id)? {
        return collector.handle_value(raw_json, &error_value, on_item);
    }
    if value.get("type").and_then(Value::as_str).is_some() {
        let serialized = serde_json::to_string(&value).map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::ResponsesWebSocketProtocolMessageSerializationFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
        return collector.handle_value(serialized, &value, on_item);
    }
    if value.get("object").and_then(Value::as_str) == Some("response")
        || value.get("output").and_then(Value::as_array).is_some()
    {
        let terminal = ResponsesTerminalEvent::from_response_status(
            value.get("status").and_then(Value::as_str),
        );
        let wrapped_value = json!({
            "type": terminal.as_wire_type(),
            "response": value,
        });
        let wrapped = serde_json::to_string(&wrapped_value).map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::ResponsesWebSocketProtocolMessageSerializationFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
        return collector.handle_value(wrapped, &wrapped_value, on_item);
    }
    Ok(())
}

fn is_sse_response(response: &RelayCompletionResult) -> bool {
    response
        .content_type
        .as_deref()
        .is_some_and(|content_type| {
            content_type
                .trim()
                .to_ascii_lowercase()
                .starts_with("text/event-stream")
        })
        || response.content.trim_start().starts_with("data:")
        || response.content.contains("\ndata:")
}

fn upstream_error_event_from_bridge_error(
    error: &UserClientError,
    request_id: &str,
) -> UserClientResult<UpstreamWsEvent> {
    let public = ProviderError::internal(error.biz_code(), error.http_code());
    let (raw_json, value) = bridge_error_event(
        public.code.to_string(),
        public.openai_type.to_string(),
        Some(public.http_code),
        public.message.to_string(),
        request_id,
    )?;
    parse_upstream_event_value(raw_json, &value)
        .ok_or_else(|| error.clone().with_request_id(request_id))
}

fn upstream_error_event_from_value(
    value: &Value,
    request_id: &str,
) -> UserClientResult<Option<(String, Value)>> {
    if !bridge_value_looks_like_error(value) {
        return Ok(None);
    }
    let code = bridge_error_object(value)
        .and_then(|error| bridge_error_string_field(error, "code"))
        .or_else(|| bridge_error_string_field(value, "code"))
        .or_else(|| {
            bridge_error_detail_object(value)
                .and_then(|detail| bridge_error_string_field(detail, "code"))
        })
        .ok_or_else(|| {
            UserClientError::new(
                UserClientApiStatus::ResponsesWebSocketBridgeErrorCodeMissing,
                "HTTP bridge error response does not contain error.code",
            )
        })?;
    let status = bridge_error_number_field(value, "status")
        .or_else(|| {
            bridge_error_object(value).and_then(|error| bridge_error_number_field(error, "status"))
        })
        .or_else(|| {
            bridge_error_detail_object(value)
                .and_then(|detail| bridge_error_number_field(detail, "status"))
        })
        .and_then(|status| u16::try_from(status).ok());
    let error_type = bridge_error_object(value)
        .and_then(|error| bridge_error_string_field(error, "type"))
        .or_else(|| bridge_error_string_field(value, "type"))
        .or_else(|| {
            bridge_error_detail_object(value)
                .and_then(|detail| bridge_error_string_field(detail, "type"))
        })
        .ok_or_else(|| {
            UserClientError::new(
                UserClientApiStatus::ResponsesWebSocketBridgeErrorTypeMissing,
                "HTTP bridge error response does not contain error.type",
            )
        })?;
    let event_message = bridge_error_object(value)
        .and_then(|error| bridge_error_string_field(error, "message"))
        .or_else(|| bridge_error_string_field(value, "message"))
        .or_else(|| {
            bridge_error_detail_object(value)
                .and_then(|detail| bridge_error_string_field(detail, "message"))
        })
        .ok_or_else(|| {
            UserClientError::new(
                UserClientApiStatus::ResponsesWebSocketBridgeErrorMessageMissing,
                "HTTP bridge error response does not contain error.message",
            )
        })?;
    bridge_error_event(code, error_type, status, event_message, request_id).map(Some)
}

fn bridge_error_event(
    code: String,
    error_type: String,
    status: Option<u16>,
    event_message: String,
    request_id: &str,
) -> UserClientResult<(String, Value)> {
    let mut error = Map::new();
    error.insert("type".to_string(), Value::String(error_type));
    error.insert("code".to_string(), Value::String(code));
    if let Some(status) = status {
        error.insert("status".to_string(), Value::Number(Number::from(status)));
    }
    error.insert(
        "message".to_string(),
        Value::String(message_with_request_id(&event_message, request_id)),
    );
    let mut event = Map::new();
    event.insert("type".to_string(), Value::String("error".to_string()));
    if let Some(status) = status {
        event.insert("status".to_string(), Value::Number(Number::from(status)));
    }
    event.insert("error".to_string(), Value::Object(error));
    event.insert(
        "request_id".to_string(),
        Value::String(request_id.to_string()),
    );
    let value = Value::Object(event);
    let raw_json = serde_json::to_string(&value).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::ResponsesWebSocketBridgeErrorEventSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    Ok((raw_json, value))
}

fn bridge_error_object(value: &Value) -> Option<&Value> {
    value.get("error").filter(|error| error.is_object())
}

fn bridge_error_detail_object(value: &Value) -> Option<&Value> {
    value.get("detail").filter(|detail| detail.is_object())
}

fn bridge_error_string_field(value: &Value, field: &str) -> Option<String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && *value == value.trim())
        .map(str::to_string)
}

fn bridge_error_number_field(value: &Value, field: &str) -> Option<u64> {
    value.get(field).and_then(Value::as_u64)
}

fn bridge_value_looks_like_error(value: &Value) -> bool {
    if value
        .get("type")
        .and_then(Value::as_str)
        .and_then(ResponsesServerEventKind::parse)
        == Some(ResponsesServerEventKind::Error)
    {
        return true;
    }
    if value.get("object").and_then(Value::as_str) == Some("response")
        || value.get("output").and_then(Value::as_array).is_some()
    {
        return false;
    }
    if value.get("error").is_some_and(|error| {
        error
            .as_str()
            .map(str::trim)
            .is_some_and(|value| !value.is_empty())
            || error.as_object().is_some_and(|object| !object.is_empty())
    }) {
        return true;
    }
    if value
        .get("detail")
        .is_some_and(|detail| detail.as_object().is_some_and(|object| !object.is_empty()))
    {
        return true;
    }
    value.get("message").is_some() && (value.get("code").is_some() || value.get("detail").is_some())
}
