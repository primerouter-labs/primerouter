use super::*;
use crate::infrastructure::provider::error_identity::ObservedErrorRecovery;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(super) enum RealtimeRecoveryReason {
    UpgradeRequired,
    WsUnsupported,
    WsConnectionLimitReached,
    InvalidEncryptedContent,
    PreviousResponseNotFound,
    UpstreamServerFailed,
    FailureCode(&'static str),
}

impl RealtimeRecoveryReason {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::UpgradeRequired => "upgrade_required",
            Self::WsUnsupported => "ws_unsupported",
            Self::WsConnectionLimitReached => "ws_connection_limit_reached",
            Self::InvalidEncryptedContent => "invalid_encrypted_content",
            Self::PreviousResponseNotFound => "previous_response_not_found",
            Self::UpstreamServerFailed => "upstream_server_failed",
            Self::FailureCode(code) => code,
        }
    }
}

impl std::fmt::Display for RealtimeRecoveryReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone)]
pub(super) struct OpenAiResponsesWebSocketErrorEvent {
    pub(super) reason: RealtimeRecoveryReason,
    pub(super) recoverable: bool,
    pub(super) failure: AttestedWorkerApiStatus,
    pub(super) classified: ClassifiedFailure,
}

impl OpenAiResponsesWebSocketErrorEvent {
    pub(super) fn to_attested_worker_error(&self, provider: &str) -> AttestedWorkerError {
        AttestedWorkerError::from_classified_event(
            provider,
            self.reason.as_str(),
            self.classified.clone(),
        )
    }

    pub(super) fn override_content_policy_violation(&mut self) {
        let target = AttestedWorkerApiStatus::UpstreamContentPolicyViolation;
        let mut decision = ErrorClassifier::classify_status(target, self.classified.decision.diagnostic.clone());
        decision.upstream_status_code = self.classified.decision.upstream_status_code;
        decision.upstream_error_code = self.classified.decision.upstream_error_code.clone();
        decision.audit_upstream_body = self.classified.decision.audit_upstream_body.clone();
        self.failure = target;
        self.recoverable = false;
        self.classified.api_status = target;
        self.classified.decision = decision;
    }
}

#[derive(Debug, Clone)]
pub(super) struct RealtimeUpstreamStatusSignal {
    pub(super) decision: UpstreamFailureDecision,
    pub(super) quota_windows: Vec<QuotaWindowSnapshot>,
}

pub(super) fn classify_openai_realtime_error_event(
    observation: &crate::infrastructure::provider::error_identity::EventObservation,
    message: &str,
    context: &RealtimeContext,
    response_headers: Option<&reqwest::header::HeaderMap>,
) -> RealtimeResult<Option<OpenAiResponsesWebSocketErrorEvent>> {
    if !observation.is_failure_event() {
        return Ok(None);
    }
    let error = observation.error.as_ref();
    let classified = ErrorClassifier::classify_stream_event_failure(&StreamEventFailureContext {
        protocol: UpstreamProtocol::Responses,
        raw_frame: message,
        canonical: None,
        response_headers,
        auth_mode: context.credential.auth_mode,
        channel_id: &context.credential.channel_id,
        provider_code: &context.credential.llm_provider_code,
        channel_code: &context.credential.channel_code,
        model: Some(context.start.model.as_str()),
        http_status_hint: error.and_then(|e| e.status),
        secret_to_redact: Some(context.credential.access_token.as_str()),
        now_millis: now_unix_millis_best_effort(),
        pinned: context.pinned_configuration().ok(),
    });
    let failure = classified.api_status;
    let (reason, recoverable) = openai_realtime_error_execution_policy(
        failure,
        error.and_then(|e| e.recovery),
    );
    Ok(Some(OpenAiResponsesWebSocketErrorEvent {
        reason,
        recoverable,
        failure,
        classified,
    }))
}

fn decision_warrants_realtime_status_report(decision: &UpstreamFailureDecision) -> bool {
    decision.affects_account_health
        || matches!(
            decision.disposition,
            FailureDisposition::DisableAccount
                | FailureDisposition::BlockQuota
                | FailureDisposition::CooldownAccount
                | FailureDisposition::RetrySameAccount
        )
}

pub(super) fn realtime_upstream_status_signal(
    event: &OpenAiResponsesWebSocketErrorEvent,
) -> Option<RealtimeUpstreamStatusSignal> {
    if !decision_warrants_realtime_status_report(&event.classified.decision) {
        return None;
    }
    Some(RealtimeUpstreamStatusSignal {
        decision: event.classified.decision.clone(),
        quota_windows: event.classified.quota_windows.clone(),
    })
}

pub(super) fn realtime_upstream_status_signal_from_attested_worker_error(
    error: &AttestedWorkerError,
) -> Option<RealtimeUpstreamStatusSignal> {
    let decision = ErrorClassifier::classify_worker_error(error);
    if !decision_warrants_realtime_status_report(&decision) {
        return None;
    }
    Some(RealtimeUpstreamStatusSignal {
        decision,
        quota_windows: ErrorClassifier::quota_windows_from_worker_error(error),
    })
}

pub(super) async fn handle_openai_realtime_connect_error(
    context: &RealtimeContext,
    error: &AttestedWorkerError,
) {
    if let Some(signal) = realtime_upstream_status_signal_from_attested_worker_error(error) {
        report_realtime_upstream_status_signal(context, &context.start.request_id, &signal).await;
    }
}

