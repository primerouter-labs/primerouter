//! Original upstream facts for one existing account attempt or realtime turn.
//!
//! Only the public host's raw-response observer writes this recording. Transport
//! adapters, content projections and signing share its handle; they must not
//! publish another copy of usage, model or terminal state. A platform delivery
//! failure is recorded separately from what the upstream actually returned.

use super::error::AttestedWorkerError;
use super::error_classifier::{ErrorClassifier, QuotaWindowSnapshot, UpstreamFailureDecision};
use super::usage_receipt::{enrich_image_usage, outcome_from_attested_worker_error};
use primerouter_trust::{Usage, UsageReceiptOutcome, UsageReceiptOutcomeStatus};
use serde_json::{Map, Value};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default, serde::Serialize)]
pub(crate) struct RawUsageObservation {
    pub(crate) usage: Option<Value>,
    pub(crate) searches: crate::domain::web_search_usage::WebSearchUsage,
    pub(crate) image_outputs: std::collections::BTreeMap<String, Value>,
    pub(crate) image_metadata: Map<String, Value>,
    pub(crate) image_request_context: Map<String, Value>,
    pub(crate) service_tier: Option<String>,
    pub(crate) speed: Option<String>,
    pub(crate) response_model: Option<String>,
    pub(crate) response_id: Option<String>,
    pub(crate) http_status: Option<u16>,
    pub(crate) stop_reason: Option<String>,
    pub(crate) stream_event_count: u64,
    pub(crate) response_wire_bytes: u64,
    pub(crate) response_shape: primerouter_compat_contract::session_step::AuxResponseShape,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) emitted_tool_calls: Vec<primerouter_compat_contract::session_step::AuxToolCallRef>,
    pub(crate) upstream: Option<primerouter_trust::UsageReceiptUpstream>,
    pub(crate) transport: Option<primerouter_trust::UsageReceiptTransport>,
    pub(crate) cpa_binary_sha256: Option<String>,
    pub(crate) format: Option<String>,
    pub(crate) outcome: Option<UsageReceiptOutcome>,
    pub(crate) terminal_failure: Option<UpstreamFailureDecision>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) quota_windows: Vec<QuotaWindowSnapshot>,
}
impl RawUsageObservation {
    pub(crate) fn observe_image_outputs(
        &mut self,
        outputs: &std::collections::BTreeMap<String, Value>,
    ) {
        for (identity, value) in outputs {
            match (self.image_outputs.get_mut(identity), value.as_object()) {
                (Some(Value::Object(current)), Some(update)) => {
                    super::usage_receipt::merge_usage_fields(current, update);
                }
                _ => {
                    self.image_outputs.insert(identity.clone(), value.clone());
                }
            }
        }
    }

    pub(crate) fn observe_outcome(&mut self, outcome: UsageReceiptOutcome) {
        // Later success markers cannot erase a failed/incomplete provider terminal.
        if self
            .outcome
            .as_ref()
            .is_none_or(|current| current.status == UsageReceiptOutcomeStatus::Completed)
            || outcome.status != UsageReceiptOutcomeStatus::Completed
        {
            self.outcome = Some(outcome);
        }
    }

    pub(crate) fn observe_terminal_failure(&mut self, decision: UpstreamFailureDecision) {
        if self
            .terminal_failure
            .as_ref()
            .is_none_or(|current| current.audit_upstream_body.is_empty())
        {
            self.terminal_failure = Some(decision);
        }
    }

    pub(crate) fn observe_quota_windows(&mut self, windows: Vec<QuotaWindowSnapshot>) {
        if !windows.is_empty() {
            self.quota_windows = windows;
        }
    }

