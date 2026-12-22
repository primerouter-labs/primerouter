use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use primerouter_error_contract::RemoteErrorIdentity;
use primerouter_transport::error::TransportError;
use primerouter_transport::http::websocket_server::{
    write_websocket_close_frame, write_websocket_text_frame,
};
use serde_json::json;
use std::net::TcpStream;

struct ErrorWriteStatuses {
    serialize: UserClientApiStatus,
    write_text: UserClientApiStatus,
    write_close: UserClientApiStatus,
}

const LOCAL_ERROR_STATUSES: ErrorWriteStatuses = ErrorWriteStatuses {
    serialize: UserClientApiStatus::ResponsesWebSocketLocalErrorEventSerializationFailed,
    write_text: UserClientApiStatus::ResponsesWebSocketLocalErrorWriteFailed,
    write_close: UserClientApiStatus::ResponsesWebSocketLocalErrorCloseWriteFailed,
};

const REMOTE_ERROR_STATUSES: ErrorWriteStatuses = ErrorWriteStatuses {
    serialize: UserClientApiStatus::ResponsesWebSocketRemoteErrorEventSerializationFailed,
    write_text: UserClientApiStatus::ResponsesWebSocketRemoteErrorWriteFailed,
    write_close: UserClientApiStatus::ResponsesWebSocketRemoteErrorCloseWriteFailed,
};

pub(super) fn write_text_frame(stream: &mut TcpStream, message: &str) -> UserClientResult<()> {
    write_websocket_text_frame(stream, message)
        .map_err(|error| write_failure(UserClientApiStatus::RealtimeDownstreamMessageWriteFailed, error))
}

pub(super) fn write_close_frame(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
) -> UserClientResult<()> {
    write_websocket_close_frame(stream, code, reason)
        .map_err(|error| write_failure(UserClientApiStatus::RealtimeDownstreamCloseWriteFailed, error))
}

pub(super) fn write_local_error(
    stream: &mut TcpStream,
    error: &UserClientError,
    connection_request_id: &str,
) -> UserClientResult<()> {
    let request_id = error.request_id().unwrap_or(connection_request_id);
    tracing::warn!(request_id, error = %error, "responses websocket local error");
    write_error_envelope(
        stream,
        error.biz_code(),
        error.http_code(),
        request_id,
        LOCAL_ERROR_STATUSES,
    )
}

pub(super) fn write_remote_identity_error(
    stream: &mut TcpStream,
    error: &RemoteErrorIdentity,
    request_id: &str,
) -> UserClientResult<()> {
    tracing::warn!(
        request_id,
        biz_code = error.biz_code(),
        message = error.message(),
        "responses websocket remote error"
    );
    write_error_envelope(
        stream,
        error.biz_code(),
        error.http_code(),
        request_id,
        REMOTE_ERROR_STATUSES,
    )
}

pub(super) fn write_upstream_error(
    stream: &mut TcpStream,
    annotated_json: &str,
    close_reason: &str,
) -> UserClientResult<()> {
    write_text_frame(stream, annotated_json)?;
    write_close_frame(stream, 1008, close_reason)
}

fn write_error_envelope(
    stream: &mut TcpStream,
    biz_code: i32,
    http_code: u16,
    request_id: &str,
    statuses: ErrorWriteStatuses,
) -> UserClientResult<()> {
    let public = crate::domain::provider_error::ProviderError::internal(biz_code, http_code);
    let message = public.message;
    let status = public.http_code;
    let body = serde_json::to_string(&json!({
        "type": "error",
        "status": status,
        "error": crate::application::provider_error::error_value(public, false, request_id),
        "request_id": request_id,
    }))
    .map_err(|error| {
        UserClientError::new(statuses.serialize, error.to_string()).with_source(error)
    })?;
    write_websocket_text_frame(stream, &body)
        .map_err(|error| write_failure(statuses.write_text, error))?;
    let close_code = if status == 429 || status >= 500 {
        1013
    } else {
        1008
    };
    write_websocket_close_frame(stream, close_code, message)
        .map_err(|error| write_failure(statuses.write_close, error))?;
    Ok(())
}

fn write_failure(status: UserClientApiStatus, error: TransportError) -> UserClientError {
    let disconnected = error.is_peer_disconnect();
    UserClientError::new(status, error.to_string())
        .with_response_write_failure(101, disconnected)
        .with_source(error)
}