pub(super) async fn report_realtime_upstream_status_signal(
    context: &RealtimeContext,
    request_id: &str,
    signal: &RealtimeUpstreamStatusSignal,
) {
    let quota_windows = if !signal.quota_windows.is_empty() {
        signal.quota_windows.clone()
    } else {
        context.upstream_quota_windows.lock().await.clone()
    };
    let status_reporter = context.status_reporter.clone();
    let report_request_id = request_id.to_string();
    let report_provider_id = context.credential.llm_provider_id.clone();
    let report_channel_id = context.credential.channel_id.clone();
    let report_partner_llm_account_key = context.credential.partner_llm_account_key.clone();
    let report_upstream_account_id = context.credential.upstream_account_id.clone();
    let report_account_tier = context.credential.account_tier.clone();
    let report_credential_registration_id =
        context.credential.credential_registration_id().to_string();
    let report_binding_id = context.credential.binding_id().to_string();
    let report_runtime_config_revision = context.credential.runtime_config_revision();
    let report_attested_worker_generation = context.credential.attested_worker_generation();
    let report_token_revision = context.credential.token_revision();
    let report_model = (!context.start.model.trim().is_empty()).then(|| context.start.model.clone());
    let report_failure = signal.decision.clone();
    tokio::spawn(async move {
        let _ = status_reporter
            .report_partner_llm_account_status(PartnerLlmAccountStatusCommand {
                request_id: Some(report_request_id),
                llm_provider_id: report_provider_id,
                channel_id: report_channel_id,
                partner_llm_account_key: report_partner_llm_account_key.clone(),
                upstream_account_id: Some(report_upstream_account_id),
                account_tier: Some(report_account_tier),
                account_email: None,
                subscription: None,
                successful: false,
                failure: Some(report_failure),
                quota_windows,
                quota_windows_authoritative: false,
                success_scope: AccountSuccessScope::Full,
                access_token_expires_at_unix: None,
                credential_registration_id: report_credential_registration_id,
                binding_id: report_binding_id,
                runtime_config_revision: Some(report_runtime_config_revision),
                attested_worker_generation: report_attested_worker_generation,
                token_revision: report_token_revision,
                tier_map_version: 0,
                operation_type: None,
                model: report_model,
                capabilities_json: None,
                route_observation: None,
                probe_started_at_unix_millis: None,
                upstream_route_config_revision: None,
                route_latency_millis: None,
                connection_metrics: None,
            })
            .await;
    });
}

fn openai_realtime_error_execution_policy(
    failure: AttestedWorkerApiStatus,
    recovery: Option<ObservedErrorRecovery>,
) -> (RealtimeRecoveryReason, bool) {
    match recovery {
        Some(ObservedErrorRecovery::Upgrade) => (RealtimeRecoveryReason::UpgradeRequired, true),
        Some(ObservedErrorRecovery::UnsupportedTransport) => {
            (RealtimeRecoveryReason::WsUnsupported, true)
        }
        Some(ObservedErrorRecovery::ConnectionLimit) => {
            (RealtimeRecoveryReason::WsConnectionLimitReached, true)
        }
        Some(ObservedErrorRecovery::ContinuationInvalid) => {
            (RealtimeRecoveryReason::InvalidEncryptedContent, true)
        }
        Some(ObservedErrorRecovery::ContinuationMissing) => {
            (RealtimeRecoveryReason::PreviousResponseNotFound, true)
        }
        _ if failure == AttestedWorkerApiStatus::UpstreamServerFailed => {
            (RealtimeRecoveryReason::UpstreamServerFailed, true)
        }
        _ => (
            RealtimeRecoveryReason::FailureCode(failure.error_code()),
            false,
        ),
    }
}

pub(super) fn retry_openai_responses_realtime_client_message_after_error_event(
    context: &RealtimeContext,
    reason: RealtimeRecoveryReason,
    client_message: Option<&SourceText>,
    last_turn: &RealtimePreviousTurnState,
) -> RealtimeResult<Option<SourceText>> {
    use primerouter_compat_contract::ws::{WsFrameInput, WsFrameOutput};
    match invoke_ws_frame(
        context,
        WsFrameInput::RetryMessage {
            reason: reason.as_str().to_string(),
            client_message: client_message.cloned(),
            last_turn: last_turn.clone(),
        },
    )? {
        WsFrameOutput::OptionalBody { body } => Ok(body.filter(|text| text.skeleton() != "null")),
        _ => Err(AttestedWorkerError::runtime_message(
            crate::domain::error::AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
            "compute Responses WebSocket retry message",
            "unexpected ws.frame reply variant for retry_message",
        )),
    }
}

pub(super) fn realtime_network_replay_message<'a>(
    client_messages_sent: u64,
    downstream_attested_worker_messages_sent: u64,
    current_turn_semantic_output_sent: bool,
    network_recovery_tried: bool,
    first_client_message: Option<&'a SourceText>,
) -> Option<&'a SourceText> {
    if network_recovery_tried
        || client_messages_sent != 1
        || downstream_attested_worker_messages_sent != 0
        || current_turn_semantic_output_sent
    {
        return None;
    }
    first_client_message.filter(|message| !message.skeleton().trim().is_empty())
}
