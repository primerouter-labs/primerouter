use super::content_encoding::{content_encodings, decode_body_stream, response_has_no_body};
use crate::error::{TransportError, TransportErrorCode, TransportResult, error_with_sources};
use crate::observation;
use crate::tls::{
    ConnectionTimingObserver, TransportFingerprint, WireHeader, WireHeaderSource,
    client_config_for_fingerprint,
};
use bytes::Bytes;
use futures_util::{StreamExt, TryStreamExt};
use http_body_util::{BodyExt, Full, StreamBody, combinators::BoxBody};
use hyper::body::{Frame, Incoming};
use hyper::client::conn::{http1, http2};
use hyper::header::{CONTENT_ENCODING, CONTENT_LENGTH, HOST, HeaderMap, HeaderName, HeaderValue};
use hyper::{Method, Request};
use hyper_util::rt::{TokioExecutor, TokioIo};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::TlsConnector;
use tracing::Instrument;

/// One piece of a request body.
#[derive(Debug, Clone)]
pub enum BodyPiece {
    /// These bytes, as they are.
    Bytes(Bytes),
    /// The standard base64 text of these bytes. It is written as the request is sent, a chunk at a
    /// time, so the text of a large file is never held whole next to the file.
    Base64(Bytes),
    /// A range of the standard base64 text, measured in encoded bytes.
    Base64Range {
        bytes: Bytes,
        start: usize,
        len: usize,
    },
}

impl BodyPiece {
    fn len(&self) -> usize {
        match self {
            Self::Bytes(bytes) => bytes.len(),
            Self::Base64(bytes) => bytes.len().div_ceil(3) * 4,
            Self::Base64Range { len, .. } => *len,
        }
    }

    /// The bytes this piece is, in chunks produced one at a time.
    fn chunks(self) -> Box<dyn Iterator<Item = Bytes> + Send + Sync> {
        /// Chunks of source bytes whose base64 text is joined with the next chunk's: a multiple of 3.
        const CHUNK: usize = 3 * 1024 * 1024;
        match self {
            Self::Bytes(bytes) => Box::new(std::iter::once(bytes)),
            Self::Base64(bytes) => {
                let len = bytes.len().div_ceil(3) * 4;
                Self::Base64Range {
                    bytes,
                    start: 0,
                    len,
                }
                .chunks()
            }
            Self::Base64Range { bytes, start, len } => {
                let encoded_end = start + len;
                let source_start = start / 4 * 3;
                let source_end = (encoded_end.div_ceil(4) * 3).min(bytes.len());
                Box::new(
                    (source_start..source_end)
                        .step_by(CHUNK)
                        .map(move |offset| {
                            use base64::Engine as _;
                            let end = (offset + CHUNK).min(source_end);
                            let encoded = Bytes::from(
                                base64::engine::general_purpose::STANDARD
                                    .encode(&bytes[offset..end]),
                            );
                            let encoded_offset = offset / 3 * 4;
                            let range_start = start.saturating_sub(encoded_offset);
                            let range_end = (encoded_end - encoded_offset).min(encoded.len());
                            encoded.slice(range_start..range_end)
                        }),
                )
            }
        }
    }
}

/// What a request sends as its body: the pieces it is written from, in order. A large body made of
/// ranges of texts the caller already holds is sent from them, without joining them first.
#[derive(Debug, Clone, Default)]
pub struct HttpRequestBody {
    pieces: Vec<BodyPiece>,
    len: usize,
}

impl HttpRequestBody {
    /// A body of these bytes in order.
    pub fn new(parts: Vec<Bytes>) -> Self {
        Self::from_pieces(parts.into_iter().map(BodyPiece::Bytes).collect())
    }

    /// An empty piece is not a piece: a body of no bytes has none, and is sent as an empty body.
    pub fn from_pieces(mut pieces: Vec<BodyPiece>) -> Self {
        pieces.retain(|piece| piece.len() > 0);
        let len = pieces.iter().map(BodyPiece::len).sum();
        Self { pieces, len }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn pieces(&self) -> &[BodyPiece] {
        &self.pieces
    }

    /// The whole body as one buffer: the only piece as it is, or the pieces joined and written.
    pub fn into_bytes(mut self) -> Bytes {
        match self.pieces.as_slice() {
            [] => return Bytes::new(),
            [BodyPiece::Bytes(_)] => {
                let Some(BodyPiece::Bytes(bytes)) = self.pieces.pop() else {
                    unreachable!("one bytes piece")
                };
                return bytes;
            }
            _ => {}
        }
        let mut joined = Vec::with_capacity(self.len);
        for piece in self.pieces {
            for chunk in piece.chunks() {
                joined.extend_from_slice(&chunk);
            }
        }
        Bytes::from(joined)
    }

    pub fn into_vec(self) -> Vec<u8> {
        self.into_bytes().into()
    }

    pub fn to_vec(&self) -> Vec<u8> {
        self.clone().into_vec()
    }

    /// Consume the body as source-backed byte chunks, encoding base64 windows on demand.
    pub fn chunks(self) -> impl Iterator<Item = Bytes> + Send + Sync {
        self.pieces.into_iter().flat_map(BodyPiece::chunks)
    }

    fn into_hyper(self) -> RequestBody {
        match self.pieces.as_slice() {
            [] => Full::new(Bytes::new()).boxed(),
            [BodyPiece::Bytes(_)] => Full::new(self.into_bytes()).boxed(),
            _ => BoxBody::new(StreamBody::new(futures_util::stream::iter(
                self.chunks()
                    .map(|chunk| Ok::<_, std::convert::Infallible>(Frame::data(chunk))),
            ))),
        }
    }

    fn into_reqwest(self) -> reqwest::Body {
        match self.pieces.as_slice() {
            [] | [BodyPiece::Bytes(_)] => reqwest::Body::from(self.into_bytes()),
            _ => reqwest::Body::wrap_stream(futures_util::stream::iter(
                self.chunks().map(Ok::<_, std::convert::Infallible>),
            )),
        }
    }
}

impl From<Vec<u8>> for HttpRequestBody {
    fn from(body: Vec<u8>) -> Self {
        Self::new(vec![Bytes::from(body)])
    }
}

impl From<Bytes> for HttpRequestBody {
    fn from(body: Bytes) -> Self {
        Self::new(vec![body])
    }
}

/// The body of a request handed to hyper.
pub type RequestBody = BoxBody<Bytes, std::convert::Infallible>;

#[derive(Debug, Clone)]
pub struct AsyncHttpRequest {
    method: Method,
    url: String,
    headers: HeaderMap,
    body: Option<HttpRequestBody>,
    transport_profile: TransportFingerprint,
    connection_timing: Option<ConnectionTimingObserver>,
    dns_overrides: Vec<(String, Vec<SocketAddr>)>,
    block_redirects: bool,
    fingerprint_pool_partition: Option<String>,
}

impl AsyncHttpRequest {
    pub fn get(url: impl Into<String>) -> Self {
        Self::new(Method::GET, url)
    }

