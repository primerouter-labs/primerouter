//! HTTP/SSE alternative for subscription Responses sessions. Preserves original upstream events;
//! never joins a regenerated answer to an already emitted response and never fabricates a WS pong.
use super::*;
use crate::domain::error::AttestedWorkerRuntimeStatus;
use futures_util::{Sink, Stream};
use primerouter_compat_contract::{
    TargetTransportKind,
    auxiliary::AuxiliaryOperation,
    source::SourceText,
    ws::{WsFrame, WsFrameInput, WsFrameOutput},
};
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tokio_tungstenite::tungstenite::Error;

struct HttpTurnMessage {
    body: Option<SourceText>,
    close: bool,
    // Metadata for this exact existing turn; never serialized onto the wire.
    request: Option<crate::domain::completion_request::CompletionRequest>,
}

type ActiveSourceSlot = Arc<std::sync::Mutex<Option<Arc<RealtimeActiveRequest>>>>;
type TurnFacts =
    Arc<std::sync::Mutex<BTreeMap<String, crate::domain::upstream_facts::UpstreamFactsRecorder>>>;

type PermitFuture = Pin<
    Box<
        dyn std::future::Future<
                Output = Result<mpsc::OwnedPermit<HttpTurnMessage>, mpsc::error::SendError<()>>,
            > + Send,
    >,
