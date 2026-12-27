use crate::application::config::AttestedWorkerConfig;
use crate::domain::credential::{StoredPartnerCredential, sha256_hex};
use crate::domain::enclave_attested_worker::EnclaveAttestedWorker;
use crate::infrastructure::provider::fingerprint::openai_platform;

use crate::domain::error_classifier::{
    ClassifiedFailure, ErrorClassifier, FailureDisposition, HttpFailureContext,
    QuotaWindowSnapshot, StreamEventFailureContext, UpstreamFailureDecision, UpstreamProtocol,
    extract_quota_windows_from_headers, now_unix_millis_best_effort,
};
use crate::infrastructure::provider::failure_funnel;
use crate::ports::account_status::{
    PartnerLlmAccountStatusCommand, SharedPartnerLlmAccountStatusReporter,
};
use crate::ports::completion::SharedCompletionUpstreamPort;
use crate::ports::credential::{PartnerCredentialRepository, SharedPartnerCredentialRepository};
use crate::ports::moderation::SharedModerationResultReporter;
use crate::ports::realtime::{
    EncryptedRealtimeFrame, RealtimeFrameKind, RealtimeInbound, RealtimeOutbound,
    RealtimeSessionExecutor,
};
use futures_util::{Sink, SinkExt, StreamExt};
use primerouter_compat_contract::source::SourceText;
use primerouter_transport::websocket::send_ping_and_wait_for_pong;
use primerouter_trust::crypto::NoiseSession;
use primerouter_trust::{UsageReceiptLatencyMetrics, UsageReceiptTransport, WireNoisePayload};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tonic::transport::Channel;

use crate::domain::account_status::AccountSuccessScope;
use crate::domain::error::{AttestedWorkerApiStatus, AttestedWorkerError, AttestedWorkerResult};
use crate::domain::realtime::{
    BoundRealtimeRequest, RealtimeActiveRequest, RealtimeTurnQueue, RealtimeTurnRequestId,
};
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;

const OPENAI_RESPONSES_WS_UPSTREAM_NAME: &str = "OpenAI responses websocket";
const CHATGPT_CODEX_RESPONSES_WS_UPSTREAM_NAME: &str = "ChatGPT Codex responses websocket";
type RealtimeResult<T> = AttestedWorkerResult<T>;
trait RealtimeSocket:
    futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
    + futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error>
    + Send
    + Unpin
{
}
impl<T> RealtimeSocket for T where
    T: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error>
        + Send
        + Unpin
{
}
type RealtimeSocketStream = std::pin::Pin<Box<dyn RealtimeSocket>>;
struct RealtimeWebSocket {
    socket: RealtimeSocketStream,
    http_body_sender: Option<responses_http::HttpBodySender>,
    attachment: Option<
        tokio::sync::watch::Receiver<primerouter_transport::grpc::resumable::AttachmentState>,
    >,
}
struct RealtimeWebSocketWrite {
    sink: futures_util::stream::SplitSink<RealtimeSocketStream, Message>,
    http_body_sender: Option<responses_http::HttpBodySender>,
    attachment: Option<
        tokio::sync::watch::Receiver<primerouter_transport::grpc::resumable::AttachmentState>,
    >,
}
type RealtimeWebSocketRead = futures_util::stream::SplitStream<RealtimeSocketStream>;
impl RealtimeWebSocket {
    fn split(self) -> (RealtimeWebSocketWrite, RealtimeWebSocketRead) {
        let (sink, read) = self.socket.split();
        (
            RealtimeWebSocketWrite {
                sink,
                http_body_sender: self.http_body_sender,
                attachment: self.attachment,
            },
            read,
        )
    }
}
impl RealtimeWebSocketWrite {
    fn available_for_new_request(&self) -> bool {
        self.attachment.as_ref().is_none_or(|state| {
            state.has_changed().is_ok()
                && *state.borrow()
                    == primerouter_transport::grpc::resumable::AttachmentState::Attached
        })
    }
    async fn send_body(
        &mut self,
        body: primerouter_compat_contract::source::SourceText,
    ) -> Result<(), tokio_tungstenite::tungstenite::Error> {
        if let Some(sender) = &self.http_body_sender {
            sender.send_body(body).await
        } else {
            primerouter_transport::websocket::send_body_on_sink(
                &mut self.sink,
                &crate::infrastructure::http_transport::request_body_from_source(&body),
            )
            .await
        }
    }
}
impl Sink<Message> for RealtimeWebSocketWrite {
    type Error = tokio_tungstenite::tungstenite::Error;
    fn poll_ready(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        std::pin::Pin::new(&mut self.get_mut().sink).poll_ready(cx)
    }
    fn start_send(self: std::pin::Pin<&mut Self>, item: Message) -> Result<(), Self::Error> {
        std::pin::Pin::new(&mut self.get_mut().sink).start_send(item)
    }
    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        std::pin::Pin::new(&mut self.get_mut().sink).poll_flush(cx)
    }
    fn poll_close(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        std::pin::Pin::new(&mut self.get_mut().sink).poll_close(cx)
    }
}

mod attachment;
mod client;
mod content_transfer;
mod context;
mod errors;
mod frames;
mod heartbeat;
mod preparation;
mod progress;
mod receipt;
mod replay;
mod responses_http;
pub(crate) mod responses_turn;
mod session;
mod transport;
mod turn_delivery;
mod turn_recovery;
mod upstream;

use self::context::*;
use self::errors::*;
use self::frames::*;
use self::receipt::*;
use self::replay::*;
use self::responses_turn::*;
use self::session::*;
use self::transport::*;
use self::turn_delivery::*;
use self::turn_recovery::*;

#[derive(Clone)]
struct RealtimeSender {
    execution: Arc<attachment::Execution>,
}

impl RealtimeSender {
    async fn send(
        &self,
        frame: Result<EncryptedRealtimeFrame, AttestedWorkerError>,
    ) -> AttestedWorkerResult<()> {
        self.execution.send(frame?).await
    }
}

#[derive(Clone)]
pub(crate) struct AttestedWorkerRealtimeSessionAdapter {
    config: AttestedWorkerConfig,
    executions: Arc<Mutex<BTreeMap<String, Arc<attachment::Execution>>>>,
    relay_channel: Channel,
    status_reporter: SharedPartnerLlmAccountStatusReporter,
    completion_upstream: SharedCompletionUpstreamPort,
    moderation_reporter: SharedModerationResultReporter,
}

impl AttestedWorkerRealtimeSessionAdapter {
    pub(crate) fn new(
        config: AttestedWorkerConfig,
        relay_channel: Channel,
        status_reporter: SharedPartnerLlmAccountStatusReporter,
        completion_upstream: SharedCompletionUpstreamPort,
        moderation_reporter: SharedModerationResultReporter,
    ) -> Self {
        Self {
            config,
            executions: Default::default(),
            relay_channel,
            status_reporter,
            completion_upstream,
            moderation_reporter,
        }
    }
}

impl RealtimeSessionExecutor for AttestedWorkerRealtimeSessionAdapter {
    fn execute(
        &self,
        enclave_attested_worker: EnclaveAttestedWorker,
        partner_credentials: SharedPartnerCredentialRepository,
        inbound: Box<dyn RealtimeInbound>,
        outbound: Arc<dyn RealtimeOutbound>,
        lease: crate::domain::lifecycle::Lease,
    ) -> crate::ports::realtime::RealtimeFuture<'_, ()> {
        Box::pin(self.attach(
            enclave_attested_worker,
            partner_credentials,
            inbound,
            outbound,
            lease,
        ))
    }
}