    pub fn head(url: impl Into<String>) -> Self {
        Self::new(Method::HEAD, url)
    }

    pub fn post(url: impl Into<String>) -> Self {
        Self::new(Method::POST, url)
    }

    pub fn delete(url: impl Into<String>) -> Self {
        Self::new(Method::DELETE, url)
    }

    pub fn new(method: Method, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: HeaderMap::new(),
            body: None,
            transport_profile: TransportFingerprint::default(),
            connection_timing: None,
            dns_overrides: Vec::new(),
            block_redirects: false,
            fingerprint_pool_partition: None,
        }
    }

    pub fn bearer_auth(mut self, token: &str) -> TransportResult<Self> {
        self.headers.insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {}", token.trim())).map_err(|error| {
                TransportError::with_source(
                    TransportErrorCode::RequestAuthorizationHeaderInvalid,
                    "authorization header value is invalid",
                    error,
                )
            })?,
        );
        Ok(self)
    }

    pub fn header(mut self, name: &'static str, value: &str) -> TransportResult<Self> {
        self.headers.insert(
            HeaderName::from_static(name),
            HeaderValue::from_str(value).map_err(|error| {
                TransportError::with_source(
                    TransportErrorCode::RequestHeaderValueInvalid,
                    format!("request header {name} value is invalid"),
                    error,
                )
            })?,
        );
        Ok(self)
    }

    pub fn headers(mut self, headers: HeaderMap) -> Self {
        self.headers.extend(headers);
        self
    }

    pub fn json(mut self, value: &serde_json::Value) -> TransportResult<Self> {
        self.headers
            .entry("content-type")
            .or_insert(HeaderValue::from_static("application/json"));
        self.body = Some(
            serde_json::to_vec(value)
                .map_err(|error| {
                    TransportError::with_source(
                        TransportErrorCode::RequestJsonSerializationFailed,
                        "serialize HTTP request JSON body",
                        error,
                    )
                })?
                .into(),
        );
        Ok(self)
    }

    pub fn form(mut self, values: &[(&str, &str)]) -> TransportResult<Self> {
        self.headers
            .entry("content-type")
            .or_insert(HeaderValue::from_static(
                "application/x-www-form-urlencoded",
            ));
        let mut serializer = form_urlencoded::Serializer::new(String::new());
        for (key, value) in values {
            serializer.append_pair(key, value);
        }
        self.body = Some(serializer.finish().into_bytes().into());
        Ok(self)
    }

    pub fn body(mut self, body: Vec<u8>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// Use an already assembled body while retaining its source pieces.
    pub fn request_body(mut self, body: HttpRequestBody) -> Self {
        self.body = Some(body);
        self
    }

    /// A body written from the pieces it is made of, in order, without joining them.
    pub fn body_parts(mut self, parts: Vec<Bytes>) -> Self {
        self.body = Some(HttpRequestBody::new(parts));
        self
    }

    /// The same for pieces that may be written as the request is sent (`BodyPiece::Base64`).
    pub fn body_pieces(mut self, pieces: Vec<BodyPiece>) -> Self {
        self.body = Some(HttpRequestBody::from_pieces(pieces));
        self
    }

    pub fn transport_profile(mut self, transport_profile: TransportFingerprint) -> Self {
        self.transport_profile = transport_profile;
        self
    }

    /// Observe a new upstream TLS handshake; reqwest and reused pools leave it unset.
    pub fn with_connection_timing(mut self, observer: ConnectionTimingObserver) -> Self {
        self.connection_timing = Some(observer);
        self
    }

    pub(crate) fn restart_connection_timing(&self) {
        if let Some(observer) = &self.connection_timing {
            observer.restart(Instant::now());
        }
    }

    pub(crate) fn mark_tls_complete(&self) {
        if let Some(observer) = &self.connection_timing {
            observer.mark_tls_complete();
        }
    }

    pub fn fingerprint_pool_partition(mut self, partition: impl Into<String>) -> Self {
        let partition = partition.into();
        self.fingerprint_pool_partition = (!partition.trim().is_empty()).then_some(partition);
        self
    }

    pub fn resolve_to_addrs<A>(mut self, domain: impl Into<String>, addrs: A) -> Self
    where
        A: IntoIterator<Item = SocketAddr>,
    {
        self.dns_overrides
            .push((domain.into(), addrs.into_iter().collect()));
        self
    }

    pub fn block_redirects(mut self, block: bool) -> Self {
        self.block_redirects = block;
        self
    }

    pub fn block_redirects_value(&self) -> bool {
        self.block_redirects
    }

    pub fn method(&self) -> &Method {
        &self.method
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn transport_profile_value(&self) -> TransportFingerprint {
        self.transport_profile.clone()
    }

    pub fn into_parts(
        self,
    ) -> (
        Method,
        String,
        HeaderMap,
        Option<HttpRequestBody>,
        TransportFingerprint,
    ) {
        (
            self.method,
            self.url,
            self.headers,
            self.body,
            self.transport_profile,
        )
    }

    pub(crate) fn dns_overrides(&self) -> &[(String, Vec<SocketAddr>)] {
        &self.dns_overrides
    }

    pub fn fingerprint_pool_partition_value(&self) -> Option<&str> {
        self.fingerprint_pool_partition.as_deref()
    }
}

#[derive(Debug, Clone)]
pub struct AsyncHttpResponse {
    status: u16,
    version: Option<hyper::Version>,
    headers: HeaderMap,
    body: Bytes,
}

impl AsyncHttpResponse {
    pub fn new(
        status: u16,
        version: Option<hyper::Version>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Self {
        Self {
            status,
            version,
            headers,
            body,
        }
    }

    pub fn version(&self) -> Option<hyper::Version> {
        self.version
    }

    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    pub fn text(&self) -> TransportResult<String> {
        String::from_utf8(self.body.to_vec()).map_err(|error| {
            TransportError::with_source(
                TransportErrorCode::ResponseBodyUtf8Invalid,
                "HTTP response body is not valid UTF-8",
                error,
            )
        })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.body
    }
}

pub type AsyncHttpByteStream =
    Pin<Box<dyn futures_util::Stream<Item = TransportResult<Bytes>> + Send + 'static>>;

pub struct AsyncHttpStreamingResponse {
    status: u16,
    version: Option<hyper::Version>,
    headers: HeaderMap,
    body: AsyncHttpByteStream,
}

impl AsyncHttpStreamingResponse {
    pub fn new(
        status: u16,
        version: Option<hyper::Version>,
        headers: HeaderMap,
        body: AsyncHttpByteStream,
    ) -> Self {
        Self {
            status,
            version,
            headers,
            body,
        }
    }

    pub fn version(&self) -> Option<hyper::Version> {
        self.version
    }

    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    pub fn into_body(self) -> AsyncHttpByteStream {
        observation::body(self.body)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HttpProtocol {
    Http1,
    Http2,
}

pub async fn timeout_future<T>(
    timeout: Duration,
    code: TransportErrorCode,
    detail: &'static str,
    future: impl Future<Output = T>,
) -> TransportResult<T> {
    // This helper also wraps each streamed read/write. The enclosing transport
    // stage owns the span; deadlines retain counters, timings and failures.
    let mut activity = observation::Activity::measured(code.as_str());
    let result = tokio::time::timeout(timeout, future)
        .await
        .map_err(|source| TransportError::with_source(code, detail, source));
    activity.result(&result);
    result
}

/// Verify upstream TLS over an established stream without sending an HTTP request.
pub async fn verify_https_over_stream<S>(
    parsed: reqwest::Url,
    stream: S,
    transport_profile: TransportFingerprint,
    timeout: Duration,
) -> TransportResult<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    if parsed.scheme() != "https" {
        return Err(TransportError::new(
            TransportErrorCode::HttpsSchemeRequired,
            "HTTPS transport requires https URL",
        ));
    }
    let host = parsed.host_str().ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::HttpsUrlHostMissing,
            "HTTPS URL is missing host",
        )
    })?;
    #[cfg(feature = "transport-fingerprint")]
    if transport_profile.uses_btls() {
        crate::fingerprint::connect_btls_tls(stream, host, &transport_profile, timeout).await?;
        return Ok(());
    }
    let server_name =
        rustls_pki_types::ServerName::try_from(host.to_string()).map_err(|error| {
            TransportError::with_source(
                TransportErrorCode::TlsServerNameInvalid,
                "TLS server name is invalid",
                error,
            )
        })?;
    timeout_future(
        timeout,
        TransportErrorCode::TlsHandshakeTimedOut,
        "TLS handshake timed out",
        TlsConnector::from(client_config_for_fingerprint(&transport_profile))
            .connect(server_name, stream),
    )
    .await?
    .map_err(|error| {
        observation::failure("transport.io", &error);
        TransportError::io(
            TransportErrorCode::TlsHandshakeFailed,
            "TLS handshake failed",
            error,
        )
    })?;
    Ok(())
}

