//! Blocking JSON-over-HTTP helpers for PrimeRouter relay-style APIs.
//!
//! This module owns transport mechanics and the generic PrimeRouter API envelope.
//! It must not contain account, credential, model, provider, or routing policy.

use crate::error::RemoteHttpApiError;
use flate2::read::MultiGzDecoder;
use reqwest::Method;
use reqwest::blocking::Client;
use reqwest::header::{
    ACCEPT, ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::fmt::{Display, Formatter};
use std::io::Read;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const RELAY_HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const RELAY_HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const RELAY_HTTP_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(90);

fn relay_http_client() -> RelayHttpClientResult<Client> {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client.clone());
    }
    let client = Client::builder()
        .dns_resolver(crate::dns::client_resolver())
        // Relay JSON control uses H1 for Windows TUN compatibility; gRPC keeps its separate H2 channel.
        .http1_only()
        // Decode explicitly below, independent of workspace reqwest feature unification.
        .no_gzip()
        .no_brotli()
        .no_zstd()
        .no_deflate()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(RELAY_HTTP_CONNECT_TIMEOUT)
        .timeout(None)
        .pool_idle_timeout(RELAY_HTTP_POOL_IDLE_TIMEOUT)
        .build()
        .map_err(RelayHttpClientError::ClientInitializationFailed)?;
    // Cache only successful initialization; request headers remain local to each builder.
    Ok(CLIENT.get_or_init(|| client).clone())
}

fn response_is_gzip(response: &reqwest::blocking::Response) -> RelayHttpClientResult<bool> {
    match response.headers().get(CONTENT_ENCODING) {
        None => Ok(false),
        Some(value) if value.as_bytes().eq_ignore_ascii_case(b"identity") => Ok(false),
        Some(value) if value.as_bytes().eq_ignore_ascii_case(b"gzip") => Ok(true),
        _ => Err(RelayHttpClientError::ResponseContentEncodingUnsupported),
    }
}

pub type RelayHttpClientResult<T> = Result<T, RelayHttpClientError>;

#[derive(Debug)]
pub enum RelayHttpClientError {
    ClientInitializationFailed(reqwest::Error),
    RequestTimedOut(reqwest::Error),
    RequestFailed(reqwest::Error),
    ResponseBodyReadTimedOut(RelayResponseReadFailure),
    ResponseBodyReadFailed(RelayResponseReadFailure),
    ResponseStreamReadFailed(std::io::Error),
    ResponseContentDecodingFailed(std::io::Error),
    ResponseContentEncodingUnsupported,
    ResponseJsonInvalid(serde_json::Error),
    ResponsePayloadInvalid(serde_json::Error),
    ResponseEnvelopeInvalid(serde_json::Error),
    ResponseDataMissing { operation: String },
    ResponseDataSerializationFailed(serde_json::Error),
    UrlInvalid(url::ParseError),
    UrlSchemeUnsupported,
    UrlHostMissing,
    UrlPortMissing,
    ResponseHeaderMissing,
    ResponseStatusMissing,
    ResponseStatusInvalid(std::num::ParseIntError),
    ChunkSizeLineMissing,
    ChunkSizeInvalid(std::num::ParseIntError),
    ChunkBodyTruncated,
    RemoteApi(Box<RemoteHttpApiError>),
}

#[derive(Debug)]
pub struct RelayResponseReadFailure {
    source: reqwest::Error,
    endpoint: url::Url,
    method: Method,
    status: u16,
    version: reqwest::Version,
    encoding: String,
    declared_bytes: Option<u64>,
    headers_millis: u128,
    body_millis: u128,
    cf_ray: Option<String>,
    peer_addr: Option<std::net::SocketAddr>,
}

impl Display for RelayResponseReadFailure {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "endpoint={}; method={}; status={}; protocol={:?}; encoding={}; declaredBytes={:?}; receivedBytes=unknown; headersMs={}; bodyMs={}; cfRay={}; peerAddr={:?}; cause={}",
            self.endpoint,
            self.method,
            self.status,
            self.version,
            self.encoding,
            self.declared_bytes,
            self.headers_millis,
            self.body_millis,
            self.cf_ray.as_deref().unwrap_or("none"),
            self.peer_addr,
            self.source
        )
    }
}

