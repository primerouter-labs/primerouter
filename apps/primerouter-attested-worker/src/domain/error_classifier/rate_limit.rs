//! Rate-limit, retry-after, quota-window, and scoped limit-target extraction.
//!
//! Delegates all vendor-private rate-limit header, quota-window, codename, and response-body
//! parsing to WASM `aux.observe` via `PinnedFingerprintBundle`, retaining only generic
//! standard RFC HTTP `Retry-After` + generic JSON `retry_after` fallback when no pinned
//! bundle is available.

use super::decision::{LimitTargetKind, QuotaWindowSnapshot, QuotaWindowStatus, RateLimitTarget};
use crate::domain::compatibility::PinnedFingerprintBundle;
use crate::domain::error::{AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus};
use chrono::{DateTime, NaiveDateTime};
use primerouter_compat_contract::WireHeader;
use primerouter_compat_contract::auxiliary::{
    AuxObserve, LimitTargetKind as ContractTargetKind, ObserveOpInput, ObserveOpOutput,
    QuotaWindowSnapshot as ContractQuotaWindowSnapshot, QuotaWindowStatus as ContractWindowStatus,
    RateLimitTargetObservation, VendorQuotaSource as ContractQuotaSource,
};
use reqwest::header::HeaderMap;
use serde_json::Value;
use std::collections::BTreeMap;

const TRANSIENT_RATE_LIMIT_MAX_RETRY_AFTER_MILLIS: u64 = 5 * 60 * 1_000;
const UNIX_SECONDS_UPPER_BOUND: u64 = 10_000_000_000;

