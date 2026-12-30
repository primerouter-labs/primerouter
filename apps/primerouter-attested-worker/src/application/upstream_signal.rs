use crate::domain::moderation_config::{self, ActiveModerationConfig};
use crate::ports::moderation::{ModerationResultCommand, SharedModerationResultReporter};
use crate::domain::moderation_config::{
    ModerationDecisionSource, ModerationExecutionStatus, ModerationReportExecutionMode,
};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::{Arc, OnceLock};
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};

static PENDING_REPORTS_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();
const MAX_UPSTREAM_SIGNAL_REPORT_ATTEMPTS: u32 = 20;

async fn acquire_pending_report() -> OwnedSemaphorePermit {
    let semaphore = PENDING_REPORTS_SEMAPHORE
        .get_or_init(|| {
            let limit = crate::domain::worker_runtime_policy::current()
                .expect("Worker runtime policy must remain available")
                .document
                .retry
                .upstream_signal_pending_reports
                .max(1);
            Arc::new(Semaphore::new(limit))
        })
        .clone();
    semaphore
        .acquire_owned()
        .await
        .expect("upstream signal report semaphore is never closed")
}

fn is_retryable_report_error(error: &crate::domain::error::AttestedWorkerError) -> bool {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(err) = current {
        if let Some(status) = err.downcast_ref::<tonic::Status>() {
            if let Some(biz) =
                primerouter_transport::grpc::metadata::RemoteGrpcBizError::from_status(status)
                && biz
                    .http_code()
                    .is_some_and(|code| (400..500).contains(&code))
            {
                return false;
            }
            return matches!(
                status.code(),
                tonic::Code::Unavailable
                    | tonic::Code::DeadlineExceeded
                    | tonic::Code::Cancelled
                    | tonic::Code::Unknown
                    | tonic::Code::Internal
                    | tonic::Code::ResourceExhausted
                    | tonic::Code::Aborted
            );
        }
        if err.is::<std::io::Error>() {
            return true;
        }
        current = err.source();
    }
    false
}

pub(crate) fn require_policy_version(
    required: u64,
) -> crate::domain::error::AttestedWorkerResult<()> {
    if moderation_config::current()?.version < required {
        return Err(crate::domain::error::AttestedWorkerError::runtime_message(
            crate::domain::error::AttestedWorkerRuntimeStatus::ModerationConfigUnavailable,
            "validate upstream signal policy",
            "Worker has not installed the policy required by Relay",
        ));
    }
    Ok(())
}

#[derive(Clone)]
pub(crate) struct UpstreamSignalObserver {
    config: Arc<ActiveModerationConfig>,
    interpreter: Arc<dyn crate::domain::upstream_signal::SignalInterpreter>,
    request_id: String,
    execution_id: String,
    input: primerouter_compat_contract::source::SourceText,
    reporter: SharedModerationResultReporter,
    matched: Arc<Mutex<HashSet<String>>>,
}

impl std::fmt::Debug for UpstreamSignalObserver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpstreamSignalObserver")
            .field("version", &self.config.version)
            .finish()
    }
}

impl UpstreamSignalObserver {
    pub(crate) fn new(
        request_id: &str,
        input: primerouter_compat_contract::source::SourceText,
        reporter: SharedModerationResultReporter,
        interpreter: Arc<dyn crate::domain::upstream_signal::SignalInterpreter>,
    ) -> Option<Self> {
        let config = moderation_config::current().ok()?;
        if !config.upstream_signal_rules.iter().any(|rule| rule.enabled) {
            return None;
        }
        Some(Self {
            config,
            interpreter,
            request_id: request_id.to_owned(),
            execution_id: request_id.to_owned(),
            input,
            reporter,
            matched: Arc::new(Mutex::new(HashSet::new())),
        })
    }

    pub(crate) fn for_execution(mut self, execution_id: &str) -> Self {
        self.execution_id = execution_id.to_owned();
        self
    }

