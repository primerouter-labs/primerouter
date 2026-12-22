use crate::domain::error::AttestedWorkerError;
use primerouter_trust::{Usage, UsageReceiptOutcome, UsageReceiptOutcomeStatus};
use serde_json::{Map, Value};

/// A signature authenticates the receipt, not the provenance of estimated tokens.
/// Keep independently observed output/search units from legacy synthetic envelopes.
pub(crate) fn receipt_usage(usage: Usage) -> Usage {
    if !matches!(
        usage.usage_format(),
        primerouter_trust::SYNTHETIC_USAGE_FORMAT
            | "primerouter.synthetic.usage"
            | "primerouter.unknown.usage"
    ) {
        return usage;
    }
    let mut measured = serde_json::json!({"measurement_status": "unknown"});
    if let Ok(raw) = serde_json::from_str::<Value>(usage.as_str()) {
        for key in [
            "primerouter_image",
            "primerouter_search",
            "server_tool_use",
            "primerouter_upstream_attempts",
            "measurement_scope",
            "meteringEvent",
            "meteringEvents",
        ] {
            if let Some(value) = raw.get(key) {
                measured[key] = value.clone();
            }
        }
    }
    Usage::with_format("primerouter.unknown.usage", measured.to_string())
}

pub(crate) fn merge_usage_fields(current: &mut Map<String, Value>, update: &Map<String, Value>) {
    for (key, value) in update {
        if let (Some(current_child), Some(update_child)) = (
            current.get_mut(key).and_then(Value::as_object_mut),
            value.as_object(),
        ) {
            merge_usage_fields(current_child, update_child);
        } else if !value.is_null() {
            let would_clobber_positive = value.as_u64() == Some(0)
                && current
                    .get(key)
                    .and_then(Value::as_u64)
                    .is_some_and(|existing| existing > 0);
            if !would_clobber_positive {
                current.insert(key.clone(), value.clone());
            }
        }
    }
}

pub(crate) fn outcome_from_attested_worker_error(
    error: &AttestedWorkerError,
    error_event_emitted: bool,
) -> UsageReceiptOutcome {
    UsageReceiptOutcome {
        status: UsageReceiptOutcomeStatus::Failed,
        error_code: Some(error.error_code().to_string()),
        biz_code: Some(error.biz_code()),
        http_code: Some(error.http_code()),
        message: Some(error.safe_message().to_string()),
        diagnostic: Some(error.internal_diagnostic()),
        upstream_error_code: error.upstream_code().map(sanitize_error_code),
        upstream_status_code: error.upstream_status_code(),
        error_event_emitted,
        terminal_event: Some("transport_error".to_string()),
    }
}

fn sanitize_error_code(code: &str) -> String {
    code.trim().chars().take(128).collect()
}

/// Count independently observed outputs once even when terminal snapshots repeat them.
pub(crate) fn enrich_image_usage(
    value: &mut Value,
    outputs: &std::collections::BTreeMap<String, Value>,
    metadata: &Map<String, Value>,
) {
    if outputs.is_empty() {
        return;
    }
    let mut image = metadata.clone();
    image.insert("count".into(), serde_json::json!(outputs.len()));
    image.insert(
        "outputs".into(),
        Value::Array(outputs.values().cloned().collect()),
    );
    value["primerouter_image"] = Value::Object(image);
}
