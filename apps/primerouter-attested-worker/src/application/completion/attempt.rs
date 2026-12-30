use super::delivery::{
    CompletionLatencyState, CompletionStreamResult, elapsed_millis, send_upstream_completion_stream,
};
use super::policy::require_input_within_selected_limit;
use super::receipt::{send_completion_failure_receipt, sign_completion_failure_receipt_json};
use super::retry::{
    CompletionRetryDecision, SelectedCompletionRoute, completion_retry_failure_signal,
    send_account_failure_and_apply_retry,
};
use super::status::report_completion_rate_limits;
use crate::application::observation;
use crate::domain::completion_pipeline::BoundCompletionRequest;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::{PartnerCredentialFence, StoredPartnerCredential};
use crate::domain::enclave_attested_worker::EnclaveAttestedWorker;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::relay_protocol::{
    ModerationExecutionMode, RelayCompletionChunk, RelayCompletionFrame,
};
use crate::ports::account_status::SharedPartnerLlmAccountStatusReporter;
use crate::ports::completion::{SharedCompletionUpstreamPort, UpstreamCompletionStream};
use crate::ports::credential::{PartnerCredentialRepository, SharedPartnerCredentialRepository};
use crate::ports::moderation::SharedModerationResultReporter;
use primerouter_trust::UsageReceiptLatencyMetrics;
use std::time::Instant;
use tokio::sync::mpsc;
use tracing::Instrument;

