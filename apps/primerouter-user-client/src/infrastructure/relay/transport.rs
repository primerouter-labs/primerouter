use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use primerouter_transport::grpc::metadata::RemoteGrpcBizError;
use primerouter_transport::http::relay_client;
use primerouter_transport::http::relay_client::RelayHttpClientError;
use serde::de::DeserializeOwned;
use tonic::codegen::http::{HeaderMap, HeaderValue, header::HeaderName};

pub(crate) fn get_json_from_relay(
    config: &ClientServiceConfig,
    url: &str,
) -> UserClientResult<Vec<u8>> {
    relay_client::get_json_with_key_header_and_headers(
        HeaderName::from_static("user-api-key"),
        &config.client_api_key,
        url,
        relay_profile_headers(config),
    )
    .map_err(relay_http_client_error)
}

pub(crate) fn post_json_to_relay(
    config: &ClientServiceConfig,
    url: &str,
    body: &[u8],
) -> UserClientResult<Vec<u8>> {
    relay_client::post_json_with_key_header_and_headers(
        HeaderName::from_static("user-api-key"),
        &config.client_api_key,
        url,
        body,
        relay_profile_headers(config),
    )
    .map_err(relay_http_client_error)
}

pub(crate) fn decode_api_response<T: DeserializeOwned>(
    body: &[u8],
    operation: &str,
) -> UserClientResult<T> {
    relay_client::decode_api_response(body, operation).map_err(relay_http_client_error)
}

pub(crate) fn relay_http_client_error(error: RelayHttpClientError) -> UserClientError {
    let status = match &error {
        RelayHttpClientError::ClientInitializationFailed(_) => {
            UserClientApiStatus::RelayHttpClientInitializationFailed
        }
        RelayHttpClientError::RequestTimedOut(_) => UserClientApiStatus::RelayHttpRequestTimedOut,
        RelayHttpClientError::RequestFailed(_) => UserClientApiStatus::RelayHttpRequestFailed,
        RelayHttpClientError::ResponseBodyReadTimedOut(_) => {
            UserClientApiStatus::RelayHttpResponseBodyReadTimedOut
        }
        RelayHttpClientError::ResponseBodyReadFailed(_) => {
            UserClientApiStatus::RelayHttpResponseBodyReadFailed
        }
        RelayHttpClientError::ResponseStreamReadFailed(_) => {
            UserClientApiStatus::RelayHttpResponseStreamReadFailed
        }
        RelayHttpClientError::ResponseContentDecodingFailed(_)
        | RelayHttpClientError::ResponseContentEncodingUnsupported => {
            UserClientApiStatus::RelayResponsePayloadInvalid
        }
        RelayHttpClientError::ResponseJsonInvalid(_) => {
            UserClientApiStatus::RelayResponseJsonInvalid
        }
        RelayHttpClientError::ResponsePayloadInvalid(_) => {
            UserClientApiStatus::RelayResponsePayloadInvalid
        }
        RelayHttpClientError::ResponseEnvelopeInvalid(_) => {
            UserClientApiStatus::RelayResponseEnvelopeInvalid
        }
        RelayHttpClientError::ResponseDataMissing { .. } => {
            UserClientApiStatus::RelayResponseDataMissing
        }
        RelayHttpClientError::ResponseDataSerializationFailed(_) => {
            UserClientApiStatus::RelayResponseDataSerializationFailed
        }
        RelayHttpClientError::UrlInvalid(_) => UserClientApiStatus::RelayUrlInvalid,
        RelayHttpClientError::UrlSchemeUnsupported => {
            UserClientApiStatus::RelayUrlSchemeUnsupported
        }
        RelayHttpClientError::UrlHostMissing => UserClientApiStatus::RelayUrlHostMissing,
        RelayHttpClientError::UrlPortMissing => UserClientApiStatus::RelayUrlPortMissing,
        RelayHttpClientError::ResponseHeaderMissing => {
            UserClientApiStatus::RelayResponseHeaderMissing
        }
        RelayHttpClientError::ResponseStatusMissing => {
            UserClientApiStatus::RelayResponseStatusMissing
        }
        RelayHttpClientError::ResponseStatusInvalid(_) => {
            UserClientApiStatus::RelayResponseStatusInvalid
        }
        RelayHttpClientError::ChunkSizeLineMissing => {
            UserClientApiStatus::RelayChunkSizeLineMissing
        }
        RelayHttpClientError::ChunkSizeInvalid(_) => UserClientApiStatus::RelayChunkSizeInvalid,
        RelayHttpClientError::ChunkBodyTruncated => UserClientApiStatus::RelayChunkBodyTruncated,
        RelayHttpClientError::RemoteApi(remote_error) => {
            return relay_http_error(remote_error).with_source(error);
        }
    };
    UserClientError::new(status, error.to_string()).with_source(error)
}

