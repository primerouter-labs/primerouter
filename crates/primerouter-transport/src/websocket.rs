//! WebSocket transport helpers.

use crate::error::{TransportError, TransportErrorCode, TransportResult};
use crate::http::async_client::HttpRequestBody;
use crate::tls::{ConnectionTimingObserver, TransportFingerprint, client_config_for_fingerprint};
#[cfg(feature = "transport-fingerprint")]
use base64::Engine as _;
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use hyper::HeaderMap;
use std::fmt;
#[cfg(feature = "transport-fingerprint")]
use std::pin::Pin;
#[cfg(feature = "transport-fingerprint")]
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::tungstenite;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
#[cfg(feature = "transport-fingerprint")]
use tokio_tungstenite::tungstenite::handshake::client::generate_key;
#[cfg(feature = "transport-fingerprint")]
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::tungstenite::protocol::frame::{
    Frame,
    coding::{Data, OpCode},
};

#[cfg(feature = "transport-fingerprint")]
mod deflate;

#[cfg(feature = "transport-fingerprint")]
pub struct TransportWebSocketStream<S>(TransportWebSocketStreamInner<S>)
where
    S: AsyncRead + AsyncWrite + Unpin;

#[cfg(feature = "transport-fingerprint")]
enum TransportWebSocketStreamInner<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    Tungstenite(tokio_tungstenite::WebSocketStream<TransportWebSocketIo<S>>),
    PerMessageDeflate(deflate::PerMessageDeflateWebSocketStream<S>),
}

/// Send a shared text as one message without materializing a second complete String.
pub async fn send_shared_text_on_stream<S>(
    websocket: &mut TransportWebSocketStream<S>,
    text: std::sync::Arc<String>,
) -> Result<(), tungstenite::Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    send_shared_parts_on_stream(websocket, &[text.as_str()]).await
}

/// Send the strings in order as one text message, preserving their existing storage.
pub async fn send_shared_parts_on_stream<S>(
    websocket: &mut TransportWebSocketStream<S>,
    parts: &[&str],
) -> Result<(), tungstenite::Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    send_text_chunks_on_sink(websocket, parts.iter().map(|part| part.as_bytes())).await
}

/// Send a body of UTF-8 pieces as one text message. Base64 ranges are encoded on demand.
pub async fn send_body_on_stream<S>(
    websocket: &mut TransportWebSocketStream<S>,
    body: &HttpRequestBody,
) -> Result<(), tungstenite::Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    send_body_on_sink(websocket, body).await
}

/// The same text-body writer for split sinks and adapters accepting tungstenite frames.
/// Each supplied byte piece must contain complete UTF-8 characters. Each emitted payload also
/// ends at a character boundary, so adapters can retain the fragments as separate strings.
pub async fn send_body_on_sink<W>(
    sink: &mut W,
    body: &HttpRequestBody,
) -> Result<(), tungstenite::Error>
where
    W: Sink<Message, Error = tungstenite::Error> + Unpin,
{
    send_text_chunks_on_sink(sink, body.clone().chunks()).await
}

async fn send_text_chunks_on_sink<W, I, B>(
    sink: &mut W,
    chunks: I,
) -> Result<(), tungstenite::Error>
where
    W: Sink<Message, Error = tungstenite::Error> + Unpin,
    I: IntoIterator<Item = B>,
    B: AsRef<[u8]>,
{
    // Match the existing WebSocket transport block size. This is a streaming window,
    // not a message-size limit; each send flushes before the next payload is allocated.
    const WRITE_BUFFER_BYTES: usize = 16 * 1024;
    let mut opcode = Data::Text;
    for chunk in chunks {
        let bytes = chunk.as_ref();
        let mut start = 0;
        while start < bytes.len() {
            let mut end = (start + WRITE_BUFFER_BYTES).min(bytes.len());
            while end < bytes.len() && bytes[end] & 0xc0 == 0x80 {
                end -= 1;
            }
            sink.send(Message::Frame(Frame::message(
                bytes[start..end].to_vec(),
                OpCode::Data(opcode),
                false,
            )))
            .await?;
            opcode = Data::Continue;
            start = end;
        }
    }
    // Finish separately so encoding the next source piece is never required to decide FIN.
    sink.send(Message::Frame(Frame::message(
        Vec::new(),
        OpCode::Data(opcode),
        true,
    )))
    .await
}

