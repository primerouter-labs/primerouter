//! Client/Relay delivery recovery. Noise and provider protocol handling stay in application code.
use super::*;
use crate::domain::error_codes;
use primerouter_error_contract::ApiStatus;
use crate::infrastructure::relay::{
    grpc_transport_evidence, is_grpc_transport_status, relay_grpc_status_error,
};
use crate::ports::provider_api::{
    CompletionCancellation, CompletionRelayStream, RelayCompletionFrameRead,
};
use primerouter_proto::relay_user::user_realtime_service_client::UserRealtimeServiceClient;
use primerouter_proto::relay_user::{
    UserCompletionCancel, UserCompletionHeartbeat, UserCompletionReady, UserCompletionResponseAck,
    UserCompletionResume,
};
use primerouter_transport::grpc::metadata::{
    RemoteGrpcBizError, insert_optional_ascii_metadata, w3c_traceparent_from_uuid_v7,
};
use primerouter_transport::grpc::stream::{BlockingReceiver, inbound_channel};
use prost::Message;
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc as async_mpsc, oneshot};
use tokio_stream::wrappers::ReceiverStream;

const INITIAL_TIMEOUT: Duration = Duration::from_secs(30);
const UPLOAD_STALL: Duration = Duration::from_secs(35);
const DEFAULT_RECOVERY: Duration = Duration::from_secs(60);
const DEFAULT_LOCAL_UPLOAD_BYTES: usize = 16 * 1024 * 1024;

struct Delivery {
    sequence: u64,
    frame: UserCompletionRelayFrame,
}
struct Command {
    frame: UserCompletionClientFrame,
    accepted: oneshot::Sender<UserClientResult<()>>,
}

#[derive(Default)]
struct Shared {
    cancelled: AtomicBool,
    recovering: AtomicBool,
    negotiated: AtomicBool,
    remote_ended: AtomicBool,
    consumed: AtomicU64,
    error: Mutex<Option<UserClientError>>,
}

pub(in crate::infrastructure) struct RecoveryStream {
    runtime: &'static tokio::runtime::Runtime,
    outbound: async_mpsc::Sender<Command>,
    inbound: BlockingReceiver<Delivery>,
    shared: Arc<Shared>,
}

pub(super) fn open(
    config: &ClientServiceConfig,
    start: RelayCompletionFrame,
    cancellation: Option<Arc<dyn CompletionCancellation>>,
) -> UserClientResult<(RelayCompletionStream, Vec<RelayCompletionFrame>)> {
    start.validate_outbound()?;
    let stream = open_wire(config, start.into_grpc(), cancellation)?;
    let mut first = Vec::new();
    loop {
        match stream.recv_frame_or_timeout(INITIAL_TIMEOUT)? {
            RelayCompletionFrameRead::Frame(frame) => {
                if frame.kind == RelayCompletionFrameKind::Error {
                    return Err(frame_error(&frame));
                }
                first.push(frame);
                break;
            }
            RelayCompletionFrameRead::Timeout
                if stream.shared.negotiated.load(Ordering::Acquire) =>
            {
                continue;
            }
            RelayCompletionFrameRead::Timeout => {
                return Err(UserClientError::new(
                    UserClientApiStatus::CompletionInitialFramesTimedOut,
                    "completion Noise response handshake did not arrive within the initial deadline",
                ));
            }
            RelayCompletionFrameRead::Closed => return Err(stream.closed_error()),
        }
    }
    while let Ok(delivery) = stream.inbound.try_recv() {
        first.push(RelayCompletionFrame::from_grpc(stream.consume(delivery)));
    }
    Ok((RelayCompletionStream::new(Box::new(stream)), first))
}

pub(in crate::infrastructure) fn open_wire(
    config: &ClientServiceConfig,
    mut start: UserCompletionClientFrame,
    cancellation: Option<Arc<dyn CompletionCancellation>>,
) -> UserClientResult<RecoveryStream> {
    let runtime = primerouter_transport::grpc::channel::transport_runtime().map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::CompletionRuntimeInitializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let shared = Arc::new(Shared::default());
    let (sender, inbound) = inbound_channel(runtime);
    let (outbound, commands) = async_mpsc::channel(64);
    let traceparent = w3c_traceparent_from_uuid_v7(&start.request_id).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::CompletionTraceparentConstructionFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let secret = rand::random::<[u8; 32]>();
    if let Some(user_completion_client_frame::Frame::SessionStart(ref mut value)) = start.frame {
        value.recovery_version = 1;
        value.recovery_secret = secret.to_vec();
    }
    let mut driver = Driver::new(
        config,
        start,
        secret,
        traceparent,
        sender,
        commands,
        shared.clone(),
        cancellation,
    );
    runtime.spawn(async move {
        if let Err(error) = driver.run().await {
            tracing::warn!(
                request_id = %driver.start.request_id,
                epoch = driver.epoch,
                attempts = driver.attempts,
                error_code = error.error_code(),
                diagnostic = %error.diagnostic_evidence(),
                "completion_recovery_failed"
            );
            *driver.shared.error.lock().unwrap_or_else(|error| error.into_inner()) = Some(error.clone());
            if let Some(command) = driver.pending.take() { let _ = command.accepted.send(Err(error.clone())); }
            while let Ok(command) = driver.commands.try_recv() { let _ = command.accepted.send(Err(error.clone())); }
        }
    });
    Ok(RecoveryStream {
        runtime,
        outbound,
        inbound,
        shared,
    })
}

