use super::health::{Health, PHASES, SIGNALS};
use opentelemetry::metrics::MeterProvider;
use opentelemetry::{
    KeyValue,
    logs::{AnyValue, LogRecord, Logger, Severity},
    metrics::{Counter, Gauge, Histogram, UpDownCounter},
    trace::TraceContextExt,
};
use opentelemetry_sdk::{logs::SdkLogger, metrics::SdkMeterProvider};
use serde_json::{Map, Value};
use std::{
    sync::Arc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tracing::{
    Event, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
};
use tracing_opentelemetry::OpenTelemetrySpanExt;
use tracing_subscriber::{Layer, layer::Context, registry::LookupSpan};

/// Fields are emitted as recorded; content isolation belongs at the logging call site.
#[derive(Default, Clone)]
struct Fields(Map<String, Value>);
impl Fields {
    fn text(&self, key: &str) -> &str {
        self.0.get(key).and_then(Value::as_str).unwrap_or("")
    }
    fn number(&self, key: &str) -> f64 {
        self.0.get(key).and_then(Value::as_f64).unwrap_or(0.0)
    }
    fn integer(&self, key: &str) -> u64 {
        self.0.get(key).and_then(Value::as_u64).unwrap_or(0)
    }
}
impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0
            .insert(field.name().into(), format!("{value:?}").into());
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().into(), value.into());
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0.insert(field.name().into(), value.into());
    }
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.0.insert(field.name().into(), value.into());
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        self.0.insert(field.name().into(), value.into());
    }
}

#[derive(Clone)]
struct LogSelection(bool);