pub async fn send_https_over_stream<S>(
    request: AsyncHttpRequest,
    parsed: reqwest::Url,
    stream: S,
    timeout: Duration,
) -> TransportResult<AsyncHttpResponse>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    if parsed.scheme() != "https" {
        return Err(TransportError::new(
            TransportErrorCode::HttpsSchemeRequired,
            "HTTPS transport requires https URL",
        ));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::HttpsUrlHostMissing,
                "HTTPS URL is missing host",
            )
        })?
        .to_string();
    #[cfg(feature = "transport-fingerprint")]
    if request.transport_profile_value().uses_btls() {
        let profile = request.transport_profile_value();
        let tls = crate::fingerprint::connect_btls_tls(stream, &host, &profile, timeout).await?;
        request.mark_tls_complete();
        let protocol = if tls.ssl().selected_alpn_protocol() == Some(b"h2") {
            HttpProtocol::Http2
        } else {
            HttpProtocol::Http1
        };
        if protocol == HttpProtocol::Http1 && profile.uses_raw_http1() {
            return crate::http::raw_http1::send_raw_http1_over_stream(
                tls, request, &parsed, &host, timeout,
            )
            .await;
        }
        let request = build_hyper_request(request, &parsed, &host, protocol)?;
        return match protocol {
            HttpProtocol::Http1 => send_http1_over_stream(tls, request, timeout).await,
            HttpProtocol::Http2 => {
                send_http2_over_stream_with_profile(tls, request, timeout, profile).await
            }
        };
    }
    let server_name = rustls_pki_types::ServerName::try_from(host.clone()).map_err(|error| {
        TransportError::with_source(
            TransportErrorCode::TlsServerNameInvalid,
            "TLS server name is invalid",
            error,
        )
    })?;
    let tls = timeout_future(
        timeout,
        TransportErrorCode::TlsHandshakeTimedOut,
        "TLS handshake timed out",
        TlsConnector::from(client_config_for_fingerprint(
            &request.transport_profile_value(),
        ))
        .connect(server_name, stream),
    )
    .await?
    .map_err(|error| {
        observation::failure("transport.io", &error);
        TransportError::io(
            TransportErrorCode::TlsHandshakeFailed,
            "TLS handshake failed",
            error,
        )
    })?;
    request.mark_tls_complete();
    let negotiated_protocol = tls
        .get_ref()
        .1
        .alpn_protocol()
        .map(|protocol| protocol.to_vec());
    let protocol = match negotiated_protocol.as_deref() {
        Some(b"h2") => HttpProtocol::Http2,
        _ => HttpProtocol::Http1,
    };
    #[cfg(feature = "transport-fingerprint")]
    if protocol == HttpProtocol::Http1 && request.transport_profile_value().uses_raw_http1() {
        return crate::http::raw_http1::send_raw_http1_over_stream(
            tls, request, &parsed, &host, timeout,
        )
        .await;
    }
    let transport_profile = request.transport_profile_value();
    let request = build_hyper_request(request, &parsed, &host, protocol)?;
    match protocol {
        HttpProtocol::Http1 => send_http1_over_stream(tls, request, timeout).await,
        HttpProtocol::Http2 => {
            send_http2_over_stream_with_profile(tls, request, timeout, transport_profile).await
        }
    }
}

