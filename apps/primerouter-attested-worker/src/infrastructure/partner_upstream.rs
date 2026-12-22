use crate::application::config::AttestedWorkerConfig;
use crate::domain::error::AttestedWorkerRuntimeStatus;
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use crate::infrastructure::connection_metrics::ConnectionMetrics;
use primerouter_error_contract::{ApiStatus, RemoteErrorIdentity, is_canonical_error_code};
use primerouter_proto::relay_partner::partner_upstream_attested_worker_frame::Frame as WorkerFrame;
use primerouter_proto::relay_partner::partner_upstream_attested_worker_service_client::PartnerUpstreamAttestedWorkerServiceClient;
use primerouter_proto::relay_partner::{
    PartnerUpstreamAttestedWorkerConnect, PartnerUpstreamAttestedWorkerFrame, PartnerUpstreamClose,
    PartnerUpstreamData, PartnerUpstreamPing,
};
use primerouter_transport::grpc::byte_stream::{
    DEFAULT_GRPC_BYTE_STREAM_CHANNEL_CAPACITY, GrpcByteStream, GrpcByteStreamInboundFrame,
};
use primerouter_transport::grpc::metadata::insert_required_ascii_metadata;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::mpsc;
use tonic::Request;
use tonic::transport::Channel;

use super::coordinator_error::AttestedWorkerCoordinatorError;

mod delivery;

type PartnerUpstreamByteStream = GrpcByteStream<
    PartnerUpstreamAttestedWorkerFrame,
    fn(PartnerUpstreamAttestedWorkerFrame) -> GrpcByteStreamInboundFrame,
    fn(&str, Vec<u8>) -> PartnerUpstreamAttestedWorkerFrame,
    fn(&str, &str) -> PartnerUpstreamAttestedWorkerFrame,
>;

pub(crate) struct PartnerUpstreamStream {
    inner: PartnerUpstreamByteStream,
}

pub(crate) struct PartnerProxyTarget<'a> {
    pub(crate) proxy_id: Option<&'a str>,
    pub(crate) credential_registration_id: &'a str,
    pub(crate) runtime_config_revision: u64,
}