impl RecoveryStream {
    pub(in crate::infrastructure) fn send_wire(
        &self,
        frame: UserCompletionClientFrame,
    ) -> UserClientResult<()> {
        if let Some(error) = self
            .shared
            .error
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
        {
            return Err(error);
        }
        if self.shared.remote_ended.load(Ordering::Acquire) {
            return Err(terminal_upload_closed_error());
        }
        let (accepted, receipt) = oneshot::channel();
        self.runtime.block_on(async {
            self.outbound
                .send(Command { frame, accepted })
                .await
                .map_err(|_| self.closed_error())?;
            receipt.await.map_err(|_| self.closed_error())?
        })
    }

    pub(in crate::infrastructure) fn try_recv_wire(
        &self,
    ) -> Result<UserCompletionRelayFrame, mpsc::TryRecvError> {
        self.inbound
            .try_recv()
            .map(|delivery| self.consume(delivery))
    }

    pub(in crate::infrastructure) fn recv_wire(
        &self,
        wait: Duration,
    ) -> Result<UserCompletionRelayFrame, mpsc::RecvTimeoutError> {
        self.inbound
            .recv_timeout(wait)
            .map(|delivery| self.consume(delivery))
    }

    pub(in crate::infrastructure) fn terminal_error(&self) -> Option<UserClientError> {
        self.shared
            .error
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    pub(in crate::infrastructure) fn is_remote_ended(&self) -> bool {
        self.shared.remote_ended.load(Ordering::Acquire)
    }

    fn consume(&self, delivery: Delivery) -> UserCompletionRelayFrame {
        self.shared
            .consumed
            .store(delivery.sequence, Ordering::Release);
        delivery.frame
    }
    fn closed_error(&self) -> UserClientError {
        self.shared
            .error
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
            .unwrap_or_else(|| {
                UserClientError::new(
                    UserClientApiStatus::CompletionStreamClosed,
                    "completion recovery driver closed before a terminal result",
                )
            })
    }
}

impl Drop for RecoveryStream {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Ordering::Release);
    }
}

impl CompletionRelayStream for RecoveryStream {
    fn send_frame(&self, frame: RelayCompletionFrame) -> UserClientResult<()> {
        frame.validate_outbound()?;
        self.send_wire(frame.into_grpc())
    }

    // END finishes the body, not the duplex control path. ACKs, heartbeats and cancel remain available.
    fn close(&self) -> UserClientResult<()> {
        Ok(())
    }
    fn cancel(&self) {
        self.shared.cancelled.store(true, Ordering::Release);
    }
    fn is_recovering(&self) -> bool {
        self.shared.recovering.load(Ordering::Acquire)
    }

    fn recv_frame_or_timeout(&self, wait: Duration) -> UserClientResult<RelayCompletionFrameRead> {
        match self
            .inbound
            .recv_timeout(wait.max(Duration::from_millis(1)))
        {
            Ok(delivery) => Ok(RelayCompletionFrameRead::Frame(
                RelayCompletionFrame::from_grpc(self.consume(delivery)),
            )),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(RelayCompletionFrameRead::Timeout),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(error) = self
                    .shared
                    .error
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .clone()
                {
                    Err(error)
                } else {
                    Ok(RelayCompletionFrameRead::Closed)
                }
            }
        }
    }
}

