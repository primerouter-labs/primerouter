use std::io::Write;
use std::net::TcpStream;

use crate::error::{TransportError, TransportErrorCode, TransportResult};

pub fn write_empty_response(stream: &mut TcpStream, status: u16) -> TransportResult<()> {
    write_http_response(stream, status, "text/plain; charset=utf-8", b"")
}

pub fn write_empty_response_without_cors(
    stream: &mut TcpStream,
    status: u16,
) -> TransportResult<()> {
    write_http_response_without_cors(stream, status, "text/plain; charset=utf-8", b"")
}

pub fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> TransportResult<()> {
    write_http_response_with_headers(stream, status, content_type, &[], body)
}

pub fn write_http_response_without_cors(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> TransportResult<()> {
    write_http_response_with_headers_without_cors(stream, status, content_type, &[], body)
}

pub fn write_http_response_with_headers(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> TransportResult<()> {
    write_http_response_inner(stream, status, content_type, headers, body, true)
}

pub fn write_http_response_with_headers_without_cors(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> TransportResult<()> {
    write_http_response_inner(stream, status, content_type, headers, body, false)
}

fn write_http_response_inner(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    include_cors: bool,
) -> TransportResult<()> {
    let status_text = status_text(status);
    let mut header = format!(
        "HTTP/1.1 {status} {status_text}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\n",
        body.len(),
    );
    for (name, value) in headers {
        if name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            && !value.contains(['\r', '\n'])
        {
            header.push_str(name);
            header.push_str(": ");
            header.push_str(value);
            header.push_str("\r\n");
        }
    }
    if include_cors {
        header.push_str(
            "access-control-allow-origin: *\r\naccess-control-allow-methods: GET,POST,PUT,DELETE,OPTIONS\r\naccess-control-allow-headers: authorization,content-type,x-api-key\r\n",
        );
    }
    header.push_str("connection: close\r\n\r\n");
    stream.write_all(header.as_bytes()).map_err(|error| {
        TransportError::io(
            TransportErrorCode::HttpResponseHeaderWriteFailed,
            "write HTTP response headers",
            error,
        )
    })?;
    stream.write_all(body).map_err(|error| {
        TransportError::io(
            TransportErrorCode::HttpResponseBodyWriteFailed,
            "write HTTP response body",
            error,
        )
    })?;
    stream.flush().map_err(|error| {
        TransportError::io(
            TransportErrorCode::HttpResponseFlushFailed,
            "flush HTTP response",
            error,
        )
    })?;
    Ok(())
}

pub fn write_sse_response(stream: &mut TcpStream, body: &[u8]) -> TransportResult<()> {
    let header = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream; charset=utf-8\r\ncache-control: no-cache\r\nx-accel-buffering: no\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).map_err(|error| {
        TransportError::io(
            TransportErrorCode::SseResponseHeaderWriteFailed,
            "write SSE response headers",
            error,
        )
    })?;
    stream.write_all(body).map_err(|error| {
        TransportError::io(
            TransportErrorCode::SseResponseBodyWriteFailed,
            "write SSE response body",
            error,
        )
    })?;
    stream.flush().map_err(|error| {
        TransportError::io(
            TransportErrorCode::SseResponseFlushFailed,
            "flush SSE response",
            error,
        )
    })?;
    Ok(())
}

pub fn write_chunked_response_start(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
) -> TransportResult<()> {
    write_chunked_response_start_with_headers(stream, status, content_type, &[])
}

pub fn write_chunked_response_start_with_headers(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    headers: &[(&str, &str)],
) -> TransportResult<()> {
    let status_text = status_text(status);
    let mut header = format!(
        "HTTP/1.1 {status} {status_text}\r\ncontent-type: {content_type}\r\ncache-control: no-cache\r\nx-accel-buffering: no\r\ntransfer-encoding: chunked\r\n",
    );
    for (name, value) in headers {
        if !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            && !value.contains(['\r', '\n'])
        {
            header.push_str(name);
            header.push_str(": ");
            header.push_str(value);
            header.push_str("\r\n");
        }
    }
    header.push_str("access-control-allow-origin: *\r\naccess-control-allow-methods: GET,POST,DELETE,OPTIONS\r\naccess-control-allow-headers: authorization,content-type\r\nconnection: close\r\n\r\n");
    stream.write_all(header.as_bytes()).map_err(|error| {
        TransportError::io(
            TransportErrorCode::ChunkedResponseStartWriteFailed,
            "write chunked response headers",
            error,
        )
    })?;
    stream.flush().map_err(|error| {
        TransportError::io(
            TransportErrorCode::ChunkedResponseStartFlushFailed,
            "flush chunked response headers",
            error,
        )
    })?;
    Ok(())
}

pub fn write_chunked_response_chunk(stream: &mut TcpStream, body: &[u8]) -> TransportResult<()> {
    if body.is_empty() {
        return Ok(());
    }
    write!(stream, "{:x}\r\n", body.len()).map_err(|error| {
        TransportError::io(
            TransportErrorCode::ChunkedResponseSizeWriteFailed,
            "write chunked response size",
            error,
        )
    })?;
    stream.write_all(body).map_err(|error| {
        TransportError::io(
            TransportErrorCode::ChunkedResponseBodyWriteFailed,
            "write chunked response body",
            error,
        )
    })?;
    stream.write_all(b"\r\n").map_err(|error| {
        TransportError::io(
            TransportErrorCode::ChunkedResponseTerminatorWriteFailed,
            "write chunked response terminator",
            error,
        )
    })?;
    stream.flush().map_err(|error| {
        TransportError::io(
            TransportErrorCode::ChunkedResponseChunkFlushFailed,
            "flush chunked response body",
            error,
        )
    })?;
    Ok(())
}

pub fn write_chunked_response_end(stream: &mut TcpStream) -> TransportResult<()> {
    stream.write_all(b"0\r\n\r\n").map_err(|error| {
        TransportError::io(
            TransportErrorCode::ChunkedResponseEndWriteFailed,
            "write chunked response end",
            error,
        )
    })?;
    stream.flush().map_err(|error| {
        TransportError::io(
            TransportErrorCode::ChunkedResponseEndFlushFailed,
            "flush chunked response end",
            error,
        )
    })?;
    Ok(())
}

fn status_text(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        426 => "Upgrade Required",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "OK",
    }
}
