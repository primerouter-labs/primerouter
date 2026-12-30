use super::*;
use crate::domain::error_classifier::{
    AccountFailureEffect, ClassifiedFailure, ErrorClassifier, FailureDisposition,
    UpstreamFailureDecision,
};

#[derive(Debug)]
pub(crate) struct OpenAiResponsesWsError {
    pub(crate) http_status: Option<u16>,
    pub(crate) reason: String,
    pub(crate) can_http_fallback: bool,
    pub(crate) continuation_error: Option<OpenAiContinuationError>,
    pub(crate) failure: Option<AttestedWorkerApiStatus>,
    pub(crate) upstream_code: Option<String>,
    pub(crate) upstream_body: Option<String>,
    pub(crate) classified: Option<ClassifiedFailure>,
    pub(crate) proxy_display_name: Option<String>,
    pub(crate) source_error: Option<Box<AttestedWorkerError>>,
}

impl OpenAiResponsesWsError {
    pub(crate) fn runtime(
        status: AttestedWorkerRuntimeStatus,
        operation: &'static str,
        error: ErrorCause,
        can_http_fallback: bool,
    ) -> Self {
        let reason = format!("{operation}: {error}");
        Self {
            http_status: None,
            source_error: Some(Box::new(
                AttestedWorkerError::upstream_response_failure_cause(
                    status,
                    "OpenAI responses websocket",
                    error,
                ),
            )),
            reason,
            can_http_fallback,
            continuation_error: None,
            failure: None,
            upstream_code: None,
            upstream_body: None,
            classified: None,
            proxy_display_name: None,
        }
    }

    pub(crate) fn attested_worker(
        operation: &'static str,
        error: AttestedWorkerError,
        can_http_fallback: bool,
    ) -> Self {
        let reason = format!("{operation}: {error}");
        Self {
            http_status: error.upstream_status_code(),
            reason,
            can_http_fallback,
            continuation_error: None,
            failure: None,
            upstream_code: None,
            upstream_body: None,
            classified: None,
            proxy_display_name: None,
            source_error: Some(Box::new(error)),
        }
    }

    pub(crate) fn transport(operation: &'static str, error: AttestedWorkerError) -> Self {
        match error {
            AttestedWorkerError::ProxyUnavailable { proxy, reason } => Self {
                http_status: None,
                reason: format!("{operation}: {reason}"),
                can_http_fallback: false,
                continuation_error: None,
                failure: None,
                upstream_code: None,
                upstream_body: None,
                classified: None,
                proxy_display_name: Some(proxy),
                source_error: None,
            },
            error => Self::attested_worker(operation, error, true),
        }
    }

    pub(crate) fn continuation(
        reason: String,
        continuation_error: OpenAiContinuationError,
        can_http_fallback: bool,
    ) -> Self {
        let policy = continuation_policy_failure(continuation_error);
        Self {
            http_status: None,
            reason,
            can_http_fallback,
            continuation_error: Some(continuation_error),
            failure: Some(policy),
            upstream_code: None,
            upstream_body: None,
            classified: None,
            proxy_display_name: None,
            source_error: None,
        }
    }

    pub(crate) fn acquire(
        request: &CompletionRequest,
        credential: &StoredPartnerCredential,
        operation: &'static str,
        error: OpenAiResponsesWsAcquireError,
    ) -> Self {
        let reason = error.reason().to_string();
        let body = error.body().unwrap_or("");
        if let Some(status) = error.status() {
            let (source, classified) = failure_funnel::classify_http_error_for_request(
                request,
                credential,
                "OpenAI responses websocket",
                status,
                body,
                error.headers(),
                false,
            );
            let can_http_fallback = !decision_blocks_http_fallback(&classified.decision);
            let failure = classified.api_status;
            return Self {
                http_status: Some(status),
                reason: format!("{operation}: {reason}"),
                can_http_fallback,
                continuation_error: None,
                failure: Some(failure),
                upstream_code: classified.upstream_error_code.clone(),
                upstream_body: classified.audit_upstream_body.clone(),
                classified: Some(classified),
                proxy_display_name: None,
                source_error: Some(Box::new(source)),
            };
        }
        if let Some(proxy_display_name) = error
            .proxy_display_name()
            .filter(|_| error.status().is_none())
        {
            return Self {
                http_status: error.status(),
                reason: format!("{operation}: {reason}"),
                can_http_fallback: false,
                continuation_error: None,
                failure: None,
                upstream_code: None,
                upstream_body: None,
                classified: None,
                proxy_display_name: Some(proxy_display_name.to_string()),
                source_error: error.source_error,
            };
        }
        Self {
            http_status: error.status(),
            reason: format!("{operation}: {reason}"),
            can_http_fallback: true,
            continuation_error: None,
            failure: None,
            upstream_code: None,
            upstream_body: None,
            classified: None,
            proxy_display_name: None,
            source_error: error.source_error,
        }
    }

