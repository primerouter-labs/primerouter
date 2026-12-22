use super::content_encoding::{
    ContentEncoding, content_encodings, decode_body_stream, response_has_no_body,
};
use crate::error::{TransportError, TransportErrorCode, TransportResult};
use crate::http::async_client::{
    AsyncHttpByteStream, AsyncHttpRequest, AsyncHttpResponse, AsyncHttpStreamingResponse,
    HttpRequestBody, host_header, origin_form_uri, timeout_future,
};
use crate::tls::{TransportFingerprint, WireHeader, WireHeaderSource};
use bytes::Bytes;
use futures_util::{StreamExt, stream};
use hyper::Method;
use hyper::header::{CONTENT_ENCODING, CONTENT_LENGTH, HeaderMap, HeaderName, HeaderValue};
use std::collections::HashSet;
use std::io;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const MAX_RESPONSE_HEAD_BYTES: usize = 64 * 1024;
const READ_BUFFER_BYTES: usize = 16 * 1024;

const HOP_BY_HOP_HEADERS: &[&str] = &[
    "connection",
    "transfer-encoding",
    "upgrade",
    "te",
    "trailer",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
];

pub(crate) type ReuseCallback<S> = Box<dyn FnOnce(S) + Send + 'static>;

pub(crate) enum PooledRawHttp1SendError {
    /// A reused idle HTTP/1.1 keep-alive connection closed/reset before any response byte arrived
    /// (RFC 9112 §9.8). Safe to redial once on a fresh connection.
    StaleBeforeResponse(TransportError),
    Fatal(TransportError),
}

#[derive(Debug)]
pub(crate) struct RawHttp1ResponseHead {
    pub(crate) status: u16,
    pub(crate) version: Option<hyper::Version>,
    pub(crate) headers: HeaderMap,
    pub(crate) tail: Vec<u8>,
    pub(crate) keep_alive_by_default: bool,
}

pub async fn send_raw_http1_over_stream<S>(
    stream: S,
    request: AsyncHttpRequest,
    parsed: &reqwest::Url,
    host: &str,
    timeout: Duration,
) -> TransportResult<AsyncHttpResponse>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let response =
        send_raw_http1_stream_over_stream(stream, request, parsed, host, timeout).await?;
    collect_raw_http1_response(response).await
}

pub(crate) async fn collect_raw_http1_response(
    response: AsyncHttpStreamingResponse,
) -> TransportResult<AsyncHttpResponse> {
    let status = response.status();
    let version = response.version();
    let headers = response.headers().clone();
    let mut body = Vec::new();
    let mut stream = response.into_body();
    while let Some(chunk) = stream.next().await {
        body.extend_from_slice(&chunk?);
    }
    Ok(AsyncHttpResponse::new(
        status,
        version,
        headers,
        Bytes::from(body),
    ))
}

pub async fn send_raw_http1_stream_over_stream<S>(
    stream: S,
    request: AsyncHttpRequest,
    parsed: &reqwest::Url,
    host: &str,
    timeout: Duration,
) -> TransportResult<AsyncHttpStreamingResponse>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    send_raw_http1_stream_over_stream_with_reuse(stream, request, parsed, host, timeout, None).await
}

pub(crate) async fn send_raw_http1_stream_over_stream_with_reuse<S>(
    stream: S,
    request: AsyncHttpRequest,
    parsed: &reqwest::Url,
    host: &str,
    timeout: Duration,
    on_reusable: Option<ReuseCallback<S>>,
) -> TransportResult<AsyncHttpStreamingResponse>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    send_raw_http1_stream_over_pooled_stream(stream, request, parsed, host, timeout, on_reusable)
        .await
        .map_err(|error| match error {
            PooledRawHttp1SendError::StaleBeforeResponse(err)
            | PooledRawHttp1SendError::Fatal(err) => err,
        })
}

