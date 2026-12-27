use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};

use crate::error::{TransportError, TransportErrorCode, TransportResult};

const MAX_HTTP_REQUEST_HEAD_BYTES: usize = 64 * 1024;
const MAX_HTTP_REQUEST_BODY_BYTES: usize = 128 * 1024 * 1024;
const MAX_FILES_HTTP_REQUEST_BODY_BYTES: usize = 512 * 1024 * 1024;
const BODY_READ_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Debug)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

pub fn read_http_request(stream: &mut impl Read) -> TransportResult<HttpRequest> {
    let mut reader = BufReader::new(stream);
    let mut head = Vec::new();
    loop {
        let line = read_line(
            &mut reader,
            MAX_HTTP_REQUEST_HEAD_BYTES.saturating_sub(head.len()),
        )?;
        if line == b"\r\n" {
            break;
        }
        head.extend_from_slice(&line);
    }
    let header = String::from_utf8_lossy(&head);
    let max_body_bytes = max_request_body_bytes(&header);
    let (chunked, length) = body_framing(&header)?;
    let body = if chunked {
        read_chunked_body(&mut reader, max_body_bytes)?
    } else {
        read_fixed_body(&mut reader, length, max_body_bytes)?
    };
    parse_http_request(&head, body, chunked, max_body_bytes)
}

fn max_request_body_bytes(header: &str) -> usize {
    let Some(request_line) = header.lines().next() else {
        return MAX_HTTP_REQUEST_BODY_BYTES;
    };
    let mut parts = request_line.split_whitespace();
    let Some(method) = parts.next() else {
        return MAX_HTTP_REQUEST_BODY_BYTES;
    };
    let Some(raw_path) = parts.next() else {
        return MAX_HTTP_REQUEST_BODY_BYTES;
    };
    if !method.eq_ignore_ascii_case("POST") {
        return MAX_HTTP_REQUEST_BODY_BYTES;
    }
    let path = raw_path
        .split('?')
        .next()
        .unwrap_or(raw_path)
        .trim_end_matches('/');
    if matches!(
        path,
        "/v1/files"
            | "/files"
            | "/openai/v1/files"
            | "/openai/files"
            | "/providers/openai/v1/files"
            | "/providers/openai/files"
    ) {
        MAX_FILES_HTTP_REQUEST_BODY_BYTES
    } else {
        MAX_HTTP_REQUEST_BODY_BYTES
    }
}

fn parse_http_request(
    head: &[u8],
    encoded_body: Vec<u8>,
    chunked: bool,
    max_body_bytes: usize,
) -> TransportResult<HttpRequest> {
    let header = String::from_utf8_lossy(head);
    let mut lines = header.lines();
    let request_line = lines.next().ok_or_else(|| {
        TransportError::new(
            TransportErrorCode::HttpRequestLineMissing,
            "missing request line",
        )
    })?;
    let mut request_parts = request_line.split_whitespace();
    let method = request_parts
        .next()
        .ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::HttpRequestMethodMissing,
                "missing method",
            )
        })?
        .to_string();
    let path = request_parts
        .next()
        .ok_or_else(|| {
            TransportError::new(TransportErrorCode::HttpRequestPathMissing, "missing path")
        })?
        .to_string();
    let mut headers = parse_http_headers(lines)?;
    let body = decode_request_body(
        Cow::Owned(encoded_body),
        headers
            .get("content-encoding")
            .map(String::as_str)
            .unwrap_or_default(),
        max_body_bytes,
    )?;
    let decoded = headers.remove("content-encoding").is_some();
    if decoded || chunked || headers.contains_key("content-length") {
        headers.insert("content-length".to_string(), body.len().to_string());
    }
    if chunked {
        headers.remove("transfer-encoding");
        headers.remove("trailer");
    }

    Ok(HttpRequest {
        method,
        path,
        headers,
        body,
    })
}

pub fn decode_http_request_body(body: &[u8], content_encoding: &str) -> TransportResult<Vec<u8>> {
    decode_request_body(
        Cow::Borrowed(body),
        content_encoding,
        MAX_HTTP_REQUEST_BODY_BYTES,
    )
}