    fn receipt_usage(self, format: &str) -> Usage {
        let observed = self.usage.is_some();
        let mut value = self
            .usage
            .unwrap_or_else(|| serde_json::json!({"measurement_status":"unknown"}));
        self.searches.enrich(&mut value);
        let mut image_metadata = self.image_request_context;
        image_metadata.extend(self.image_metadata);
        if !self.image_outputs.is_empty()
            && !image_metadata.contains_key("actualModel")
            && let Some(model) = self
                .response_model
                .as_deref()
                .map(str::trim)
                .filter(|model| !model.is_empty())
        {
            image_metadata.insert("actualModel".to_string(), serde_json::json!(model));
        }
        enrich_image_usage(&mut value, &self.image_outputs, &image_metadata);
        Usage::with_format(
            if observed {
                format
            } else {
                "primerouter.unknown.usage"
            },
            value.to_string(),
        )
    }
}

#[derive(Debug, Default)]
struct UpstreamFacts {
    call_started: bool,
    previous_calls: Vec<UpstreamCallFacts>,
    raw: RawUsageObservation,
    delivery_failure: Option<DeliveryFailure>,
}

#[derive(Clone, Debug, serde::Serialize)]
struct UpstreamCallFacts {
    raw: RawUsageObservation,
    delivery_failure: Option<DeliveryFailure>,
}

#[derive(Clone, Debug, serde::Serialize)]
struct DeliveryFailure {
    outcome: UsageReceiptOutcome,
    terminal_failure: Option<UpstreamFailureDecision>,
}

/// Write authority retained by the host for an existing attempt/turn.
/// Clones refer to the same recording, including across transport adapters.
#[derive(Clone, Debug, Default)]
pub(crate) struct UpstreamFactsRecorder {
    facts: Arc<Mutex<UpstreamFacts>>,
}

/// Read authority passed through content delivery and receipt signing.
/// There is intentionally no default constructor that could detach a result
/// from its attempt's recording.
#[derive(Clone, Debug)]
pub(crate) struct UpstreamFactsHandle {
    facts: Arc<Mutex<UpstreamFacts>>,
}

/// A coherent immutable view; derived receipt usage is never stored a second time.
#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct UpstreamFactsSnapshot {
    previous_calls: Vec<UpstreamCallFacts>,
    raw: RawUsageObservation,
    delivery_failure: Option<DeliveryFailure>,
}

impl UpstreamFactsRecorder {
    /// Process-local identity of the underlying authoritative allocation.
    pub(crate) fn allocation_identity(&self) -> String {
        format!("{:p}", Arc::as_ptr(&self.facts))
    }
    /// Start a real host send attempt within the existing account attempt/turn.
    /// This does not prove provider execution. Neither response.created nor
    /// attachment recovery is a send boundary.
    pub(crate) fn begin_upstream_call(&self) {
        let mut facts = self.facts.lock().unwrap_or_else(|p| p.into_inner());
        if facts.call_started {
            let next = RawUsageObservation {
                image_request_context: facts.raw.image_request_context.clone(),
                ..Default::default()
            };
            let raw = std::mem::replace(&mut facts.raw, next);
            let delivery_failure = facts.delivery_failure.take();
            facts.previous_calls.push(UpstreamCallFacts {
                raw,
                delivery_failure,
            });
        }
        facts.call_started = true;
    }

    pub(crate) fn handle(&self) -> UpstreamFactsHandle {
        UpstreamFactsHandle {
            facts: self.facts.clone(),
        }
    }

    /// Apply independent host parsing of original upstream bytes under one lock.
    /// The callback is synchronous and must not perform I/O or content conversion.
    pub(crate) fn record_upstream<R>(
        &self,
        record: impl FnOnce(&mut RawUsageObservation) -> R,
    ) -> R {
        let mut facts = self.facts.lock().unwrap_or_else(|p| p.into_inner());
        record(&mut facts.raw)
    }

    pub(crate) fn record_upstream_failure(&self, error: &AttestedWorkerError) {
        let decision = ErrorClassifier::classify_worker_error(error);
        let quota_windows = ErrorClassifier::quota_windows_from_worker_error(error);
        self.record_upstream(|raw| {
            if raw.outcome.is_none() {
                raw.observe_outcome(outcome_from_attested_worker_error(error, false));
            }
            raw.observe_terminal_failure(decision);
            raw.observe_quota_windows(quota_windows);
        });
    }

