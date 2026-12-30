use futures_util::StreamExt;
use crate::application::completion::ingress::preflight_selected_completion_credential;
use crate::application::completion::stream_opened_completion_response_frames;
use crate::application::config::AttestedWorkerConfig;
use crate::application::observation;
use crate::application::provisioning::{
    ProvisionPartnerCredentialCommand, provision_partner_credential,
};
use crate::domain::credential::{PartnerCredentialFence, PartnerCredentialRemovalOutcome};
use crate::domain::enclave_attested_worker::EnclaveAttestedWorker;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::relay_protocol::RelayCompletionFrameKind;
use crate::interface::grpc::conversions::{
    relay_chunk_to_grpc, relay_frame_from_grpc, sealed_attested_worker_payload_from_grpc,
};
use crate::interface::grpc::realtime::realtime_stream;
use crate::interface::grpc::route::attested_worker_upstream_route_from_grpc;
use crate::ports::account_probe::SharedPartnerLlmAccountProbePort;
use crate::ports::account_status::SharedPartnerLlmAccountStatusReporter;
use crate::ports::attestation::AttestedWorkerAttestationProvider;
use crate::ports::credential::SharedPartnerCredentialRepository;
use crate::ports::moderation::SharedModerationResultReporter;
use crate::ports::oauth_refresh::SharedPartnerOAuthRefreshPort;
use crate::ports::realtime::SharedRealtimeSessionExecutor;
use primerouter_proto::attested_worker as pb;
use primerouter_trust::AttestationChallenge;
use std::sync::Arc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::Channel;
use tracing::Instrument;

#[derive(Clone)]
pub struct EnclaveAttestedWorkerService {
    worker_config: AttestedWorkerConfig,
    relay_channel: Channel,
    enclave_attested_worker: EnclaveAttestedWorker,
    partner_credentials: SharedPartnerCredentialRepository,
    oauth_refresh: SharedPartnerOAuthRefreshPort,
    completion_upstream: SharedCompletionUpstreamPort,
    completion_attachments: Arc<super::completion_attachment::CompletionAttachments>,
    account_probe: SharedPartnerLlmAccountProbePort,
    status_reporter: SharedPartnerLlmAccountStatusReporter,
    moderation_reporter: SharedModerationResultReporter,
    realtime_session: SharedRealtimeSessionExecutor,
    attestation_provider: Arc<dyn AttestedWorkerAttestationProvider>,
}

