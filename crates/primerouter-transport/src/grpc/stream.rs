//! Generic tonic streaming helpers.
//!
//! This module owns channel and stream mechanics only. Frame mapping, metadata,
//! and RPC-specific decisions stay in the app adapter that calls these helpers.

use std::fmt::{Display, Formatter};
use std::sync::{Mutex, mpsc};
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::sync::mpsc as tokio_mpsc;
use tokio_stream::{
    Stream, StreamExt,
    wrappers::{ReceiverStream, UnboundedReceiverStream},
};

pub const DEFAULT_GRPC_STREAM_CHANNEL_CAPACITY: usize = 64;

pub struct BlockingReceiver<Frame> {
    receiver: Mutex<tokio_mpsc::Receiver<Frame>>,
    runtime: &'static Runtime,
}

pub fn inbound_channel<Frame>(
    runtime: &'static Runtime,
) -> (tokio_mpsc::Sender<Frame>, BlockingReceiver<Frame>) {
    let (sender, receiver) = tokio_mpsc::channel(DEFAULT_GRPC_STREAM_CHANNEL_CAPACITY);
    (
        sender,
        BlockingReceiver {
            receiver: Mutex::new(receiver),
            runtime,
        },
    )
}

impl<Frame> BlockingReceiver<Frame> {
    pub fn recv_timeout(&self, timeout: Duration) -> Result<Frame, mpsc::RecvTimeoutError> {
        let mut receiver = self
            .receiver
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        self.runtime.block_on(async {
            match tokio::time::timeout(timeout, receiver.recv()).await {
                Ok(Some(frame)) => Ok(frame),
                Ok(None) => Err(mpsc::RecvTimeoutError::Disconnected),
                Err(_) => Err(mpsc::RecvTimeoutError::Timeout),
            }
        })
    }

    pub fn try_recv(&self) -> Result<Frame, mpsc::TryRecvError> {
        self.receiver
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .try_recv()
            .map_err(|error| match error {
                tokio_mpsc::error::TryRecvError::Empty => mpsc::TryRecvError::Empty,
                tokio_mpsc::error::TryRecvError::Disconnected => mpsc::TryRecvError::Disconnected,
            })
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum GrpcStreamSeedError {
    ChannelCapacityZero,
    InitialFrameChannelClosed,
}

impl Display for GrpcStreamSeedError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::ChannelCapacityZero => "gRPC stream channel capacity is zero",
            Self::InitialFrameChannelClosed => {
                "gRPC outbound stream closed before the initial frame"
            }
        })
    }
}

impl std::error::Error for GrpcStreamSeedError {}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum GrpcStreamSendError {
    OutboundChannelClosed,
}

impl Display for GrpcStreamSendError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("gRPC outbound stream is closed")
    }
}

impl std::error::Error for GrpcStreamSendError {}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum GrpcStreamReceiveError {
    TimedOut,
    InboundChannelDisconnected,
}

impl Display for GrpcStreamReceiveError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::TimedOut => "gRPC inbound stream timed out before the first frame",
            Self::InboundChannelDisconnected => {
                "gRPC inbound stream disconnected before the first frame"
            }
        })
    }
}

impl std::error::Error for GrpcStreamReceiveError {}

pub async fn seeded_request_stream<Frame, WireFrame, MapFrame>(
    first_frame: Frame,
    capacity: usize,
    map_frame: MapFrame,
) -> Result<
    (
        tokio_mpsc::Sender<Frame>,
        impl Stream<Item = WireFrame> + Send + 'static,
    ),
    GrpcStreamSeedError,
>
where
    Frame: Send + 'static,
    WireFrame: Send + 'static,
    MapFrame: FnMut(Frame) -> WireFrame + Send + 'static,
{
    if capacity == 0 {
        return Err(GrpcStreamSeedError::ChannelCapacityZero);
    }

    let (outbound_sender, outbound_receiver) = tokio_mpsc::channel::<Frame>(capacity);
    outbound_sender
        .send(first_frame)
        .await
        .map_err(|_| GrpcStreamSeedError::InitialFrameChannelClosed)?;
    let request_stream = ReceiverStream::new(outbound_receiver).map(map_frame);
    Ok((outbound_sender, request_stream))
}

