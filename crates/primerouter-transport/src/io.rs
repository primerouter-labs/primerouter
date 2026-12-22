//! Generic async I/O adapters.

use crate::error::{TransportError, TransportErrorCode, TransportResult};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

pub enum EitherIo<A, B> {
    Left(A),
    Right(B),
}

impl<A, B> AsyncRead for EitherIo<A, B>
where
    A: AsyncRead + Unpin,
    B: AsyncRead + Unpin,
{
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match &mut *self {
            Self::Left(stream) => Pin::new(stream).poll_read(cx, buf),
            Self::Right(stream) => Pin::new(stream).poll_read(cx, buf),
        }
    }
}

impl<A, B> AsyncWrite for EitherIo<A, B>
where
    A: AsyncWrite + Unpin,
    B: AsyncWrite + Unpin,
{
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match &mut *self {
            Self::Left(stream) => Pin::new(stream).poll_write(cx, buf),
            Self::Right(stream) => Pin::new(stream).poll_write(cx, buf),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match &mut *self {
            Self::Left(stream) => Pin::new(stream).poll_flush(cx),
            Self::Right(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match &mut *self {
            Self::Left(stream) => Pin::new(stream).poll_shutdown(cx),
            Self::Right(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

pub async fn connect_tcp_target_with_timeout(
    target: &str,
    timeout: Duration,
) -> TransportResult<TcpStream> {
    let (host, port) = crate::websocket::split_target_host_port(target)?;
    let mut stream = tokio::time::timeout(timeout, TcpStream::connect((host, port)))
        .await
        .map_err(|error| {
            TransportError::with_source(
                TransportErrorCode::TcpConnectTimedOut,
                format!("connect TCP target {target} within {timeout:?}"),
                error,
            )
        })?
        .map_err(|error| {
            TransportError::io(
                TransportErrorCode::TcpConnectFailed,
                format!("connect TCP target {target}"),
                error,
            )
        })?;
    stream.flush().await.map_err(|error| {
        TransportError::io(
            TransportErrorCode::TcpInitialFlushFailed,
            format!("flush TCP target {target}"),
            error,
        )
    })?;
    Ok(stream)
}

pub type PipeWriter<W> = Arc<Mutex<Option<W>>>;

#[derive(Debug)]
pub enum PipeEvent {
    Data(Vec<u8>),
    Close(String),
    Error(TransportError),
}

pub fn shared_pipe_writer<W>(writer: W) -> PipeWriter<W> {
    Arc::new(Mutex::new(Some(writer)))
}

pub fn close_shared_pipe_writer<W>(writer: &PipeWriter<W>) {
    let mut guard = writer
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.take();
}

pub async fn write_shared_pipe_data<W>(
    writer: &PipeWriter<W>,
    payload: &[u8],
    operation: &'static str,
) -> TransportResult<()>
where
    W: AsyncWrite + Unpin,
{
    let mut stream = {
        let mut guard = writer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.take()
    };
    let Some(mut stream) = stream.take() else {
        return Ok(());
    };
    let write_result = stream.write_all(payload).await;
    if write_result.is_ok() {
        let mut guard = writer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Some(stream);
    }
    write_result.map_err(|error| {
        TransportError::io(TransportErrorCode::SharedPipeWriteFailed, operation, error)
    })
}

pub fn spawn_pipe_reader<R>(
    mut reader: R,
    max_frame_bytes: usize,
    sender: mpsc::Sender<PipeEvent>,
    should_continue: impl Fn() -> bool + Send + 'static,
    read_error_prefix: &'static str,
) where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut buffer = vec![0_u8; max_frame_bytes.max(1)];
        loop {
            if !should_continue() {
                break;
            }
            let read = tokio::select! {
                _ = sender.closed() => break,
                read = reader.read(&mut buffer) => read,
            };
            match read {
                Ok(0) => {
                    let _ = sender
                        .send(PipeEvent::Close("upstream closed".to_string()))
                        .await;
                    break;
                }
                Ok(size) => {
                    if sender
                        .send(PipeEvent::Data(buffer[..size].to_vec()))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(error) => {
                    let _ = sender
                        .send(PipeEvent::Error(TransportError::io(
                            TransportErrorCode::SharedPipeReadFailed,
                            read_error_prefix,
                            error,
                        )))
                        .await;
                    break;
                }
            }
        }
    });
}
