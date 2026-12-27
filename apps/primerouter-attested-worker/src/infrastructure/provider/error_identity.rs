use crate::domain::compatibility::PinnedFingerprintBundle;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::error::{
    AttestedWorkerApiStatus, AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{
    ClassifiedFailure, ErrorClassifier, StreamEventFailureContext, UpstreamProtocol,
    now_unix_millis_best_effort,
};
use crate::domain::outbound_observation::{ObservationClassificationContext, OutboundObservation};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use primerouter_trust::{
    PartnerCredentialAuthMode, UsageReceiptOutcome, UsageReceiptOutcomeStatus,
};
use serde_json::Value;

mod observation;

/// Every observation is explicitly tied to the request/maintenance operation pair.
pub(crate) trait ObservationSource {
    fn observation_configuration(&self) -> AttestedWorkerResult<PinnedFingerprintBundle>;
    fn response_protocol(&self) -> &'static str {
        "responses"
    }
    fn upstream_facts(&self) -> Option<&crate::domain::outbound_observation::OutboundObservation> {
        None
    }
}
impl ObservationSource for CompletionRequest {
    fn response_protocol(&self) -> &'static str {
        use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint as Endpoint;
        match self
            .upstream_operation()
            .unwrap_or(self.inbound_operation())
        {
            Endpoint::ClaudeMessages => "messages",
            Endpoint::OpenAiChatCompletions | Endpoint::OpenAiCompletions => "chat",
            Endpoint::AntigravityStreamGenerateContent | Endpoint::AntigravityGenerateContent => {
                "antigravity"
            }
            Endpoint::OpenAiAudioSpeech
            | Endpoint::OpenAiAudioTranscriptions
            | Endpoint::OpenAiAudioTranslations => "openai_audio",
            Endpoint::OpenAiFiles => "openai_files",
            Endpoint::GoogleGenerateContent | Endpoint::GoogleStreamGenerateContent => "google",
            Endpoint::GoogleInteractions => "google_interactions",
            _ => "responses",
        }
    }
    fn upstream_facts(&self) -> Option<&crate::domain::outbound_observation::OutboundObservation> {
        Some(&self.observed_upstream)
    }
    fn observation_configuration(&self) -> AttestedWorkerResult<PinnedFingerprintBundle> {
        self.pinned_configuration()
    }
}
impl ObservationSource for RequestFingerprintContext {
    fn observation_configuration(&self) -> AttestedWorkerResult<PinnedFingerprintBundle> {
        self.pinned_compatibility()
    }
}
impl ObservationSource for Option<&RequestFingerprintContext> {
    fn observation_configuration(&self) -> AttestedWorkerResult<PinnedFingerprintBundle> {
        self.ok_or_else(|| invalid("observation requires a bound configuration"))?
            .pinned_compatibility()
    }
}
impl ObservationSource for PinnedFingerprintBundle {
    fn observation_configuration(&self) -> AttestedWorkerResult<PinnedFingerprintBundle> {
        Ok(self.clone())
    }
}
fn invalid(message: &str) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
        "observe original upstream response",
        message,
    )
}
#[derive(Default)]
pub(crate) struct EventObservation {
    pub(crate) is_error_event: bool,
    pub(crate) rate_limit_event: bool,
    pub(crate) response_id: Option<String>,
    pub(crate) response_snapshot: bool,
    pub(crate) response_terminal: bool,
    pub(crate) compaction_output: bool,
    pub(crate) valid: bool,
    pub(crate) done: bool,
    pub(crate) usage: Option<Value>,
    pub(crate) model: crate::domain::upstream_response_model::ResponseModelObservation,
    pub(crate) service_tier: Option<String>,
    pub(crate) speed: Option<String>,
    pub(crate) terminal: Option<TerminalObservation>,
    pub(crate) choices: std::collections::BTreeMap<u64, bool>,
    pub(crate) searches: std::collections::BTreeMap<String, bool>,
    pub(crate) semantic: bool,
    pub(crate) pre_output_wait: bool,
    pub(crate) pre_output_kind: String,
    pub(crate) completed_has_result: bool,
    pub(crate) image_output: bool,
    pub(crate) image_outputs: std::collections::BTreeMap<String, Value>,
    pub(crate) image_metadata: serde_json::Map<String, Value>,
    pub(crate) error: Option<ObservedError>,
}

pub(crate) struct ObservedError {
    pub(crate) code: Option<String>,
    pub(crate) message: Option<String>,
    pub(crate) status: Option<u16>,
    pub(crate) recovery: Option<String>,
}