pub async fn send_https_stream_over_stream<S>(
    request: AsyncHttpRequest,
    parsed: reqwest::Url,
    stream: S,
    timeout: Duration,
) -> TransportResult<AsyncHttpStreamingResponse>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    if parsed.scheme() != "https" {
        return Err(TransportError::new(
            TransportErrorCode::HttpsSchemeRequired,
            "HTTPS transport requires https URL",
        ));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::HttpsUrlHostMissing,
                "HTTPS URL is missing host",
            )
        })?
        .to_string();
    #[cfg(feature = "transport-fingerprint")]
    if request.transport_profile_value().uses_btls() {
        let profile = request.transport_profile_value();
        let tls = crate::fingerprint::connect_btls_tls(stream, &host, &profile, timeout).await?;
        request.mark_tls_complete();
        let protocol = if tls.ssl().selected_alpn_protocol() == Some(b"h2") {
            HttpProtocol::Http2
        } else {
            HttpProtocol::Http1
        };
        if protocol == HttpProtocol::Http1 && profile.uses_raw_http1() {
            return crate::http::raw_http1::send_raw_http1_stream_over_stream(
                tls, request, &parsed, &host, timeout,
            )
            .await;
        }
        let request = build_hyper_request(request, &parsed, &host, protocol)?;
        return match protocol {
            HttpProtocol::Http1 => send_http1_stream_over_stream(tls, request, timeout).await,
            HttpProtocol::Http2 => {
                send_http2_stream_over_stream_with_profile(tls, request, timeout, profile).await
            }
        };
    }
    let server_name = rustls_pki_types::ServerName::try_from(host.clone()).map_err(|error| {
        TransportError::with_source(
            TransportErrorCode::TlsServerNameInvalid,
            "TLS server name is invalid",
            error,
        )
    })?;
    let tls = timeout_future(
        timeout,
        TransportErrorCode::TlsHandshakeTimedOut,
        "TLS handshake timed out",
        TlsConnector::from(client_config_for_fingerprint(
            &request.transport_profile_value(),
        ))
        .connect(server_name, stream),
    )
    .await?
    .map_err(|error| {
        observation::failure("transport.io", &error);
        TransportError::io(
            TransportErrorCode::TlsHandshakeFailed,
            "TLS handshake failed",
            error,
        )
    })?;
    request.mark_tls_complete();
    let negotiated_protocol = tls
        .get_ref()
        .1
        .alpn_protocol()
        .map(|protocol| protocol.to_vec());
    let protocol = match negotiated_protocol.as_deref() {
        Some(b"h2") => HttpProtocol::Http2,
        _ => HttpProtocol::Http1,
    };
    #[cfg(feature = "transport-fingerprint")]
    if protocol == HttpProtocol::Http1 && request.transport_profile_value().uses_raw_http1() {
        return crate::http::raw_http1::send_raw_http1_stream_over_stream(
            tls, request, &parsed, &host, timeout,
        )
        .await;
    }
    let transport_profile = request.transport_profile_value();
    let request = build_hyper_request(request, &parsed, &host, protocol)?;
    match protocol {
        HttpProtocol::Http1 => send_http1_stream_over_stream(tls, request, timeout).await,
        HttpProtocol::Http2 => {
            send_http2_stream_over_stream_with_profile(tls, request, timeout, transport_profile)
                .await
        }
    }
}

/// Send a streaming plaintext HTTP/1.1 request over an established byte stream.
pub async fn send_http_stream_over_stream<S>(
    request: AsyncHttpRequest,
    parsed: reqwest::Url,
    stream: S,
    timeout: Duration,
) -> TransportResult<AsyncHttpStreamingResponse>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    if parsed.scheme() != "http" {
        return Err(TransportError::new(
            TransportErrorCode::HttpsSchemeRequired,
            "plaintext HTTP transport requires http URL",
        ));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::HttpsUrlHostMissing,
                "HTTP URL is missing host",
            )
        })?
        .to_string();
    let block_redirects = request.block_redirects_value();
    let hyper_request = build_hyper_request(request, &parsed, &host, HttpProtocol::Http1)?;
    let response = send_http1_stream_over_stream(stream, hyper_request, timeout).await?;
    if block_redirects {
        crate::ssrf::check_redirect_blocked(response.status())?;
    }
    Ok(response)
}

#[derive(Debug)]
pub enum ConnectorHttpError<E> {
    Connect(E),
    Transport(TransportError),
}

/// Send a streaming HTTPS request over a lazily-opened underlying byte stream.
///
/// When partitioned transport pooling is enabled and the request carries a pool
/// partition, this checks the per-partition HTTP/1.1 or HTTP/2 pool BEFORE
/// calling `connect`. On a pool hit `connect` is never invoked and any attached
/// `ConnectionTimingObserver` remains unset (`None`).
pub async fn send_https_stream_with_connector<S, E, F, Fut>(
    request: AsyncHttpRequest,
    parsed: reqwest::Url,
    timeout: Duration,
    mut connect: F,
) -> Result<AsyncHttpStreamingResponse, ConnectorHttpError<E>>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<S, E>>,
{
    let block_redirects = request.block_redirects_value();
    #[cfg(feature = "transport-fingerprint")]
    {
        let profile = request.transport_profile_value();
        if profile.uses_btls() || profile.uses_raw_http1() || profile.uses_partitioned_pool() {
            let response = crate::fingerprint::send_fingerprinted_https_stream_with_connector(
                request, parsed, timeout, connect,
            )
            .await?;
            if block_redirects {
                crate::ssrf::check_redirect_blocked(response.status())
                    .map_err(ConnectorHttpError::Transport)?;
            }
            return Ok(response);
        }
    }
    request.restart_connection_timing();
    let stream = connect().await.map_err(ConnectorHttpError::Connect)?;
    let response = send_https_stream_over_stream(request, parsed, stream, timeout)
        .await
        .map_err(ConnectorHttpError::Transport)?;
    if block_redirects {
        crate::ssrf::check_redirect_blocked(response.status())
            .map_err(ConnectorHttpError::Transport)?;
    }
    Ok(response)
}

pub async fn send_http_request(
    request: AsyncHttpRequest,
    timeout: Duration,
) -> TransportResult<AsyncHttpResponse> {
    #[cfg(feature = "transport-fingerprint")]
    if request.transport_profile_value().uses_btls()
        || request.transport_profile_value().uses_raw_http1()
    {
        let response = send_streaming_http_request(request, timeout).await?;
        return crate::http::raw_http1::collect_raw_http1_response(response).await;
    }
    let cached_client = pooled_reqwest_client_for_request(&request, timeout)?;
    let dns_overrides = request.dns_overrides().to_vec();
    let block_redirects = request.block_redirects_value();
    let (method, url, headers, body, transport_profile) = request.into_parts();
    let client = match cached_client {
        Some(client) => client,
        None => build_reqwest_client(timeout, transport_profile, &dns_overrides)?,
    };
    let headers_has_length = headers.contains_key(CONTENT_LENGTH);
    let mut builder = client.request(method, url).headers(headers);
    if let Some(body) = body {
        if body.pieces().len() > 1 && !headers_has_length {
            builder = builder.header(CONTENT_LENGTH, body.len());
        }
        builder = builder.body(body.into_reqwest());
    }
    let response = observation::observe("transport.reqwest.headers", builder.send())
        .await
        .map_err(|error| {
            transport_reqwest_error(TransportErrorCode::HttpRequestSendFailed, error)
        })?;
    let status = response.status().as_u16();
    let version = Some(response.version());
    observation::headers(version, status);
    if block_redirects {
        crate::ssrf::check_redirect_blocked(status)?;
    }
    let headers = response.headers().clone();
    let body = response.bytes().await.map_err(|error| {
        transport_reqwest_error(TransportErrorCode::HttpResponseBodyReadFailed, error)
    })?;
    Ok(AsyncHttpResponse::new(status, version, headers, body))
}

