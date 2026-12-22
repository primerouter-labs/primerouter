use crate::domain::error::{PartnerClientApiStatus, PartnerClientError};
use primerouter_error_contract::{ErrorContract, RemoteErrorIdentity};
use primerouter_transport::error::RemoteHttpApiError;
use primerouter_transport::grpc::metadata::RemoteGrpcBizError;
use primerouter_transport::http::relay_client::RelayHttpClientError;

impl From<RelayHttpClientError> for PartnerClientError {
    fn from(error: RelayHttpClientError) -> Self {
        let status = match &error {
            RelayHttpClientError::ClientInitializationFailed(_) => {
                PartnerClientApiStatus::RelayHttpClientInitializationFailed
            }
            RelayHttpClientError::RequestTimedOut(_) => {
                PartnerClientApiStatus::RelayHttpRequestTimedOut
            }
            RelayHttpClientError::RequestFailed(_) => {
                PartnerClientApiStatus::RelayHttpRequestFailed
            }
            RelayHttpClientError::ResponseBodyReadTimedOut(_) => {
                PartnerClientApiStatus::RelayHttpResponseBodyReadTimedOut
            }
            RelayHttpClientError::ResponseBodyReadFailed(_) => {
                PartnerClientApiStatus::RelayHttpResponseBodyReadFailed
            }
            RelayHttpClientError::ResponseStreamReadFailed(_) => {
                PartnerClientApiStatus::RelayHttpResponseStreamReadFailed
            }
            RelayHttpClientError::ResponseJsonInvalid(_) => {
                PartnerClientApiStatus::RelayResponseJsonInvalid
            }
            RelayHttpClientError::ResponsePayloadInvalid(_)
            | RelayHttpClientError::ResponseContentDecodingFailed(_)
            | RelayHttpClientError::ResponseContentEncodingUnsupported => {
                PartnerClientApiStatus::RelayResponsePayloadInvalid
            }
            RelayHttpClientError::ResponseEnvelopeInvalid(_) => {
                PartnerClientApiStatus::RelayResponseEnvelopeInvalid
            }
            RelayHttpClientError::ResponseDataMissing { .. } => {
                PartnerClientApiStatus::RelayResponseDataMissing
            }
            RelayHttpClientError::ResponseDataSerializationFailed(_) => {
                PartnerClientApiStatus::RelayResponseDataSerializationFailed
            }
            RelayHttpClientError::UrlInvalid(_) => PartnerClientApiStatus::RelayUrlInvalid,
            RelayHttpClientError::UrlSchemeUnsupported => {
                PartnerClientApiStatus::RelayUrlSchemeUnsupported
            }
            RelayHttpClientError::UrlHostMissing => PartnerClientApiStatus::RelayUrlHostMissing,
            RelayHttpClientError::UrlPortMissing => PartnerClientApiStatus::RelayUrlPortMissing,
            RelayHttpClientError::ResponseHeaderMissing => {
                PartnerClientApiStatus::RelayResponseHeaderMissing
            }
            RelayHttpClientError::ResponseStatusMissing => {
                PartnerClientApiStatus::RelayResponseStatusMissing
            }
            RelayHttpClientError::ResponseStatusInvalid(_) => {
                PartnerClientApiStatus::RelayResponseStatusInvalid
            }
            RelayHttpClientError::ChunkSizeLineMissing => {
                PartnerClientApiStatus::RelayChunkSizeLineMissing
            }
            RelayHttpClientError::ChunkSizeInvalid(_) => {
                PartnerClientApiStatus::RelayChunkSizeInvalid
            }
            RelayHttpClientError::ChunkBodyTruncated => {
                PartnerClientApiStatus::RelayChunkBodyTruncated
            }
            RelayHttpClientError::RemoteApi(remote_error) => {
                return from_remote_http_api_error(remote_error).with_source(error);
            }
        };
        Self::new(status, error.to_string()).with_source(error)
    }
}

impl From<tonic::transport::Error> for PartnerClientError {
    fn from(error: tonic::transport::Error) -> Self {
        Self::new(
            PartnerClientApiStatus::RelayGrpcTransportFailed,
            error.to_string(),
        )
        .with_source(error)
    }
}