pub(super) async fn stream_request_response(
    enclave_attested_worker: &EnclaveAttestedWorker,
    partner_credentials: SharedPartnerCredentialRepository,
    upstream: SharedCompletionUpstreamPort,
    moderation_reporter: SharedModerationResultReporter,
    status_reporter: SharedPartnerLlmAccountStatusReporter,
    bound: BoundCompletionRequest,
    mut session: primerouter_trust::crypto::NoiseSession,
    mut selection: SelectedCompletionRoute,
    moderation_session_key: String,
    estimated_input_tokens: usize,
    mut retry_receiver: mpsc::Receiver<RelayCompletionFrame>,
    attested_worker_processing_started_at: Instant,
    sender: mpsc::Sender<AttestedWorkerResult<RelayCompletionChunk>>,
) -> AttestedWorkerResult<()> {
    // Retain the authenticated source for actual retries without carrying compiled
    // outbound wire state or Attempt 1's CPA flag across attempts.
    let mut envelope = bound.request().clone();
    envelope.compiled_request = None;
    envelope.response_plan = None;
    envelope.selected_cpa_channel = false;
    let completion = &envelope;
    let mut pending_bound = Some(bound);
    let mut account_retry_count = 0_u32;
    let mut moderated_routes = std::collections::HashSet::new();
    let mut tls_handshake_retried_accounts = std::collections::HashSet::new();
    let mut attempt_ordinal = 0_u64;
    let mut tls_retry_observation = None;
    loop {
        let retained_tls_observation = tls_retry_observation.take();
        attempt_ordinal = attempt_ordinal.saturating_add(1);
        observation::route(
            completion.llm_provider_code(),
            completion.model(),
            &selection.channel_code,
            &selection.account_key,
            &selection.fence,
            &selection.upstream_route,
        );
        let mut attempt_observation = observation::begin_attempt(attempt_ordinal);
        crate::application::upstream_signal::require_policy_version(
            selection.moderation_policy_version,
        )?;
        require_input_within_selected_limit(
            estimated_input_tokens,
            selection.max_input_tokens,
            completion.inbound_operation(),
        )?;
        let credential_result = selected_completion_credential(
            partner_credentials.as_ref(),
            completion,
            &selection.channel_code,
            &selection.account_key,
            &selection.fence,
        );
        let credential = match credential_result {
            Ok(credential) => credential,
            Err(error) => {
                let signal = completion_retry_failure_signal(&error);
                match send_account_failure_and_apply_retry(
                    completion,
                    signal.as_ref(),
                    &error,
                    None,
                    &sender,
                    &mut retry_receiver,
                    &moderation_session_key,
                    &mut selection,
                )
                .await?
                {
                    CompletionRetryDecision::Retry => {
                        observation::retry("relay_selected", attempt_ordinal);
                        attempt_observation.finish(observation::ActivityOutcome::Retry);
                        account_retry_count += 1;
                        continue;
                    }
                    CompletionRetryDecision::NotRequested => {
                        attempt_observation.finish(primerouter_core::observation::ObservationOutcome::Error);
                        return Err(error);
                    }
                    CompletionRetryDecision::Terminal(error) => {
                        attempt_observation.finish(primerouter_core::observation::ObservationOutcome::Error);
                        return Err(error);
                    }
                }
            }
        };
        let selected_cpa_channel = crate::domain::cpa::is_cpa_channel(&selection.channel_code);
        let bound = match pending_bound.take() {
            Some(bound) if bound.request().selected_cpa_channel == selected_cpa_channel => bound,
            _ => {
                let mut attempt_envelope = envelope.clone();
                attempt_envelope.selected_cpa_channel = selected_cpa_channel;
                attempt_envelope.request_fingerprint = selection.request_fingerprint.clone();
                BoundCompletionRequest::new(upstream.bind_public_request(attempt_envelope)?)?
            }
        };
        let moderation_key = (
            selection.moderation_policy_version,
            selection.moderation_decision_id.clone(),
            selection.moderation_threshold_scheme_id.clone(),
            selection.channel_code.clone(),
            selection.moderation_execution_mode,
        );
        if selection.moderation_execution_mode != ModerationExecutionMode::Disabled
            && !moderated_routes.contains(&moderation_key)
        {
            crate::application::moderation::moderate_completion(
                partner_credentials.clone(),
                upstream.clone(),
                moderation_reporter.clone(),
                bound.request(),
                &selection.channel_code,
                selection.moderation_execution_mode,
                selection.moderation_policy_version,
                &selection.moderation_decision_id,
                &selection.moderation_threshold_scheme_id,
                (!moderation_session_key.is_empty()).then_some(moderation_session_key.as_str()),
            )
            .await?;
            moderated_routes.insert(moderation_key);
        }
        let moderated = bound.after_moderation();
        let mut operation_request = completion.clone();
        operation_request.selected_reasoning_source_key = selection.reasoning_source_key.clone();
        operation_request.selected_cpa_channel = selected_cpa_channel;
        operation_request.request_fingerprint = selection.request_fingerprint.clone();
        let upstream_operation =
            upstream.resolve_upstream_operation(&credential, &operation_request)?;
        let mut attempt = moderated.attempt(
            &credential,
            upstream_operation,
            selection.request_fingerprint.clone(),
            account_retry_count != 0,
            &selection.reasoning_source_key,
        )?;
        if let Some(observation) = retained_tls_observation {
            attempt = attempt.with_upstream_observation(observation);
        }
        let attempt = upstream.prepare_attempt(attempt).await?;
        let prepared_at = Instant::now();
        let mut attempt_completion = attempt.request().clone();
        let platform_snapshot = upstream.fingerprint_platform_snapshot(&attempt_completion);
        if let Some(context) = attempt_completion.request_fingerprint.as_mut() {
            context.observed_platforms = Some(platform_snapshot);
        }
        let input_limit_result = upstream
            .estimate_completion_input_tokens(&attempt_completion)
            .and_then(|estimated| {
                require_input_within_selected_limit(
                    estimated,
                    selection.max_input_tokens,
                    attempt_completion.inbound_operation(),
                )
            });
        if let Err(error) = input_limit_result {
            let latency = UsageReceiptLatencyMetrics {
                attested_worker_pre_upstream_latency_millis: Some(elapsed_millis(
                    attested_worker_processing_started_at,
                )),
                ..UsageReceiptLatencyMetrics::default()
            };
            crate::infrastructure::compat_session::on_http_turn_failed(
                &attempt_completion,
                &error,
                &latency,
                prepared_at,
            );
            return Err(error);
        }

        // Delivery and signing read the immutable envelope and the same raw facts.
        // The consumed attempt alone owns its compiled wire state during preparation.
        attempt_completion.compiled_request = None;
        attempt_completion.precompressed_outbound_body = None;
        attempt_completion.response_plan = None;
        let upstream_started_at = Instant::now();
        let attested_worker_pre_upstream_latency_millis =
            elapsed_millis(attested_worker_processing_started_at);
        let upstream_result = {
            let upstream_future = async {
                if attempt_completion.client_response_stream {
                    upstream
                        .complete_user_stream(
                            selection.upstream_route.clone(),
                            &credential,
                            attempt,
                        )
                        .await
                } else {
                    upstream
                        .complete_user(selection.upstream_route.clone(), &credential, attempt)
                        .await
                        .map(|completion| {
                            UpstreamCompletionStream::from_completion(
                                completion,
                                attempt_completion.observed_upstream.recorder().clone(),
                            )
                        })
                }
            }
            .instrument(attempt_observation.span());
            // For resumable detached executions, `completion_attachment::Execution::run` holds the
            // receiver until explicit cancellation or retention expiry, so `sender.closed()` only
            // resolves when the execution itself has been cancelled or dropped.
            tokio::select! {
                biased;
                _ = sender.closed() => {
                    attempt_completion
                        .observed_upstream
                        .recorder()
                        .record_delivery_cancellation();
                    crate::infrastructure::compat_session::on_http_turn_completed(
                        &attempt_completion,
                        &attempt_completion.observed_upstream.facts().snapshot(),
                        &UsageReceiptLatencyMetrics {
                            attested_worker_pre_upstream_latency_millis: Some(
                                attested_worker_pre_upstream_latency_millis,
                            ),
                            ..UsageReceiptLatencyMetrics::default()
                        },
                        upstream_started_at,
                    );
                    attempt_observation
                        .finish(primerouter_core::observation::ObservationOutcome::Cancelled);
                    observation::outcome(primerouter_core::observation::ObservationOutcome::Cancelled);
                    return Ok(());
                }
                result = upstream_future => result,
            }
        };
        attempt_completion.sync_observed_compilation();

        let delivery_result = match upstream_result {
            Err(error) => {
                let pre_output_latency = UsageReceiptLatencyMetrics {
                    attested_worker_pre_upstream_latency_millis: Some(
                        attested_worker_pre_upstream_latency_millis,
                    ),
                    ..UsageReceiptLatencyMetrics::default()
                };
                if is_tls_handshake_failure(&error)
                    && tls_handshake_retried_accounts
                        .insert(credential.credential_registration_id().to_string())
                {
                    crate::infrastructure::compat_session::on_http_turn_failed(
                        &attempt_completion,
                        &error,
                        &pre_output_latency,
                        upstream_started_at,
                    );
                    tls_retry_observation = Some(attempt_completion.observed_upstream.clone());
                    observation::failure("upstream.tls_handshake", &error);
                    tracing::info!(name: "worker.observation", target: observation::TARGET,
                        observation = "retry", stage = "request.attempt", retry_kind = "same_account_tls",
                        attempt = attempt_ordinal, error_code = error.error_code(),
                        upstream_status_code = error.upstream_status_code().map(u64::from),
                        upstream_error_code = error.upstream_code(), error = %error,
                        "Retrying the existing account after TLS handshake failure");
                    attempt_observation.finish(observation::ActivityOutcome::Retry);
                    continue;
                }
                CompletionStreamResult::PreOutputFailure {
                    error,
                    latency: pre_output_latency,
                }
            }
            Ok(upstream_completion) => {
                if let Some(executed_operation) = upstream_completion.executed_operation {
                    attempt_completion.bind_account(&credential, executed_operation);
                }

                let mut latency = upstream_completion.latency.clone();
                latency.attested_worker_pre_upstream_latency_millis =
                    Some(attested_worker_pre_upstream_latency_millis);
                if latency
                    .attested_worker_upstream_headers_latency_millis
                    .is_none()
                {
                    latency.attested_worker_upstream_headers_latency_millis =
                        Some(elapsed_millis(upstream_started_at));
                }
                report_completion_rate_limits(
                    status_reporter.clone(),
                    &credential,
                    &attempt_completion,
                    upstream_completion.quota_windows.clone(),
                );
                let latency_for_failure = latency.clone();
                match send_upstream_completion_stream(
                    enclave_attested_worker,
                    &attempt_completion,
                    upstream_completion,
                    credential.account_tier.clone(),
                    &mut session,
                    CompletionLatencyState {
                        attested_worker_processing_started_at,
                        upstream_started_at,
                        metrics: latency,
                    },
                    sender.clone(),
                )
                .instrument(attempt_observation.span())
                .await
                {
                    Ok(result) => result,
                    Err(error) => {
                        crate::infrastructure::compat_session::on_http_turn_failed(
                            &attempt_completion,
                            &error,
                            &latency_for_failure,
                            upstream_started_at,
                        );
                        return Err(error);
                    }
                }
            }
        };
        match delivery_result {
            CompletionStreamResult::Completed => {
                let stream_quota_windows = attempt_completion
                    .observed_upstream
                    .facts()
                    .snapshot()
                    .quota_windows();
                if !stream_quota_windows.is_empty() {
                    report_completion_rate_limits(
                        status_reporter.clone(),
                        &credential,
                        &attempt_completion,
                        stream_quota_windows,
                    );
                }
                attempt_observation.finish(if sender.is_closed() {
                    primerouter_core::observation::ObservationOutcome::Cancelled
                } else {
                    observation::current_outcome()
                        .unwrap_or(primerouter_core::observation::ObservationOutcome::Success)
                });
                return Ok(());
            }
            CompletionStreamResult::PreOutputFailure { error, latency } => {
                crate::infrastructure::compat_session::on_http_turn_failed(
                    &attempt_completion,
                    &error,
                    &latency,
                    upstream_started_at,
                );
                let signal = completion_retry_failure_signal(&error);
                let attempt_receipt = signal
                    .as_ref()
                    .map(|_| {
                        sign_completion_failure_receipt_json(
                            enclave_attested_worker,
                            &attempt_completion,
                            &credential.account_tier,
                            &error,
                            latency.clone(),
                        )
                    })
                    .transpose()?;
                let retry_decision = send_account_failure_and_apply_retry(
                    completion,
                    signal.as_ref(),
                    &error,
                    attempt_receipt,
                    &sender,
                    &mut retry_receiver,
                    &moderation_session_key,
                    &mut selection,
                )
                .await?;
                if retry_decision.is_retry() {
                    observation::retry("relay_selected", attempt_ordinal);
                    attempt_observation.finish(observation::ActivityOutcome::Retry);
                    account_retry_count += 1;
                    continue;
                }
                let error = retry_decision.terminal_error_or(error);
                send_completion_failure_receipt(
                    enclave_attested_worker,
                    &attempt_completion,
                    &credential.account_tier,
                    &error,
                    latency,
                    &mut session,
                    &sender,
                )
                .await?;
                observation::failure("request.attempt", &error);
                attempt_observation.finish(primerouter_core::observation::ObservationOutcome::Error);
                return Err(error);
            }
        }
    }
}

