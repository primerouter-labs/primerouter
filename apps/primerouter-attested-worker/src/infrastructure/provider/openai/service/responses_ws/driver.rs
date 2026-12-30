use super::UpstreamWebSocket;
use super::responses_ws_transport_error;
use crate::domain::error::AttestedWorkerRuntimeStatus;
use crate::domain::outbound_observation::OutboundObservation;
use crate::infrastructure::provider::error_identity::{EventObservation, observe_frame_with_facts};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use primerouter_error_contract::ErrorCause;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::{Error, Message};

struct TurnObservation {
    request_id: String,
    facts: Option<OutboundObservation>,
}

enum SendBody {
    Message(Message),
    SourceText(primerouter_compat_contract::source::SourceText),
}

struct SendCommand {
    body: SendBody,
    result: oneshot::Sender<Result<(), Error>>,
    observation: Option<TurnObservation>,
    tap: Option<crate::ports::execution_tap::Tap>,
}

struct ObservedMessage {
    message: Message,
    observation: Option<EventObservation>,
}

const OUTBOUND_MESSAGES_CHANNEL_CAPACITY: usize = 256;

/// Own socket I/O independently of response conversion and downstream delivery.
/// The actor also runs while the authenticated connection is idle in its pool.
pub(super) struct ResponsesWebSocketIo {
    commands: mpsc::UnboundedSender<SendCommand>,
    messages: mpsc::Receiver<Result<ObservedMessage, Error>>,
    next_observation: Option<TurnObservation>,
    next_tap: Option<crate::ports::execution_tap::Tap>,
    last_observation: Option<EventObservation>,
    pending_send: Option<oneshot::Receiver<Result<(), Error>>>,
    closing: bool,
    task: tokio::task::JoinHandle<()>,
}