impl PartnerUpstreamStream {
    pub(crate) async fn open_measured(
        config: &AttestedWorkerConfig,
        _relay_channel: &Channel,
        route: &AttestedWorkerUpstreamRoute,
        target_host: &str,
        target_port: u16,
        proxy_target: Option<PartnerProxyTarget<'_>>,
        metrics: ConnectionMetrics,
    ) -> Result<Self, AttestedWorkerCoordinatorError> {
        let initial = connect_frame(route, target_host, target_port, proxy_target);
        let logical = delivery::open(config, initial).await?;
        metrics.bind_attachment(logical.attachment);
        let outbound = logical.outbound;
        let mut source = logical.inbound;
        let (inbound, inbound_receiver) = mpsc::channel::<
            Result<PartnerUpstreamAttestedWorkerFrame, tonic::Status>,
        >(DEFAULT_GRPC_BYTE_STREAM_CHANNEL_CAPACITY);
        let ping: Arc<OnceLock<(String, Vec<u8>, Instant)>> = Arc::new(OnceLock::new());
        let inbound_ping = ping.clone();
        let inbound_metrics = metrics.clone();
        let terminal = Arc::new(OnceLock::new());
        let frame_terminal = terminal.clone();
        let end_terminal = terminal.clone();
        let end_ping = ping.clone();
        let instance_id = route.selected_partner_instance_id.clone();
        tokio::spawn(async move {
            loop {
                let result = tokio::select! {
                    _ = inbound.closed() => return,
                    result = source.recv() => match result {
                        Some(result) => result,
                        None => break,
                    },
                };
                match &result {
                    Ok(frame) => {
                        if let Some(WorkerFrame::Pong(pong)) = &frame.frame
                            && let Some((pipe_id, nonce, sent_at)) = inbound_ping.get()
                            && frame.pipe_id == *pipe_id
                            && pong.nonce == *nonce
                        {
                            inbound_metrics.tunnel_pong(*sent_at);
                        }
                        if matches!(
                            &frame.frame,
                            Some(WorkerFrame::Close(_) | WorkerFrame::Error(_))
                        ) {
                            observe_pipe_terminal(
                                &frame_terminal,
                                &frame.pipe_id,
                                map_partner_upstream_inbound_frame(frame.clone()),
                            );
                        }
                    }
                    Err(status) => observe_pipe_terminal(
                        &frame_terminal,
                        &inbound_ping_pipe_id(&end_ping),
                        GrpcByteStreamInboundFrame::from_status(status),
                    ),
                }
                if inbound.send(result).await.is_err() {
                    return;
                }
            }
            tracing::debug!(partner_instance_id = %instance_id, "Original Partner pipe delivery finished");
            observe_pipe_terminal(
                &end_terminal,
                &inbound_ping_pipe_id(&end_ping),
                GrpcByteStreamInboundFrame::Close("Original Partner pipe ended".into()),
            );
        });

        let mut inbound_receiver = inbound_receiver;
        let connect_result_timeout = Duration::from_millis(
            crate::domain::worker_runtime_policy::current()
                .map_err(|error| AttestedWorkerCoordinatorError::InvalidMetadata {
                    name: "worker-runtime-policy",
                    reason: error.to_string(),
                })?
                .document
                .upstream
                .partner_connect_result_timeout_ms,
        );
        let connect_result = tokio::time::timeout(connect_result_timeout, inbound_receiver.recv())
            .await
            .map_err(|_| AttestedWorkerCoordinatorError::PartnerConnectResultTimedOut)?
            .ok_or(AttestedWorkerCoordinatorError::PartnerConnectResultStreamClosed)?
            .map_err(|source| AttestedWorkerCoordinatorError::Request {
                method: "PartnerUpstreamAttestedWorkerService/Open",
                source,
            })?;
        // Relay may terminate a pipe while Partner is still connecting. These
        // are real terminal protocol frames, not malformed connect results.
        if matches!(
            &connect_result.frame,
            Some(WorkerFrame::Close(_) | WorkerFrame::Error(_))
        ) {
            if let Some(WorkerFrame::Close(close)) = &connect_result.frame {
                tracing::warn!(pipe_id = %connect_result.pipe_id, reason = %close.reason,
                    error_code = %close.error_code, "Partner pipe closed before connect result");
            }
            return Err(match map_partner_upstream_inbound_frame(connect_result) {
                GrpcByteStreamInboundFrame::RouteUnavailable(identity) => {
                    AttestedWorkerCoordinatorError::PartnerRouteUnavailable { identity }
                }
                GrpcByteStreamInboundFrame::Close(_) => {
                    AttestedWorkerCoordinatorError::PartnerConnectResultStreamClosed
                }
                GrpcByteStreamInboundFrame::Data(_)
                | GrpcByteStreamInboundFrame::Error(_)
                | GrpcByteStreamInboundFrame::Ignore => {
                    unreachable!("terminal pipe frames decode to closure or remote failure")
                }
            });
        }
        let Some(WorkerFrame::ConnectResult(result)) = connect_result.frame else {
            return Err(AttestedWorkerCoordinatorError::PartnerConnectResultFrameInvalid);
        };
        if connect_result.pipe_id != result.pipe_id {
            return Err(AttestedWorkerCoordinatorError::PartnerConnectResultFrameInvalid);
        }
        if !result.successful {
            if result.error_code.is_empty() {
                return Err(AttestedWorkerCoordinatorError::PartnerConnectFailureIdentityMissing);
            }
            if !is_canonical_error_code(&result.error_code) {
                return Err(AttestedWorkerCoordinatorError::PartnerConnectFailureErrorCodeInvalid);
            }
            if result.message.is_empty() {
                return Err(AttestedWorkerCoordinatorError::PartnerConnectFailureMessageMissing);
            }
            if result.message.trim().is_empty() || result.message != result.message.trim() {
                return Err(AttestedWorkerCoordinatorError::PartnerConnectFailureMessageInvalid);
            }
            if result.biz_code <= 0 {
                return Err(AttestedWorkerCoordinatorError::PartnerConnectFailureBizCodeInvalid);
            }
            if !(100..=599).contains(&result.http_code) {
                return Err(AttestedWorkerCoordinatorError::PartnerConnectFailureHttpCodeInvalid);
            }
            let identity = RemoteErrorIdentity::from_wire(
                result.error_code,
                result.biz_code,
                result.http_code,
                None,
                result.message,
            )
            .map_err(|_| AttestedWorkerCoordinatorError::PartnerConnectFailureIdentityInvalid)?;
            return Err(AttestedWorkerCoordinatorError::PartnerRouteUnavailable { identity });
        }
        if result.pipe_id.is_empty() {
            return Err(AttestedWorkerCoordinatorError::PartnerConnectSuccessPipeIdMissing);
        }
        if result.pipe_id.trim() != result.pipe_id {
            return Err(AttestedWorkerCoordinatorError::PartnerConnectSuccessPipeIdInvalid);
        }
        if result.partner_connection_id.is_empty() || result.partner_generation == 0 {
            return Err(AttestedWorkerCoordinatorError::PartnerConnectResultFrameInvalid);
        }
        metrics.partner_session(&result.partner_connection_id, result.partner_generation);
        let nonce = rand::random::<[u8; 32]>().to_vec();
        let _ = ping.set((result.pipe_id.clone(), nonce.clone(), Instant::now()));
        outbound
            .send(PartnerUpstreamAttestedWorkerFrame {
                pipe_id: result.pipe_id.clone(),
                frame: Some(WorkerFrame::Ping(PartnerUpstreamPing { nonce })),
                ..Default::default()
            })
            .await
            .map_err(|_| AttestedWorkerCoordinatorError::PartnerConnectFrameSendFailed)?;

        Ok(Self {
            inner: GrpcByteStream::new(
                result.pipe_id,
                outbound,
                inbound_receiver,
                terminal,
                "worker shutdown",
                map_partner_upstream_inbound_frame,
                data_frame,
                close_frame,
            ),
        })
    }
}

