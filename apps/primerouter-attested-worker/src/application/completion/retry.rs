use super::ingress::validate_requested_reasoning_effort;
use crate::application::observation;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::PartnerCredentialFence;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{
    ErrorClassifier, FailureDisposition, MAX_AUDIT_UPSTREAM_BODY_BYTES, QuotaWindowSnapshot,
    UpstreamFailureDecision, truncate_utf8_bytes,
};
use crate::domain::relay_protocol::{
    CompletionAccountFailure, ModerationExecutionMode, RelayCompletionChunk, RelayCompletionFrame,
    RelayCompletionFrameKind,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use std::time::Duration;
use tokio::{sync::mpsc, time::timeout};

/// Relay-selected route state for the existing account-attempt loop.
/// Replacement happens only after the complete retry frame has been validated.
pub(super) struct SelectedCompletionRoute {
    pub(super) channel_code: String,
    pub(super) reasoning_source_key: String,
    pub(super) account_key: String,
    pub(super) fence: PartnerCredentialFence,
    pub(super) max_input_tokens: Option<u64>,
    pub(super) moderation_execution_mode: ModerationExecutionMode,
    pub(super) moderation_policy_version: u64,
    pub(super) moderation_decision_id: String,
    pub(super) moderation_threshold_scheme_id: String,
    pub(super) upstream_route: crate::domain::upstream_route::AttestedWorkerUpstreamRoute,
    pub(super) request_fingerprint: Option<RequestFingerprintContext>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct CompletionRetrySignal {
    pub(super) decision: UpstreamFailureDecision,
    pub(super) quota_windows: Vec<QuotaWindowSnapshot>,
}

pub(super) fn completion_retry_failure_signal(
    error: &AttestedWorkerError,
) -> Option<CompletionRetrySignal> {
    let mut decision = ErrorClassifier::classify_worker_error(error);
    if !decision.allows_account_retry() {
        return None;
    }
    let internal_diagnostic = error.internal_diagnostic();
    if decision.diagnostic.is_empty() && !internal_diagnostic.is_empty() {
        decision.diagnostic =
            truncate_utf8_bytes(&internal_diagnostic, MAX_AUDIT_UPSTREAM_BODY_BYTES);
    }
    let quota_windows = ErrorClassifier::quota_windows_from_worker_error(error);
    Some(CompletionRetrySignal {
        decision,
        quota_windows,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn send_account_failure_and_apply_retry(
    completion: &CompletionRequest,
    signal: Option<&CompletionRetrySignal>,
    error: &AttestedWorkerError,
    usage_receipt_json: Option<String>,
    sender: &mpsc::Sender<AttestedWorkerResult<RelayCompletionChunk>>,
    retry_receiver: &mut mpsc::Receiver<RelayCompletionFrame>,
    moderation_session_key: &str,
    selection: &mut SelectedCompletionRoute,
) -> AttestedWorkerResult<CompletionRetryDecision> {
    observation::observe("request.retry_wait", async {
    let failed_account_key = selection.account_key.as_str();
    let failed_fence = &selection.fence;
    observation::failure("request.account_failure", error);
    let Some(signal) = signal else {
        tracing::info!(name: "worker.observation", target: observation::TARGET,
            observation = "retry_decision", stage = "request.retry_wait", decision = "not_requested",
            error_code = error.error_code(), upstream_status_code = error.upstream_status_code().map(u64::from),
            upstream_error_code = error.upstream_code(), "Account failure does not request Relay selection");
        return Ok(CompletionRetryDecision::NotRequested);
    };
    let decision = &signal.decision;
    tracing::info!(name: "worker.observation", target: observation::TARGET,
        observation = "retry_decision", stage = "request.retry_wait", decision = "requested",
        error_code = decision.canonical_error_code.as_str(),
        upstream_status_code = (decision.upstream_status_code > 0).then_some(u64::from(decision.upstream_status_code)),
        upstream_error_code = (!decision.upstream_error_code.is_empty()).then_some(decision.upstream_error_code.as_str()),
        retry_at_unix_millis = (decision.retry_at_unix_millis > 0).then_some(decision.retry_at_unix_millis),
        "Reporting account failure and waiting for Relay selection");
    sender
        .send(Ok(RelayCompletionChunk {
            request_id: completion.request_id().clone(),
            sequence: 0,
            noise_handshake_b64: String::new(),
            payload: None,
            usage_receipt_json,
            account_failure: Some(CompletionAccountFailure {
                partner_llm_account_key: failed_account_key.to_string(),
                credential_registration_id: failed_fence.credential_registration_id.clone(),
                binding_id: failed_fence.binding_id.clone(),
                runtime_config_revision: failed_fence.runtime_config_revision,
                attested_worker_generation: failed_fence.attested_worker_generation,
                failure: decision.clone(),
                quota_windows: signal.quota_windows.clone(),
            }),
            terminal_failure: None,
        }))
        .await
        .map_err(|_| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionRetryRequestWriteFailed,
                "request account retry",
                "relay stream closed",
            )
        })?;

    let retry_timeout = crate::domain::worker_runtime_policy::current()?
        .document
        .upstream
        .completion_account_retry_control_timeout_ms;
    let selection_started = std::time::Instant::now();
    let retry_frame = timeout(Duration::from_millis(retry_timeout), retry_receiver.recv())
        .await
        .map_err(|_| {
            tracing::warn!(name: "worker.observation", target: observation::TARGET,
                observation = "retry_decision", stage = "request.retry_wait", decision = "timed_out",
                timeout_ms = retry_timeout, error_code = decision.canonical_error_code.as_str(),
                "Relay account selection timed out");
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionRetrySelectionTimedOut,
                "request account retry",
                format!(
                    "relay did not select another account after {}",
                    decision.canonical_error_code
                ),
            )
        })?
        .ok_or_else(|| {
            tracing::warn!(name: "worker.observation", target: observation::TARGET,
                observation = "retry_decision", stage = "request.retry_wait", decision = "closed",
                wait_seconds = selection_started.elapsed().as_secs_f64(),
                "Relay closed the request while selecting an account");
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionRetrySelectionClosed,
                "request account retry",
                "relay closed the completion request after account failure",
            )
        })?;
    if retry_frame.kind == RelayCompletionFrameKind::Error {
        if retry_frame.error_code.is_empty()
            && retry_frame.biz_code == 0
            && retry_frame.http_code == 0
            && retry_frame.message.is_empty()
        {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionRetryTerminalErrorIdentityMissing,
                "read Relay completion retry terminal error identity",
                "error control frame contains no error identity",
            ));
        }
        let identity = primerouter_error_contract::RemoteErrorIdentity::from_optional(
            (!retry_frame.error_code.is_empty()).then_some(retry_frame.error_code),
            (retry_frame.biz_code != 0).then_some(retry_frame.biz_code),
            (retry_frame.http_code != 0).then_some(retry_frame.http_code),
            None,
            (!retry_frame.message.is_empty()).then_some(retry_frame.message),
        )
        .map_err(|identity_error| {
            AttestedWorkerError::runtime(
                if identity_error.is_missing() {
                    AttestedWorkerRuntimeStatus::CompletionRetryTerminalErrorIdentityIncomplete
                } else {
                    AttestedWorkerRuntimeStatus::CompletionRetryTerminalErrorIdentityInvalid
                },
                "validate Relay completion retry terminal error identity",
                identity_error,
            )
        })?;
        tracing::info!(name: "worker.observation", target: observation::TARGET,
            observation = "retry_decision", stage = "request.retry_wait", decision = "terminal",
            error_code = identity.error_code(), message = identity.message(),
            wait_seconds = selection_started.elapsed().as_secs_f64(),
            "Relay ended account selection with an error");
        return Ok(CompletionRetryDecision::Terminal(
            AttestedWorkerError::partner_route_rejected_with_details(
                completion.llm_provider_code().clone(),
                identity,
                (decision.upstream_status_code > 0).then_some(decision.upstream_status_code),
                (!decision.upstream_error_code.is_empty())
                    .then(|| decision.upstream_error_code.clone()),
                (!decision.audit_upstream_body.is_empty())
                    .then(|| decision.audit_upstream_body.clone()),
                (decision.retry_at_unix_millis > 0).then_some(decision.retry_at_unix_millis),
            ),
        ));
    }
    let retry_fingerprint =
        RequestFingerprintContext::parse(&retry_frame.request_fingerprint_context_json);
    if retry_frame.kind != RelayCompletionFrameKind::AccountRetry
        || retry_frame.request_id != completion.request_id().as_str()
        || (!retry_frame.llm_provider_code.is_empty()
            && retry_frame.llm_provider_code != completion.llm_provider_code().as_str())
        || (!retry_frame.model.is_empty() && retry_frame.model != completion.model().as_str())
        || retry_frame
            .selected_partner_llm_account_key
            .trim()
            .is_empty()
        || retry_frame
            .selected_llm_provider_channel_code
            .trim()
            .is_empty()
        || retry_frame.selected_runtime_config_revision == 0
        || retry_frame
            .selected_credential_registration_id
            .trim()
            .is_empty()
        || retry_frame.selected_credential_binding_id.trim().is_empty()
        || retry_frame.selected_attested_worker_generation == 0
        || (retry_frame.selected_moderation_execution_mode != ModerationExecutionMode::Disabled
            && retry_frame.selected_moderation_policy_version == 0)
        || retry_frame.moderation_session_key != moderation_session_key
        || (retry_frame.selected_partner_llm_account_key == failed_account_key
            && !permits_same_account_rate_limit_retry(
                &selection.channel_code,
                &retry_frame.selected_llm_provider_channel_code,
                decision,
                failed_fence,
                &PartnerCredentialFence::new(
                    retry_frame.selected_credential_registration_id.clone(),
                    retry_frame.selected_credential_binding_id.clone(),
                    retry_frame.selected_runtime_config_revision,
                    retry_frame.selected_attested_worker_generation,
                ),
            ))
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionRetryMetadataInvalid,
            "request account retry",
            "relay account retry metadata is invalid",
        ));
    }
    let policy_hash = validate_requested_reasoning_effort(&retry_frame, completion)?;
    if completion.reasoning_policy_sha256.as_deref() != Some(policy_hash.as_str()) {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionReasoningEffortMismatch,
            "validate retry reasoning policy",
            "retry changed the bound reasoning policy snapshot",
        ));
    }

    tracing::info!(name: "worker.observation", target: observation::TARGET,
        observation = "retry_decision", stage = "request.retry_wait", decision = "selected",
        previous_channel = selection.channel_code.as_str(), previous_account_key = failed_account_key,
        previous_binding_id = failed_fence.binding_id.as_str(),
        next_channel = retry_frame.selected_llm_provider_channel_code.as_str(),
        next_account_key = retry_frame.selected_partner_llm_account_key.as_str(),
        next_credential_registration_id = retry_frame.selected_credential_registration_id.as_str(),
        next_binding_id = retry_frame.selected_credential_binding_id.as_str(),
        next_runtime_config_revision = retry_frame.selected_runtime_config_revision,
        wait_seconds = selection_started.elapsed().as_secs_f64(),
        "Relay selected the next account binding");
    *selection = SelectedCompletionRoute {
        channel_code: retry_frame.selected_llm_provider_channel_code,
        reasoning_source_key: retry_frame.selected_reasoning_source_key,
        account_key: retry_frame.selected_partner_llm_account_key,
        fence: PartnerCredentialFence::new(
            retry_frame.selected_credential_registration_id,
            retry_frame.selected_credential_binding_id,
            retry_frame.selected_runtime_config_revision,
            retry_frame.selected_attested_worker_generation,
        ),
        max_input_tokens: retry_frame.selected_max_input_tokens,
        moderation_execution_mode: retry_frame.selected_moderation_execution_mode,
        moderation_policy_version: retry_frame.selected_moderation_policy_version,
        moderation_decision_id: retry_frame.selected_moderation_decision_id,
        moderation_threshold_scheme_id: retry_frame.selected_moderation_threshold_scheme_id,
        upstream_route: retry_frame.upstream_route,
        request_fingerprint: retry_fingerprint,
    };
    Ok(CompletionRetryDecision::Retry)

}).await
}

pub(crate) fn permits_same_account_rate_limit_retry(
    channel: &str,
    next_channel: &str,
    decision: &UpstreamFailureDecision,
    failed_fence: &PartnerCredentialFence,
    next_fence: &PartnerCredentialFence,
) -> bool {
    if next_channel != channel {
        return false;
    }
    if decision.disposition == FailureDisposition::RetrySameAccount {
        return true;
    }
    decision.transient_rate_limit && failed_fence == next_fence
}

#[derive(Debug)]
pub(super) enum CompletionRetryDecision {
    NotRequested,
    Retry,
    Terminal(AttestedWorkerError),
}

impl CompletionRetryDecision {
    pub(super) fn is_retry(&self) -> bool {
        matches!(self, Self::Retry)
    }

    pub(super) fn terminal_error_or(self, original: AttestedWorkerError) -> AttestedWorkerError {
        match self {
            Self::Terminal(error) => error,
            Self::NotRequested => original,
            Self::Retry => unreachable!("retry decisions do not contain a terminal error"),
        }
    }
}