impl std::error::Error for RelayResponseReadFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

impl RelayHttpClientError {
    pub fn remote_http_api_error(&self) -> Option<&RemoteHttpApiError> {
        match self {
            Self::RemoteApi(error) => Some(error.as_ref()),
            _ => None,
        }
    }
}

impl Display for RelayHttpClientError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ClientInitializationFailed(error) => {
                write!(formatter, "initialize Relay HTTP client: {error}")
            }
            Self::RequestTimedOut(error) => {
                write!(formatter, "Relay HTTP request timed out: {error}")
            }
            Self::RequestFailed(error) => write!(formatter, "send Relay HTTP request: {error}"),
            Self::ResponseBodyReadTimedOut(error) => {
                write!(
                    formatter,
                    "Relay HTTP response body read timed out: {error}"
                )
            }
            Self::ResponseBodyReadFailed(error) => {
                write!(formatter, "read Relay HTTP response body: {error}")
            }
            Self::ResponseStreamReadFailed(error) => {
                write!(formatter, "read Relay HTTP response stream: {error}")
            }
            Self::ResponseContentDecodingFailed(error) => {
                write!(formatter, "decode Relay gzip response: {error}")
            }
            Self::ResponseContentEncodingUnsupported => {
                formatter.write_str("unsupported Relay response content encoding")
            }
            Self::ResponseJsonInvalid(error) => {
                write!(formatter, "decode Relay response JSON: {error}")
            }
            Self::ResponsePayloadInvalid(error) => {
                write!(formatter, "decode Relay response payload: {error}")
            }
            Self::ResponseEnvelopeInvalid(error) => {
                write!(formatter, "decode Relay response envelope: {error}")
            }
            Self::ResponseDataMissing { operation } => {
                write!(formatter, "{operation} response did not include data")
            }
            Self::ResponseDataSerializationFailed(error) => {
                write!(formatter, "serialize Relay response data: {error}")
            }
            Self::UrlInvalid(error) => write!(formatter, "parse Relay HTTP URL: {error}"),
            Self::UrlSchemeUnsupported => formatter.write_str("Relay URL must use http or https"),
            Self::UrlHostMissing => formatter.write_str("Relay URL host is missing"),
            Self::UrlPortMissing => formatter.write_str("Relay URL port is missing"),
            Self::ResponseHeaderMissing => {
                formatter.write_str("Relay HTTP response header is missing")
            }
            Self::ResponseStatusMissing => {
                formatter.write_str("Relay HTTP response status is missing")
            }
            Self::ResponseStatusInvalid(error) => {
                write!(formatter, "Relay HTTP response status is invalid: {error}")
            }
            Self::ChunkSizeLineMissing => {
                formatter.write_str("Relay chunked response size line is missing")
            }
            Self::ChunkSizeInvalid(error) => {
                write!(formatter, "Relay chunked response size is invalid: {error}")
            }
            Self::ChunkBodyTruncated => {
                formatter.write_str("Relay chunked response body is truncated")
            }
            Self::RemoteApi(error) => Display::fmt(error, formatter),
        }
    }
}

