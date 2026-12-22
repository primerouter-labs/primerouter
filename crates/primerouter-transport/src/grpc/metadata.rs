//! Metadata helpers for gRPC adapters.

use primerouter_error_contract::{RemoteErrorIdentity, RemoteErrorIdentityError};
use rand::random;
use std::fmt::{Display, Formatter};
use tonic::Request;
use tonic::metadata::{Ascii, MetadataKey, MetadataMap, MetadataValue};
use uuid::Uuid;

const AWESOME_ERROR_CODE: &str = "awesome-error-code";
const AWESOME_BIZ_CODE: &str = "awesome-biz-code";
const AWESOME_HTTP_CODE: &str = "awesome-http-code";
const AWESOME_GRPC_CODE: &str = "awesome-grpc-code";
const AWESOME_ERROR_MESSAGE: &str = "awesome-error-message";

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum W3cTraceparentError {
    RequestIdInvalid,
    RequestIdNotUuidV7,
}

impl Display for W3cTraceparentError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::RequestIdInvalid => "request id is not a valid UUID",
            Self::RequestIdNotUuidV7 => "request id is not a UUIDv7",
        })
    }
}

impl std::error::Error for W3cTraceparentError {}

pub fn w3c_traceparent_from_uuid_v7(request_id: &str) -> Result<String, W3cTraceparentError> {
    let request_id =
        Uuid::parse_str(request_id).map_err(|_| W3cTraceparentError::RequestIdInvalid)?;
    if request_id.get_version_num() != 7 {
        return Err(W3cTraceparentError::RequestIdNotUuidV7);
    }
    let span_id = loop {
        let candidate = random::<u64>();
        if candidate != 0 {
            break candidate;
        }
    };
    Ok(format!("00-{}-{span_id:016x}-01", request_id.simple()))
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct RemoteGrpcBizError {
    error_code: Option<String>,
    biz_code: Option<String>,
    http_code: Option<String>,
    grpc_code: Option<String>,
    actual_grpc_code: tonic::Code,
    message: Option<String>,
}

impl RemoteGrpcBizError {
    pub fn from_status(status: &tonic::Status) -> Option<Self> {
        let metadata = status.metadata();
        let error_code = ascii_metadata(metadata, AWESOME_ERROR_CODE);
        let biz_code = ascii_metadata(metadata, AWESOME_BIZ_CODE);
        let http_code = ascii_metadata(metadata, AWESOME_HTTP_CODE);
        let grpc_code = ascii_metadata(metadata, AWESOME_GRPC_CODE);
        let message = ascii_metadata(metadata, AWESOME_ERROR_MESSAGE);
        if error_code.is_none()
            && biz_code.is_none()
            && http_code.is_none()
            && grpc_code.is_none()
            && message.is_none()
        {
            return None;
        }
        Some(Self {
            error_code,
            biz_code,
            http_code,
            grpc_code,
            actual_grpc_code: status.code(),
            message: message
                .or_else(|| (!status.message().is_empty()).then(|| status.message().to_string())),
        })
    }

    pub fn error_code(&self) -> Option<&str> {
        self.error_code.as_deref()
    }

    pub fn biz_code(&self) -> Option<i32> {
        self.biz_code.as_deref()?.parse().ok()
    }

    pub fn http_code(&self) -> Option<u16> {
        self.http_code.as_deref()?.parse().ok()
    }

    pub fn grpc_code(&self) -> tonic::Code {
        self.actual_grpc_code
    }

    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    pub fn identity(&self) -> Result<RemoteErrorIdentity, RemoteErrorIdentityError> {
        let grpc_code = self
            .grpc_code
            .clone()
            .ok_or_else(|| RemoteErrorIdentityError::missing("protocolCode"))?;
        let parsed_grpc_code = grpc_code_number(&grpc_code)
            .map(tonic::Code::from_i32)
            .ok_or_else(|| {
                RemoteErrorIdentityError::invalid("protocolCode", "is not a valid gRPC code")
            })?;
        if parsed_grpc_code != self.actual_grpc_code {
            return Err(RemoteErrorIdentityError::invalid(
                "protocolCode",
                "does not match the gRPC status code",
            ));
        }
        RemoteErrorIdentity::from_optional(
            self.error_code.clone(),
            self.biz_code
                .as_deref()
                .and_then(|value| value.parse().ok()),
            self.http_code
                .as_deref()
                .and_then(|value| value.parse().ok()),
            Some(grpc_code),
            self.message.clone(),
        )
    }

    pub fn summary(&self) -> String {
        let mut identity = Vec::new();
        if let Some(error_code) = self.error_code.as_deref() {
            identity.push(format!("errorCode={error_code}"));
        }
        if let Some(biz_code) = self.biz_code.as_deref() {
            identity.push(format!("bizCode={biz_code}"));
        }
        let prefix = if identity.is_empty() {
            "remote grpc error".to_string()
        } else {
            format!("remote grpc error ({})", identity.join(", "))
        };
        format!(
            "{prefix}: {}",
            self.message
                .as_deref()
                .unwrap_or_else(|| grpc_code_name(self.actual_grpc_code))
        )
    }
}

impl Display for RemoteGrpcBizError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.summary())
    }
}