#[derive(Debug, Clone, Default)]
pub(crate) struct RateLimitAnalysis {
    pub(crate) limit_targets: Vec<RateLimitTarget>,
    pub(crate) primary_retry_at_unix_millis: u64,
    pub(crate) transient_rate_limit: bool,
    pub(crate) quota_windows: Vec<QuotaWindowSnapshot>,
    pub(crate) quota_windows_authoritative: bool,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum VendorQuotaSource {
    CodexWham,
    ClaudeOAuth,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct VendorQuotaObservation {
    pub(crate) windows: Vec<QuotaWindowSnapshot>,
    pub(crate) authoritative: bool,
    pub(crate) observed_account_tier: Option<String>,
}

/// Typed ABI v1 adapter delegating vendor-private WHAM / Claude OAuth usage payload parsing
/// to WASM `aux.observe` (`ExtractVendorQuotaSnapshot`).
pub(crate) fn extract_vendor_quota_snapshot(
    pinned: &PinnedFingerprintBundle,
    source: VendorQuotaSource,
    body: &str,
    _headers: &HeaderMap,
    now_millis: u64,
) -> AttestedWorkerResult<VendorQuotaObservation> {
    let contract_source = match source {
        VendorQuotaSource::CodexWham => ContractQuotaSource::CodexWham,
        VendorQuotaSource::ClaudeOAuth => ContractQuotaSource::ClaudeOAuth,
    };
    let output = crate::infrastructure::compatibility::invoke_pinned_typed::<AuxObserve>(
        pinned,
        &ObserveOpInput::ExtractVendorQuotaSnapshot {
            source: contract_source,
            body: body.to_string(),
            now_unix_millis: now_millis,
        },
    )?;
    let ObserveOpOutput::VendorQuotaSnapshot {
        windows,
        account_tier,
    } = output
    else {
        return Ok(VendorQuotaObservation::default());
    };
    let authoritative = windows.iter().any(|window| window.authoritative);
    let mapped_windows = windows
        .into_iter()
        .map(map_contract_quota_window)
        .collect();
    let observed_account_tier = account_tier
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    Ok(VendorQuotaObservation {
        windows: mapped_windows,
        authoritative,
        observed_account_tier,
    })
}

/// Extract safe rate-limit headers to forward to callers, delegating vendor-specific
/// header recognition to WASM `aux.observe` (`ExtractRateLimitHeaders`) when pinned.
pub(crate) fn extract_client_rate_limit_headers(
    pinned: Option<&PinnedFingerprintBundle>,
    headers: &HeaderMap,
) -> BTreeMap<String, String> {
    if headers.is_empty() {
        return BTreeMap::new();
    }
    if let Some(pinned) = pinned {
        let wire_headers = wire_headers_from_map(headers);
        if !wire_headers.is_empty() {
            match crate::infrastructure::compatibility::invoke_pinned_typed::<AuxObserve>(
                pinned,
                &ObserveOpInput::ExtractRateLimitHeaders {
                    headers: wire_headers,
                    now_unix_millis: now_unix_millis_best_effort(),
                },
            ) {
                Ok(ObserveOpOutput::RateLimitHeaders {
                    client_rate_limit_headers,
                    ..
                }) => return client_rate_limit_headers,
                Ok(other) => {
                    tracing::warn!(
                        operation = "aux.observe.extract_rate_limit_headers",
                        unexpected_output = ?other,
                        "WASM AuxObserve returned unexpected output extracting client rate-limit headers; falling back to generic Retry-After"
                    );
                }
                Err(error) => {
                    tracing::warn!(
                        operation = "aux.observe.extract_rate_limit_headers",
                        error = %error,
                        "WASM AuxObserve failed extracting client rate-limit headers; falling back to generic Retry-After"
                    );
                }
            }
        }
    }
    // Generic standard RFC HTTP fallback when no pinned bundle is present.
    let mut out = BTreeMap::new();
    if let Some(value) = headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        out.insert("retry-after".to_string(), value.to_string());
    }
    out
}

/// Extract typed quota-window observations from HTTP response headers via WASM `aux.observe`.
pub(crate) fn extract_quota_windows_from_headers(
    pinned: Option<&PinnedFingerprintBundle>,
    headers: &HeaderMap,
    now_millis: u64,
) -> Vec<QuotaWindowSnapshot> {
    let Some(pinned) = pinned else {
        return Vec::new();
    };
    if headers.is_empty() {
        return Vec::new();
    }
    let wire_headers = wire_headers_from_map(headers);
    extract_quota_windows_via_wasm(pinned, wire_headers, now_millis)
}

/// Extract typed quota-window observations from a lowercase header map via WASM `aux.observe`.
pub(crate) fn extract_quota_windows_from_map(
    pinned: Option<&PinnedFingerprintBundle>,
    headers: &BTreeMap<String, String>,
    now_millis: u64,
) -> Vec<QuotaWindowSnapshot> {
    let Some(pinned) = pinned else {
        return Vec::new();
    };
    if headers.is_empty() {
        return Vec::new();
    }
    let wire_headers = wire_headers_from_btree(headers);
    extract_quota_windows_via_wasm(pinned, wire_headers, now_millis)
}

fn extract_quota_windows_via_wasm(
    pinned: &PinnedFingerprintBundle,
    wire_headers: Vec<WireHeader>,
    now_millis: u64,
) -> Vec<QuotaWindowSnapshot> {
    if wire_headers.is_empty() {
        return Vec::new();
    }
    let quota_windows = match crate::infrastructure::compatibility::invoke_pinned_typed::<AuxObserve>(
        pinned,
        &ObserveOpInput::ExtractRateLimitHeaders {
            headers: wire_headers,
            now_unix_millis: now_millis,
        },
    ) {
        Ok(ObserveOpOutput::RateLimitHeaders { quota_windows, .. }) => quota_windows,
        Ok(other) => {
            tracing::warn!(
                operation = "aux.observe.extract_quota_windows",
                unexpected_output = ?other,
                "WASM AuxObserve returned unexpected output extracting quota windows from headers"
            );
            return Vec::new();
        }
        Err(error) => {
            tracing::warn!(
                operation = "aux.observe.extract_quota_windows",
                error = %error,
                "WASM AuxObserve failed extracting quota windows from headers"
            );
            return Vec::new();
        }
    };
    quota_windows
        .into_iter()
        .map(map_contract_quota_window)
        .collect()
}

/// Convert a structured schema-v1 `quota_snapshot` JSON object into typed
/// `QuotaWindowSnapshot` entries plus its `authoritative` flag.
pub(crate) fn extract_structured_quota_windows(
    snapshot: &Value,
    _now_millis: u64,
) -> (Vec<QuotaWindowSnapshot>, bool) {
    let Some(obj) = snapshot.as_object() else {
        return (Vec::new(), false);
    };
    let root = obj
        .get("quota_snapshot")
        .and_then(Value::as_object)
        .unwrap_or(obj);
    if root.get("schema_version").and_then(Value::as_i64) != Some(1) {
        return (Vec::new(), false);
    }
    let authoritative = root
        .get("authoritative")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let windows = root
        .get("windows")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| decode_structured_quota_window(item, authoritative))
                .collect()
        })
        .unwrap_or_default();
    (windows, authoritative)
}

