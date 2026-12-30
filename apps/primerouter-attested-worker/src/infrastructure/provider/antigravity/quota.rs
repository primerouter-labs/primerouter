use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{LimitTargetKind, QuotaWindowSnapshot, QuotaWindowStatus};
use chrono::DateTime;
use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuotaBucket {
    #[serde(default)]
    bucket_id: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    window: String,
    disabled: Option<bool>,
    #[serde(flatten)]
    balance: QuotaBalance,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuotaBalance {
    remaining_fraction: Option<f64>,
    reset_time: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuotaGroup {
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    buckets: Vec<QuotaBucket>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuotaSummary {
    #[serde(default)]
    buckets: Vec<QuotaBucket>,
    #[serde(default)]
    groups: Vec<QuotaGroup>,
}

pub(super) fn model_windows(
    models: &Map<String, Value>,
) -> AttestedWorkerResult<Vec<QuotaWindowSnapshot>> {
    let mut windows = Vec::new();
    for (model, entry) in models {
        if let Some(quota) = entry.get("quotaInfo").filter(|quota| !quota.is_null()) {
            let balance: QuotaBalance =
                serde_json::from_value(quota.clone()).map_err(decode_error)?;
            let scope_model_name = entry
                .get("displayName")
                .or_else(|| entry.get("display_name"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string);
            if let Some(window) = build_window(
                "5h",
                Some(300),
                LimitTargetKind::Model,
                model.clone(),
                None,
                scope_model_name,
                &balance,
            )? {
                windows.push(window);
            }
        }
    }
    Ok(windows)
}

pub(super) fn group_windows(body: &str) -> AttestedWorkerResult<Vec<QuotaWindowSnapshot>> {
    let summary: QuotaSummary = serde_json::from_str(body).map_err(decode_error)?;
    let mut windows = Vec::new();
    for group in summary.groups {
        let group_name = group.display_name.trim().to_string();
        for bucket in group.buckets {
            push_bucket_window(
                &mut windows,
                bucket,
                (!group_name.is_empty()).then_some(group_name.as_str()),
            )?;
        }
    }
    for bucket in summary.buckets {
        let fallback_name = bucket.display_name.trim().to_string();
        push_bucket_window(
            &mut windows,
            bucket,
            (!fallback_name.is_empty()).then_some(fallback_name.as_str()),
        )?;
    }
    Ok(windows)
}

const MINUTES_PER_WEEK: u32 = 7 * 24 * 60;
const MINUTES_PER_5H: u32 = 5 * 60;

fn push_bucket_window(
    windows: &mut Vec<QuotaWindowSnapshot>,
    bucket: QuotaBucket,
    limit_group: Option<&str>,
) -> AttestedWorkerResult<()> {
    if bucket.disabled == Some(true) {
        return Ok(());
    }
    let normalized = bucket.window.trim().to_ascii_lowercase();
    let (code, duration_minutes) = match normalized.as_str() {
        "weekly" | "7d" => ("7d", Some(MINUTES_PER_WEEK)),
        "5h" => ("5h", Some(MINUTES_PER_5H)),
        other if !other.is_empty() => (other, None),
        _ => ("unknown", None),
    };
    let bucket_id = bucket.bucket_id.trim();
    let group_key = if !bucket_id.is_empty() {
        bucket_id
    } else if let Some(group) = limit_group {
        group
    } else {
        code
    };
    if let Some(window) = build_window(
        code,
        duration_minutes,
        LimitTargetKind::ModelGroup,
        group_key.to_string(),
        limit_group.map(str::to_string),
        None,
        &bucket.balance,
    )? {
        windows.push(window);
    }
    Ok(())
}

fn build_window(
    code: &str,
    duration_minutes: Option<u32>,
    target_kind: LimitTargetKind,
    target_key: String,
    upstream_limit_group: Option<String>,
    scope_model_name: Option<String>,
    balance: &QuotaBalance,
) -> AttestedWorkerResult<Option<QuotaWindowSnapshot>> {
    let Some(fraction) = balance.remaining_fraction else {
        return Ok(None);
    };
    let remaining_percent = (fraction * 100.0).clamp(0.0, 100.0);
    let used_percent = (100.0 - remaining_percent).clamp(0.0, 100.0);
    let reset_at_unix_millis = balance
        .reset_time
        .as_deref()
        .map(DateTime::parse_from_rfc3339)
        .transpose()
        .map_err(decode_error)?
        .and_then(|time| u64::try_from(time.timestamp_millis()).ok())
        .unwrap_or(0);
    let exhausted = fraction <= 0.0;
    Ok(Some(QuotaWindowSnapshot {
        window_code: code.to_string(),
        target_kind,
        target_key,
        status: if exhausted {
            QuotaWindowStatus::Exhausted
        } else {
            QuotaWindowStatus::Ok
        },
        used_percent: Some(used_percent),
        remaining_percent: Some(remaining_percent),
        threshold_exceeded: Some(exhausted),
        reset_at_unix_millis,
        authoritative: true,
        upstream_limit_group,
        quota_detail_json: None,
        duration_minutes,
        scope_model_name,
    }))
}

pub(super) fn decode_error(error: impl std::fmt::Display) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
        "decode Antigravity quota observation",
        error.to_string(),
    )
}