pub(crate) async fn send_raw_http1_stream_over_pooled_stream<S>(
    mut stream: S,
    request: AsyncHttpRequest,
    parsed: &reqwest::Url,
    host: &str,
    timeout: Duration,
    on_reusable: Option<ReuseCallback<S>>,
) -> Result<AsyncHttpStreamingResponse, PooledRawHttp1SendError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let request_method = request.method().clone();
    let (head, body) =
        build_profiled_request_head(request, parsed, host).map_err(PooledRawHttp1SendError::Fatal)?;
    write_request_and_flush(&mut stream, &head, body, timeout)
        .await
        .map_err(|error| match error.code() {
            TransportErrorCode::RawHttp1RequestWriteFailed
            | TransportErrorCode::RawHttp1RequestFlushFailed => {
                PooledRawHttp1SendError::StaleBeforeResponse(error)
            }
            _ => PooledRawHttp1SendError::Fatal(error),
        })?;
    let RawHttp1ResponseHead {
        status,
        version,
        mut headers,
        tail,
        keep_alive_by_default,
    } = read_response_head_tracked(&mut stream, timeout)
        .await
        .map_err(|(error, received_any_bytes)| {
            if !received_any_bytes
                && matches!(
                    error.code(),
                    TransportErrorCode::RawHttp1ResponseClosedBeforeHeaders
                        | TransportErrorCode::RawHttp1ResponseHeadReadFailed
                )
            {
                PooledRawHttp1SendError::StaleBeforeResponse(error)
            } else {
                PooledRawHttp1SendError::Fatal(error)
            }
        })?;
    let on_reusable = response_allows_reuse(&headers, keep_alive_by_default).then_some(on_reusable);
    let content_encodings = content_encodings(
        &headers,
        TransportErrorCode::RawHttp1HeaderTextInvalid,
        TransportErrorCode::RawHttp1ContentEncodingUnsupported,
    )
    .map_err(PooledRawHttp1SendError::Fatal)?;
    let body = response_body_stream(
        stream,
        tail,
        &headers,
        &request_method,
        status,
        timeout,
        &content_encodings,
        on_reusable.flatten(),
    )
    .map_err(PooledRawHttp1SendError::Fatal)?;
    if !content_encodings.is_empty() {
        headers.remove(CONTENT_ENCODING);
        headers.remove(CONTENT_LENGTH);
    }
    Ok(AsyncHttpStreamingResponse::new(
        status, version, headers, body,
    ))
}

pub(crate) async fn write_all_and_flush<S>(
    stream: &mut S,
    bytes: &[u8],
    timeout: Duration,
) -> TransportResult<()>
where
    S: AsyncWrite + Unpin,
{
    write_request_and_flush(stream, bytes, HttpRequestBody::default(), timeout).await
}

async fn write_request_and_flush<S>(
    stream: &mut S,
    head: &[u8],
    body: HttpRequestBody,
    timeout: Duration,
) -> TransportResult<()>
where
    S: AsyncWrite + Unpin,
{
    timeout_future(
        timeout,
        TransportErrorCode::RawHttp1RequestWriteTimedOut,
        "raw HTTP/1 request write timed out",
        async {
            stream.write_all(head).await?;
            for chunk in body.chunks() {
                stream.write_all(&chunk).await?;
            }
            Ok::<(), io::Error>(())
        },
    )
    .await?
    .map_err(|error| {
        TransportError::io(
            TransportErrorCode::RawHttp1RequestWriteFailed,
            "write raw HTTP/1 request",
            error,
        )
    })?;
    timeout_future(
        timeout,
        TransportErrorCode::RawHttp1RequestFlushTimedOut,
        "raw HTTP/1 request flush timed out",
        stream.flush(),
    )
    .await?
    .map_err(|error| {
        TransportError::io(
            TransportErrorCode::RawHttp1RequestFlushFailed,
            "flush raw HTTP/1 request",
            error,
        )
    })?;
    Ok(())
}

pub(crate) async fn read_response_head<S>(
    stream: &mut S,
    timeout: Duration,
) -> TransportResult<RawHttp1ResponseHead>
where
    S: AsyncRead + Unpin,
{
    read_response_head_tracked(stream, timeout)
        .await
        .map_err(|(error, _received_any_bytes)| error)
}

