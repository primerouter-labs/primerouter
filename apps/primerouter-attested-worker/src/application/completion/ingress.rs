use crate::application::observation;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::PartnerCredentialFence;
use crate::domain::enclave_attested_worker::{
    AttestedWorkerCompletionStartRequest, EnclaveAttestedWorker, decrypt_completion_body_frame,
};
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::relay_protocol::{RelayCompletionFrame, RelayCompletionFrameKind};
use crate::ports::credential::PartnerCredentialRepository;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures_util::StreamExt;

pub(crate) type CompletionFrames<'a> =
    futures_util::stream::BoxStream<'a, AttestedWorkerResult<RelayCompletionFrame>>;

pub(super) async fn read_completion_start(
    enclave_attested_worker: &EnclaveAttestedWorker,
    start_frame: &RelayCompletionFrame,
    session: &mut primerouter_trust::crypto::NoiseSession,
    frames: &mut CompletionFrames<'_>,
) -> AttestedWorkerResult<(AttestedWorkerCompletionStartRequest, u64)> {
    observation::observe("request.receive_metadata", async {
        let metadata_frame = frames.next().await.transpose()?.ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionRequestMetadataFrameMissing,
                "read completion stream",
                "completion request start frame is missing",
            )
        })?;
        match metadata_frame.kind {
            RelayCompletionFrameKind::RequestStart => {
                let start = enclave_attested_worker.decrypt_completion_start_frame(
                    session,
                    start_frame,
                    metadata_frame,
                )?;
                Ok((start, 2))
            }
            RelayCompletionFrameKind::RequestStartChunk => {
                let (start, next_sequence) = read_chunked_completion_start_metadata(
                    enclave_attested_worker,
                    start_frame,
                    session,
                    metadata_frame,
                    frames,
                )
                .await?;
                Ok((start, next_sequence))
            }
            _ => Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionRequestMetadataFrameMissing,
                "read completion stream",
                "completion request start frame is missing",
            )),
        }
    })
    .await
}

async fn read_chunked_completion_start_metadata(
    enclave_attested_worker: &EnclaveAttestedWorker,
    start_frame: &RelayCompletionFrame,
    session: &mut primerouter_trust::crypto::NoiseSession,
    first_metadata_frame: RelayCompletionFrame,
    frames: &mut CompletionFrames<'_>,
) -> AttestedWorkerResult<(AttestedWorkerCompletionStartRequest, u64)> {
    let runtime_policy = crate::domain::worker_runtime_policy::current()?;
    if first_metadata_frame.sequence != 1 {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionMetadataChunkInitialSequenceInvalid,
            "read completion stream",
            "completion metadata chunk sequence must start at 1",
        ));
    }
    let mut metadata = Vec::new();
    let mut expected_sequence = 1_u64;
    let mut expected_chunk_index = 0_u32;
    let mut chunk_count: Option<u32> = None;
    let mut current_frame = first_metadata_frame;

    loop {
        if current_frame.sequence != expected_sequence {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataChunkSequenceMismatch,
                "read completion stream",
                format!(
                    "completion metadata chunk sequence mismatch: expected {expected_sequence}, got {}",
                    current_frame.sequence
                ),
            ));
        }
        let chunk = enclave_attested_worker.decrypt_completion_start_chunk_frame(
            session,
            start_frame,
            current_frame,
        )?;
        if chunk.chunk_index != expected_chunk_index {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataChunkIndexMismatch,
                "read completion stream",
                format!(
                    "completion metadata chunk index mismatch: expected {expected_chunk_index}, got {}",
                    chunk.chunk_index
                ),
            ));
        }
        let count = *chunk_count.get_or_insert(chunk.chunk_count);
        if count == 0 || chunk.chunk_count != count || expected_chunk_index >= count {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataChunkCountInvalid,
                "read completion stream",
                "completion metadata chunk count is invalid",
            ));
        }
        let data = STANDARD
            .decode(chunk.data_b64.as_bytes())
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::CompletionMetadataChunkBase64Invalid,
                    "decode completion request start chunk",
                    error,
                )
            })?;
        let max_bytes = runtime_policy
            .document
            .buffers
            .completion_request_start_max_bytes;
        if metadata.len().saturating_add(data.len()) > max_bytes {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataSizeExceeded,
                "read completion stream",
                format!("completion metadata exceeds configured size of {max_bytes} bytes"),
            ));
        }
        metadata.extend_from_slice(&data);
        let last_index = expected_chunk_index + 1 == count;
        if chunk.final_chunk != last_index {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataFinalFlagInvalid,
                "read completion stream",
                "completion metadata final chunk flag is invalid",
            ));
        }
        expected_sequence = expected_sequence.saturating_add(1);
        expected_chunk_index = expected_chunk_index.saturating_add(1);
        if last_index {
            break;
        }
        current_frame = frames.next().await.transpose()?.ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataChunkMissing,
                "read completion stream",
                "completion metadata chunk is missing",
            )
        })?;
        if current_frame.kind != RelayCompletionFrameKind::RequestStartChunk {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionBodyBeforeMetadataComplete,
                "read completion stream",
                "completion body frame arrived before metadata chunks completed",
            ));
        }
    }

    let start = enclave_attested_worker.parse_completion_start_metadata(start_frame, &metadata)?;
    Ok((start, expected_sequence))
}