/// Unified rate-limit, retry-at, quota-window, and scoped-target analyzer.
///
/// Delegates vendor-specific response analysis to WASM `aux.observe`
/// (`AnalyzeRateLimitResponse`) when `pinned` is present, falling back to generic
/// standard RFC HTTP `Retry-After` and generic JSON `retry_after` parsing otherwise.
#[allow(clippy::too_many_arguments)]
pub(crate) fn analyze_rate_limit(
    pinned: Option<&PinnedFingerprintBundle>,
    headers: &HeaderMap,
    extra_headers: Option<&BTreeMap<String, String>>,
    extra_quota_snapshot: Option<&Value>,
    extra_retry_after_ms: Option<u64>,
    body: &str,
    provider_code: &str,
    channel_code: &str,
    model: Option<&str>,
    status_code: u16,
    now_millis: u64,
    is_rate_limit_status: bool,
) -> RateLimitAnalysis {
    let mut header_map = normalize_headers(headers);
    if let Some(extra) = extra_headers {
        for (k, v) in extra {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if !key.is_empty() && !val.is_empty() {
                header_map.insert(key, val.to_string());
            }
        }
    }
    if let Some(ms) = extra_retry_after_ms
        && ms > 0
        && !header_map.contains_key("retry-after-ms")
    {
        header_map.insert("retry-after-ms".to_string(), ms.to_string());
    }

    let mut analysis = if let Some(pinned) = pinned {
        let effective_status_code = if is_rate_limit_status {
            429
        } else {
            status_code
        };
        let input = ObserveOpInput::AnalyzeRateLimitResponse {
            provider: provider_code.to_string(),
            channel: (!channel_code.trim().is_empty()).then(|| channel_code.to_string()),
            model: model.map(str::to_string),
            status_code: effective_status_code,
            headers: wire_headers_from_btree(&header_map),
            body: body.to_string(),
            now_unix_millis: now_millis,
        };
        match crate::infrastructure::compatibility::invoke_pinned_typed::<AuxObserve>(
            pinned, &input,
        ) {
            Ok(ObserveOpOutput::RateLimitAnalysis {
                limit_targets,
                primary_retry_at_unix_millis,
                transient_rate_limit,
                quota_windows,
                quota_windows_authoritative,
                ..
            }) => RateLimitAnalysis {
                limit_targets: limit_targets
                    .into_iter()
                    .map(map_contract_limit_target)
                    .collect(),
                primary_retry_at_unix_millis,
                transient_rate_limit,
                quota_windows: quota_windows
                    .into_iter()
                    .map(map_contract_quota_window)
                    .collect(),
                quota_windows_authoritative,
            },
            Ok(other) => {
                tracing::warn!(
                    operation = "aux.observe.analyze_rate_limit_response",
                    provider = provider_code,
                    channel = channel_code,
                    status_code = effective_status_code,
                    unexpected_output = ?other,
                    "WASM AuxObserve returned unexpected output analyzing rate-limit response; falling back to generic Retry-After"
                );
                analyze_rate_limit_generic_fallback(
                    &header_map,
                    body,
                    now_millis,
                    is_rate_limit_status,
                )
            }
            Err(error) => {
                tracing::warn!(
                    operation = "aux.observe.analyze_rate_limit_response",
                    provider = provider_code,
                    channel = channel_code,
                    status_code = effective_status_code,
                    error = %error,
                    "WASM AuxObserve failed analyzing rate-limit response; falling back to generic Retry-After"
                );
                analyze_rate_limit_generic_fallback(
                    &header_map,
                    body,
                    now_millis,
                    is_rate_limit_status,
                )
            }
        }
    } else {
        analyze_rate_limit_generic_fallback(&header_map, body, now_millis, is_rate_limit_status)
    };

    if let Some(snapshot) = extra_quota_snapshot {
        merge_structured_quota_snapshot(&mut analysis, snapshot, now_millis);
    }

    analysis
}