async fn read_response_head_tracked<S>(
    stream: &mut S,
    timeout: Duration,
) -> Result<RawHttp1ResponseHead, (TransportError, bool)>
where
    S: AsyncRead + Unpin,
{
    let mut buffer = Vec::with_capacity(READ_BUFFER_BYTES);
    let mut chunk = [0_u8; READ_BUFFER_BYTES];
    loop {
        if let Some(index) = find_header_end(&buffer) {
            let tail = buffer.split_off(index + 4);
            let head = &buffer[..index];
            let (status, headers, keep_alive_by_default) =
                parse_response_head(head).map_err(|error| (error, true))?;
            let version = head.split(|b| *b == b' ').next().and_then(|v| match v {
                b"HTTP/0.9" => Some(hyper::Version::HTTP_09),
                b"HTTP/1.0" => Some(hyper::Version::HTTP_10),
                b"HTTP/1.1" => Some(hyper::Version::HTTP_11),
                _ => None,
            });
            crate::observation::headers(version, status);
            return Ok(RawHttp1ResponseHead {
                status,
                version,
                headers,
                tail,
                keep_alive_by_default,
            });
        }
        if buffer.len() >= MAX_RESPONSE_HEAD_BYTES {
            return Err((
                TransportError::new(
                    TransportErrorCode::RawHttp1ResponseHeadersTooLarge,
                    "HTTP/1 response headers exceeded maximum size",
                ),
                !buffer.is_empty(),
            ));
        }
        let received_any_bytes = !buffer.is_empty();
        let read = timeout_future(
            timeout,
            TransportErrorCode::RawHttp1ResponseHeadReadTimedOut,
            "raw HTTP/1 response head read timed out",
            stream.read(&mut chunk),
        )
        .await
        .map_err(|error| (error, received_any_bytes))?
        .map_err(|error| {
            (
                TransportError::io(
                    TransportErrorCode::RawHttp1ResponseHeadReadFailed,
                    "read raw HTTP/1 response head",
                    error,
                ),
                received_any_bytes,
            )
        })?;
        if read == 0 {
            return Err((
                TransportError::new(
                    TransportErrorCode::RawHttp1ResponseClosedBeforeHeaders,
                    "connection closed before HTTP/1 response headers completed",
                ),
                received_any_bytes,
            ));
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
}

pub(crate) fn build_websocket_upgrade_request_bytes(
    url: &str,
    headers: &HeaderMap,
    websocket_key: &str,
    profile: &TransportFingerprint,
) -> TransportResult<Vec<u8>> {
    let parsed = reqwest::Url::parse(url.trim()).map_err(|error| {
        TransportError::with_source(
            TransportErrorCode::WebSocketUrlInvalid,
            "parse raw HTTP/1 websocket URL",
            error,
        )
    })?;
    let host = parsed.host_str().ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::RawHttp1WebSocketHostMissing,
            "websocket URL is missing host",
        )
    })?;
    let path = origin_form_uri(&parsed)?;
    let host = host_header(&parsed, host);
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"GET ");
    bytes.extend_from_slice(path.as_bytes());
    bytes.extend_from_slice(b" HTTP/1.1\r\n");
    let websocket = profile.websocket.as_ref().ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::FingerprintTlsProfileUnsupported,
            "raw websocket transport configuration is missing",
        )
    })?;
    let mandatory = &websocket.mandatory_headers;
    push_header_line(&mut bytes, mandatory.host.as_bytes(), host.as_bytes())?;
    push_header_line(&mut bytes, mandatory.connection.as_bytes(), b"Upgrade")?;
    push_header_line(&mut bytes, mandatory.upgrade.as_bytes(), b"websocket")?;
    push_header_line(&mut bytes, mandatory.version.as_bytes(), b"13")?;
    push_header_line(
        &mut bytes,
        mandatory.key.as_bytes(),
        websocket_key.as_bytes(),
    )?;

    let mut emitted = HashSet::from([
        "host".to_string(),
        "connection".to_string(),
        "upgrade".to_string(),
        "sec-websocket-version".to_string(),
        "sec-websocket-key".to_string(),
    ]);
    for header in &websocket.header_order {
        if emitted.contains(&header.lookup) || is_forbidden_websocket_profile_header(&header.lookup)
        {
            continue;
        }
        append_header_values(&mut bytes, headers, header, &mut emitted)?;
    }
    append_unknown_profile_headers(&mut bytes, headers, &mut emitted, true)?;
    bytes.extend_from_slice(b"\r\n");
    Ok(bytes)
}

