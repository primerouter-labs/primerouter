use primerouter_trust::{SealedAttestedWorkerPayload, WireNoisePayload};

use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::QuotaWindowSnapshot;
use crate::domain::relay_protocol::{
    ModerationExecutionMode, RelayCompletionChunk, RelayCompletionFrame, RelayCompletionFrameKind,
};
use primerouter_proto::attested_worker as pb;

pub(crate) fn relay_chunk_to_grpc(chunk: RelayCompletionChunk) -> pb::EncryptedCompletionChunk {
    pb::EncryptedCompletionChunk {
        request_id: chunk.request_id,
        sequence: chunk.sequence,
        noise_handshake_b64: chunk.noise_handshake_b64,
        payload: chunk.payload.map(noise_payload_to_grpc),
        usage_receipt_json: chunk.usage_receipt_json.unwrap_or_default(),
        terminal_failure: chunk.terminal_failure.map(|decision| decision.to_proto()),
        account_failure: chunk
            .account_failure
            .map(|failure| pb::CompletionAccountFailure {
                partner_llm_account_key: failure.partner_llm_account_key,
                credential_registration_id: failure.credential_registration_id,
                binding_id: failure.binding_id,
                runtime_config_revision: failure.runtime_config_revision,
                attested_worker_generation: failure.attested_worker_generation,
                failure: Some(failure.failure.to_proto()),
                quota_windows: failure
                    .quota_windows
                    .iter()
                    .map(QuotaWindowSnapshot::to_proto)
                    .collect(),
            }),
        ..Default::default()
    }
}

