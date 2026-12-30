use crate::application::config::AttestedWorkerConfig;
use crate::domain::error::{AttestedWorkerError, AttestedWorkerRuntimeStatus};
use crate::ports::moderation::{
    ModerationResultCommand, ModerationResultFuture, ModerationResultReporter,
};
use primerouter_error_contract::ErrorCause;
use primerouter_proto::attested_worker_coordinator::ModerationResultReportRequest;
use sha2::{Digest, Sha256};
use tonic::transport::Channel;

use super::coordinator::{coordinator_client, coordinator_request};

pub(crate) struct RelayModerationResultReporter {
    config: AttestedWorkerConfig,
    relay_channel: Channel,
    signer: crate::domain::enclave_attested_worker::EnclaveAttestedWorker,
}

impl RelayModerationResultReporter {
    pub(crate) fn new(
        config: AttestedWorkerConfig,
        relay_channel: Channel,
        signer: crate::domain::enclave_attested_worker::EnclaveAttestedWorker,
    ) -> Self {
        Self {
            config,
            relay_channel,
            signer,
        }
    }

    pub(crate) async fn deliver(
        &self,
        request: ModerationResultReportRequest,
    ) -> crate::domain::error::AttestedWorkerResult<()> {
        let asynchronous = request.execution_mode
            == crate::domain::moderation_config::ModerationReportExecutionMode::Async.as_str();
        let policy = crate::domain::worker_runtime_policy::current()?;
        let mut delay_ms = policy.document.retry.upstream_signal_initial_delay_ms;
        loop {
            let policy = crate::domain::worker_runtime_policy::current()?;
            let mut rpc = coordinator_request(&self.config, request.clone())
                .map_err(|error| report_error(ErrorCause::source(error)))?;
            rpc.set_timeout(std::time::Duration::from_millis(
                policy.document.rpc.moderation_result_timeout_ms,
            ));
            match coordinator_client(&self.relay_channel)
                .report_moderation_result(rpc)
                .await
            {
                Ok(_) => return Ok(()),
                Err(error) if asynchronous && retryable_report_status(error.code()) => {}
                Err(error) => return Err(report_error(ErrorCause::source(error))),
            }
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            delay_ms = delay_ms
                .saturating_mul(2)
                .min(policy.document.retry.upstream_signal_max_delay_ms);
        }
    }
}