struct Physical {
    outbound: async_mpsc::Sender<UserCompletionClientFrame>,
    inbound: tonic::Streaming<UserCompletionRelayFrame>,
    cancel: hyper::ext::H2RequestCancel,
    channel_generation: u64,
}
impl Drop for Physical {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

struct OpeningCancel {
    handle: Option<hyper::ext::H2RequestCancel>,
    target: String,
    generation: u64,
    shared: Arc<Shared>,
}
impl Drop for OpeningCancel {
    fn drop(&mut self) {
        if let Some(cancel) = self.handle.take() {
            cancel.cancel();
            if !self.shared.cancelled.load(Ordering::Acquire) {
                primerouter_transport::grpc::channel::retire_unresponsive(
                    &self.target,
                    self.generation,
                );
            }
        }
    }
}

struct Driver {
    target: String,
    realtime: bool,
    api_key: String,
    tee_profile: primerouter_trust::TeeProfile,
    traceparent: String,
    start: UserCompletionClientFrame,
    secret: [u8; 32],
    inbound: async_mpsc::Sender<Delivery>,
    commands: async_mpsc::Receiver<Command>,
    shared: Arc<Shared>,
    cancellation: Option<Arc<dyn CompletionCancellation>>,
    physical: Option<Physical>,
    pending: Option<Command>,
    upload: BTreeMap<u64, UserCompletionClientFrame>,
    upload_bytes: usize,
    produced: u64,
    sent: u64,
    ever_sent: u64,
    upload_ack: u64,
    seen_delivery: u64,
    ack_sent: u64,
    last_ack_at: Instant,
    controls: VecDeque<UserCompletionClientFrame>,
    ready: Option<UserCompletionReady>,
    attachment_ready: bool,
    epoch: u64,
    attempts: u32,
    consecutive_detaches: u32,
    reconnect_at: Instant,
    started: Instant,
    recovery_deadline: Option<Instant>,
    last_error: Option<UserClientError>,
    last_pong: Instant,
    last_ping: Instant,
    last_upload_progress: Instant,
    ping_nonce: u64,
    final_sequence: Option<u64>,
    terminal_payload: Option<u64>,
}

enum DriverEvent {
    Remote(Result<Option<UserCompletionRelayFrame>, tonic::Status>),
    Command(Option<Command>),
    Tick,
}

impl Driver {
    fn new(
        config: &ClientServiceConfig,
        start: UserCompletionClientFrame,
        secret: [u8; 32],
        traceparent: String,
        inbound: async_mpsc::Sender<Delivery>,
        commands: async_mpsc::Receiver<Command>,
        shared: Arc<Shared>,
        cancellation: Option<Arc<dyn CompletionCancellation>>,
    ) -> Self {
        let now = Instant::now();
        Self {
            target: config.relay_grpc_target.clone(),
            realtime: matches!(&start.frame, Some(user_completion_client_frame::Frame::SessionStart(value)) if value.realtime_start.is_some()),
            api_key: config.client_api_key.clone(),
            tee_profile: config.attestation_verifier.tee_profile(),
            traceparent,
            start,
            secret,
            inbound,
            commands,
            shared,
            cancellation,
            physical: None,
            pending: None,
            upload: BTreeMap::new(),
            upload_bytes: 0,
            produced: 0,
            sent: 0,
            ever_sent: 0,
            upload_ack: 0,
            seen_delivery: 0,
            ack_sent: 0,
            last_ack_at: now,
            controls: VecDeque::new(),
            ready: None,
            attachment_ready: false,
            epoch: 0,
            attempts: 0,
            consecutive_detaches: 0,
            reconnect_at: now,
            started: now,
            recovery_deadline: None,
            last_error: None,
            last_pong: now,
            last_ping: now,
            last_upload_progress: now,
            ping_nonce: 0,
            final_sequence: None,
            terminal_payload: None,
        }
    }