#[cfg(feature = "transport-fingerprint")]
impl<S> Stream for TransportWebSocketStream<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    type Item = Result<Message, tungstenite::Error>;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match &mut self.get_mut().0 {
            TransportWebSocketStreamInner::Tungstenite(websocket) => {
                Pin::new(websocket).poll_next(context)
            }
            TransportWebSocketStreamInner::PerMessageDeflate(websocket) => {
                Pin::new(websocket).poll_next(context)
            }
        }
    }
}

#[cfg(feature = "transport-fingerprint")]
impl<S> Sink<Message> for TransportWebSocketStream<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    type Error = tungstenite::Error;

    fn poll_ready(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Result<(), Self::Error>> {
        match &mut self.get_mut().0 {
            TransportWebSocketStreamInner::Tungstenite(websocket) => {
                Pin::new(websocket).poll_ready(context)
            }
            TransportWebSocketStreamInner::PerMessageDeflate(websocket) => {
                Pin::new(websocket).poll_ready(context)
            }
        }
    }

    fn start_send(self: Pin<&mut Self>, item: Message) -> Result<(), Self::Error> {
        match &mut self.get_mut().0 {
            TransportWebSocketStreamInner::Tungstenite(websocket) => {
                Pin::new(websocket).start_send(item)
            }
            TransportWebSocketStreamInner::PerMessageDeflate(websocket) => {
                Pin::new(websocket).start_send(item)
            }
        }
    }

    fn poll_flush(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Result<(), Self::Error>> {
        match &mut self.get_mut().0 {
            TransportWebSocketStreamInner::Tungstenite(websocket) => {
                Pin::new(websocket).poll_flush(context)
            }
            TransportWebSocketStreamInner::PerMessageDeflate(websocket) => {
                Pin::new(websocket).poll_flush(context)
            }
        }
    }

    fn poll_close(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Result<(), Self::Error>> {
        match &mut self.get_mut().0 {
            TransportWebSocketStreamInner::Tungstenite(websocket) => {
                Pin::new(websocket).poll_close(context)
            }
            TransportWebSocketStreamInner::PerMessageDeflate(websocket) => {
                Pin::new(websocket).poll_close(context)
            }
        }
    }
}

#[cfg(not(feature = "transport-fingerprint"))]
pub type TransportWebSocketStream<S> =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<S>>;

#[cfg(not(feature = "transport-fingerprint"))]
type TransportWebSocketIo<S> = tokio_tungstenite::MaybeTlsStream<S>;

#[cfg(feature = "transport-fingerprint")]
pub enum TransportWebSocketIo<S> {
    Raw(S),
    Rustls(Box<tokio_rustls::client::TlsStream<S>>),
    Boring(Box<tokio_btls::SslStream<S>>),
}

#[cfg(feature = "transport-fingerprint")]
impl<S> AsyncRead for TransportWebSocketIo<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
        buffer: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Raw(stream) => Pin::new(stream).poll_read(context, buffer),
            Self::Rustls(stream) => Pin::new(stream.as_mut()).poll_read(context, buffer),
            Self::Boring(stream) => Pin::new(stream.as_mut()).poll_read(context, buffer),
        }
    }
}

#[cfg(feature = "transport-fingerprint")]
impl<S> AsyncWrite for TransportWebSocketIo<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
        buffer: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Self::Raw(stream) => Pin::new(stream).poll_write(context, buffer),
            Self::Rustls(stream) => Pin::new(stream.as_mut()).poll_write(context, buffer),
            Self::Boring(stream) => Pin::new(stream.as_mut()).poll_write(context, buffer),
        }
    }

    fn poll_flush(
        self: Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Raw(stream) => Pin::new(stream).poll_flush(context),
            Self::Rustls(stream) => Pin::new(stream.as_mut()).poll_flush(context),
            Self::Boring(stream) => Pin::new(stream.as_mut()).poll_flush(context),
        }
    }

    fn poll_shutdown(
        self: Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Raw(stream) => Pin::new(stream).poll_shutdown(context),
            Self::Rustls(stream) => Pin::new(stream.as_mut()).poll_shutdown(context),
            Self::Boring(stream) => Pin::new(stream.as_mut()).poll_shutdown(context),
        }
    }
}