pub(crate) fn preflight_selected_completion_credential(
    partner_credentials: &dyn PartnerCredentialRepository,
    llm_provider_code: &str,
    model: &str,
    selected_llm_provider_channel_code: &str,
    selected_partner_llm_account_key: &str,
    selected_fence: &PartnerCredentialFence,
) -> AttestedWorkerResult<()> {
    let selected_llm_provider_channel_code = selected_llm_provider_channel_code.trim();
    let selected_partner_llm_account_key = selected_partner_llm_account_key.trim();
    if selected_partner_llm_account_key.is_empty() {
        return Err(AttestedWorkerError::MissingSelectedPartnerCredential {
            llm_provider_code: llm_provider_code.to_string(),
            model: model.to_string(),
            realtime: false,
        });
    }
    let credential = partner_credentials.get(selected_fence).ok_or_else(|| {
        AttestedWorkerError::SelectedPartnerCredentialUnavailable {
            llm_provider_code: llm_provider_code.to_string(),
            model: model.to_string(),
            partner_llm_account_key: selected_partner_llm_account_key.to_string(),
            realtime: false,
        }
    })?;
    if credential.llm_provider_code != llm_provider_code
        || credential.channel_code != selected_llm_provider_channel_code
        || credential.partner_llm_account_key != selected_partner_llm_account_key
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionRouteCredentialIdentityMismatch,
            "validate completion route credential",
            "credential provider, channel, or account key does not match the completion route",
        ));
    }
    credential.require_fresh_access_token()?;
    Ok(())
}

