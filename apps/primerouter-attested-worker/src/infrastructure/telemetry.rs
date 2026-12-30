pub(crate) mod control;
mod export;
mod health;
mod http;
mod layer;
mod local;
#[cfg(target_os = "linux")]
mod memory;
mod panic;
mod policy;

use export::Observed;
use health::Health;
use layer::{LogFilter, ObservationLayer, product_target};
use opentelemetry::{global, logs::LoggerProvider as _, trace::TracerProvider as _};
use opentelemetry_otlp::{Protocol, WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::{
    Resource, logs::SdkLoggerProvider, metrics::SdkMeterProvider,
    propagation::TraceContextPropagator, trace::SdkTracerProvider,
};
use std::{sync::Arc, time::Duration};
use tracing_subscriber::{Layer, layer::SubscriberExt, util::SubscriberInitExt};

const SERVICE: &str = "primerouter-attested-worker";
const OTLP_HTTP_PROTOBUF_PROTOCOL: &str = "http/protobuf";

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
enum TelemetrySignal {
    Traces,
    Logs,
    Metrics,
}

impl TelemetrySignal {
    const ALL: [Self; 3] = [Self::Traces, Self::Logs, Self::Metrics];

    const fn env_name(self) -> &'static str {
        match self {
            Self::Traces => "TRACES",
            Self::Logs => "LOGS",
            Self::Metrics => "METRICS",
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Traces => 0,
            Self::Logs => 1,
            Self::Metrics => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
enum TelemetryExporterKind {
    None,
    Otlp,
}

impl TelemetryExporterKind {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "none" => Some(Self::None),
            "otlp" => Some(Self::Otlp),
            _ => None,
        }
    }
}

/// The bootstrap owns one pipeline for the whole runtime, including registration and control.
/// Logs use the configured OTLP exporter, or standard stderr when log export is disabled.
pub(crate) struct TelemetryGuard {
    traces: SdkTracerProvider,
    logs: Option<SdkLoggerProvider>,
    metrics: SdkMeterProvider,
    health: Arc<Health>,
}
impl TelemetryGuard {
    pub(crate) fn install() -> Self {
        panic::install_hook();
        global::set_text_map_propagator(TraceContextPropagator::new());
        let local = local::LocalLog::default();
        let health = Arc::new(Health::new(local));
        let http = http::client().ok().map(|inner| http::ExportClient {
            inner,
            health: health.clone(),
        });
        let name = env_non_empty("OTEL_SERVICE_NAME").unwrap_or_else(|| SERVICE.to_owned());
        // Do not auto-detect the host name, process arguments, paths, or arbitrary resource env.
        let mut resource = Resource::builder_empty()
            .with_service_name(name)
            .with_attribute(opentelemetry::KeyValue::new(
                "service.version",
                env!("CARGO_PKG_VERSION"),
            ));
        if let Some(instance) = env_non_empty("PRIMEROUTER_TELEMETRY_INSTANCE_ID") {
            resource = resource.with_attribute(opentelemetry::KeyValue::new(
                "service.instance.id",
                instance,
            ));
        }
        let resource = resource.build();
        // Trusted production policy: retain safe spans even when an incoming client marks its
        // parent unsampled. Logs and metrics have independent policies.
        let mut trace_builder = SdkTracerProvider::builder()
            .with_sampler(policy::DynamicSampler)
            .with_resource(resource.clone());
        if enabled(TelemetrySignal::Traces, &health) && http.is_some() {
            match opentelemetry_otlp::SpanExporter::builder()
                .with_http()
                .with_http_client(http.as_ref().expect("checked exporter client").clone())
                .with_protocol(Protocol::HttpBinary)
                .build()
            {
                Ok(inner) => {
                    trace_builder = trace_builder.with_batch_exporter(Observed {
                        inner,
                        health: health.clone(),
                    })
                }
                Err(_) => health.failure(TelemetrySignal::Traces.index(), 0),
            }
        }
        if http.is_none() {
            for signal in TelemetrySignal::ALL {
                health.failure(signal.index(), 0);
            }
        }
        let traces = trace_builder.build();
        let export_logs = enabled(TelemetrySignal::Logs, &health);
        let logs = if export_logs && http.is_some() {
            match opentelemetry_otlp::LogExporter::builder()
                .with_http()
                .with_http_client(http.as_ref().expect("checked exporter client").clone())
                .with_protocol(Protocol::HttpBinary)
                .build()
            {
                Ok(inner) => Some(
                    SdkLoggerProvider::builder()
                        .with_resource(resource.clone())
                        .with_batch_exporter(Observed {
                            inner,
                            health: health.clone(),
                        })
                        .build(),
                ),
                Err(_) => {
                    health.failure(TelemetrySignal::Logs.index(), 0);
                    None
                }
            }
        } else {
            None
        };
        let mut meter_builder = SdkMeterProvider::builder()
            .with_resource(resource)
            .with_view(|_| {
                opentelemetry_sdk::metrics::Stream::builder()
                    .with_cardinality_limit(512)
                    .build()
                    .ok()
            });
        if enabled(TelemetrySignal::Metrics, &health) && http.is_some() {
            match opentelemetry_otlp::MetricExporter::builder()
                .with_http()
                .with_http_client(http.as_ref().expect("checked exporter client").clone())
                .with_protocol(Protocol::HttpBinary)
                .build()
            {
                Ok(inner) => {
                    meter_builder = meter_builder.with_periodic_exporter(Observed {
                        inner,
                        health: health.clone(),
                    })
                }
                Err(_) => health.failure(TelemetrySignal::Metrics.index(), 0),
            }
        }
        let metrics = meter_builder.build();
        let observation = ObservationLayer::new(
            &metrics,
            logs.as_ref().map(|p| p.logger(SERVICE)),
            health.clone(),
        );
        let initialized = tracing_subscriber::registry()
            .with(
                tracing_opentelemetry::layer()
                    .with_tracer(traces.tracer(SERVICE))
                    .with_location(false)
                    .with_threads(false)
                    .with_error_fields_to_exceptions(false)
                    .with_error_records_to_exceptions(false)
                    .with_error_events_to_exceptions(false)
                    .with_filter(tracing_subscriber::filter::filter_fn(|m| {
                        // Resource and activity events still feed ObservationLayer's
                        // metrics. Normal DEBUG/TRACE detail is not a trace event.
                        product_target(m.target()) && *m.level() <= tracing::Level::INFO
                    })),
            )
            .with(observation)
            .with((!export_logs).then(|| {
                tracing_subscriber::fmt::layer()
                    .json()
                    .with_current_span(false)
                    .with_ansi(false)
                    .with_writer(health.local.clone())
                    .with_filter(LogFilter)
            }))
            .try_init();
        if initialized.is_err() {
            health.failure(TelemetrySignal::Logs.index(), 0);
        }
        global::set_tracer_provider(traces.clone());
        global::set_meter_provider(metrics.clone());
        tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
            observation = "runtime", stage = "telemetry", state = "initialized");
        Self {
            traces,
            logs,
            metrics,
            health,
        }
    }
}
impl Drop for TelemetryGuard {
    fn drop(&mut self) {
        let timeout = crate::domain::worker_runtime_policy::current()
            .ok()
            .map(|policy| Duration::from_millis(policy.document.rpc.telemetry_shutdown_timeout_ms))
            .unwrap_or(Duration::from_secs(5));
        // Independent bounded shutdowns; a failed trace exporter cannot skip logs/metrics.
        if self.traces.shutdown_with_timeout(timeout).is_err() {
            self.health.failure(TelemetrySignal::Traces.index(), 2);
        }
        if let Some(logs) = &self.logs {
            if logs.shutdown_with_timeout(timeout).is_err() {
                self.health.failure(TelemetrySignal::Logs.index(), 2);
            }
        }
        if self.metrics.shutdown_with_timeout(timeout).is_err() {
            self.health.failure(TelemetrySignal::Metrics.index(), 2);
        }
        self.health.flush();
    }
}

