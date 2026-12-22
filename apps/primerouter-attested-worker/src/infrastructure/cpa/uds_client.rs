//! HTTP/1.1 client over Unix Domain Socket for Worker <-> CPA Sidecar v1 communication.

use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use bytes::Bytes;
use futures_util::Stream;
use hyper::body::Incoming;
use hyper::header::{HeaderName, HeaderValue};
use hyper::{HeaderMap, Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use opentelemetry::trace::TraceContextExt;
use std::io;
use std::path::Path;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::UnixStream;
use tracing_opentelemetry::OpenTelemetrySpanExt;

const UDS_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const UDS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const UDS_DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(300);

fn uds_request_timeout() -> Duration {
    crate::domain::worker_runtime_policy::current()
        .map(|policy| Duration::from_millis(policy.document.upstream.request_timeout_ms))
        .unwrap_or(UDS_DEFAULT_IO_TIMEOUT)
}

fn uds_stream_idle_timeout() -> Duration {
    crate::domain::worker_runtime_policy::current()
        .map(|policy| {
            let upstream = &policy.document.upstream;
            Duration::from_millis(
                upstream
                    .request_timeout_ms
                    .max(upstream.text_stream_idle_timeout_ms)
                    .max(upstream.image_stream_idle_timeout_ms),
            )
        })
        .unwrap_or(UDS_DEFAULT_IO_TIMEOUT)
}

/// Minimal AsyncRead/AsyncWrite adapter implementing Hyper 1.x `rt::Read + rt::Write`.
pub(crate) struct HyperIo<T>(pub(crate) T);

impl<T> HyperIo<T> {
    pub(crate) fn new(inner: T) -> Self {
        Self(inner)
    }
}

impl<T: AsyncRead + Unpin> hyper::rt::Read for HyperIo<T> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        mut buf: hyper::rt::ReadBufCursor<'_>,
    ) -> Poll<io::Result<()>> {
        // SAFETY: `buf.as_mut()` yields uninitialized slice matching Hyper's ReadBuf contract;
        // we advance only by `filled` bytes actually initialized by `tokio::io::AsyncRead`.
        let n = unsafe {
            let mut tokio_buf = ReadBuf::uninit(buf.as_mut());
            match Pin::new(&mut self.get_mut().0).poll_read(cx, &mut tokio_buf) {
                Poll::Ready(Ok(())) => tokio_buf.filled().len(),
                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                Poll::Pending => return Poll::Pending,
            }
        };
        unsafe { buf.advance(n) };
        Poll::Ready(Ok(()))
    }
}

impl<T: AsyncWrite + Unpin> hyper::rt::Write for HyperIo<T> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().0).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().0).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().0).poll_shutdown(cx)
    }
}

pub(crate) struct BufferedUdsResponse {
    pub(crate) status: StatusCode,
    pub(crate) headers: HeaderMap,
    pub(crate) body: Bytes,
}

pub(crate) struct StreamingUdsResponse {
    pub(crate) status: StatusCode,
    pub(crate) headers: HeaderMap,
    pub(crate) chunks: Pin<Box<dyn Stream<Item = AttestedWorkerResult<Bytes>> + Send>>,
}

pub(crate) async fn send_buffered(
    uds_path: &Path,
    auth_secret: &str,
    method: Method,
    path: &str,
    extra_headers: &[(&str, &str)],
    body: Bytes,
) -> AttestedWorkerResult<BufferedUdsResponse> {
    let response = send_raw(uds_path, auth_secret, method, path, extra_headers, body).await?;
    let status = response.status();
    let headers = response.headers().clone();
    let read_timeout = uds_request_timeout();
    let collected = tokio::time::timeout(read_timeout, response.into_body().collect())
        .await
        .map_err(|_| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::UpstreamResponseBodyTextDecodeFailed,
                "read CPA sidecar UDS response body",
                format!(
                    "CPA sidecar UDS response body read timed out after {} seconds",
                    read_timeout.as_secs()
                ),
            )
        })?
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::UpstreamResponseBodyTextDecodeFailed,
                "read CPA sidecar UDS response body",
                error,
            )
        })?;
    Ok(BufferedUdsResponse {
        status,
        headers,
        body: collected.to_bytes(),
    })
}

