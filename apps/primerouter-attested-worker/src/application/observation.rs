//! Worker-owned lifecycle observations. Values are metadata, never input/output content.
//!
//! This module knows no exporter, provider adapter, concrete transport, or account lifecycle.
use crate::domain::credential::PartnerCredentialFence;
use crate::domain::error::AttestedWorkerError;
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use primerouter_core::observation::ObservationOutcome;
use primerouter_error_contract::{ErrorContract, FailureRecord};
use std::cell::RefCell;
use std::error::Error;
use std::time::Instant;
use tracing::{Instrument, Span};

pub(crate) const TARGET: &str = "primerouter.worker.observation";

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum ActivityOutcome {
    Outcome(ObservationOutcome),
    Retry,
    Closed,
    Hit,
    Miss,
    Acquired,
    Unavailable,
}

impl ActivityOutcome {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Outcome(outcome) => outcome.as_str(),
            Self::Retry => "retry",
            Self::Closed => "closed",
            Self::Hit => "hit",
            Self::Miss => "miss",
            Self::Acquired => "acquired",
            Self::Unavailable => "unavailable",
        }
    }

    pub(crate) const fn is_failure(self) -> bool {
        matches!(self, Self::Outcome(outcome) if outcome.is_failure())
    }
}

impl From<ObservationOutcome> for ActivityOutcome {
    fn from(outcome: ObservationOutcome) -> Self {
        Self::Outcome(outcome)
    }
}

/// A finite activity, including cancelled futures and early returns. The owner must explicitly
/// complete it; dropping unfinished work is an interruption, never a successful observation.
pub(crate) struct Activity {
    stage: &'static str,
    started: Instant,
    span: Span,
    finished: bool,
}

impl Activity {
    pub(crate) fn new(stage: &'static str) -> Self {
        let span = tracing::info_span!(target: TARGET, "worker.stage", otel.name = stage, stage,
            request.id = tracing::field::Empty, attempt = tracing::field::Empty,
            config_revision = tracing::field::Empty, config_sha256 = tracing::field::Empty,
            bundle_revision = tracing::field::Empty, bundle_sha256 = tracing::field::Empty,
            schema_revision = tracing::field::Empty, schema_sha256 = tracing::field::Empty,
            wasm_sha256 = tracing::field::Empty, public_contract_sha256 = tracing::field::Empty,
            provider = tracing::field::Empty, model = tracing::field::Empty,
            channel = tracing::field::Empty, account_key = tracing::field::Empty,
            credential_registration_id = tracing::field::Empty, binding_id = tracing::field::Empty,
            runtime_config_revision = tracing::field::Empty, worker_generation = tracing::field::Empty,
            route_mode = tracing::field::Empty, target_host = tracing::field::Empty,
            target_port = tracing::field::Empty, proxy_id = tracing::field::Empty);
        let _ = REQUEST_CONTEXT.try_with(|context| context.borrow().record(&span));
        Self::start(stage, span)
    }

    /// Per-frame work keeps its measurements and diagnostics on the enclosing
    /// request span instead of adding one span for every stream fragment.
    pub(crate) fn measured(stage: &'static str) -> Self {
        Self::start(stage, Span::current())
    }

    fn start(stage: &'static str, span: Span) -> Self {
        span.in_scope(|| {
            tracing::debug!(name: "worker.observation", target: TARGET,
                observation = "activity", stage, state = "started");
        });
        Self {
            stage,
            started: Instant::now(),
            span,
            finished: false,
        }
    }

    pub(crate) fn span(&self) -> Span {
        self.span.clone()
    }

    pub(crate) fn finish(&mut self, outcome: impl Into<ActivityOutcome>) {
        if self.finished {
            return;
        }
        self.finished = true;
        let outcome = outcome.into();
        let result = outcome.as_str();
        self.span.in_scope(|| {
            if outcome.is_failure() {
                tracing::warn!(name: "worker.observation", target: TARGET, observation = "activity", stage = self.stage,
                    state = "finished", result, duration_seconds = self.started.elapsed().as_secs_f64());
            } else {
                tracing::debug!(name: "worker.observation", target: TARGET, observation = "activity", stage = self.stage,
                    state = "finished", result, duration_seconds = self.started.elapsed().as_secs_f64());
            }
        });
    }

    pub(crate) fn result<T, E: Error + ErrorContract + 'static>(&mut self, result: &Result<T, E>) {
        if let Err(error) = result {
            self.span.in_scope(|| failure(self.stage, error));
        }
        self.finish(if result.is_ok() {
            ObservationOutcome::Success
        } else {
            ObservationOutcome::Error
        });
    }
}