fn build_profiled_request_head(
    request: AsyncHttpRequest,
    parsed: &reqwest::Url,
    host: &str,
) -> TransportResult<(Vec<u8>, HttpRequestBody)> {
    let profile = request.transport_profile_value();
    let (method, _url, headers, body, _transport_profile) = request.into_parts();
    let has_body = body.is_some();
    let body = body.unwrap_or_default();
    let uri = origin_form_uri(parsed)?;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(method.as_str().as_bytes());
    bytes.extend_from_slice(b" ");
    bytes.extend_from_slice(uri.as_bytes());
    bytes.extend_from_slice(b" HTTP/1.1\r\n");

    let mut emitted = HashSet::new();
    let http1 = profile.http1.as_ref().ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::FingerprintTlsProfileUnsupported,
            "raw HTTP/1 transport configuration is missing",
        )
    })?;
    for header in &http1.header_order {
        match header.source {
            WireHeaderSource::Host => {
                push_header_line(
                    &mut bytes,
                    header.wire.as_bytes(),
                    host_header(parsed, host).as_bytes(),
                )?;
                emitted.insert("host".to_string());
            }
            WireHeaderSource::KeepAlive => {
                push_header_line(&mut bytes, header.wire.as_bytes(), b"keep-alive")?;
                emitted.insert("connection".to_string());
            }
            WireHeaderSource::ContentLength => {
                if has_body {
                    push_header_line(
                        &mut bytes,
                        header.wire.as_bytes(),
                        body.len().to_string().as_bytes(),
                    )?;
                    emitted.insert("content-length".to_string());
                }
            }
            WireHeaderSource::Request => {
                if headers.contains_key(&header.lookup) {
                    append_header_values(&mut bytes, &headers, header, &mut emitted)?;
                } else if let Some(default_value) = header.default_value.as_deref() {
                    push_header_line(&mut bytes, header.wire.as_bytes(), default_value.as_bytes())?;
                    emitted.insert(header.lookup.clone());
                }
            }
        }
    }
    // HTTP/1.1 requires Host even when this connection negotiated HTTP/1
    // from a profile whose captured HTTP/2 inventory used :authority.
    if !emitted.contains("host") {
        push_header_line(&mut bytes, b"Host", host_header(parsed, host).as_bytes())?;
        emitted.insert("host".to_string());
    }
    append_unknown_profile_headers(&mut bytes, &headers, &mut emitted, false)?;
    if !emitted.contains("content-length") && has_body {
        push_header_line(
            &mut bytes,
            b"content-length",
            body.len().to_string().as_bytes(),
        )?;
    }
    bytes.extend_from_slice(b"\r\n");
    Ok((bytes, body))
}

fn append_header_values(
    bytes: &mut Vec<u8>,
    headers: &HeaderMap,
    header: &WireHeader,
    emitted: &mut HashSet<String>,
) -> TransportResult<()> {
    let header_name = HeaderName::from_bytes(header.lookup.as_bytes()).map_err(|error| {
        TransportError::with_source(
            TransportErrorCode::RawHttp1HeaderNameInvalid,
            format!(
                "raw HTTP/1 profile header name {} is invalid",
                header.lookup
            ),
            error,
        )
    })?;
    for value in headers.get_all(header_name).iter() {
        push_header_line(bytes, header.wire.as_bytes(), value.as_bytes())?;
        emitted.insert(header.lookup.to_string());
    }
    Ok(())
}