pub async fn send_streaming_http_request(
    request: AsyncHttpRequest,
    timeout: Duration,
) -> TransportResult<AsyncHttpStreamingResponse> {
    #[cfg(feature = "transport-fingerprint")]
    if request.transport_profile_value().uses_btls()
        || request.transport_profile_value().uses_raw_http1()
    {
        let parsed = reqwest::Url::parse(request.url()).map_err(|error| {
            observation::failure("transport.fingerprint", &error);
            TransportError::with_source(
                TransportErrorCode::FingerprintUrlInvalid,
                "parse fingerprinted HTTPS URL",
                error,
            )
        })?;
        let connect_parsed = parsed.clone();
        let dns_overrides = request.dns_overrides().to_vec();
        let block_redirects = request.block_redirects_value();
        let response = crate::fingerprint::send_fingerprinted_https_stream_with_connector(
            request,
            parsed,
            timeout,
            move || {
                let connect_parsed = connect_parsed.clone();
                let dns_overrides = dns_overrides.clone();
                async move {
                    crate::fingerprint::connect_https_tcp(&connect_parsed, &dns_overrides, timeout)
                        .await
                }
            },
        )
        .await
        .map_err(|error| match error {
            ConnectorHttpError::Connect(error) | ConnectorHttpError::Transport(error) => error,
        })?;
        if block_redirects {
            crate::ssrf::check_redirect_blocked(response.status())?;
        }
        return Ok(response);
    }
    let cached_client = pooled_reqwest_client_for_request(&request, timeout)?;
    let dns_overrides = request.dns_overrides().to_vec();
    let block_redirects = request.block_redirects_value();
    let (method, url, headers, body, transport_profile) = request.into_parts();
    let client = match cached_client {
        Some(client) => client,
        None => build_reqwest_client(timeout, transport_profile, &dns_overrides)?,
    };
    let headers_has_length = headers.contains_key(CONTENT_LENGTH);
    let mut builder = client.request(method, url).headers(headers);
    if let Some(body) = body {
        if body.pieces().len() > 1 && !headers_has_length {
            builder = builder.header(CONTENT_LENGTH, body.len());
        }
        builder = builder.body(body.into_reqwest());
    }
    let response = observation::observe("transport.reqwest.headers", builder.send())
        .await
        .map_err(|error| {
            transport_reqwest_error(TransportErrorCode::HttpRequestSendFailed, error)
        })?;
    let status = response.status().as_u16();
    let version = Some(response.version());
    observation::headers(version, status);
    if block_redirects {
        crate::ssrf::check_redirect_blocked(status)?;
    }
    let headers = response.headers().clone();
    let body = response.bytes_stream().map(|chunk| {
        chunk.map_err(|error| {
            transport_reqwest_error(TransportErrorCode::HttpResponseStreamReadFailed, error)
        })
    });
    Ok(AsyncHttpStreamingResponse::new(
        status,
        version,
        headers,
        Box::pin(body),
    ))
}

#[cfg(feature = "transport-fingerprint")]
fn build_reqwest_client(
    timeout: Duration,
    transport_profile: TransportFingerprint,
    dns_overrides: &[(String, Vec<SocketAddr>)],
) -> TransportResult<reqwest::Client> {
    let mut client_builder = reqwest::Client::builder()
        .connector_layer(crate::connection_observation::ConnectionObservationLayer)
        .no_proxy()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none());
    if let Some(pool) = transport_profile.pool.as_ref() {
        client_builder = client_builder
            .pool_idle_timeout(Duration::from_secs(pool.idle_timeout_seconds))
            .pool_max_idle_per_host(if pool.enabled {
                pool.max_idle_per_key
            } else {
                0
            });
    }
    client_builder = configure_reqwest_transport_profile(client_builder, transport_profile);
    client_builder = apply_reqwest_dns_overrides(client_builder, dns_overrides);
    client_builder
        .build()
        .map_err(|error| transport_reqwest_error(TransportErrorCode::HttpClientBuildFailed, error))
}

#[cfg(not(feature = "transport-fingerprint"))]
fn build_reqwest_client(
    timeout: Duration,
    transport_profile: TransportFingerprint,
    dns_overrides: &[(String, Vec<SocketAddr>)],
) -> TransportResult<reqwest::Client> {
    let mut client_builder = reqwest::Client::builder()
        .connector_layer(crate::connection_observation::ConnectionObservationLayer)
        .no_proxy()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none());
    client_builder = configure_reqwest_transport_profile(client_builder, transport_profile);
    client_builder = apply_reqwest_dns_overrides(client_builder, dns_overrides);
    client_builder
        .build()
        .map_err(|error| transport_reqwest_error(TransportErrorCode::HttpClientBuildFailed, error))
}

pub async fn send_http1_over_stream<S>(
    stream: S,
    request: Request<RequestBody>,
    timeout: Duration,
) -> TransportResult<AsyncHttpResponse>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let method = request.method().clone();
    let io = TokioIo::new(stream);
    let (mut sender, connection) = observation::observe("transport.http1.handshake", async {
        timeout_future(
            timeout,
            TransportErrorCode::Http1HandshakeTimedOut,
            "HTTP/1 handshake timed out",
            http1::handshake(io),
        )
        .await?
        .map_err(|error| {
            TransportError::hyper(
                TransportErrorCode::Http1HandshakeFailed,
                "HTTP/1 handshake failed",
                error,
            )
        })
    })
    .await?;
    tokio::spawn(
        async move {
            let _ = observation::observe("transport.http1.connection", connection).await;
        }
        .in_current_span(),
    );
    let response = observation::observe("transport.http1.headers", async {
        timeout_future(
            timeout,
            TransportErrorCode::Http1RequestTimedOut,
            "HTTP/1 request timed out",
            sender.send_request(request),
        )
        .await?
        .map_err(|error| {
            TransportError::hyper(
                TransportErrorCode::Http1RequestSendFailed,
                "send HTTP/1 request",
                error,
            )
        })
    })
    .await?;
    response_from_hyper(response, &method).await
}