/// Generic standard RFC HTTP `Retry-After` + generic JSON `retry_after` fallback
/// used only when no pinned WASM bundle is available.
fn analyze_rate_limit_generic_fallback(
    header_map: &BTreeMap<String, String>,
    body: &str,
    now_millis: u64,
    is_rate_limit_status: bool,
) -> RateLimitAnalysis {
    let retry_after_header = header_map
        .get("retry-after-ms")
        .and_then(|raw| parse_retry_after_ms(raw, now_millis))
        .or_else(|| {
            header_map
                .get("retry-after")
                .and_then(|raw| parse_retry_after_header(raw, now_millis))
        });

    let body_retry = parse_generic_body_retry_after(body, now_millis);
    let primary_retry_at_unix_millis = [body_retry, retry_after_header]
        .into_iter()
        .flatten()
        .max()
        .unwrap_or(0);

    let limit_targets = vec![RateLimitTarget {
        kind: LimitTargetKind::Account,
        key: String::new(),
        retry_at_unix_millis: primary_retry_at_unix_millis,
    }];

    let long_retry_after = retry_after_header.is_some_and(|retry_at| {
        retry_at.saturating_sub(now_millis) > TRANSIENT_RATE_LIMIT_MAX_RETRY_AFTER_MILLIS
    });
    let transient_rate_limit = is_rate_limit_status && body_retry.is_none() && !long_retry_after;

    RateLimitAnalysis {
        limit_targets,
        primary_retry_at_unix_millis,
        transient_rate_limit,
        quota_windows: Vec::new(),
        quota_windows_authoritative: false,
    }
}

fn parse_generic_body_retry_after(body: &str, now_millis: u64) -> Option<u64> {
    let payload = serde_json::from_str::<Value>(body).ok()?;
    let candidates = [
        payload.get("error").filter(|v| !v.is_null()),
        Some(&payload),
    ];
    for node in candidates.into_iter().flatten() {
        if let Some(raw_ms) = json_text(node, "retry_after_ms")
            && let Some(ts) = parse_retry_after_ms(&raw_ms, now_millis)
        {
            return Some(ts);
        }
        if let Some(raw) = json_text(node, "retry_after")
            && let Some(ts) = parse_retry_after_header(&raw, now_millis)
                .or_else(|| parse_epoch_or_iso_millis(&raw, now_millis))
        {
            return Some(ts);
        }
    }
    None
}