    pub(crate) fn can_recover_via_http(&self) -> bool {
        if self.proxy_display_name.is_some() || !self.can_http_fallback {
            return false;
        }
        if let Some(classified) = self.classified.as_ref() {
            return !decision_blocks_http_fallback(&classified.decision);
        }
        if let Some(source) = self.source_error.as_deref() {
            let decision = ErrorClassifier::classify_worker_error(source);
            return !decision_blocks_http_fallback(&decision);
        }
        true
    }

    pub(crate) fn reason_with_metadata(&self) -> String {
        self.reason.clone()
    }

    /// Transport metadata is part of the client-visible signed receipt. Keep the
    /// original typed source for backend evidence and use its public error contract here.
    pub(crate) fn receipt_reason(&self) -> String {
        match self.source_error.as_deref() {
            Some(error) => error.safe_message().to_string(),
            None => self
                .classified
                .as_ref()
                .map(|c| c.decision.safe_message.clone())
                .unwrap_or_else(|| self.reason_with_metadata()),
        }
    }

    pub(crate) fn into_attested_worker_error(
        self,
        provider: &str,
        reason: String,
    ) -> AttestedWorkerError {
        if let Some(proxy_display_name) = self.proxy_display_name {
            return match self.source_error {
                Some(source) => AttestedWorkerError::proxy_unavailable(proxy_display_name, *source),
                None => AttestedWorkerError::proxy_unavailable_message(proxy_display_name, reason),
            };
        }
        if let Some(source) = self.source_error {
            return *source;
        }
        if let Some(classified) = self.classified {
            return if classified.upstream_status_code.is_some() && self.http_status.is_some() {
                AttestedWorkerError::from_classified_http(provider, reason, classified)
            } else {
                AttestedWorkerError::from_classified_event(provider, reason, classified)
            };
        }
        if let Some(failure) = self.failure {
            return AttestedWorkerError::upstream_event_with_details(
                provider,
                failure,
                reason,
                self.upstream_code,
                self.upstream_body,
                None,
            )
            .with_upstream_event_status(self.http_status);
        }
        AttestedWorkerError::upstream_response_failure_message(
            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketStreamClosed,
            provider,
            reason,
        )
    }
}

impl From<AttestedWorkerError> for OpenAiResponsesWsError {
    fn from(error: AttestedWorkerError) -> Self {
        Self::attested_worker("OpenAI responses websocket", error, false)
    }
}

#[derive(Debug)]
pub(crate) struct OpenAiResponsesWsAcquireError {
    pub(crate) reason: String,
    pub(crate) status: Option<u16>,
    pub(crate) headers: HeaderMap,
    pub(crate) body: Option<String>,
    pub(crate) proxy_display_name: Option<String>,
    pub(crate) source_error: Option<Box<AttestedWorkerError>>,
}

impl OpenAiResponsesWsAcquireError {
    pub(crate) fn runtime(status: AttestedWorkerRuntimeStatus, reason: impl Into<String>) -> Self {
        let reason = reason.into();
        Self {
            source_error: Some(Box::new(
                AttestedWorkerError::upstream_response_failure_message(
                    status,
                    "OpenAI responses websocket",
                    reason.clone(),
                ),
            )),
            reason,
            status: None,
            headers: HeaderMap::new(),
            body: None,
            proxy_display_name: None,
        }
    }

    pub(crate) fn reason(&self) -> &str {
        &self.reason
    }

    pub(crate) fn status(&self) -> Option<u16> {
        self.status
    }

    pub(crate) fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    pub(crate) fn body(&self) -> Option<&str> {
        self.body.as_deref()
    }

    pub(crate) fn proxy_display_name(&self) -> Option<&str> {
        self.proxy_display_name.as_deref()
    }
}