fn is_tls_handshake_failure(error: &AttestedWorkerError) -> bool {
    use primerouter_error_contract::ApiStatus;
    use primerouter_transport::error::TransportErrorCode;
    [
        TransportErrorCode::TlsHandshakeFailed,
        TransportErrorCode::TlsHandshakeTimedOut,
        TransportErrorCode::FingerprintTlsHandshakeFailed,
        TransportErrorCode::FingerprintTlsHandshakeTimedOut,
    ]
    .iter()
    .any(|code| error.error_code() == code.error_code())
}

fn selected_completion_credential(
    partner_credentials: &dyn PartnerCredentialRepository,
    completion: &CompletionRequest,
    selected_channel: &str,
    selected_account_key: &str,
    selected_fence: &PartnerCredentialFence,
) -> AttestedWorkerResult<StoredPartnerCredential> {
    observation::observe_sync("credential.select", || {
        if selected_account_key.is_empty() {
            return Err(AttestedWorkerError::MissingSelectedPartnerCredential {
                llm_provider_code: completion.llm_provider_code().clone(),
                model: completion.model().clone(),
                realtime: false,
            });
        }
        let credential = partner_credentials.get(selected_fence).ok_or_else(|| {
            AttestedWorkerError::SelectedPartnerCredentialUnavailable {
                llm_provider_code: completion.llm_provider_code().clone(),
                model: completion.model().clone(),
                partner_llm_account_key: selected_account_key.to_string(),
                realtime: false,
            }
        })?;
        if credential.llm_provider_code != completion.llm_provider_code().as_str()
            || credential.channel_code != selected_channel
            || credential.partner_llm_account_key != selected_account_key
        {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionRouteCredentialIdentityMismatch,
                "validate completion route credential",
                "credential provider, channel, or account key does not match the completion route",
            ));
        }
        credential.require_execution_route(
            completion.execution_route_policy(),
            completion.llm_provider_code(),
            completion.model(),
            completion.allowed_upstream_domains(),
            completion.allow_byok_exact_hosts(),
        )?;
        credential.require_fresh_access_token()?;
        Ok(credential)
    })
}
