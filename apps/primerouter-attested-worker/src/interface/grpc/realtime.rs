use std::sync::Arc;

use primerouter_proto::attested_worker as pb;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::Status;
use tracing::Instrument;

use crate::application::realtime::execute_realtime_session;
use crate::domain::enclave_attested_worker::EnclaveAttestedWorker;
use crate::domain::error::{AttestedWorkerError, AttestedWorkerResult};
use crate::domain::error_classifier::{
    ErrorClassifier, QuotaWindowSnapshot, UpstreamFailureDecision,
};
use crate::domain::relay_protocol::ModerationExecutionMode;
use crate::domain::upstream_route::AttestedWorkerUpstreamRouteMode;
use crate::interface::grpc::conversions::{noise_payload_from_grpc, noise_payload_to_grpc};
use crate::interface::grpc::error::attested_worker_error_to_status;
use crate::interface::grpc::route::attested_worker_upstream_route_from_grpc;
use crate::ports::credential::SharedPartnerCredentialRepository;
use crate::ports::realtime::{
    EncryptedRealtimeFrame, RealtimeFrameKind, RealtimeFuture, RealtimeInbound, RealtimeOutbound,
    SharedRealtimeSessionExecutor,
};

type GrpcRealtimeStream = ReceiverStream<Result<pb::EncryptedRealtimeFrame, Status>>;

struct GrpcRealtimeInbound {
    stream: tonic::Streaming<pb::EncryptedRealtimeFrame>,
}

impl RealtimeInbound for GrpcRealtimeInbound {
    fn receive(&mut self) -> RealtimeFuture<'_, Option<EncryptedRealtimeFrame>> {
        Box::pin(crate::application::observation::observe(
            "realtime.grpc_receive",
            async move {
                self.stream
                .message()
                .await
                .map_err(|error| {
                    AttestedWorkerError::runtime(
                        crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeGrpcFrameReadFailed,
                        "receive realtime gRPC frame",
                        error,
                    )
                })?
                .map(frame_from_grpc)
                .transpose()
            },
        ))
    }
}

struct GrpcRealtimeOutbound {
    sender: mpsc::Sender<Result<pb::EncryptedRealtimeFrame, Status>>,
}

impl RealtimeOutbound for GrpcRealtimeOutbound {
    fn send(&self, frame: EncryptedRealtimeFrame) -> RealtimeFuture<'_, ()> {
        Box::pin(crate::application::observation::observe(
            "downstream.realtime_queue",
            async move {
                let frame = frame_to_grpc(frame)?;
                self.sender.send(Ok(frame)).await.map_err(|error| {
                    AttestedWorkerError::runtime(
                    crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeGrpcFrameWriteFailed,
                    "send realtime gRPC frame",
                    error,
                )
                })
            },
        ))
    }
}

pub(crate) fn realtime_stream(
    executor: SharedRealtimeSessionExecutor,
    enclave_attested_worker: EnclaveAttestedWorker,
    partner_credentials: SharedPartnerCredentialRepository,
    inbound: tonic::Streaming<pb::EncryptedRealtimeFrame>,
    lease: crate::domain::lifecycle::Lease,
) -> GrpcRealtimeStream {
    let (sender, receiver) = mpsc::channel(64);
    let outbound = Arc::new(GrpcRealtimeOutbound {
        sender: sender.clone(),
    });
    tokio::spawn(
        async move {
            if let Err(error) = execute_realtime_session(
                executor,
                enclave_attested_worker,
                partner_credentials,
                Box::new(GrpcRealtimeInbound { stream: inbound }),
                outbound,
                lease,
            )
            .await
            {
                let _ = sender
                    .send(Err(attested_worker_error_to_status(error)))
                    .await;
            }
        }
        .in_current_span(),
    );
    ReceiverStream::new(receiver)
}

