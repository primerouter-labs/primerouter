use super::framing::{
    completion_response_body_parts, completion_response_metadata_parts,
    send_completion_response_parts,
};
use super::outcome::completion_outcome;
use super::receipt::{send_completion_terminal_failure, sign_completion_snapshot};
use crate::application::observation;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::enclave_attested_worker::EnclaveAttestedWorker;
use crate::domain::error::{AttestedWorkerError, AttestedWorkerResult};
use crate::domain::relay_protocol::RelayCompletionChunk;
use crate::ports::completion::UpstreamCompletionStream;
use futures_util::StreamExt;
use primerouter_trust::{UsageReceiptLatencyMetrics, UsageReceiptOutcomeStatus};
use std::time::{Duration, Instant};
use tokio::{sync::mpsc, time::timeout};

pub(super) struct CompletionLatencyState {
    pub(super) attested_worker_processing_started_at: Instant,
    pub(super) upstream_started_at: Instant,
    pub(super) metrics: UsageReceiptLatencyMetrics,
}

pub(super) enum CompletionStreamResult {
    Completed,
    PreOutputFailure {
        error: AttestedWorkerError,
        latency: UsageReceiptLatencyMetrics,
    },
}

pub(super) async fn send_upstream_completion_stream(
    enclave_attested_worker: &EnclaveAttestedWorker,
    completion: &CompletionRequest,
    upstream_completion: UpstreamCompletionStream,
    verified_tier: String,
    session: &mut primerouter_trust::crypto::NoiseSession,
    mut latency: CompletionLatencyState,
    sender: mpsc::Sender<AttestedWorkerResult<RelayCompletionChunk>>,
) -> AttestedWorkerResult<CompletionStreamResult> {
    observation::observe("response.deliver_stream", async {
    let mut stream_observation = observation::StreamObservation::new("completion.stream");
    let facts_handle = upstream_completion.facts.clone();
    let delivery = upstream_completion.delivery.clone();
    let proxy_display_name = upstream_completion.proxy_display_name.clone();
    let transport = upstream_completion.transport.clone();
    let mut chunks = upstream_completion.chunks;
    let content_type = upstream_completion.content_type.clone();
    let response_headers = upstream_completion.response_headers.clone();
    let idle_timeout = completion_stream_idle_timeout(completion.request_characteristics());
    let mut sequence = 1_u64;
    let mut sent_metadata = false;
    let mut first_upstream_chunk_seen = false;
    let mut first_emit_recorded = false;
    loop {
        let mut terminal_failure = false;
        let next_chunk = tokio::select! {
            biased;
            _ = sender.closed() => {
                completion.observed_upstream.recorder().record_delivery_cancellation();
                crate::infrastructure::compat_session::on_http_turn_completed(
                    completion,
                    &facts_handle.snapshot(),
                    &latency.metrics,
                    latency.upstream_started_at,
                );
                stream_observation.finish(primerouter_core::observation::ObservationOutcome::Cancelled);
                observation::outcome(primerouter_core::observation::ObservationOutcome::Cancelled);
                return Ok(CompletionStreamResult::Completed);
            }
            chunk = timeout(idle_timeout, chunks.next()) => chunk,
        };
        let chunk = match next_chunk {
            Ok(Some(Ok(chunk))) => chunk,
            Ok(Some(Err(error))) if !sent_metadata => {
                observation::failure("upstream.read_stream", &error);
                stream_observation.event("error");
                stream_observation.finish(primerouter_core::observation::ObservationOutcome::Error);
                return Ok(CompletionStreamResult::PreOutputFailure {
                    error: with_observed_transport(error, transport.as_ref()),
                    latency: latency.metrics,
                });
            }
            Ok(Some(Err(error))) => {
                observation::failure("upstream.read_stream", &error);
                stream_observation.event("error");
                let bytes = delivery.fail(&error);
                terminal_failure = true;
                bytes::Bytes::from(bytes)
            }
            Ok(None) => break,
            Err(_) => {
                let reason = format!(
                    "upstream stream idle for {} seconds",
                    idle_timeout.as_secs()
                );
                let error = match proxy_display_name.as_ref() {
                    Some(proxy) => AttestedWorkerError::proxy_unavailable_message(proxy.clone(), reason),
                    None => AttestedWorkerError::upstream_response_failure_message(
                        crate::domain::error::AttestedWorkerRuntimeStatus::CompletionUpstreamStreamIdleTimedOut,
                        completion.llm_provider_code().clone(),
                        reason,
                    ),
                };
                observation::failure("upstream.read_stream", &error);
                completion.observed_upstream.transport_failure(&error);
                stream_observation.event("timeout");
                if !sent_metadata {
                    stream_observation.finish(primerouter_core::observation::ObservationOutcome::Error);
                    return Ok(CompletionStreamResult::PreOutputFailure {
                        error: with_observed_transport(error, transport.as_ref()),
                        latency: latency.metrics,
                    });
                }
                let bytes = delivery.fail(&error);
                terminal_failure = true;
                bytes::Bytes::from(bytes)
            }
        };
        if chunk.is_empty() {
            if terminal_failure {
                break;
            }
            continue;
        }
        if !first_upstream_chunk_seen {
            first_upstream_chunk_seen = true;
            observation::milestone("upstream.first_chunk", latency.upstream_started_at);
            latency
                .metrics
                .attested_worker_upstream_first_chunk_latency_millis =
                Some(elapsed_millis(latency.upstream_started_at));
        }
        if terminal_failure { stream_observation.event("error"); }
        else { stream_observation.received(chunk.len(), "data"); }
        let parts = if sent_metadata {
            completion_response_body_parts(&chunk)?
        } else {
            sent_metadata = true;
            let mut parts = completion_response_metadata_parts(
                content_type.as_ref(),
                response_headers.as_ref(),
            )?;
            parts.extend(completion_response_body_parts(&chunk)?);
            parts
        };
        let Some(next_sequence) = send_completion_response_parts(
            enclave_attested_worker,
            completion,
            sequence,
            parts,
            None,
            session,
            &sender,
            "encrypt streaming completion response",
        )
        .await?
        else {
            completion.observed_upstream.recorder().record_delivery_cancellation();
            crate::infrastructure::compat_session::on_http_turn_completed(
                completion,
                &facts_handle.snapshot(),
                &latency.metrics,
                latency.upstream_started_at,
            );
            stream_observation
                .finish(primerouter_core::observation::ObservationOutcome::Cancelled);
            observation::outcome(primerouter_core::observation::ObservationOutcome::Cancelled);
            return Ok(CompletionStreamResult::Completed);
        };
        stream_observation.sent(chunk.len());
        if !first_emit_recorded {
            first_emit_recorded = true;
            observation::milestone("downstream.first_delivery", latency.attested_worker_processing_started_at);
            latency
                .metrics
                .attested_worker_first_emit_chunk_latency_millis = Some(elapsed_millis(
                latency.attested_worker_processing_started_at,
            ));
        }
        sequence = next_sequence;
        if terminal_failure {
            break;
        }
    }
    if !sent_metadata {
        let parts =
            completion_response_metadata_parts(content_type.as_ref(), response_headers.as_ref())?;
        let Some(next_sequence) = send_completion_response_parts(
            enclave_attested_worker,
            completion,
            sequence,
            parts,
            None,
            session,
            &sender,
            "encrypt streaming completion metadata",
        )
        .await?
        else {
            completion.observed_upstream.recorder().record_delivery_cancellation();
            crate::infrastructure::compat_session::on_http_turn_completed(
                completion,
                &facts_handle.snapshot(),
                &latency.metrics,
                latency.upstream_started_at,
            );
            stream_observation
                .finish(primerouter_core::observation::ObservationOutcome::Cancelled);
            observation::outcome(primerouter_core::observation::ObservationOutcome::Cancelled);
            return Ok(CompletionStreamResult::Completed);
        };
        stream_observation.sent(0);
        if !first_emit_recorded {
            latency
                .metrics
                .attested_worker_first_emit_chunk_latency_millis = Some(elapsed_millis(
                latency.attested_worker_processing_started_at,
            ));
        }
        sequence = next_sequence;
    }
    let facts = facts_handle.snapshot();
    crate::infrastructure::compat_session::on_http_turn_completed(
        completion,
        &facts,
        &latency.metrics,
        latency.upstream_started_at,
    );
    let outcome = completion_outcome(facts.receipt_outcome());
    let stream_result = if outcome.status == UsageReceiptOutcomeStatus::Completed {
        primerouter_core::observation::ObservationOutcome::Success
    } else {
        primerouter_core::observation::ObservationOutcome::Error
    };
    if outcome.status != UsageReceiptOutcomeStatus::Completed
        && let Some(failure) = facts.terminal_failure()
    {
        send_completion_terminal_failure(completion, failure, &sender).await?;
    }
    let receipt_json = sign_completion_snapshot(
        enclave_attested_worker,
        completion,
        &facts,
        &verified_tier,
        Some(latency.metrics),
        transport,
    )?;
    let _ = send_completion_response_parts(
        enclave_attested_worker,
        completion,
        sequence,
        Vec::new(),
        Some(receipt_json),
        session,
        &sender,
        "encrypt streaming completion receipt",
    )
    .await?;
    let result = if sender.is_closed() {
        primerouter_core::observation::ObservationOutcome::Cancelled
    } else {
        stream_result
    };
    stream_observation.finish(result);
    observation::outcome(result);
    Ok(CompletionStreamResult::Completed)

}).await
}

fn with_observed_transport(
    error: AttestedWorkerError,
    transport: Option<&primerouter_trust::UsageReceiptTransport>,
) -> AttestedWorkerError {
    match transport {
        Some(transport) => error.with_observed_transport(transport.clone()),
        None => error,
    }
}

pub(crate) fn completion_stream_idle_timeout(
    request_characteristics: &[crate::domain::enclave_attested_worker::AttestedWorkerRequestCharacteristic],
) -> Duration {
    let policy = crate::domain::worker_runtime_policy::current()
        .expect("Worker runtime policy must be installed before serving completions");
    if request_characteristics.contains(
        &crate::domain::enclave_attested_worker::AttestedWorkerRequestCharacteristic::ImageGeneration,
    ) {
        Duration::from_millis(policy.document.upstream.image_stream_idle_timeout_ms)
    } else {
        Duration::from_millis(policy.document.upstream.text_stream_idle_timeout_ms)
    }
}

pub(super) fn elapsed_millis(started_at: Instant) -> u64 {
    started_at.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}