    pub(crate) fn record_classified_upstream_failure(
        &self,
        outcome: UsageReceiptOutcome,
        decision: UpstreamFailureDecision,
        quota_windows: Vec<QuotaWindowSnapshot>,
    ) {
        self.record_upstream(|raw| {
            raw.observe_outcome(outcome);
            raw.observe_terminal_failure(decision);
            raw.observe_quota_windows(quota_windows);
        });
    }

    pub(crate) fn record_upstream_outcome(&self, outcome: UsageReceiptOutcome) {
        self.record_upstream(|raw| raw.observe_outcome(outcome));
    }

    /// Explicit local cancellation is a delivery fact, not a provider terminal.
    /// It has no fabricated upstream error or error body and keeps raw usage.
    pub(crate) fn record_delivery_cancellation(&self) {
        let mut facts = self.facts.lock().unwrap_or_else(|p| p.into_inner());
        facts
            .delivery_failure
            .get_or_insert_with(|| DeliveryFailure {
                outcome: UsageReceiptOutcome {
                    status: UsageReceiptOutcomeStatus::Cancelled,
                    error_code: None,
                    biz_code: None,
                    http_code: None,
                    message: None,
                    diagnostic: None,
                    upstream_error_code: None,
                    upstream_status_code: None,
                    error_event_emitted: false,
                    terminal_event: Some(
                        super::usage_receipt::ReceiptTerminalEvent::ClientCancelled
                            .as_str()
                            .into(),
                    ),
                },
                terminal_failure: None,
            });
    }

    /// Record conversion/transport/delivery failure without changing raw facts.
    /// Call after rendering so the emitted-frame flag describes actual delivery.
    pub(crate) fn record_delivery_failure(
        &self,
        error: &AttestedWorkerError,
        error_event_emitted: bool,
        rendering_failure: Option<&str>,
    ) {
        let mut outcome = outcome_from_attested_worker_error(error, error_event_emitted);
        append_diagnostic(&mut outcome.diagnostic, rendering_failure);
        let failure = DeliveryFailure {
            outcome,
            terminal_failure: Some(ErrorClassifier::classify_worker_error(error)),
        };
        let mut facts = self.facts.lock().unwrap_or_else(|p| p.into_inner());
        match &mut facts.delivery_failure {
            Some(current) => {
                // Repeated delivery cleanup must not change the first cause.
                current.outcome.error_event_emitted |= error_event_emitted;
                append_diagnostic(&mut current.outcome.diagnostic, rendering_failure);
                if current
                    .terminal_failure
                    .as_ref()
                    .is_none_or(|decision| decision.audit_upstream_body.is_empty())
                    && failure
                        .terminal_failure
                        .as_ref()
                        .is_some_and(|decision| !decision.audit_upstream_body.is_empty())
                {
                    current.terminal_failure = failure.terminal_failure;
                }
            }
            None => facts.delivery_failure = Some(failure),
        }
    }
}

impl UpstreamFactsHandle {
    /// Read all receipt facts atomically; callers retain this one view while
    /// signing so a concurrent raw observation cannot mix different instants.
    pub(crate) fn snapshot(&self) -> UpstreamFactsSnapshot {
        let facts = self.facts.lock().unwrap_or_else(|p| p.into_inner());
        UpstreamFactsSnapshot {
            previous_calls: facts.previous_calls.clone(),
            raw: facts.raw.clone(),
            delivery_failure: facts.delivery_failure.clone(),
        }
    }
}