pub(super) async fn read_completion_body(
    request_id: &str,
    start_sequence: u64,
    body_length: usize,
    session: &mut primerouter_trust::crypto::NoiseSession,
    frames: &mut CompletionFrames<'_>,
) -> AttestedWorkerResult<Vec<u8>> {
    observation::observe("request.receive_body", async {
        let mut body = Vec::with_capacity(body_length);
        let mut expected_sequence = start_sequence;
        let mut saw_end = false;
        while let Some(frame) = frames.next().await.transpose()? {
            if frame.request_id != request_id {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::CompletionBodyFrameRequestIdMismatch,
                    "read completion stream",
                    "completion body frame requestId does not match start frame",
                ));
            }
            if frame.sequence != expected_sequence {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::CompletionBodyFrameSequenceMismatch,
                    "read completion stream",
                    format!(
                        "completion body frame sequence mismatch: expected {expected_sequence}, got {}",
                        frame.sequence
                    ),
                ));
            }
            match frame.kind {
                RelayCompletionFrameKind::RequestBodyChunk => {
                    let chunk =
                        decrypt_completion_body_frame(session, frame)?.ok_or_else(|| {
                            AttestedWorkerError::runtime_message(
                                AttestedWorkerRuntimeStatus::CompletionBodyChunkDataMissing,
                                "read completion stream",
                                "completion body chunk did not contain data",
                            )
                        })?;
                    if body.len().saturating_add(chunk.len()) > body_length
                    {
                        return Err(AttestedWorkerError::runtime_message(
                            AttestedWorkerRuntimeStatus::CompletionRequestBodySizeExceeded,
                            "read completion stream",
                            "completion request body exceeds its authenticated declared length",
                        ));
                    }
                    body.extend_from_slice(&chunk);
                    expected_sequence = expected_sequence.saturating_add(1);
                }
                RelayCompletionFrameKind::RequestBodyEnd => {
                    if frame.payload.is_some() {
                        return Err(AttestedWorkerError::runtime_message(
                            AttestedWorkerRuntimeStatus::CompletionBodyEndPayloadPresent,
                            "read completion stream",
                            "completion body end frame must not contain payload",
                        ));
                    }
                    saw_end = true;
                    break;
                }
                _ => {
                    return Err(AttestedWorkerError::runtime_message(
                        AttestedWorkerRuntimeStatus::CompletionBodyFrameKindInvalid,
                        "read completion stream",
                        "unexpected completion frame kind while reading body",
                    ));
                }
            }
        }
        if !saw_end {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionBodyEndFrameMissing,
                "read completion stream",
                "completion body end frame is missing",
            ));
        }
        Ok(body)
    }).await
}

pub(super) fn ensure_stream_start_matches_completion(
    frame: &RelayCompletionFrame,
    completion: &mut CompletionRequest,
) -> AttestedWorkerResult<()> {
    if frame.request_id != completion.request_id().as_str() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionStartRequestIdMismatch,
            "validate completion stream start",
            "stream start request id does not match decrypted completion request",
        ));
    }
    if frame.llm_provider_code != completion.llm_provider_code().as_str() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionStartProviderMismatch,
            "validate completion stream start",
            "stream start provider does not match decrypted completion request",
        ));
    }
    if frame.model != completion.model().as_str() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionStartModelMismatch,
            "validate completion stream start",
            "stream start model does not match decrypted completion request",
        ));
    }
    if completion.inbound_operation()
        == crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint::OpenAiFiles
        && frame.reasoning_policy_json.trim().is_empty()
    {
        completion.reasoning_effort = frame.reasoning_effort.to_ascii_lowercase();
        completion.reasoning_policy_sha256 = None;
        completion.reasoning_policy_json.clear();
        completion.selected_reasoning_source_key = frame.selected_reasoning_source_key.clone();
        completion.parsed_reasoning_policy = None;
        return Ok(());
    }
    let (policy_hash, parsed_policy) = validate_and_parse_reasoning_effort(frame, completion)?;
    if !frame.moderation_session_key.is_empty()
        && (frame.moderation_session_key.len() != 64
            || !frame
                .moderation_session_key
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ModerationSessionKeyInvalid,
            "validate completion stream start",
            "moderation session key is not a lowercase SHA-256 digest",
        ));
    }
    // This is the resolved target selection, attached only after the original
    // source parameters and Relay snapshot have independently matched.
    completion.reasoning_effort = frame.reasoning_effort.to_ascii_lowercase();
    completion.reasoning_policy_sha256 = Some(policy_hash);
    completion.reasoning_policy_json = frame.reasoning_policy_json.clone();
    completion.selected_reasoning_source_key = frame.selected_reasoning_source_key.clone();
    completion.parsed_reasoning_policy = Some(parsed_policy);
    Ok(())
}

pub(super) fn validate_requested_reasoning_effort(
    frame: &RelayCompletionFrame,
    completion: &CompletionRequest,
) -> AttestedWorkerResult<String> {
    validate_and_parse_reasoning_effort(frame, completion).map(|(hash, _)| hash)
}

