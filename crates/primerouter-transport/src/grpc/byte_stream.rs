//! gRPC byte-stream adapters.
//!
//! This module turns an app-owned protobuf frame stream into an `AsyncRead` /
//! `AsyncWrite` byte pipe. Apps keep frame DTO construction and business
//! validation; transport owns buffering, close propagation, and write framing.

use bytes::{Buf, Bytes};
use primerouter_error_contract::RemoteErrorIdentity;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::mpsc;
use tokio_util::sync::PollSender;

pub const DEFAULT_GRPC_BYTE_STREAM_CHANNEL_CAPACITY: usize = 128;

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum GrpcByteStreamInboundFrame {
    Data(Vec<u8>),
    Close(String),
    Error(String),
    RouteUnavailable(RemoteErrorIdentity),
    Ignore,
}

impl GrpcByteStreamInboundFrame {
    pub fn from_status(status: &tonic::Status) -> Self {
        match crate::grpc::metadata::RemoteGrpcBizError::from_status(status)
            .and_then(|remote| remote.identity().ok())
        {
            Some(identity) => Self::RouteUnavailable(identity),
            None => Self::Error(status.to_string()),
        }
    }

    pub fn terminal_error(&self) -> Option<io::Error> {
        match self {
            Self::Close(reason) => {
                Some(io::Error::new(io::ErrorKind::UnexpectedEof, reason.clone()))
            }
            Self::Error(message) => Some(io::Error::other(message.clone())),
            Self::RouteUnavailable(identity) => {
                Some(io::Error::other(crate::error::RouteUnavailableIoError {
                    identity: identity.clone(),
                }))
            }
            Self::Data(_) | Self::Ignore => None,
        }
    }
}

pub struct GrpcByteStream<Frame: Send, MapInbound, MakeData, MakeClose> {
    pipe_id: String,
    outbound: PollSender<Frame>,
    inbound: mpsc::Receiver<Result<Frame, tonic::Status>>,
    read_buffer: Bytes,
    terminal: Arc<OnceLock<GrpcByteStreamInboundFrame>>,
    close_sent: bool,
    close_reason: String,
    map_inbound: MapInbound,
    make_data: MakeData,
    make_close: MakeClose,
}

impl<Frame: Send, MapInbound, MakeData, MakeClose>
    GrpcByteStream<Frame, MapInbound, MakeData, MakeClose>
{
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        pipe_id: impl Into<String>,
        outbound: mpsc::Sender<Frame>,
        inbound: mpsc::Receiver<Result<Frame, tonic::Status>>,
        terminal: Arc<OnceLock<GrpcByteStreamInboundFrame>>,
        close_reason: impl Into<String>,
        map_inbound: MapInbound,
        make_data: MakeData,
        make_close: MakeClose,
    ) -> Self {
        Self {
            pipe_id: pipe_id.into(),
            outbound: PollSender::new(outbound),
            inbound,
            read_buffer: Bytes::new(),
            terminal,
            close_sent: false,
            close_reason: close_reason.into(),
            map_inbound,
            make_data,
            make_close,
        }
    }

    pub fn pipe_id(&self) -> &str {
        self.pipe_id.as_str()
    }
}

impl<Frame: Send, MapInbound, MakeData, MakeClose>
    GrpcByteStream<Frame, MapInbound, MakeData, MakeClose>