pub async fn send_http1_stream_over_stream<S>(
    stream: S,
    request: Request<RequestBody>,
    timeout: Duration,
) -> TransportResult<AsyncHttpStreamingResponse>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let method = request.method().clone();
    let io = TokioIo::new(stream);
    let (mut sender, connection) = observation::observe("transport.http1.handshake", async {
        timeout_future(
            timeout,
            TransportErrorCode::Http1HandshakeTimedOut,
            "HTTP/1 handshake timed out",
            http1::handshake(io),
        )
        .await?
        .map_err(|error| {
            TransportError::hyper(
                TransportErrorCode::Http1HandshakeFailed,
                "HTTP/1 handshake failed",
                error,
            )
        })
    })
    .await?;
    tokio::spawn(
        async move {
            let _ = observation::observe("transport.http1.connection", connection).await;
        }
        .in_current_span(),
    );
    let response = observation::observe("transport.http1.headers", async {
        timeout_future(
            timeout,
            TransportErrorCode::Http1RequestTimedOut,
            "HTTP/1 request timed out",
            sender.send_request(request),
        )
        .await?
        .map_err(|error| {
            TransportError::hyper(
                TransportErrorCode::Http1RequestSendFailed,
                "send streaming HTTP/1 request",
                error,
            )
        })
    })
    .await?;
    streaming_response_from_hyper(
        response,
        &method,
        TransportErrorCode::HttpResponseStreamReadFailed,
    )
}

pub async fn send_http2_over_stream<S>(
    stream: S,
    request: Request<RequestBody>,
    timeout: Duration,
) -> TransportResult<AsyncHttpResponse>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    send_http2_over_stream_with_profile(stream, request, timeout, TransportFingerprint::default())
        .await
}

pub(crate) async fn handshake_http2_stream<S>(
    stream: S,
    timeout: Duration,
    transport_profile: &TransportFingerprint,
) -> TransportResult<(
    http2::SendRequest<RequestBody>,
    http2::Connection<TokioIo<S>, RequestBody, TokioExecutor>,
)>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let io = TokioIo::new(stream);
    let mut builder = http2::Builder::new(TokioExecutor::new());
    configure_hyper_http2_profile(&mut builder, transport_profile);
    observation::observe("transport.http2.handshake", async {
        timeout_future(
            timeout,
            TransportErrorCode::Http2HandshakeTimedOut,
            "HTTP/2 handshake timed out",
            builder.handshake::<_, RequestBody>(io),
        )
        .await?
        .map_err(|error| {
            TransportError::hyper(
                TransportErrorCode::Http2HandshakeFailed,
                "HTTP/2 handshake failed",
                error,
            )
        })
    })
    .await
}

pub(crate) async fn send_http2_request_on_sender(
    sender: &mut http2::SendRequest<RequestBody>,
    request: Request<RequestBody>,
    timeout: Duration,
    detail: &'static str,
) -> TransportResult<hyper::Response<Incoming>> {
    observation::observe("transport.http2.headers", async {
        timeout_future(
            timeout,
            TransportErrorCode::Http2RequestTimedOut,
            "HTTP/2 request timed out",
            sender.send_request(request),
        )
        .await?
        .map_err(|error| {
            TransportError::hyper(TransportErrorCode::Http2RequestSendFailed, detail, error)
        })
    })
    .await
}

pub async fn send_http2_over_stream_with_profile<S>(
    stream: S,
    request: Request<RequestBody>,
    timeout: Duration,
    transport_profile: TransportFingerprint,
) -> TransportResult<AsyncHttpResponse>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let method = request.method().clone();
    let (mut sender, connection) =
        handshake_http2_stream(stream, timeout, &transport_profile).await?;
    tokio::spawn(
        async move {
            let _ = observation::observe("transport.http2.connection", connection).await;
        }
        .in_current_span(),
    );
    let response =
        send_http2_request_on_sender(&mut sender, request, timeout, "send HTTP/2 request").await?;
    response_from_hyper(response, &method).await
}

pub async fn send_http2_stream_over_stream<S>(
    stream: S,
    request: Request<RequestBody>,
    timeout: Duration,
) -> TransportResult<AsyncHttpStreamingResponse>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    send_http2_stream_over_stream_with_profile(
        stream,
        request,
        timeout,
        TransportFingerprint::default(),
    )
    .await
}

pub async fn send_http2_stream_over_stream_with_profile<S>(
    stream: S,
    request: Request<RequestBody>,
    timeout: Duration,
    transport_profile: TransportFingerprint,
) -> TransportResult<AsyncHttpStreamingResponse>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let method = request.method().clone();
    let (mut sender, connection) =
        handshake_http2_stream(stream, timeout, &transport_profile).await?;
    tokio::spawn(
        async move {
            let _ = observation::observe("transport.http2.connection", connection).await;
        }
        .in_current_span(),
    );
    let response = send_http2_request_on_sender(
        &mut sender,
        request,
        timeout,
        "send streaming HTTP/2 request",
    )
    .await?;
    streaming_response_from_hyper(
        response,
        &method,
        TransportErrorCode::HttpResponseStreamReadFailed,
    )
}

async fn response_from_hyper(
    response: hyper::Response<Incoming>,
    method: &Method,
) -> TransportResult<AsyncHttpResponse> {
    let AsyncHttpStreamingResponse {
        status,
        version,
        headers,
        body,
    } = streaming_response_from_hyper(
        response,
        method,
        TransportErrorCode::HyperResponseBodyReadFailed,
    )?;
    let body = observation::observe(
        "transport.body.buffered",
        BodyExt::collect(StreamBody::new(body.map_ok(Frame::data))),
    )
    .await?
    .to_bytes();
    Ok(AsyncHttpResponse::new(status, version, headers, body))
}

pub(crate) fn streaming_response_from_hyper(
    response: hyper::Response<Incoming>,
    method: &Method,
    error_code: TransportErrorCode,
) -> TransportResult<AsyncHttpStreamingResponse> {
    let (parts, incoming) = response.into_parts();
    let status = parts.status.as_u16();
    let version = Some(parts.version);
    observation::headers(version, status);
    let mut headers = parts.headers;
    let body: AsyncHttpByteStream = Box::pin(incoming.into_data_stream().map(move |chunk| {
        chunk.map_err(|error| TransportError::hyper(error_code, "read hyper response body", error))
    }));
    let body = if parts.version == hyper::Version::HTTP_2 && !response_has_no_body(method, status) {
        let encodings = content_encodings(&headers, error_code, error_code)?;
        if !encodings.is_empty() {
            headers.remove(CONTENT_ENCODING);
            headers.remove(CONTENT_LENGTH);
        }
        decode_body_stream(body, &encodings, error_code)
    } else {
        body
    };
    Ok(AsyncHttpStreamingResponse::new(
        status, version, headers, body,
    ))
}

fn transport_reqwest_error(code: TransportErrorCode, error: reqwest::Error) -> TransportError {
    let error = error.without_url();
    observation::failure("transport.reqwest", &error);
    let detail = error_with_sources(&error);
    TransportError::with_source(code, detail, error)
}