fn append_unknown_profile_headers(
    bytes: &mut Vec<u8>,
    headers: &HeaderMap,
    emitted: &mut HashSet<String>,
    allow_websocket_hop_headers: bool,
) -> TransportResult<()> {
    let mut unknown = headers
        .iter()
        .filter_map(|(name, value)| {
            let name = name.as_str();
            if emitted.contains(name)
                || name == "host"
                || name == "content-length"
                || (!allow_websocket_hop_headers && is_hop_by_hop(name))
            {
                return None;
            }
            if allow_websocket_hop_headers && is_forbidden_websocket_profile_header(name) {
                return None;
            }
            Some((name.to_string(), value.clone()))
        })
        .collect::<Vec<(String, HeaderValue)>>();
    unknown.sort_by(|left, right| left.0.cmp(&right.0));
    for (name, value) in unknown {
        push_header_line(bytes, name.as_bytes(), value.as_bytes())?;
        emitted.insert(name);
    }
    Ok(())
}

fn is_hop_by_hop(name: &str) -> bool {
    HOP_BY_HOP_HEADERS
        .iter()
        .any(|candidate| candidate == &name)
}

fn is_forbidden_websocket_profile_header(name: &str) -> bool {
    matches!(
        name,
        "host"
            | "connection"
            | "upgrade"
            | "sec-websocket-version"
            | "sec-websocket-key"
            | "sec-websocket-accept"
            | "content-length"
            | "transfer-encoding"
    )
}

fn is_valid_rfc9110_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

fn push_header_line(bytes: &mut Vec<u8>, name: &[u8], value: &[u8]) -> TransportResult<()> {
    if name.is_empty() || !name.iter().copied().all(is_valid_rfc9110_token_byte) {
        return Err(TransportError::new(
            TransportErrorCode::RawHttp1HeaderNameInvalid,
            "raw HTTP/1 request header name contains invalid RFC 9110 token characters",
        ));
    }
    if value
        .iter()
        .copied()
        .any(|b| matches!(b, b'\r' | b'\n' | b'\0') || (b < 0x20 && b != b'\t') || b == 0x7f)
    {
        return Err(TransportError::new(
            TransportErrorCode::RequestHeaderValueInvalid,
            "raw HTTP/1 request header value contains invalid control characters",
        ));
    }
    bytes.extend_from_slice(name);
    bytes.extend_from_slice(b": ");
    bytes.extend_from_slice(value);
    bytes.extend_from_slice(b"\r\n");
    Ok(())
}

fn parse_response_head(head: &[u8]) -> TransportResult<(u16, HeaderMap, bool)> {
    let text = std::str::from_utf8(head).map_err(|error| {
        TransportError::with_source(
            TransportErrorCode::RawHttp1ResponseHeadUtf8Invalid,
            "raw HTTP/1 response head is not valid UTF-8",
            error,
        )
    })?;
    let mut lines = text.split("\r\n");
    let status_line = lines.next().ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::RawHttp1ResponseStatusLineMissing,
            "HTTP/1 response missing status line",
        )
    })?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::RawHttp1ResponseStatusCodeMissing,
                "HTTP/1 response status line missing status code",
            )
        })?
        .parse::<u16>()
        .map_err(|error| {
            TransportError::with_source(
                TransportErrorCode::RawHttp1ResponseStatusCodeInvalid,
                "HTTP/1 response status code is invalid",
                error,
            )
        })?;
    let mut headers = HeaderMap::new();
    for line in lines {
        if line.is_empty() || line.starts_with(' ') || line.starts_with('\t') {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = HeaderName::from_bytes(name.trim().as_bytes()).map_err(|error| {
            TransportError::with_source(
                TransportErrorCode::RawHttp1ResponseHeaderNameInvalid,
                "raw HTTP/1 response header name is invalid",
                error,
            )
        })?;
        let value = HeaderValue::from_str(value.trim()).map_err(|error| {
            TransportError::with_source(
                TransportErrorCode::RawHttp1ResponseHeaderValueInvalid,
                "raw HTTP/1 response header value is invalid",
                error,
            )
        })?;
        headers.append(name, value);
    }
    Ok((status, headers, status_line.starts_with("HTTP/1.1")))
}