#[derive(Debug, Clone)]
pub struct WebSocketConnectError {
    code: TransportErrorCode,
    operation: &'static str,
    reason: String,
    source: Option<std::sync::Arc<dyn std::error::Error + Send + Sync>>,
    status: Option<u16>,
    headers: HeaderMap,
    body: Option<String>,
}

impl WebSocketConnectError {
    pub fn from_tungstenite(operation: &'static str, error: tungstenite::Error) -> Self {
        match error {
            tungstenite::Error::Http(response) => {
                let status = response.status().as_u16();
                crate::observation::headers(Some(response.version()), status);
                let headers = response.headers().clone();
                let body = response
                    .body()
                    .as_ref()
                    .map(|body| String::from_utf8_lossy(body).trim().to_string())
                    .filter(|body| !body.is_empty());
                let mut reason = format!("HTTP error: {}", response.status());
                if let Some(body) = body.as_deref() {
                    reason.push_str(": ");
                    reason.push_str(body);
                }
                Self {
                    code: TransportErrorCode::WebSocketHandshakeRejected,
                    operation,
                    reason,
                    source: Some(std::sync::Arc::new(tungstenite::Error::Http(response))),
                    status: Some(status),
                    headers,
                    body,
                }
            }
            other => Self::with_source(
                TransportErrorCode::WebSocketHandshakeFailed,
                operation,
                other,
            ),
        }
    }

    pub fn new(
        code: TransportErrorCode,
        operation: &'static str,
        error: impl fmt::Display,
    ) -> Self {
        Self {
            code,
            operation,
            reason: error.to_string(),
            source: None,
            status: None,
            headers: HeaderMap::new(),
            body: None,
        }
    }

    pub fn with_source(
        code: TransportErrorCode,
        operation: &'static str,
        error: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        crate::observation::failure("transport.websocket", &error);
        Self {
            code,
            operation,
            reason: error.to_string(),
            source: Some(std::sync::Arc::new(error)),
            status: None,
            headers: HeaderMap::new(),
            body: None,
        }
    }
    pub fn from_transport(operation: &'static str, error: TransportError) -> Self {
        Self::with_source(error.code(), operation, error)
    }

    #[cfg(feature = "transport-fingerprint")]
    fn http_rejection(
        operation: &'static str,
        status: u16,
        headers: HeaderMap,
        body: Option<String>,
    ) -> Self {
        let mut reason = format!("HTTP error: {status}");
        if let Some(body) = body.as_deref().filter(|body| !body.is_empty()) {
            reason.push_str(": ");
            reason.push_str(body);
        }
        Self {
            code: TransportErrorCode::WebSocketHandshakeRejected,
            operation,
            reason,
            source: None,
            status: Some(status),
            headers,
            body,
        }
    }

    pub fn status(&self) -> Option<u16> {
        self.status
    }

    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    pub fn body(&self) -> Option<&str> {
        self.body.as_deref()
    }

    pub fn code(&self) -> TransportErrorCode {
        self.code
    }
}

impl fmt::Display for WebSocketConnectError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.operation, self.reason)
    }
}

impl std::error::Error for WebSocketConnectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn std::error::Error + 'static))
    }
}

pub struct WebSocketConnection<S>
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
{
    pub websocket: TransportWebSocketStream<S>,
    pub response_headers: HeaderMap,
}

pub async fn connect_websocket<S>(
    url: &str,
    headers: HeaderMap,
    stream: S,
    transport_profile: TransportFingerprint,
) -> Result<WebSocketConnection<S>, WebSocketConnectError>
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
{
    connect_websocket_inner(url, headers, stream, transport_profile, None).await
}