pub(crate) async fn send_streaming(
    uds_path: &Path,
    auth_secret: &str,
    method: Method,
    path: &str,
    extra_headers: &[(&str, &str)],
    body: Bytes,
) -> AttestedWorkerResult<StreamingUdsResponse> {
    let response = send_raw(uds_path, auth_secret, method, path, extra_headers, body).await?;
    let status = response.status();
    let headers = response.headers().clone();
    let incoming: Incoming = response.into_body();
    let read_timeout = uds_stream_idle_timeout();
    let chunks = futures_util::stream::unfold(
        (incoming, false),
        move |(mut body, done)| async move {
            if done {
                return None;
            }
            loop {
                match tokio::time::timeout(read_timeout, body.frame()).await {
                    Ok(None) => return None,
                    Ok(Some(Ok(frame))) => {
                        if let Ok(data) = frame.into_data()
                            && !data.is_empty()
                        {
                            return Some((Ok(data), (body, false)));
                        }
                    }
                    Ok(Some(Err(error))) => {
                        let mapped = AttestedWorkerError::runtime(
                            AttestedWorkerRuntimeStatus::UpstreamResponseBodyTextDecodeFailed,
                            "read CPA sidecar UDS stream chunk",
                            error,
                        );
                        return Some((Err(mapped), (body, true)));
                    }
                    Err(_) => {
                        let mapped = AttestedWorkerError::runtime_message(
                            AttestedWorkerRuntimeStatus::CompletionUpstreamStreamIdleTimedOut,
                            "read CPA sidecar UDS stream chunk",
                            format!(
                                "CPA sidecar UDS stream read timed out after {} seconds",
                                read_timeout.as_secs()
                            ),
                        );
                        return Some((Err(mapped), (body, true)));
                    }
                }
            }
        },
    );
    Ok(StreamingUdsResponse {
        status,
        headers,
        chunks: Box::pin(chunks),
    })
}

async fn send_raw(
    uds_path: &Path,
    auth_secret: &str,
    method: Method,
    path: &str,
    extra_headers: &[(&str, &str)],
    body: Bytes,
) -> AttestedWorkerResult<Response<Incoming>> {
    let stream = tokio::time::timeout(UDS_CONNECT_TIMEOUT, UnixStream::connect(uds_path))
        .await
        .map_err(|_| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                "connect CPA sidecar UDS socket",
                "CPA sidecar UDS socket connect timed out",
            )
        })?
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                "connect CPA sidecar UDS socket",
                error,
            )
        })?;
    let (mut sender, conn) = tokio::time::timeout(
        UDS_HANDSHAKE_TIMEOUT,
        hyper::client::conn::http1::handshake(HyperIo::new(stream)),
    )
    .await
    .map_err(|_| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
            "open HTTP/1.1 handshake over CPA sidecar UDS",
            "CPA sidecar UDS HTTP/1.1 handshake timed out",
        )
    })?
    .map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
            "open HTTP/1.1 handshake over CPA sidecar UDS",
            error,
        )
    })?;
    tokio::spawn(async move {
        if let Err(error) = conn.await {
            tracing::debug!(stage = "cpa.uds_client", error = %error, "CPA UDS connection closed");
        }
    });

    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "localhost")
        .header("x-pr-internal-secret", auth_secret);

    if let Some(traceparent) = current_traceparent() {
        builder = builder.header("traceparent", traceparent);
    }
    for (name, value) in extra_headers {
        let header_name = HeaderName::from_bytes(name.as_bytes()).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::UpstreamHeaderInvalid,
                "encode CPA UDS request header name",
                error,
            )
        })?;
        let header_value = HeaderValue::from_str(value).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::UpstreamHeaderInvalid,
                "encode CPA UDS request header value",
                error,
            )
        })?;
        builder = builder.header(header_name, header_value);
    }

    let request = builder.body(Full::new(body)).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::UpstreamJsonRequestSerializationFailed,
            "build CPA UDS HTTP request",
            error,
        )
    })?;
    let request_timeout = uds_request_timeout();
    tokio::time::timeout(request_timeout, sender.send_request(request))
        .await
        .map_err(|_| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                "send CPA UDS HTTP request",
                format!(
                    "CPA sidecar UDS HTTP request timed out after {} seconds",
                    request_timeout.as_secs()
                ),
            )
        })?
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                "send CPA UDS HTTP request",
                error,
            )
        })
}

fn current_traceparent() -> Option<String> {
    let context = tracing::Span::current().context();
    let span = context.span();
    let sc = span.span_context();
    if !sc.is_valid() {
        return None;
    }
    Some(format!(
        "00-{}-{}-{:02x}",
        sc.trace_id(),
        sc.span_id(),
        sc.trace_flags().to_u8()
    ))
}