fn response_body_stream<S>(
    stream: S,
    tail: Vec<u8>,
    headers: &HeaderMap,
    request_method: &Method,
    status: u16,
    timeout: Duration,
    content_encodings: &[ContentEncoding],
    on_reusable: Option<ReuseCallback<S>>,
) -> TransportResult<AsyncHttpByteStream>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    if response_has_no_body(request_method, status) {
        if let Some(on_reusable) = on_reusable {
            on_reusable(stream);
        }
        return Ok(Box::pin(stream::empty()));
    }
    let body: AsyncHttpByteStream = if is_chunked(headers) {
        Box::pin(chunked_body_stream(stream, tail, timeout, on_reusable))
    } else if let Some(length) = content_length(headers)? {
        Box::pin(content_length_body_stream(
            stream,
            tail,
            length,
            timeout,
            on_reusable,
        ))
    } else {
        Box::pin(until_eof_body_stream(stream, tail, timeout))
    };
    Ok(decode_body_stream(
        body,
        content_encodings,
        TransportErrorCode::RawHttp1ContentDecodingFailed,
    ))
}

fn response_allows_reuse(headers: &HeaderMap, keep_alive_by_default: bool) -> bool {
    if headers
        .get_all("connection")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("close"))
        })
    {
        return false;
    }
    if headers
        .get_all("connection")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("keep-alive"))
        })
    {
        return true;
    }
    keep_alive_by_default
}

fn content_length(headers: &HeaderMap) -> TransportResult<Option<usize>> {
    let Some(value) = headers.get("content-length") else {
        return Ok(None);
    };
    let value = value
        .to_str()
        .map_err(|error| {
            TransportError::with_source(
                TransportErrorCode::RawHttp1HeaderTextInvalid,
                "raw HTTP/1 content-length header is not valid text",
                error,
            )
        })?
        .trim();
    value.parse::<usize>().map(Some).map_err(|error| {
        TransportError::with_source(
            TransportErrorCode::RawHttp1ContentLengthInvalid,
            "raw HTTP/1 content-length is invalid",
            error,
        )
    })
}

fn is_chunked(headers: &HeaderMap) -> bool {
    headers
        .get_all("transfer-encoding")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("chunked"))
        })
}

fn content_length_body_stream<S>(
    stream: S,
    tail: Vec<u8>,
    length: usize,
    timeout: Duration,
    on_reusable: Option<ReuseCallback<S>>,
) -> impl futures_util::Stream<Item = TransportResult<Bytes>> + Send + 'static
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    struct State<S> {
        stream: Option<S>,
        buffered: Vec<u8>,
        remaining: usize,
        timeout: Duration,
        done: bool,
        on_reusable: Option<ReuseCallback<S>>,
    }
    stream::unfold(
        State {
            stream: Some(stream),
            buffered: tail,
            remaining: length,
            timeout,
            done: false,
            on_reusable,
        },
        |mut state| async move {
            if state.done {
                return None;
            }
            if state.remaining == 0 {
                return_reusable_stream(&mut state.stream, &mut state.on_reusable);
                return None;
            }
            if !state.buffered.is_empty() {
                let take = state.buffered.len().min(state.remaining);
                let chunk = state.buffered.drain(..take).collect::<Vec<u8>>();
                state.remaining -= take;
                return Some((Ok(Bytes::from(chunk)), state));
            }
            let mut buffer = vec![0_u8; READ_BUFFER_BYTES.min(state.remaining)];
            let Some(stream) = state.stream.as_mut() else {
                return None;
            };
            match timeout_future(
                state.timeout,
                TransportErrorCode::RawHttp1BodyReadTimedOut,
                "raw HTTP/1 fixed-length body read timed out",
                stream.read(&mut buffer),
            )
            .await
            {
                Ok(Ok(0)) => {
                    state.done = true;
                    state.on_reusable = None;
                    Some((
                        Err(TransportError::new(
                            TransportErrorCode::RawHttp1BodyClosedEarly,
                            "connection closed before response body completed",
                        )),
                        state,
                    ))
                }
                Ok(Ok(read)) => {
                    buffer.truncate(read);
                    state.remaining = state.remaining.saturating_sub(read);
                    Some((Ok(Bytes::from(buffer)), state))
                }
                Ok(Err(error)) => {
                    state.done = true;
                    state.on_reusable = None;
                    Some((
                        Err(TransportError::io(
                            TransportErrorCode::RawHttp1BodyReadFailed,
                            "read raw HTTP/1 fixed-length response body",
                            error,
                        )),
                        state,
                    ))
                }
                Err(error) => {
                    state.done = true;
                    state.on_reusable = None;
                    Some((Err(error), state))
                }
            }
        },
    )
}

