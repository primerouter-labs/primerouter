//! Single-point pure-Rust TEE error classification, rate-limit extraction, and
//! authoritative `UpstreamFailureDecision` synthesis.

pub(crate) mod decision;
pub(crate) mod disposition;
pub(crate) mod rate_limit;
pub(crate) mod upstream_identity;

pub(crate) use decision::{
    AccountFailureEffect, FAILURE_DECISION_TRAILER_BIN, FailureDisposition, LimitTargetKind,
    MAX_AUDIT_UPSTREAM_BODY_BYTES, QuotaWindowSnapshot, QuotaWindowStatus,
    UpstreamFailureDecision, redact_secret, sanitize_upstream_error_code, truncate_utf8_bytes,
};
pub(crate) use disposition::{StatusPolicy, classify_api_status, classify_remote_identity};
pub(crate) use rate_limit::{
    RateLimitAnalysis, VendorQuotaObservation, VendorQuotaSource, analyze_rate_limit,
    extract_client_rate_limit_headers, extract_quota_windows_from_headers,
    extract_quota_windows_from_map, extract_structured_quota_windows,
    extract_vendor_quota_snapshot, now_unix_millis, now_unix_millis_best_effort,
};
pub(crate) use upstream_identity::{
    CanonicalUpstreamError, CpaErrorKind, ExtractedUpstreamError, ObservationProtocol,
    UpstreamProtocol, extract_http_observation, extract_oauth_refresh_observation,
    extract_stream_event_observation,
};

use std::collections::BTreeMap;

use primerouter_trust::PartnerCredentialAuthMode;
use reqwest::header::HeaderMap;
use serde_json::Value;

use crate::domain::compatibility::PinnedFingerprintBundle;
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::{AttestedWorkerApiStatus, AttestedWorkerError};
use crate::domain::upstream_error_rules::{MatchedRuleAction, RuleSurface};

/// Typed HTTP failure context.
pub(crate) struct HttpFailureContext<'a> {
    pub(crate) status: u16,
    pub(crate) body: &'a str,
    pub(crate) headers: &'a HeaderMap,
    pub(crate) auth_mode: PartnerCredentialAuthMode,
    pub(crate) channel_id: &'a str,
    pub(crate) provider_code: &'a str,
    pub(crate) channel_code: &'a str,
    pub(crate) model: Option<&'a str>,
    pub(crate) operation: Option<AttestedWorkerProviderEndpoint>,
    pub(crate) cpa_error_kind: Option<CpaErrorKind>,
    pub(crate) extra_headers: Option<&'a BTreeMap<String, String>>,
    pub(crate) extra_quota_snapshot: Option<&'a Value>,
    pub(crate) extra_retry_after_ms: Option<u64>,
    pub(crate) secret_to_redact: Option<&'a str>,
    pub(crate) raw_observed_at_transport: bool,
    pub(crate) now_millis: u64,
    pub(crate) pinned: Option<&'a PinnedFingerprintBundle>,
}

/// Typed inline SSE / WebSocket error event context.
pub(crate) struct StreamEventFailureContext<'a> {
    pub(crate) protocol: UpstreamProtocol,
    pub(crate) raw_frame: &'a str,
    pub(crate) canonical: Option<&'a CanonicalUpstreamError>,
    pub(crate) response_headers: Option<&'a HeaderMap>,
    pub(crate) auth_mode: PartnerCredentialAuthMode,
    pub(crate) channel_id: &'a str,
    pub(crate) provider_code: &'a str,
    pub(crate) channel_code: &'a str,
    pub(crate) model: Option<&'a str>,
    pub(crate) http_status_hint: Option<u16>,
    pub(crate) secret_to_redact: Option<&'a str>,
    pub(crate) now_millis: u64,
    pub(crate) pinned: Option<&'a PinnedFingerprintBundle>,
}