pub fn unbounded_request_stream<Frame, WireFrame, MapFrame>(
    map_frame: MapFrame,
) -> (
    tokio_mpsc::UnboundedSender<Frame>,
    impl Stream<Item = WireFrame> + Send + 'static,
)
where
    Frame: Send + 'static,
    WireFrame: Send + 'static,
    MapFrame: FnMut(Frame) -> WireFrame + Send + 'static,
{
    let (outbound_sender, outbound_receiver) = tokio_mpsc::unbounded_channel::<Frame>();
    let request_stream = UnboundedReceiverStream::new(outbound_receiver).map(map_frame);
    (outbound_sender, request_stream)
}

pub fn spawn_inbound_forwarder<WireFrame, Frame, MapFrame, MapStatus>(
    mut response_stream: tonic::Streaming<WireFrame>,
    inbound_sender: tokio_mpsc::Sender<Frame>,
    mut map_frame: MapFrame,
    mut map_status: MapStatus,
) where
    WireFrame: Send + 'static,
    Frame: Send + 'static,
    MapFrame: FnMut(WireFrame) -> Frame + Send + 'static,
    MapStatus: FnMut(tonic::Status) -> Frame + Send + 'static,
{
    tokio::spawn(async move {
        loop {
            let message = tokio::select! {
                _ = inbound_sender.closed() => break,
                message = response_stream.message() => message,
            };
            match message {
                Ok(Some(frame)) => {
                    if inbound_sender.send(map_frame(frame)).await.is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(status) => {
                    let _ = inbound_sender.send(map_status(status)).await;
                    break;
                }
            }
        }
    });
}

pub fn spawn_tokio_result_inbound_forwarder<WireFrame, Frame, MapFrame, OnEnd>(
    mut response_stream: tonic::Streaming<WireFrame>,
    inbound_sender: tokio_mpsc::Sender<Result<Frame, tonic::Status>>,
    mut map_frame: MapFrame,
    on_end: OnEnd,
) where
    WireFrame: Send + 'static,
    Frame: Send + 'static,
    MapFrame: FnMut(WireFrame) -> Frame + Send + 'static,
    OnEnd: FnOnce(Option<&tonic::Status>) + Send + 'static,
{
    tokio::spawn(async move {
        loop {
            let message = tokio::select! {
                _ = inbound_sender.closed() => break,
                message = response_stream.message() => message,
            };
            match message {
                Ok(Some(frame)) => {
                    if inbound_sender.send(Ok(map_frame(frame))).await.is_err() {
                        break;
                    }
                }
                Ok(None) => {
                    on_end(None);
                    break;
                }
                Err(status) => {
                    on_end(Some(&status));
                    let _ = inbound_sender.send(Err(status)).await;
                    break;
                }
            }
        }
    });
}

pub fn send_with_runtime<Frame>(
    runtime: &Runtime,
    sender: &tokio_mpsc::Sender<Frame>,
    frame: Frame,
) -> Result<(), GrpcStreamSendError>
where
    Frame: Send + 'static,
{
    runtime
        .block_on(sender.send(frame))
        .map_err(|_| GrpcStreamSendError::OutboundChannelClosed)?;
    Ok(())
}

pub fn recv_first_then_drain<Frame>(
    receiver: &BlockingReceiver<Frame>,
    timeout: Duration,
) -> Result<Vec<Frame>, GrpcStreamReceiveError> {
    let first = match receiver.recv_timeout(timeout) {
        Ok(frame) => frame,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            return Err(GrpcStreamReceiveError::TimedOut);
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            return Err(GrpcStreamReceiveError::InboundChannelDisconnected);
        }
    };

    let mut frames = vec![first];
    frames.extend(drain_available(receiver));
    Ok(frames)
}

pub fn drain_available<Frame>(receiver: &BlockingReceiver<Frame>) -> Vec<Frame> {
    let mut frames = Vec::new();
    for _ in 0..DEFAULT_GRPC_STREAM_CHANNEL_CAPACITY {
        match receiver.try_recv() {
            Ok(frame) => frames.push(frame),
            Err(_) => break,
        }
    }
    frames
}
