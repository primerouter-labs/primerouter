use primerouter_error_contract::{ApiStatus, ErrorContract, FailureRecord, RemoteErrorIdentity};
use primerouter_transport::http::response::{
    write_http_response, write_http_response_with_headers,
    write_http_response_with_headers_without_cors, write_http_response_without_cors,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::net::TcpStream;

use crate::application::provider_error::error_value;
use crate::domain::error::{UserClientApiStatus, UserClientResult};
use crate::domain::provider_error::ProviderError;

fn response_write_error(
    source: primerouter_transport::error::TransportError,
    status: u16,
) -> crate::domain::error::UserClientError {
    let disconnected = source.is_peer_disconnect();
    let mut io = std::error::Error::source(&source);
    let mut io_evidence = String::new();
    while let Some(cause) = io {
        if let Some(error) = cause.downcast_ref::<std::io::Error>() {
            io_evidence = format!(
                "; ioKind={:?}; osError={:?}",
                error.kind(),
                error.raw_os_error()
            );
            break;
        }
        io = cause.source();
    }
    crate::domain::error::UserClientError::new(
        UserClientApiStatus::ErrorResponseWriteFailed,
        format!(
            "HTTP response delivery failed; transportCode={}{}",
            source.code().as_str(),
            io_evidence
        ),
    )
    .with_response_write_failure(status, disconnected)
    .with_source(source)
}

pub(super) fn write_provider_error(
    stream: &mut TcpStream,
    error: ProviderError,
    request_id: &str,
    anthropic: bool,
) -> UserClientResult<()> {
    let mut value = serde_json::json!({"error": error_value(error, anthropic, request_id), "request_id": request_id});
    if anthropic {
        value["type"] = serde_json::json!("error");
    }
    let body = value.to_string();
    write_http_response_with_headers(
        stream,
        error.http_code,
        "application/json",
        &[("x-request-id", request_id)],
        body.as_bytes(),
    )
    .map_err(|source| response_write_error(source, error.http_code))
}

#[derive(Debug, Serialize)]
pub(super) struct OpenAiErrorResponse<'a> {
    pub(super) error: OpenAiErrorBody<'a>,
}

#[derive(Debug, Serialize)]
pub(super) struct OpenAiErrorBody<'a> {
    #[serde(rename = "type")]
    pub(super) error_type: &'a str,
    pub(super) message: &'a str,
    pub(super) code: &'a str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ApiResponse<T> {
    biz_code: i32,
    success: bool,
    message: String,
    data: Option<T>,
}

pub(super) fn write_json<T: Serialize>(
    stream: &mut TcpStream,
    status: u16,
    value: &T,
) -> UserClientResult<()> {
    let body = serde_json::to_vec(value).map_err(|error| {
        crate::domain::error::UserClientError::new(
            UserClientApiStatus::HttpResponseSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    write_http_response(stream, status, "application/json", &body)
        .map_err(|error| response_write_error(error, status))
}

fn write_json_without_cors<T: Serialize>(
    stream: &mut TcpStream,
    status: u16,
    value: &T,
) -> UserClientResult<()> {
    let body = serde_json::to_vec(value).map_err(|error| {
        crate::domain::error::UserClientError::new(
            UserClientApiStatus::HttpResponseSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    write_http_response_without_cors(stream, status, "application/json", &body)
        .map_err(|error| response_write_error(error, status))
}

pub(super) fn write_api_ok<T: Serialize>(stream: &mut TcpStream, value: T) -> UserClientResult<()> {
    write_json_without_cors(
        stream,
        200,
        &ApiResponse {
            biz_code: 200,
            success: true,
            message: "success".to_string(),
            data: Some(value),
        },
    )
}

pub(super) fn write_conditional_json<T: Serialize>(
    stream: &mut TcpStream,
    if_none_match: Option<&str>,
    value: &T,
) -> UserClientResult<()> {
    let body = serde_json::to_vec(value).map_err(|error| {
        crate::domain::error::UserClientError::new(
            UserClientApiStatus::HttpResponseSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    // Hash the final Key-scoped projection, so revocation changes the validator too.
    let etag = format!("\"{:x}\"", Sha256::digest(&body));
    let unchanged = if_none_match.is_some_and(|value| {
        value.split(',').any(|part| {
            let tag = part.trim().strip_prefix("W/").unwrap_or(part.trim());
            tag == etag || tag == "*"
        })
    });
    let status = if unchanged { 304 } else { 200 };
    write_http_response_with_headers(
        stream,
        status,
        "application/json",
        &[("ETag", &etag), ("Cache-Control", "private, no-cache")],
        if unchanged { &[] } else { &body },
    )
    .map_err(|error| response_write_error(error, status))
}

pub(super) fn write_api_ok_with_headers<T: Serialize>(
    stream: &mut TcpStream,
    value: T,
    headers: &[(&str, &str)],
) -> UserClientResult<()> {
    let body = serde_json::to_vec(&ApiResponse {
        biz_code: 200,
        success: true,
        message: "success".to_string(),
        data: Some(value),
    })
    .map_err(|error| {
        crate::domain::error::UserClientError::new(
            UserClientApiStatus::HttpResponseSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    write_http_response_with_headers_without_cors(stream, 200, "application/json", headers, &body)
        .map_err(|error| response_write_error(error, 200))
}

pub(super) fn write_openai_error(
    stream: &mut TcpStream,
    status: u16,
    error_type: &str,
    code: &str,
    message: &str,
) -> UserClientResult<()> {
    write_json(
        stream,
        status,
        &OpenAiErrorResponse {
            error: OpenAiErrorBody {
                error_type,
                message,
                code,
            },
        },
    )
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ApiFailureResponse<'a> {
    success: bool,
    failure: &'a FailureRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    remote_error: Option<&'a RemoteErrorIdentity>,
}

pub(super) fn write_api_status_error(
    stream: &mut TcpStream,
    error: &impl ErrorContract,
    remote_error: Option<&RemoteErrorIdentity>,
) -> UserClientResult<()> {
    let failure = error.failure_record();
    let http_code = if failure.identity.error_code()
        == UserClientApiStatus::RelayRemoteRequestRejected.error_code()
    {
        remote_error
            .map(RemoteErrorIdentity::http_code)
            .filter(|code| (400..=499).contains(code))
            .unwrap_or_else(|| failure.identity.http_code())
    } else {
        failure.identity.http_code()
    };
    write_json_without_cors(
        stream,
        http_code,
        &ApiFailureResponse {
            success: false,
            failure: &failure,
            remote_error,
        },
    )
}
