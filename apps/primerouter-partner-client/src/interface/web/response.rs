use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use primerouter_error_contract::{
    ApiStatus, ErrorContract, FailureRecord, OperationContext, RemoteErrorIdentity,
};
use serde::Serialize;

use super::error::PartnerWebError;
use crate::domain::error::PartnerClientApiStatus;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiResponse<T> {
    biz_code: i32,
    success: bool,
    message: String,
    data: Option<T>,
}

impl<T> ApiResponse<T> {
    pub fn ok(data: T) -> Self {
        Self {
            biz_code: 200,
            success: true,
            message: "success".to_string(),
            data: Some(data),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ApiFailureResponse {
    success: bool,
    failure: FailureRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    remote_error: Option<Box<RemoteErrorIdentity>>,
}

#[derive(Debug)]
pub struct ApiError {
    failure: FailureRecord,
    diagnostic_message: Option<String>,
    remote_error: Option<Box<RemoteErrorIdentity>>,
    source: Option<std::sync::Arc<dyn std::error::Error + Send + Sync>>,
}
impl ApiError {
    pub(crate) fn new(status: PartnerClientApiStatus, message: impl Into<String>) -> Self {
        Self {
            failure: FailureRecord::new(status.descriptor_value().identity())
                .context(OperationContext::new(status.error_code())),
            diagnostic_message: Some(message.into()),
            remote_error: None,
            source: None,
        }
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(PartnerClientApiStatus::RouteNotFound, message)
    }
    pub fn task_join_failed(error: tokio::task::JoinError) -> Self {
        Self::new(
            PartnerClientApiStatus::PartnerWebTaskJoinFailed,
            error.to_string(),
        )
        .with_source(error)
    }
    pub fn cookie_encoding_failed(error: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self::new(
            PartnerClientApiStatus::CookieEncodingFailed,
            error.to_string(),
        )
        .with_source(error)
    }
    fn with_source(mut self, source: impl std::error::Error + Send + Sync + 'static) -> Self {
        self.source = Some(std::sync::Arc::new(source));
        self
    }
}
impl From<PartnerWebError> for ApiError {
    fn from(error: PartnerWebError) -> Self {
        Self {
            failure: error.failure_record(),
            diagnostic_message: Some(error.diagnostic_message().to_string()),
            remote_error: error.remote_error().cloned().map(Box::new),
            source: Some(std::sync::Arc::new(error)),
        }
    }
}
impl ErrorContract for ApiError {
    fn identity(&self) -> RemoteErrorIdentity {
        self.failure.identity.clone()
    }
    fn parameters(&self) -> primerouter_error_contract::ErrorParameters {
        self.failure.params.clone()
    }
    fn failure_record(&self) -> FailureRecord {
        self.failure.clone()
    }
}
impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.failure.identity.message())
    }
}
impl std::error::Error for ApiError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn std::error::Error + 'static))
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if let Some(diagnostic) = self.diagnostic_message.as_deref() {
            tracing::warn!(
                error_code = self.failure.identity.error_code(),
                diagnostic = diagnostic,
                "Partner Web request failed"
            );
        }
        let http_code = if self.failure.identity.error_code()
            == PartnerClientApiStatus::RelayRemoteRequestRejected.error_code()
        {
            self.remote_error
                .as_deref()
                .map(RemoteErrorIdentity::http_code)
                .filter(|code| (400..=499).contains(code))
                .unwrap_or_else(|| self.failure.identity.http_code())
        } else {
            self.failure.identity.http_code()
        };
        (
            status_code(http_code),
            Json(ApiFailureResponse {
                success: false,
                failure: self.failure,
                remote_error: self.remote_error,
            }),
        )
            .into_response()
    }
}

pub type ApiResult<T> = Result<Json<ApiResponse<T>>, ApiError>;

pub fn ok<T>(data: T) -> Json<ApiResponse<T>>
where
    T: Serialize,
{
    Json(ApiResponse::ok(data))
}

fn status_code(http_code: u16) -> StatusCode {
    StatusCode::from_u16(http_code)
        .expect("local and validated remote error identities must contain a valid HTTP status")
}