pub fn build_hyper_request(
    request: AsyncHttpRequest,
    parsed: &reqwest::Url,
    host: &str,
    protocol: HttpProtocol,
) -> TransportResult<Request<RequestBody>> {
    let (method, _url, mut headers, body, transport_profile) = request.into_parts();
    let has_body = body.is_some();
    let body = body.unwrap_or_default();
    let body_len = body.len();
    if protocol == HttpProtocol::Http2 {
        let order = transport_profile
            .http2
            .as_ref()
            .map(|profile| profile.header_order.as_slice())
            .unwrap_or_default();
        // The supplied body already contains the final wire encoding. Derive its
        // framing length here so every caller uses the same actual byte count.
        if has_body
            || headers.contains_key(CONTENT_LENGTH)
            || order.iter().any(|header| {
                header.source == WireHeaderSource::ContentLength
                    || header.lookup.eq_ignore_ascii_case("content-length")
            })
        {
            headers.insert(
                CONTENT_LENGTH,
                HeaderValue::from_str(&body_len.to_string()).map_err(|error| {
                    TransportError::with_source(
                        TransportErrorCode::HyperRequestBuildFailed,
                        "encode actual HTTP/2 body length",
                        error,
                    )
                })?,
            );
        }
        if !order.is_empty() {
            headers = order_http2_headers(headers, order)?;
        }
    }
    let mut builder = Request::builder()
        .method(method)
        .uri(request_uri(parsed, protocol)?);
    for (name, value) in headers.iter() {
        if protocol == HttpProtocol::Http2 && name == HOST {
            continue;
        }
        builder = builder.header(name, value);
    }
    if protocol == HttpProtocol::Http1 && !headers.contains_key(HOST) {
        builder = builder.header(HOST, host_header(parsed, host));
    }
    if body_len > 0 && !headers.contains_key(CONTENT_LENGTH) {
        builder = builder.header(CONTENT_LENGTH, body_len.to_string());
    }
    builder.body(body.into_hyper()).map_err(|error| {
        TransportError::with_source(
            TransportErrorCode::HyperRequestBuildFailed,
            "build hyper request",
            error,
        )
    })
}

// Build a fresh map only after credentials, compression and framing values are
// present. Removing entries from the source map could change their wire order.
fn order_http2_headers(headers: HeaderMap, order: &[WireHeader]) -> TransportResult<HeaderMap> {
    let mut ordered = HeaderMap::new();
    let mut emitted = HashSet::new();
    for header in order {
        let lookup = match header.source {
            WireHeaderSource::Request => {
                HeaderName::from_bytes(header.lookup.as_bytes()).map_err(|error| {
                    TransportError::with_source(
                        TransportErrorCode::HyperRequestBuildFailed,
                        "parse configured HTTP/2 Header lookup",
                        error,
                    )
                })?
            }
            WireHeaderSource::ContentLength => CONTENT_LENGTH,
            WireHeaderSource::Host | WireHeaderSource::KeepAlive => {
                return Err(TransportError::new(
                    TransportErrorCode::HyperRequestBuildFailed,
                    "HTTP/2 regular Header order cannot emit Host or KeepAlive framing",
                ));
            }
        };
        if !emitted.insert(lookup.clone()) {
            continue;
        }
        let wire = HeaderName::from_bytes(header.wire.as_bytes()).map_err(|error| {
            TransportError::with_source(
                TransportErrorCode::HyperRequestBuildFailed,
                "parse configured HTTP/2 wire Header name",
                error,
            )
        })?;
        if headers.contains_key(&lookup) {
            for value in headers.get_all(&lookup).iter() {
                ordered.append(wire.clone(), value.clone());
            }
        } else if let Some(value) = &header.default_value {
            ordered.append(
                wire,
                HeaderValue::from_str(value).map_err(|error| {
                    TransportError::with_source(
                        TransportErrorCode::HyperRequestBuildFailed,
                        "parse configured HTTP/2 Header default",
                        error,
                    )
                })?,
            );
        }
    }
    for (name, value) in &headers {
        if !emitted.contains(name) {
            ordered.append(name.clone(), value.clone());
        }
    }
    Ok(ordered)
}

fn configure_reqwest_transport_profile(
    mut builder: reqwest::ClientBuilder,
    transport_profile: TransportFingerprint,
) -> reqwest::ClientBuilder {
    let tls = (*client_config_for_fingerprint(&transport_profile)).clone();
    builder = builder.use_preconfigured_tls(tls);
    if let Some(http2) = transport_profile.http2.as_ref() {
        builder = builder.http2_adaptive_window(http2.adaptive_window);
        if let Some(value) = http2.initial_stream_window_size {
            builder = builder.http2_initial_stream_window_size(value);
        }
        if let Some(value) = http2.initial_connection_window_size {
            builder = builder.http2_initial_connection_window_size(value);
        }
        if let Some(value) = http2.max_frame_size {
            builder = builder.http2_max_frame_size(value);
        }
        if let Some(value) = http2.max_header_list_size {
            builder = builder.http2_max_header_list_size(value);
        }
    }
    if transport_profile.force_http1() {
        builder = builder.http1_only();
    }
    builder
}

fn configure_hyper_http2_profile(
    builder: &mut http2::Builder<TokioExecutor>,
    transport_profile: &TransportFingerprint,
) {
    let Some(http2) = transport_profile.http2.as_ref() else {
        return;
    };
    builder.adaptive_window(http2.adaptive_window);
    if let Some(value) = http2.initial_stream_window_size {
        builder.initial_stream_window_size(value);
    }
    if let Some(value) = http2.initial_connection_window_size {
        builder.initial_connection_window_size(value);
    }
    if let Some(value) = http2.max_frame_size {
        builder.max_frame_size(value);
    }
    if let Some(value) = http2.max_header_list_size {
        builder.max_header_list_size(value);
    }
}

const DEFAULT_STANDARD_CLIENT_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(300);
const DEFAULT_STANDARD_CLIENT_POOL_MAX_ENTRIES: usize = 128;