fn merge_structured_quota_snapshot(
    analysis: &mut RateLimitAnalysis,
    snapshot: &Value,
    now_millis: u64,
) {
    let (snap_windows, authoritative) = extract_structured_quota_windows(snapshot, now_millis);
    if snap_windows.is_empty() {
        return;
    }

    let mut merged: BTreeMap<(i32, String), RateLimitTarget> = BTreeMap::new();
    for target in analysis.limit_targets.drain(..) {
        merged
            .entry((target.kind as i32, target.key.clone()))
            .and_modify(|existing| {
                existing.retry_at_unix_millis = existing
                    .retry_at_unix_millis
                    .max(target.retry_at_unix_millis);
            })
            .or_insert(target);
    }

    let mut saw_exhausted_target = false;
    for window in &snap_windows {
        if window.status == QuotaWindowStatus::Exhausted {
            analysis.transient_rate_limit = false;
            if window.target_kind == LimitTargetKind::ModelGroup {
                continue;
            }
            saw_exhausted_target = true;
            let reset = future_reset_millis(window.reset_at_unix_millis, now_millis).unwrap_or(0);
            merged
                .entry((window.target_kind as i32, window.target_key.clone()))
                .and_modify(|existing| {
                    existing.retry_at_unix_millis = existing.retry_at_unix_millis.max(reset);
                })
                .or_insert(RateLimitTarget {
                    kind: window.target_kind,
                    key: window.target_key.clone(),
                    retry_at_unix_millis: reset,
                });
        }
    }

    analysis.limit_targets = merged.into_values().collect();
    if saw_exhausted_target {
        analysis.primary_retry_at_unix_millis = analysis
            .limit_targets
            .iter()
            .find(|target| target.kind == LimitTargetKind::Account)
            .or_else(|| analysis.limit_targets.first())
            .map(|target| target.retry_at_unix_millis)
            .unwrap_or(analysis.primary_retry_at_unix_millis);
    }

    analysis.quota_windows.extend(snap_windows);
    analysis.quota_windows_authoritative |= authoritative;
}

fn map_contract_target_kind(kind: ContractTargetKind) -> LimitTargetKind {
    match kind {
        ContractTargetKind::Account => LimitTargetKind::Account,
        ContractTargetKind::Model => LimitTargetKind::Model,
        ContractTargetKind::ModelFamily => LimitTargetKind::ModelFamily,
        ContractTargetKind::Capability => LimitTargetKind::Capability,
        ContractTargetKind::ModelCapability => LimitTargetKind::ModelCapability,
        ContractTargetKind::ModelGroup => LimitTargetKind::ModelGroup,
    }
}

fn map_contract_window_status(status: ContractWindowStatus) -> QuotaWindowStatus {
    match status {
        ContractWindowStatus::Ok => QuotaWindowStatus::Ok,
        ContractWindowStatus::Warning => QuotaWindowStatus::Warning,
        ContractWindowStatus::Exhausted => QuotaWindowStatus::Exhausted,
    }
}

fn map_contract_quota_window(window: ContractQuotaWindowSnapshot) -> QuotaWindowSnapshot {
    QuotaWindowSnapshot {
        window_code: window.window_code,
        target_kind: map_contract_target_kind(window.target_kind),
        target_key: window.target_key,
        status: map_contract_window_status(window.status),
        used_percent: window.used_percent,
        remaining_percent: window.remaining_percent,
        threshold_exceeded: window.threshold_exceeded,
        reset_at_unix_millis: window.reset_at_unix_millis,
        authoritative: window.authoritative,
        upstream_limit_group: window.upstream_limit_group,
        quota_detail_json: window.quota_detail_json,
        duration_minutes: window.duration_minutes,
        scope_model_name: window.scope_model_name,
    }
}

fn map_contract_limit_target(target: RateLimitTargetObservation) -> RateLimitTarget {
    RateLimitTarget {
        kind: map_contract_target_kind(target.target_kind),
        key: target.target_key,
        retry_at_unix_millis: target.retry_at_unix_millis,
    }
}

fn wire_headers_from_map(headers: &HeaderMap) -> Vec<WireHeader> {
    let mut out = Vec::with_capacity(headers.len());
    for (name, value) in headers {
        if let Ok(text) = value.to_str() {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                out.push(WireHeader::new(
                    name.as_str().to_ascii_lowercase(),
                    trimmed.to_string(),
                ));
            }
        }
    }
    out
}

fn wire_headers_from_btree(headers: &BTreeMap<String, String>) -> Vec<WireHeader> {
    headers
        .iter()
        .filter_map(|(name, value)| {
            let key = name.trim().to_ascii_lowercase();
            let val = value.trim();
            (!key.is_empty() && !val.is_empty()).then(|| WireHeader::new(key, val.to_string()))
        })
        .collect()
}

