use opentelemetry::global;
use primerouter_proto::attested_worker as pb;
use primerouter_proto::attested_worker::attested_worker_service_server::{
    AttestedWorkerService, AttestedWorkerServiceServer,
};
use std::collections::HashMap;
use std::pin::Pin;
use tokio::net::TcpListener;
use tokio_stream::Stream;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::metadata::MetadataMap;
use tonic::transport::Server;
use tonic::{Request, Response, Status};
use tracing::Instrument;
use tracing::Span;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use super::service::EnclaveAttestedWorkerService;
use crate::domain::error::{AttestedWorkerError, AttestedWorkerResult};
use crate::interface::grpc::error::attested_worker_error_to_status;

#[derive(Clone)]
pub struct AttestedWorkerInternalGrpcService {
    service: EnclaveAttestedWorkerService,
}

impl AttestedWorkerInternalGrpcService {
    pub fn new(service: EnclaveAttestedWorkerService) -> Self {
        Self { service }
    }
}

pub async fn serve_grpc_until(
    service: EnclaveAttestedWorkerService,
    listener: TcpListener,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> AttestedWorkerResult<()> {
    let server = Server::builder()
        .add_service(
            AttestedWorkerServiceServer::new(AttestedWorkerInternalGrpcService::new(service))
                .max_decoding_message_size(usize::MAX)
                .max_encoding_message_size(usize::MAX),
        )
        .serve_with_incoming_shutdown(TcpListenerStream::new(listener), shutdown);
    let result = tokio::select! {
        result = server => result,
        _ = async {
            loop {
                if crate::domain::lifecycle::snapshot().stopping {
                    // Let the authenticated control ACK leave before closing transports.
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        } => Ok(()),
    };
    result.map_err(|error| {
        AttestedWorkerError::runtime(
            crate::domain::error::AttestedWorkerRuntimeStatus::InternalGrpcServerOpenFailed,
            "serve worker internal gRPC",
            error,
        )
    })?;
    Ok(())
}

#[tonic::async_trait]
impl AttestedWorkerService for AttestedWorkerInternalGrpcService {
    async fn import_codex_refresh_token(
        &self,
        request: Request<pb::EncryptedCodexRefreshTokenImportRequest>,
    ) -> Result<Response<pb::EncryptedCodexRefreshTokenImportResponse>, Status> {
        let span = rpc_span("ImportCodexRefreshToken", request.metadata());
        async {
            let _lease = crate::domain::lifecycle::enter(
                crate::domain::lifecycle::WorkerDrainLeaseKind::Maintenance,
            )
            .ok_or_else(|| worker_draining_status("import Codex refresh token"))?;
            self.service
                .import_codex_refresh_token(request.into_inner())
                .await
                .map(Response::new)
                .map_err(attested_worker_error_to_status)
        }
        .instrument(span)
        .await
    }

    async fn import_o_auth_credential(
        &self,
        request: Request<pb::EncryptedOAuthCredentialImportRequest>,
    ) -> Result<Response<pb::EncryptedOAuthCredentialImportResponse>, Status> {
        let span = rpc_span("ImportOAuthCredential", request.metadata());
        async {
            let _lease = crate::domain::lifecycle::enter(
                crate::domain::lifecycle::WorkerDrainLeaseKind::Maintenance,
            )
            .ok_or_else(|| worker_draining_status("import OAuth credential"))?;
            self.service
                .import_oauth_credential(request.into_inner())
                .await
                .map(Response::new)
                .map_err(attested_worker_error_to_status)
        }
        .instrument(span)
        .await
    }

    async fn attest(
        &self,
        request: Request<pb::AttestationRequest>,
    ) -> Result<Response<pb::AttestationResponse>, Status> {
        let span = rpc_span("Attest", request.metadata());
        let service = self.service.clone();
        let inner = request.into_inner();
        let blocking_span = span.clone();
        tokio::task::spawn_blocking(move || blocking_span.in_scope(|| service.attest(inner)))
            .await
            .map_err(|error| {
                attested_worker_error_to_status(AttestedWorkerError::runtime(
                    crate::domain::error::AttestedWorkerRuntimeStatus::InternalGrpcServerOpenFailed,
                    "join SEV-SNP attestation task",
                    error,
                ))
            })?
            .map(Response::new)
            .map_err(attested_worker_error_to_status)
    }

    async fn attest_partner_e2ee_session(
        &self,
        request: Request<pb::PartnerE2eeSessionAttestationRequest>,
    ) -> Result<Response<pb::PartnerE2eeSessionAttestationResponse>, Status> {
        let span = rpc_span("AttestPartnerE2eeSession", request.metadata());
        let service = self.service.clone();
        let inner = request.into_inner();
        let blocking_span = span.clone();
        tokio::task::spawn_blocking(move || {
            blocking_span.in_scope(|| service.attest_partner_e2ee_session(inner))
        })
        .await
        .map_err(|error| {
            attested_worker_error_to_status(AttestedWorkerError::runtime(
                crate::domain::error::AttestedWorkerRuntimeStatus::InternalGrpcServerOpenFailed,
                "join SEV-SNP partner E2EE attestation task",
                error,
            ))
        })?
        .map(Response::new)
        .map_err(attested_worker_error_to_status)
    }

    type CompleteStreamStream =
        Pin<Box<dyn Stream<Item = Result<pb::EncryptedCompletionChunk, Status>> + Send + 'static>>;

    async fn complete_stream(
        &self,
        request: Request<tonic::Streaming<pb::EncryptedCompletionFrame>>,
    ) -> Result<Response<Self::CompleteStreamStream>, Status> {
        let span = rpc_span("CompleteStream", request.metadata());
        async {
            let lease = crate::domain::lifecycle::enter(
                crate::domain::lifecycle::WorkerDrainLeaseKind::Requests,
            )
            .ok_or_else(|| worker_draining_status("complete stream"))?;
            let stream = self
                .service
                .complete_stream(request.into_inner(), lease.clone())
                .await?;
            let stream =
                futures_util::stream::unfold((stream, lease), |(mut stream, lease)| async move {
                    use futures_util::StreamExt;
                    stream.next().await.map(|item| (item, (stream, lease)))
                });
            Ok(Response::new(Box::pin(stream) as Self::CompleteStreamStream))
        }
        .instrument(span)
        .await
    }

    type RealtimeStream =
        Pin<Box<dyn Stream<Item = Result<pb::EncryptedRealtimeFrame, Status>> + Send + 'static>>;

    async fn realtime(
        &self,
        request: Request<tonic::Streaming<pb::EncryptedRealtimeFrame>>,
    ) -> Result<Response<Self::RealtimeStream>, Status> {
        let span = rpc_span("Realtime", request.metadata());
        async {
            let lease = crate::domain::lifecycle::enter(
                crate::domain::lifecycle::WorkerDrainLeaseKind::Sessions,
            )
            .ok_or_else(|| worker_draining_status("realtime stream"))?;
            let stream = self.service.realtime(request.into_inner(), lease.clone());
            let stream =
                futures_util::stream::unfold((stream, lease), |(mut stream, lease)| async move {
                    use futures_util::StreamExt;
                    stream.next().await.map(|item| (item, (stream, lease)))
                });
            Ok(Response::new(Box::pin(stream) as Self::RealtimeStream))
        }
        .instrument(span)
        .await
    }

    async fn provision_partner_credential(
        &self,
        request: Request<pb::EncryptedPartnerCredentialRequest>,
    ) -> Result<Response<pb::EncryptedPartnerCredentialResponse>, Status> {
        let span = rpc_span("ProvisionPartnerCredential", request.metadata());
        async {
            let _lease = crate::domain::lifecycle::enter(
                crate::domain::lifecycle::WorkerDrainLeaseKind::Maintenance,
            )
            .ok_or_else(|| worker_draining_status("provision partner credential"))?;
            let response = match self
                .service
                .provision_partner_credential(request.into_inner())
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    crate::interface::grpc::error::attested_worker_error_to_provision_response(
                        error,
                    )
                }
            };
            Ok(Response::new(response))
        }
        .instrument(span)
        .await
    }

    async fn remove_partner_credential(
        &self,
        request: Request<pb::RemovePartnerCredentialRequest>,
    ) -> Result<Response<pb::RemovePartnerCredentialResponse>, Status> {
        let span = rpc_span("RemovePartnerCredential", request.metadata());
        self.service
            .remove_partner_credential(request.into_inner())
            .instrument(span)
            .await
            .map(Response::new)
            .map_err(attested_worker_error_to_status)
    }

    async fn activate_partner_credential(
        &self,
        request: Request<pb::ActivatePartnerCredentialRequest>,
    ) -> Result<Response<pb::ActivatePartnerCredentialResponse>, Status> {
        let span = rpc_span("ActivatePartnerCredential", request.metadata());
        let _entered = span.enter();
        self.service
            .activate_partner_credential(request.into_inner())
            .map(Response::new)
            .map_err(attested_worker_error_to_status)
    }
}

fn worker_draining_status(operation: &'static str) -> Status {
    attested_worker_error_to_status(AttestedWorkerError::runtime_message(
        crate::domain::error::AttestedWorkerRuntimeStatus::InternalGrpcServerOpenFailed,
        operation,
        "Worker is draining",
    ))
}

fn rpc_span(method: &'static str, metadata: &MetadataMap) -> Span {
    let span = tracing::info_span!(target: crate::application::observation::TARGET,
        "worker.rpc", rpc.system = "grpc", rpc.method = method,
        request.id = tracing::field::Empty, config_revision = tracing::field::Empty,
        config_sha256 = tracing::field::Empty,
        provider = tracing::field::Empty, model = tracing::field::Empty,
        channel = tracing::field::Empty, account_key = tracing::field::Empty,
        credential_registration_id = tracing::field::Empty, binding_id = tracing::field::Empty,
        runtime_config_revision = tracing::field::Empty, worker_generation = tracing::field::Empty,
        route_mode = tracing::field::Empty);
    let parent = global::get_text_map_propagator(|p| p.extract(&metadata_carrier(metadata)));
    if span.set_parent(parent).is_err() {
        tracing::warn!(name: "worker.observation", target: crate::application::observation::TARGET,
            observation = "runtime", stage = "trace_parent", result = "error");
    }
    span
}
fn metadata_carrier(metadata: &MetadataMap) -> HashMap<String, String> {
    // Propagate the W3C identity, never baggage or free-form tracestate into production telemetry.
    metadata
        .get("traceparent")
        .and_then(|v| v.to_str().ok())
        .filter(|v| v.len() <= 256 && v.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
        .map(|v| HashMap::from([("traceparent".to_owned(), v.to_owned())]))
        .unwrap_or_default()
}
