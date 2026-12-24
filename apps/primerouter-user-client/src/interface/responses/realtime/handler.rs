use super::wire;
use crate::application::provider_api::ClientProviderApiService;
use crate::application::realtime::ClientRealtimeService;
use crate::application::realtime::fsm::{
    DownstreamPoll, DownstreamRawFrame, DownstreamSink, DownstreamSource, RefreshModelProviders,
    run_responses_websocket_fsm,
};
use crate::application::realtime::ingress::HandshakeContext;
use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::ports::provider_api::CompletionCancellation;
use crate::ports::response_store::ResponseHistoryStore;
use primerouter_error_contract::RemoteErrorIdentity;
use primerouter_transport::http::request::HttpRequest;
use primerouter_transport::http::url::query_param;
use primerouter_transport::http::websocket_server::{
    WebSocketFrame, WebSocketReader, websocket_accept_from_request,
    write_websocket_upgrade_response,
};
use std::collections::BTreeMap;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

const DOWNSTREAM_READER_POLL_TIMEOUT: Duration = Duration::from_secs(2);

#[allow(clippy::large_enum_variant)]
pub(crate) enum ResponsesWebSocketOutcome {
    Succeeded,
    Canceled,
    Failed(UserClientError),
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_responses_websocket(
    provider_api_service: &ClientProviderApiService<'_>,
    realtime_service: &ClientRealtimeService<'_>,
    config: &mut ClientServiceConfig,
    response_store: &mut dyn ResponseHistoryStore,
    request_id: &str,
    request: &HttpRequest,
    public_contract: Arc<primerouter_public_api::PublicProtocolContract>,
    stream: &mut TcpStream,
    on_turn_model: &mut dyn FnMut(&str, &str),
    refresh_model_providers: &mut RefreshModelProviders<'_>,
) -> UserClientResult<ResponsesWebSocketOutcome> {
    // confirmed: user-client owns downstream Responses WS turn queue, bridge, and fail-close behavior.
    let accept_key = websocket_accept_from_request(request).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::WebSocketHandshakeInvalid,
            error.to_string(),
        )
        .with_source(error)
    })?;
    write_websocket_upgrade_response(stream, &accept_key).map_err(|error| {
        let disconnected = error.is_peer_disconnect();
        UserClientError::new(
            UserClientApiStatus::WebSocketUpgradeWriteFailed,
            error.to_string(),
        )
        .with_response_write_failure(101, disconnected)
        .with_source(error)
    })?;

    let mut tracker = DownstreamTracker::new(request_id);
    if let Err(error) = run_responses_websocket(
        provider_api_service,
        realtime_service,
        config,
        response_store,
        request_id,
        request,
        public_contract,
        stream,
        &mut tracker,
        on_turn_model,
        refresh_model_providers,
    ) {
        if error.is_downstream_disconnect() {
            tracker.mark_disconnected();
        } else {
            if !tracker.is_disconnected() && !error.is_response_write_failure() {
                let _ = wire::write_local_error(stream, &error, request_id);
            }
            tracker.record_failure(error);
        }
    }
    Ok(tracker.into_outcome())
}