pub(crate) struct TerminalObservation {
    pub(crate) status: String,
    pub(crate) identity: Option<AttestedWorkerApiStatus>,
    pub(crate) code: Option<String>,
    pub(crate) event: String,
    pub(crate) error: bool,
    pub(crate) upstream_status: Option<u16>,
}
#[derive(Default)]
pub(crate) struct BodyObservation {
    pub(crate) usage: Option<Value>,
    pub(crate) usage_format: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) response_id: Option<String>,
    pub(crate) service_tier: Option<String>,
    pub(crate) speed: Option<String>,
    pub(crate) searches: std::collections::BTreeMap<String, bool>,
    pub(crate) terminal: Option<TerminalObservation>,
    pub(crate) terminal_error_payload: Option<String>,
    pub(crate) image_outputs: std::collections::BTreeMap<String, Value>,
    pub(crate) image_metadata: serde_json::Map<String, Value>,
}
pub(crate) fn observe_event(
    scope: &impl ObservationSource,
    protocol: &str,
    value: &Value,
) -> AttestedWorkerResult<EventObservation> {
    let observed = observation::observe_event(protocol, value);
    let pinned = scope.observation_configuration().ok();
    let raw = (observed.error.is_some() || observed.is_failure_event()).then(|| value.to_string());
    record_event(
        scope.upstream_facts(),
        pinned.as_ref(),
        protocol,
        &observed,
        raw.as_deref(),
    );
    Ok(observed)
}
pub(crate) fn observe_body(
    scope: &impl ObservationSource,
    protocol: &str,
    body: &str,
) -> AttestedWorkerResult<BodyObservation> {
    let observed = observation::observe_body(protocol, body);
    if let Some(source) = scope.upstream_facts() {
        let classification = source.classification_context();
        let pinned = scope
            .observation_configuration()
            .ok()
            .or_else(|| classification.as_ref().and_then(|c| c.pinned.clone()));
        let classified = observed
            .terminal
            .as_ref()
            .filter(|terminal| terminal.error)
            .map(|terminal| {
                let raw_frame = observed.terminal_error_payload.as_deref().unwrap_or(body);
                let ctx = StreamEventFailureContext {
                    protocol: UpstreamProtocol::from_wire_str(protocol),
                    raw_frame,
                    canonical: None,
                    response_headers: classification
                        .as_ref()
                        .and_then(|c| c.response_headers.as_ref()),
                    auth_mode: classification
                        .as_ref()
                        .map(|c| c.auth_mode)
                        .unwrap_or(PartnerCredentialAuthMode::ApiKey),
                    channel_id: classification
                        .as_ref()
                        .map(|c| c.channel_id.as_str())
                        .unwrap_or(""),
                    provider_code: classification
                        .as_ref()
                        .map(|c| c.provider_code.as_str())
                        .unwrap_or(""),
                    channel_code: classification
                        .as_ref()
                        .map(|c| c.channel_code.as_str())
                        .unwrap_or(""),
                    model: classification.as_ref().and_then(|c| c.model.as_deref()),
                    http_status_hint: terminal.upstream_status,
                    secret_to_redact: classification
                        .as_ref()
                        .and_then(|c| c.secret_to_redact.as_deref()),
                    now_millis: now_unix_millis_best_effort(),
                    pinned: pinned.as_ref(),
                };
                (
                    terminal.event.clone(),
                    ErrorClassifier::classify_stream_event_failure(&ctx),
                )
            });
        source.recorder().record_upstream(|facts| {
            accumulate_body(facts, &observed);
            if let Some((terminal_event, classified)) = classified {
                record_classified_observation(facts, &terminal_event, classified);
            }
        });
    }
    Ok(observed)
}

fn accumulate_body(
    facts: &mut crate::domain::upstream_facts::RawUsageObservation,
    observed: &BodyObservation,
) {
    if let Some(usage) = observed.usage.clone() {
        facts.usage = Some(usage);
        facts.format = observed.usage_format.clone();
    }
    facts.searches.observe(&observed.searches);
    if observed.model.is_some() {
        facts.response_model = observed.model.clone();
    }
    if observed.service_tier.is_some() {
        facts.service_tier = observed.service_tier.clone();
    }
    if observed.speed.is_some() {
        facts.speed = observed.speed.clone();
    }
    if observed.response_id.is_some() {
        facts.response_id = observed.response_id.clone();
    }
    if let Some(terminal) = &observed.terminal {
        record_terminal(facts, terminal);
    }
    facts.observe_image_outputs(&observed.image_outputs);
    facts.image_metadata.extend(observed.image_metadata.clone());
}