fn pooled_reqwest_client_for_request(
    request: &AsyncHttpRequest,
    timeout: Duration,
) -> TransportResult<Option<reqwest::Client>> {
    let Some(key) = FingerprintReqwestClientPoolKey::for_request(request, timeout)? else {
        return Ok(None);
    };
    let partitioned = key.profile.uses_partitioned_pool();
    if let Some(client) = get_fingerprint_reqwest_client(partitioned, &key) {
        return Ok(Some(client));
    }
    let client = build_reqwest_client(
        timeout,
        request.transport_profile_value(),
        &key.dns_override_addrs,
    )?;
    put_fingerprint_reqwest_client(partitioned, key, client.clone());
    Ok(Some(client))
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct FingerprintReqwestClientPoolKey {
    profile: TransportFingerprint,
    partition: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    dns_override_addrs: Vec<(String, Vec<SocketAddr>)>,
    timeout: Duration,
}

impl FingerprintReqwestClientPoolKey {
    fn for_request(request: &AsyncHttpRequest, timeout: Duration) -> TransportResult<Option<Self>> {
        let profile = request.transport_profile_value();
        if profile.pool.as_ref().is_some_and(|pool| !pool.enabled) {
            return Ok(None);
        }
        let partition = request
            .fingerprint_pool_partition_value()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        if profile.uses_partitioned_pool() && partition.is_none() {
            return Ok(None);
        }
        let parsed = reqwest::Url::parse(request.url()).map_err(|error| {
            TransportError::with_source(
                TransportErrorCode::FingerprintHttp2UrlInvalid,
                "parse HTTP client pool URL",
                error,
            )
        })?;
        if !matches!(parsed.scheme(), "https" | "http") {
            return Ok(None);
        }
        if profile.uses_partitioned_pool() && parsed.scheme() != "https" {
            return Ok(None);
        }
        let host = parsed.host_str().ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::FingerprintHttp2UrlHostMissing,
                "HTTP client pool URL is missing host",
            )
        })?;
        let port = parsed.port_or_known_default().ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::FingerprintHttp2UrlPortMissing,
                "HTTP client pool URL is missing port",
            )
        })?;
        let dns_override_addrs = normalized_dns_overrides(request.dns_overrides());
        let (scoped_host, scoped_port) = if partition.is_some() {
            (Some(host.to_ascii_lowercase()), Some(port))
        } else {
            (None, None)
        };
        Ok(Some(Self {
            profile,
            partition,
            host: scoped_host,
            port: scoped_port,
            dns_override_addrs,
            timeout,
        }))
    }
}

fn normalized_dns_overrides(
    dns_overrides: &[(String, Vec<SocketAddr>)],
) -> Vec<(String, Vec<SocketAddr>)> {
    let mut normalized = dns_overrides
        .iter()
        .map(|(domain, addrs)| {
            let mut sorted_addrs = addrs.clone();
            sorted_addrs.sort_unstable();
            sorted_addrs.dedup();
            (
                domain
                    .trim()
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .to_ascii_lowercase(),
                sorted_addrs,
            )
        })
        .collect::<Vec<_>>();
    normalized.sort_by(|left, right| left.0.cmp(&right.0));
    normalized
}

struct CachedFingerprintReqwestClient {
    _resource: observation::ResourceGuard,
    client: reqwest::Client,
    last_used: Instant,
}

#[derive(Default)]
struct FingerprintReqwestClientPool {
    entries: HashMap<FingerprintReqwestClientPoolKey, CachedFingerprintReqwestClient>,
}

impl FingerprintReqwestClientPool {
    fn get(&mut self, key: &FingerprintReqwestClientPoolKey) -> Option<reqwest::Client> {
        self.prune_expired();
        let entry = self.entries.get_mut(key)?;
        entry.last_used = Instant::now();
        Some(entry.client.clone())
    }

    fn put(&mut self, key: FingerprintReqwestClientPoolKey, client: reqwest::Client) {
        self.prune_expired();
        let max_entries = key
            .profile
            .pool
            .as_ref()
            .map(|pool| pool.max_entries)
            .unwrap_or(DEFAULT_STANDARD_CLIENT_POOL_MAX_ENTRIES);
        self.entries.insert(
            key,
            CachedFingerprintReqwestClient {
                _resource: observation::ResourceGuard::new("transport_client_cache_entries"),
                client,
                last_used: Instant::now(),
            },
        );
        self.evict_over_limit(max_entries);
    }

    fn prune_expired(&mut self) {
        self.entries.retain(|key, entry| {
            let idle_timeout = key
                .profile
                .pool
                .as_ref()
                .map(|pool| Duration::from_secs(pool.idle_timeout_seconds))
                .unwrap_or(DEFAULT_STANDARD_CLIENT_POOL_IDLE_TIMEOUT);
            entry.last_used.elapsed() < idle_timeout
        });
    }

    fn evict_over_limit(&mut self, max_entries: usize) {
        while self.entries.len() > max_entries.max(1) {
            let Some(key) = self.oldest_key() else {
                break;
            };
            self.entries.remove(&key);
        }
    }

    fn oldest_key(&self) -> Option<FingerprintReqwestClientPoolKey> {
        self.entries
            .iter()
            .min_by_key(|(_key, entry)| entry.last_used)
            .map(|(key, _entry)| key.clone())
    }
}

fn fingerprint_reqwest_client_pool(
    partitioned: bool,
) -> &'static Mutex<FingerprintReqwestClientPool> {
    static PARTITIONED_POOL: OnceLock<Mutex<FingerprintReqwestClientPool>> = OnceLock::new();
    static STANDARD_POOL: OnceLock<Mutex<FingerprintReqwestClientPool>> = OnceLock::new();
    if partitioned {
        PARTITIONED_POOL.get_or_init(|| Mutex::new(FingerprintReqwestClientPool::default()))
    } else {
        STANDARD_POOL.get_or_init(|| Mutex::new(FingerprintReqwestClientPool::default()))
    }
}

fn get_fingerprint_reqwest_client(
    partitioned: bool,
    key: &FingerprintReqwestClientPoolKey,
) -> Option<reqwest::Client> {
    fingerprint_reqwest_client_pool(partitioned)
        .lock()
        .ok()?
        .get(key)
}

fn put_fingerprint_reqwest_client(
    partitioned: bool,
    key: FingerprintReqwestClientPoolKey,
    client: reqwest::Client,
) {
    if let Ok(mut pool) = fingerprint_reqwest_client_pool(partitioned).lock() {
        pool.put(key, client);
    }
}

fn apply_reqwest_dns_overrides(
    mut builder: reqwest::ClientBuilder,
    dns_overrides: &[(String, Vec<SocketAddr>)],
) -> reqwest::ClientBuilder {
    for (domain, addrs) in dns_overrides {
        builder = builder.resolve_to_addrs(domain, addrs);
    }
    builder
}

pub fn request_uri(url: &reqwest::Url, protocol: HttpProtocol) -> TransportResult<String> {
    match protocol {
        HttpProtocol::Http1 => origin_form_uri(url),
        HttpProtocol::Http2 => absolute_https_uri(url),
    }
}

pub fn origin_form_uri(url: &reqwest::Url) -> TransportResult<String> {
    let mut uri = url.path().to_string();
    if uri.is_empty() {
        uri.push('/');
    }
    if let Some(query) = url.query() {
        uri.push('?');
        uri.push_str(query);
    }
    Ok(uri)
}

pub fn absolute_https_uri(url: &reqwest::Url) -> TransportResult<String> {
    let mut uri = url.clone();
    uri.set_fragment(None);
    Ok(uri.to_string())
}

pub fn host_header(url: &reqwest::Url, host: &str) -> String {
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}