fn enabled(signal: TelemetrySignal, health: &Health) -> bool {
    if env_non_empty("OTEL_SDK_DISABLED").is_some_and(|v| v.eq_ignore_ascii_case("true")) {
        return false;
    }
    let signal_name = signal.env_name();
    let endpoint = env_non_empty(&format!("OTEL_EXPORTER_OTLP_{signal_name}_ENDPOINT"))
        .or_else(|| env_non_empty("OTEL_EXPORTER_OTLP_ENDPOINT"));
    let exporter = env_non_empty(&format!("OTEL_{signal_name}_EXPORTER"))
        .map(|raw| TelemetryExporterKind::parse(&raw))
        .unwrap_or_else(|| {
            Some(if endpoint.is_some() {
                TelemetryExporterKind::Otlp
            } else {
                TelemetryExporterKind::None
            })
        });
    if exporter == Some(TelemetryExporterKind::None) {
        return false;
    }
    let protocol = env_non_empty(&format!("OTEL_EXPORTER_OTLP_{signal_name}_PROTOCOL"))
        .or_else(|| env_non_empty("OTEL_EXPORTER_OTLP_PROTOCOL"));
    if exporter != Some(TelemetryExporterKind::Otlp)
        || !endpoint.as_deref().is_some_and(http::endpoint_allowed)
        || protocol.is_some_and(|v| v != OTLP_HTTP_PROTOBUF_PROTOCOL)
    {
        health.failure(signal.index(), 0);
        return false;
    }
    true
}
fn env_non_empty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

pub(crate) fn credential_inventory(count: impl Fn() -> u64 + Send + Sync + 'static) {
    global::meter("primerouter.worker")
        .u64_observable_gauge("worker.credentials.local")
        .with_callback(move |observer| observer.observe(count(), &[]))
        .build();
}

// Explicit zeros and incarnation/drain labels distinguish an idle Worker from missing telemetry.
pub(crate) fn lifecycle_metrics(worker_id: String, incarnation_id: String) {
    let observed_worker = worker_id.clone();
    let observed_incarnation = incarnation_id.clone();
    global::meter("primerouter.worker")
        .u64_observable_gauge("worker.lifecycle.observed_at")
        .with_callback(move |observer| {
            let snapshot = crate::domain::lifecycle::snapshot();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            observer.observe(
                now,
                &[
                    opentelemetry::KeyValue::new("attested_worker_id", observed_worker.clone()),
                    opentelemetry::KeyValue::new(
                        "worker_incarnation_id",
                        observed_incarnation.clone(),
                    ),
                    opentelemetry::KeyValue::new("drain_id", snapshot.drain_id),
                ],
            );
        })
        .build();
    global::meter("primerouter.worker")
        .u64_observable_gauge("worker.lifecycle.active")
        .with_callback(move |observer| {
            let snapshot = crate::domain::lifecycle::snapshot();
            for kind in crate::domain::lifecycle::WorkerDrainLeaseKind::ALL {
                observer.observe(
                    snapshot.count(kind),
                    &[
                        opentelemetry::KeyValue::new("attested_worker_id", worker_id.clone()),
                        opentelemetry::KeyValue::new(
                            "worker_incarnation_id",
                            incarnation_id.clone(),
                        ),
                        opentelemetry::KeyValue::new("drain_id", snapshot.drain_id.clone()),
                        opentelemetry::KeyValue::new("kind", kind.as_str()),
                    ],
                );
            }
        })
        .build();
}
