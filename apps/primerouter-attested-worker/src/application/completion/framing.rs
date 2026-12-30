use crate::application::observation;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::enclave_attested_worker::EnclaveAttestedWorker;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::relay_protocol::{
    RelayCompletionChunk, RelayCompletionPayload, RelayCompletionPayloadPart,
    RelayCompletionPayloadPartKind,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use primerouter_trust::crypto::MAX_NOISE_PLAINTEXT_BYTES;
use std::collections::BTreeMap;
use tokio::sync::mpsc;

pub(crate) async fn send_completion_response_parts(
    enclave_attested_worker: &EnclaveAttestedWorker,
    completion: &CompletionRequest,
    mut sequence: u64,
    parts: Vec<RelayCompletionPayloadPart>,
    usage_receipt_json: Option<String>,
    session: &mut primerouter_trust::crypto::NoiseSession,
    sender: &mpsc::Sender<AttestedWorkerResult<RelayCompletionChunk>>,
    operation: &'static str,
) -> AttestedWorkerResult<Option<u64>> {
    observation::measure("response.encrypt_queue", async {
    let request_id = completion.request_id();
    let carries_receipt = usage_receipt_json.is_some();
    let directory_mapping =
        crate::domain::completion_pipeline::agent_directory_mapping(completion)?;
    let payload_len = |parts: &[RelayCompletionPayloadPart]| {
        let payload = RelayCompletionPayload {
            parts: parts.to_vec(),
            directory_mapping: directory_mapping.clone(),
            directory_mapping_version:
                primerouter_compat_contract::agent::AGENT_DIRECTORY_MAPPING_VERSION,
        };
        primerouter_trust::crypto::json_plaintext_len(&payload).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::CompletionResponseMeasurementFailed,
                "measure mapped response frame",
                error,
            )
        })
    };
    let mut current = Vec::new();
    for part in parts {
        if payload_len(std::slice::from_ref(&part))? > MAX_NOISE_PLAINTEXT_BYTES {
            return Err(AttestedWorkerError::runtime_message(
                crate::domain::error::AttestedWorkerRuntimeStatus::CompletionResponseFragmentTooLarge,
                "split streaming completion response",
                format!(
                    "completion response fragment exceeds Noise plaintext limit of {MAX_NOISE_PLAINTEXT_BYTES} bytes"
                ),
            ));
        }
        let mut candidate = current.clone();
        candidate.push(part.clone());
        if payload_len(&candidate)? > MAX_NOISE_PLAINTEXT_BYTES && !current.is_empty() {
            let relay_chunk = observation::measure_sync("response.encrypt", || { enclave_attested_worker
                .encrypt_completion_parts(request_id.to_string(), sequence, current, None, directory_mapping.clone(), session)
                .map_err(|error| {
                    AttestedWorkerError::runtime(
                        crate::domain::error::AttestedWorkerRuntimeStatus::CompletionPayloadEncryptionFailed,
                        operation,
                        error,
                    )
                }) })?;
            sequence = sequence.saturating_add(1);
            let ciphertext_bytes = relay_chunk.payload.as_ref().map(|p| p.message.len()).unwrap_or(0);
        let mut queue = observation::Activity::measured("downstream.encrypted_queue");
            if sender.send(Ok(relay_chunk)).await.is_err() {
                queue.finish(primerouter_core::observation::ObservationOutcome::Cancelled);
                return Ok(None);
            }
            queue.finish(primerouter_core::observation::ObservationOutcome::Success);
            observation::bytes("downstream_ciphertext", ciphertext_bytes);
            current = vec![part];
        } else {
            current = candidate;
        }
    }

    if !current.is_empty() || usage_receipt_json.is_some() {
        let receipt_sequence = sequence;
        let relay_chunk = observation::measure_sync("response.encrypt", || { enclave_attested_worker
            .encrypt_completion_parts(
                request_id.to_string(),
                sequence,
                current,
                usage_receipt_json,
                directory_mapping.clone(),
                session,
            )
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    crate::domain::error::AttestedWorkerRuntimeStatus::CompletionPayloadEncryptionFailed,
                    operation,
                    error,
                )
            }) })?;
        sequence = sequence.saturating_add(1);
        let ciphertext_bytes = relay_chunk.payload.as_ref().map(|p| p.message.len()).unwrap_or(0);
        let mut queue = observation::Activity::measured("downstream.encrypted_queue");
        if sender.send(Ok(relay_chunk)).await.is_err() {
            queue.finish(primerouter_core::observation::ObservationOutcome::Cancelled);
            if carries_receipt {
                tracing::warn!(name: "worker.observation", target: observation::TARGET,
                    observation = "receipt", stage = "response.deliver_receipt", state = "channel_closed",
                    request.id = request_id.as_str(), "Relay response channel closed before receipt enqueue");
            }
            return Ok(None);
        }
        queue.finish(primerouter_core::observation::ObservationOutcome::Success);
        observation::bytes("downstream_ciphertext", ciphertext_bytes);
        if carries_receipt {
            tracing::info!(name: "worker.observation", target: observation::TARGET,
                observation = "receipt", stage = "response.deliver_receipt", state = "queued",
                request.id = request_id.as_str(), sequence = receipt_sequence,
                "Usage receipt enqueued for Relay delivery");
        }
    }
    Ok(Some(sequence))

}).await
}