fn validate_and_parse_reasoning_effort(
    frame: &RelayCompletionFrame,
    completion: &CompletionRequest,
) -> AttestedWorkerResult<(String, crate::domain::reasoning_policy::ReasoningPolicy)> {
    let original = crate::domain::completion_ingress::original_completion_intent(completion)?;
    if original
        .model
        .as_deref()
        .is_some_and(|model| model != completion.model().as_str())
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionStartModelMismatch,
            "validate original completion model",
            "decrypted body model does not match the exact Relay-bound model",
        ));
    }
    let requested = original.effort;
    let actual = requested.map(|effort| effort.as_str());
    let expected = frame.requested_reasoning_effort.trim();
    let matches = match actual {
        Some(actual) => actual.eq_ignore_ascii_case(expected),
        None => expected.is_empty(),
    };
    if !matches {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionReasoningEffortMismatch,
            "validate completion route binding",
            "decrypted reasoning effort does not match the Relay-bound requested effort",
        ));
    }
    let mismatch = |message: String| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionReasoningEffortMismatch,
            "validate reasoning policy snapshot",
            message,
        )
    };
    let snapshot = if frame.reasoning_policy_json == completion.reasoning_policy_json
        && let Some(parsed) = completion.parsed_reasoning_policy.as_ref()
    {
        parsed.clone()
    } else {
        crate::domain::reasoning_policy::ReasoningPolicy::parse(&frame.reasoning_policy_json)
            .map_err(mismatch)?
    };
    let policy = snapshot
        .for_source(
            &frame.selected_reasoning_source_key,
            frame.selected_llm_provider_channel_code.trim(),
        )
        .map_err(mismatch)?;
    policy
        .validate_original_intent(&original.reasoning)
        .map_err(mismatch)?;
    let protocol = match completion.inbound_operation() {
        crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint::ClaudeMessages => {
            crate::domain::reasoning_policy::ReasoningPolicyProtocol::Claude
        }
        crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint::GoogleGenerateContent
        | crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint::GoogleStreamGenerateContent
        | crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint::GoogleInteractions
        | crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint::GoogleModels => {
            crate::domain::reasoning_policy::ReasoningPolicyProtocol::Google
        }
        _ => crate::domain::reasoning_policy::ReasoningPolicyProtocol::OpenAi,
    };
    let effective = policy.resolve(requested).map_err(mismatch)?;
    let effort_matches = effective.eq_ignore_ascii_case(&frame.reasoning_effort)
        || (frame.kind == crate::domain::relay_protocol::RelayCompletionFrameKind::AccountRetry
            && frame.reasoning_effort.is_empty())
        || (policy.is_passthrough()
            && (frame.reasoning_effort.is_empty()
                || frame.reasoning_effort.eq_ignore_ascii_case("PASSTHROUGH")
                || frame.reasoning_effort.eq_ignore_ascii_case("default")));
    let source_protocol_matches = policy.source_protocol == protocol
        || (policy.is_passthrough()
            && matches!(
                policy.source_protocol,
                crate::domain::reasoning_policy::ReasoningPolicyProtocol::Passthrough
                    | crate::domain::reasoning_policy::ReasoningPolicyProtocol::Custom
                    | crate::domain::reasoning_policy::ReasoningPolicyProtocol::OpenAi
                    | crate::domain::reasoning_policy::ReasoningPolicyProtocol::Google
            ));
    if policy.provider_code != completion.llm_provider_code().as_str()
        || policy.model != completion.model().as_str()
        || !source_protocol_matches
        || !effort_matches
    {
        return Err(mismatch(
            "reasoning snapshot scope/effective effort does not match request binding".to_string(),
        ));
    }
    use sha2::Digest;
    let hash = sha2::Sha256::digest(frame.reasoning_policy_json.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((hash, snapshot))
}