impl ResponsesWebSocketIo {
    pub(super) fn new(
        mut socket: UpstreamWebSocket,
        connection_id: String,
        proxy: Option<String>,
    ) -> Self {
        let (commands, mut inbound) = mpsc::unbounded_channel::<SendCommand>();
        let (outbound, messages) = mpsc::channel(OUTBOUND_MESSAGES_CHANNEL_CAPACITY);
        let task = tokio::spawn(async move {
            let mut observation: Option<TurnObservation> = None;
            let mut tap: Option<crate::ports::execution_tap::Tap> = None;
            let mut last_request_id = None;
            let mut ping_count = 0u64;
            let mut pong_count = 0u64;
            loop {
                tokio::select! {
                    command = inbound.recv() => {
                        let Some(command) = command else { break };
                        if let Some(facts) = command.observation {
                            last_request_id = Some(facts.request_id.clone());
                            observation = Some(facts);
                        }
                        if let Some(next_tap) = command.tap {
                            tap = Some(next_tap);
                        }
                        let result = match command.body {
                            SendBody::Message(message) => {
                                if let Some(tap) = &tap {
                                    tap.websocket_message("worker", &message);
                                }
                                socket.send(message).await
                            },
                            SendBody::SourceText(text) => {
                                if let Some(tap) = &tap {
                                    tap.websocket_source_sent(&text);
                                }
                                let body = crate::infrastructure::http_transport::request_body_from_source(&text);
                                primerouter_transport::websocket::send_body_on_stream(&mut socket, &body).await
                            },
                        };
                        let failed = result.is_err();
                        if let Err(error) = &result {
                            tracing::info!(observation = "websocket.terminal", %connection_id, ping_count, pong_count,
                                    request_id = ?observation.as_ref().map(|observation| observation.request_id.as_str()), last_request_id = ?last_request_id,
                                operation = "write", %error, "Upstream WebSocket I/O ended");
                            record_failure(&mut observation, proxy.as_deref(), AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteFailed, error.to_string());
                        }
                        let _ = command.result.send(result);
                        if failed { break }
                    }
                    message = socket.next() => {
                        if let (Some(tap), Some(Ok(message))) = (&tap, &message) {
                            tap.websocket_message("upstream", message);
                        }
                        match message {
                            Some(Ok(Message::Ping(payload))) => {
                                ping_count += 1;
                                let pong = Message::Pong(payload);
                                if let Some(tap) = &tap {
                                    tap.websocket_message("worker", &pong);
                                }
                                if let Err(error) = socket.send(pong).await {
                                    tracing::info!(observation = "websocket.terminal", %connection_id, ping_count, pong_count,
                                    request_id = ?observation.as_ref().map(|observation| observation.request_id.as_str()), last_request_id = ?last_request_id,
                                        operation = "pong", %error, "Upstream WebSocket I/O ended");
                                    record_failure(&mut observation, proxy.as_deref(), AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteFailed, error.to_string());
                                    drop(inbound);
                                    let _ = outbound.send(Err(error)).await;
                                    break;
                                }
                                pong_count += 1;
                            }
                            Some(Ok(message)) => {
                                let facts_ref = observation
                                    .as_ref()
                                    .and_then(|observation| observation.facts.as_ref());
                                let observed = match &message {
                                    Message::Text(text) => Some(observe_frame_with_facts(
                                        facts_ref,
                                        crate::domain::error_classifier::ObservationProtocol::Responses,
                                        text,
                                    )),
                                    Message::Binary(bytes) => std::str::from_utf8(bytes)
                                        .ok()
                                        .map(|text| {
                                            observe_frame_with_facts(
                                                facts_ref,
                                                crate::domain::error_classifier::ObservationProtocol::Responses,
                                                text,
                                            )
                                        }),
                                    _ => None,
                                };
                                if observed.as_ref().is_some_and(|event| event.terminal.is_some()) {
                                    // Later idle connection closure cannot change a completed turn.
                                    observation = None;
                                }
                                let closed = matches!(message, Message::Close(_));
                                if let Message::Close(frame) = &message {
                                    tracing::info!(observation = "websocket.terminal", %connection_id, ping_count, pong_count,
                                    request_id = ?observation.as_ref().map(|observation| observation.request_id.as_str()), last_request_id = ?last_request_id,
                                        close_code = ?frame.as_ref().map(|frame| u16::from(frame.code)),
                                        close_reason = ?frame.as_ref().map(|frame| frame.reason.as_ref()),
                                        "Upstream WebSocket Close received");
                                    let reason = match frame {
                                        Some(frame) => format!("upstream websocket close: code={} reason={:?}", u16::from(frame.code), frame.reason),
                                        None => "upstream websocket close: no code or reason".into(),
                                    };
                                    if let Some(error) = crate::infrastructure::upstream_websocket::service_restart(frame.as_ref()) {
                                        if let Some(observation) = observation.take()
                                            && let Some(facts) = observation.facts
                                        {
                                            facts.recorder().record_upstream_failure(&error);
                                        }
                                    } else {
                                        record_failure(&mut observation, proxy.as_deref(), AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketStreamClosed, reason);
                                    }
                                }
                                if closed {
                                    drop(inbound);
                                    let _ = outbound.send(Ok(ObservedMessage { message, observation: observed })).await;
                                    break;
                                }
                                if outbound.send(Ok(ObservedMessage { message, observation: observed })).await.is_err() { break }
                            }
                            Some(Err(error)) => {
                                tracing::info!(observation = "websocket.terminal", %connection_id, ping_count, pong_count,
                                    request_id = ?observation.as_ref().map(|observation| observation.request_id.as_str()), last_request_id = ?last_request_id,
                                    operation = "read", %error, "Upstream WebSocket I/O ended");
                                record_failure(&mut observation, proxy.as_deref(), AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketReadFailed, error.to_string());
                                drop(inbound);
                                let _ = outbound.send(Err(error)).await;
                                break;
                            }
                            None => {
                                tracing::info!(observation = "websocket.terminal", %connection_id, ping_count, pong_count,
                                    request_id = ?observation.as_ref().map(|observation| observation.request_id.as_str()), last_request_id = ?last_request_id,
                                    "Upstream WebSocket ended without a Close frame");
                                record_failure(&mut observation, proxy.as_deref(), AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketStreamClosed,
                                    "upstream websocket stream ended without a close frame".into());
                                break;
                            }
                        }
                    }
                }
            }
        });
        Self {
            commands,
            messages,
            next_observation: None,
            next_tap: None,
            last_observation: None,
            pending_send: None,
            closing: false,
            task,
        }
    }