fn until_eof_body_stream<S>(
    stream: S,
    tail: Vec<u8>,
    timeout: Duration,
) -> impl futures_util::Stream<Item = TransportResult<Bytes>> + Send + 'static
where
    S: AsyncRead + Unpin + Send + 'static,
{
    struct State<S> {
        stream: S,
        buffered: Vec<u8>,
        timeout: Duration,
        done: bool,
    }
    stream::unfold(
        State {
            stream,
            buffered: tail,
            timeout,
            done: false,
        },
        |mut state| async move {
            if state.done {
                return None;
            }
            if !state.buffered.is_empty() {
                let chunk = std::mem::take(&mut state.buffered);
                return Some((Ok(Bytes::from(chunk)), state));
            }
            let mut buffer = vec![0_u8; READ_BUFFER_BYTES];
            match timeout_future(
                state.timeout,
                TransportErrorCode::RawHttp1BodyReadTimedOut,
                "raw HTTP/1 EOF body read timed out",
                state.stream.read(&mut buffer),
            )
            .await
            {
                Ok(Ok(0)) => None,
                Ok(Ok(read)) => {
                    buffer.truncate(read);
                    Some((Ok(Bytes::from(buffer)), state))
                }
                Ok(Err(error)) => {
                    state.done = true;
                    Some((
                        Err(TransportError::io(
                            TransportErrorCode::RawHttp1BodyReadFailed,
                            "read raw HTTP/1 EOF response body",
                            error,
                        )),
                        state,
                    ))
                }
                Err(error) => {
                    state.done = true;
                    Some((Err(error), state))
                }
            }
        },
    )
}

fn chunked_body_stream<S>(
    stream: S,
    tail: Vec<u8>,
    timeout: Duration,
    on_reusable: Option<ReuseCallback<S>>,
) -> impl futures_util::Stream<Item = TransportResult<Bytes>> + Send + 'static
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    struct State<S> {
        stream: Option<S>,
        buffer: Vec<u8>,
        timeout: Duration,
        done: bool,
        on_reusable: Option<ReuseCallback<S>>,
    }
    stream::unfold(
        State {
            stream: Some(stream),
            buffer: tail,
            timeout,
            done: false,
            on_reusable,
        },
        |mut state| async move {
            loop {
                if state.done {
                    return None;
                }
                match pop_chunked_body(&mut state.buffer) {
                    Ok(ChunkRead::Data(chunk)) => return Some((Ok(Bytes::from(chunk)), state)),
                    Ok(ChunkRead::NeedMore) => {}
                    Ok(ChunkRead::Finished) => {
                        return_reusable_stream(&mut state.stream, &mut state.on_reusable);
                        return None;
                    }
                    Err(error) => {
                        state.done = true;
                        return Some((Err(error), state));
                    }
                }
                let mut buffer = vec![0_u8; READ_BUFFER_BYTES];
                let Some(stream) = state.stream.as_mut() else {
                    return None;
                };
                match timeout_future(
                    state.timeout,
                    TransportErrorCode::RawHttp1BodyReadTimedOut,
                    "raw HTTP/1 chunked body read timed out",
                    stream.read(&mut buffer),
                )
                .await
                {
                    Ok(Ok(0)) => {
                        state.done = true;
                        return Some((
                            Err(TransportError::new(
                                TransportErrorCode::RawHttp1BodyClosedEarly,
                                "connection closed before chunked body completed",
                            )),
                            state,
                        ));
                    }
                    Ok(Ok(read)) => state.buffer.extend_from_slice(&buffer[..read]),
                    Ok(Err(error)) => {
                        state.done = true;
                        return Some((
                            Err(TransportError::io(
                                TransportErrorCode::RawHttp1BodyReadFailed,
                                "read raw HTTP/1 chunked response body",
                                error,
                            )),
                            state,
                        ));
                    }
                    Err(error) => {
                        state.done = true;
                        return Some((Err(error), state));
                    }
                }
            }
        },
    )
}