>;
#[derive(Clone)]
pub(super) struct HttpBodySender {
    sender: mpsc::Sender<HttpTurnMessage>,
    request_template: crate::domain::completion_request::CompletionRequest,
    active_source: ActiveSourceSlot,
    transport_turn_id: Arc<std::sync::Mutex<String>>,
    turn_facts: TurnFacts,
}
impl HttpBodySender {
    fn turn_request(&self) -> Result<crate::domain::completion_request::CompletionRequest, Error> {
        let turn_id = self
            .transport_turn_id
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let active = self
            .active_source
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .filter(|active| active.request_id == turn_id)
            .cloned()
            .ok_or_else(|| {
                Error::Io(std::io::Error::other(
                    "HTTP fallback has no matching active source turn",
                ))
            })?;
        let recorder = self
            .turn_facts
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(turn_id.clone())
            .or_default()
            .clone();
        super::receipt::realtime_http_turn_request(
            &self.request_template,
            &active,
            &turn_id,
            recorder,
        )
        .map_err(|error| Error::Io(std::io::Error::other(error)))
    }
    pub(super) async fn send_body(&self, body: SourceText) -> Result<(), Error> {
        let request = self.turn_request()?;
        self.sender
            .send(HttpTurnMessage {
                body: Some(body),
                close: false,
                request: Some(request),
            })
            .await
            .map_err(|_| Error::ConnectionClosed)
    }
}
struct HttpResponsesSocket {
    body_sender: HttpBodySender,
    incoming: ReceiverStream<Result<Message, Error>>,
    permit: Option<mpsc::OwnedPermit<HttpTurnMessage>>,
    reserving: Option<PermitFuture>,
    task: Option<tokio::task::JoinHandle<()>>,
    closing: Option<Pin<Box<dyn std::future::Future<Output = ()> + Send>>>,
}
impl Drop for HttpResponsesSocket {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}
impl Stream for HttpResponsesSocket {
    type Item = Result<Message, Error>;
    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.get_mut().incoming).poll_next(cx)
    }
}
impl Sink<Message> for HttpResponsesSocket {
    type Error = Error;
    fn poll_ready(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        let this = self.get_mut();
        if this.permit.is_some() {
            return Poll::Ready(Ok(()));
        }
        let reserve = this
            .reserving
            .get_or_insert_with(|| Box::pin(this.body_sender.sender.clone().reserve_owned()));
        match ready!(reserve.as_mut().poll(cx)) {
            Ok(permit) => {
                this.permit = Some(permit);
                this.reserving = None;
                Poll::Ready(Ok(()))
            }
            Err(_) => Poll::Ready(Err(Error::ConnectionClosed)),
        }
    }
    fn start_send(self: Pin<&mut Self>, item: Message) -> Result<(), Error> {
        let this = self.get_mut();
        let permit = this
            .permit
            .take()
            .ok_or(Error::WriteBufferFull(item.clone()))?;
        match item {
            Message::Text(text) => {
                let request = this.body_sender.turn_request()?;
                permit.send(HttpTurnMessage {
                    body: Some(text.into()),
                    close: false,
                    request: Some(request),
                });
            }
            Message::Close(_) => {
                permit.send(HttpTurnMessage {
                    body: None,
                    close: true,
                    request: None,
                });
            }
            _ => {}
        }
        Ok(())
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Error>> {
        Poll::Ready(Ok(()))
    }
    fn poll_close(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        let this = self.get_mut();
        if let Some(task) = this.task.take() {
            task.abort();
            this.closing = Some(Box::pin(async move {
                let _ = task.await;
            }));
        }
        if let Some(closing) = this.closing.as_mut() {
            ready!(closing.as_mut().poll(cx));
            this.closing = None;
        }
        Poll::Ready(Ok(()))
    }
}

pub(super) fn open(
    config: &AttestedWorkerConfig,
    channel: &Channel,
    context: &RealtimeContext,
    url: &str,
) -> RealtimeWebSocket {
    // This template carries fixed routing/configuration metadata only. Each
    // actual queued send binds its active source/context/descriptor separately.
    let mut template = super::receipt::realtime_receipt_request(context, &context.start.request_id);
    template.public_contract = context.start.public_contract.clone();
    template.wire.upstream_headers = context.start.upstream_headers.clone();
    let turn_facts = context.turn_facts.clone();
    let transport_turn_id = context.transport_turn_id.clone();
    let connection_metrics = context.connection_metrics.clone();
    let upstream_quota_windows = context.upstream_quota_windows.clone();
    let credential = context.credential.clone();
    let route = context.upstream_route.clone();
    let config = config.clone();
    let channel = channel.clone();
    let url = crate::infrastructure::provider::endpoints::credential_url(
        &context.credential,
        context.start.request_fingerprint.as_ref(),
        AuxiliaryOperation::ResponsesHttp,
    )
    .unwrap_or_else(|_| url.replacen("wss://", "https://", 1));
    let capacity = crate::domain::worker_runtime_policy::current()
        .expect("runtime policy remains installed")
        .document
        .retry
        .upstream_signal_pending_reports;
    let (sender, mut outgoing) = mpsc::channel::<HttpTurnMessage>(capacity);
    let (incoming_sender, incoming) = mpsc::channel(capacity);
    let task = tokio::spawn(async move {
        while let Some(HttpTurnMessage {
            body,
            close,
            request,
        }) = outgoing.recv().await
        {
            if close {
                return;
            }
            let Some(text) = body else {
                continue;
            };
            let Some(mut request) = request else {
                return;
            };
            let recorder = request.observed_upstream.recorder().clone();
            // Each HTTP turn opens its own route; an earlier WS sample is not
            // evidence about this request, including when opening it fails.
            *connection_metrics.lock().unwrap_or_else(|p| p.into_inner()) = Default::default();
            let result = async {
                let frame_output = crate::infrastructure::compatibility::invoke_pinned_typed_owned::<
                    WsFrame,
                >(
                    &request.pinned_configuration()?,
                    WsFrameInput::ToHttpBody { message: text },
                )?;
                let body = match frame_output {
                    WsFrameOutput::Body { body } => {
                        if body.skeleton() == "null" {
                            return Ok(());
                        }
                        body
                    }
                    WsFrameOutput::OptionalBody { body } => {
                        let Some(body) = body.filter(|body| body.skeleton() != "null") else {
                            return Ok(());
                        };
                        body
                    }
                    _ => {
                        return Err(AttestedWorkerError::runtime_message(
                            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketEventJsonInvalid,
                            "convert Responses WebSocket frame to HTTP body",
                            "ws.frame(to_http_body) returned an unexpected output variant",
                        ));
                    }
                };
                let selectors = primerouter_public_api::RequestJson::parse_source(&body).map_err(|error|
                    AttestedWorkerError::runtime(AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketEventJsonInvalid,
                        "decode subscription HTTP request selectors", error))?;
                super::responses_turn::validate_realtime_body_model_json(&selectors, request.model())?;
                request.client_response_stream = true;
                request.wire.body_json = Some(body.clone());
                crate::infrastructure::compat_session::on_attempt_failed_before_retry(
                    &request,
                    TargetTransportKind::WebSocket,
                    None,
                    "websocket_http_fallback",
                );
                let compiled =
                    crate::infrastructure::provider::dispatch::compile_upstream_request_with_body(
                        &config,
                        &channel,
                        &credential,
                        &mut request,
                        TargetTransportKind::Http,
                        true,
                        false,
                        Some(url.clone()),
                        None,
                        Some(body),
                    )
                    .await?;
                // NetworkContext reads this through an Arc. Freeze the same
                // already-bound turn ID, not the session's later mutable ID.
                let network_turn_id = Arc::new(std::sync::Mutex::new(request.request_id().to_string()));
                let client = crate::infrastructure::completion::transport::prepare_client(
                    &config, channel.clone(), route.clone(), &credential, &request,
                    crate::domain::upstream_signal::UpstreamRequestPurpose::UserRequest,
                )?.with_network_turn_source(network_turn_id.clone());
                let mut response = crate::infrastructure::provider::openai::service::post_chatgpt_codex_json_stream_with_url(
                    &client, &credential, "ChatGPT Codex Responses", &url, &compiled, &request).await?;
                if !response.quota_windows.is_empty() {
                    *upstream_quota_windows.lock().await = response.quota_windows.clone();
                }
                *connection_metrics.lock().unwrap_or_else(|p| p.into_inner()) = response.latency.clone();
                let raw_observed_at_transport = response.raw_observed_at_transport;
                let pinned = request.pinned_configuration()?;
                // Share bounded SSE framing, including CR/LF, multiline data,
                // UTF-8 chunk splits and the final event at EOF.
                let sse = response.content_type.as_deref()
                    .is_some_and(|content_type| content_type.to_ascii_lowercase().contains("text/event-stream"));
                let mut decoder = crate::domain::upstream_signal::UpstreamSignalDecoder::new(sse, false);
                let idle = Duration::from_millis(crate::domain::worker_runtime_policy::current()?.document.codex_responses_websocket.read_timeout_ms);
                loop {
                    let chunk = match tokio::time::timeout(idle, response.chunks.next()).await {
                        Ok(Some(chunk)) => Some(chunk?),
                        Ok(None) => None,
                        Err(_) => {
                            let error = AttestedWorkerError::upstream_response_failure_message(
                                AttestedWorkerRuntimeStatus::CompletionUpstreamStreamIdleTimedOut,
                                "subscription HTTP stream", "upstream stream exceeded the existing WS read idle deadline");
                            request.observed_upstream.transport_failure(&error);
                            return Err(error);
                        }
                    };
                    let at_eof = chunk.is_none();
                    let events = match chunk {
                        Some(chunk) => decoder.push(&chunk),
                        None => decoder.finish(),
                    };
                    // Observe the whole received batch before any bounded queue
                    // write can suspend delivery or race with buyer cancellation.
                    let mut observed_events = Vec::with_capacity(events.len());
                    for value in events {
                        let observed = if raw_observed_at_transport {
                            crate::infrastructure::provider::error_identity::observe_frame(
                                &pinned,
                                crate::domain::error_classifier::ObservationProtocol::Responses,
                                &value.to_string(),
                            )?
                        } else {
                            crate::infrastructure::provider::error_identity::observe_frame(
                                &request,
                                crate::domain::error_classifier::ObservationProtocol::Responses,
                                &value.to_string(),
                            )?
                        };
                        observed_events.push((value, observed));
                    }
                    if decoder.has_invalid_event() {
                        return Err(AttestedWorkerError::runtime_message(
                            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketEventJsonInvalid,
                            "forward subscription HTTP turn",
                            "upstream SSE event is invalid or exceeds its configured buffer",
                        ));
                    }
                    let mut terminal = false;
                    for (value, observed) in observed_events {
                        if !observed.valid {
                            return Err(AttestedWorkerError::runtime_message(
                                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketEventJsonInvalid,
                                "forward subscription HTTP turn", "upstream SSE data is not a valid Responses event",
                            ));
                        }
                        terminal |= observed.terminal.is_some();
                        if observed.done { continue; }
                        let frame_output = crate::infrastructure::compatibility::invoke_pinned_typed_owned::<
                            WsFrame,
                        >(
                            &pinned,
                            WsFrameInput::FromHttpEvent { event: value },
                        )?;
                        let event = match frame_output {
                            WsFrameOutput::Event { event } => {
                                let Some(event) = event else {
                                    continue;
                                };
                                event
                            }
                            _ => {
                                return Err(AttestedWorkerError::runtime_message(
                                    AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketEventJsonInvalid,
                                    "forward subscription HTTP turn",
                                    "ws.frame(from_http_event) returned an unexpected output variant",
                                ));
                            }
                        };
                        if incoming_sender.send(Ok(Message::Text(event.to_string()))).await.is_err() {
                            return Ok(());
                        }
                    }
                    if terminal {
                        // Completion is authoritative. Do not wait for (or fail
                        // because of) a later EOF on an already completed answer.
                        return Ok(());
                    }
                    if at_eof {
                        return Err(AttestedWorkerError::upstream_transport(
                            "subscription HTTP stream",
                            primerouter_transport::error::TransportError::new(
                                primerouter_transport::error::TransportErrorCode::RawHttp1BodyClosedEarly,
                                "upstream stream ended before a legal Responses terminal event",
                            ),
                        ));
                    }
                }
            }.await;
            if let Err(error) = result {
                let error_quota_windows = ErrorClassifier::quota_windows_from_worker_error(&error);
                if !error_quota_windows.is_empty() {
                    *upstream_quota_windows.lock().await = error_quota_windows;
                }
                recorder.record_upstream_failure(&error);
                // Preserve the structured AttestedWorkerError inside io::Error so
                // upstream.rs recovers its exact HTTP status, classification, and
                // quota signals instead of treating 4xx/429 as a blind WS I/O error.
                let _ = incoming_sender
                    .send(Err(Error::Io(std::io::Error::other(error))))
                    .await;
                return;
            }
        }
    });
    let body_sender = HttpBodySender {
        sender,
        request_template: template,
        active_source: context.current_responses_source_request.clone(),
        transport_turn_id,
        turn_facts,
    };
    RealtimeWebSocket {
        attachment: None,
        http_body_sender: Some(body_sender.clone()),
        socket: Box::pin(HttpResponsesSocket {
            body_sender,
            incoming: ReceiverStream::new(incoming),
            permit: None,
            reserving: None,
            task: Some(task),
            closing: None,
        }),
    }
}
