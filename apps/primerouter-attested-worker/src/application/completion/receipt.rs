use super::framing::{completion_response_metadata_parts, send_completion_response_parts};
use super::outcome::{completion_outcome, receipt_outcome_for_signature};
use crate::application::observation;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::enclave_attested_worker::EnclaveAttestedWorker;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{
    ErrorClassifier, MAX_AUDIT_UPSTREAM_BODY_BYTES, UpstreamFailureDecision, truncate_utf8_bytes,
};
use crate::domain::relay_protocol::RelayCompletionChunk;
use crate::domain::upstream_facts::UpstreamFactsSnapshot;
use primerouter_trust::{UsageReceiptLatencyMetrics, UsageReceiptTransport};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;

// Read the old attempt's facts without consuming them: Relay may still decline
// retry and the terminal delivery path must retain the same observed measurements.
pub(super) fn sign_completion_failure_receipt_json(
    enclave_attested_worker: &EnclaveAttestedWorker,
    completion: &CompletionRequest,
    verified_tier: &str,
    error: &AttestedWorkerError,
    latency: UsageReceiptLatencyMetrics,
) -> AttestedWorkerResult<String> {
    completion
        .observed_upstream
        .recorder()
        .record_delivery_failure(error, false, None);
    let facts = completion.observed_upstream.facts().snapshot();
    sign_completion_snapshot(
        enclave_attested_worker,
        completion,
        &facts,
        verified_tier,
        Some(latency),
        error.observed_transport().cloned(),
    )
}

pub(super) async fn send_completion_failure_receipt(
    enclave_attested_worker: &EnclaveAttestedWorker,
    completion: &CompletionRequest,
    verified_tier: &str,
    error: &AttestedWorkerError,
    latency: UsageReceiptLatencyMetrics,
    session: &mut primerouter_trust::crypto::NoiseSession,
    sender: &mpsc::Sender<AttestedWorkerResult<RelayCompletionChunk>>,
) -> AttestedWorkerResult<()> {
    observation::observe("receipt.failure", async {
        completion
            .observed_upstream
            .recorder()
            .record_delivery_failure(error, false, None);
        let facts = completion.observed_upstream.facts().snapshot();
        let mut decision = facts
            .terminal_failure()
            .unwrap_or_else(|| ErrorClassifier::classify_worker_error(error));
        let internal_diagnostic = error.internal_diagnostic();
        if decision.diagnostic.is_empty() && !internal_diagnostic.is_empty() {
            decision.diagnostic =
                truncate_utf8_bytes(&internal_diagnostic, MAX_AUDIT_UPSTREAM_BODY_BYTES);
        }
        send_completion_terminal_failure(completion, decision, sender).await?;
        let receipt_json = sign_completion_snapshot(
            enclave_attested_worker,
            completion,
            &facts,
            verified_tier,
            Some(latency),
            error.observed_transport().cloned(),
        )?;
        let _ = send_completion_response_parts(
            enclave_attested_worker,
            completion,
            1,
            completion_response_metadata_parts(None, None)?,
            Some(receipt_json),
            session,
            sender,
            "encrypt completion failure receipt",
        )
        .await?;
        Ok(())
    })
    .await
}

pub(super) async fn send_completion_terminal_failure(
    completion: &CompletionRequest,
    failure: UpstreamFailureDecision,
    sender: &mpsc::Sender<AttestedWorkerResult<RelayCompletionChunk>>,
) -> AttestedWorkerResult<()> {
    sender
        .send(Ok(RelayCompletionChunk {
            request_id: completion.request_id().clone(),
            sequence: 0,
            noise_handshake_b64: String::new(),
            payload: None,
            usage_receipt_json: None,
            account_failure: None,
            terminal_failure: Some(failure),
        }))
        .await
        .map_err(|_| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionRetryRequestWriteFailed,
                "send completion terminal failure",
                "relay stream closed",
            )
        })?;
    Ok(())
}

/// Sign one coherent snapshot from the existing account attempt or realtime turn.
/// Delivery adapters supply timing/transport; converted content supplies no facts.
pub(crate) fn sign_completion_snapshot(
    enclave_attested_worker: &EnclaveAttestedWorker,
    completion: &CompletionRequest,
    facts: &UpstreamFactsSnapshot,
    verified_tier: &str,
    latency: Option<UsageReceiptLatencyMetrics>,
    transport: Option<UsageReceiptTransport>,
) -> AttestedWorkerResult<String> {
    let transport = facts.transport().cloned().or(transport);
    let outcome = receipt_outcome_for_signature(completion_outcome(facts.receipt_outcome()));
    observation::observe_sync("receipt.sign", || {
        tracing::info!(name: "worker.observation", target: observation::TARGET,
            observation = "upstream_result", stage = "receipt.sign",
            request.id = completion.request_id().as_str(), provider = completion.llm_provider_code().as_str(),
            model = completion.model().as_str(), response_model = facts.response_model(),
            service_tier = facts.service_tier(), speed = facts.speed(), upstream_outcome = ?outcome.status,
            result = match outcome.status {
                primerouter_trust::UsageReceiptOutcomeStatus::Completed => "success",
                primerouter_trust::UsageReceiptOutcomeStatus::Cancelled => "cancelled",
                _ => "error",
            },
            error_code = outcome.error_code.as_deref(), message = outcome.message.as_deref(),
            upstream_status_code = outcome.upstream_status_code.map(u64::from),
            upstream_error_code = outcome.upstream_error_code.as_deref(),
            terminal_event = outcome.terminal_event.as_deref(),
            usage_observed = facts.upstream_usage().is_some(),
            latency = %serde_json::json!(latency), transport = %serde_json::json!(transport),
            "Observed upstream result before receipt signing");
        let result = enclave_attested_worker.sign_completion_usage_receipt_json(
            completion,
            facts.usage(),
            unix_now(),
            latency,
            transport,
            Some(verified_tier.to_string()),
            facts.service_tier().map(str::to_string),
            facts.speed().map(str::to_string),
            outcome,
            facts.response_model().map(str::to_string),
            facts.cpa_binary_sha256().map(str::to_owned),
        );
        if result.is_ok() {
            tracing::info!(name: "worker.observation", target: observation::TARGET,
                observation = "receipt", stage = "receipt.sign", state = "signed",
                request.id = completion.request_id().as_str(), "Usage receipt signed");
        }
        result
    })
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}