impl std::error::Error for RemoteGrpcBizError {}

pub fn optional_ascii_value(value: &str) -> Option<MetadataValue<Ascii>> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    MetadataValue::try_from(value).ok()
}

pub fn required_ascii_value<E>(
    name: &'static str,
    value: &str,
    error: impl FnOnce(&'static str, String) -> E,
) -> Result<MetadataValue<Ascii>, E> {
    MetadataValue::try_from(value).map_err(|source| error(name, source.to_string()))
}

pub fn insert_optional_ascii_metadata<T>(
    request: &mut Request<T>,
    name: &'static str,
    value: &str,
) {
    if let Some(value) = optional_ascii_value(value) {
        request
            .metadata_mut()
            .insert(MetadataKey::from_static(name), value);
    }
}

pub fn insert_required_ascii_metadata<T, E>(
    request: &mut Request<T>,
    name: &'static str,
    value: &str,
    error: impl FnOnce(&'static str, String) -> E,
) -> Result<(), E> {
    let value = required_ascii_value(name, value, error)?;
    request
        .metadata_mut()
        .insert(MetadataKey::from_static(name), value);
    Ok(())
}

fn ascii_metadata(metadata: &MetadataMap, key: &'static str) -> Option<String> {
    metadata
        .get(key)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

fn grpc_code_number(value: &str) -> Option<i32> {
    Some(match value {
        "OK" => tonic::Code::Ok as i32,
        "CANCELLED" => tonic::Code::Cancelled as i32,
        "UNKNOWN" => tonic::Code::Unknown as i32,
        "INVALID_ARGUMENT" => tonic::Code::InvalidArgument as i32,
        "DEADLINE_EXCEEDED" => tonic::Code::DeadlineExceeded as i32,
        "NOT_FOUND" => tonic::Code::NotFound as i32,
        "ALREADY_EXISTS" => tonic::Code::AlreadyExists as i32,
        "PERMISSION_DENIED" => tonic::Code::PermissionDenied as i32,
        "RESOURCE_EXHAUSTED" => tonic::Code::ResourceExhausted as i32,
        "FAILED_PRECONDITION" => tonic::Code::FailedPrecondition as i32,
        "ABORTED" => tonic::Code::Aborted as i32,
        "OUT_OF_RANGE" => tonic::Code::OutOfRange as i32,
        "UNIMPLEMENTED" => tonic::Code::Unimplemented as i32,
        "INTERNAL" => tonic::Code::Internal as i32,
        "UNAVAILABLE" => tonic::Code::Unavailable as i32,
        "DATA_LOSS" => tonic::Code::DataLoss as i32,
        "UNAUTHENTICATED" => tonic::Code::Unauthenticated as i32,
        _ => return None,
    })
}

fn grpc_code_name(code: tonic::Code) -> &'static str {
    match code {
        tonic::Code::Ok => "OK",
        tonic::Code::Cancelled => "CANCELLED",
        tonic::Code::Unknown => "UNKNOWN",
        tonic::Code::InvalidArgument => "INVALID_ARGUMENT",
        tonic::Code::DeadlineExceeded => "DEADLINE_EXCEEDED",
        tonic::Code::NotFound => "NOT_FOUND",
        tonic::Code::AlreadyExists => "ALREADY_EXISTS",
        tonic::Code::PermissionDenied => "PERMISSION_DENIED",
        tonic::Code::ResourceExhausted => "RESOURCE_EXHAUSTED",
        tonic::Code::FailedPrecondition => "FAILED_PRECONDITION",
        tonic::Code::Aborted => "ABORTED",
        tonic::Code::OutOfRange => "OUT_OF_RANGE",
        tonic::Code::Unimplemented => "UNIMPLEMENTED",
        tonic::Code::Internal => "INTERNAL",
        tonic::Code::Unavailable => "UNAVAILABLE",
        tonic::Code::DataLoss => "DATA_LOSS",
        tonic::Code::Unauthenticated => "UNAUTHENTICATED",
    }
}