pub(super) struct ObservationLayer {
    pub(super) logger: Option<SdkLogger>,
    pub(super) health: Arc<Health>,
    activities: Counter<u64>,
    durations: Histogram<f64>,
    active: UpDownCounter<i64>,
    bytes: Counter<u64>,
    retries: Counter<u64>,
    resources: UpDownCounter<i64>,
    resource_bytes: UpDownCounter<i64>,
    configuration_size: Gauge<u64>,
    first_event: Histogram<f64>,
    first_delivery: Histogram<f64>,
    idle: Histogram<f64>,
    milestones: Histogram<f64>,
    failures: Counter<u64>,
}
impl ObservationLayer {
    pub(super) fn new(
        provider: &SdkMeterProvider,
        logger: Option<SdkLogger>,
        health: Arc<Health>,
    ) -> Self {
        let meter = provider.meter("primerouter.worker");
        #[cfg(target_os = "linux")]
        super::memory::register(&meter);
        let started = Instant::now();
        meter
            .f64_observable_gauge("worker.runtime.uptime")
            .with_unit("s")
            .with_callback(move |observer| observer.observe(started.elapsed().as_secs_f64(), &[]))
            .build();
        // The Collector can keep exposing a cached gauge after this process disappears.
        // Export the source collection time as a value, not the downstream scrape time,
        // so dashboards can distinguish fresh Worker data from cached observations.
        meter
            .f64_observable_gauge("worker.telemetry.collection.timestamp")
            .with_unit("s")
            .with_callback(|observer| {
                if let Ok(elapsed) = SystemTime::now().duration_since(UNIX_EPOCH) {
                    observer.observe(elapsed.as_secs_f64(), &[]);
                }
            })
            .build();
        let export_health = health.clone();
        meter
            .u64_observable_gauge("worker.cpa.up")
            .with_description("Whether the isolated CPA sidecar process is active (1) or absent (0)")
            .with_callback(|observer| {
                let up = u64::from(crate::infrastructure::cpa::runtime_snapshot().up);
                observer.observe(up, &[]);
            })
            .build();
        meter
            .u64_observable_counter("worker.cpa.restarts")
            .with_description("Number of unexpected CPA sidecar restarts")
            .with_callback(|observer| {
                observer.observe(crate::infrastructure::cpa::runtime_snapshot().restarts, &[]);
            })
            .build();
        meter
            .u64_observable_counter("worker.cpa.hot_swaps")
            .with_description("Number of CPA sidecar blue-green binary hot-swaps completed")
            .with_callback(|observer| {
                observer.observe(crate::infrastructure::cpa::runtime_snapshot().hot_swaps, &[]);
            })
            .build();
        meter
            .u64_observable_gauge("worker.cpa.loaded_credentials")
            .with_description("Number of CPA OAuth credentials actively loaded in the sidecar")
            .with_callback(|observer| {
                observer.observe(
                    u64::from(crate::infrastructure::cpa::runtime_snapshot().loaded_credential_count),
                    &[],
                );
            })
            .build();
        meter
            .u64_observable_counter("worker.telemetry.failures")
            .with_callback(move |observer| {
                for (signal, signal_name) in SIGNALS.iter().enumerate() {
                    for (phase, phase_name) in PHASES.iter().enumerate() {
                        observer.observe(
                            export_health.read(signal, phase),
                            &[
                                KeyValue::new("signal", *signal_name),
                                KeyValue::new("phase", *phase_name),
                            ],
                        );
                    }
                }
            })
            .build();
        let log_level = match super::env_non_empty("PRIMEROUTER_LOG_LEVEL").as_deref() {
            None | Some("INFO") => tracing::Level::INFO,
            Some("DEBUG") => tracing::Level::DEBUG,
            Some("TRACE") => tracing::Level::TRACE,
            _ => {
                health.failure(1, 0);
                tracing::Level::INFO
            }
        };
        super::policy::initialize(log_level);
        Self {
            logger,
            health,
            activities: meter.u64_counter("worker.activity.completed").build(),
            durations: meter
                .f64_histogram("worker.activity.duration")
                .with_unit("s")
                .build(),
            active: meter.i64_up_down_counter("worker.activity.active").build(),
            bytes: meter
                .u64_counter("worker.transfer.bytes")
                .with_unit("By")
                .build(),
            retries: meter.u64_counter("worker.request.retries").build(),
            resources: meter.i64_up_down_counter("worker.resource.active").build(),
            resource_bytes: meter
                .i64_up_down_counter("worker.resource.memory")
                .with_unit("By")
                .build(),
            configuration_size: meter
                .u64_gauge("worker.configuration.document.size")
                .with_unit("By")
                .build(),
            first_event: meter
                .f64_histogram("worker.upstream.first_event")
                .with_unit("s")
                .build(),
            first_delivery: meter
                .f64_histogram("worker.downstream.first_delivery")
                .with_unit("s")
                .build(),
            idle: meter
                .f64_histogram("worker.stream.idle")
                .with_unit("s")
                .build(),
            milestones: meter
                .f64_histogram("worker.request.milestone.duration")
                .with_unit("s")
                .build(),
            failures: meter.u64_counter("worker.operation.failures").build(),
        }
    }
    fn measure(&self, data: &Fields) {
        let stage = [KeyValue::new("stage", data.text("stage").to_owned())];
        match data.text("observation") {
            "activity" if data.text("state") == "started" => self.active.add(1, &stage),
            "activity" => {
                self.active.add(-1, &stage);
                let attrs = [
                    stage[0].clone(),
                    KeyValue::new("result", data.text("result").to_owned()),
                ];
                self.activities.add(1, &attrs);
                self.durations
                    .record(data.number("duration_seconds"), &attrs);
            }
            "resource" => self.resources.add(
                data.0.get("delta").and_then(Value::as_i64).unwrap_or(0),
                &[KeyValue::new("resource", data.text("resource").to_owned())],
            ),
            "resource_bytes" => self.resource_bytes.add(
                data.0
                    .get("delta")
                    .and_then(Value::as_i64)
                    .expect("resource byte delta"),
                &[KeyValue::new("resource", data.text("resource").to_owned())],
            ),
            "configuration_size" => self.configuration_size.record(
                data.integer("bytes"),
                &[KeyValue::new("kind", data.text("kind").to_owned())],
            ),
            "bytes" => self.bytes.add(
                data.integer("bytes"),
                &[KeyValue::new(
                    "direction",
                    data.text("direction").to_owned(),
                )],
            ),
            "first_event" => self
                .first_event
                .record(data.number("duration_seconds"), &stage),
            "first_delivery" => self
                .first_delivery
                .record(data.number("duration_seconds"), &stage),
            "milestone" => self
                .milestones
                .record(data.number("duration_seconds"), &stage),
            "stream_summary" => self.idle.record(data.number("idle_seconds"), &stage),
            "retry" => self.retries.add(
                1,
                &[KeyValue::new("kind", data.text("retry_kind").to_owned())],
            ),
            "failure" | "transport_failure" => self.failures.add(1, &stage),
            _ => {}
        }
    }
}
impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for ObservationLayer {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        if !product_target(attrs.metadata().target()) {
            return;
        }
        if let Some(span) = ctx.span(id) {
            let inherited = span
                .parent()
                .and_then(|p| p.extensions().get::<LogSelection>().cloned());
            if let Some(value) = inherited {
                span.extensions_mut().insert(value);
            }
            let mut fields = Fields::default();
            attrs.record(&mut fields);
            span.extensions_mut().insert(fields);
        }
    }
    fn on_record(&self, id: &Id, values: &Record<'_>, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(id) {
            let mut extensions = span.extensions_mut();
            if let Some(fields) = extensions.get_mut::<Fields>() {
                values.record(fields);
            }
            if extensions.get_mut::<LogSelection>().is_none() {
                if let Some(fields) = extensions.get_mut::<Fields>() {
                    let request = fields.text("request.id");
                    if !request.is_empty() {
                        let selected = super::policy::selected(
                            request.as_bytes(),
                            super::policy::current().logs,
                        );
                        extensions.insert(LogSelection(selected));
                    }
                }
            }
        }
    }
    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        let meta = event.metadata();
        if meta.target().starts_with("opentelemetry") {
            // SDK diagnostics may carry authenticated URLs in their error field. Inspect only
            // the static event name; queue overflow is a degraded pipeline, not a request error.
            let name = meta.name();
            if name.contains("DroppingStarted") || name.ends_with("Emit.AfterShutdown") {
                self.health
                    .failure(if name.starts_with("BatchLog") { 1 } else { 0 }, 3);
            }
            return;
        }
        if !product_target(meta.target()) {
            return;
        }
        let mut data = Fields::default();
        event.record(&mut data);
        self.measure(&data);
        // Measurements and trace spans remain independent of log sampling.
        if !log_enabled(event, &ctx, &data) {
            return;
        }
        let mut correlation = Map::new();
        if let Some(scope) = ctx.event_scope(event) {
            for span in scope.from_root() {
                if let Some(fields) = span.extensions().get::<Fields>() {
                    for (name, value) in &fields.0 {
                        correlation.insert(name.clone(), value.clone());
                    }
                }
            }
        }
        let otel_context = tracing::Span::current().context();
        let otel_span = otel_context.span();
        let trace = otel_span.span_context();
        if trace.is_valid() {
            correlation.insert("trace_id".into(), trace.trace_id().to_string().into());
            correlation.insert("span_id".into(), trace.span_id().to_string().into());
        }
        let now = SystemTime::now();
        let output = serde_json::json!({"timestamp_unix_millis":now.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),
            "level":meta.level().as_str(), "fields":data.0, "context":correlation});
        // Keep the existing structured OTLP body; local output uses tracing's formatter.
        let body = output.to_string();
        if let Some(logger) = &self.logger {
            let mut record = logger.create_log_record();
            record.set_body(AnyValue::from(body));
            record.set_timestamp(now);
            record.set_event_name(meta.name());
            record.set_target(meta.target().to_owned());
            record.set_severity_text(meta.level().as_str());
            record.set_severity_number(match *meta.level() {
                tracing::Level::ERROR => Severity::Error,
                tracing::Level::WARN => Severity::Warn,
                tracing::Level::DEBUG => Severity::Debug,
                tracing::Level::TRACE => Severity::Trace,
                _ => Severity::Info,
            });
            if trace.is_valid() {
                record.set_trace_context(
                    trace.trace_id(),
                    trace.span_id(),
                    Some(trace.trace_flags()),
                );
            }
            // Event fields take precedence over inherited span fields, as in the body.
            correlation.extend(data.0);
            for (name, value) in correlation {
                let value = match value {
                    Value::String(v) => AnyValue::from(v),
                    Value::Bool(v) => AnyValue::from(v),
                    Value::Number(v) if v.is_i64() => {
                        AnyValue::from(v.as_i64().unwrap_or_default())
                    }
                    Value::Number(v) => AnyValue::from(v.as_f64().unwrap_or_default()),
                    _ => continue,
                };
                record.add_attribute(name, value);
            }
            logger.emit(record);
        }
    }
}
// Export our application/transport diagnostics. Dependencies may log authenticated URLs,
// credentials or bodies; their diagnostics stay outside this production telemetry pipeline.
pub(super) fn product_target(target: &str) -> bool {
    target.starts_with("primerouter.") || target.starts_with("primerouter_")
}

