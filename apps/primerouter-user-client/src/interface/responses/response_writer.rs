use crate::domain::error::UserClientResult;
use crate::domain::provider_api::RelayCompletionResult;
use primerouter_transport::http::response::write_http_response_with_headers;
use std::net::TcpStream;

pub(crate) fn request_json_stream_flag(value: &serde_json::Value) -> bool {
    value
        .get("stream")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

pub(crate) fn write_raw_upstream_response(
    stream: &mut TcpStream,
    request_is_stream: bool,
    response: RelayCompletionResult,
) -> UserClientResult<()> {
    let response_is_sse = response
        .content_type
        .as_deref()
        .map(|value| value.to_ascii_lowercase().starts_with("text/event-stream"))
        .unwrap_or(false);
    let mut headers = Vec::new();
    if let Some(request_id) = response.response_headers.get("x-request-id") {
        headers.push(("x-request-id", request_id.as_str()));
    }
    if request_is_stream || response_is_sse {
        headers.push(("cache-control", "no-cache"));
        write_http_response_with_headers(
            stream,
            200,
            "text/event-stream; charset=utf-8",
            &headers,
            &response.content_bytes,
        )
        .map_err(|error| {
            let disconnected = error.is_peer_disconnect();
            crate::domain::error::UserClientError::new(
                crate::domain::error::UserClientApiStatus::SseResponseWriteFailed,
                error.to_string(),
            )
            .with_response_write_failure(200, disconnected)
            .with_source(error)
        })
    } else {
        write_http_response_with_headers(
            stream,
            200,
            response
                .content_type
                .as_deref()
                .unwrap_or("application/json"),
            &headers,
            &response.content_bytes,
        )
        .map_err(|error| {
            let disconnected = error.is_peer_disconnect();
            crate::domain::error::UserClientError::new(
                crate::domain::error::UserClientApiStatus::RawUpstreamResponseWriteFailed,
                error.to_string(),
            )
            .with_response_write_failure(200, disconnected)
            .with_source(error)
        })
    }
}