impl ModerationResultReporter for RelayModerationResultReporter {
    fn report_moderation_result<'a>(
        &'a self,
        command: ModerationResultCommand,
    ) -> ModerationResultFuture<'a> {
        Box::pin(crate::application::observation::observe(
            "sync.moderation_report",
            async move {
                let issued_at = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|error| report_error(ErrorCause::source(error)))?
                    .as_millis();
                let payload = serde_json::json!({
                    "schema": primerouter_trust::MODERATION_RECEIPT_SCHEMA,
                    "requestId": command.request_id, "executionId": command.execution_id,
                    "attestedWorkerId": self.config.attested_worker_id,
                    "workerIncarnationId": self.config.worker_incarnation_id,
                    "usageSigningPublicKeyB64": self.signer.usage_signing_public_key_b64(),
                    "issuedAtUnixMillis": u64::try_from(issued_at).unwrap_or(u64::MAX),
                    "policyVersion": command.policy_version, "profileKey": command.profile_key,
                    "moderationDecisionId": command.moderation_decision_id,
                    "moderationModel": command.moderation_model,
                    "moderationAccountId": command.moderation_account_id,
                    "executionMode": command.execution_mode.as_str(),
                    "executionStatus": command.execution_status.as_str(),
                    "decisionSource": command.decision_source.as_str(),
                    "upstreamSignalRuleId": command.upstream_signal_rule_id,
                    "action": command.action.as_str(), "violated": command.violated,
                    "category": command.category, "confidence": command.confidence,
                    "reasonSha256": receipt_sha256(command.reason.as_deref().unwrap_or_default()),
                    "evidenceTextSha256": receipt_sha256(command.evidence_text.as_deref().unwrap_or_default()),
                    "evidenceSha256": command.evidence_sha256,
                    "classifications": command.classifications.iter().map(|item| serde_json::json!({
                        "category": item.category, "confidence": item.confidence,
                        "reasonSha256": receipt_sha256(&item.reason)
                    })).collect::<Vec<_>>(),
                    "cacheHit": command.cache_hit, "modelCallCount": command.model_call_count,
                    "errorCode": command.error_code, "actualCallsJson": command.actual_calls_json
                });
                let signed = self.signer.sign_moderation_receipt(&payload)?;
                let moderation_receipt_json = serde_json::to_string(&signed)
                    .map_err(|error| report_error(ErrorCause::source(error)))?;
                let request = ModerationResultReportRequest {
                moderation_receipt_json,
                classifications: command
                    .classifications
                    .into_iter()
                    .map(|item| {
                        primerouter_proto::attested_worker_coordinator::ModerationClassification {
                            category: item.category,
                            confidence: item.confidence,
                            reason: item.reason,
                        }
                    })
                    .collect(),
                actual_calls_json: command.actual_calls_json,
                moderation_decision_id: command.moderation_decision_id,
                upstream_signal_rule_id: command.upstream_signal_rule_id,
                execution_mode: command.execution_mode.as_str().to_string(),
                worker_incarnation_id: self.config.worker_incarnation_id.clone(),
                request_id: command.request_id,
                execution_id: command.execution_id,
                policy_version: command.policy_version,
                profile_key: command.profile_key,
                moderation_account_id: command.moderation_account_id,
                moderation_model: command.moderation_model,
                execution_status: command.execution_status.as_str().to_string(),
                violated: command.violated,
                category: command.category.unwrap_or_default(),
                confidence: command.confidence.unwrap_or_default(),
                reason: command.reason.unwrap_or_default(),
                action: command.action.as_str().to_string(),
                evidence_text: command.evidence_text.unwrap_or_default(),
                decision_source: command.decision_source.as_str().to_string(),
                evidence_media_type: command.evidence_media_type,
                evidence_sha256: command.evidence_sha256.unwrap_or_default(),
                moderation_stage: command.moderation_stage,
                cache_hit: command.cache_hit,
                evidence_start_char: command
                    .evidence_start_char
                    .and_then(|value| u64::try_from(value).ok())
                    .unwrap_or_default(),
                evidence_end_char: command
                    .evidence_end_char
                    .and_then(|value| u64::try_from(value).ok())
                    .unwrap_or_default(),
                error_code: command.error_code.unwrap_or_default(),
                latency_millis: command.latency_millis,
                input_char_count: u64::try_from(command.input_char_count).unwrap_or(u64::MAX),
                chunk_count: u32::try_from(command.chunk_count).unwrap_or(u32::MAX),
                model_call_count: u32::try_from(command.model_call_count).unwrap_or(u32::MAX),
                cache_hit_count: u32::try_from(command.cache_hit_count).unwrap_or(u32::MAX),
                queue_wait_millis: command.queue_wait_millis,
                review_scope: command.review_scope,
                fallback_reason: command.fallback_reason.unwrap_or_default(),
                full_input_token_count: u64::try_from(command.full_input_token_count)
                    .unwrap_or(u64::MAX),
                target_token_count: u64::try_from(command.target_token_count).unwrap_or(u64::MAX),
                context_token_count: u64::try_from(command.context_token_count).unwrap_or(u64::MAX),
                reused_part_count: u32::try_from(command.reused_part_count).unwrap_or(u32::MAX),
            };
                self.deliver(request).await
            },
        ))
    }
}

fn retryable_report_status(code: tonic::Code) -> bool {
    matches!(
        code,
        tonic::Code::Unavailable
            | tonic::Code::DeadlineExceeded
            | tonic::Code::Cancelled
            | tonic::Code::Unknown
            | tonic::Code::Internal
            | tonic::Code::ResourceExhausted
            | tonic::Code::Aborted
    )
}

fn report_error(error: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(
        AttestedWorkerRuntimeStatus::ModerationResultReportFailed,
        "report moderation result",
        error,
    )
}

fn receipt_sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