#[allow(clippy::too_many_arguments)]
fn run_responses_websocket(
    provider_api_service: &ClientProviderApiService<'_>,
    realtime_service: &ClientRealtimeService<'_>,
    config: &mut ClientServiceConfig,
    response_store: &mut dyn ResponseHistoryStore,
    request_id: &str,
    request: &HttpRequest,
    public_contract: Arc<primerouter_public_api::PublicProtocolContract>,
    stream: &mut TcpStream,
    tracker: &mut DownstreamTracker,
    on_turn_model: &mut dyn FnMut(&str, &str),
    refresh_model_providers: &mut RefreshModelProviders<'_>,
) -> UserClientResult<()> {
    let local_loopback = !config.org_gateway_mode
        && crate::interface::http::stream_is_loopback(stream)
        && !crate::interface::http::request_has_proxy_forwarding_headers(&request.headers);
    let mut reader = DownstreamWebSocketReader::spawn(stream)?;
    let mut sink = TcpDownstreamSink::new(stream, tracker);

    let provider_request =
        crate::interface::http::provider_api_request_from_http(request_id, request);
    let mut forwarded_headers = BTreeMap::new();
    for name in [
        "session_id",
        "conversation_id",
        "x-codex-turn-metadata",
        "user-agent",
        "originator",
        "thread-id",
        "x-openai-subagent",
        "x-codex-parent-thread-id",
        "x-codex-guardian",
    ] {
        if let Some(value) = provider_request.header(name) {
            forwarded_headers.insert(name.to_string(), value.to_string());
        }
    }
    let handshake = HandshakeContext {
        connection_request_id: request_id.to_string(),
        query_model: query_param(&request.path, "model"),
        header_turn_metadata: provider_request
            .header("x-codex-turn-metadata")
            .map(str::to_string),
        initial_turn_state: provider_request
            .header("x-codex-turn-state")
            .map(str::to_string),
        forwarded_headers,
        local_loopback,
    };

    let pinned = crate::ports::public_protocol::PinnedPublicProtocol(public_contract.clone());
    let scoped_provider = ClientProviderApiService {
        evidence_store: provider_api_service.evidence_store.clone(),
        public_protocol: &pinned,
        agent_rules: provider_api_service.agent_rules,
        trust_verifier: provider_api_service.trust_verifier,
        relay: provider_api_service.relay,
        cancellation: Some(reader.cancellation()),
        token_counter: provider_api_service.token_counter,
    };
    let scoped_realtime = ClientRealtimeService {
        evidence_store: realtime_service.evidence_store.clone(),
        public_protocol: &pinned,
        trust_verifier: realtime_service.trust_verifier,
        relay: realtime_service.relay,
    };

    run_responses_websocket_fsm(
        &scoped_provider,
        &scoped_realtime,
        config,
        response_store,
        handshake,
        public_contract,
        &mut reader,
        &mut sink,
        on_turn_model,
        refresh_model_providers,
    );
    Ok(())
}

struct DownstreamTracker {
    connection_request_id: String,
    disconnected: bool,
    pending_turns: usize,
    failure: Option<UserClientError>,
}

impl DownstreamTracker {
    fn new(request_id: &str) -> Self {
        Self {
            connection_request_id: request_id.to_string(),
            disconnected: false,
            pending_turns: 0,
            failure: None,
        }
    }

    fn accept_turn(&mut self) {
        self.pending_turns = self.pending_turns.saturating_add(1);
    }

    fn complete_turn(&mut self) {
        self.pending_turns = self.pending_turns.saturating_sub(1);
    }

    fn mark_disconnected(&mut self) {
        self.disconnected = true;
    }

    fn is_disconnected(&self) -> bool {
        self.disconnected
    }

    fn record_failure(&mut self, error: UserClientError) {
        self.failure = Some(error);
    }

    fn record_failure_if_none(&mut self, error: UserClientError) {
        if self.failure.is_none() {
            self.failure = Some(error);
        }
    }

    fn into_outcome(self) -> ResponsesWebSocketOutcome {
        if let Some(error) = self.failure {
            return ResponsesWebSocketOutcome::Failed(error);
        }
        if self.pending_turns == 0 {
            return ResponsesWebSocketOutcome::Succeeded;
        }
        if self.disconnected {
            return ResponsesWebSocketOutcome::Canceled;
        }
        ResponsesWebSocketOutcome::Failed(UserClientError::new(
            UserClientApiStatus::ResponsesWebSocketActiveTurnClosed,
            "Responses WebSocket ended before the terminal event was delivered",
        ))
    }
}

struct TcpDownstreamSink<'a> {
    stream: &'a mut TcpStream,
    tracker: &'a mut DownstreamTracker,
}

impl<'a> TcpDownstreamSink<'a> {
    fn new(stream: &'a mut TcpStream, tracker: &'a mut DownstreamTracker) -> Self {
        Self { stream, tracker }
    }

    fn handle_write_error(&mut self, error: UserClientError) -> UserClientError {
        self.tracker.mark_disconnected();
        if !error.is_downstream_disconnect() {
            self.tracker.record_failure_if_none(error.clone());
        }
        error
    }
}

