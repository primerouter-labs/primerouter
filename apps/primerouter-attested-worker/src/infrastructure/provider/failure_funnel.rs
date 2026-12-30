//! Single provider-facing error funnel used by all upstream channels
//! (API Key, Claude, OpenAI/Codex + Responses WS, Antigravity, CPA),
//! account probes, OAuth refresh, and realtime sessions.

use std::collections::BTreeMap;

use primerouter_trust::{PartnerCredentialAuthMode, UsageReceiptOutcome, UsageReceiptOutcomeStatus};
use reqwest::header::HeaderMap;
use serde_json::Value;

use crate::domain::compatibility::PinnedFingerprintBundle;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::AttestedWorkerError;
use crate::domain::error_classifier::{
    ClassifiedFailure, CpaErrorKind, ErrorClassifier, HttpFailureContext,
    OAuthRefreshFailureContext, StreamEventFailureContext, now_unix_millis_best_effort,
    sanitize_upstream_error_code,
};
use crate::domain::outbound_observation::OutboundObservation;
use crate::infrastructure::provider::shared::UpstreamAccountProbe;
use crate::ports::oauth_refresh::OAuthRefreshRejection;

pub(crate) fn http_error(
    scope: Option<&OutboundObservation>,
    ctx: &HttpFailureContext<'_>,
) -> AttestedWorkerError {
    http_error_with_label(scope, ctx.provider_code, ctx)
}

pub(crate) fn http_error_with_label(
    scope: Option<&OutboundObservation>,
    display_provider: &str,
    ctx: &HttpFailureContext<'_>,
) -> AttestedWorkerError {
    let classified = ErrorClassifier::classify_http_failure(ctx);
    if !ctx.raw_observed_at_transport
        && let Some(source) = scope
    {
        record_classified_http_observation(source, &classified);
    }
    let reason = format_http_reason(&classified);
    AttestedWorkerError::from_classified_http(display_provider, reason, classified)
}

pub(crate) fn http_error_for_request(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    provider_name: &str,
    status: u16,
    body: &str,
    headers: &HeaderMap,
    raw_observed_at_transport: bool,
) -> AttestedWorkerError {
    classify_http_error_for_request(
        request,
        credential,
        provider_name,
        status,
        body,
        headers,
        raw_observed_at_transport,
    )
    .0
}

pub(crate) fn classify_http_error_for_request(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    provider_name: &str,
    status: u16,
    body: &str,
    headers: &HeaderMap,
    raw_observed_at_transport: bool,
) -> (AttestedWorkerError, ClassifiedFailure) {
    let pinned = request.pinned_configuration().ok();
    let ctx = HttpFailureContext {
        status,
        body,
        headers,
        auth_mode: credential.auth_mode,
        channel_id: &credential.channel_id,
        provider_code: &credential.llm_provider_code,
        channel_code: &credential.channel_code,
        model: Some(request.model().as_str()),
        operation: request.upstream_operation(),
        cpa_error_kind: None,
        extra_headers: None,
        extra_quota_snapshot: None,
        extra_retry_after_ms: None,
        secret_to_redact: Some(credential.access_token.as_str()),
        raw_observed_at_transport,
        now_millis: now_unix_millis_best_effort(),
        pinned: pinned.as_ref(),
    };
    let classified = ErrorClassifier::classify_http_failure(&ctx);
    if !ctx.raw_observed_at_transport {
        record_classified_http_observation(&request.observed_upstream, &classified);
    }
    let reason = format_http_reason(&classified);
    let error = AttestedWorkerError::from_classified_http(provider_name, reason, classified.clone());
    (error, classified)
}