    pub(super) fn bind_observation(
        &mut self,
        facts: OutboundObservation,
        request_id: String,
        tap: crate::ports::execution_tap::Tap,
    ) {
        self.next_tap = Some(tap);
        self.next_observation = Some(TurnObservation {
            request_id,
            facts: Some(facts),
        });
    }

    pub(super) fn bind_preparation_observation(
        &mut self,
        request_id: String,
        tap: crate::ports::execution_tap::Tap,
    ) {
        self.next_tap = Some(tap);
        self.next_observation = Some(TurnObservation {
            request_id,
            facts: None,
        });
    }

    pub(super) async fn send_shared_text(
        &mut self,
        text: primerouter_compat_contract::source::SourceText,
    ) -> Result<(), Error> {
        futures_util::future::poll_fn(|cx| self.poll_written(cx)).await?;
        let (result, receiver) = oneshot::channel();
        self.commands
            .send(SendCommand {
                body: SendBody::SourceText(text),
                result,
                observation: self.next_observation.take(),
                tap: self.next_tap.take(),
            })
            .map_err(|_| Error::ConnectionClosed)?;
        receiver.await.unwrap_or(Err(Error::ConnectionClosed))
    }

    pub(super) fn take_observation(&mut self) -> Option<EventObservation> {
        self.last_observation.take()
    }

    pub(super) fn is_closed(&self) -> bool {
        self.commands.is_closed()
    }

    fn poll_written(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        let Some(result) = self.pending_send.as_mut() else {
            return Poll::Ready(Ok(()));
        };
        let result = ready!(Pin::new(result).poll(cx));
        self.pending_send = None;
        Poll::Ready(result.unwrap_or(Err(Error::ConnectionClosed)))
    }
}

fn record_failure(
    observation: &mut Option<TurnObservation>,
    proxy: Option<&str>,
    status: AttestedWorkerRuntimeStatus,
    reason: String,
) {
    if let Some(observation) = observation.take()
        && let Some(facts) = observation.facts
    {
        let error = responses_ws_transport_error(proxy, status, ErrorCause::message(reason));
        facts.recorder().record_upstream_failure(&error);
    }
}

impl Stream for ResponsesWebSocketIo {
    type Item = Result<Message, Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        match ready!(this.messages.poll_recv(cx)) {
            Some(Ok(event)) => {
                this.last_observation = event.observation;
                Poll::Ready(Some(Ok(event.message)))
            }
            Some(Err(error)) => Poll::Ready(Some(Err(error))),
            None => Poll::Ready(None),
        }
    }
}

impl Sink<Message> for ResponsesWebSocketIo {
    type Error = Error;

    fn poll_ready(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        let this = self.get_mut();
        ready!(this.poll_written(cx))?;
        Poll::Ready(if this.commands.is_closed() {
            Err(Error::ConnectionClosed)
        } else {
            Ok(())
        })
    }

    fn start_send(self: Pin<&mut Self>, message: Message) -> Result<(), Error> {
        let this = self.get_mut();
        let (result, receiver) = oneshot::channel();
        this.commands
            .send(SendCommand {
                body: SendBody::Message(message),
                result,
                observation: this.next_observation.take(),
                tap: this.next_tap.take(),
            })
            .map_err(|_| Error::ConnectionClosed)?;
        this.pending_send = Some(receiver);
        Ok(())
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        self.get_mut().poll_written(cx)
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        ready!(self.as_mut().poll_flush(cx))?;
        if !self.closing {
            self.closing = true;
            self.as_mut().start_send(Message::Close(None))?;
        }
        self.poll_flush(cx)
    }
}

impl Drop for ResponsesWebSocketIo {
    fn drop(&mut self) {
        self.task.abort();
    }
}