struct PublicSignalInterpreter;
impl crate::domain::upstream_signal::SignalInterpreter for PublicSignalInterpreter {
    fn interpret_http_error_text(
        &self,
        text: &str,
    ) -> AttestedWorkerResult<crate::domain::upstream_signal::SignalObservation> {
        Ok(observation::signal_observation(
            &serde_json::json!({"error":{"message":text}}),
        ))
    }
    fn interpret(
        &self,
        response: &Value,
    ) -> AttestedWorkerResult<crate::domain::upstream_signal::SignalObservation> {
        Ok(observation::signal_observation(response))
    }
}
pub(crate) fn signal_interpreter(
    _scope: &impl ObservationSource,
) -> AttestedWorkerResult<std::sync::Arc<dyn crate::domain::upstream_signal::SignalInterpreter>> {
    Ok(std::sync::Arc::new(PublicSignalInterpreter))
}

pub(crate) fn observe_frame(
    scope: &impl ObservationSource,
    protocol: &str,
    data: &str,
) -> AttestedWorkerResult<EventObservation> {
    let pinned = scope.observation_configuration().ok();
    Ok(observe_frame_inner(
        scope.upstream_facts(),
        pinned.as_ref(),
        protocol,
        data,
    ))
}

pub(crate) fn observe_frame_with_facts(
    facts: Option<&OutboundObservation>,
    protocol: &str,
    data: &str,
) -> EventObservation {
    observe_frame_inner(facts, None, protocol, data)
}

fn observe_frame_inner(
    facts: Option<&OutboundObservation>,
    pinned: Option<&PinnedFingerprintBundle>,
    protocol: &str,
    data: &str,
) -> EventObservation {
    if data.trim() == "[DONE]" {
        let observed = EventObservation {
            valid: true,
            done: true,
            pre_output_kind: "wait".into(),
            terminal: (protocol == "chat").then(|| TerminalObservation {
                status: "completed".into(),
                identity: None,
                code: None,
                event: "[DONE]".into(),
                error: false,
                upstream_status: None,
            }),
            ..Default::default()
        };
        if let Some(source) = facts {
            source.recorder().record_upstream(|facts| {
                facts.stream_event_count = facts.stream_event_count.saturating_add(1);
                facts.response_wire_bytes = facts
                    .response_wire_bytes
                    .saturating_add(data.len() as u64);
            });
        }
        record_event(facts, pinned, protocol, &observed, None);
        return observed;
    }
    let parsed = serde_json::from_str::<Value>(data).ok();
    let observed = parsed
        .as_ref()
        .map(|value| observation::observe_event(protocol, value))
        .unwrap_or_default();
    if let Some(source) = facts {
        if let Some(value) = parsed.as_ref() {
            let classification = source.classification_context();
            let effective_pinned =
                pinned.or_else(|| classification.as_ref().and_then(|c| c.pinned.as_ref()));
            let provider_code = classification
                .as_ref()
                .map(|c| c.provider_code.as_str())
                .unwrap_or("");
            let channel_code = classification
                .as_ref()
                .map(|c| c.channel_code.as_str())
                .unwrap_or("");
            crate::infrastructure::http_transport::observation::record_neutral_frame_summary(
                source.recorder(),
                value,
                true,
                Some(data.len() as u64),
                None,
                effective_pinned,
                provider_code,
                channel_code,
            );
        } else {
            source.recorder().record_upstream(|facts| {
                facts.stream_event_count = facts.stream_event_count.saturating_add(1);
                facts.response_wire_bytes = facts
                    .response_wire_bytes
                    .saturating_add(data.len() as u64);
            });
        }
    }
    record_event(facts, pinned, protocol, &observed, Some(data));
    observed
}

impl EventObservation {
    pub(crate) fn is_failure_event(&self) -> bool {
        self.is_error_event
            || self
                .terminal
                .as_ref()
                .is_some_and(|terminal| terminal.status == "failed" || terminal.error)
    }

    pub(crate) fn terminal_failure(
        &self,
        protocol: &str,
        raw: &str,
        classification: Option<&ObservationClassificationContext>,
        pinned: Option<&PinnedFingerprintBundle>,
    ) -> Option<ClassifiedFailure> {
        if self.error.is_none() && !self.is_failure_event() {
            return None;
        }
        let ctx = StreamEventFailureContext {
            protocol: UpstreamProtocol::from_wire_str(protocol),
            raw_frame: raw,
            canonical: None,
            response_headers: classification.and_then(|c| c.response_headers.as_ref()),
            auth_mode: classification
                .map(|c| c.auth_mode)
                .unwrap_or(PartnerCredentialAuthMode::ApiKey),
            channel_id: classification.map(|c| c.channel_id.as_str()).unwrap_or(""),
            provider_code: classification
                .map(|c| c.provider_code.as_str())
                .unwrap_or(""),
            channel_code: classification
                .map(|c| c.channel_code.as_str())
                .unwrap_or(""),
            model: classification.and_then(|c| c.model.as_deref()),
            http_status_hint: self.error.as_ref().and_then(|e| e.status),
            secret_to_redact: classification.and_then(|c| c.secret_to_redact.as_deref()),
            now_millis: now_unix_millis_best_effort(),
            pinned: pinned.or_else(|| classification.and_then(|c| c.pinned.as_ref())),
        };
        Some(ErrorClassifier::classify_stream_event_failure(&ctx))
    }
}