impl Drop for Activity {
    fn drop(&mut self) {
        self.finish(ObservationOutcome::Interrupted);
    }
}

pub(crate) fn observe<T, E, F>(
    stage: &'static str,
    future: F,
) -> impl std::future::Future<Output = Result<T, E>>
where
    E: Error + ErrorContract + 'static,
    F: std::future::Future<Output = Result<T, E>>,
{
    // Transport futures are large in debug builds. Keep nested observation
    // wrappers from embedding and copying them through every caller's stack.
    let future = Box::pin(future);
    async move {
        let mut activity = Activity::new(stage);
        let result = future.instrument(activity.span()).await;
        activity.result(&result);
        result
    }
}

pub(crate) fn observe_sync<T, E: Error + ErrorContract + 'static>(
    stage: &'static str,
    operation: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    let mut activity = Activity::new(stage);
    let result = activity.span().in_scope(operation);
    activity.result(&result);
    result
}

pub(crate) async fn measure<T, E, F>(stage: &'static str, future: F) -> Result<T, E>
where
    E: Error + ErrorContract + 'static,
    F: std::future::Future<Output = Result<T, E>>,
{
    let mut activity = Activity::measured(stage);
    let result = Box::pin(future).instrument(activity.span()).await;
    activity.result(&result);
    result
}

pub(crate) fn measure_sync<T, E: Error + ErrorContract + 'static>(
    stage: &'static str,
    operation: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    let mut activity = Activity::measured(stage);
    let result = activity.span().in_scope(operation);
    activity.result(&result);
    result
}