/// Parse standard RFC `Retry-After` header value: numeric seconds OR RFC-1123 / RFC-2822 HTTP-date.
pub(crate) fn parse_retry_after_header(value: &str, now_millis: u64) -> Option<u64> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(millis) = parse_after_seconds(trimmed, now_millis) {
        return Some(millis);
    }
    if let Ok(dt) = DateTime::parse_from_rfc2822(trimmed) {
        let ms = u64::try_from(dt.timestamp_millis()).ok()?;
        return future_reset_millis(ms, now_millis);
    }
    if let Ok(ndt) = NaiveDateTime::parse_from_str(trimmed, "%a, %d %b %Y %H:%M:%S GMT") {
        let ms = u64::try_from(ndt.and_utc().timestamp_millis()).ok()?;
        return future_reset_millis(ms, now_millis);
    }
    None
}

pub(crate) fn parse_retry_after_ms(value: &str, now_millis: u64) -> Option<u64> {
    let ms = value.trim().parse::<u64>().ok()?;
    if ms == 0 {
        return None;
    }
    future_reset_millis(now_millis.saturating_add(ms), now_millis)
}

pub(crate) fn parse_after_seconds(value: &str, now_millis: u64) -> Option<u64> {
    let secs = value.trim().parse::<f64>().ok()?;
    if !secs.is_finite() || secs <= 0.0 {
        return None;
    }
    let scaled = secs * 1_000.0;
    if !scaled.is_finite() || scaled >= u64::MAX as f64 {
        return None;
    }
    let delta_ms = scaled as u64;
    if delta_ms == 0 {
        return None;
    }
    future_reset_millis(now_millis.saturating_add(delta_ms), now_millis)
}

pub(crate) fn parse_epoch_or_iso_millis(raw: &str, now_millis: u64) -> Option<u64> {
    let millis = parse_raw_epoch_or_iso_millis(raw)?;
    future_reset_millis(millis, now_millis)
}

fn parse_raw_epoch_or_iso_millis(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(num) = trimmed.parse::<u64>()
        && num > 0
    {
        return if num > UNIX_SECONDS_UPPER_BOUND {
            Some(num)
        } else {
            num.checked_mul(1_000)
        };
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return u64::try_from(dt.timestamp_millis()).ok();
    }
    None
}

fn future_reset_millis(candidate_millis: u64, now_millis: u64) -> Option<u64> {
    (candidate_millis > now_millis).then_some(candidate_millis)
}

fn normalize_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (name, value) in headers {
        if let Ok(text) = value.to_str() {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                map.insert(name.as_str().to_ascii_lowercase(), trimmed.to_string());
            }
        }
    }
    map
}