impl DownstreamSink for TcpDownstreamSink<'_> {
    fn accept_turn(&mut self) {
        self.tracker.accept_turn();
    }

    fn complete_turn(&mut self) {
        self.tracker.complete_turn();
    }

    fn write_text(&mut self, message: &str) -> UserClientResult<()> {
        if self.tracker.is_disconnected() {
            return Err(disconnected_write_error());
        }
        wire::write_text_frame(self.stream, message).map_err(|error| self.handle_write_error(error))
    }

    fn write_turn_terminal(&mut self, message: &str) -> UserClientResult<()> {
        if self.tracker.is_disconnected() {
            return Err(disconnected_write_error());
        }
        wire::write_text_frame(self.stream, message)
            .map_err(|error| self.handle_write_error(error))?;
        self.tracker.complete_turn();
        Ok(())
    }

    fn write_error(&mut self, error: &UserClientError) -> UserClientResult<()> {
        self.tracker.record_failure(error.clone());
        if self.tracker.is_disconnected() {
            return Err(disconnected_write_error());
        }
        wire::write_local_error(self.stream, error, &self.tracker.connection_request_id)
            .map_err(|write_error| self.handle_write_error(write_error))
    }

    fn write_upstream_error(
        &mut self,
        annotated_json: &str,
        close_reason: &str,
        error: &UserClientError,
    ) -> UserClientResult<()> {
        self.tracker.record_failure(error.clone());
        if self.tracker.is_disconnected() {
            return Err(disconnected_write_error());
        }
        wire::write_upstream_error(self.stream, annotated_json, close_reason)
            .map_err(|write_error| self.handle_write_error(write_error))
    }

    fn write_structured_error(
        &mut self,
        request_id: &str,
        error: &RemoteErrorIdentity,
    ) -> UserClientResult<()> {
        self.tracker.record_failure(
            UserClientError::from_relay_error(Some(error.clone()), error.message())
                .with_request_id(request_id),
        );
        if self.tracker.is_disconnected() {
            return Err(disconnected_write_error());
        }
        wire::write_remote_identity_error(self.stream, error, request_id)
            .map_err(|write_error| self.handle_write_error(write_error))
    }

    fn write_close(&mut self, code: u16, reason: &str) -> UserClientResult<()> {
        if self.tracker.is_disconnected() {
            return Err(disconnected_write_error());
        }
        wire::write_close_frame(self.stream, code, reason)
            .map_err(|write_error| self.handle_write_error(write_error))
    }

    fn mark_disconnected(&mut self) {
        self.tracker.mark_disconnected();
    }

    fn is_disconnected(&self) -> bool {
        self.tracker.is_disconnected()
    }

    fn record_failure(&mut self, error: UserClientError) {
        self.tracker.record_failure(error);
    }

    fn record_failure_if_none(&mut self, error: UserClientError) {
        self.tracker.record_failure_if_none(error);
    }
}

fn disconnected_write_error() -> UserClientError {
    UserClientError::new(
        UserClientApiStatus::RealtimeDownstreamMessageWriteFailed,
        "downstream websocket connection is already closed",
    )
    .with_response_write_failure(101, true)
}

struct WebSocketCompletionCancellation {
    error: Mutex<Option<UserClientError>>,
}

impl WebSocketCompletionCancellation {
    fn new() -> Self {
        Self {
            error: Mutex::new(None),
        }
    }

    fn cancel(&self, error: UserClientError) {
        let mut slot = self
            .error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.is_none() {
            *slot = Some(error);
        }
    }
}