/// Typed OAuth token-refresh rejection context.
pub(crate) struct OAuthRefreshFailureContext<'a> {
    pub(crate) status: u16,
    pub(crate) body: &'a str,
    pub(crate) headers: &'a HeaderMap,
    pub(crate) auth_mode: PartnerCredentialAuthMode,
    pub(crate) channel_id: &'a str,
    pub(crate) provider_code: &'a str,
    pub(crate) channel_code: &'a str,
    pub(crate) cpa_error_kind: Option<CpaErrorKind>,
    pub(crate) extra_headers: Option<&'a BTreeMap<String, String>>,
    pub(crate) extra_quota_snapshot: Option<&'a Value>,
    pub(crate) extra_retry_after_ms: Option<u64>,
    pub(crate) secret_to_redact: Option<&'a str>,
    pub(crate) now_millis: u64,
    pub(crate) pinned: Option<&'a PinnedFingerprintBundle>,
}

/// Complete classified output produced once at the upstream boundary.
#[derive(Debug, Clone)]
pub(crate) struct ClassifiedFailure {
    pub(crate) api_status: AttestedWorkerApiStatus,
    pub(crate) decision: UpstreamFailureDecision,
    pub(crate) quota_windows: Vec<QuotaWindowSnapshot>,
    pub(crate) quota_windows_authoritative: bool,
    pub(crate) upstream_status_code: Option<u16>,
    pub(crate) upstream_error_code: Option<String>,
    pub(crate) audit_upstream_body: Option<String>,
    pub(crate) retry_at_unix_millis: Option<u64>,
    pub(crate) description: Option<String>,
}

pub(crate) struct ErrorClassifier;

impl ErrorClassifier {
    /// Classify an upstream HTTP non-2xx response ONCE into an authoritative
    /// `UpstreamFailureDecision` and structured `QuotaWindowSnapshot` list.
    pub(crate) fn classify_http_failure(ctx: &HttpFailureContext<'_>) -> ClassifiedFailure {
        let redacted_body = redact_secret(ctx.body, ctx.secret_to_redact);
        let extracted = extract_http_observation(ctx.status, &redacted_body, ctx.cpa_error_kind);
        let matched = evaluate_upstream_error(
            ctx.channel_id,
            ctx.provider_code,
            ctx.channel_code,
            RuleSurface::Http,
            ctx.auth_mode,
            &extracted,
        );
        let is_rate_limit = matches!(matched.api_status, AttestedWorkerApiStatus::UpstreamRateLimited)
            || matches!(
                matched.policy.account_effect,
                AccountFailureEffect::CooldownRateLimit
            );
        let rate_limit = analyze_rate_limit(
            ctx.pinned,
            ctx.headers,
            ctx.extra_headers,
            ctx.extra_quota_snapshot,
            ctx.extra_retry_after_ms,
            &redacted_body,
            ctx.provider_code,
            ctx.channel_code,
            ctx.model,
            ctx.status,
            ctx.now_millis,
            is_rate_limit,
        );
        let audit_body = truncate_utf8_bytes(&redacted_body, MAX_AUDIT_UPSTREAM_BODY_BYTES);
        let diagnostic = format_http_diagnostic(ctx);
        build_classified_failure(
            matched.api_status,
            matched.policy,
            rate_limit,
            Some(ctx.status),
            extracted.upstream_error_code,
            audit_body,
            diagnostic,
            None,
        )
    }

    /// Classify an inline SSE or WebSocket error event using Relay-delivered
    /// per-channel upstream error rules and rate-limit analysis.
    pub(crate) fn classify_stream_event_failure(
        ctx: &StreamEventFailureContext<'_>,
    ) -> ClassifiedFailure {
        let redacted_frame = redact_secret(ctx.raw_frame, ctx.secret_to_redact);
        let extracted = extract_stream_event_observation(
            &redacted_frame,
            ctx.canonical,
            ctx.http_status_hint,
        );
        let matched = evaluate_upstream_error(
            ctx.channel_id,
            ctx.provider_code,
            ctx.channel_code,
            RuleSurface::SseEvent,
            ctx.auth_mode,
            &extracted,
        );
        let is_rate_limit = matches!(matched.api_status, AttestedWorkerApiStatus::UpstreamRateLimited)
            || matches!(
                matched.policy.account_effect,
                AccountFailureEffect::CooldownRateLimit
            );
        let empty_headers = HeaderMap::new();
        let headers = ctx.response_headers.unwrap_or(&empty_headers);
        let rate_limit = analyze_rate_limit(
            ctx.pinned,
            headers,
            None,
            None,
            None,
            &redacted_frame,
            ctx.provider_code,
            ctx.channel_code,
            ctx.model,
            extracted
                .http_status
                .unwrap_or(if is_rate_limit { 429 } else { 0 }),
            ctx.now_millis,
            is_rate_limit,
        );
        let audit_body = truncate_utf8_bytes(&redacted_frame, MAX_AUDIT_UPSTREAM_BODY_BYTES);
        let diagnostic = format!(
            "provider={} channel={} protocol={} stream_event_status={:?}",
            ctx.provider_code,
            ctx.channel_code,
            ctx.protocol.as_str(),
            extracted.http_status
        );
        build_classified_failure(
            matched.api_status,
            matched.policy,
            rate_limit,
            extracted.http_status,
            extracted.upstream_error_code,
            audit_body,
            diagnostic,
            None,
        )
    }