fn log_enabled<S: Subscriber + for<'a> LookupSpan<'a>>(
    event: &Event<'_>,
    ctx: &Context<'_, S>,
    data: &Fields,
) -> bool {
    let level = *event.metadata().level();
    if level > super::policy::current().level {
        return false;
    }
    let request_selected = ctx.event_scope(event).and_then(|scope| {
        scope
            .from_root()
            .find_map(|span| span.extensions().get::<LogSelection>().map(|value| value.0))
    });
    // Preserve the Relay-controlled successful-request sampling policy for both sinks.
    !(level >= tracing::Level::INFO
        && request_selected == Some(false)
        && matches!(
            data.text("observation"),
            "activity" | "first_event" | "stream_summary" | "request_summary"
        )
        && !(primerouter_core::observation::ObservationOutcome::parse(data.text("result"))
            .is_some_and(primerouter_core::observation::ObservationOutcome::is_failure)
            || data.text("result") == crate::application::observation::ActivityOutcome::Retry.as_str()))
}

pub(super) struct LogFilter;
impl<S: Subscriber + for<'a> LookupSpan<'a>> tracing_subscriber::layer::Filter<S> for LogFilter {
    fn enabled(&self, meta: &tracing::Metadata<'_>, _: &Context<'_, S>) -> bool {
        product_target(meta.target()) && *meta.level() <= super::policy::current().level
    }

    fn event_enabled(&self, event: &Event<'_>, ctx: &Context<'_, S>) -> bool {
        let mut data = Fields::default();
        event.record(&mut data);
        log_enabled(event, ctx, &data)
    }
}