where
    MapInbound: FnMut(Frame) -> GrpcByteStreamInboundFrame + Unpin,
    MakeData: FnMut(&str, Vec<u8>) -> Frame + Unpin,
    MakeClose: FnMut(&str, &str) -> Frame + Unpin,
{
    fn closed_error(&self) -> io::Error {
        self.terminal
            .get()
            .and_then(GrpcByteStreamInboundFrame::terminal_error)
            .unwrap_or_else(|| {
                io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    format!(
                        "gRPC byte stream closed; pipe_id={}; terminal response not observed",
                        self.pipe_id
                    ),
                )
            })
    }

    fn queue_data(&mut self, payload: Vec<u8>) {
        self.read_buffer = Bytes::from(payload);
    }

    fn poll_next_frame(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<Option<Frame>>> {
        match Pin::new(&mut self.inbound).poll_recv(cx) {
            Poll::Ready(Some(Ok(frame))) => Poll::Ready(Ok(Some(frame))),
            Poll::Ready(Some(Err(status))) => {
                Poll::Ready(Err(GrpcByteStreamInboundFrame::from_status(&status)
                    .terminal_error()
                    .unwrap()))
            }
            Poll::Ready(None) => Poll::Ready(Ok(None)),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl<Frame: Send, MapInbound, MakeData, MakeClose> AsyncRead
    for GrpcByteStream<Frame, MapInbound, MakeData, MakeClose>
where
    MapInbound: FnMut(Frame) -> GrpcByteStreamInboundFrame + Unpin,
    MakeData: FnMut(&str, Vec<u8>) -> Frame + Unpin,
    MakeClose: FnMut(&str, &str) -> Frame + Unpin,
{
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.as_mut().get_mut();
        let filled_start = buf.filled().len();
        loop {
            let count = buf.remaining().min(this.read_buffer.len());
            buf.put_slice(&this.read_buffer[..count]);
            this.read_buffer.advance(count);
            if buf.filled().len() > filled_start {
                return Poll::Ready(Ok(()));
            }
            if buf.remaining() == 0 {
                return Poll::Ready(Ok(()));
            }
            let Some(frame) = (match this.poll_next_frame(cx) {
                Poll::Ready(Ok(frame)) => frame,
                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                Poll::Pending => return Poll::Pending,
            }) else {
                return Poll::Ready(Ok(()));
            };
            match (this.map_inbound)(frame) {
                GrpcByteStreamInboundFrame::Data(payload) => this.queue_data(payload),
                GrpcByteStreamInboundFrame::Close(_) => return Poll::Ready(Ok(())),
                GrpcByteStreamInboundFrame::Error(message) => {
                    return Poll::Ready(Err(io::Error::other(message)));
                }
                GrpcByteStreamInboundFrame::RouteUnavailable(identity) => {
                    return Poll::Ready(Err(io::Error::other(
                        crate::error::RouteUnavailableIoError { identity },
                    )));
                }
                GrpcByteStreamInboundFrame::Ignore => {}
            }
        }
    }
}

impl<Frame: Send, MapInbound, MakeData, MakeClose> AsyncWrite
    for GrpcByteStream<Frame, MapInbound, MakeData, MakeClose>
where
    MapInbound: FnMut(Frame) -> GrpcByteStreamInboundFrame + Unpin,
    MakeData: FnMut(&str, Vec<u8>) -> Frame + Unpin,
    MakeClose: FnMut(&str, &str) -> Frame + Unpin,
{
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.as_mut().get_mut();
        match this.outbound.poll_reserve(cx) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Err(_)) => return Poll::Ready(Err(this.closed_error())),
            Poll::Ready(Ok(())) => {}
        }
        // Allocate only when gRPC can accept another frame; slow peers exert
        // backpressure instead of accumulating the whole request in a queue.
        let frame = (this.make_data)(this.pipe_id.as_str(), buf.to_vec());
        Poll::Ready(
            this.outbound
                .send_item(frame)
                .map(|()| buf.len())
                .map_err(|_| this.closed_error()),
        )
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.as_mut().get_mut();
        if this.close_sent {
            return Poll::Ready(Ok(()));
        }
        match this.outbound.poll_reserve(cx) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Err(_)) => return Poll::Ready(Err(this.closed_error())),
            Poll::Ready(Ok(())) => {}
        }
        let frame = (this.make_close)(this.pipe_id.as_str(), this.close_reason.as_str());
        match this.outbound.send_item(frame) {
            Ok(()) => {
                this.close_sent = true;
                this.outbound.close();
                Poll::Ready(Ok(()))
            }
            Err(_) => Poll::Ready(Err(this.closed_error())),
        }
    }
}