impl UpstreamFactsSnapshot {
    pub(crate) fn usage(&self) -> Usage {
        let current = self.raw.clone().receipt_usage(
            self.raw
                .format
                .as_deref()
                .unwrap_or("primerouter.unknown.usage"),
        );
        if self.previous_calls.is_empty() {
            return current;
        }
        // Each entry describes a host send attempt, not proof that the provider
        // executed it. Keep the original measurements/outcomes; error bodies
        // remain separate, as for a single send.
        let mut attempts = Vec::new();
        let mut all_entries: Vec<(bool, bool, &str, Value)> = Vec::new();
        for (raw, delivery) in self
            .previous_calls
            .iter()
            .map(|call| (&call.raw, call.delivery_failure.as_ref()))
            .chain(std::iter::once((&self.raw, self.delivery_failure.as_ref())))
        {
            let measured = raw
                .clone()
                .receipt_usage(raw.format.as_deref().unwrap_or("primerouter.unknown.usage"));
            let value: Value =
                serde_json::from_str(measured.as_str()).expect("host-generated usage JSON");
            let has_usage = raw.usage.is_some();
            let completed = delivery.is_none()
                && raw.outcome.as_ref().is_some_and(|outcome| {
                    matches!(
                        outcome.status,
                        UsageReceiptOutcomeStatus::Completed
                            | UsageReceiptOutcomeStatus::Incomplete
                    )
                });
            let stored_format = raw.format.as_deref().unwrap_or("primerouter.unknown.usage");
            attempts.push(serde_json::json!({
                "usage": &value,
                "format": measured.usage_format(),
                "measurementStatus": if has_usage { "observed" } else { "unknown" },
                "outcome": raw.outcome,
                "deliveryOutcome": delivery.map(|failure| &failure.outcome),
                "responseModel": raw.response_model,
                "responseId": raw.response_id,
                "upstream": raw.upstream,
                "serviceTier": raw.service_tier,
                "speed": raw.speed,
            }));
            all_entries.push((has_usage, completed, stored_format, value));
        }

        // When a retry succeeded after earlier failed pre-output send(s), do not fold
        // failed pre-output usage into the top-level counters (which would inflate
        // `contextTokens` into false 2x long-context pricing tiers). Every attempt
        // remains verbatim in `primerouter_upstream_attempts` above.
        let has_completed_usage = all_entries
            .iter()
            .any(|(has_usage, completed, _, _)| *has_usage && *completed);
        let mut format = None;
        let mut mixed_formats = false;
        let mut partial = false;
        let mut observed_usage_count = 0usize;
        let mut billed_measurements = Vec::new();
        let mut last_observed_index = None;
        for (has_usage, completed, stored_format, value) in &all_entries {
            if has_completed_usage && !*completed {
                continue;
            }
            if *has_usage {
                observed_usage_count += 1;
                if format.is_some_and(|existing| existing != *stored_format) {
                    mixed_formats = true;
                }
                format = Some(*stored_format);
                last_observed_index = Some(billed_measurements.len());
            } else {
                partial = true;
            }
            billed_measurements.push(value.clone());
        }
        // Different provider usage grammars never acquire one borrowed format.
        let mut total = if mixed_formats {
            preserve_non_token_units(&billed_measurements)
        } else {
            aggregate_send_counters(
                &billed_measurements,
                observed_usage_count,
                last_observed_index,
                &mut partial,
            )
        };
        total["measurement_status"] = Value::String(
            if mixed_formats || format.is_none() {
                "unknown"
            } else if partial {
                "partial"
            } else {
                "observed"
            }
            .into(),
        );
        total["measurement_scope"] = Value::String("host_send_attempts".into());
        total["primerouter_upstream_attempts"] = Value::Array(attempts);
        Usage::with_format(
            if mixed_formats {
                "primerouter.unknown.usage"
            } else {
                format.unwrap_or("primerouter.unknown.usage")
            },
            total.to_string(),
        )
    }

    pub(crate) fn cpa_binary_sha256(&self) -> Option<&str> {
        self.raw.cpa_binary_sha256.as_deref()
    }

    pub(crate) fn transport(&self) -> Option<&primerouter_trust::UsageReceiptTransport> {
        self.raw.transport.as_ref()
    }

    pub(crate) fn response_model(&self) -> Option<&str> {
        self.raw.response_model.as_deref().or_else(|| {
            self.previous_calls
                .iter()
                .rev()
                .find_map(|call| call.raw.response_model.as_deref())
        })
    }

    pub(crate) fn response_id(&self) -> Option<&str> {
        self.raw.response_id.as_deref()
    }

    pub(crate) fn response_shape(
        &self,
    ) -> &primerouter_compat_contract::session_step::AuxResponseShape {
        &self.raw.response_shape
    }

