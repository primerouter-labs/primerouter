use crate::error::{TransportError, TransportErrorCode, TransportResult, error_with_sources};
use std::io::{BufRead, BufReader, Read};

#[derive(Debug, Clone)]
pub struct BlockingSseRequest {
    url: String,
    headers: reqwest::header::HeaderMap,
}

impl BlockingSseRequest {
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            headers: reqwest::header::HeaderMap::new(),
        }
    }

    pub fn header(mut self, name: &str, value: &str) -> TransportResult<Self> {
        self.headers.insert(
            reqwest::header::HeaderName::from_bytes(name.as_bytes()).map_err(|error| {
                TransportError::with_source(
                    TransportErrorCode::SseRequestHeaderNameInvalid,
                    "invalid SSE request header name",
                    error,
                )
            })?,
            reqwest::header::HeaderValue::from_str(value).map_err(|error| {
                TransportError::with_source(
                    TransportErrorCode::SseRequestHeaderValueInvalid,
                    "invalid SSE request header value",
                    error,
                )
            })?,
        );
        Ok(self)
    }

    pub fn headers(mut self, headers: reqwest::header::HeaderMap) -> Self {
        self.headers.extend(headers);
        self
    }
}

pub fn stream_blocking_sse_events(
    request: BlockingSseRequest,
    should_continue: impl FnMut() -> bool,
    on_event: impl FnMut(&str) -> TransportResult<()>,
) -> TransportResult<()> {
    let mut headers = request.headers;
    if !headers.contains_key(reqwest::header::ACCEPT) {
        headers.insert(
            reqwest::header::ACCEPT,
            reqwest::header::HeaderValue::from_static("text/event-stream"),
        );
    }
    let response = reqwest::blocking::Client::builder()
        .dns_resolver(crate::dns::client_resolver())
        .timeout(None)
        .build()
        .map_err(|error| {
            let error = error.without_url();
            let detail = error_with_sources(&error);
            TransportError::with_source(TransportErrorCode::SseClientBuildFailed, detail, error)
        })?
        .get(request.url)
        .headers(headers)
        .send()
        .map_err(|error| {
            let error = error.without_url();
            let detail = error_with_sources(&error);
            TransportError::with_source(TransportErrorCode::SseRequestSendFailed, detail, error)
        })?
        .error_for_status()
        .map_err(|error| {
            let error = error.without_url();
            let detail = error_with_sources(&error);
            TransportError::with_source(
                TransportErrorCode::SseResponseStatusRejected,
                detail,
                error,
            )
        })?;

    read_blocking_sse_events(response, should_continue, on_event)
}

pub fn read_blocking_sse_events<R: Read>(
    reader: R,
    mut should_continue: impl FnMut() -> bool,
    mut on_event: impl FnMut(&str) -> TransportResult<()>,
) -> TransportResult<()> {
    let reader = BufReader::new(reader);
    let mut data = String::new();
    for line in reader.lines() {
        if !should_continue() {
            return Ok(());
        }
        let line = line.map_err(|error| {
            TransportError::io(
                TransportErrorCode::SseResponseLineReadFailed,
                "read SSE response line",
                error,
            )
        })?;
        if let Some(rest) = line.strip_prefix("data:") {
            data.push_str(rest.trim_start());
            continue;
        }
        if line.is_empty() && !data.is_empty() {
            if should_continue() {
                on_event(&data)?;
            }
            data.clear();
        }
    }
    if !data.is_empty() && should_continue() {
        on_event(&data)?;
    }
    Ok(())
}

pub fn sse_data_payloads(body: &str) -> Vec<String> {
    let mut payloads = Vec::new();
    let mut current = Vec::new();
    for line in body.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                payloads.push(current.join("\n"));
                current.clear();
            }
            continue;
        }
        if let Some(data) = line.strip_prefix("data:") {
            current.push(data.trim_start().to_string());
        }
    }
    if !current.is_empty() {
        payloads.push(current.join("\n"));
    }
    payloads
}

pub fn push_sse_event(
    body: &mut Vec<u8>,
    event: &str,
    value: &serde_json::Value,
) -> TransportResult<()> {
    body.extend_from_slice(format!("event: {event}\n").as_bytes());
    push_sse_data(body, value)
}

pub fn push_sse_data(body: &mut Vec<u8>, value: &serde_json::Value) -> TransportResult<()> {
    body.extend_from_slice(b"data: ");
    serde_json::to_writer(&mut *body, value).map_err(|error| {
        TransportError::with_source(
            TransportErrorCode::SseEventJsonSerializationFailed,
            "serialize SSE event JSON",
            error,
        )
    })?;
    body.extend_from_slice(b"\n\n");
    Ok(())
}

pub fn push_sse_raw_data(body: &mut Vec<u8>, value: &str) {
    body.extend_from_slice(format!("data: {value}\n\n").as_bytes());
}