/// Record verified upstream TLS completion before attempting the WebSocket upgrade.
/// Plaintext `ws` connections leave the observer unset.
pub async fn connect_websocket_with_timing<S>(
    url: &str,
    headers: HeaderMap,
    stream: S,
    transport_profile: TransportFingerprint,
    observer: ConnectionTimingObserver,
) -> Result<WebSocketConnection<S>, WebSocketConnectError>
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
{
    connect_websocket_inner(url, headers, stream, transport_profile, Some(observer)).await
}

async fn connect_websocket_inner<S>(
    url: &str,
    headers: HeaderMap,
    stream: S,
    transport_profile: TransportFingerprint,
    observer: Option<ConnectionTimingObserver>,
) -> Result<WebSocketConnection<S>, WebSocketConnectError>
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
{
    let mut request = url.into_client_request().map_err(|error| {
        WebSocketConnectError::with_source(
            TransportErrorCode::WebSocketRequestBuildFailed,
            "build websocket request",
            error,
        )
    })?;
    request.headers_mut().extend(headers);

    #[cfg(not(feature = "transport-fingerprint"))]
    request.headers_mut().remove("sec-websocket-extensions");

    let io = websocket_io_for_profile(url, stream, &transport_profile, observer.as_ref()).await?;

    upgrade_websocket(url, request, io, transport_profile).await
}

/// Upgrade a caller-established stream, preserving the original URL and authority.
/// The caller is responsible for completing and verifying TLS for a `wss` URL.
#[cfg(feature = "transport-fingerprint")]
pub async fn connect_websocket_over_established_stream<S>(
    url: &str,
    headers: HeaderMap,
    stream: S,
    transport_profile: TransportFingerprint,
) -> Result<WebSocketConnection<S>, WebSocketConnectError>
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
{
    let mut request = url.into_client_request().map_err(|error| {
        WebSocketConnectError::with_source(
            TransportErrorCode::WebSocketRequestBuildFailed,
            "build websocket request",
            error,
        )
    })?;
    request.headers_mut().extend(headers);
    upgrade_websocket(
        url,
        request,
        TransportWebSocketIo::Raw(stream),
        transport_profile,
    )
    .await
}

const WEBSOCKET_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);

async fn upgrade_websocket<S>(
    url: &str,
    request: tungstenite::handshake::client::Request,
    io: TransportWebSocketIo<S>,
    transport_profile: TransportFingerprint,
) -> Result<WebSocketConnection<S>, WebSocketConnectError>
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
{
    #[cfg(feature = "transport-fingerprint")]
    {
        if transport_profile.uses_raw_http1() {
            return connect_websocket_raw_http1(
                url,
                request.headers().clone(),
                io,
                transport_profile,
            )
            .await;
        }
        let (websocket, response) =
            tokio::time::timeout(WEBSOCKET_HANDSHAKE_TIMEOUT, tokio_tungstenite::client_async(request, io))
                .await
                .map_err(|_| {
                    WebSocketConnectError::new(
                        TransportErrorCode::OperationTimedOut,
                        "connect websocket",
                        "websocket handshake timed out",
                    )
                })?
                .map_err(|error| WebSocketConnectError::from_tungstenite("connect websocket", error))?;
        crate::observation::headers(Some(response.version()), response.status().as_u16());
        Ok(WebSocketConnection {
            websocket: TransportWebSocketStream(TransportWebSocketStreamInner::Tungstenite(
                websocket,
            )),
            response_headers: response.headers().clone(),
        })
    }

    #[cfg(not(feature = "transport-fingerprint"))]
    {
        let _ = (url, transport_profile);
        let (websocket, response) =
            tokio::time::timeout(WEBSOCKET_HANDSHAKE_TIMEOUT, tokio_tungstenite::client_async(request, io))
                .await
                .map_err(|_| {
                    WebSocketConnectError::new(
                        TransportErrorCode::OperationTimedOut,
                        "connect websocket",
                        "websocket handshake timed out",
                    )
                })?
                .map_err(|error| WebSocketConnectError::from_tungstenite("connect websocket", error))?;
        crate::observation::headers(Some(response.version()), response.status().as_u16());
        Ok(WebSocketConnection {
            websocket,
            response_headers: response.headers().clone(),
        })
    }
}