impl CompletionCancellation for WebSocketCompletionCancellation {
    fn cancellation_error(&self) -> Option<UserClientError> {
        self.error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

enum DownstreamReadEvent {
    Frame(DownstreamRawFrame),
    Disconnected,
    Error(Box<UserClientError>),
}

struct DownstreamWebSocketReader {
    rx: mpsc::Receiver<DownstreamReadEvent>,
    stop: Arc<AtomicBool>,
    shutdown_stream: TcpStream,
    cancellation: Arc<WebSocketCompletionCancellation>,
    closed: bool,
}

impl DownstreamWebSocketReader {
    fn spawn(stream: &TcpStream) -> UserClientResult<Self> {
        let reader_stream = stream.try_clone().map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::WebSocketFrameReadFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
        let shutdown_stream = stream.try_clone().map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::WebSocketFrameReadFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let cancellation = Arc::new(WebSocketCompletionCancellation::new());
        let thread_cancellation = Arc::clone(&cancellation);
        std::thread::Builder::new()
            .name("responses-ws-downstream-reader".to_string())
            .spawn(move || {
                let mut reader = WebSocketReader::new(reader_stream);
                while !thread_stop.load(Ordering::Acquire) {
                    match reader.read_with_timeout(DOWNSTREAM_READER_POLL_TIMEOUT) {
                        Ok(Some(frame)) => {
                            let is_close = matches!(frame, WebSocketFrame::Close);
                            if is_close {
                                thread_cancellation.cancel(
                                    UserClientError::new(
                                        UserClientApiStatus::SseResponseWriteFailed,
                                        "Agent WebSocket connection closed",
                                    )
                                    .with_response_write_failure(101, true),
                                );
                            }
                            let raw = match frame {
                                WebSocketFrame::Text(text) => DownstreamRawFrame::Text(text),
                                WebSocketFrame::Binary => DownstreamRawFrame::Binary,
                                WebSocketFrame::Close => DownstreamRawFrame::Close,
                                WebSocketFrame::Pong => DownstreamRawFrame::Pong,
                            };
                            if tx.send(DownstreamReadEvent::Frame(raw)).is_err() || is_close {
                                break;
                            }
                        }
                        Ok(None) => continue,
                        Err(error) if error.is_peer_disconnect() => {
                            if !thread_stop.load(Ordering::Acquire) {
                                thread_cancellation.cancel(
                                    UserClientError::new(
                                        UserClientApiStatus::SseResponseWriteFailed,
                                        format!("Agent WebSocket connection ended: {error}"),
                                    )
                                    .with_response_write_failure(101, true)
                                    .with_source(error),
                                );
                                let _ = tx.send(DownstreamReadEvent::Disconnected);
                            }
                            break;
                        }
                        Err(error) => {
                            if !thread_stop.load(Ordering::Acquire) {
                                let _ = tx.send(DownstreamReadEvent::Error(Box::new(
                                    UserClientError::new(
                                        UserClientApiStatus::WebSocketFrameReadFailed,
                                        error.to_string(),
                                    )
                                    .with_source(error),
                                )));
                            }
                            break;
                        }
                    }
                }
            })
            .map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::WebSocketFrameReadFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?;
        Ok(Self {
            rx,
            stop,
            shutdown_stream,
            cancellation,
            closed: false,
        })
    }

    fn cancellation(&self) -> Arc<dyn CompletionCancellation> {
        Arc::clone(&self.cancellation) as Arc<dyn CompletionCancellation>
    }

    fn map_event(&mut self, event: DownstreamReadEvent) -> UserClientResult<DownstreamPoll> {
        match event {
            DownstreamReadEvent::Frame(DownstreamRawFrame::Close) => {
                self.closed = true;
                Ok(DownstreamPoll::Frame(DownstreamRawFrame::Close))
            }
            DownstreamReadEvent::Frame(frame) => Ok(DownstreamPoll::Frame(frame)),
            DownstreamReadEvent::Disconnected => {
                self.closed = true;
                Ok(DownstreamPoll::Disconnected)
            }
            DownstreamReadEvent::Error(error) => {
                self.closed = true;
                Err(*error)
            }
        }
    }
}

impl DownstreamSource for DownstreamWebSocketReader {
    fn try_next(&mut self) -> UserClientResult<DownstreamPoll> {
        if self.closed {
            return Ok(DownstreamPoll::Disconnected);
        }
        match self.rx.try_recv() {
            Ok(event) => self.map_event(event),
            Err(mpsc::TryRecvError::Empty) => Ok(DownstreamPoll::Empty),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.closed = true;
                Ok(DownstreamPoll::Disconnected)
            }
        }
    }

    fn recv_next(&mut self) -> UserClientResult<DownstreamPoll> {
        if self.closed {
            return Ok(DownstreamPoll::Disconnected);
        }
        match self.rx.recv() {
            Ok(event) => self.map_event(event),
            Err(mpsc::RecvError) => {
                self.closed = true;
                Ok(DownstreamPoll::Disconnected)
            }
        }
    }

    fn recv_next_timeout(&mut self, timeout: Duration) -> UserClientResult<DownstreamPoll> {
        if self.closed {
            return Ok(DownstreamPoll::Disconnected);
        }
        match self.rx.recv_timeout(timeout) {
            Ok(event) => self.map_event(event),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(DownstreamPoll::Empty),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                self.closed = true;
                Ok(DownstreamPoll::Disconnected)
            }
        }
    }
}

impl Drop for DownstreamWebSocketReader {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.shutdown_stream.shutdown(std::net::Shutdown::Read);
    }
}