impl EnclaveAttestedWorkerService {
    pub(crate) async fn import_codex_refresh_token(
        &self,
        request: pb::EncryptedCodexRefreshTokenImportRequest,
    ) -> AttestedWorkerResult<pb::EncryptedCodexRefreshTokenImportResponse> {
        let sealed = request.sealed_payload.ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
                "import Codex refresh token",
                "encrypted import payload is missing",
            )
        })?;
        let sealed = sealed_attested_worker_payload_from_grpc(sealed);
        let result = crate::application::oauth_import::import_codex_refresh_token(
            &self.enclave_attested_worker,
            self.oauth_refresh.as_ref(),
            &request.operation_id,
            &request.session_id,
            &request.llm_provider_id,
            &sealed,
        )
        .await?;
        Ok(pb::EncryptedCodexRefreshTokenImportResponse {
            sealed_payload: Some(pb::SealedPartnerClientPayload {
                version: result.version,
                algorithm: result.algorithm,
                ephemeral_public_key_b64: result.ephemeral_public_key_b64,
                nonce_b64: result.nonce_b64,
                ciphertext_b64: result.ciphertext_b64,
                tag_b64: result.tag_b64,
            }),
        })
    }

    pub(crate) async fn import_oauth_credential(
        &self,
        request: pb::EncryptedOAuthCredentialImportRequest,
    ) -> AttestedWorkerResult<pb::EncryptedOAuthCredentialImportResponse> {
        let sealed = request.sealed_payload.ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
                "import OAuth credential",
                "encrypted import payload is missing",
            )
        })?;
        let sealed = sealed_attested_worker_payload_from_grpc(sealed);
        let result = crate::application::oauth_import::import_oauth_credential(
            &self.enclave_attested_worker,
            self.oauth_refresh.as_ref(),
            &request.operation_id,
            &request.session_id,
            &request.llm_provider_id,
            &request.llm_provider_code,
            &request.partner_owner_user_id,
            &sealed,
        )
        .await?;
        Ok(pb::EncryptedOAuthCredentialImportResponse {
            sealed_payload: Some(pb::SealedPartnerClientPayload {
                version: result.version,
                algorithm: result.algorithm,
                ephemeral_public_key_b64: result.ephemeral_public_key_b64,
                nonce_b64: result.nonce_b64,
                ciphertext_b64: result.ciphertext_b64,
                tag_b64: result.tag_b64,
            }),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        worker_config: AttestedWorkerConfig,
        relay_channel: Channel,
        enclave_attested_worker: EnclaveAttestedWorker,
        partner_credentials: SharedPartnerCredentialRepository,
        oauth_refresh: SharedPartnerOAuthRefreshPort,
        completion_upstream: SharedCompletionUpstreamPort,
        account_probe: SharedPartnerLlmAccountProbePort,
        status_reporter: SharedPartnerLlmAccountStatusReporter,
        moderation_reporter: SharedModerationResultReporter,
        realtime_session: SharedRealtimeSessionExecutor,
        attestation_provider: impl AttestedWorkerAttestationProvider,
    ) -> Self {
        Self {
            worker_config,
            relay_channel,
            enclave_attested_worker,
            partner_credentials,
            oauth_refresh,
            completion_upstream,
            completion_attachments: Arc::default(),
            account_probe,
            status_reporter,
            moderation_reporter,
            realtime_session,
            attestation_provider: Arc::new(attestation_provider),
        }
    }

    pub(crate) fn attest(
        &self,
        request: pb::AttestationRequest,
    ) -> AttestedWorkerResult<pb::AttestationResponse> {
        let document = self.attestation_provider.attested_worker_attestation(
            &self.enclave_attested_worker,
            AttestationChallenge {
                nonce_b64: request.nonce_b64,
            },
        )?;
        let document_json = serde_json::to_string(&document).map_err(|error| {
            AttestedWorkerError::runtime(
                crate::domain::error::AttestedWorkerRuntimeStatus::WorkerAttestationSerializationFailed,
                "serialize worker attestation",
                error,
            )
        })?;
        Ok(pb::AttestationResponse { document_json })
    }

    pub(crate) fn attest_partner_e2ee_session(
        &self,
        request: pb::PartnerE2eeSessionAttestationRequest,
    ) -> AttestedWorkerResult<pb::PartnerE2eeSessionAttestationResponse> {
        let proof = self.attestation_provider.partner_e2ee_attestation(
            &self.enclave_attested_worker,
            request.protocol_version,
            request.challenge,
            request.session_id,
            request.noise_pattern,
        )?;
        let document_json = serde_json::to_string(&proof.document).map_err(|error| {
            AttestedWorkerError::runtime(
                crate::domain::error::AttestedWorkerRuntimeStatus::PartnerE2eeAttestationDocumentSerializationFailed,
                "serialize partner E2EE attestation document",
                error,
            )
        })?;
        let transcript_json = serde_json::to_string(&proof.transcript).map_err(|error| {
            AttestedWorkerError::runtime(
                crate::domain::error::AttestedWorkerRuntimeStatus::PartnerE2eeAttestationTranscriptSerializationFailed,
                "serialize partner E2EE attestation transcript",
                error,
            )
        })?;
        Ok(pb::PartnerE2eeSessionAttestationResponse {
            document_json,
            transcript_json,
            attested_noise_public_key: proof.transcript.attested_noise_public_key,
        })
    }

    pub(crate) async fn complete_stream(
        &self,
        mut stream: tonic::Streaming<pb::EncryptedCompletionFrame>,
        lease: crate::domain::lifecycle::Lease,
    ) -> Result<ReceiverStream<Result<pb::EncryptedCompletionChunk, tonic::Status>>, tonic::Status>
    {
        let first = stream.message().await.map_err(|error| {
            super::error::attested_worker_error_to_status(AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::CompletionGrpcStreamReadFailed,
                "read completion stream",
                error,
            ))
        })?.ok_or_else(|| {
            super::error::attested_worker_error_to_status(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionSessionStartFrameMissing,
                "read completion stream",
                "missing start frame",
            ))
        })?;
        use pb::encrypted_completion_frame::Frame;
        match &first.frame {
            Some(Frame::SessionStart(start)) if !start.attachment_secret.is_empty() => {
                if let Some(execution) = self.completion_attachments.repeated_start(&first, &start.attachment_secret)? {
                    return self.completion_attachments.attach(execution, stream, 0).await;
                }
                let (execution, input) = self.completion_attachments.start(&first).await?;
                let response = self.run_completion(first, input, lease).await;
                let response = response.map_err(super::error::attested_worker_error_to_status);
                execution.run(response);
                self.completion_attachments.attach(execution, stream, 0).await
            }
            Some(Frame::Resume(resume)) => {
                let execution = self.completion_attachments.lookup(&first.request_id, &resume.attachment_secret).await?;
                self.completion_attachments.attach(execution, stream, resume.received_delivery_sequence).await
            }
            _ => {
                let input = futures_util::stream::unfold(stream, |mut stream| async move {
                    stream.message().await.transpose().map(|frame| (frame, stream))
                });
                self.run_completion(first, Box::pin(input), lease).await
                    .map_err(super::error::attested_worker_error_to_status)
            }
        }
    }

    async fn run_completion(
        &self,
        first: pb::EncryptedCompletionFrame,
        mut stream: impl futures_util::Stream<Item = Result<pb::EncryptedCompletionFrame, tonic::Status>> + Unpin + Send + 'static,
        lease: crate::domain::lifecycle::Lease,
    ) -> AttestedWorkerResult<ReceiverStream<Result<pb::EncryptedCompletionChunk, tonic::Status>>> {
        let start = match first.frame.as_ref() {
            Some(pb::encrypted_completion_frame::Frame::SessionStart(start)) => start,
            Some(_) => {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::CompletionSessionStartFrameKindInvalid,
                    "read completion stream",
                    "first completion frame must be session start",
                ));
            }
            None => {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::CompletionFrameVariantMissing,
                    "read completion stream",
                    "completion frame oneof is not set",
                ));
            }
        };
        let upstream_route = attested_worker_upstream_route_from_grpc(
            start.upstream_route_mode,
            start.selected_partner_owner_user_id.clone(),
            start.selected_partner_instance_id.clone(),
        )?;
        let selected_llm_provider_channel_code = start.selected_llm_provider_channel_code.clone();
        let selected_partner_llm_account_key = start.selected_partner_llm_account_key.clone();
        let selected_fence = PartnerCredentialFence::new(
            start.selected_credential_registration_id.clone(),
            start.selected_credential_binding_id.clone(),
            start.selected_runtime_config_revision,
            start.selected_attested_worker_generation,
        );
        let llm_provider_code = start.llm_provider_code.clone();
        let model = start.model.clone();
        tracing::Span::current().record("request.id", first.request_id.as_str());
        observation::route(
            &llm_provider_code,
            &model,
            &selected_llm_provider_channel_code,
            &selected_partner_llm_account_key,
            &selected_fence,
            &upstream_route,
        );
        preflight_selected_completion_credential(
            self.partner_credentials.as_ref(),
            llm_provider_code.as_str(),
            model.as_str(),
            selected_llm_provider_channel_code.as_str(),
            selected_partner_llm_account_key.as_str(),
            &selected_fence,
        )?;
        let start_frame = relay_frame_from_grpc(first)?.with_upstream_route(upstream_route);
        tracing::Span::current().record(
            "request.id",
            observation::correlation_id(&start_frame.request_id),
        );
        if start_frame.kind != RelayCompletionFrameKind::SessionStart {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionSessionStartFrameKindInvalid,
                "read completion stream",
                "first completion frame must be session start",
            ));
        }
        if start_frame.sequence != 0 {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionSessionStartFrameSequenceInvalid,
                "read completion stream",
                "completion start frame sequence must be 0",
            ));
        }
        let upstream_route = start_frame.upstream_route.clone();
        let (response_handshake_b64, session) = self
            .enclave_attested_worker
            .open_completion_start(&start_frame)
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    crate::domain::error::AttestedWorkerRuntimeStatus::CompletionSessionOpenFailed,
                    "open completion stream",
                    error,
                )
            })?;
        let (sender, receiver) = tokio::sync::mpsc::channel(8);
        sender
            .send(Ok(pb::EncryptedCompletionChunk {
                request_id: start_frame.request_id.clone(),
                sequence: 0,
                noise_handshake_b64: response_handshake_b64.clone(),
                payload: None,
                usage_receipt_json: String::new(),
                account_failure: None,
                terminal_failure: None,
                ..Default::default()
            }))
            .await
            .map_err(|_| {
                AttestedWorkerError::runtime_message(
                    crate::domain::error::AttestedWorkerRuntimeStatus::CompletionResponseChannelClosed,
                    "open completion stream",
                    "response stream closed",
                )
            })?;
        let service = self.clone();
        tokio::spawn(
            async move {
                let _lease = lease;
                let mut request_observation = observation::Activity::new("request.delivery");
                let _active = observation::ResourceGuard::new("completion_requests");
                let mut upload_observation = observation::Activity::new("request.encrypted_upload");
                let mut session = session;
                let received =
                    {
                        let inbound =
                            futures_util::stream::unfold(&mut stream, |stream| async move {
                                match stream.next().await {
                        Some(Ok(frame)) => Some((relay_frame_from_grpc(frame), stream)),
                        None => None,
                        Some(Err(error)) => Some((Err(AttestedWorkerError::runtime(
                            AttestedWorkerRuntimeStatus::CompletionGrpcStreamReadFailed,
                            "read completion stream", error,
                        )), stream)),
                    }
                            });
                        let mut inbound: crate::application::completion::ingress::CompletionFrames<
                            '_,
                        > = Box::pin(inbound);
                        crate::application::completion::receive_opened_completion_request(
                            &service.enclave_attested_worker,
                            &start_frame,
                            &mut session,
                            &mut inbound,
                        )
                        .await
                    };
                upload_observation.result(&received);
                let completion = match received {
                    Ok(completion) => completion,
                    Err(error) => {
                        request_observation
                            .finish(primerouter_core::observation::ObservationOutcome::Error);
                        let _ = sender
                            .send(Err(
                                crate::interface::grpc::error::attested_worker_error_to_status(
                                    error,
                                ),
                            ))
                            .await;
                        return;
                    }
                };
                let (chunk_sender, mut chunk_receiver) = tokio::sync::mpsc::channel(8);
                let (retry_sender, retry_receiver) = tokio::sync::mpsc::channel(1);
                let session_provider_code = start_frame.llm_provider_code.clone();
                let session_model = start_frame.model.clone();
                let retry_control_reader = tokio::spawn(async move {
                    while let Some(Ok(frame)) = stream.next().await {
                        let upstream_route = match frame.frame.as_ref() {
                            Some(pb::encrypted_completion_frame::Frame::AccountRetry(retry)) => {
                                let Ok(upstream_route) = attested_worker_upstream_route_from_grpc(
                                    retry.upstream_route_mode,
                                    retry.selected_partner_owner_user_id.clone(),
                                    retry.selected_partner_instance_id.clone(),
                                ) else {
                                    break;
                                };
                                Some(upstream_route)
                            }
                            Some(pb::encrypted_completion_frame::Frame::Error(_)) => None,
                            _ => break,
                        };
                        let Ok(mut frame) = relay_frame_from_grpc(frame) else {
                            break;
                        };
                        if frame.kind
                            == crate::domain::relay_protocol::RelayCompletionFrameKind::AccountRetry
                        {
                            if frame.llm_provider_code.is_empty() {
                                frame.llm_provider_code = session_provider_code.clone();
                            }
                            if frame.model.is_empty() {
                                frame.model = session_model.clone();
                            }
                        }
                        if let Some(upstream_route) = upstream_route {
                            frame = frame.with_upstream_route(upstream_route);
                        }
                        if retry_sender.send(frame).await.is_err() {
                            break;
                        }
                    }
                });
                let grpc_sender = sender.clone();
                let forwarder = tokio::spawn(async move {
                    while let Some(chunk) = chunk_receiver.recv().await {
                        let outbound = match chunk {
                            Ok(chunk) => Ok(relay_chunk_to_grpc(chunk)),
                            Err(error) => Err(
                                crate::interface::grpc::error::attested_worker_error_to_status(
                                    error,
                                ),
                            ),
                        };
                        let mut queue = observation::Activity::measured("downstream.grpc_queue");
                        let closed = grpc_sender.send(outbound).await.is_err();
                        queue.finish(if closed {
                            primerouter_core::observation::ObservationOutcome::Cancelled
                        } else {
                            primerouter_core::observation::ObservationOutcome::Success
                        });
                        if closed {
                            return;
                        }
                    }
                });
                let completion_request_id = start_frame.request_id.clone();
                let result = stream_opened_completion_response_frames(
                    &service.enclave_attested_worker,
                    service.partner_credentials.clone(),
                    service.completion_upstream.clone(),
                    service.moderation_reporter.clone(),
                    service.status_reporter.clone(),
                    start_frame,
                    session,
                    completion,
                    upstream_route,
                    selected_llm_provider_channel_code.as_str(),
                    selected_partner_llm_account_key.as_str(),
                    selected_fence,
                    retry_receiver,
                    chunk_sender,
                )
                .await;
                retry_control_reader.abort();
                if sender.is_closed() {
                    request_observation
                        .finish(primerouter_core::observation::ObservationOutcome::Cancelled);
                } else {
                    request_observation.result(&result);
                }
                // The execution has dropped its chunk sender. Drain every queued
                // encrypted chunk and signed receipt before the terminal gRPC status.
                let _ = forwarder.await;
                if let Err(error) = result {
                    if let Some(chunk) = crate::interface::grpc::error::fingerprint_failure_chunk(
                        &completion_request_id,
                        &error,
                    ) {
                        let _ = sender.send(Ok(chunk)).await;
                    }
                    let _ = sender
                        .send(Err(
                            crate::interface::grpc::error::attested_worker_error_to_status(error),
                        ))
                        .await;
                }
            }
            .in_current_span(),
        );

        Ok(ReceiverStream::new(receiver))
    }

    pub(crate) async fn provision_partner_credential(
        &self,
        request: pb::EncryptedPartnerCredentialRequest,
    ) -> AttestedWorkerResult<pb::EncryptedPartnerCredentialResponse> {
        let refresh_owner =
            primerouter_trust::PartnerCredentialRefreshOwner::from_wire_name(&request.refresh_owner)
                .ok_or_else(|| {
                    AttestedWorkerError::runtime_message(
                        AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
                        "read Relay credential policy",
                        "credential refresh owner is missing or invalid",
                    )
                })?;
        let expected_egress_source =
            primerouter_trust::PartnerAccountEgressSource::from_wire_name(
                &request.configured_egress_source,
            )
            .ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
                    "parse account egress source",
                    "configured egress source is missing or invalid",
                )
            })?;
        let expected_partner_llm_account_key_type =
            primerouter_core::account::PartnerAccountKeyType::parse(
                &request.partner_llm_account_key_type,
            )
            .ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
                    "parse prepared account key type",
                    "prepared partner LLM account key type is missing or invalid",
                )
            })?;
        let account_purpose = if request.account_purpose.trim().is_empty() {
            primerouter_core::account::AccountPurpose::Standard
        } else {
            primerouter_core::account::AccountPurpose::parse(&request.account_purpose).ok_or_else(
                || {
                    AttestedWorkerError::runtime_message(
                        AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
                        "parse account purpose",
                        "account purpose is invalid",
                    )
                },
            )?
        };
        let upstream_route = attested_worker_upstream_route_from_grpc(
            request.upstream_route_mode,
            request.user_id.clone(),
            request.selected_partner_instance_id.clone(),
        )?;
        let user_id = if request.user_id.is_empty() {
            None
        } else {
            Some(request.user_id.clone())
        };
        let fence = PartnerCredentialFence::new(
            request.credential_registration_id,
            request.binding_id,
            request.runtime_config_revision,
            request.attested_worker_generation,
        );
        let provisioned = provision_partner_credential(
            &self.worker_config,
            &self.relay_channel,
            &self.enclave_attested_worker,
            self.partner_credentials.as_ref(),
            self.account_probe.as_ref(),
            self.oauth_refresh.as_ref(),
            ProvisionPartnerCredentialCommand {
                expected_egress_source,
                expected_refresh_owner: refresh_owner,
                provision_id: request.provision_id,
                session_id: request.session_id,
                llm_provider_id: request.llm_provider_id,
                llm_provider_code: request.llm_provider_code,
                channel_id: request.channel_id,
                channel_code: request.channel_code,
                expected_partner_llm_account_key: request.partner_llm_account_key,
                expected_partner_llm_account_key_type,
                fence,
                expected_token_revision: request.token_revision,
                expected_sync_key_id: request.sync_key_id,
                expected_access_token_expires_at_unix: request.access_token_expires_at_unix,
                sealed_payload: request
                    .sealed_payload
                    .map(sealed_attested_worker_payload_from_grpc)
                    .ok_or_else(|| {
                        AttestedWorkerError::runtime_message(
                            AttestedWorkerRuntimeStatus::ProvisionSealedPayloadMissing,
                            "provision partner credential",
                            "missing sealed payload",
                        )
                    })?,
                user_id,
                upstream_route,
                request_fingerprint_context_json: request.request_fingerprint_context_json,
                fingerprint_timezone: request.fingerprint_timezone,
                moderation_max_concurrency: request
                    .moderation_max_concurrency
                    .map(|value| value as usize),
                moderation_schedulable_profile_keys: request.moderation_schedulable_profile_keys,
                standby: request.standby,
                retain_existing_bindings: request.retain_existing_bindings,
                moderation: request.moderation,
                account_purpose,
                org_id: (!request.org_id.trim().is_empty()).then_some(request.org_id),
            },
        )
        .await?;
        Ok(pb::EncryptedPartnerCredentialResponse {
            credential_registration_id: provisioned.fence.credential_registration_id.clone(),
            binding_id: provisioned.fence.binding_id.clone(),
            runtime_config_revision: provisioned.fence.runtime_config_revision,
            attested_worker_generation: provisioned.fence.attested_worker_generation,
            authorization_verified_at_unix_millis: provisioned
                .authorization_verified_at_unix_millis,
            bootstrap_refresh_result: provisioned.bootstrap_refresh.map(|result| {
                pb::BootstrapPartnerCredentialRefreshResult {
                    operation_id: result.operation_id,
                    credential_registration_id: provisioned
                        .fence
                        .credential_registration_id
                        .clone(),
                    binding_id: provisioned.fence.binding_id.clone(),
                    runtime_config_revision: provisioned.fence.runtime_config_revision,
                    attested_worker_generation: provisioned.fence.attested_worker_generation,
                    previous_token_revision: result.previous_token_revision,
                    token_revision: result.token_revision,
                    sync_key_id: result.sync_key_id,
                    access_token_expires_at_unix: result.access_token_expires_at_unix,
                    sealed_payload: Some(pb::SealedPartnerClientPayload {
                        version: result.sealed_payload.version,
                        algorithm: result.sealed_payload.algorithm,
                        ephemeral_public_key_b64: result.sealed_payload.ephemeral_public_key_b64,
                        nonce_b64: result.sealed_payload.nonce_b64,
                        ciphertext_b64: result.sealed_payload.ciphertext_b64,
                        tag_b64: result.sealed_payload.tag_b64,
                    }),
                }
            }),
            successful: true,
            failure: None,
        })
    }

    pub(crate) fn activate_partner_credential(
        &self,
        request: pb::ActivatePartnerCredentialRequest,
    ) -> AttestedWorkerResult<pb::ActivatePartnerCredentialResponse> {
        let fence = PartnerCredentialFence::new(
            request.credential_registration_id,
            request.binding_id,
            request.runtime_config_revision,
            request.attested_worker_generation,
        );
        fence
            .validate()
            .map_err(|field| AttestedWorkerError::InvalidCredentialFence { field })?;
        let activated = self
            .partner_credentials
            .activate(&fence, request.token_revision)?;
        Ok(pb::ActivatePartnerCredentialResponse { activated })
    }

    pub(crate) async fn remove_partner_credential(
        &self,
        request: pb::RemovePartnerCredentialRequest,
    ) -> AttestedWorkerResult<pb::RemovePartnerCredentialResponse> {
        let fence = PartnerCredentialFence::new(
            request.credential_registration_id,
            request.binding_id,
            request.runtime_config_revision,
            request.attested_worker_generation,
        );
        fence
            .validate()
            .map_err(|_| AttestedWorkerError::MissingRemovePartnerCredentialFields)?;
        let removed_outcome = self
            .partner_credentials
            .remove_exact(&fence, request.expected_token_revision)?;
        if removed_outcome == PartnerCredentialRemovalOutcome::Removed {
            let has_remaining_bindings = self
                .partner_credentials
                .has_registration_bindings(&fence.credential_registration_id);
            crate::infrastructure::compat_session::on_credential_removed(
                &fence.credential_registration_id,
                has_remaining_bindings.then_some(fence.binding_id.as_str()),
            )
            .await;
            crate::infrastructure::cpa::remove_credential(&fence.binding_id).await?;
        }
        let outcome = match removed_outcome {
            PartnerCredentialRemovalOutcome::Removed => {
                pb::PartnerCredentialRemovalOutcome::Removed
            }
            PartnerCredentialRemovalOutcome::Absent => pb::PartnerCredentialRemovalOutcome::Absent,
            PartnerCredentialRemovalOutcome::FenceMismatch => {
                pb::PartnerCredentialRemovalOutcome::FenceMismatch
            }
            PartnerCredentialRemovalOutcome::TokenRevisionMismatch => {
                pb::PartnerCredentialRemovalOutcome::TokenRevisionMismatch
            }
        };
        Ok(pb::RemovePartnerCredentialResponse {
            removed: outcome == pb::PartnerCredentialRemovalOutcome::Removed,
            outcome: outcome.into(),
        })
    }

    pub(crate) fn realtime(
        &self,
        request: tonic::Streaming<pb::EncryptedRealtimeFrame>,
        lease: crate::domain::lifecycle::Lease,
    ) -> tokio_stream::wrappers::ReceiverStream<Result<pb::EncryptedRealtimeFrame, tonic::Status>>
    {
        realtime_stream(
            self.realtime_session.clone(),
            self.enclave_attested_worker.clone(),
            self.partner_credentials.clone(),
            request,
            lease,
        )
    }
}

use crate::ports::completion::SharedCompletionUpstreamPort;