impl From<tonic::Status> for PartnerClientError {
    fn from(error: tonic::Status) -> Self {
        if let Some(remote_error) = RemoteGrpcBizError::from_status(&error) {
            return from_remote_grpc_biz_error(remote_error).with_source(error);
        }
        if is_grpc_transport_status(&error) {
            return Self::new(
                PartnerClientApiStatus::RelayGrpcTransportFailed,
                format_grpc_transport_diagnostic(&error),
            )
            .with_source(error);
        }
        Self::new(
            PartnerClientApiStatus::RelayRemoteErrorIdentityMissing,
            format!("Relay gRPC request failed without a structured error identity: {error}"),
        )
        .with_source(error)
    }
}

fn is_grpc_transport_status(status: &tonic::Status) -> bool {
    matches!(
        status.code(),
        tonic::Code::Unknown
            | tonic::Code::Unavailable
            | tonic::Code::Cancelled
            | tonic::Code::DeadlineExceeded
            | tonic::Code::Internal
    ) || grpc_io_error(status).is_some()
}

fn format_grpc_transport_diagnostic(status: &tonic::Status) -> String {
    let io_detail = grpc_io_error(status)
        .map(|io| format!("; ioKind={:?}; osError={:?}", io.kind(), io.raw_os_error()))
        .unwrap_or_default();
    let message = status.message().trim();
    if message.is_empty() {
        format!(
            "Relay gRPC transport failed; grpcCode={:?}{io_detail}",
            status.code()
        )
    } else {
        format!(
            "Relay gRPC transport failed: {message}; grpcCode={:?}{io_detail}",
            status.code()
        )
    }
}

fn grpc_io_error(status: &tonic::Status) -> Option<&std::io::Error> {
    let mut cause = std::error::Error::source(status);
    while let Some(error) = cause {
        if let Some(io) = error.downcast_ref::<std::io::Error>() {
            return Some(io);
        }
        cause = error.source();
    }
    None
}

#[derive(Debug, ErrorContract)]
#[error_contract(status = PartnerClientApiStatus::RelayHttpRequestRejected)]
struct RelayHttpRejection {
    #[error_param(name = "httpStatus")]
    http_status: u16,
}

impl std::fmt::Display for RelayHttpRejection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Relay returned HTTP {}", self.http_status)
    }
}

impl std::error::Error for RelayHttpRejection {}

fn from_remote_http_api_error(error: &RemoteHttpApiError) -> PartnerClientError {
    let (identity_status, diagnostic) = match error.preferred_identity() {
        Ok(Some(identity)) => return remote_rejection(identity, error.to_string()),
        Ok(None) => (
            PartnerClientApiStatus::RelayRemoteErrorIdentityMissing,
            error.to_string(),
        ),
        Err(identity_error) => {
            let status = if identity_error.is_missing() {
                PartnerClientApiStatus::RelayRemoteErrorIdentityIncomplete
            } else {
                PartnerClientApiStatus::RelayRemoteErrorIdentityInvalid
            };
            (status, format!("{error}: {identity_error}"))
        }
    };
    if let Some(http_status) = error
        .http_status()
        .filter(|status| !(200..300).contains(status))
    {
        return PartnerClientError::new(
            PartnerClientApiStatus::RelayHttpRequestRejected,
            diagnostic,
        )
        .with_local_error(RelayHttpRejection { http_status });
    }
    PartnerClientError::new(identity_status, diagnostic)
}

fn from_remote_grpc_biz_error(error: RemoteGrpcBizError) -> PartnerClientError {
    let message = error
        .message()
        .map(str::to_owned)
        .unwrap_or_else(|| error.summary());
    match error.identity() {
        Ok(identity) => remote_rejection(identity, message),
        Err(identity_error) => PartnerClientError::new(
            if identity_error.is_missing() {
                PartnerClientApiStatus::RelayRemoteErrorIdentityIncomplete
            } else {
                PartnerClientApiStatus::RelayRemoteErrorIdentityInvalid
            },
            format!("{message}: {identity_error}"),
        ),
    }
}

fn remote_rejection(
    identity: RemoteErrorIdentity,
    diagnostic_message: String,
) -> PartnerClientError {
    PartnerClientError::new(
        PartnerClientApiStatus::RelayRemoteRequestRejected,
        diagnostic_message,
    )
    .with_remote_error(Some(identity))
}