fn record_event(
    facts: Option<&OutboundObservation>,
    pinned: Option<&PinnedFingerprintBundle>,
    protocol: &str,
    observed: &EventObservation,
    raw: Option<&str>,
) {
    if let Some(source) = facts {
        let classification = source.classification_context();
        let classified = raw.and_then(|raw| {
            observed.terminal_failure(protocol, raw, classification.as_ref(), pinned)
        });
        let terminal_event = observed
            .terminal
            .as_ref()
            .map(|t| t.event.clone())
            .unwrap_or_else(|| "error".to_string());
        source.recorder().record_upstream(|facts| {
            accumulate_event(facts, protocol, observed);
            if let Some(classified) = classified {
                record_classified_observation(facts, &terminal_event, classified);
            }
        });
    }
}

fn record_classified_observation(
    facts: &mut crate::domain::upstream_facts::RawUsageObservation,
    terminal_event: &str,
    classified: ClassifiedFailure,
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
        terminal_event: Some(terminal_event.to_string()),
    };
    facts.observe_outcome(outcome);
    facts.observe_terminal_failure(classified.decision);
    facts.observe_quota_windows(classified.quota_windows);
}

pub(crate) fn accumulate_event(
    facts: &mut crate::domain::upstream_facts::RawUsageObservation,
    protocol: &str,
    observed: &EventObservation,
) {
    // Provider events never clear an attempt's facts. The host's actual send
    // boundary selects a new call while retaining all earlier call observations.
    if let Some(update) = observed.usage.as_ref().and_then(Value::as_object) {
        let current = facts.usage.get_or_insert_with(|| serde_json::json!({}));
        if let Some(current) = current.as_object_mut() {
            crate::domain::usage_receipt::merge_usage_fields(current, update);
        }
        facts.format = Some(
            match protocol {
                "messages" => "anthropic.messages.usage",
                "responses" => "openai.responses.usage",
                "antigravity" => "google.antigravity.usage",
                "openai_audio" => "openai_audio",
                "openai_files" => "openai_files",
                "google" => "google",
                "google_interactions" => "google_interactions",
                _ => "openai.chat_completion.usage",
            }
            .into(),
        );
    }
    facts.searches.observe(&observed.searches);
    facts.response_shape.compaction_output |= observed.compaction_output;
    facts.observe_image_outputs(&observed.image_outputs);
    facts.image_metadata.extend(observed.image_metadata.clone());
    if observed.model.model.is_some()
        && (facts.response_model.is_none() || observed.model.model_terminal)
    {
        facts.response_model = observed.model.model.clone();
    }
    if observed.service_tier.is_some() {
        facts.service_tier = observed.service_tier.clone();
    }
    if observed.speed.is_some() {
        facts.speed = observed.speed.clone();
    }
    if observed.response_snapshot
        && observed.response_id.is_some()
        && (facts.response_id.is_none()
            || observed.response_terminal
            || observed.terminal.is_some())
    {
        facts.response_id = observed.response_id.clone();
    }
    if let Some(terminal) = &observed.terminal {
        record_terminal(facts, terminal);
    }
}
fn record_terminal(
    facts: &mut crate::domain::upstream_facts::RawUsageObservation,
    terminal: &TerminalObservation,
) {
    facts.observe_outcome(terminal.receipt_outcome());
}

impl TerminalObservation {
    pub(crate) fn receipt_outcome(&self) -> primerouter_trust::UsageReceiptOutcome {
        use primerouter_trust::{UsageReceiptOutcome, UsageReceiptOutcomeStatus};
        if self.status == "completed" {
            return UsageReceiptOutcome::completed(&self.event);
        }
        let status_identity = match self.status.as_str() {
            "cancelled" | "incomplete" => self.identity,
            _ => Some(
                self.identity
                    .unwrap_or(AttestedWorkerApiStatus::UpstreamErrorUnclassified),
            ),
        };
        UsageReceiptOutcome {
            status: match self.status.as_str() {
                "incomplete" => UsageReceiptOutcomeStatus::Incomplete,
                "cancelled" => UsageReceiptOutcomeStatus::Cancelled,
                _ => UsageReceiptOutcomeStatus::Failed,
            },
            error_code: status_identity.map(|status| status.error_code().into()),
            biz_code: status_identity.map(|status| status.biz_code()),
            http_code: status_identity.map(|status| status.http_code()),
            message: status_identity.map(|status| status.message().into()),
            diagnostic: None,
            upstream_error_code: self.code.clone(),
            upstream_status_code: self.upstream_status,
            error_event_emitted: false,
            terminal_event: Some(self.event.clone()),
        }
    }
}