#[cfg(feature = "transport-fingerprint")]
async fn connect_websocket_raw_http1<S>(
    url: &str,
    headers: HeaderMap,
    mut io: TransportWebSocketIo<S>,
    transport_profile: TransportFingerprint,
) -> Result<WebSocketConnection<S>, WebSocketConnectError>
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
{
    let timeout = Duration::from_secs(30);
    let websocket_key = generate_key();
    let request_bytes = crate::http::raw_http1::build_websocket_upgrade_request_bytes(
        url,
        &headers,
        &websocket_key,
        &transport_profile,
    )
    .map_err(|error| WebSocketConnectError::from_transport("build websocket request", error))?;
    crate::http::raw_http1::write_all_and_flush(&mut io, &request_bytes, timeout)
        .await
        .map_err(|error| WebSocketConnectError::from_transport("write websocket request", error))?;
    let response = crate::http::raw_http1::read_response_head(&mut io, timeout)
        .await
        .map_err(|error| WebSocketConnectError::from_transport("read websocket response", error))?;
    if response.status != 101 {
        let body = String::from_utf8(response.tail)
            .ok()
            .map(|body| body.trim().to_string())
            .filter(|body| !body.is_empty());
        return Err(WebSocketConnectError::http_rejection(
            "connect websocket",
            response.status,
            response.headers,
            body,
        ));
    }
    verify_websocket_accept(&response.headers, &websocket_key)?;
    let websocket = if let Some(config) = deflate::permessage_deflate_config(&response.headers) {
        TransportWebSocketStream(TransportWebSocketStreamInner::PerMessageDeflate(
            deflate::PerMessageDeflateWebSocketStream::new(io, response.tail, config),
        ))
    } else {
        TransportWebSocketStream(TransportWebSocketStreamInner::Tungstenite(
            tokio_tungstenite::WebSocketStream::from_partially_read(
                io,
                response.tail,
                Role::Client,
                None,
            )
            .await,
        ))
    };
    Ok(WebSocketConnection {
        websocket,
        response_headers: response.headers,
    })
}

#[cfg(feature = "transport-fingerprint")]
fn verify_websocket_accept(
    headers: &HeaderMap,
    websocket_key: &str,
) -> Result<(), WebSocketConnectError> {
    let Some(value) = headers
        .get("sec-websocket-accept")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
    else {
        return Err(WebSocketConnectError::new(
            TransportErrorCode::WebSocketAcceptHeaderMissing,
            "validate websocket response",
            "missing Sec-WebSocket-Accept",
        ));
    };
    let expected = expected_websocket_accept(websocket_key);
    if value != expected {
        return Err(WebSocketConnectError::new(
            TransportErrorCode::WebSocketAcceptHeaderInvalid,
            "validate websocket response",
            "invalid Sec-WebSocket-Accept",
        ));
    }
    Ok(())
}

#[cfg(feature = "transport-fingerprint")]
fn expected_websocket_accept(websocket_key: &str) -> String {
    use sha1::{Digest, Sha1};

    let mut sha1 = Sha1::new();
    sha1.update(websocket_key.as_bytes());
    sha1.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    base64::engine::general_purpose::STANDARD.encode(sha1.finalize())
}