pub(crate) fn http_error_for_credential(
    credential: &StoredPartnerCredential,
    provider_name: &str,
    status: u16,
    body: &str,
    headers: &HeaderMap,
    pinned: Option<&PinnedFingerprintBundle>,
) -> AttestedWorkerError {
    let ctx = HttpFailureContext {
        status,
        body,
        headers,
        auth_mode: credential.auth_mode,
        channel_id: &credential.channel_id,
        provider_code: &credential.llm_provider_code,
        channel_code: &credential.channel_code,
        model: None,
        operation: None,
        cpa_error_kind: None,
        extra_headers: None,
        extra_quota_snapshot: None,
        extra_retry_after_ms: None,
        secret_to_redact: Some(credential.access_token.as_str()),
        raw_observed_at_transport: false,
        now_millis: now_unix_millis_best_effort(),
        pinned,
    };
    http_error_with_label(None, provider_name, &ctx)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn http_error_for_payload(
    channel_id: &str,
    provider_code: &str,
    channel_code: &str,
    auth_mode: PartnerCredentialAuthMode,
    secret_to_redact: Option<&str>,
    status: u16,
    body: &str,
    headers: &HeaderMap,
    pinned: Option<&PinnedFingerprintBundle>,
) -> AttestedWorkerError {
    let ctx = HttpFailureContext {
        status,
        body,
        headers,
        auth_mode,
        channel_id,
        provider_code,
        channel_code,
        model: None,
        operation: None,
        cpa_error_kind: None,
        extra_headers: None,
        extra_quota_snapshot: None,
        extra_retry_after_ms: None,
        secret_to_redact,
        raw_observed_at_transport: false,
        now_millis: now_unix_millis_best_effort(),
        pinned,
    };
    http_error(None, &ctx)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn cpa_http_error(
    scope: Option<&OutboundObservation>,
    channel_id: &str,
    provider_code: &str,
    channel_code: &str,
    auth_mode: PartnerCredentialAuthMode,
    model: Option<&str>,
    operation: Option<AttestedWorkerProviderEndpoint>,
    status: u16,
    body: &str,
    headers: &HeaderMap,
    cpa_error_kind: Option<CpaErrorKind>,
    upstream_error_code: Option<&str>,
    extra_headers: Option<&BTreeMap<String, String>>,
    extra_quota_snapshot: Option<&Value>,
    extra_retry_after_ms: Option<u64>,
    secret_to_redact: Option<&str>,
    raw_observed_at_transport: bool,
    pinned: Option<&PinnedFingerprintBundle>,
) -> AttestedWorkerError {
    let ctx = HttpFailureContext {
        status,
        body,
        headers,
        auth_mode,
        channel_id,
        provider_code,
        channel_code,
        model,
        operation,
        cpa_error_kind,
        extra_headers,
        extra_quota_snapshot,
        extra_retry_after_ms,
        secret_to_redact,
        raw_observed_at_transport,
        now_millis: now_unix_millis_best_effort(),
        pinned,
    };
    let mut classified = ErrorClassifier::classify_http_failure(&ctx);
    if let Some(sanitized) = upstream_error_code
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(sanitize_upstream_error_code)
        .filter(|value| !value.is_empty())
    {
        classified.decision.upstream_error_code = sanitized.clone();
        classified.upstream_error_code = Some(sanitized);
    }
    if !ctx.raw_observed_at_transport
        && let Some(source) = scope
    {
        record_classified_http_observation(source, &classified);
    }
    let reason = format_http_reason(&classified);
    AttestedWorkerError::from_classified_http(ctx.provider_code, reason, classified)
}

pub(crate) fn stream_event_error_with_label(
    scope: Option<&OutboundObservation>,
    display_provider: &str,
    ctx: &StreamEventFailureContext<'_>,
) -> AttestedWorkerError {
    let classified = ErrorClassifier::classify_stream_event_failure(ctx);
    if let Some(source) = scope {
        record_classified_stream_event_observation(source, &classified);
    }
    let reason = format_stream_event_reason(&classified);
    AttestedWorkerError::from_classified_event(display_provider, reason, classified)
}

pub(crate) fn http_probe_failure(ctx: &HttpFailureContext<'_>) -> UpstreamAccountProbe {
    let classified = ErrorClassifier::classify_http_failure(ctx);
    UpstreamAccountProbe::from_classified_failure(classified)
}

pub(crate) fn oauth_refresh_rejection(
    ctx: &OAuthRefreshFailureContext<'_>,
) -> OAuthRefreshRejection {
    let classified = ErrorClassifier::classify_oauth_refresh_failure(ctx);
    OAuthRefreshRejection {
        failure_status: classified.api_status,
        failure: classified.decision,
        upstream_error_description: classified.description,
    }
}

pub(crate) fn record_classified_http_observation(
    source: &OutboundObservation,
    classified: &ClassifiedFailure,
) {
    let outcome = UsageReceiptOutcome {
        status: UsageReceiptOutcomeStatus::Failed,
        error_code: Some(classified.decision.canonical_error_code.clone()),
        biz_code: Some(classified.decision.canonical_biz_code),
        http_code: Some(classified.decision.canonical_http_code),
        message: Some(classified.decision.safe_message.clone()),
        diagnostic: None,
        upstream_error_code: classified.upstream_error_code.clone(),
        upstream_status_code: classified.upstream_status_code,
        error_event_emitted: false,
        terminal_event: Some(
            crate::domain::usage_receipt::ReceiptTerminalEvent::HttpError
                .as_str()
                .into(),
        ),
    };
    source.recorder().record_classified_upstream_failure(
        outcome,
        classified.decision.clone(),
        classified.quota_windows.clone(),
    );
}

fn record_classified_stream_event_observation(
    source: &OutboundObservation,
    classified: &ClassifiedFailure,
) {
    let outcome = UsageReceiptOutcome {
        status: UsageReceiptOutcomeStatus::Failed,
        error_code: Some(classified.decision.canonical_error_code.clone()),
        biz_code: Some(classified.decision.canonical_biz_code),
        http_code: Some(classified.decision.canonical_http_code),
        message: Some(classified.decision.safe_message.clone()),
        diagnostic: None,
        upstream_error_code: classified.upstream_error_code.clone(),
        upstream_status_code: classified.upstream_status_code,
        error_event_emitted: false,
        terminal_event: Some(
            crate::domain::usage_receipt::ReceiptTerminalEvent::Error
                .as_str()
                .into(),
        ),
    };
    source.recorder().record_classified_upstream_failure(
        outcome,
        classified.decision.clone(),
        classified.quota_windows.clone(),
    );
}

fn format_http_reason(classified: &ClassifiedFailure) -> String {
    let body = classified
        .audit_upstream_body
        .as_deref()
        .unwrap_or("")
        .replace('\n', " ");
    if body.trim().is_empty() {
        "no response body".to_string()
    } else {
        body
    }
}

fn format_stream_event_reason(classified: &ClassifiedFailure) -> String {
    if !classified.decision.upstream_error_code.is_empty() {
        format!(
            "upstream emitted error event ({})",
            classified.decision.upstream_error_code
        )
    } else {
        "upstream emitted a failure before producing output".to_string()
    }
}
