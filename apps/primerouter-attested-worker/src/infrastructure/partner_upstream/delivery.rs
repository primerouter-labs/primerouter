use super::*;
use primerouter_proto::relay_partner::{PartnerUpstreamDeliveryAck, PartnerUpstreamResume};
use primerouter_transport::grpc::resumable::{
    self, Connector, DeliveryState, FrameOps, LogicalRpc, PhysicalRpc,
};
use tokio_stream::wrappers::ReceiverStream;

pub(super) async fn open(
    config: &AttestedWorkerConfig,
    initial: PartnerUpstreamAttestedWorkerFrame,
) -> Result<LogicalRpc<PartnerUpstreamAttestedWorkerFrame>, AttestedWorkerCoordinatorError> {
    let pipe_id = initial.pipe_id.clone();
    let connector_config = config.clone();
    let observed = Arc::new(std::sync::Mutex::new(None));
    let connector: Connector<PartnerUpstreamAttestedWorkerFrame> = Arc::new(move |seed| {
        let config = connector_config.clone();
        let observed = observed.clone();
        Box::pin(async move {
            if matches!(&seed.frame, Some(WorkerFrame::Resume(_))) {
                let previous = *observed.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(generation) = previous {
                    primerouter_transport::grpc::channel::retire_pipe(
                        &config.relay_grpc_target,
                        generation,
                    );
                }
            }
            let tracked = primerouter_transport::grpc::channel::connect_pipe(
                config.relay_grpc_target.clone(),
            )
            .await
            .map_err(|e| tonic::Status::unavailable(e.to_string()))?;
            *observed.lock().unwrap_or_else(|e| e.into_inner()) = Some(tracked.generation);
            let (outbound, receiver) = mpsc::channel(DEFAULT_GRPC_BYTE_STREAM_CHANNEL_CAPACITY);
            outbound
                .send(seed)
                .await
                .map_err(|_| tonic::Status::unavailable("original pipe opening stopped"))?;
            let mut request = Request::new(ReceiverStream::new(receiver));
            add_attested_worker_metadata(&config, &mut request)
                .map_err(|e| tonic::Status::unauthenticated(e.to_string()))?;
            let inbound = PartnerUpstreamAttestedWorkerServiceClient::new(tracked.channel)
                .open(request)
                .await
                .inspect_err(|status| {
                    if is_pipe_transport_error(status) {
                        primerouter_transport::grpc::channel::retire_pipe(
                            &config.relay_grpc_target,
                            tracked.generation,
                        );
                    }
                })?
                .into_inner();
            Ok(PhysicalRpc { outbound, inbound })
        })
    });
    let ack_id = pipe_id.clone();
    let resume_id = pipe_id.clone();
    let cancel_id = pipe_id.clone();
    let ops = FrameOps {
        stamp: |mut f: PartnerUpstreamAttestedWorkerFrame, sequence, received| {
            f.sequence = sequence;
            f.received_sequence = received;
            f
        },
        sequence: |f: &PartnerUpstreamAttestedWorkerFrame| f.sequence,
        received: |f: &PartnerUpstreamAttestedWorkerFrame| f.received_sequence,
        delivery: |f: &PartnerUpstreamAttestedWorkerFrame| match &f.frame {
            Some(WorkerFrame::DeliveryAck(ack)) => Some(DeliveryState {
                recovery_window: Duration::from_millis(ack.recovery_window_millis),
                ready: ack.ready,
                attached: ack.attached,
            }),
            _ => None,
        },
        ack: Box::new(
            move |received_sequence, ready| PartnerUpstreamAttestedWorkerFrame {
                pipe_id: ack_id.clone(),
                received_sequence,
                frame: Some(WorkerFrame::DeliveryAck(PartnerUpstreamDeliveryAck {
                    ready,
                    ..Default::default()
                })),
                ..Default::default()
            },
        ),
        resume: Box::new(
            move |received_sequence| PartnerUpstreamAttestedWorkerFrame {
                pipe_id: resume_id.clone(),
                received_sequence,
                frame: Some(WorkerFrame::Resume(PartnerUpstreamResume::default())),
                ..Default::default()
            },
        ),
        terminal: |f: &PartnerUpstreamAttestedWorkerFrame| {
            matches!(
                &f.frame,
                Some(WorkerFrame::Close(_) | WorkerFrame::Error(_))
            ) || matches!(&f.frame, Some(WorkerFrame::ConnectResult(result)) if !result.successful)
        },
        recoverable: |error| {
            primerouter_transport::grpc::metadata::RemoteGrpcBizError::from_status(error)
                .is_some_and(|error| {
                    error.error_code() == Some(primerouter_core::relay::PARTNER_UPSTREAM_AGENT_DISCONNECTED)
                })
        },
        cancel: Box::new(move || close_frame(&cancel_id, "Worker original pipe stopped")),
    };
    let delay = crate::domain::worker_runtime_policy::current()
        .map_err(|e| AttestedWorkerCoordinatorError::InvalidMetadata {
            name: "worker-runtime-policy",
            reason: e.to_string(),
        })?
        .document
        .control
        .reconnect_delay_ms;
    resumable::open(
        pipe_id,
        initial,
        connector,
        ops,
        Duration::from_millis(delay),
    )
    .await
    .map_err(|source| AttestedWorkerCoordinatorError::Request {
        method: "PartnerUpstreamAttestedWorkerService/Open",
        source,
    })
}

fn is_pipe_transport_error(status: &tonic::Status) -> bool {
    primerouter_transport::grpc::metadata::RemoteGrpcBizError::from_status(status).is_none()
        && (matches!(
            status.code(),
            tonic::Code::Unknown
                | tonic::Code::Unavailable
                | tonic::Code::Cancelled
                | tonic::Code::DeadlineExceeded
                | tonic::Code::Internal
        ) || has_io_error(status))
}

fn has_io_error(status: &tonic::Status) -> bool {
    let mut cause = std::error::Error::source(status);
    while let Some(error) = cause {
        if error.is::<std::io::Error>() {
            return true;
        }
        cause = error.source();
    }
    false
}