async fn websocket_io_for_profile<S>(
    url: &str,
    stream: S,
    transport_profile: &TransportFingerprint,
    observer: Option<&ConnectionTimingObserver>,
) -> Result<TransportWebSocketIo<S>, WebSocketConnectError>
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
{
    let parsed = reqwest::Url::parse(url).map_err(|error| {
        WebSocketConnectError::with_source(
            TransportErrorCode::WebSocketUrlInvalid,
            "parse websocket URL",
            error,
        )
    })?;
    match parsed.scheme() {
        "ws" => {
            #[cfg(feature = "transport-fingerprint")]
            {
                Ok(TransportWebSocketIo::Raw(stream))
            }
            #[cfg(not(feature = "transport-fingerprint"))]
            {
                Ok(TransportWebSocketIo::Plain(stream))
            }
        }
        "wss" => {
            let host = parsed
                .host_str()
                .ok_or_else(|| {
                    WebSocketConnectError::new(
                        TransportErrorCode::WebSocketUrlHostMissing,
                        "parse websocket URL",
                        "missing host",
                    )
                })?
                .to_string();
            #[cfg(feature = "transport-fingerprint")]
            if transport_profile.uses_btls() {
                let tls = crate::fingerprint::connect_btls_tls(
                    stream,
                    &host,
                    transport_profile,
                    Duration::from_secs(30),
                )
                .await
                .map_err(|error| {
                    WebSocketConnectError::from_transport("connect websocket TLS", error)
                })?;
                if let Some(observer) = observer {
                    observer.mark_tls_complete();
                }
                return Ok(TransportWebSocketIo::Boring(Box::new(tls)));
            }
            #[cfg(not(feature = "transport-fingerprint"))]
            let host = host
                .strip_prefix('[')
                .and_then(|host| host.strip_suffix(']'))
                .unwrap_or(&host);
            let server_name =
                rustls_pki_types::ServerName::try_from(host.to_string()).map_err(|error| {
                    WebSocketConnectError::with_source(
                        TransportErrorCode::TlsServerNameInvalid,
                        "build websocket SNI",
                        error,
                    )
                })?;
            let tls = tokio::time::timeout(
                WEBSOCKET_HANDSHAKE_TIMEOUT,
                tokio_rustls::TlsConnector::from(client_config_for_fingerprint(transport_profile))
                    .connect(server_name, stream),
            )
            .await
            .map_err(|_| {
                WebSocketConnectError::new(
                    TransportErrorCode::TlsHandshakeTimedOut,
                    "connect websocket TLS",
                    "websocket TLS handshake timed out",
                )
            })?
            .map_err(|error| {
                WebSocketConnectError::with_source(
                    TransportErrorCode::TlsHandshakeFailed,
                    "connect websocket TLS",
                    error,
                )
            })?;
            if let Some(observer) = observer {
                observer.mark_tls_complete();
            }
            #[cfg(feature = "transport-fingerprint")]
            {
                Ok(TransportWebSocketIo::Rustls(Box::new(tls)))
            }
            #[cfg(not(feature = "transport-fingerprint"))]
            {
                Ok(TransportWebSocketIo::Rustls(tls))
            }
        }
        other => Err(WebSocketConnectError::new(
            TransportErrorCode::WebSocketSchemeUnsupported,
            "parse websocket URL",
            format!("unsupported websocket scheme {other}"),
        )),
    }
}

pub fn websocket_target(url: &str) -> TransportResult<String> {
    let parsed = reqwest::Url::parse(url.trim()).map_err(|error| {
        TransportError::with_source(
            TransportErrorCode::WebSocketUrlInvalid,
            "parse websocket URL",
            error,
        )
    })?;
    let host = parsed.host_str().ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::WebSocketUrlHostMissing,
            "websocket URL is missing host",
        )
    })?;
    let port = parsed.port_or_known_default().ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::WebSocketUrlPortMissing,
            "websocket URL is missing port",
        )
    })?;
    Ok(format!("{host}:{port}"))
}

pub fn split_target_host_port(target: &str) -> TransportResult<(&str, u16)> {
    let (host, port) = target.rsplit_once(':').ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::TcpTargetPortMissing,
            "target is missing port",
        )
    })?;
    let port = port.parse::<u16>().map_err(|error| {
        TransportError::with_source(
            TransportErrorCode::TcpTargetPortInvalid,
            "target port is invalid",
            error,
        )
    })?;
    Ok((host, port))
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum WebSocketPingOutcome {
    Pong,
    Closed(String),
    TextBeforePong,
    BinaryBeforePong,
    StreamClosed,
    Timeout,
    Transport(String),
}

impl WebSocketPingOutcome {
    pub fn is_pong(&self) -> bool {
        matches!(self, Self::Pong)
    }