impl From<UpstreamWebSocketConnectError> for OpenAiResponsesWsAcquireError {
    fn from(error: UpstreamWebSocketConnectError) -> Self {
        let reason = error.to_string();
        let status = error.status();
        let headers = error.headers().clone();
        let body = error.body().map(str::to_string);
        let proxy_display_name = error.proxy_display_name().map(str::to_string);
        let source_error = Some(Box::new(
            error.into_attested_worker_error("OpenAI responses websocket"),
        ));
        Self {
            reason,
            status,
            headers,
            body,
            proxy_display_name,
            source_error,
        }
    }
}

impl std::fmt::Display for OpenAiResponsesWsAcquireError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.reason)
    }
}

// Subscription retries have a runtime budget independent from Relay route-failure thresholds.

pub(crate) struct OpenAiResponsesWsErrorClassification {
    pub(crate) reason: &'static str,
    pub(crate) can_http_fallback: bool,
    pub(crate) continuation_error: Option<OpenAiContinuationError>,
}

fn decision_blocks_http_fallback(decision: &UpstreamFailureDecision) -> bool {
    matches!(
        decision.disposition,
        FailureDisposition::DisableAccount
            | FailureDisposition::BlockQuota
            | FailureDisposition::CooldownAccount
    ) || matches!(
        decision.account_effect,
        AccountFailureEffect::RefreshCredential
            | AccountFailureEffect::StaleBinding
            | AccountFailureEffect::ExcludeModelUnsupported
            | AccountFailureEffect::ExcludeModelNotFound
            | AccountFailureEffect::ExcludePartnerInstance
    ) || decision.canonical_error_code
        == AttestedWorkerApiStatus::UpstreamServerOverloaded.error_code()
}

pub(crate) fn classify_openai_responses_ws_error_event(
    observation: &crate::infrastructure::provider::error_identity::EventObservation,
    classified: &ClassifiedFailure,
) -> OpenAiResponsesWsErrorClassification {
    use crate::infrastructure::provider::error_identity::ObservedErrorRecovery;
    let error = observation.error.as_ref();
    match error.and_then(|error| error.recovery) {
        Some(ObservedErrorRecovery::Upgrade) => {
            ws_error_http_fallback_classification("upgrade_required")
        }
        Some(ObservedErrorRecovery::UnsupportedTransport) => {
            ws_error_http_fallback_classification("ws_unsupported")
        }
        Some(ObservedErrorRecovery::ConnectionLimit) => {
            ws_error_http_fallback_classification("ws_connection_limit_reached")
        }
        Some(ObservedErrorRecovery::ContinuationInvalid) => ws_error_continuation_classification(
            "invalid_encrypted_content",
            OpenAiContinuationError::InvalidEncryptedContent,
        ),
        Some(ObservedErrorRecovery::ContinuationMissing) => ws_error_continuation_classification(
            "previous_response_not_found",
            OpenAiContinuationError::PreviousResponseUnavailable,
        ),
        Some(ObservedErrorRecovery::Server)
            if !decision_blocks_http_fallback(&classified.decision) =>
        {
            ws_error_http_fallback_classification("upstream_error_event")
        }
        _ => ws_error_terminal_classification(match classified.decision.disposition {
            FailureDisposition::BlockQuota => "upstream_quota_limited",
            FailureDisposition::CooldownAccount => "upstream_rate_limited",
            _ => "event_error",
        }),
    }
}

pub(crate) fn ws_error_terminal_classification(
    reason: &'static str,
) -> OpenAiResponsesWsErrorClassification {
    OpenAiResponsesWsErrorClassification {
        reason,
        can_http_fallback: false,
        continuation_error: None,
    }
}

pub(crate) fn ws_error_http_fallback_classification(
    reason: &'static str,
) -> OpenAiResponsesWsErrorClassification {
    OpenAiResponsesWsErrorClassification {
        reason,
        can_http_fallback: true,
        continuation_error: None,
    }
}

pub(crate) fn ws_error_continuation_classification(
    reason: &'static str,
    continuation_error: OpenAiContinuationError,
) -> OpenAiResponsesWsErrorClassification {
    OpenAiResponsesWsErrorClassification {
        reason,
        can_http_fallback: true,
        continuation_error: Some(continuation_error),
    }
}

pub(crate) fn continuation_policy_failure(
    continuation_error: OpenAiContinuationError,
) -> AttestedWorkerApiStatus {
    match continuation_error {
        OpenAiContinuationError::InvalidEncryptedContent => {
            AttestedWorkerApiStatus::UpstreamContinuationContentInvalid
        }
        OpenAiContinuationError::PreviousResponseUnavailable => {
            AttestedWorkerApiStatus::UpstreamPreviousResponseNotFound
        }
    }
}