fn frame_from_grpc(
    frame: pb::EncryptedRealtimeFrame,
) -> AttestedWorkerResult<EncryptedRealtimeFrame> {
    let mut result = EncryptedRealtimeFrame {
        session_id: frame.session_id,
        request_id: frame.request_id,
        turn_request_id: String::new(),
        sequence: frame.sequence,
        kind: RealtimeFrameKind::Unspecified,
        llm_provider_code: String::new(),
        model: String::new(),
        reasoning_effort: String::new(),
        reasoning_policy_json: String::new(),
        inbound_operation: String::new(),
        selected_partner_llm_account_key: String::new(),
        selected_llm_provider_channel_code: String::new(),
        selected_reasoning_source_key: String::new(),
        upstream_route: None,
        noise_handshake_b64: String::new(),
        payload: None,
        close_reason: String::new(),
        usage_receipt_json: String::new(),
        codex_turn_state: String::new(),
        resume_session: false,
        resume_after_sequence: 0,
        received_sequence: 0,
        terminal_received: false,
        resume_checkpoint_committed: false,
        session_epoch: 0,
        downstream_event_id: String::new(),
        selected_runtime_config_revision: 0,
        selected_credential_registration_id: String::new(),
        selected_credential_binding_id: String::new(),
        selected_attested_worker_generation: 0,
        selected_moderation_execution_mode: ModerationExecutionMode::Disabled,
        selected_moderation_policy_version: 0,
        selected_moderation_decision_id: String::new(),
        selected_moderation_threshold_scheme_id: String::new(),
        request_fingerprint_context_json: String::new(),
        failure: None,
        quota_windows: Vec::new(),
    };
    match frame.frame {
        Some(pb::encrypted_realtime_frame::Frame::SessionStart(start)) => {
            let route_mode =
                pb::AttestedWorkerUpstreamRouteMode::try_from(start.upstream_route_mode)
                    .unwrap_or(pb::AttestedWorkerUpstreamRouteMode::Unspecified);
            result.upstream_route =
                if route_mode == pb::AttestedWorkerUpstreamRouteMode::Unspecified {
                    None
                } else {
                    Some(attested_worker_upstream_route_from_grpc(
                        start.upstream_route_mode,
                        start.selected_partner_owner_user_id,
                        start.selected_partner_instance_id,
                    )?)
                };
            result.kind = RealtimeFrameKind::SessionStart;
            result.llm_provider_code = start.llm_provider_code;
            result.model = start.model;
            result.reasoning_effort = start.reasoning_effort;
            result.reasoning_policy_json = start.reasoning_policy_json;
            result.inbound_operation = start.inbound_operation;
            result.selected_partner_llm_account_key = start.selected_partner_llm_account_key;
            result.selected_llm_provider_channel_code = start.selected_llm_provider_channel_code;
            result.selected_reasoning_source_key = start.selected_reasoning_source_key;
            result.noise_handshake_b64 = start.noise_handshake_b64;
            result.resume_session = start.resume_session;
            result.resume_after_sequence = start.resume_after_sequence;
            result.resume_checkpoint_committed = start.resume_checkpoint_committed;
            result.session_epoch = start.session_epoch;
            result.selected_runtime_config_revision = start.selected_runtime_config_revision;
            result.selected_credential_registration_id = start.selected_credential_registration_id;
            result.selected_credential_binding_id = start.selected_credential_binding_id;
            result.selected_attested_worker_generation = start.selected_attested_worker_generation;
            result.selected_moderation_execution_mode =
                moderation_execution_mode_from_grpc(start.selected_moderation_execution_mode)?;
            result.selected_moderation_policy_version = start.selected_moderation_policy_version;
            result.selected_moderation_decision_id = start.selected_moderation_decision_id;
            result.selected_moderation_threshold_scheme_id =
                start.selected_moderation_threshold_scheme_id;
            result.request_fingerprint_context_json = start.request_fingerprint_context_json;
        }
        Some(pb::encrypted_realtime_frame::Frame::DeliveryAck(ack)) => {
            result.kind = RealtimeFrameKind::DeliveryAck;
            result.received_sequence = ack.received_sequence;
            result.terminal_received = ack.terminal_received;
        }
        Some(pb::encrypted_realtime_frame::Frame::ClientMessage(message)) => {
            result.kind = RealtimeFrameKind::ClientMessage;
            result.turn_request_id = message.turn_request_id;
            result.payload = message.payload.map(noise_payload_from_grpc);
            result.selected_moderation_execution_mode =
                moderation_execution_mode_from_grpc(message.selected_moderation_execution_mode)?;
            result.selected_moderation_policy_version = message.selected_moderation_policy_version;
            result.selected_moderation_decision_id = message.selected_moderation_decision_id;
            result.selected_moderation_threshold_scheme_id =
                message.selected_moderation_threshold_scheme_id;
        }
        Some(pb::encrypted_realtime_frame::Frame::AttestedWorkerMessage(message)) => {
            result.kind = RealtimeFrameKind::AttestedWorkerMessage;
            result.turn_request_id = message.turn_request_id;
            result.payload = message.payload.map(noise_payload_from_grpc);
            result.usage_receipt_json = message.usage_receipt_json;
            result.codex_turn_state = message.codex_turn_state;
            result.downstream_event_id = message.downstream_event_id;
            result.failure = message
                .terminal_failure
                .map(UpstreamFailureDecision::from_proto);
            result.quota_windows = message
                .quota_windows
                .into_iter()
                .map(QuotaWindowSnapshot::from_proto)
                .collect();
        }
        Some(pb::encrypted_realtime_frame::Frame::Close(close)) => {
            result.kind = RealtimeFrameKind::Close;
            result.close_reason = close.reason;
        }
        Some(pb::encrypted_realtime_frame::Frame::Error(error)) => {
            result.kind = RealtimeFrameKind::Error;
            result.failure = error.failure.map(UpstreamFailureDecision::from_proto);
            result.close_reason = result
                .failure
                .as_ref()
                .map(|decision| decision.safe_message.clone())
                .unwrap_or_default();
        }
        None => {
            return Err(AttestedWorkerError::runtime_message(
                crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeFrameVariantMissing,
                "decode realtime frame",
                "realtime frame oneof is not set",
            ));
        }
    }
    Ok(result)
}