    pub fn reason(&self) -> String {
        match self {
            Self::Pong => "pong received".to_string(),
            Self::Closed(reason) => reason.clone(),
            Self::TextBeforePong => "received text frame before pong".to_string(),
            Self::BinaryBeforePong => "received binary frame before pong".to_string(),
            Self::StreamClosed => "websocket closed before pong".to_string(),
            Self::Timeout => "pong timed out".to_string(),
            Self::Transport(error) => error.clone(),
        }
    }
}

pub async fn send_ping_and_wait_for_pong<W, R>(
    write: &mut W,
    read: &mut R,
    timeout: Duration,
) -> WebSocketPingOutcome
where
    W: Sink<Message, Error = tungstenite::Error> + Unpin,
    R: Stream<Item = Result<Message, tungstenite::Error>> + Unpin,
{
    match tokio::time::timeout(timeout, write.send(Message::Ping(Vec::new()))).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => return WebSocketPingOutcome::Transport(error.to_string()),
        Err(_) => return WebSocketPingOutcome::Timeout,
    }

    match tokio::time::timeout(timeout, async {
        loop {
            let Some(message) = read.next().await else {
                return WebSocketPingOutcome::StreamClosed;
            };
            match message {
                Ok(Message::Pong(_)) => return WebSocketPingOutcome::Pong,
                Ok(Message::Ping(bytes)) => {
                    if let Err(error) = write.send(Message::Pong(bytes)).await {
                        return WebSocketPingOutcome::Transport(error.to_string());
                    }
                }
                Ok(Message::Close(frame)) => {
                    let reason = frame
                        .map(|frame| frame.reason.to_string())
                        .filter(|reason| !reason.trim().is_empty())
                        .unwrap_or_else(|| "websocket closed before pong".to_string());
                    return WebSocketPingOutcome::Closed(reason);
                }
                Ok(Message::Text(_)) => return WebSocketPingOutcome::TextBeforePong,
                Ok(Message::Binary(_)) => return WebSocketPingOutcome::BinaryBeforePong,
                Ok(Message::Frame(_)) => {}
                Err(error) => return WebSocketPingOutcome::Transport(error.to_string()),
            }
        }
    })
    .await
    {
        Ok(outcome) => outcome,
        Err(_) => WebSocketPingOutcome::Timeout,
    }
}

pub async fn send_ping_and_wait_for_pong_on_stream<S>(
    websocket: &mut S,
    timeout: Duration,
) -> WebSocketPingOutcome
where
    S: Sink<Message, Error = tungstenite::Error>
        + Stream<Item = Result<Message, tungstenite::Error>>
        + Unpin,
{
    match tokio::time::timeout(timeout, websocket.send(Message::Ping(Vec::new()))).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => return WebSocketPingOutcome::Transport(error.to_string()),
        Err(_) => return WebSocketPingOutcome::Timeout,
    }

    match tokio::time::timeout(timeout, async {
        loop {
            let Some(message) = websocket.next().await else {
                return WebSocketPingOutcome::StreamClosed;
            };
            match message {
                Ok(Message::Pong(_)) => return WebSocketPingOutcome::Pong,
                Ok(Message::Ping(bytes)) => {
                    if let Err(error) = websocket.send(Message::Pong(bytes)).await {
                        return WebSocketPingOutcome::Transport(error.to_string());
                    }
                }
                Ok(Message::Close(frame)) => {
                    let reason = frame
                        .map(|frame| frame.reason.to_string())
                        .filter(|reason| !reason.trim().is_empty())
                        .unwrap_or_else(|| "websocket closed before pong".to_string());
                    return WebSocketPingOutcome::Closed(reason);
                }
                Ok(Message::Text(_)) => return WebSocketPingOutcome::TextBeforePong,
                Ok(Message::Binary(_)) => return WebSocketPingOutcome::BinaryBeforePong,
                Ok(Message::Frame(_)) => {}
                Err(error) => return WebSocketPingOutcome::Transport(error.to_string()),
            }
        }
    })
    .await
    {
        Ok(outcome) => outcome,
        Err(_) => WebSocketPingOutcome::Timeout,
    }
}
