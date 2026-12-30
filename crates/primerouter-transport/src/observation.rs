//! Domain-neutral transport measurements. No URLs, headers, payloads, or Display sources.
use primerouter_core::observation::ObservationOutcome;
use std::{error::Error, time::Instant};
use tracing::{Instrument, Span};
pub(crate) const TARGET: &str = "primerouter.transport.observation";

pub(crate) struct Activity {
    stage: &'static str,
    started: Instant,
    span: Span,
    finished: bool,
}
impl Activity {
    pub(crate) fn new(stage: &'static str) -> Self {
        let span = tracing::info_span!(target: TARGET, "transport.stage", otel.name = stage, stage);
        Self::start(stage, span)
    }
    pub(crate) fn measured(stage: &'static str) -> Self {
        Self::start(stage, Span::current())
    }
    fn start(stage: &'static str, span: Span) -> Self {
        span.in_scope(
            || tracing::debug!(name: "worker.observation", target: TARGET, observation = "activity", stage, state = "started"),
        );
        Self {
            stage,
            started: Instant::now(),
            span,
            finished: false,
        }
    }
    pub(crate) fn finish(&mut self, outcome: ObservationOutcome) {
        if self.finished {
            return;
        }
        self.finished = true;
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
    pub(crate) fn result<T, E: Error + 'static>(&mut self, result: &Result<T, E>) {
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
pub(crate) async fn observe<T, E: Error + 'static>(
    stage: &'static str,
    future: impl std::future::Future<Output = Result<T, E>>,
) -> Result<T, E> {
    let mut activity = Activity::new(stage);
    let result = future.instrument(activity.span.clone()).await;
    activity.result(&result);
    result
}
pub(crate) fn failure(stage: &'static str, error: &(dyn Error + 'static)) {
    let mut current = Some(error);
    let mut depth = 0_u64;
    while let Some(error) = current.filter(|_| depth < 32) {
        if let Some(error) = error.downcast_ref::<hyper::Error>() {
            tracing::error!(name: "worker.observation", target: TARGET, observation = "transport_cause", stage, cause_depth = depth,
                hyper_kind = "hyper", is_timeout = error.is_timeout(), is_closed = error.is_closed(),
                is_canceled = error.is_canceled(), is_incomplete = error.is_incomplete_message(),
                is_parse = error.is_parse(), is_user = error.is_user());
        } else if let Some(error) = error.downcast_ref::<std::io::Error>() {
            tracing::error!(name: "worker.observation", target: TARGET, observation = "transport_cause", stage, cause_depth = depth,
                io_kind = format!("{:?}", error.kind()), os_error = i64::from(error.raw_os_error().unwrap_or(0)));
        } else if let Some(error) = error.downcast_ref::<reqwest::Error>() {
            tracing::error!(name: "worker.observation", target: TARGET, observation = "transport_cause", stage, cause_depth = depth,
                hyper_kind = "reqwest", is_timeout = error.is_timeout());
        } else if let Some(error) = error.downcast_ref::<rustls::Error>() {
            let kind = match error {
                rustls::Error::InvalidCertificate(_) | rustls::Error::NoCertificatesPresented => {
                    "certificate"
                }
                rustls::Error::AlertReceived(_) => "alert",
                _ => "protocol",
            };
            tracing::error!(name: "worker.observation", target: TARGET, observation = "transport_cause", stage, cause_depth = depth, tls_kind = kind);
        }
        current = error.source();
        depth += 1;
    }
    tracing::error!(name: "worker.observation", target: TARGET, observation = "transport_failure", stage, cause_depth = depth,
        cause_chain_truncated = current.is_some());
}
pub(crate) fn headers(version: Option<hyper::Version>, status: u16) {
    tracing::info!(name: "worker.observation", target: TARGET, observation = "headers", stage = "transport.headers",
        http_version = version_name(version), http_status = u64::from(status));
}
pub(crate) fn version_name(version: Option<hyper::Version>) -> &'static str {
    match version {
        Some(hyper::Version::HTTP_09) => "0.9",
        Some(hyper::Version::HTTP_10) => "1.0",
        Some(hyper::Version::HTTP_11) => "1.1",
        Some(hyper::Version::HTTP_2) => "2",
        Some(hyper::Version::HTTP_3) => "3",
        _ => "unknown",
    }
}

pub(crate) struct BodyObservation {
    started: Instant,
    last: Instant,
    bytes: u64,
    finished: bool,
    failed: bool,
    span: Span,
}
impl BodyObservation {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            last: Instant::now(),
            bytes: 0,
            finished: false,
            failed: false,
            span: Span::current(),
        }
    }
    fn chunk(&mut self, chunk: &crate::error::TransportResult<bytes::Bytes>) {
        if let Ok(chunk) = chunk {
            if self.bytes == 0 && !chunk.is_empty() {
                tracing::info!(name: "worker.observation", target: TARGET, observation = "first_event", stage = "transport.body",
                    duration_seconds = self.started.elapsed().as_secs_f64());
            }
            self.bytes = self.bytes.saturating_add(chunk.len() as u64);
            if !chunk.is_empty() {
                self.last = Instant::now();
            }
        } else if let Err(error) = chunk {
            self.failed = true;
            failure("transport.body", error);
        }
    }
}
impl Drop for BodyObservation {
    fn drop(&mut self) {
        let _entered = self.span.enter();
        tracing::info!(name: "worker.observation", target: TARGET, observation = "stream_summary", stage = "transport.body",
            result = if self.failed {
                ObservationOutcome::Error.as_str()
            } else if self.finished {
                "eof"
            } else {
                ObservationOutcome::Interrupted.as_str()
            }, upstream_bytes = self.bytes,
            last_event = if self.failed { "error" } else if self.bytes == 0 { "none" } else { "data" },
            idle_seconds = self.last.elapsed().as_secs_f64(), duration_seconds = self.started.elapsed().as_secs_f64());
    }
}
pub(crate) fn body(
    stream: crate::http::async_client::AsyncHttpByteStream,
) -> crate::http::async_client::AsyncHttpByteStream {
    use futures_util::StreamExt;
    let span = Span::current();
    Box::pin(futures_util::stream::unfold(
        (stream, BodyObservation::new(), span),
        |(mut stream, mut observation, span)| async move {
            let next = stream.next().instrument(span.clone()).await;
            match next {
                Some(chunk) => {
                    span.in_scope(|| observation.chunk(&chunk));
                    Some((chunk, (stream, observation, span)))
                }
                None => {
                    observation.finished = true;
                    span.in_scope(|| drop(observation));
                    None
                }
            }
        },
    ))
}

pub(crate) struct ResourceGuard(&'static str);
impl ResourceGuard {
    pub(crate) fn new(name: &'static str) -> Self {
        tracing::trace!(name: "worker.observation", target: TARGET, observation = "resource", resource = name, delta = 1_i64);
        Self(name)
    }
}
impl Drop for ResourceGuard {
    fn drop(&mut self) {
        tracing::trace!(name: "worker.observation", target: TARGET, observation = "resource", resource = self.0, delta = -1_i64);
    }
}