    pub(crate) fn classify_error(
        &self,
        error: crate::domain::error::AttestedWorkerError,
    ) -> crate::domain::error::AttestedWorkerError {
        let observed = error.upstream_body().and_then(|body| {
            let interpreted = match serde_json::from_str::<Value>(body) {
                Ok(value) => self.interpreter.interpret(&value),
                Err(_)
                    if error
                        .upstream_status_code()
                        .is_some_and(|status| status >= 400) =>
                {
                    self.interpreter.interpret_http_error_text(body)
                }
                Err(_) => return None,
            };
            interpreted
                .map_err(
                    |failure| tracing::warn!(error=%failure,"upstream signal observation failed"),
                )
                .ok()
        });
        if observed.is_some_and(|body| {
            self.config
                .upstream_signal_rules
                .iter()
                .any(|rule| rule.matches(&body))
        }) {
            error.with_upstream_failure(
                crate::domain::error::AttestedWorkerApiStatus::UpstreamContentPolicyViolation,
            )
        } else {
            error
        }
    }

    pub(crate) async fn observe_json(&self, bytes: &[u8]) -> bool {
        self.observe_http(bytes, false).await
    }

    pub(crate) async fn observe_http(&self, bytes: &[u8], http_error: bool) -> bool {
        let interpreted = match serde_json::from_slice::<Value>(bytes) {
            Ok(response) => self.interpreter.interpret(&response),
            Err(_) if http_error => match std::str::from_utf8(bytes) {
                Ok(text) => self.interpreter.interpret_http_error_text(text),
                Err(_) => return false,
            },
            Err(_) => return false,
        };
        let observation = match interpreted {
            Ok(observation) => observation,
            Err(error) => {
                tracing::warn!(error=%error,"upstream signal observation failed");
                return false;
            }
        };
        let matched = self
            .config
            .upstream_signal_rules
            .iter()
            .any(|rule| rule.matches(&observation));
        if matched {
            self.observe_interpreted(observation).await;
        }
        matched
    }

