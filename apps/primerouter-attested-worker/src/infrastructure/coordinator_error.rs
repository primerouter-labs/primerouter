use std::fmt;

use crate::domain::error::{AttestedWorkerError, AttestedWorkerRuntimeStatus};
use primerouter_error_contract::RemoteErrorIdentity;
use primerouter_transport::grpc::metadata::RemoteGrpcBizError;

#[derive(Debug)]
pub(crate) enum AttestedWorkerCoordinatorError {
    BootstrapConfig {
        reason: String,
    },
    MissingAttestedWorkerApiKey,
    InvalidMetadata {
        name: &'static str,
        reason: String,
    },
    Connect {
        target: String,
        source: tonic::transport::Error,
    },
    Request {
        method: &'static str,
        source: tonic::Status,
    },
    PartnerRouteUnavailable {
        identity: RemoteErrorIdentity,
    },
    PartnerConnectFrameSendFailed,
    PartnerConnectResultTimedOut,
    PartnerConnectResultStreamClosed,
    PartnerConnectResultFrameInvalid,
    PartnerConnectFailureIdentityMissing,
    PartnerConnectFailureErrorCodeInvalid,
    PartnerConnectFailureMessageMissing,
    PartnerConnectFailureMessageInvalid,
    PartnerConnectFailureBizCodeInvalid,
    PartnerConnectFailureHttpCodeInvalid,
    PartnerConnectFailureIdentityInvalid,
    PartnerConnectSuccessPipeIdMissing,
    PartnerConnectSuccessPipeIdInvalid,
}

impl AttestedWorkerCoordinatorError {
    pub(crate) fn into_account_status_error(self) -> AttestedWorkerError {
        let Self::Request { method, ref source } = self else {
            unreachable!("only coordinator request failures carry a remote error identity")
        };
        let Some(remote) = RemoteGrpcBizError::from_status(source) else {
            return rpc_failure(
                "relay-account-status".to_string(),
                AttestedWorkerRuntimeStatus::PartnerCoordinatorRequestFailed,
                method,
                source,
                source.message(),
            );
        };
        match remote.identity() {
            Ok(identity) => AttestedWorkerError::partner_route_rejected_with_source(
                "relay-account-status",
                identity,
                self,
            ),
            Err(error) => rpc_failure(
                "relay-account-status".to_string(),
                AttestedWorkerRuntimeStatus::PartnerCoordinatorRemoteErrorIdentityInvalid,
                method,
                source,
                format!("{}; identity validation failed: {error}", source.message()),
            ),
        }
    }

    pub(crate) fn into_partner_upstream_error(
        self,
        provider: impl Into<String>,
    ) -> AttestedWorkerError {
        let provider = provider.into();
        match self {
            Self::BootstrapConfig { .. } => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::WorkerRuntimePolicyInitialUnavailable,
                "load Worker bootstrap configuration",
                self,
            ),
            Self::PartnerRouteUnavailable { identity } => {
                AttestedWorkerError::partner_route_rejected(provider, identity)
            }
            Self::PartnerConnectResultFrameInvalid => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::PartnerUpstreamConnectResultFrameInvalid,
                "read partner upstream connect result",
                self,
            ),
            Self::PartnerConnectFailureIdentityMissing => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFailureIdentityMissing,
                "read partner upstream connect result",
                self,
            ),
            Self::PartnerConnectFailureErrorCodeInvalid => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFailureErrorCodeInvalid,
                "read partner upstream connect result",
                self,
            ),
            Self::PartnerConnectFailureMessageMissing => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFailureMessageMissing,
                "read partner upstream connect result",
                self,
            ),
            Self::PartnerConnectFailureMessageInvalid => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFailureMessageInvalid,
                "read partner upstream connect result",
                self,
            ),
            Self::PartnerConnectFailureBizCodeInvalid => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFailureBizCodeInvalid,
                "read partner upstream connect result",
                self,
            ),
            Self::PartnerConnectFailureHttpCodeInvalid => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFailureHttpCodeInvalid,
                "read partner upstream connect result",
                self,
            ),
            Self::PartnerConnectFailureIdentityInvalid => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFailureIdentityInvalid,
                "read partner upstream connect result",
                self,
            ),
            Self::PartnerConnectSuccessPipeIdMissing => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::PartnerUpstreamConnectSuccessPipeIdMissing,
                "read partner upstream connect result",
                self,
            ),
            Self::PartnerConnectSuccessPipeIdInvalid => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::PartnerUpstreamConnectSuccessPipeIdInvalid,
                "read partner upstream connect result",
                self,
            ),
            Self::Connect { .. } => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::PartnerCoordinatorConnectFailed,
                "connect partner upstream coordinator",
                self,
            ),
            Self::MissingAttestedWorkerApiKey => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::ConfigWorkerApiKeyMissing,
                "authenticate partner upstream coordinator request",
                self,
            ),
            Self::InvalidMetadata { .. } => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::PartnerCoordinatorMetadataInvalid,
                "build partner upstream coordinator request",
                self,
            ),
            Self::Request { method, ref source } => {
                let Some(remote) = RemoteGrpcBizError::from_status(source) else {
                    // A transport status has no application identity to decode.
                    let status = if source.code() == tonic::Code::Unavailable {
                        AttestedWorkerRuntimeStatus::PartnerCoordinatorConnectFailed
                    } else {
                        AttestedWorkerRuntimeStatus::PartnerCoordinatorRequestFailed
                    };
                    return rpc_failure(provider, status, method, source, source.message());
                };
                match remote.identity() {
                    Ok(identity) => AttestedWorkerError::partner_route_rejected_with_source(
                        provider, identity, self,
                    ),
                    Err(error) => rpc_failure(
                        provider,
                        if error.is_missing() {
                            AttestedWorkerRuntimeStatus::PartnerCoordinatorRemoteErrorIdentityIncomplete
                        } else {
                            AttestedWorkerRuntimeStatus::PartnerCoordinatorRemoteErrorIdentityInvalid
                        },
                        method,
                        source,
                        format!("{}; identity validation failed: {error}", source.message()),
                    ),
                }
            }
            Self::PartnerConnectFrameSendFailed => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFrameSendFailed,
                "send partner upstream connect frame",
                self,
            ),
            Self::PartnerConnectResultTimedOut => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::PartnerUpstreamConnectResultTimedOut,
                "wait for partner upstream connect result",
                self,
            ),
            Self::PartnerConnectResultStreamClosed => AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::PartnerUpstreamConnectResultStreamClosed,
                "wait for partner upstream connect result",
                self,
            ),
        }
    }
}