impl std::error::Error for RelayHttpClientError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::ClientInitializationFailed(error)
            | Self::RequestTimedOut(error)
            | Self::RequestFailed(error) => Some(error),
            Self::ResponseBodyReadTimedOut(error) | Self::ResponseBodyReadFailed(error) => {
                Some(error)
            }
            Self::ResponseStreamReadFailed(error) | Self::ResponseContentDecodingFailed(error) => {
                Some(error)
            }
            Self::ResponseJsonInvalid(error)
            | Self::ResponsePayloadInvalid(error)
            | Self::ResponseEnvelopeInvalid(error)
            | Self::ResponseDataSerializationFailed(error) => Some(error),
            Self::ResponseStatusInvalid(error) | Self::ChunkSizeInvalid(error) => Some(error),
            Self::RemoteApi(error) => Some(error.as_ref()),
            Self::ResponseDataMissing { .. }
            | Self::ResponseContentEncodingUnsupported
            | Self::UrlSchemeUnsupported
            | Self::UrlHostMissing
            | Self::UrlPortMissing
            | Self::ResponseHeaderMissing
            | Self::ResponseStatusMissing
            | Self::ChunkSizeLineMissing
            | Self::ChunkBodyTruncated => None,
            Self::UrlInvalid(error) => Some(error),
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct ParsedHttpUrl {
    pub scheme: HttpScheme,
    pub host: String,
    pub port: u16,
    pub path: String,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum HttpScheme {
    Http,
    Https,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiEnvelope<T> {
    biz_code: i32,
    success: bool,
    message: String,
    #[serde(default)]
    error_code: Option<String>,
    #[serde(default)]
    remote_error: Option<primerouter_error_contract::RemoteErrorIdentity>,
    data: Option<T>,
}

pub fn remote_http_api_error_from_error(
    error: &RelayHttpClientError,
) -> Option<&RemoteHttpApiError> {
    error.remote_http_api_error()
}

pub fn get_json_with_user_api_key(api_key: &str, url: &str) -> RelayHttpClientResult<Vec<u8>> {
    send_json_with_user_api_key(Method::GET, api_key, url, None)
}

pub fn get_conditional_public_json(
    url: &str,
    etag: &str,
    limit: Option<u64>,
) -> RelayHttpClientResult<Option<Vec<u8>>> {
    let client = relay_http_client()?;
    let response = client
        .get(url)
        .timeout(RELAY_HTTP_TIMEOUT)
        .header(ACCEPT, "application/json")
        .header(ACCEPT_ENCODING, "gzip")
        .header("If-None-Match", etag)
        .send()
        .map_err(|error| RelayHttpClientError::RequestFailed(error.without_url()))?;
    let status = response.status().as_u16();
    if status == 304 {
        return Ok(None);
    }
    let gzip = response_is_gzip(&response)?;
    let mut reader: Box<dyn Read> = if gzip {
        Box::new(MultiGzDecoder::new(response))
    } else {
        Box::new(response)
    };
    let mut bytes = Vec::new();
    let read = match limit {
        Some(limit) => reader.take(limit.saturating_add(1)).read_to_end(&mut bytes),
        None => reader.read_to_end(&mut bytes),
    };
    read.map_err(|error| {
        if gzip
            && matches!(
                error.kind(),
                std::io::ErrorKind::InvalidData
                    | std::io::ErrorKind::InvalidInput
                    | std::io::ErrorKind::UnexpectedEof
            )
            && !error
                .get_ref()
                .is_some_and(|source| source.is::<reqwest::Error>())
        {
            RelayHttpClientError::ResponseContentDecodingFailed(error)
        } else {
            RelayHttpClientError::ResponseStreamReadFailed(error)
        }
    })?;
    if limit.is_some_and(|limit| bytes.len() as u64 > limit) {
        return Err(RelayHttpClientError::ResponseDataMissing {
            operation: "bounded public configuration exceeded body limit".into(),
        });
    }
    if !(200..300).contains(&status) {
        return Err(remote_http_error(
            "public configuration",
            Some(status),
            &bytes,
        ));
    }
    Ok(Some(bytes))
}

pub fn post_json_with_user_api_key(
    api_key: &str,
    url: &str,
    body: &[u8],
) -> RelayHttpClientResult<Vec<u8>> {
    send_json_with_user_api_key(Method::POST, api_key, url, Some(body))
}

pub fn get_json_with_key_header(
    header_name: HeaderName,
    api_key: &str,
    url: &str,
) -> RelayHttpClientResult<Vec<u8>> {
    send_json_with_key_header(Method::GET, header_name, api_key, url, None)
}

pub fn get_json_with_key_header_and_headers(
    header_name: HeaderName,
    api_key: &str,
    url: &str,
    headers: HeaderMap,
) -> RelayHttpClientResult<Vec<u8>> {
    send_json_with_key_header_and_headers(Method::GET, header_name, api_key, url, None, headers)
}

pub fn post_json_with_key_header(
    header_name: HeaderName,
    api_key: &str,
    url: &str,
    body: &[u8],
) -> RelayHttpClientResult<Vec<u8>> {
    send_json_with_key_header(Method::POST, header_name, api_key, url, Some(body))
}

pub fn post_json_with_key_header_and_headers(
    header_name: HeaderName,
    api_key: &str,
    url: &str,
    body: &[u8],
    headers: HeaderMap,
) -> RelayHttpClientResult<Vec<u8>> {
    send_json_with_key_header_and_headers(
        Method::POST,
        header_name,
        api_key,
        url,
        Some(body),
        headers,
    )
}

pub fn send_json_with_user_api_key(
    method: Method,
    api_key: &str,
    url: &str,
    body: Option<&[u8]>,
) -> RelayHttpClientResult<Vec<u8>> {
    send_json_with_key_header(
        method,
        HeaderName::from_static("user-api-key"),
        api_key,
        url,
        body,
    )
}

pub fn send_json_with_key_header(
    method: Method,
    header_name: HeaderName,
    api_key: &str,
    url: &str,
    body: Option<&[u8]>,
) -> RelayHttpClientResult<Vec<u8>> {
    send_json_with_key_header_and_headers(method, header_name, api_key, url, body, HeaderMap::new())
}

pub fn send_json_with_key_header_and_headers(
    method: Method,
    header_name: HeaderName,
    api_key: &str,
    url: &str,
    body: Option<&[u8]>,
    headers: HeaderMap,
) -> RelayHttpClientResult<Vec<u8>> {
    send_json_with_key_header_and_headers_and_timeout(
        method,
        header_name,
        api_key,
        url,
        body,
        headers,
        Some(RELAY_HTTP_TIMEOUT),
    )
}

pub fn send_json_with_key_header_and_headers_and_timeout(
    method: Method,
    header_name: HeaderName,
    api_key: &str,
    url: &str,
    body: Option<&[u8]>,
    headers: HeaderMap,
    timeout: Option<Duration>,
) -> RelayHttpClientResult<Vec<u8>> {
    let client = relay_http_client()?;
    let mut headers = headers;
    headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("gzip"));
    let mut request = client
        .request(method.clone(), url.trim())
        .header(header_name, api_key)
        .header(ACCEPT, "application/json")
        .headers(headers);
    if let Some(timeout) = timeout {
        request = request.timeout(timeout);
    }
    if let Some(body) = body {
        request = request
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_vec());
    }
    let sent_at = Instant::now();
    let response = request.send().map_err(|error| {
        let error = error.without_url();
        if error.is_timeout() {
            RelayHttpClientError::RequestTimedOut(error)
        } else {
            RelayHttpClientError::RequestFailed(error)
        }
    })?;
    let status = response.status().as_u16();
    let gzip = response_is_gzip(&response);
    let headers_millis = sent_at.elapsed().as_millis();
    // Endpoint diagnostics never include credentials, query parameters or fragments.
    let mut endpoint = response.url().clone();
    let _ = endpoint.set_username("");
    let _ = endpoint.set_password(None);
    endpoint.set_query(None);
    endpoint.set_fragment(None);
    let version = response.version();
    let encoding = match response
        .headers()
        .get(CONTENT_ENCODING)
        .and_then(|value| value.to_str().ok())
    {
        None => "identity",
        Some("gzip") => "gzip",
        Some("br") => "br",
        Some("zstd") => "zstd",
        Some("deflate") => "deflate",
        Some("identity") => "identity",
        Some(_) => "other",
    }
    .to_string();
    let declared_bytes = response.content_length();
    let cf_ray = response
        .headers()
        .get("cf-ray")
        .and_then(|value| value.to_str().ok())
        .filter(|value| {
            value.len() <= 96
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
        .map(str::to_string);
    let reading_at = Instant::now();
    let peer_addr = response.remote_addr();
    let body = response
        .bytes()
        .map_err(|source| {
            let timed_out = source.is_timeout();
            // bytes() retains its whole-body timeout, but does not expose partial bytes on error.
            let source = source.with_url(endpoint.clone());
            let failure = RelayResponseReadFailure {
                source,
                endpoint,
                method,
                status,
                version,
                encoding,
                declared_bytes,
                headers_millis,
                body_millis: reading_at.elapsed().as_millis(),
                cf_ray,
                peer_addr,
            };
            if timed_out {
                RelayHttpClientError::ResponseBodyReadTimedOut(failure)
            } else {
                RelayHttpClientError::ResponseBodyReadFailed(failure)
            }
        })?
        .to_vec();
    let body = if gzip? {
        let mut decoded = Vec::new();
        MultiGzDecoder::new(body.as_slice())
            .read_to_end(&mut decoded)
            .map_err(RelayHttpClientError::ResponseContentDecodingFailed)?;
        decoded
    } else {
        body
    };
    read_success_response_body(status, &body, url)
}

pub fn read_success_response<R: Read>(mut stream: R, peer: &str) -> RelayHttpClientResult<Vec<u8>> {
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .map_err(RelayHttpClientError::ResponseStreamReadFailed)?;
    let status = parse_status(&response)?;
    let body = response_body(&response)?;
    read_success_response_body(status, &body, peer)
}

pub fn read_success_response_body(
    status: u16,
    body: &[u8],
    peer: &str,
) -> RelayHttpClientResult<Vec<u8>> {
    if !(200..=299).contains(&status) {
        return Err(remote_http_error(peer, Some(status), body));
    }
    unwrap_api_response_body(body, peer)
}

pub fn decode_api_response<T: DeserializeOwned>(
    body: &[u8],
    operation: &str,
) -> RelayHttpClientResult<T> {
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(RelayHttpClientError::ResponseJsonInvalid)?;
    if !is_api_response_value(&value) {
        return serde_json::from_value(value).map_err(RelayHttpClientError::ResponsePayloadInvalid);
    }
    let response: ApiEnvelope<T> =
        serde_json::from_value(value).map_err(RelayHttpClientError::ResponseEnvelopeInvalid)?;
    if !response.success {
        return Err(RelayHttpClientError::RemoteApi(Box::new(
            RemoteHttpApiError::new(
                operation,
                None,
                Some(response.biz_code),
                Some(response.message),
            )
            .with_error_code(response.error_code)
            .with_remote_error(response.remote_error),
        )));
    }
    response
        .data
        .ok_or_else(|| RelayHttpClientError::ResponseDataMissing {
            operation: operation.to_string(),
        })
}

pub fn unwrap_api_response_body(body: &[u8], operation: &str) -> RelayHttpClientResult<Vec<u8>> {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) else {
        return Ok(body.to_vec());
    };
    if !is_api_response_value(&value) {
        return Ok(body.to_vec());
    }

    let response: ApiEnvelope<serde_json::Value> =
        serde_json::from_value(value).map_err(RelayHttpClientError::ResponseEnvelopeInvalid)?;
    if !response.success {
        return Err(RelayHttpClientError::RemoteApi(Box::new(
            RemoteHttpApiError::new(
                operation,
                None,
                Some(response.biz_code),
                Some(response.message),
            )
            .with_error_code(response.error_code)
            .with_remote_error(response.remote_error),
        )));
    }
    serde_json::to_vec(&response.data.unwrap_or(serde_json::Value::Null))
        .map_err(RelayHttpClientError::ResponseDataSerializationFailed)
}

pub fn parse_http_url(url: &str) -> RelayHttpClientResult<ParsedHttpUrl> {
    let parsed = reqwest::Url::parse(url.trim()).map_err(RelayHttpClientError::UrlInvalid)?;
    let scheme = match parsed.scheme() {
        "http" => HttpScheme::Http,
        "https" => HttpScheme::Https,
        _ => return Err(RelayHttpClientError::UrlSchemeUnsupported),
    };
    let host = parsed
        .host_str()
        .filter(|host| !host.trim().is_empty())
        .ok_or(RelayHttpClientError::UrlHostMissing)?
        .to_string();
    let port = parsed
        .port_or_known_default()
        .ok_or(RelayHttpClientError::UrlPortMissing)?;
    let mut path = parsed.path().to_string();
    if path.is_empty() {
        path.push('/');
    }
    if let Some(query) = parsed.query() {
        path.push('?');
        path.push_str(query);
    }
    Ok(ParsedHttpUrl {
        scheme,
        host,
        port,
        path,
    })
}

pub fn path_encode(value: &str) -> String {
    super::url::encode_query_component(value)
}

pub fn parse_status(response: &[u8]) -> RelayHttpClientResult<u16> {
    let header_end =
        find_header_end(response).ok_or(RelayHttpClientError::ResponseHeaderMissing)?;
    let header = String::from_utf8_lossy(&response[..header_end]);
    let status = header
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .ok_or(RelayHttpClientError::ResponseStatusMissing)?
        .parse()
        .map_err(RelayHttpClientError::ResponseStatusInvalid)?;
    Ok(status)
}

pub fn response_body(response: &[u8]) -> RelayHttpClientResult<Vec<u8>> {
    let header_end =
        find_header_end(response).ok_or(RelayHttpClientError::ResponseHeaderMissing)?;
    let header = String::from_utf8_lossy(&response[..header_end]);
    let body = &response[header_end + 4..];
    if header
        .lines()
        .any(|line| line.eq_ignore_ascii_case("transfer-encoding: chunked"))
    {
        decode_chunked_body(body)
    } else {
        Ok(body.to_vec())
    }
}

pub fn decode_chunked_body(body: &[u8]) -> RelayHttpClientResult<Vec<u8>> {
    let mut decoded = Vec::new();
    let mut offset = 0usize;

    loop {
        let remaining = body
            .get(offset..)
            .ok_or(RelayHttpClientError::ChunkBodyTruncated)?;
        let rel_end = remaining
            .windows(2)
            .position(|window| window == b"\r\n")
            .ok_or(RelayHttpClientError::ChunkSizeLineMissing)?;
        let size_line_end = offset
            .checked_add(rel_end)
            .ok_or(RelayHttpClientError::ChunkBodyTruncated)?;
        let size_line = String::from_utf8_lossy(&body[offset..size_line_end]);
        let size_hex = size_line.split(';').next().unwrap_or_default().trim();
        let size =
            usize::from_str_radix(size_hex, 16).map_err(RelayHttpClientError::ChunkSizeInvalid)?;
        offset = size_line_end
            .checked_add(2)
            .ok_or(RelayHttpClientError::ChunkBodyTruncated)?;

        if size == 0 {
            break;
        }
        let chunk_end = offset
            .checked_add(size)
            .ok_or(RelayHttpClientError::ChunkBodyTruncated)?;
        let next_offset = chunk_end
            .checked_add(2)
            .ok_or(RelayHttpClientError::ChunkBodyTruncated)?;
        if next_offset > body.len() || &body[chunk_end..next_offset] != b"\r\n" {
            return Err(RelayHttpClientError::ChunkBodyTruncated);
        }
        decoded.extend_from_slice(&body[offset..chunk_end]);
        offset = next_offset;
    }

    Ok(decoded)
}

fn remote_http_error(operation: &str, status: Option<u16>, body: &[u8]) -> RelayHttpClientError {
    if let Some(error) = api_error_from_body(operation, status, body) {
        return RelayHttpClientError::RemoteApi(Box::new(error));
    }
    RelayHttpClientError::RemoteApi(Box::new(RemoteHttpApiError::new(
        operation,
        status,
        None,
        api_error_message(body),
    )))
}

fn api_error_from_body(
    operation: &str,
    status: Option<u16>,
    body: &[u8],
) -> Option<RemoteHttpApiError> {
    let value = serde_json::from_slice::<serde_json::Value>(body).ok()?;
    if is_api_response_value(&value) {
        let response: ApiEnvelope<serde_json::Value> = serde_json::from_value(value).ok()?;
        return Some(
            RemoteHttpApiError::new(
                operation,
                status,
                Some(response.biz_code),
                Some(response.message),
            )
            .with_error_code(response.error_code)
            .with_remote_error(response.remote_error),
        );
    }
    Some(RemoteHttpApiError::new(operation, status, None, None))
}

fn api_error_message(body: &[u8]) -> Option<String> {
    let value = serde_json::from_slice::<serde_json::Value>(body).ok()?;
    if is_api_response_value(&value) {
        let response: ApiEnvelope<serde_json::Value> = serde_json::from_value(value).ok()?;
        return Some(response.message);
    }
    None
}

fn is_api_response_value(value: &serde_json::Value) -> bool {
    value
        .as_object()
        .map(|object| {
            object
                .get("success")
                .and_then(serde_json::Value::as_bool)
                .is_some()
                && object.contains_key("bizCode")
        })
        .unwrap_or(false)
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}