impl AsyncRead for PartnerUpstreamStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for PartnerUpstreamStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(_cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(_cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(_cx)
    }
}

fn connect_frame(
    route: &AttestedWorkerUpstreamRoute,
    target_host: &str,
    target_port: u16,
    proxy_target: Option<PartnerProxyTarget<'_>>,
) -> PartnerUpstreamAttestedWorkerFrame {
    PartnerUpstreamAttestedWorkerFrame {
        pipe_id: uuid::Uuid::now_v7().to_string(),
        frame: Some(WorkerFrame::Connect(PartnerUpstreamAttestedWorkerConnect {
            owner_user_id: route.selected_partner_owner_user_id.clone(),
            partner_instance_id: route.selected_partner_instance_id.clone(),
            target_host: target_host.to_string(),
            target_port: u32::from(target_port),
            proxy_id: proxy_target
                .as_ref()
                .and_then(|proxy| proxy.proxy_id)
                .unwrap_or_default()
                .to_owned(),
            credential_registration_id: proxy_target
                .as_ref()
                .map(|proxy| proxy.credential_registration_id)
                .unwrap_or_default()
                .to_owned(),
            runtime_config_revision: proxy_target
                .as_ref()
                .map(|proxy| proxy.runtime_config_revision)
                .unwrap_or_default(),
            authenticated_worker_id: String::new(),
        })),
        ..Default::default()
    }
}

fn inbound_ping_pipe_id(ping: &OnceLock<(String, Vec<u8>, Instant)>) -> String {
    ping.get().map(|(id, _, _)| id.clone()).unwrap_or_default()
}

fn observe_pipe_terminal(
    terminal: &OnceLock<GrpcByteStreamInboundFrame>,
    pipe_id: &str,
    end: GrpcByteStreamInboundFrame,
) {
    if terminal.set(end).is_ok() {
        tracing::info!(pipe_id, terminal = ?terminal.get().unwrap(),
            "Partner upstream pipe terminated");
    }
}