pub(crate) fn relay_frame_from_grpc(
    frame: pb::EncryptedCompletionFrame,
) -> AttestedWorkerResult<RelayCompletionFrame> {
    let mut result = RelayCompletionFrame {
        request_id: frame.request_id,
        sequence: frame.sequence,
        ..RelayCompletionFrame::default()
    };
    match frame.frame {
        Some(pb::encrypted_completion_frame::Frame::SessionStart(start)) => {
            result.kind = RelayCompletionFrameKind::SessionStart;
            result.llm_provider_code = start.llm_provider_code;
            result.model = start.model;
            result.reasoning_effort = start.reasoning_effort;
            result.requested_reasoning_effort = start.requested_reasoning_effort;
            result.reasoning_policy_json = start.reasoning_policy_json;
            result.noise_handshake_b64 = start.noise_handshake_b64;
            result.request_fingerprint_context_json = start.request_fingerprint_context_json;
            result.selected_llm_provider_channel_code = start.selected_llm_provider_channel_code;
            result.selected_reasoning_source_key = start.selected_reasoning_source_key;
            result.selected_partner_llm_account_key = start.selected_partner_llm_account_key;
            result.selected_credential_registration_id = start.selected_credential_registration_id;
            result.selected_credential_binding_id = start.selected_credential_binding_id;
            result.selected_runtime_config_revision = start.selected_runtime_config_revision;
            result.selected_attested_worker_generation = start.selected_attested_worker_generation;
            result.selected_max_input_tokens = start.selected_max_input_tokens;
            result.selected_moderation_execution_mode =
                moderation_execution_mode_from_grpc(start.selected_moderation_execution_mode)?;
            result.selected_moderation_policy_version = start.selected_moderation_policy_version;
            result.selected_moderation_decision_id = start.selected_moderation_decision_id;
            result.selected_moderation_threshold_scheme_id =
                start.selected_moderation_threshold_scheme_id;
            result.moderation_session_key = start.moderation_session_key;
            result.selected_partner_owner_user_id = start.selected_partner_owner_user_id;
        }
        Some(pb::encrypted_completion_frame::Frame::RequestStart(payload)) => {
            result.kind = RelayCompletionFrameKind::RequestStart;
            result.payload = Some(noise_payload_from_grpc(payload));
        }
        Some(pb::encrypted_completion_frame::Frame::RequestStartChunk(payload)) => {
            result.kind = RelayCompletionFrameKind::RequestStartChunk;
            result.payload = Some(noise_payload_from_grpc(payload));
        }
        Some(pb::encrypted_completion_frame::Frame::RequestBodyChunk(payload)) => {
            result.kind = RelayCompletionFrameKind::RequestBodyChunk;
            result.payload = Some(noise_payload_from_grpc(payload));
        }
        Some(pb::encrypted_completion_frame::Frame::RequestBodyEnd(_)) => {
            result.kind = RelayCompletionFrameKind::RequestBodyEnd;
        }
        Some(pb::encrypted_completion_frame::Frame::Error(error)) => {
            result.kind = RelayCompletionFrameKind::Error;
            result.error_code = error.error_code;
            result.biz_code = error.biz_code;
            result.http_code = u16::try_from(error.http_code).unwrap_or_default();
            result.message = error.message;
        }
        Some(pb::encrypted_completion_frame::Frame::AccountRetry(retry)) => {
            result.kind = RelayCompletionFrameKind::AccountRetry;
            result.selected_llm_provider_channel_code = retry.selected_llm_provider_channel_code;
            result.selected_reasoning_source_key = retry.selected_reasoning_source_key;
            result.selected_partner_llm_account_key = retry.selected_partner_llm_account_key;
            result.selected_credential_registration_id = retry.selected_credential_registration_id;
            result.selected_credential_binding_id = retry.selected_credential_binding_id;
            result.selected_runtime_config_revision = retry.selected_runtime_config_revision;
            result.selected_attested_worker_generation = retry.selected_attested_worker_generation;
            result.selected_max_input_tokens = retry.selected_max_input_tokens;
            result.requested_reasoning_effort = retry.requested_reasoning_effort;
            result.reasoning_policy_json = retry.reasoning_policy_json;
            result.request_fingerprint_context_json = retry.request_fingerprint_context_json;
            result.selected_moderation_execution_mode =
                moderation_execution_mode_from_grpc(retry.selected_moderation_execution_mode)?;
            result.selected_moderation_policy_version = retry.selected_moderation_policy_version;
            result.selected_moderation_decision_id = retry.selected_moderation_decision_id;
            result.selected_moderation_threshold_scheme_id =
                retry.selected_moderation_threshold_scheme_id;
            result.moderation_session_key = retry.moderation_session_key;
            result.selected_partner_owner_user_id = retry.selected_partner_owner_user_id;
            result.error_code = retry.error_code;
            result.biz_code = retry.biz_code;
            result.http_code = u16::try_from(retry.http_code).unwrap_or_default();
            result.message = retry.message;
        }
        Some(
            pb::encrypted_completion_frame::Frame::Resume(_)
            | pb::encrypted_completion_frame::Frame::DeliveryAck(_)
            | pb::encrypted_completion_frame::Frame::Cancel(_),
        )
        | None => {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionFrameVariantMissing,
                "decode completion frame",
                "completion frame oneof is not set",
            ));
        }
    }
    Ok(result)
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
                AttestedWorkerRuntimeStatus::ModerationConfigJsonInvalid,
                "decode moderation execution mode",
                "Relay moderation execution mode is invalid",
            ))
        }
    }
}

pub(crate) fn noise_payload_to_grpc(payload: WireNoisePayload) -> pb::NoisePayload {
    pb::NoisePayload {
        message: payload.message,
    }
}

pub(crate) fn noise_payload_from_grpc(payload: pb::NoisePayload) -> WireNoisePayload {
    WireNoisePayload {
        message: payload.message,
    }
}

pub(crate) fn sealed_attested_worker_payload_from_grpc(
    payload: pb::SealedAttestedWorkerPayload,
) -> SealedAttestedWorkerPayload {
    SealedAttestedWorkerPayload {
        version: payload.version,
        algorithm: payload.algorithm,
        ephemeral_public_key_b64: payload.ephemeral_public_key_b64,
        nonce_b64: payload.nonce_b64,
        ciphertext_b64: payload.ciphertext_b64,
        tag_b64: payload.tag_b64,
    }
}