fn rpc_failure(
    provider: String,
    status: AttestedWorkerRuntimeStatus,
    method: &'static str,
    source: &tonic::Status,
    detail: impl fmt::Display,
) -> AttestedWorkerError {
    use primerouter_error_contract::ApiStatus;
    let descriptor = status.descriptor();
    let identity = RemoteErrorIdentity::new(
        descriptor.error_code.to_string(),
        descriptor.biz_code,
        descriptor.http_code,
        Some((source.code() as i32).to_string()),
        format!(
            "Partner coordinator {method} gRPC {:?}: {detail}",
            source.code()
        ),
    )
    .expect("coordinator RPC failure has a registered identity");
    AttestedWorkerError::partner_route_rejected_with_source(
        provider,
        identity,
        AttestedWorkerCoordinatorError::Request {
            method,
            source: source.clone(),
        },
    )
}

impl fmt::Display for AttestedWorkerCoordinatorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BootstrapConfig { reason } => formatter.write_str(reason),
            Self::MissingAttestedWorkerApiKey => {
                write!(
                    formatter,
                    "worker API key is required for relay worker coordinator calls"
                )
            }
            Self::InvalidMetadata { name, reason } => {
                write!(
                    formatter,
                    "invalid worker coordinator metadata {name}: {reason}"
                )
            }
            Self::Connect { target, source } => {
                write!(
                    formatter,
                    "failed to connect relay worker coordinator target {target}: {source}"
                )
            }
            Self::Request { method, source } => {
                write!(
                    formatter,
                    "relay worker coordinator {method} failed: {source}"
                )
            }
            Self::PartnerRouteUnavailable { identity } => {
                write!(
                    formatter,
                    "partner route unavailable ({}): {}",
                    identity.error_code(),
                    identity.message()
                )
            }
            Self::PartnerConnectFrameSendFailed => {
                formatter.write_str("partner upstream connect frame could not be sent")
            }
            Self::PartnerConnectResultTimedOut => {
                formatter.write_str("partner upstream connect result timed out")
            }
            Self::PartnerConnectResultStreamClosed => {
                formatter.write_str("partner upstream stream closed before the connect result")
            }
            Self::PartnerConnectResultFrameInvalid => {
                formatter.write_str("partner upstream first response is not a connect-result frame")
            }
            Self::PartnerConnectFailureIdentityMissing => {
                formatter.write_str("partner upstream failed connect result has no error code")
            }
            Self::PartnerConnectFailureErrorCodeInvalid => formatter
                .write_str("partner upstream failed connect result has an invalid error code"),
            Self::PartnerConnectFailureMessageMissing => {
                formatter.write_str("partner upstream failed connect result has no safe message")
            }
            Self::PartnerConnectFailureMessageInvalid => formatter
                .write_str("partner upstream failed connect result has an invalid safe message"),
            Self::PartnerConnectFailureBizCodeInvalid => formatter
                .write_str("partner upstream failed connect result has an invalid business code"),
            Self::PartnerConnectFailureHttpCodeInvalid => formatter
                .write_str("partner upstream failed connect result has an invalid HTTP code"),
            Self::PartnerConnectFailureIdentityInvalid => formatter
                .write_str("partner upstream failed connect result has an invalid error identity"),
            Self::PartnerConnectSuccessPipeIdMissing => {
                formatter.write_str("partner upstream successful connect result has no pipe id")
            }
            Self::PartnerConnectSuccessPipeIdInvalid => formatter
                .write_str("partner upstream successful connect result has an invalid pipe id"),
        }
    }
}

impl std::error::Error for AttestedWorkerCoordinatorError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Connect { source, .. } => Some(source),
            Self::Request { source, .. } => Some(source),
            _ => None,
        }
    }
}