pub(crate) fn completion_response_metadata_parts(
    content_type: Option<&String>,
    response_headers: Option<&BTreeMap<String, String>>,
) -> AttestedWorkerResult<Vec<RelayCompletionPayloadPart>> {
    let mut parts = Vec::new();
    if let Some(content_type) = content_type {
        parts.extend(completion_response_part_chunks(
            RelayCompletionPayloadPartKind::ContentType,
            None,
            content_type.as_bytes(),
        )?);
    }
    if let Some(headers) = response_headers {
        for (index, (name, value)) in headers.iter().enumerate() {
            let header_index = u32::try_from(index).map_err(|_| {
                AttestedWorkerError::runtime_message(
                    crate::domain::error::AttestedWorkerRuntimeStatus::CompletionHeaderCountOverflow,
                    "split streaming completion response metadata",
                    "completion response header count exceeds supported range",
                )
            })?;
            parts.extend(completion_response_part_chunks(
                RelayCompletionPayloadPartKind::HeaderName,
                Some(header_index),
                name.as_bytes(),
            )?);
            parts.extend(completion_response_part_chunks(
                RelayCompletionPayloadPartKind::HeaderValue,
                Some(header_index),
                value.as_bytes(),
            )?);
        }
    }
    parts.push(RelayCompletionPayloadPart {
        kind: RelayCompletionPayloadPartKind::MetadataEnd,
        header_index: None,
        data_b64: String::new(),
    });
    Ok(parts)
}

pub(crate) fn completion_response_body_parts(
    chunk: &[u8],
) -> AttestedWorkerResult<Vec<RelayCompletionPayloadPart>> {
    completion_response_part_chunks(RelayCompletionPayloadPartKind::Body, None, chunk)
}

fn completion_response_part_chunks(
    kind: RelayCompletionPayloadPartKind,
    header_index: Option<u32>,
    data: &[u8],
) -> AttestedWorkerResult<Vec<RelayCompletionPayloadPart>> {
    if data.is_empty() {
        return Ok(vec![RelayCompletionPayloadPart {
            kind,
            header_index,
            data_b64: String::new(),
        }]);
    }
    let max_raw_bytes = completion_response_max_fragment_raw_len(kind, header_index)?;
    let mut parts = Vec::with_capacity(data.len().div_ceil(max_raw_bytes));
    for chunk in data.chunks(max_raw_bytes) {
        parts.push(RelayCompletionPayloadPart {
            kind,
            header_index,
            data_b64: STANDARD.encode(chunk),
        });
    }
    Ok(parts)
}

fn completion_response_max_fragment_raw_len(
    kind: RelayCompletionPayloadPartKind,
    header_index: Option<u32>,
) -> AttestedWorkerResult<usize> {
    // Base64 output uses only ASCII [A-Za-z0-9+/=], none of which require JSON escaping,
    // so the serialized JSON byte length is `empty_envelope_len + data_b64.len()`.
    let empty_part = RelayCompletionPayloadPart {
        kind,
        header_index,
        data_b64: String::new(),
    };
    let empty_envelope_len = completion_response_payload_parts_plaintext_len(&[empty_part])?;
    let budget = MAX_NOISE_PLAINTEXT_BYTES.saturating_sub(4096);
    let max_b64_bytes = budget.saturating_sub(empty_envelope_len);
    let max_raw_bytes = (max_b64_bytes / 4) * 3;
    if max_raw_bytes == 0 {
        return Err(AttestedWorkerError::runtime_message(
            crate::domain::error::AttestedWorkerRuntimeStatus::CompletionResponseFragmentTooLarge,
            "split streaming completion response fragment",
            format!(
                "completion response fragment envelope exceeds Noise plaintext limit of {MAX_NOISE_PLAINTEXT_BYTES} bytes"
            ),
        ));
    }
    Ok(max_raw_bytes)
}

pub(crate) fn completion_response_payload_parts_plaintext_len(
    parts: &[RelayCompletionPayloadPart],
) -> AttestedWorkerResult<usize> {
    let payload = RelayCompletionPayload {
        parts: parts.to_vec(),
        directory_mapping: None,
        directory_mapping_version:
            primerouter_compat_contract::agent::AGENT_DIRECTORY_MAPPING_VERSION,
    };
    primerouter_trust::crypto::json_plaintext_len(&payload).map_err(|error| {
        AttestedWorkerError::runtime(
            crate::domain::error::AttestedWorkerRuntimeStatus::CompletionResponseMeasurementFailed,
            "measure streaming completion response",
            error,
        )
    })
}