fn map_partner_upstream_inbound_frame(
    frame: PartnerUpstreamAttestedWorkerFrame,
) -> GrpcByteStreamInboundFrame {
    match frame.frame {
        Some(WorkerFrame::Pong(_)) => GrpcByteStreamInboundFrame::Ignore,
        Some(WorkerFrame::Ping(_)) => protocol_error_frame(
            AttestedWorkerRuntimeStatus::PartnerUpstreamInboundFrameKindInvalid,
        ),
        Some(WorkerFrame::Data(data)) => GrpcByteStreamInboundFrame::Data(data.payload),
        Some(WorkerFrame::Close(close)) => {
            if close.error_code.is_empty() {
                return GrpcByteStreamInboundFrame::Close(close.reason);
            }
            if !is_canonical_error_code(&close.error_code) {
                return protocol_error_frame(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamCloseErrorCodeInvalid,
                );
            }
            if close.reason.is_empty() {
                return protocol_error_frame(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamCloseErrorMessageMissing,
                );
            }
            if close.reason.trim().is_empty() {
                return protocol_error_frame(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamCloseErrorMessageInvalid,
                );
            }
            if close.biz_code <= 0 {
                return protocol_error_frame(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamCloseBizCodeInvalid,
                );
            }
            if !(100..=599).contains(&close.http_code) {
                return protocol_error_frame(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamCloseHttpCodeInvalid,
                );
            }
            match RemoteErrorIdentity::from_wire(
                close.error_code,
                close.biz_code,
                close.http_code,
                None,
                close.reason,
            ) {
                Ok(identity) => GrpcByteStreamInboundFrame::RouteUnavailable(identity),
                Err(_) => protocol_error_frame(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamCloseErrorCodeInvalid,
                ),
            }
        }
        Some(WorkerFrame::Error(error)) => {
            if error.error_code.is_empty() {
                return protocol_error_frame(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamErrorCodeMissing,
                );
            }
            if !is_canonical_error_code(&error.error_code) {
                return protocol_error_frame(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamErrorCodeInvalid,
                );
            }
            if error.message.is_empty() {
                return protocol_error_frame(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamErrorMessageMissing,
                );
            }
            if error.message.trim().is_empty() || error.message != error.message.trim() {
                return protocol_error_frame(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamErrorMessageInvalid,
                );
            }
            if error.biz_code <= 0 {
                return protocol_error_frame(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamErrorBizCodeInvalid,
                );
            }
            if !(100..=599).contains(&error.http_code) {
                return protocol_error_frame(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamErrorHttpCodeInvalid,
                );
            }
            match RemoteErrorIdentity::from_wire(
                error.error_code,
                error.biz_code,
                error.http_code,
                None,
                error.message,
            ) {
                Ok(identity) => GrpcByteStreamInboundFrame::RouteUnavailable(identity),
                Err(_) => protocol_error_frame(
                    AttestedWorkerRuntimeStatus::PartnerUpstreamErrorCodeInvalid,
                ),
            }
        }
        Some(WorkerFrame::Connect(_))
        | Some(WorkerFrame::ConnectResult(_))
        | Some(WorkerFrame::Resume(_) | WorkerFrame::DeliveryAck(_))
        | None => protocol_error_frame(
            AttestedWorkerRuntimeStatus::PartnerUpstreamInboundFrameKindInvalid,
        ),
    }
}

fn protocol_error_frame(status: AttestedWorkerRuntimeStatus) -> GrpcByteStreamInboundFrame {
    GrpcByteStreamInboundFrame::RouteUnavailable(
        RemoteErrorIdentity::new(
            status.error_code().to_string(),
            status.biz_code(),
            status.http_code(),
            None,
            status.message().to_string(),
        )
        .expect("local Attested Worker error identities must be valid"),
    )
}

fn data_frame(pipe_id: &str, payload: Vec<u8>) -> PartnerUpstreamAttestedWorkerFrame {
    PartnerUpstreamAttestedWorkerFrame {
        pipe_id: pipe_id.to_string(),
        frame: Some(WorkerFrame::Data(PartnerUpstreamData {
            pipe_id: pipe_id.to_string(),
            payload,
        })),
        ..Default::default()
    }
}

fn close_frame(pipe_id: &str, reason: &str) -> PartnerUpstreamAttestedWorkerFrame {
    PartnerUpstreamAttestedWorkerFrame {
        pipe_id: pipe_id.to_string(),
        frame: Some(WorkerFrame::Close(PartnerUpstreamClose {
            pipe_id: pipe_id.to_string(),
            reason: reason.to_string(),
            error_code: String::new(),
            biz_code: 0,
            http_code: 0,
        })),
        ..Default::default()
    }
}

fn add_attested_worker_metadata<T>(
    config: &AttestedWorkerConfig,
    request: &mut Request<T>,
) -> Result<(), AttestedWorkerCoordinatorError> {
    let attested_worker_api_key = config
        .attested_worker_api_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(AttestedWorkerCoordinatorError::MissingAttestedWorkerApiKey)?;
    insert_required_ascii_metadata(
        request,
        "attested-worker-api-key",
        attested_worker_api_key,
        attested_worker_metadata_error,
    )?;
    Ok(())
}

fn attested_worker_metadata_error(
    name: &'static str,
    reason: String,
) -> AttestedWorkerCoordinatorError {
    AttestedWorkerCoordinatorError::InvalidMetadata { name, reason }
}