    async fn run(&mut self) -> UserClientResult<()> {
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            if self
                .final_sequence
                .is_some_and(|sequence| self.shared.consumed.load(Ordering::Acquire) >= sequence)
            {
                let closed = terminal_upload_closed_error();
                self.reject_pending_uploads(&closed);
                self.finish().await;
                return Ok(());
            }
            let terminal_owned = self.terminal_owned();
            if !terminal_owned {
                if let Some(error) = self
                    .cancellation
                    .as_ref()
                    .and_then(|signal| signal.cancellation_error())
                {
                    self.cancel().await;
                    return Err(error);
                }
                if self.shared.cancelled.load(Ordering::Acquire) || self.inbound.is_closed() {
                    self.cancel().await;
                    return Ok(());
                }
            }
            let deadline = self
                .recovery_deadline
                .unwrap_or(self.started + INITIAL_TIMEOUT);
            if (self.ready.is_none() || self.recovery_deadline.is_some())
                && Instant::now() >= deadline
            {
                let status = if self.ready.is_some() {
                    UserClientApiStatus::CompletionRecoveryExpired
                } else {
                    UserClientApiStatus::CompletionInitialFramesTimedOut
                };
                let last = self
                    .last_error
                    .as_ref()
                    .map(|error| {
                        format!(
                            "lastErrorCode={}; lastTransportEvidence={}",
                            error.error_code(),
                            error.diagnostic_evidence()
                        )
                    })
                    .unwrap_or_default();
                let error = UserClientError::new(
                    status,
                    format!(
                        "completion connection deadline exhausted; requestId={}; epoch={}; attempts={}; uploadAck={}; responseAck={}; {}",
                        self.start.request_id,
                        self.epoch,
                        self.attempts,
                        self.upload_ack,
                        self.shared.consumed.load(Ordering::Acquire),
                        last
                    ),
                );
                return Err(match self.last_error.take() {
                    Some(cause) => error.with_source(cause),
                    None => error,
                });
            }
            if self.physical.is_none() {
                if Instant::now() < self.reconnect_at {
                    tick.tick().await;
                    continue;
                }
                self.attempts += 1;
                let remaining = deadline.saturating_duration_since(Instant::now());
                let budget = if self.ready.is_some() && self.recovery_deadline.is_none() {
                    INITIAL_TIMEOUT
                } else {
                    remaining
                };
                let shared = self.shared.clone();
                let cancellation = self.cancellation.clone();
                let opened = tokio::select! {
                    result = tokio::time::timeout(budget.min(Duration::from_secs(10)), self.connect()) => Some(result),
                    _ = wait_for_cancellation(shared, cancellation), if !terminal_owned => None,
                };
                let Some(opened) = opened else {
                    self.cancel().await;
                    return match self
                        .cancellation
                        .as_ref()
                        .and_then(|signal| signal.cancellation_error())
                    {
                        Some(error) => Err(error),
                        None => Ok(()),
                    };
                };
                match opened {
                    Ok(Ok(physical)) => {
                        self.physical = Some(physical);
                        self.attachment_ready = false;
                        self.ack_sent = 0;
                        self.controls.clear();
                    }
                    Ok(Err(error)) if !retryable(&error) => return Err(error),
                    result => {
                        let error = match result {
                            Ok(Err(error)) => error,
                            _ => UserClientError::new(
                                UserClientApiStatus::CompletionGrpcConnectFailed,
                                "completion attachment opening timed out",
                            ),
                        };
                        self.disconnected(error, false);
                        continue;
                    }
                }
            }
            self.accept_pending()?;
            if let Err(error) = self.flush() {
                self.disconnected(error, false);
                continue;
            }
            let event = {
                let physical = self.physical.as_mut().expect("connected attachment");
                tokio::select! {
                    message = physical.inbound.message() => DriverEvent::Remote(message),
                    command = self.commands.recv(), if self.pending.is_none() && (!self.commands.is_closed() || !self.commands.is_empty()) => DriverEvent::Command(command),
                    _ = tick.tick() => DriverEvent::Tick,
                }
            };
            match event {
                DriverEvent::Command(Some(command)) => self.pending = Some(command),
                DriverEvent::Command(None) => {
                    if !self.terminal_owned() {
                        self.cancel().await;
                        return Ok(());
                    }
                }
                DriverEvent::Remote(Ok(Some(frame))) => self.receive(frame)?,
                DriverEvent::Remote(Ok(None)) => self.disconnected(
                    UserClientError::new(
                        UserClientApiStatus::CompletionInitialStreamDisconnected,
                        "completion attachment closed before acknowledged delivery",
                    ),
                    false,
                ),
                DriverEvent::Remote(Err(status)) => {
                    let error = attachment_error(status, "completion attachment failed");
                    if !retryable(&error) {
                        return Err(error);
                    }
                    self.disconnected(error, false);
                }
                DriverEvent::Tick => {
                    if self.attachment_ready {
                        let ready = self.ready.as_ref().expect("negotiated recovery");
                        if self.last_pong.elapsed()
                            >= Duration::from_millis(ready.heartbeat_timeout_millis)
                        {
                            self.disconnected(
                                UserClientError::new(
                                    UserClientApiStatus::CompletionGrpcConnectFailed,
                                    "request heartbeat acknowledgment timed out",
                                ),
                                true,
                            );
                            continue;
                        }
                        if self.last_ping.elapsed()
                            >= Duration::from_millis(ready.heartbeat_interval_millis)
                        {
                            self.ping_nonce += 1;
                            self.last_ping = Instant::now();
                            self.queue_control(user_completion_client_frame::Frame::Heartbeat(
                                UserCompletionHeartbeat {
                                    nonce: self.ping_nonce,
                                    reply: false,
                                },
                            ))?;
                        }
                        if self.produced > self.upload_ack
                            && !self.has_remote_terminal()
                            && self.last_upload_progress.elapsed() >= UPLOAD_STALL
                        {
                            self.disconnected(UserClientError::new(UserClientApiStatus::CompletionRequestBodySendTimedOut,
                                "encrypted upload received no cumulative acknowledgment for 35s"), true);
                        }
                    }
                }
            }
        }
    }

    async fn connect(&mut self) -> UserClientResult<Physical> {
        let tracked = primerouter_transport::grpc::channel::connect_tracked(self.target.clone())
            .await
            .map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::CompletionGrpcConnectFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?;
        let mut client = UserRealtimeServiceClient::new(tracked.channel);
        let (outbound, receiver) = async_mpsc::channel(64);
        let attachment_id = primerouter_trust::new_request_id();
        let first = if self.ready.is_some() {
            UserCompletionClientFrame {
                request_id: self.start.request_id.clone(),
                frame: Some(user_completion_client_frame::Frame::Resume(
                    UserCompletionResume {
                        recovery_secret: self.secret.to_vec(),
                        attachment_id,
                        received_response_sequence: self.shared.consumed.load(Ordering::Acquire),
                        realtime: self.realtime,
                    },
                )),
                ..Default::default()
            }
        } else {
            let mut start = self.start.clone();
            if let Some(user_completion_client_frame::Frame::SessionStart(ref mut value)) =
                start.frame
            {
                value.attachment_id = attachment_id;
            }
            start
        };
        outbound
            .try_send(first)
            .map_err(|_| protocol("new attachment cannot accept its first frame"))?;
        let mut request = tonic::Request::new(ReceiverStream::new(receiver));
        let cancel = hyper::ext::H2RequestCancel::new();
        let mut opening_cancel = OpeningCancel {
            handle: Some(cancel.clone()),
            target: self.target.clone(),
            generation: tracked.generation,
            shared: self.shared.clone(),
        };
        request.extensions_mut().insert(cancel.clone());
        insert_optional_ascii_metadata(&mut request, "user-api-key", &self.api_key);
        insert_optional_ascii_metadata(
            &mut request,
            "x-primerouter-tee-profile",
            self.tee_profile.as_wire_name(),
        );
        insert_optional_ascii_metadata(&mut request, "traceparent", &self.traceparent);
        let response = if self.realtime {
            client.recover_realtime(request).await
        } else {
            client.complete(request).await
        };
        let response = match response {
            Ok(response) => response,
            Err(error) => {
                cancel.cancel();
                if RemoteGrpcBizError::from_status(&error).is_none()
                    && is_grpc_transport_status(&error)
                {
                    primerouter_transport::grpc::channel::retire_unresponsive(
                        &self.target,
                        tracked.generation,
                    );
                }
                opening_cancel.handle.take();
                return Err(attachment_error(error, "opening completion attachment"));
            }
        };
        opening_cancel.handle.take();
        Ok(Physical {
            outbound,
            inbound: response.into_inner(),
            cancel,
            channel_generation: tracked.generation,
        })
    }