fn frame_to_grpc(
    frame: EncryptedRealtimeFrame,
) -> AttestedWorkerResult<pb::EncryptedRealtimeFrame> {
    let (upstream_route_mode, selected_partner_owner_user_id, selected_partner_instance_id) = frame
        .upstream_route
        .map(|route| {
            let mode = match route.mode {
                AttestedWorkerUpstreamRouteMode::AttestedWorker => {
                    pb::AttestedWorkerUpstreamRouteMode::AttestedWorker
                }
                AttestedWorkerUpstreamRouteMode::Partner => {
                    pb::AttestedWorkerUpstreamRouteMode::Partner
                }
            };
            (
                mode as i32,
                route.selected_partner_owner_user_id,
                route.selected_partner_instance_id,
            )
        })
        .unwrap_or((
            pb::AttestedWorkerUpstreamRouteMode::Unspecified as i32,
            String::new(),
            String::new(),
        ));
    let body = match frame.kind {
        RealtimeFrameKind::SessionStart => {
            pb::encrypted_realtime_frame::Frame::SessionStart(pb::EncryptedRealtimeSessionStart {
                model: frame.model,
                selected_partner_llm_account_key: frame.selected_partner_llm_account_key,
                selected_llm_provider_channel_code: frame.selected_llm_provider_channel_code,
                selected_reasoning_source_key: frame.selected_reasoning_source_key,
                noise_handshake_b64: frame.noise_handshake_b64,
                selected_partner_owner_user_id,
                upstream_route_mode,
                llm_provider_code: frame.llm_provider_code,
                reasoning_effort: frame.reasoning_effort,
                reasoning_policy_json: frame.reasoning_policy_json,
                resume_session: frame.resume_session,
                resume_after_sequence: frame.resume_after_sequence,
                resume_checkpoint_committed: frame.resume_checkpoint_committed,
                session_epoch: frame.session_epoch,
                selected_runtime_config_revision: frame.selected_runtime_config_revision,
                request_fingerprint_context_json: frame.request_fingerprint_context_json,
                selected_credential_registration_id: frame.selected_credential_registration_id,
                selected_credential_binding_id: frame.selected_credential_binding_id,
                selected_attested_worker_generation: frame.selected_attested_worker_generation,
                selected_partner_instance_id,
                inbound_operation: frame.inbound_operation,
                selected_moderation_execution_mode: moderation_execution_mode_to_grpc(
                    frame.selected_moderation_execution_mode,
                ) as i32,
                selected_moderation_policy_version: frame.selected_moderation_policy_version,
                selected_moderation_decision_id: frame.selected_moderation_decision_id,
                selected_moderation_threshold_scheme_id: frame
                    .selected_moderation_threshold_scheme_id,
            })
        }
        RealtimeFrameKind::DeliveryAck => {
            pb::encrypted_realtime_frame::Frame::DeliveryAck(pb::EncryptedRealtimeDeliveryAck {
                received_sequence: frame.received_sequence,
                terminal_received: frame.terminal_received,
            })
        }
        RealtimeFrameKind::ClientMessage => {
            pb::encrypted_realtime_frame::Frame::ClientMessage(pb::EncryptedRealtimeClientMessage {
                turn_request_id: frame.turn_request_id,
                payload: frame.payload.map(noise_payload_to_grpc),
                selected_moderation_execution_mode: moderation_execution_mode_to_grpc(
                    frame.selected_moderation_execution_mode,
                ) as i32,
                selected_moderation_policy_version: frame.selected_moderation_policy_version,
                selected_moderation_decision_id: frame.selected_moderation_decision_id,
                selected_moderation_threshold_scheme_id: frame
                    .selected_moderation_threshold_scheme_id,
            })
        }
        RealtimeFrameKind::AttestedWorkerMessage => {
            pb::encrypted_realtime_frame::Frame::AttestedWorkerMessage(
                pb::EncryptedRealtimeAttestedWorkerMessage {
                    turn_request_id: frame.turn_request_id,
                    payload: frame.payload.map(noise_payload_to_grpc),
                    usage_receipt_json: frame.usage_receipt_json,
                    codex_turn_state: frame.codex_turn_state,
                    downstream_event_id: frame.downstream_event_id,
                    terminal_failure: frame.failure.map(|decision| decision.to_proto()),
                    quota_windows: frame
                        .quota_windows
                        .into_iter()
                        .map(|window| window.to_proto())
                        .collect(),
                },
            )
        }
        RealtimeFrameKind::Close => {
            pb::encrypted_realtime_frame::Frame::Close(pb::EncryptedRealtimeClose {
                reason: frame.close_reason,
            })
        }
        RealtimeFrameKind::Error => {
            let failure = frame
                .failure
                .map(|decision| decision.to_proto())
                .or_else(|| {
                    (!frame.close_reason.is_empty()).then(|| {
                        ErrorClassifier::classify_status(
                            crate::domain::error::AttestedWorkerApiStatus::Runtime(
                                crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeGrpcFrameWriteFailed,
                            ),
                            frame.close_reason.clone(),
                        )
                        .to_proto()
                    })
                });
            pb::encrypted_realtime_frame::Frame::Error(pb::EncryptedRealtimeError { failure })
        }
        RealtimeFrameKind::Unspecified => {
            return Err(AttestedWorkerError::runtime_message(
                crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeOutboundFrameKindInvalid,
                "encode realtime frame",
                "realtime outbound frame kind is unspecified",
            ));
        }
    };
    Ok(pb::EncryptedRealtimeFrame {
        session_id: frame.session_id,
        request_id: frame.request_id,
        sequence: frame.sequence,
        frame: Some(body),
    })
}