    /// Classify an OAuth refresh endpoint rejection using Relay-delivered
    /// per-channel upstream error rules.
    pub(crate) fn classify_oauth_refresh_failure(
        ctx: &OAuthRefreshFailureContext<'_>,
    ) -> ClassifiedFailure {
        let redacted_body = redact_secret(ctx.body, ctx.secret_to_redact);
        let extracted =
            extract_oauth_refresh_observation(ctx.status, &redacted_body, ctx.cpa_error_kind);
        let matched = evaluate_upstream_error(
            ctx.channel_id,
            ctx.provider_code,
            ctx.channel_code,
            RuleSurface::OAuthRefresh,
            ctx.auth_mode,
            &extracted,
        );
        let is_rate_limit = matches!(matched.api_status, AttestedWorkerApiStatus::UpstreamRateLimited)
            || matches!(
                matched.policy.account_effect,
                AccountFailureEffect::CooldownRateLimit
            );
        let rate_limit = analyze_rate_limit(
            ctx.pinned,
            ctx.headers,
            ctx.extra_headers,
            ctx.extra_quota_snapshot,
            ctx.extra_retry_after_ms,
            &redacted_body,
            ctx.provider_code,
            ctx.channel_code,
            None,
            ctx.status,
            ctx.now_millis,
            is_rate_limit,
        );
        let audit_body = truncate_utf8_bytes(&redacted_body, MAX_AUDIT_UPSTREAM_BODY_BYTES);
        let diagnostic = format!(
            "oauth_refresh provider={} channel={} http_status={}",
            ctx.provider_code, ctx.channel_code, ctx.status
        );
        build_classified_failure(
            matched.api_status,
            matched.policy,
            rate_limit,
            Some(ctx.status),
            extracted.upstream_error_code,
            audit_body,
            diagnostic,
            extracted.description,
        )
    }

    /// Deterministically classify any `AttestedWorkerApiStatus` into an
    /// `UpstreamFailureDecision`.
    pub(crate) fn classify_status(
        status: AttestedWorkerApiStatus,
        diagnostic: impl Into<String>,
    ) -> UpstreamFailureDecision {
        let policy = classify_api_status(status);
        UpstreamFailureDecision {
            disposition: policy.disposition,
            account_effect: policy.account_effect,
            canonical_error_code: status.error_code().to_string(),
            canonical_biz_code: status.biz_code(),
            canonical_http_code: status.http_code(),
            safe_message: status.message().to_string(),
            retry_at_unix_millis: 0,
            affects_account_health: policy.affects_account_health,
            transient_rate_limit: false,
            record_account_error_event: policy.record_account_error_event,
            limit_targets: Vec::new(),
            upstream_status_code: 0,
            upstream_error_code: String::new(),
            audit_upstream_body: String::new(),
            diagnostic: truncate_utf8_bytes(&diagnostic.into(), MAX_AUDIT_UPSTREAM_BODY_BYTES),
        }
    }