    fn accept_pending(&mut self) -> UserClientResult<()> {
        let Some(command) = self.pending.take() else {
            return Ok(());
        };
        if let Some(error) = self
            .shared
            .error
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
        {
            let _ = command.accepted.send(Err(error));
            return Ok(());
        }
        if self.has_remote_terminal() {
            let _ = command.accepted.send(Err(terminal_upload_closed_error()));
            return Ok(());
        }
        let limit = self
            .ready
            .as_ref()
            .map(|ready| ready.max_unacknowledged_upload_bytes as usize)
            .unwrap_or(DEFAULT_LOCAL_UPLOAD_BYTES);
        let bytes = command.frame.encoded_len();
        if bytes > limit {
            return Err(UserClientError::new(
                UserClientApiStatus::CompletionRecoveryBufferExceeded,
                "one encrypted upload frame exceeds the negotiated replay window",
            ));
        }
        if self.upload_bytes + bytes > limit {
            self.pending = Some(command);
            return Ok(());
        }
        if command.frame.sequence != self.produced + 1 {
            return Err(protocol("local upload sequence is not consecutive"));
        }
        self.produced = command.frame.sequence;
        if self.upload_ack + 1 == self.produced {
            self.last_upload_progress = Instant::now();
        }
        self.upload_bytes += bytes;
        self.upload.insert(command.frame.sequence, command.frame);
        let _ = command.accepted.send(Ok(()));
        Ok(())
    }

    fn flush(&mut self) -> UserClientResult<()> {
        if !self.attachment_ready {
            return Ok(());
        }
        let consumed = self.shared.consumed.load(Ordering::Acquire);
        if consumed > self.ack_sent
            && (consumed - self.ack_sent >= 16
                || self.last_ack_at.elapsed() >= Duration::from_millis(100))
        {
            self.queue_control(user_completion_client_frame::Frame::ResponseAck(
                UserCompletionResponseAck {
                    received_response_sequence: consumed,
                    terminal_received: false,
                },
            ))?;
            self.ack_sent = consumed;
            self.last_ack_at = Instant::now();
        }
        let Some(physical) = self.physical.as_ref() else {
            return Ok(());
        };
        while let Some(frame) = self.controls.pop_front() {
            match physical.outbound.try_send(frame) {
                Ok(()) => {}
                Err(async_mpsc::error::TrySendError::Full(frame)) => {
                    self.controls.push_front(frame);
                    return Ok(());
                }
                Err(async_mpsc::error::TrySendError::Closed(_)) => {
                    return Err(protocol_transport("completion control send queue closed"));
                }
            }
        }
        if self.has_remote_terminal() {
            return Ok(());
        }
        for (_, frame) in self.upload.range((self.sent + 1)..) {
            let mut frame = frame.clone();
            frame.connection_epoch = self.epoch;
            let sequence = frame.sequence;
            match physical.outbound.try_send(frame) {
                Ok(()) => {
                    self.sent = sequence;
                    self.ever_sent = self.ever_sent.max(sequence);
                }
                Err(async_mpsc::error::TrySendError::Full(_)) => break,
                Err(async_mpsc::error::TrySendError::Closed(_)) => {
                    return Err(protocol_transport(
                        "completion encrypted upload queue closed",
                    ));
                }
            }
        }
        Ok(())
    }