    pub(crate) fn http_status(&self) -> Option<u16> {
        self.raw.http_status
    }

    pub(crate) fn stop_reason(&self) -> Option<&str> {
        self.raw.stop_reason.as_deref()
    }

    pub(crate) fn stream_event_count(&self) -> u64 {
        self.raw.stream_event_count
    }

    pub(crate) fn response_wire_bytes(&self) -> u64 {
        self.raw.response_wire_bytes
    }

    pub(crate) fn emitted_tool_calls(
        &self,
    ) -> &[primerouter_compat_contract::session_step::AuxToolCallRef] {
        &self.raw.emitted_tool_calls
    }

    /// Original usage of the latest upstream call, without output/image payloads.
    pub(crate) fn upstream_usage(&self) -> Option<&Value> {
        self.raw.usage.as_ref()
    }

    pub(crate) fn service_tier(&self) -> Option<&str> {
        self.raw.service_tier.as_deref().or_else(|| {
            self.previous_calls
                .iter()
                .rev()
                .find_map(|call| call.raw.service_tier.as_deref())
        })
    }

    pub(crate) fn speed(&self) -> Option<&str> {
        self.raw.speed.as_deref()
    }

    pub(crate) fn upstream_outcome(&self) -> Option<&UsageReceiptOutcome> {
        self.raw.outcome.as_ref()
    }

    pub(crate) fn delivery_outcome(&self) -> Option<&UsageReceiptOutcome> {
        self.delivery_failure
            .as_ref()
            .map(|failure| &failure.outcome)
    }

    /// An observed upstream failure stays primary. A platform failure overrides
    /// upstream success for the receipt, while the raw success remains readable.
    /// Absence of a terminal is not converted into a completed outcome.
    pub(crate) fn receipt_outcome(&self) -> Option<UsageReceiptOutcome> {
        let upstream_failure = self
            .upstream_outcome()
            .filter(|outcome| outcome.status != UsageReceiptOutcomeStatus::Completed);
        let mut outcome = upstream_failure
            .or_else(|| self.delivery_outcome())
            .or_else(|| self.upstream_outcome())?
            .clone();
        if upstream_failure.is_some()
            && let Some(delivery) = self.delivery_outcome()
        {
            outcome.error_event_emitted = delivery.error_event_emitted;
            append_diagnostic(&mut outcome.diagnostic, delivery.diagnostic.as_deref());
        }
        Some(outcome)
    }

    /// Original error decisions remain outside the signed usage payload.
    pub(crate) fn terminal_failure(&self) -> Option<UpstreamFailureDecision> {
        self.upstream_terminal_failure()
            .or_else(|| self.delivery_terminal_failure())
            .cloned()
    }

    pub(crate) fn upstream_terminal_failure(&self) -> Option<&UpstreamFailureDecision> {
        self.raw.terminal_failure.as_ref()
    }

    pub(crate) fn delivery_terminal_failure(&self) -> Option<&UpstreamFailureDecision> {
        self.delivery_failure
            .as_ref()
            .and_then(|failure| failure.terminal_failure.as_ref())
    }

    pub(crate) fn quota_windows(&self) -> Vec<QuotaWindowSnapshot> {
        self.raw.quota_windows.clone()
    }
}

fn append_diagnostic(diagnostic: &mut Option<String>, additional: Option<&str>) {
    let Some(additional) = additional.filter(|value| !value.is_empty()) else {
        return;
    };
    match diagnostic {
        Some(current) if current.as_str() == additional => {}
        Some(current) if !current.is_empty() => {
            current.push('\n');
            current.push_str(additional);
        }
        _ => *diagnostic = Some(additional.to_string()),
    }
}