/// Decode an owned request body, retaining its allocation when no decoding is required.
pub fn decode_http_request_body_owned(
    body: Vec<u8>,
    content_encoding: &str,
) -> TransportResult<Vec<u8>> {
    decode_request_body(
        Cow::Owned(body),
        content_encoding,
        MAX_HTTP_REQUEST_BODY_BYTES,
    )
}

fn decode_request_body(
    body: Cow<'_, [u8]>,
    content_encoding: &str,
    max_body_bytes: usize,
) -> TransportResult<Vec<u8>> {
    let encodings = content_encoding
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty() && *value != "identity")
        .collect::<Vec<_>>();
    if encodings.len() > 4 {
        return Err(TransportError::new(
            TransportErrorCode::HttpRequestBodyReadFailed,
            "too many request content encodings",
        ));
    }
    let mut decoded = body;
    for encoding in encodings.into_iter().rev() {
        let cursor = std::io::Cursor::new(decoded);
        let reader: Box<dyn Read + '_> = match encoding.to_ascii_lowercase().as_str() {
            "gzip" => Box::new(flate2::read::MultiGzDecoder::new(cursor)),
            "deflate" => Box::new(flate2::read::ZlibDecoder::new(cursor)),
            "br" => Box::new(brotli::Decompressor::new(cursor, 8192)),
            "zstd" => Box::new(zstd::stream::read::Decoder::new(cursor).map_err(|error| {
                TransportError::io(
                    TransportErrorCode::HttpRequestBodyReadFailed,
                    "decode zstd request body",
                    error,
                )
            })?),
            _ => {
                return Err(TransportError::new(
                    TransportErrorCode::HttpRequestBodyReadFailed,
                    "unsupported request content encoding",
                ));
            }
        };
        let mut limited = reader.take((max_body_bytes as u64) + 1);
        let mut bytes = Vec::new();
        let mut buf = [0u8; BODY_READ_CHUNK_BYTES];
        loop {
            let read = limited.read(&mut buf).map_err(|error| {
                TransportError::io(
                    TransportErrorCode::HttpRequestBodyReadFailed,
                    "decode compressed request body",
                    error,
                )
            })?;
            if read == 0 {
                break;
            }
            if bytes.len().saturating_add(read) > max_body_bytes {
                return Err(body_too_large(max_body_bytes));
            }
            bytes
                .try_reserve(read)
                .map_err(|_| body_too_large(max_body_bytes))?;
            bytes.extend_from_slice(&buf[..read]);
        }
        decoded = Cow::Owned(bytes);
    }
    Ok(decoded.into_owned())
}

fn parse_http_headers<'a>(
    lines: impl Iterator<Item = &'a str>,
) -> TransportResult<HashMap<String, String>> {
    let mut headers = HashMap::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Err(invalid_framing("invalid HTTP header"));
        };
        if name.is_empty()
            || name
                .bytes()
                .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
        {
            return Err(invalid_framing("invalid HTTP header name"));
        }
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
    }
    Ok(headers)
}

fn body_too_large(max_body_bytes: usize) -> TransportError {
    TransportError::new(
        TransportErrorCode::HttpRequestBodyTooLarge,
        format!(
            "HTTP request body exceeds {} MiB",
            max_body_bytes / (1024 * 1024)
        ),
    )
}

fn read_fixed_body(
    reader: &mut impl Read,
    length: usize,
    max_body_bytes: usize,
) -> TransportResult<Vec<u8>> {
    if length > max_body_bytes {
        return Err(body_too_large(max_body_bytes));
    }
    if length == 0 {
        return Ok(Vec::new());
    }
    let mut body = Vec::new();
    let mut limited = reader.take(length as u64);
    let mut buf = [0u8; BODY_READ_CHUNK_BYTES];
    while body.len() < length {
        let read = limited.read(&mut buf).map_err(body_read_error)?;
        if read == 0 {
            return Err(body_read_error(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "unexpected EOF while reading HTTP request body",
            )));
        }
        body.try_reserve(read)
            .map_err(|_| body_too_large(max_body_bytes))?;
        body.extend_from_slice(&buf[..read]);
    }
    Ok(body)
}