    fn receive(&mut self, frame: UserCompletionRelayFrame) -> UserClientResult<()> {
        if frame.request_id != self.start.request_id {
            return Err(protocol("response requestId changed across recovery"));
        }
        if let Some(user_completion_relay_frame::Frame::Ready(ready)) = frame.frame.as_ref() {
            let ready = *ready;
            if self.attachment_ready || frame.connection_epoch <= self.epoch || !valid_ready(&ready)
            {
                return Err(protocol("invalid recovery negotiation or connection epoch"));
            }
            self.epoch = frame.connection_epoch;
            self.attachment_ready = true;
            self.ready = Some(ready);
            self.shared.negotiated.store(true, Ordering::Release);
            self.confirm_upload(ready.accepted_upload_sequence)?;
            self.sent = self.upload_ack;
            self.last_pong = Instant::now();
            self.last_ping = Instant::now();
            tracing::info!(
                request_id = %self.start.request_id,
                epoch = self.epoch,
                resumed = ready.resumed,
                upload_ack = self.upload_ack,
                response_ack = self.shared.consumed.load(Ordering::Acquire),
                "completion_recovery_attached"
            );
            return Ok(());
        }
        if !self.attachment_ready || frame.connection_epoch != self.epoch {
            return Err(protocol(
                "data arrived without the active recovery attachment",
            ));
        }
        match frame.frame.as_ref() {
            Some(user_completion_relay_frame::Frame::UploadAck(ack)) => {
                self.confirm_upload(ack.accepted_upload_sequence)?
            }
            Some(user_completion_relay_frame::Frame::Heartbeat(heartbeat)) => {
                if heartbeat.reply {
                    if heartbeat.nonce > 0
                        && heartbeat.nonce <= self.ping_nonce
                        && heartbeat.nonce + 1 >= self.ping_nonce
                    {
                        self.last_pong = Instant::now();
                        if self.upload.is_empty() {
                            self.recovered();
                        }
                    }
                } else {
                    self.queue_control(user_completion_client_frame::Frame::Heartbeat(
                        UserCompletionHeartbeat {
                            nonce: heartbeat.nonce,
                            reply: true,
                        },
                    ))?;
                }
            }
            Some(user_completion_relay_frame::Frame::Detached(detached)) => {
                let reason = detached
                    .reason
                    .clone()
                    .ok_or_else(|| protocol("detachment did not include an error identity"))?;
                let identity = remote_error_from_frame(reason)
                    .map_err(|error| protocol(&error.to_string()))?;
                if !matches!(
                    identity.biz_code(),
                    error_codes::COMPLETION_REQUEST_BODY_START_TIMEOUT
                        | error_codes::COMPLETION_REQUEST_BODY_IDLE_TIMEOUT
                        | error_codes::COMPLETION_CLIENT_STREAM_DISCONNECTED
                        | error_codes::COMPLETION_HEARTBEAT_TIMED_OUT
                        | error_codes::CLIENT_STREAM_OUTBOUND_BACKPRESSURE_EXCEEDED
                ) {
                    return Err(UserClientError::from_relay_error(
                        Some(identity),
                        "Relay terminated the original request",
                    ));
                }
                self.disconnected(
                    UserClientError::from_relay_error(
                        Some(identity),
                        "Relay detached the unhealthy transport",
                    ),
                    false,
                );
            }
            Some(user_completion_relay_frame::Frame::End(end)) => {
                if end.final_response_sequence != self.seen_delivery {
                    return Err(protocol("terminal marker has missing delivery frames"));
                }
                self.final_sequence = Some(end.final_response_sequence);
                self.shared.remote_ended.store(true, Ordering::Release);
            }
            Some(user_completion_relay_frame::Frame::ResponseHandshake(_))
            | Some(user_completion_relay_frame::Frame::ResponseChunk(_))
            | Some(user_completion_relay_frame::Frame::Error(_))
            | Some(user_completion_relay_frame::Frame::Realtime(_)) => {
                if frame.delivery_sequence == 0 {
                    return Err(protocol("response delivery sequence is missing"));
                }
                if frame.delivery_sequence <= self.seen_delivery {
                    return Ok(());
                }
                if frame.delivery_sequence != self.seen_delivery + 1 {
                    return Err(protocol(&format!(
                        "response delivery contains a gap; expected={}; received={}",
                        self.seen_delivery + 1,
                        frame.delivery_sequence
                    )));
                }
                let sequence = frame.delivery_sequence;
                if let Some(user_completion_relay_frame::Frame::Error(_)) = &frame.frame {
                    self.terminal_payload = Some(sequence);
                    self.shared.remote_ended.store(true, Ordering::Release);
                    *self
                        .shared
                        .error
                        .lock()
                        .unwrap_or_else(|error| error.into_inner()) =
                        Some(frame_error(&RelayCompletionFrame::from_grpc(frame.clone())));
                } else if matches!(&frame.frame, Some(user_completion_relay_frame::Frame::ResponseChunk(value)) if !value.usage_receipt_json.is_empty())
                {
                    self.terminal_payload = Some(sequence);
                    self.shared.remote_ended.store(true, Ordering::Release);
                } else if matches!(&frame.frame, Some(user_completion_relay_frame::Frame::Realtime(value)) if matches!(&value.frame,
                    Some(primerouter_proto::relay_user::user_realtime_relay_frame::Frame::Close(_) |
                        primerouter_proto::relay_user::user_realtime_relay_frame::Frame::Error(_) |
                        primerouter_proto::relay_user::user_realtime_relay_frame::Frame::HttpBridgeRequired(_))))
                {
                    self.terminal_payload = Some(sequence);
                    self.shared.remote_ended.store(true, Ordering::Release);
                }
                self.inbound
                    .try_send(Delivery { sequence, frame })
                    .map_err(|_| {
                        UserClientError::new(
                            UserClientApiStatus::CompletionRecoveryBufferExceeded,
                            "Relay exceeded the negotiated response delivery credit",
                        )
                    })?;
                self.seen_delivery = sequence;
                self.recovered();
            }
            _ => return Err(protocol("unexpected completion recovery control frame")),
        }
        Ok(())
    }

    fn confirm_upload(&mut self, ack: u64) -> UserClientResult<()> {
        if ack < self.upload_ack || ack > self.ever_sent {
            return Err(protocol(&format!(
                "Relay upload acknowledgment is outside sent progress; received={ack}; previous={}; highestSent={}",
                self.upload_ack, self.ever_sent
            )));
        }
        if ack > self.upload_ack {
            self.upload_ack = ack;
            self.last_upload_progress = Instant::now();
            self.recovered();
        }
        let remaining = self.upload.split_off(&(ack + 1));
        self.upload_bytes -= self
            .upload
            .values()
            .map(Message::encoded_len)
            .sum::<usize>();
        self.upload = remaining;
        Ok(())
    }