/// Only these public usage counts are additive across distinct sends. Dimensions,
/// seeds, durations and other metadata retain the final observed value; every
/// original value remains in the per-send signed records above.
fn aggregate_send_counters(
    measurements: &[Value],
    observed_usage_count: usize,
    last_observed_index: Option<usize>,
    partial: &mut bool,
) -> Value {
    const COUNTERS: &[&str] = &[
        "/input_tokens",
        "/output_tokens",
        "/total_tokens",
        "/prompt_tokens",
        "/completion_tokens",
        "/input_text_tokens",
        "/input_image_tokens",
        "/output_text_tokens",
        "/output_image_tokens",
        "/cache_read_input_text_tokens",
        "/cache_read_input_image_tokens",
        "/prompt_cache_hit_tokens",
        "/cached_tokens",
        "/cached_tokens_details/cached_text_tokens",
        "/cached_tokens_details/cached_image_tokens",
        "/cache_read_input_tokens",
        "/cache_creation_input_tokens",
        "/reasoning_output_tokens",
        "/input_tokens_details/cached_tokens",
        "/input_tokens_details/cached_image_tokens",
        "/input_tokens_details/cached_tokens_details/cached_text_tokens",
        "/input_tokens_details/cached_tokens_details/cached_image_tokens",
        "/input_tokens_details/cache_write_tokens",
        "/input_tokens_details/cache_write_tokens_details/ttl_30m_tokens",
        "/input_tokens_details/cache_write_tokens_details/ttl_12h_tokens",
        "/input_tokens_details/text_tokens",
        "/input_tokens_details/image_tokens",
        "/input_tokens_details/audio_tokens",
        "/output_tokens_details/reasoning_tokens",
        "/output_tokens_details/text_tokens",
        "/output_tokens_details/image_tokens",
        "/output_tokens_details/audio_tokens",
        "/prompt_tokens_details/cached_tokens",
        "/prompt_tokens_details/cached_image_tokens",
        "/prompt_tokens_details/cached_tokens_details/cached_text_tokens",
        "/prompt_tokens_details/cached_tokens_details/cached_image_tokens",
        "/prompt_tokens_details/cache_write_tokens",
        "/prompt_tokens_details/cache_write_tokens_details/ttl_30m_tokens",
        "/prompt_tokens_details/cache_write_tokens_details/ttl_12h_tokens",
        "/prompt_tokens_details/text_tokens",
        "/prompt_tokens_details/image_tokens",
        "/prompt_tokens_details/audio_tokens",
        "/completion_tokens_details/reasoning_tokens",
        "/completion_tokens_details/text_tokens",
        "/completion_tokens_details/image_tokens",
        "/completion_tokens_details/audio_tokens",
        "/completion_tokens_details/accepted_prediction_tokens",
        "/completion_tokens_details/rejected_prediction_tokens",
        "/cache_creation/ephemeral_5m_input_tokens",
        "/cache_creation/ephemeral_1h_input_tokens",
        "/server_tool_use/web_search_requests",
        "/server_tool_use/web_fetch_requests",
        "/primerouter_search/requests",
        "/primerouter_image/count",
        "/promptTokenCount",
        "/candidatesTokenCount",
        "/totalTokenCount",
        "/cachedContentTokenCount",
        "/thoughtsTokenCount",
        "/toolUsePromptTokenCount",
        "/total_input_tokens",
        "/total_output_tokens",
        "/total_thought_tokens",
        "/total_cached_tokens",
        "/total_cachedTokens",
        "/input_characters",
        "/audio_duration_millis",
        "/metadataEvent/tokenUsage/uncachedInputTokens",
        "/metadataEvent/tokenUsage/outputTokens",
        "/metadataEvent/tokenUsage/cacheReadInputTokens",
        "/metadataEvent/tokenUsage/cacheWriteInputTokens",
        "/metadataEvent/tokenUsage/thinkingTokens",
        "/metadataEvent/tokenUsage/reasoningTokens",
        "/metadataEvent/tokenUsage/totalTokens",
    ];
    let mut total = last_observed_index
        .and_then(|idx| measurements.get(idx))
        .or_else(|| {
            measurements
                .iter()
                .rev()
                .find(|m| m.get("primerouter_image").is_some())
        })
        .or_else(|| measurements.last())
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    for path in COUNTERS {
        let mut sum: Option<u64> = None;
        let mut invalid = false;
        for measurement in measurements {
            if let Some(value) = measurement.pointer(path) {
                if value.is_null() {
                    continue;
                }
                if let Some(value) = value.as_u64() {
                    sum = match sum {
                        Some(current) => current.checked_add(value),
                        None => Some(value),
                    };
                    invalid |= sum.is_none();
                } else {
                    invalid = true;
                }
            }
        }
        if invalid || sum.is_some() {
            *partial |= invalid;
            set_counter(
                &mut total,
                path,
                if invalid {
                    Value::Null
                } else {
                    Value::from(sum.unwrap())
                },
            );
        }
    }
    if observed_usage_count > 1
        && let Some(obj) = total.as_object_mut()
    {
        for details_key in [
            "promptTokensDetails",
            "candidatesTokensDetails",
            "cacheTokensDetails",
        ] {
            obj.remove(details_key);
        }
    }
    merge_non_token_units(&mut total, measurements);
    total
}

