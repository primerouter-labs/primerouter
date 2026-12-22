use super::{AgentResult, AgentSession, PartnerUpstreamOpenPipeCommand};
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub(super) struct PipeObservation(Arc<Observation>);
struct Observation {
    pipe_id: String,
    connection_id: String,
    generation: u64,
    started: Instant,
    progress: Mutex<Progress>,
}
#[derive(Default)]
struct Progress {
    upstream_bytes: u64,
    relay_bytes: u64,
    last_upstream_at_ms: Option<u128>,
    last_relay_at_ms: Option<u128>,
    end: Option<&'static str>,
    error: Option<String>,
}
impl PipeObservation {
    pub(super) fn new(session: &AgentSession, open: &PartnerUpstreamOpenPipeCommand) -> Self {
        Self(Arc::new(Observation {
            pipe_id: open.pipe_id.clone(),
            connection_id: session.connection_id.clone(),
            generation: session.generation,
            started: Instant::now(),
            progress: Mutex::new(Progress::default()),
        }))
    }
    pub(super) fn upstream_received(&self, bytes: usize) {
        let mut p = self.0.progress.lock().unwrap_or_else(|e| e.into_inner());
        p.upstream_bytes += bytes as u64;
        p.last_upstream_at_ms = Some(now_ms());
    }
    pub(super) fn relay_received(&self, bytes: usize) {
        let mut p = self.0.progress.lock().unwrap_or_else(|e| e.into_inner());
        p.relay_bytes += bytes as u64;
        p.last_relay_at_ms = Some(now_ms());
    }
    pub(super) fn ended(&self, end: &'static str, error: Option<String>) {
        let mut p = self.0.progress.lock().unwrap_or_else(|e| e.into_inner());
        p.end = Some(end);
        p.error = error;
    }
    pub(super) async fn finish(&self, result: &AgentResult<String>) -> io::Result<()> {
        let record = {
            let p = self.0.progress.lock().unwrap_or_else(|e| e.into_inner());
            format!(
                "partner upstream pipe terminated: at_ms={} pipe_id={} connection_id={} generation={} elapsed_ms={} upstream_bytes={} relay_bytes={} last_upstream_at_ms={:?} last_relay_at_ms={:?} observed_end={:?} observed_error={:?} result={:?}\n",
                now_ms(),
                self.0.pipe_id,
                self.0.connection_id,
                self.0.generation,
                self.0.started.elapsed().as_millis(),
                p.upstream_bytes,
                p.relay_bytes,
                p.last_upstream_at_ms,
                p.last_relay_at_ms,
                p.end,
                p.error,
                result
            )
        };
        tracing::info!(target: "partner_pipe", "{}", record.trim_end());
        tokio::task::spawn_blocking(move || persist_file("upstream-pipes.log", &record))
            .await
            .map_err(io::Error::other)?
    }
}
pub(super) fn control(event: &str, details: &str) {
    let record = format!(
        "partner control: at_ms={} event={} details={}\n",
        now_ms(),
        event,
        details
    );
    tracing::info!(target: "partner_control", "{}", record.trim_end());
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(move || {
            if let Err(error) = persist_file("upstream-control.log", &record) {
                tracing::error!(%error, "Partner control log could not be persisted");
            }
        });
    } else if let Err(error) = persist_file("upstream-control.log", &record) {
        tracing::error!(%error, "Partner control log could not be persisted");
    }
}
fn persist_file(file: &str, record: &str) -> io::Result<()> {
    let directory = crate::infrastructure::credential::default_partner_data_dir()?.join("logs");
    std::fs::create_dir_all(&directory)?;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join(file))?
        .write_all(record.as_bytes())
}
fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}
