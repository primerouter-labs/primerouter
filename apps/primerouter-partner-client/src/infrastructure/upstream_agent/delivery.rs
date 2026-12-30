use super::*;
use primerouter_proto::relay_partner::{PartnerUpstreamDeliveryAck, PartnerUpstreamResume};
use primerouter_transport::grpc::resumable::{
    self, Connector, DeliveryState, FrameOps, LogicalRpc, PhysicalRpc,
};

pub(super) async fn open(
    config: &PartnerClientContext,
    session: &AgentSession,
    pipe_id: &str,
) -> AgentResult<LogicalRpc<PartnerUpstreamPipeFrame>> {
    let config = config.clone();
    let observed = Arc::new(Mutex::new(None));
    let connector: Connector<PartnerUpstreamPipeFrame> = Arc::new(move |seed| {
        let config = config.clone();
        let observed = observed.clone();
        Box::pin(async move {
            if seed
                .frame
                .as_ref()
                .is_some_and(|f| matches!(f, PipeFrame::Resume(_)))
            {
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
            let (outbound, receiver) = mpsc::channel(
                primerouter_transport::grpc::byte_stream::DEFAULT_GRPC_BYTE_STREAM_CHANNEL_CAPACITY,
            );
            outbound
                .send(seed)
                .await
                .map_err(|_| tonic::Status::unavailable("pipe opening stopped"))?;
            let mut request = Request::new(ReceiverStream::new(receiver));
            add_partner_auth(&mut request, &config)
                .map_err(|e| tonic::Status::unauthenticated(e.to_string()))?;
            let inbound = PartnerUpstreamPipeServiceClient::new(tracked.channel)
                .open_pipe(request)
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
    let ack_session = session.clone();
    let ack_id = pipe_id.to_string();
    let resume_session = session.clone();
    let resume_id = pipe_id.to_string();
    let cancel_session = session.clone();
    let cancel_id = pipe_id.to_string();
    let ops = FrameOps {
        stamp: |mut f: PartnerUpstreamPipeFrame, sequence, received| {
            f.sequence = sequence;
            f.received_sequence = received;
            f
        },
        sequence: |f: &PartnerUpstreamPipeFrame| f.sequence,
        received: |f: &PartnerUpstreamPipeFrame| f.received_sequence,
        delivery: |f: &PartnerUpstreamPipeFrame| match &f.frame {
            Some(PipeFrame::DeliveryAck(ack)) => Some(DeliveryState {
                recovery_window: Duration::from_millis(ack.recovery_window_millis),
                ready: ack.ready,
                attached: ack.attached,
            }),
            _ => None,
        },
        ack: Box::new(move |received, ready| {
            let mut f = pipe_frame(
                &ack_session,
                &ack_id,
                PipeFrame::DeliveryAck(PartnerUpstreamDeliveryAck {
                    ready,
                    ..Default::default()
                }),
            );
            f.received_sequence = received;
            f
        }),
        resume: Box::new(move |received| {
            let mut f = pipe_frame(
                &resume_session,
                &resume_id,
                PipeFrame::Resume(PartnerUpstreamResume::default()),
            );
            f.received_sequence = received;
            f
        }),
        terminal: |f: &PartnerUpstreamPipeFrame| {
            matches!(&f.frame, Some(PipeFrame::Close(_) | PipeFrame::Error(_)))
                || matches!(&f.frame, Some(PipeFrame::ConnectResult(result)) if !result.successful)
        },
        recoverable: |error| {
            primerouter_transport::grpc::metadata::RemoteGrpcBizError::from_status(error)
                .is_some_and(|error| {
                    error.error_code()
                        == Some(
                            crate::domain::upstream_agent::remote_error_codes::PARTNER_UPSTREAM_AGENT_DISCONNECTED,
                        )
                })
        },
        cancel: Box::new(move || {
            close_frame(&cancel_session, &cancel_id, "Partner original pipe stopped")
        }),
    };
    resumable::open(
        pipe_id.to_string(),
        pipe_frame(
            session,
            pipe_id,
            PipeFrame::Open(PartnerUpstreamPipeOpen {}),
        ),
        connector,
        ops,
        AGENT_RECONNECT_INITIAL_DELAY,
    )
    .await
    .map_err(PartnerClientError::from)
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