    /// Classify any `AttestedWorkerError` into an authoritative
    /// `UpstreamFailureDecision`, recursively unwrapping `ObservedTransport`
    /// first so transport-observed `RemoteRejected` / upstream errors never
    /// lose their identity.
    pub(crate) fn classify_worker_error(error: &AttestedWorkerError) -> UpstreamFailureDecision {
        let unwrapped = unwrap_observed_transport(error);

        if let Some(decision) = unwrapped.failure_decision() {
            let mut cloned = decision.clone();
            if cloned.diagnostic.is_empty()
                && let Some(fp) = unwrapped.fingerprint_diagnostic()
            {
                cloned.diagnostic = truncate_utf8_bytes(&fp, MAX_AUDIT_UPSTREAM_BODY_BYTES);
            }
            return cloned;
        }

        if let AttestedWorkerError::RemoteRejected {
            identity,
            upstream_status_code,
            details,
            ..
        } = unwrapped
        {
            let policy = classify_remote_identity(identity);
            return UpstreamFailureDecision {
                disposition: policy.disposition,
                account_effect: policy.account_effect,
                canonical_error_code: identity.error_code().to_string(),
                canonical_biz_code: identity.biz_code(),
                canonical_http_code: identity.http_code(),
                safe_message: identity.message().to_string(),
                retry_at_unix_millis: details
                    .as_deref()
                    .and_then(|d| d.retry_at_unix_millis())
                    .unwrap_or(0),
                affects_account_health: policy.affects_account_health,
                transient_rate_limit: false,
                record_account_error_event: policy.record_account_error_event,
                limit_targets: Vec::new(),
                upstream_status_code: upstream_status_code.unwrap_or(0),
                upstream_error_code: details
                    .as_deref()
                    .and_then(|d| d.code())
                    .map(sanitize_upstream_error_code)
                    .unwrap_or_default(),
                audit_upstream_body: details
                    .as_deref()
                    .and_then(|d| d.body())
                    .map(|body| truncate_utf8_bytes(body, MAX_AUDIT_UPSTREAM_BODY_BYTES))
                    .unwrap_or_default(),
                diagnostic: truncate_utf8_bytes(
                    &unwrapped.to_string(),
                    MAX_AUDIT_UPSTREAM_BODY_BYTES,
                ),
            };
        }

        let status = unwrapped
            .upstream_error_status()
            .unwrap_or_else(|| unwrapped.status());
        let policy = classify_api_status(status);
        let diagnostic = unwrapped
            .fingerprint_diagnostic()
            .unwrap_or_else(|| unwrapped.to_string());
        UpstreamFailureDecision {
            disposition: policy.disposition,
            account_effect: policy.account_effect,
            canonical_error_code: status.error_code().to_string(),
            canonical_biz_code: status.biz_code(),
            canonical_http_code: status.http_code(),
            safe_message: status.message().to_string(),
            retry_at_unix_millis: unwrapped.retry_at_unix_millis().unwrap_or(0),
            affects_account_health: policy.affects_account_health,
            transient_rate_limit: false,
            record_account_error_event: policy.record_account_error_event,
            limit_targets: Vec::new(),
            upstream_status_code: unwrapped.upstream_status_code().unwrap_or(0),
            upstream_error_code: unwrapped
                .upstream_code()
                .map(sanitize_upstream_error_code)
                .unwrap_or_default(),
            audit_upstream_body: unwrapped
                .upstream_body()
                .map(|body| truncate_utf8_bytes(body, MAX_AUDIT_UPSTREAM_BODY_BYTES))
                .unwrap_or_default(),
            diagnostic: truncate_utf8_bytes(&diagnostic, MAX_AUDIT_UPSTREAM_BODY_BYTES),
        }
    }

    /// Extract structured quota windows captured alongside any `AttestedWorkerError`.
    pub(crate) fn quota_windows_from_worker_error(
        error: &AttestedWorkerError,
    ) -> Vec<QuotaWindowSnapshot> {
        unwrap_observed_transport(error).quota_windows().to_vec()
    }
}

fn evaluate_upstream_error(
    channel_id: &str,
    provider_code: &str,
    channel_code: &str,
    surface: RuleSurface,
    auth_mode: PartnerCredentialAuthMode,
    extracted: &ExtractedUpstreamError,
) -> MatchedRuleAction {
    let obs = extracted.as_observation();
    match crate::domain::upstream_error_rules::current() {
        Ok(rules) => rules
            .evaluate(
                channel_id,
                provider_code,
                channel_code,
                surface,
                auth_mode,
                &obs,
            )
            .unwrap_or_else(unclassified_action),
        Err(error) => {
            tracing::error!(
                channel_id,
                provider_code,
                channel_code,
                error = %error,
                "Upstream error rules are not loaded; emitting unclassified failure decision"
            );
            unclassified_action()
        }
    }
}