pub(crate) fn relay_grpc_status_error(status: &tonic::Status, context: &str) -> UserClientError {
    if let Some(error) = RemoteGrpcBizError::from_status(status) {
        let message = error
            .message()
            .map(str::to_owned)
            .unwrap_or_else(|| error.summary());
        return match error.identity() {
            Ok(identity) => UserClientError::from_relay_error(Some(identity), message),
            Err(identity_error) => UserClientError::new(
                if identity_error.is_missing() {
                    UserClientApiStatus::RelayRemoteErrorIdentityIncomplete
                } else {
                    UserClientApiStatus::RelayRemoteErrorIdentityInvalid
                },
                format!(
                    "{message}: {identity_error}; {}",
                    grpc_transport_evidence(status)
                ),
            ),
        }
        .with_source(status.clone());
    }
    UserClientError::new(
        UserClientApiStatus::RelayRemoteErrorIdentityMissing,
        if status.message().trim().is_empty() {
            format!("{context}: relay gRPC request failed without a structured error response; grpcCode={:?}", status.code())
        } else {
            format!("{context}: relay gRPC request failed: {}; grpcCode={:?}{}", status.message(), status.code(), grpc_io_evidence(status))
        },
    )
    .with_source(status.clone())
}

pub(crate) fn is_grpc_transport_status(status: &tonic::Status) -> bool {
    matches!(
        status.code(),
        tonic::Code::Unknown
            | tonic::Code::Unavailable
            | tonic::Code::Cancelled
            | tonic::Code::DeadlineExceeded
            | tonic::Code::Internal
    ) || grpc_io_error(status).is_some()
}

pub(crate) fn grpc_transport_evidence(status: &tonic::Status) -> String {
    format!(
        "grpcCode={:?}; grpcDescription={}",
        status.code(),
        status.message()
    ) + &grpc_io_evidence(status)
}

fn grpc_io_evidence(status: &tonic::Status) -> String {
    grpc_io_error(status)
        .map(|io| format!("; ioKind={:?}; osError={:?}", io.kind(), io.raw_os_error()))
        .unwrap_or_default()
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

fn relay_http_error(error: &primerouter_transport::error::RemoteHttpApiError) -> UserClientError {
    let message = format!(
        "{}; relayHttpStatus={:?}",
        error.safe_message(),
        error.http_status()
    );
    if error
        .http_status()
        .is_some_and(|status| !(200..=299).contains(&status))
        && error.biz_code().is_none()
        && error.error_code().is_none()
        && error.remote_error_identity().is_none()
        && error.message().is_none()
    {
        return UserClientError::new(UserClientApiStatus::RelayHttpRequestFailed, message);
    }
    match error.preferred_identity() {
        Ok(identity) => UserClientError::from_relay_error(identity, message),
        Err(identity_error) => UserClientError::new(
            if identity_error.is_missing() {
                UserClientApiStatus::RelayRemoteErrorIdentityIncomplete
            } else {
                UserClientApiStatus::RelayRemoteErrorIdentityInvalid
            },
            format!("{message}: {identity_error}"),
        ),
    }
}

fn relay_profile_headers(config: &ClientServiceConfig) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-primerouter-tee-profile",
        HeaderValue::from_str(config.attestation_verifier.tee_profile().as_wire_name())
            .expect("valid TEE profile header"),
    );
    headers
}