fn preserve_non_token_units(measurements: &[Value]) -> Value {
    let mut total = serde_json::json!({});
    for path in [
        "/server_tool_use/web_search_requests",
        "/server_tool_use/web_fetch_requests",
        "/primerouter_search/requests",
        "/primerouter_image/count",
    ] {
        let mut sum: Option<u64> = None;
        for measurement in measurements {
            if let Some(value) = measurement.pointer(path).and_then(Value::as_u64) {
                sum = Some(sum.unwrap_or(0).saturating_add(value));
            }
        }
        if let Some(sum) = sum {
            set_counter(&mut total, path, Value::from(sum));
        }
    }
    if let Some(image_meta) = measurements
        .iter()
        .rev()
        .find_map(|m| m.get("primerouter_image").and_then(Value::as_object))
        && let Some(dst) = total
            .get_mut("primerouter_image")
            .and_then(Value::as_object_mut)
    {
        for (k, v) in image_meta {
            if k != "count" && k != "outputs" {
                dst.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
    }
    merge_non_token_units(&mut total, measurements);
    total
}

fn merge_non_token_units(total: &mut Value, measurements: &[Value]) {
    let mut metering_events = Vec::new();
    for measurement in measurements {
        if let Some(event) = measurement.get("meteringEvent").filter(|v| v.is_object()) {
            metering_events.push(event.clone());
        }
        if let Some(events) = measurement.get("meteringEvents").and_then(Value::as_array) {
            metering_events.extend(events.iter().filter(|v| v.is_object()).cloned());
        }
    }
    if !metering_events.is_empty()
        && let Some(obj) = total.as_object_mut()
    {
        obj.remove("meteringEvent");
        obj.remove("meteringEvents");
        if metering_events.len() == 1 {
            obj.insert("meteringEvent".into(), metering_events.pop().unwrap());
        } else {
            obj.insert("meteringEvents".into(), Value::Array(metering_events));
        }
    }
    let outputs = measurements
        .iter()
        .filter_map(|value| {
            value
                .pointer("/primerouter_image/outputs")
                .and_then(Value::as_array)
        })
        .flatten()
        .cloned()
        .collect::<Vec<_>>();
    if !outputs.is_empty() {
        if let Some(image_meta) = measurements
            .iter()
            .rev()
            .find_map(|m| m.get("primerouter_image").and_then(Value::as_object))
        {
            let target_image = total
                .as_object_mut()
                .expect("usage object")
                .entry("primerouter_image")
                .or_insert_with(|| Value::Object(Map::new()));
            if let Some(dst) = target_image.as_object_mut() {
                for (k, v) in image_meta {
                    if k != "count" && k != "outputs" {
                        dst.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
            }
        }
        set_counter(total, "/primerouter_image/outputs", Value::Array(outputs));
    }
}

fn set_counter(total: &mut Value, path: &str, value: Value) {
    let mut parts = path.trim_start_matches('/').split('/').peekable();
    let mut node = total;
    while let Some(part) = parts.next() {
        if !node.is_object() {
            *node = Value::Object(Map::new());
        }
        if parts.peek().is_none() {
            node[part] = value;
            return;
        }
        node = node
            .as_object_mut()
            .expect("usage object")
            .entry(part)
            .or_insert_with(|| Value::Object(Map::new()));
    }
}