fn unclassified_action() -> MatchedRuleAction {
    MatchedRuleAction {
        api_status: AttestedWorkerApiStatus::UpstreamErrorUnclassified,
        policy: disposition::COOLDOWN_UNCLASSIFIED,
    }
}

fn unwrap_observed_transport(mut error: &AttestedWorkerError) -> &AttestedWorkerError {
    while let AttestedWorkerError::ObservedTransport { source, .. } = error {
        error = source.as_ref();
    }
    error
}

fn format_http_diagnostic(ctx: &HttpFailureContext<'_>) -> String {
    match (ctx.operation, ctx.model) {
        (Some(op), Some(model)) => format!(
            "provider={} channel={} operation={} model={} http_status={}",
            ctx.provider_code,
            ctx.channel_code,
            op.wire_name(),
            model,
            ctx.status
        ),
        (Some(op), None) => format!(
            "provider={} channel={} operation={} http_status={}",
            ctx.provider_code,
            ctx.channel_code,
            op.wire_name(),
            ctx.status
        ),
        (None, Some(model)) => format!(
            "provider={} channel={} model={} http_status={}",
            ctx.provider_code, ctx.channel_code, model, ctx.status
        ),
        (None, None) => format!(
            "provider={} channel={} http_status={}",
            ctx.provider_code, ctx.channel_code, ctx.status
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_classified_failure(
    api_status: AttestedWorkerApiStatus,
    policy: StatusPolicy,
    rate_limit: RateLimitAnalysis,
    upstream_status_code: Option<u16>,
    upstream_error_code: Option<String>,
    audit_body: String,
    diagnostic: String,
    description: Option<String>,
) -> ClassifiedFailure {
    let carries_targets = matches!(
        policy.account_effect,
        AccountFailureEffect::CooldownRateLimit | AccountFailureEffect::BlockQuota
    );
    let carries_retry_at = !matches!(
        policy.account_effect,
        AccountFailureEffect::CooldownAccountUnclassified
    ) && (carries_targets
        || matches!(
            policy.account_effect,
            AccountFailureEffect::CooldownConcurrency
                | AccountFailureEffect::CooldownModelTransient
        )
        || matches!(
            policy.disposition,
            FailureDisposition::RetrySameAccount | FailureDisposition::SwitchAccountTransient
        ));

    let limit_targets = if carries_targets {
        rate_limit.limit_targets
    } else {
        Vec::new()
    };
    let retry_at_unix_millis = if carries_retry_at {
        rate_limit.primary_retry_at_unix_millis
    } else {
        0
    };
    let transient_rate_limit = matches!(
        policy.account_effect,
        AccountFailureEffect::CooldownRateLimit
    ) && rate_limit.transient_rate_limit;

    let sanitized_code = upstream_error_code
        .as_deref()
        .map(sanitize_upstream_error_code)
        .filter(|value| !value.is_empty());

    let decision = UpstreamFailureDecision {
        disposition: policy.disposition,
        account_effect: policy.account_effect,
        canonical_error_code: api_status.error_code().to_string(),
        canonical_biz_code: api_status.biz_code(),
        canonical_http_code: api_status.http_code(),
        safe_message: api_status.message().to_string(),
        retry_at_unix_millis,
        affects_account_health: policy.affects_account_health,
        transient_rate_limit,
        record_account_error_event: policy.record_account_error_event,
        limit_targets,
        upstream_status_code: upstream_status_code.unwrap_or(0),
        upstream_error_code: sanitized_code.clone().unwrap_or_default(),
        audit_upstream_body: audit_body.clone(),
        diagnostic: truncate_utf8_bytes(&diagnostic, MAX_AUDIT_UPSTREAM_BODY_BYTES),
    };

    ClassifiedFailure {
        api_status,
        decision,
        quota_windows: rate_limit.quota_windows,
        quota_windows_authoritative: rate_limit.quota_windows_authoritative,
        upstream_status_code,
        upstream_error_code: sanitized_code,
        audit_upstream_body: (!audit_body.is_empty()).then_some(audit_body),
        retry_at_unix_millis: (retry_at_unix_millis > 0).then_some(retry_at_unix_millis),
        description,
    }
}