fn decode_structured_quota_window(
    window: &Value,
    authoritative: bool,
) -> Option<QuotaWindowSnapshot> {
    if !window.is_object() {
        return None;
    }
    let duration_minutes = window
        .get("duration_minutes")
        .and_then(Value::as_u64)
        .filter(|&minutes| minutes > 0)
        .and_then(|minutes| u32::try_from(minutes).ok());
    let window_code = json_text(window, "window_code")
        .or_else(|| duration_minutes.map(|minutes| format!("{minutes}m")))
        .unwrap_or_default();
    let used_percent = window
        .get("used_percent")
        .and_then(json_f64_value)
        .map(|v| v.clamp(0.0, 100.0));
    let remaining_percent = window
        .get("remaining_percent")
        .and_then(json_f64_value)
        .map(|v| v.clamp(0.0, 100.0))
        .or_else(|| used_percent.map(|u| (100.0 - u).clamp(0.0, 100.0)));
    let reset_at_unix_millis = window
        .get("reset_at")
        .and_then(json_value_as_string)
        .and_then(|raw| parse_raw_epoch_or_iso_millis(&raw))
        .unwrap_or(0);
    let threshold_exceeded = window.get("threshold_exceeded").and_then(Value::as_bool);
    let status_raw = json_text(window, "status");
    let upstream_limit_group = json_text(window, "limit_group");
    let quota_detail_json = window
        .get("detail")
        .filter(|detail| detail.is_object())
        .and_then(|detail| serde_json::to_string(detail).ok());
    if window_code.is_empty()
        && duration_minutes.is_none()
        && used_percent.is_none()
        && remaining_percent.is_none()
        && reset_at_unix_millis == 0
        && status_raw.is_none()
        && quota_detail_json.is_none()
    {
        return None;
    }
    let status = parse_quota_window_status(status_raw.as_deref(), threshold_exceeded, used_percent);
    let scope = window.get("scope").filter(|s| s.is_object());
    let scope_model_name = scope.and_then(|s| json_text(s, "model_name"));
    let (target_kind, target_key) = scope
        .map(decode_window_target)
        .unwrap_or((LimitTargetKind::Account, String::new()));

    Some(QuotaWindowSnapshot {
        window_code,
        target_kind,
        target_key,
        status,
        used_percent,
        remaining_percent,
        threshold_exceeded,
        reset_at_unix_millis,
        authoritative,
        upstream_limit_group,
        quota_detail_json,
        duration_minutes,
        scope_model_name,
    })
}

fn decode_window_target(scope: &Value) -> (LimitTargetKind, String) {
    if let Some(group_bucket_id) = json_text(scope, "group_bucket_id") {
        return (LimitTargetKind::ModelGroup, group_bucket_id);
    }
    if let Some(family) = json_text(scope, "model_family").or_else(|| json_text(scope, "family")) {
        return (LimitTargetKind::ModelFamily, family);
    }
    let model = json_text(scope, "model_id")
        .or_else(|| json_text(scope, "model_name"))
        .or_else(|| json_text(scope, "model"));
    let capability = json_text(scope, "surface").or_else(|| json_text(scope, "capability"));
    match (model, capability) {
        (Some(m), Some(cap)) => (LimitTargetKind::ModelCapability, format!("{m}|{cap}")),
        (Some(m), None) => (LimitTargetKind::Model, m),
        (None, Some(cap)) => (LimitTargetKind::Capability, cap),
        (None, None) => (LimitTargetKind::Account, String::new()),
    }
}

fn parse_quota_window_status(
    status_raw: Option<&str>,
    threshold_exceeded: Option<bool>,
    used_percent: Option<f64>,
) -> QuotaWindowStatus {
    if let Some(raw) = status_raw {
        match raw.trim().to_ascii_lowercase().as_str() {
            "exhausted" | "rejected" => return QuotaWindowStatus::Exhausted,
            "warning" | "allowed_warning" => return QuotaWindowStatus::Warning,
            "ok" | "allowed" => return QuotaWindowStatus::Ok,
            _ => {}
        }
    }
    if threshold_exceeded == Some(true) || used_percent.is_some_and(|u| u >= 100.0) {
        QuotaWindowStatus::Exhausted
    } else if used_percent.is_some() {
        QuotaWindowStatus::Ok
    } else {
        QuotaWindowStatus::Unspecified
    }
}

fn json_text(node: &Value, key: &str) -> Option<String> {
    let value = node.get(key)?;
    json_value_as_string(value)
}

fn json_value_as_string(value: &Value) -> Option<String> {
    if value.is_null() {
        return None;
    }
    let text = match value {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

fn json_f64_value(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
        .filter(|v| v.is_finite())
}

pub(crate) fn now_unix_millis() -> AttestedWorkerResult<u64> {
    let duration = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::SystemTimeReadFailed,
                "read system clock for rate-limit observation",
                error,
            )
        })?;
    u64::try_from(duration.as_millis()).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::SystemTimeReadFailed,
            "represent system clock in unix milliseconds",
            error,
        )
    })
}

pub(crate) fn now_unix_millis_best_effort() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}