fn body_read_error(error: std::io::Error) -> TransportError {
    TransportError::io(
        TransportErrorCode::HttpRequestBodyReadFailed,
        "read HTTP request body",
        error,
    )
}

fn invalid_framing(message: &str) -> TransportError {
    TransportError::new(TransportErrorCode::HttpRequestBodyReadFailed, message)
}

fn read_line(reader: &mut impl BufRead, limit: usize) -> TransportResult<Vec<u8>> {
    let mut line = Vec::new();
    reader
        .take(limit as u64 + 1)
        .read_until(b'\n', &mut line)
        .map_err(body_read_error)?;
    if line.len() > limit {
        return Err(TransportError::new(
            TransportErrorCode::HttpRequestHeadersTooLarge,
            "HTTP request metadata exceeds 64 KiB",
        ));
    }
    if !line.ends_with(b"\r\n") {
        return Err(invalid_framing(
            "HTTP request metadata is incomplete or has an invalid line ending",
        ));
    }
    Ok(line)
}

fn body_framing(header: &str) -> TransportResult<(bool, usize)> {
    let mut length = None;
    let mut encodings = Vec::new();
    for line in header.lines().skip(1) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("content-length") {
            for value in value.split(',').map(str::trim) {
                if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err(invalid_framing("invalid HTTP Content-Length"));
                }
                let value = value
                    .parse::<usize>()
                    .map_err(|_| invalid_framing("invalid HTTP Content-Length"))?;
                if length.is_some_and(|previous| previous != value) {
                    return Err(invalid_framing("conflicting HTTP Content-Length headers"));
                }
                length = Some(value);
            }
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            encodings.extend(
                value
                    .split(',')
                    .map(|value| value.trim().to_ascii_lowercase()),
            );
        }
    }
    if !encodings.is_empty() {
        if length.is_some() || encodings.len() != 1 || encodings[0] != "chunked" {
            return Err(invalid_framing(
                "unsupported or ambiguous HTTP transfer framing",
            ));
        }
        return Ok((true, 0));
    }
    Ok((false, length.unwrap_or(0)))
}

fn read_chunked_body(
    reader: &mut impl BufRead,
    max_body_bytes: usize,
) -> TransportResult<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let line = read_line(reader, MAX_HTTP_REQUEST_HEAD_BYTES)?;
        let line = std::str::from_utf8(&line).map_err(|_| invalid_framing("invalid chunk size"))?;
        let size = line
            .trim_end_matches("\r\n")
            .split(';')
            .next()
            .unwrap_or_default()
            .trim();
        if size.is_empty() || !size.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(invalid_framing("invalid chunk size"));
        }
        let size =
            usize::from_str_radix(size, 16).map_err(|_| invalid_framing("chunk size overflow"))?;
        if size == 0 {
            let mut remaining = MAX_HTTP_REQUEST_HEAD_BYTES;
            loop {
                let trailer = read_line(reader, remaining)?;
                remaining = remaining.saturating_sub(trailer.len());
                if trailer == b"\r\n" {
                    return Ok(body);
                }
            }
        }
        let end = body
            .len()
            .checked_add(size)
            .ok_or_else(|| invalid_framing("chunk size overflow"))?;
        if end > max_body_bytes {
            return Err(body_too_large(max_body_bytes));
        }
        let mut remaining = size;
        let mut buf = [0u8; BODY_READ_CHUNK_BYTES];
        while remaining > 0 {
            let to_read = remaining.min(buf.len());
            let read = reader.read(&mut buf[..to_read]).map_err(body_read_error)?;
            if read == 0 {
                return Err(body_read_error(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "unexpected EOF while reading chunked HTTP request body",
                )));
            }
            body.try_reserve(read)
                .map_err(|_| body_too_large(max_body_bytes))?;
            body.extend_from_slice(&buf[..read]);
            remaining -= read;
        }
        let mut terminator = [0; 2];
        reader
            .read_exact(&mut terminator)
            .map_err(body_read_error)?;
        if terminator != *b"\r\n" {
            return Err(invalid_framing("invalid chunk terminator"));
        }
    }
}