    fn queue_control(
        &mut self,
        frame: user_completion_client_frame::Frame,
    ) -> UserClientResult<()> {
        if self.controls.len() >= 16 {
            return Err(UserClientError::new(
                UserClientApiStatus::CompletionRecoveryBufferExceeded,
                "completion recovery control queue capacity exceeded",
            ));
        }
        self.controls.push_back(UserCompletionClientFrame {
            request_id: self.start.request_id.clone(),
            connection_epoch: self.epoch,
            frame: Some(frame),
            ..Default::default()
        });
        Ok(())
    }

    fn disconnected(&mut self, error: UserClientError, retire_channel: bool) {
        self.consecutive_detaches = self.consecutive_detaches.saturating_add(1);
        let ceiling = (500_u64 << self.consecutive_detaches.saturating_sub(1).min(5)).min(10_000);
        let delay = ceiling / 2 + u64::from(rand::random::<u16>()) % (ceiling / 2 + 1);
        self.reconnect_at = Instant::now() + Duration::from_millis(delay);
        if let Some(physical) = self.physical.take() {
            if retire_channel {
                primerouter_transport::grpc::channel::retire_unresponsive(
                    &self.target,
                    physical.channel_generation,
                );
            }
        }
        if self.ready.is_some() {
            let window = self
                .ready
                .as_ref()
                .map(|ready| Duration::from_millis(ready.recovery_window_millis))
                .unwrap_or(DEFAULT_RECOVERY);
            self.recovery_deadline
                .get_or_insert_with(|| Instant::now() + window);
        }
        self.shared.recovering.store(true, Ordering::Release);
        self.attachment_ready = false;
        self.last_error = Some(error.clone());
        tracing::warn!(
            request_id = %self.start.request_id,
            epoch = self.epoch,
            attempts = self.attempts,
            reason = error.error_code(),
            upload_ack = self.upload_ack,
            response_ack = self.shared.consumed.load(Ordering::Acquire),
            diagnostic = %error.diagnostic_evidence(),
            "completion_recovery_detached"
        );
    }

    fn recovered(&mut self) {
        self.consecutive_detaches = 0;
        if self.recovery_deadline.take().is_some() {
            tracing::info!(
                request_id = %self.start.request_id,
                epoch = self.epoch,
                attempts = self.attempts,
                "completion_recovery_succeeded"
            );
        }
        self.shared.recovering.store(false, Ordering::Release);
    }

    fn has_remote_terminal(&self) -> bool {
        self.final_sequence.is_some() || self.terminal_payload.is_some()
    }

    fn reject_pending_uploads(&mut self, error: &UserClientError) {
        if let Some(command) = self.pending.take() {
            let _ = command.accepted.send(Err(error.clone()));
        }
        while let Ok(command) = self.commands.try_recv() {
            let _ = command.accepted.send(Err(error.clone()));
        }
    }

    fn terminal_owned(&self) -> bool {
        self.terminal_payload
            .is_some_and(|sequence| self.shared.consumed.load(Ordering::Acquire) >= sequence)
    }

    async fn finish(&mut self) {
        let Some(sequence) = self.final_sequence else {
            return;
        };
        let Some(outbound) = self
            .physical
            .as_ref()
            .map(|physical| physical.outbound.clone())
        else {
            return;
        };
        let timeout = Duration::from_millis(
            self.ready
                .as_ref()
                .expect("negotiated delivery")
                .heartbeat_timeout_millis,
        );
        let frame = UserCompletionClientFrame {
            request_id: self.start.request_id.clone(),
            connection_epoch: self.epoch,
            frame: Some(user_completion_client_frame::Frame::ResponseAck(
                UserCompletionResponseAck {
                    received_response_sequence: sequence,
                    terminal_received: true,
                },
            )),
            ..Default::default()
        };
        // Relay closes this attachment after accepting the final ACK. Wait for
        // that protocol completion instead of sleeping and resetting a live RPC.
        let result = tokio::time::timeout(timeout, async {
            outbound
                .send(frame)
                .await
                .map_err(|_| protocol("final ACK channel closed"))?;
            loop {
                let next = self
                    .physical
                    .as_mut()
                    .expect("active terminal attachment")
                    .inbound
                    .message()
                    .await
                    .map_err(|error| attachment_error(error, "final delivery acknowledgment"))?;
                match next {
                    None => return Ok::<_, UserClientError>(()),
                    Some(frame) => {
                        self.receive(frame)?;
                        self.flush()?;
                    }
                }
            }
        })
        .await;
        match result {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(
                request_id = %self.start.request_id,
                error_code = error.error_code(),
                diagnostic = %error.diagnostic_evidence(),
                "completion_recovery_final_ack_failed"
            ),
            Err(_) => tracing::warn!(
                request_id = %self.start.request_id,
                epoch = self.epoch,
                sequence = sequence,
                "completion_recovery_final_ack_timed_out"
            ),
        }
    }