pub(crate) fn failure(stage: &'static str, error: &(impl Error + ErrorContract + 'static)) {
    let record = error.failure_record();
    let mut causes = Vec::new();
    collect_cause_codes(&record, &mut causes);
    let mut chain = Vec::new();
    let mut diagnostic: &(dyn Error + 'static) = error;
    // This wrapper carries transport facts; its Display repeats the wrapped error.
    while let Some(AttestedWorkerError::ObservedTransport { source, .. }) =
        diagnostic.downcast_ref::<AttestedWorkerError>()
    {
        diagnostic = source.as_ref();
    }
    let worker_error = diagnostic.downcast_ref::<AttestedWorkerError>();
    // UpstreamHttp.reason contains the raw response body, rather than a host diagnostic.
    // Its status/code are logged here; the body stays on the existing failure-evidence path.
    let mut current = if matches!(worker_error, Some(AttestedWorkerError::UpstreamHttp { .. })) {
        None
    } else {
        Some(diagnostic)
    };
    while let Some(source) = current {
        chain.push(source.to_string());
        current = source.source();
    }
    tracing::error!(name: "worker.observation", target: TARGET, observation = "failure", stage,
        error_code = record.identity.error_code(), biz_code = record.identity.biz_code(),
        http_status = u64::from(record.identity.http_code()), cause_codes = causes.join(","),
        message = record.identity.message(),
        upstream_status_code = worker_error.and_then(|error| error.upstream_status_code()).map(u64::from),
        upstream_error_code = worker_error.and_then(|error| error.upstream_code()),
        fingerprint_diagnostic = worker_error.and_then(|error| error.fingerprint_diagnostic()),
        failure = %serde_json::json!(record),
        cause_depth = chain.len() as u64, cause_chain = %serde_json::json!(chain));
}

fn collect_cause_codes(record: &FailureRecord, output: &mut Vec<String>) {
    output.push(record.identity.error_code().to_owned());
    for cause in &record.causes {
        collect_cause_codes(cause, output);
    }
}

/// Resource changes are measurements and TRACE-level events.
pub(crate) fn resource(resource: &'static str, delta: i64) {
    tracing::trace!(name: "worker.observation", target: TARGET, observation = "resource", resource, delta);
}

/// Current owned byte counts; deltas follow the same resource lifetime.
pub(crate) fn resource_bytes(resource: &'static str, delta: i64) {
    tracing::trace!(name: "worker.observation", target: TARGET,
        observation = "resource_bytes", resource, delta);
}

pub(crate) fn configuration_size(kind: &'static str, bytes: usize) {
    tracing::trace!(name: "worker.observation", target: TARGET,
        observation = "configuration_size", kind, bytes = bytes as u64);
}

pub(crate) struct ResourceGuard(&'static str);
impl ResourceGuard {
    pub(crate) fn new(resource_name: &'static str) -> Self {
        resource(resource_name, 1);
        Self(resource_name)
    }
}
impl Drop for ResourceGuard {
    fn drop(&mut self) {
        resource(self.0, -1);
    }
}

pub(crate) fn bytes(direction: &'static str, count: usize) {
    tracing::trace!(name: "worker.observation", target: TARGET, observation = "bytes", direction, bytes = count as u64);
}

pub(crate) fn milestone(stage: &'static str, started: Instant) {
    tracing::info!(name: "worker.observation", target: TARGET,
        observation = "milestone", stage, duration_seconds = started.elapsed().as_secs_f64());
}

pub(crate) fn retry(kind: &'static str, attempt: u64) {
    tracing::info!(name: "worker.observation", target: TARGET, observation = "retry", retry_kind = kind, attempt);
}

/// Bytes and timing only. `last_event` is a static class chosen by the parser, never event text.
pub(crate) struct StreamObservation {
    activity: Activity,
    started: Instant,
    last_read: Instant,
    last_event: &'static str,
    received: u64,
    sent: u64,
    committed: bool,
    result: ActivityOutcome,
}
impl StreamObservation {
    pub(crate) fn new(stage: &'static str) -> Self {
        Self {
            activity: Activity::new(stage),
            started: Instant::now(),
            last_read: Instant::now(),
            last_event: "none",
            received: 0,
            sent: 0,
            committed: false,
            result: ActivityOutcome::Outcome(ObservationOutcome::Interrupted),
        }
    }
    pub(crate) fn event(&mut self, class: &'static str) {
        self.last_event = class;
    }
    pub(crate) fn received(&mut self, count: usize, class: &'static str) {
        if self.received == 0 && count > 0 {
            tracing::info!(name: "worker.observation", target: TARGET, observation = "first_event", stage = self.activity.stage,
                duration_seconds = self.started.elapsed().as_secs_f64());
        }
        self.received = self.received.saturating_add(count as u64);
        self.last_read = Instant::now();
        self.last_event = class;
        bytes("upstream", count);
    }
    pub(crate) fn sent(&mut self, count: usize) {
        if self.sent == 0 && count > 0 {
            tracing::info!(name: "worker.observation", target: TARGET,
                observation = "first_delivery", stage = self.activity.stage,
                duration_seconds = self.started.elapsed().as_secs_f64());
        }
        self.sent = self.sent.saturating_add(count as u64);
        self.committed = true;
        bytes("downstream", count);
    }
    pub(crate) fn finish(&mut self, outcome: impl Into<ActivityOutcome>) {
        let outcome = outcome.into();
        self.result = outcome;
        self.activity.finish(outcome);
    }
}
impl Drop for StreamObservation {
    fn drop(&mut self) {
        self.activity.span.in_scope(|| {
            tracing::info!(name: "worker.observation", target: TARGET, observation = "stream_summary", stage = self.activity.stage,
                upstream_bytes = self.received, downstream_bytes = self.sent,
                downstream_committed = self.committed, last_event = self.last_event,
                result = self.result.as_str(),
                idle_seconds = self.last_read.elapsed().as_secs_f64(),
                duration_seconds = self.started.elapsed().as_secs_f64());
        });
    }
}

pub(crate) fn correlation_id(value: &str) -> String {
    // Use the same request identity as Client/Relay, receipts and operation records.
    value.to_owned()
}

#[derive(Clone, Default)]
struct RequestContext {
    request_id: String,
    attempt: u64,
    configuration: Vec<(&'static str, String)>,
    revisions: Vec<(&'static str, u64)>,
    outcome: Option<ObservationOutcome>,
    route: Option<RouteContext>,
}

#[derive(Clone)]
struct RouteContext {
    provider: String,
    model: String,
    channel: String,
    account_key: String,
    fence: PartnerCredentialFence,
    mode: &'static str,
}

impl RouteContext {
    fn record(&self, span: &Span) {
        span.record("provider", self.provider.as_str());
        span.record("model", self.model.as_str());
        span.record("channel", self.channel.as_str());
        span.record("account_key", self.account_key.as_str());
        span.record(
            "credential_registration_id",
            self.fence.credential_registration_id.as_str(),
        );
        span.record("binding_id", self.fence.binding_id.as_str());
        span.record(
            "runtime_config_revision",
            self.fence.runtime_config_revision,
        );
        span.record("worker_generation", self.fence.attested_worker_generation);
        span.record("route_mode", self.mode);
    }
}

pub(crate) fn route(
    provider: &str,
    model: &str,
    channel: &str,
    account_key: &str,
    fence: &PartnerCredentialFence,
    upstream_route: &AttestedWorkerUpstreamRoute,
) {
    let route = RouteContext {
        provider: provider.to_owned(),
        model: model.to_owned(),
        channel: channel.to_owned(),
        account_key: account_key.to_owned(),
        fence: fence.clone(),
        mode: upstream_route.mode.as_str(),
    };
    route.record(&Span::current());
    let _ = REQUEST_CONTEXT.try_with(|context| context.borrow_mut().route = Some(route));
}
impl RequestContext {
    fn record(&self, span: &Span) {
        span.record("request.id", self.request_id.as_str());
        span.record("attempt", self.attempt);
        if let Some(route) = &self.route {
            route.record(span);
        }
        for (key, value) in &self.configuration {
            span.record(*key, value.as_str());
        }
        for (key, value) in &self.revisions {
            span.record(*key, *value);
        }
    }
}
tokio::task_local! { static REQUEST_CONTEXT: RefCell<RequestContext>; }

/// Explicit task scope. Do not depend on thread-local state across async suspension or infer
/// a request identity from a metric label. Each attempt takes a fresh immutable span snapshot.
pub(crate) async fn in_request<T, E: Error + ErrorContract + 'static>(
    id: &str,
    future: impl std::future::Future<Output = Result<T, E>>,
) -> Result<T, E> {
    REQUEST_CONTEXT
        .scope(
            RefCell::new(RequestContext {
                request_id: correlation_id(id),
                ..Default::default()
            }),
            async {
                let mut lifecycle = Activity::new("request.execution");
                let result = future.instrument(lifecycle.span()).await;
                let outcome = if result.is_err() {
                    lifecycle.result(&result);
                    ObservationOutcome::Error
                } else {
                    let outcome = REQUEST_CONTEXT.with(|context| {
                        context
                            .borrow()
                            .outcome
                            .unwrap_or(ObservationOutcome::Success)
                    });
                    lifecycle.finish(outcome);
                    outcome
                };
                REQUEST_CONTEXT.with(|context| {
                    let context = context.borrow();
                    context.record(&lifecycle.span);
                    lifecycle.span.in_scope(|| {
                        tracing::info!(name: "worker.observation", target: TARGET,
                            observation = "request_summary", stage = "request.execution",
                            request.id = id, last_request_id = context.request_id.as_str(),
                            last_attempt = context.attempt, result = outcome.as_str(),
                            duration_seconds = lifecycle.started.elapsed().as_secs_f64());
                    });
                });
                result
            },
        )
        .await
}
pub(crate) fn outcome(result: ObservationOutcome) {
    let _ = REQUEST_CONTEXT.try_with(|context| context.borrow_mut().outcome = Some(result));
}
pub(crate) fn begin_attempt(ordinal: u64) -> Activity {
    let _ = REQUEST_CONTEXT.try_with(|context| context.borrow_mut().attempt = ordinal);
    Span::current().record("attempt", ordinal);
    Activity::new("request.attempt")
}
pub(crate) fn configuration(digests: &[(&'static str, &str)], revisions: &[(&'static str, u64)]) {
    let _ = REQUEST_CONTEXT.try_with(|context| {
        let mut context = context.borrow_mut();
        let span = Span::current();
        for (key, value) in digests {
            if context
                .configuration
                .iter()
                .any(|(old_key, old_value)| old_key == key && old_value.as_str() == *value)
            {
                continue;
            }
            context.configuration.retain(|(old, _)| old != key);
            context.configuration.push((*key, (*value).to_owned()));
            span.record(*key, *value);
        }
        for (key, value) in revisions {
            if context.revisions.contains(&(*key, *value)) {
                continue;
            }
            context.revisions.retain(|(old, _)| old != key);
            context.revisions.push((*key, *value));
            span.record(*key, *value);
        }
    });
}

pub(crate) fn activate_turn(id: &str) {
    let _ = REQUEST_CONTEXT.try_with(|context| {
        let mut context = context.borrow_mut();
        context.request_id = correlation_id(id);
        context.attempt = 1;
    });
}
pub(crate) fn retry_attempt(kind: &'static str) -> Activity {
    let ordinal = REQUEST_CONTEXT
        .try_with(|context| context.borrow().attempt.saturating_add(1))
        .unwrap_or(1);
    retry(kind, ordinal);
    begin_attempt(ordinal)
}

pub(crate) fn current_outcome() -> Option<ObservationOutcome> {
    REQUEST_CONTEXT
        .try_with(|context| context.borrow().outcome)
        .ok()
        .flatten()
}