    async fn observe_value(&self, response: Value, http_error: bool) {
        let interpreted = if http_error {
            match response.as_str() {
                Some(text) => self.interpreter.interpret_http_error_text(text),
                None => self.interpreter.interpret(&response),
            }
        } else {
            self.interpreter.interpret(&response)
        };
        match interpreted {
            Ok(observation) => self.observe_interpreted(observation).await,
            Err(error) => tracing::warn!(error=%error,"upstream signal observation failed"),
        }
    }
    async fn observe_interpreted(
        &self,
        response: crate::domain::upstream_signal::SignalObservation,
    ) {
        for rule in &self.config.upstream_signal_rules {
            if rule.kind == crate::domain::upstream_signal::UpstreamSignalKind::ErrorMessagePrefix
                && self.config.upstream_signal_rules.iter().any(|other| other.category == rule.category
                    && other.kind != crate::domain::upstream_signal::UpstreamSignalKind::ErrorMessagePrefix && other.matches(&response)) {
                continue;
            }
            if !rule.matches(&response) || !self.matched.lock().await.insert(rule.id.clone()) {
                continue;
            }
            let observer = self.clone();
            let rule = rule.clone();
            // The original input is already owned by the execution. Only an
            // actual rule match needs a parsed evidence document.
            let input = serde_json::from_str::<Value>(self.input.as_str())
                .unwrap_or_else(|_| Value::String(self.input.as_str().to_string()));
            let evidence = json!({"request_input": input,
                "upstream_response": &response.evidence})
            .to_string();
            // The task owns its evidence even if the client disconnects. Retry the same
            // immutable report until Relay acknowledges it; Relay deduplicates by request/rule/version.
            let (ready, first_attempt) = tokio::sync::oneshot::channel();
            tokio::spawn(async move {
                let _permit = acquire_pending_report().await;
                let mut ready = Some(ready);
                let mut delay_ms = crate::domain::worker_runtime_policy::current()
                    .expect("Worker runtime policy must remain available")
                    .document
                    .retry
                    .upstream_signal_initial_delay_ms;
                let mut attempt = 0_u32;
                loop {
                    attempt = attempt.saturating_add(1);
                    let command = ModerationResultCommand {
                        classifications: Vec::new(),
                        moderation_decision_id: String::new(),
                        actual_calls_json: "[]".into(),
                        upstream_signal_rule_id: rule.id.clone(),
                        execution_mode: ModerationReportExecutionMode::Observe,
                        request_id: observer.request_id.clone(),
                        execution_id: observer.execution_id.clone(),
                        policy_version: observer.config.version,
                        profile_key: String::new(),
                        moderation_account_id: String::new(),
                        moderation_model: String::new(),
                        execution_status: ModerationExecutionStatus::Completed,
                        violated: true,
                        category: Some(rule.category.clone()),
                        confidence: Some(1.0),
                        reason: Some(
                            format!("{}: {}", rule.name, rule.pattern)
                                .chars()
                                .take(500)
                                .collect(),
                        ),
                        action: rule.action,
                        evidence_text: Some(evidence.clone()),
                        decision_source: ModerationDecisionSource::UpstreamSignal,
                        evidence_media_type: "TEXT".into(),
                        evidence_sha256: None,
                        evidence_start_char: None,
                        evidence_end_char: None,
                        moderation_stage: ModerationDecisionSource::UpstreamSignal
                            .as_str()
                            .into(),
                        cache_hit: false,
                        error_code: None,
                        latency_millis: 0,
                        input_char_count: 0,
                        chunk_count: 0,
                        model_call_count: 0,
                        cache_hit_count: 0,
                        queue_wait_millis: 0,
                        review_scope: ModerationDecisionSource::UpstreamSignal.as_str().into(),
                        fallback_reason: None,
                        full_input_token_count: 0,
                        target_token_count: 0,
                        context_token_count: 0,
                        reused_part_count: 0,
                    };
                    let result = observer.reporter.report_moderation_result(command).await;
                    if let Some(ready) = ready.take() {
                        let _ = ready.send(());
                    }
                    match result {
                        Ok(()) => break,
                        Err(error) if !is_retryable_report_error(&error) => {
                            tracing::error!(
                                %error,
                                attempt,
                                request_id = %observer.request_id,
                                rule_id = %rule.id,
                                "upstream moderation signal rejected permanently; stopping retries"
                            );
                            break;
                        }
                        Err(error) if attempt >= MAX_UPSTREAM_SIGNAL_REPORT_ATTEMPTS => {
                            tracing::error!(
                                %error,
                                attempt,
                                request_id = %observer.request_id,
                                rule_id = %rule.id,
                                "upstream moderation signal exhausted retry attempts; dropping report"
                            );
                            break;
                        }
                        Err(error) => tracing::warn!(
                            %error,
                            attempt,
                            request_id = %observer.request_id,
                            rule_id = %rule.id,
                            "failed to report upstream moderation signal; retrying"
                        ),
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                    let max_delay_ms = crate::domain::worker_runtime_policy::current()
                        .expect("Worker runtime policy must remain available")
                        .document
                        .retry
                        .upstream_signal_max_delay_ms;
                    delay_ms = delay_ms.saturating_mul(2).min(max_delay_ms);
                }
            });
            let _ = first_attempt.await;
        }
    }
}

/// Incremental wire framing only; generated text is not searched or buffered.
pub(crate) struct UpstreamSignalFrames {
    observer: UpstreamSignalObserver,
    decoder: crate::domain::upstream_signal::UpstreamSignalDecoder,
    http_error: bool,
}

impl UpstreamSignalFrames {
    pub(crate) fn new(observer: UpstreamSignalObserver, sse: bool, http_error: bool) -> Self {
        Self {
            observer,
            http_error,
            decoder: crate::domain::upstream_signal::UpstreamSignalDecoder::new(sse, http_error),
        }
    }

    pub(crate) async fn push(&mut self, bytes: &[u8]) {
        for value in self.decoder.push(bytes) {
            self.observer.observe_value(value, self.http_error).await;
        }
    }

    pub(crate) async fn finish(&mut self) {
        for value in self.decoder.finish() {
            self.observer.observe_value(value, self.http_error).await;
        }
    }
}