    async fn cancel(&mut self) {
        if let Some(outbound) = self
            .physical
            .as_ref()
            .map(|physical| physical.outbound.clone())
        {
            let frame = UserCompletionClientFrame {
                request_id: self.start.request_id.clone(),
                connection_epoch: self.epoch,
                frame: Some(user_completion_client_frame::Frame::Cancel(
                    UserCompletionCancel {},
                )),
                ..Default::default()
            };
            let sent =
                tokio::time::timeout(Duration::from_millis(250), outbound.send(frame)).await;
            if matches!(sent, Ok(Ok(()))) {
                let mut final_ack_sent = false;
                let _ = tokio::time::timeout(Duration::from_secs(2), async {
                    loop {
                        let Some(physical) = self.physical.as_mut() else {
                            break;
                        };
                        let next = physical.inbound.message().await;
                        match next {
                            Ok(Some(frame)) => {
                                if self.receive(frame).is_err() {
                                    break;
                                }
                                let _ = self.flush();
                                if !final_ack_sent
                                    && let Some(sequence) = self.final_sequence
                                {
                                    final_ack_sent = true;
                                    let ack = UserCompletionClientFrame {
                                        request_id: self.start.request_id.clone(),
                                        connection_epoch: self.epoch,
                                        frame: Some(
                                            user_completion_client_frame::Frame::ResponseAck(
                                                UserCompletionResponseAck {
                                                    received_response_sequence: sequence,
                                                    terminal_received: true,
                                                },
                                            ),
                                        ),
                                        ..Default::default()
                                    };
                                    let _ = tokio::time::timeout(
                                        Duration::from_millis(250),
                                        outbound.send(ack),
                                    )
                                    .await;
                                }
                            }
                            Ok(None) | Err(_) => break,
                        }
                    }
                })
                .await;
            }
        }
    }
}

async fn wait_for_cancellation(
    shared: Arc<Shared>,
    signal: Option<Arc<dyn CompletionCancellation>>,
) {
    loop {
        if shared.cancelled.load(Ordering::Acquire)
            || signal.as_ref().is_some_and(|signal| signal.is_cancelled())
        {
            shared.cancelled.store(true, Ordering::Release);
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn valid_ready(ready: &UserCompletionReady) -> bool {
    ready.heartbeat_interval_millis > 0
        && ready.heartbeat_timeout_millis > ready.heartbeat_interval_millis
        && ready.recovery_window_millis > 0
        && ready.max_unacknowledged_upload_bytes > 0
        && ready.max_unacknowledged_response_frames > 0
}

fn retryable(error: &UserClientError) -> bool {
    match error.remote_error() {
        Some(identity) => matches!(
            identity.biz_code(),
            error_codes::COMPLETION_RECOVERY_OWNER_UNAVAILABLE
                | error_codes::COMPLETION_RECOVERY_OWNER_STATE_FAILED
                | error_codes::CLIENT_STREAM_LIMIT_EXCEEDED
                | error_codes::CLIENT_STREAM_RATE_LIMIT_EXCEEDED
        ),
        None => {
            let biz_code = error.biz_code();
            if biz_code != UserClientApiStatus::CompletionGrpcConnectFailed.biz_code()
                && biz_code != UserClientApiStatus::CompletionRequestBodySendTimedOut.biz_code()
            {
                return false;
            }
            let mut cause = std::error::Error::source(error);
            while let Some(source) = cause {
                if let Some(status) = source.downcast_ref::<tonic::Status>() {
                    return matches!(
                        status.code(),
                        tonic::Code::Cancelled
                            | tonic::Code::DeadlineExceeded
                            | tonic::Code::Unknown
                            | tonic::Code::Internal
                            | tonic::Code::Unavailable
                    );
                }
                cause = source.source();
            }
            true
        }
    }
}

fn attachment_error(status: tonic::Status, context: &str) -> UserClientError {
    if RemoteGrpcBizError::from_status(&status).is_some() {
        // An invalid declared business identity is a protocol defect, not a network retry.
        relay_grpc_status_error(&status, context)
    } else {
        // Resets and proxy/TCP failures normally have no business trailers. Preserve their
        // protocol evidence instead of replacing them with a missing-identity business error.
        UserClientError::new(
            UserClientApiStatus::CompletionGrpcConnectFailed,
            format!("{context}; {}", grpc_transport_evidence(&status)),
        )
        .with_source(status)
    }
}
fn protocol(message: &str) -> UserClientError {
    UserClientError::new(
        UserClientApiStatus::CompletionRecoveryProtocolInvalid,
        message,
    )
}
fn protocol_transport(message: &str) -> UserClientError {
    UserClientError::new(UserClientApiStatus::CompletionGrpcConnectFailed, message)
}
fn terminal_upload_closed_error() -> UserClientError {
    UserClientError::new(
        UserClientApiStatus::CompletionStreamClosed,
        "completion recovery stream already received a terminal frame from Relay",
    )
}
fn frame_error(frame: &RelayCompletionFrame) -> UserClientError {
    if let Some(identity) = frame.remote_error.as_ref() {
        UserClientError::from_relay_error(Some(identity.clone()), "Relay completion failed")
    } else {
        protocol(&format!(
            "completion error identity invalid: {:?}",
            frame.remote_error_validation_error
        ))
    }
}