fn moderation_execution_mode_from_grpc(
    value: i32,
) -> AttestedWorkerResult<ModerationExecutionMode> {
    match pb::AttestedWorkerModerationExecutionMode::try_from(value) {
        Ok(pb::AttestedWorkerModerationExecutionMode::Disabled) => {
            Ok(ModerationExecutionMode::Disabled)
        }
        Ok(pb::AttestedWorkerModerationExecutionMode::SyncModel) => {
            Ok(ModerationExecutionMode::SyncModel)
        }
        Ok(pb::AttestedWorkerModerationExecutionMode::AsyncModel) => {
            Ok(ModerationExecutionMode::AsyncModel)
        }
        Ok(pb::AttestedWorkerModerationExecutionMode::Unspecified) | Err(_) => {
            Err(AttestedWorkerError::runtime_message(
                crate::domain::error::AttestedWorkerRuntimeStatus::ModerationConfigJsonInvalid,
                "decode realtime moderation execution mode",
                "Relay moderation execution mode is invalid",
            ))
        }
    }
}

fn moderation_execution_mode_to_grpc(
    value: ModerationExecutionMode,
) -> pb::AttestedWorkerModerationExecutionMode {
    match value {
        ModerationExecutionMode::Disabled => pb::AttestedWorkerModerationExecutionMode::Disabled,
        ModerationExecutionMode::SyncModel => pb::AttestedWorkerModerationExecutionMode::SyncModel,
        ModerationExecutionMode::AsyncModel => {
            pb::AttestedWorkerModerationExecutionMode::AsyncModel
        }
    }
}
