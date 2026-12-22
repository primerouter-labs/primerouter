//! Optional read-only execution observation tap installed by external hosts.
//! Production binaries never install a tap, leaving all call sites as a single
//! atomic check with zero allocation or formatting overhead.

use crate::domain::completion_request::CompletionRequest;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use hyper::HeaderMap;
use primerouter_compat_contract::source::SourceText;
use serde_json::{Value, json};
use std::any::Any;
use std::pin::Pin;
use std::sync::{Arc, OnceLock, Weak};
use tokio_tungstenite::tungstenite::Message;

static ACTIVE_TAP: OnceLock<Arc<dyn ExecutionTap>> = OnceLock::new();

/// Installs a process-wide read-only execution tap before starting the runtime.
pub(crate) fn install(tap: Arc<dyn ExecutionTap>) -> anyhow::Result<()> {
    ACTIVE_TAP
        .set(tap)
        .map_err(|_| anyhow::anyhow!("execution tap is already installed"))
}

pub enum TapWebSocketFrame<'a> {
    Text(&'a str),
    Binary(&'a [u8]),
    Ping(&'a [u8]),
    Pong(&'a [u8]),
    Close(Option<(u16, &'a str)>),
    Frame { header: String, payload: &'a [u8] },
}

pub trait TapStreamSink: Send + 'static {
    fn write(&mut self, bytes: &[u8]);
    fn error(&mut self, error: &str);
    fn finish(&mut self);
}

pub trait TapHandle: Send + Sync + 'static {
    fn is_enabled(&self) -> bool;
    fn select_payload(&self, payload: &str);
    fn select_source(&self, source: &SourceText);
    fn attempt(&self, kind: &str) -> Arc<dyn TapHandle>;
    fn json(&self, stage: &str, value: Value);
    fn metadata_json(&self, stage: &str, value: Value);
    fn bytes(&self, stage: &str, bytes: &[u8]);
    fn event(
        &self,
        stage: &str,
        event: &str,
        turn_request_id: Option<&str>,
        process_instance: &str,
        value: Value,
    );
    fn websocket_frame(&self, direction: &str, frame: TapWebSocketFrame<'_>);
    fn begin_stream(&self, stage: &'static str) -> Option<Box<dyn TapStreamSink>>;
}

pub trait ExecutionTap: Send + Sync + 'static {
    fn for_id(&self, id: &str) -> Arc<dyn TapHandle>;
    fn for_account_test(&self, id: &str) -> Arc<dyn TapHandle>;
    fn for_session(
        &self,
        id: &str,
        owner: Weak<dyn Any + Send + Sync>,
        owner_addr: usize,
    ) -> Arc<dyn TapHandle>;
    fn flush(&self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Clone, Default)]
pub(crate) struct Tap {
    inner: Option<Arc<dyn TapHandle>>,
}

impl std::fmt::Debug for Tap {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Tap")
            .field("enabled", &self.is_enabled())
            .finish_non_exhaustive()
    }
}

impl Tap {
    pub(crate) fn for_account_test(id: &str) -> Self {
        Self {
            inner: ACTIVE_TAP.get().map(|tap| tap.for_account_test(id)),
        }
    }

    pub(crate) fn for_request(request: &CompletionRequest) -> Self {
        let Some(tap) = ACTIVE_TAP.get() else {
            return Self::default();
        };
        let handle = tap.for_id(request.request_id());
        if let Some(body) = request.source().body_json.as_ref() {
            handle.select_payload(body.as_str());
        }
        if !handle.is_enabled()
            && let Some(body) = request.admitted_public_request.as_ref()
        {
            handle.select_source(body.raw_body());
        }
        if !handle.is_enabled()
            && let Some(body) = request.wire.body_json.as_ref()
        {
            handle.select_source(body);
        }
        Self {
            inner: Some(handle),
        }
    }

    pub(crate) fn for_session<T: Send + Sync + 'static>(id: &str, owner: &Arc<T>) -> Self {
        let Some(tap) = ACTIVE_TAP.get() else {
            return Self::default();
        };
        let owner_addr = Arc::as_ptr(owner) as usize;
        let erased: Arc<dyn Any + Send + Sync> = owner.clone();
        Self {
            inner: Some(tap.for_session(id, Arc::downgrade(&erased), owner_addr)),
        }
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.inner.as_ref().is_some_and(|handle| handle.is_enabled())
    }

    pub(crate) fn select_payload(&self, payload: &str) {
        if let Some(handle) = &self.inner {
            handle.select_payload(payload);
        }
    }

    pub(crate) fn attempt(&self, kind: &str) -> Self {
        Self {
            inner: self.inner.as_ref().map(|handle| handle.attempt(kind)),
        }
    }

    pub(crate) fn lifecycle(&self, stage: &'static str) -> TapLifecycle {
        if !self.is_enabled() {
            return TapLifecycle {
                tap: Self::default(),
                stage,
                id: String::new(),
                finished: true,
            };
        }
        let id = uuid::Uuid::now_v7().to_string();
        self.json("lifecycle-started", || json!({ "stage": stage, "id": id }));
        TapLifecycle {
            tap: self.clone(),
            stage,
            id,
            finished: false,
        }
    }

    pub(crate) fn json(&self, stage: &str, value: impl FnOnce() -> Value) {
        if let Some(handle) = self.inner.as_ref().filter(|handle| handle.is_enabled()) {
            handle.json(stage, value());
        }
    }

    pub(crate) fn metadata_json(&self, stage: &str, value: impl FnOnce() -> Value) {
        if let Some(handle) = self.inner.as_ref().filter(|handle| handle.is_enabled()) {
            handle.metadata_json(stage, value());
        }
    }

    pub(crate) fn bytes(&self, stage: &str, bytes: &[u8]) {
        if let Some(handle) = self.inner.as_ref().filter(|handle| handle.is_enabled()) {
            handle.bytes(stage, bytes);
        }
    }

    pub(crate) fn event(
        &self,
        stage: &str,
        event: &str,
        turn_request_id: Option<&str>,
        process_instance: &str,
        value: impl FnOnce() -> Value,
    ) {
        if let Some(handle) = self.inner.as_ref().filter(|handle| handle.is_enabled()) {
            handle.event(stage, event, turn_request_id, process_instance, value());
        }
    }

    pub(crate) fn input(&self, request: &CompletionRequest) {
        if !self.is_enabled() {
            return;
        }
        self.metadata_json("request-metadata", || {
            json!({
                "requestId": request.request_id(),
                "provider": request.llm_provider_code(),
                "channel": request.channel_code(),
                "model": request.model(),
                "operation": request.inbound_operation().wire_name(),
            })
        });
        if let Some(source) = request.admitted_public_request.as_ref() {
            self.bytes("client-request", source.raw_body().as_str().as_bytes());
        } else if let Some(body) = request.wire.body_json.as_ref().map(SourceText::as_str) {
            self.bytes("client-request", body.as_bytes());
        }
        if let Some(body) = request.wire.body_json.as_ref().map(SourceText::as_str) {
            self.bytes("request-at-observation", body.as_bytes());
        }
    }

    pub(crate) fn error(&self, stage: &str, error: impl std::fmt::Display) {
        self.json("observation-error", || {
            json!({ "stage": stage, "error": error.to_string() })
        });
    }

    pub(crate) fn headers(&self, headers: &HeaderMap) -> Value {
        Value::Array(
            headers
                .iter()
                .map(|(name, value)| match std::str::from_utf8(value.as_bytes()) {
                    Ok(value) => json!({ "name": name.as_str(), "value": value }),
                    Err(_) => json!({
                        "name": name.as_str(),
                        "valueBytesBase64": STANDARD.encode(value.as_bytes()),
                    }),
                })
                .collect(),
        )
    }

    pub(crate) fn websocket_handshake_request(&self, url: &str, headers: &HeaderMap) {
        self.json("upstream-websocket-handshake-request", || {
            json!({
                "url": url,
                "headers": self.headers(headers),
                "captureLayer": "transport-input",
            })
        });
    }

    pub(crate) fn websocket_handshake_response(
        &self,
        status: u16,
        headers: &HeaderMap,
        body: Option<&str>,
    ) {
        self.json("upstream-websocket-handshake-response", || {
            json!({ "status": status, "headers": self.headers(headers) })
        });
        if let Some(body) = body {
            self.bytes("upstream-websocket-handshake-response", body.as_bytes());
        }
    }

    pub(crate) fn websocket_message(&self, direction: &str, message: &Message) {
        let Some(handle) = self.inner.as_ref().filter(|handle| handle.is_enabled()) else {
            return;
        };
        let frame = match message {
            Message::Text(text) => TapWebSocketFrame::Text(text.as_str()),
            Message::Binary(bytes) => TapWebSocketFrame::Binary(bytes.as_ref()),
            Message::Ping(bytes) => TapWebSocketFrame::Ping(bytes.as_ref()),
            Message::Pong(bytes) => TapWebSocketFrame::Pong(bytes.as_ref()),
            Message::Close(close) => TapWebSocketFrame::Close(
                close
                    .as_ref()
                    .map(|frame| (u16::from(frame.code), frame.reason.as_ref())),
            ),
            Message::Frame(frame) => TapWebSocketFrame::Frame {
                header: format!("{:?}", frame.header()),
                payload: frame.payload().as_ref(),
            },
        };
        handle.websocket_frame(direction, frame);
    }

    pub(crate) fn websocket_source_sent(&self, source: &SourceText) {
        if self.is_enabled() {
            self.websocket_text_sent(source.as_str());
        }
    }

    pub(crate) fn websocket_text_sent(&self, text: &str) {
        let Some(handle) = self.inner.as_ref().filter(|handle| handle.is_enabled()) else {
            return;
        };
        handle.websocket_frame("outbound", TapWebSocketFrame::Text(text));
        handle.bytes("upstream-websocket-request", text.as_bytes());
    }

    pub(crate) fn stream<S, E>(
        &self,
        stage: &'static str,
        stream: S,
    ) -> Pin<Box<dyn Stream<Item = Result<Bytes, E>> + Send>>
    where
        S: Stream<Item = Result<Bytes, E>> + Send + 'static,
        E: std::fmt::Display + Send + 'static,
    {
        let Some(sink) = self
            .inner
            .as_ref()
            .filter(|handle| handle.is_enabled())
            .and_then(|handle| handle.begin_stream(stage))
        else {
            return Box::pin(stream);
        };
        Box::pin(futures_util::stream::unfold(
            (Box::pin(stream), sink),
            move |(mut stream, mut sink)| async move {
                match stream.next().await {
                    Some(chunk) => {
                        match &chunk {
                            Ok(bytes) => sink.write(bytes),
                            Err(error) => sink.error(&error.to_string()),
                        }
                        Some((chunk, (stream, sink)))
                    }
                    None => {
                        sink.finish();
                        None
                    }
                }
            },
        ))
    }
}

pub(crate) struct TapLifecycle {
    tap: Tap,
    stage: &'static str,
    id: String,
    finished: bool,
}

impl TapLifecycle {
    pub(crate) fn finish(&mut self, outcome: &str) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.tap.json("lifecycle-ended", || {
            json!({ "stage": self.stage, "id": self.id, "outcome": outcome })
        });
    }
}

impl Drop for TapLifecycle {
    fn drop(&mut self) {
        if !self.finished {
            self.finish("cancelled_or_failed");
        }
    }
}