fn return_reusable_stream<S>(stream: &mut Option<S>, on_reusable: &mut Option<ReuseCallback<S>>) {
    if let (Some(stream), Some(on_reusable)) = (stream.take(), on_reusable.take()) {
        on_reusable(stream);
    }
}

enum ChunkRead {
    Data(Vec<u8>),
    NeedMore,
    Finished,
}

fn pop_chunked_body(buffer: &mut Vec<u8>) -> TransportResult<ChunkRead> {
    let Some(line_end) = find_crlf(buffer) else {
        return Ok(ChunkRead::NeedMore);
    };
    let size_line = std::str::from_utf8(&buffer[..line_end]).map_err(|error| {
        TransportError::with_source(
            TransportErrorCode::RawHttp1ChunkSizeUtf8Invalid,
            "raw HTTP/1 chunk size is not valid UTF-8",
            error,
        )
    })?;
    let size_hex = size_line.split(';').next().unwrap_or_default().trim();
    let size = usize::from_str_radix(size_hex, 16).map_err(|error| {
        TransportError::with_source(
            TransportErrorCode::RawHttp1ChunkSizeInvalid,
            "raw HTTP/1 chunk size is invalid",
            error,
        )
    })?;
    let data_start = line_end.checked_add(2).ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::RawHttp1ChunkSizeInvalid,
            "raw HTTP/1 chunk offset overflow",
        )
    })?;
    if size == 0 {
        let trailer_start = data_start;
        let empty_trailer_end = trailer_start.checked_add(2).ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::RawHttp1ChunkSizeInvalid,
                "raw HTTP/1 chunk trailer offset overflow",
            )
        })?;
        if buffer.len() >= empty_trailer_end && &buffer[trailer_start..empty_trailer_end] == b"\r\n"
        {
            buffer.drain(..empty_trailer_end);
            return Ok(ChunkRead::Finished);
        }
        if let Some(relative_end) = find_header_end(&buffer[trailer_start..]) {
            let drain_end = trailer_start
                .checked_add(relative_end)
                .and_then(|value| value.checked_add(4))
                .ok_or_else(|| {
                    TransportError::new(
                        TransportErrorCode::RawHttp1ChunkSizeInvalid,
                        "raw HTTP/1 chunk trailer offset overflow",
                    )
                })?;
            buffer.drain(..drain_end);
            return Ok(ChunkRead::Finished);
        }
        return Ok(ChunkRead::NeedMore);
    }
    let data_end = data_start.checked_add(size).ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::RawHttp1ChunkSizeInvalid,
            "raw HTTP/1 chunk size overflow",
        )
    })?;
    let required = data_end.checked_add(2).ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::RawHttp1ChunkSizeInvalid,
            "raw HTTP/1 chunk size overflow",
        )
    })?;
    if buffer.len() < required {
        return Ok(ChunkRead::NeedMore);
    }
    if &buffer[data_end..required] != b"\r\n" {
        return Err(TransportError::new(
            TransportErrorCode::RawHttp1ChunkTerminatorMalformed,
            "malformed HTTP chunk terminator",
        ));
    }
    let data = buffer[data_start..data_end].to_vec();
    buffer.drain(..required);
    Ok(ChunkRead::Data(data))
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

fn find_crlf(buffer: &[u8]) -> Option<usize> {
    buffer.windows(2).position(|window| window == b"\r\n")
}
