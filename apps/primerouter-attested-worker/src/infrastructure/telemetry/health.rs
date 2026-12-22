use super::local::LocalLog;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing_subscriber::fmt::MakeWriter;

pub(super) const SIGNALS: [&str; 3] = ["traces", "logs", "metrics"];
pub(super) const PHASES: [&str; 8] = [
    "initialization",
    "export",
    "shutdown",
    "queue_drop",
    "local_write",
    "local_queue_drop", // Preserved metric label; the removed local queue cannot drop records.
    "authentication",
    "response_limit",
];

#[derive(Debug)]
pub(super) struct Health {
    pub(super) local: LocalLog,
    counters: [[AtomicU64; PHASES.len()]; 3],
    last_notice: [[AtomicU64; PHASES.len()]; 3],
    reported: [[AtomicU64; PHASES.len()]; 3],
}
impl Health {
    pub(super) fn new(local: LocalLog) -> Self {
        Self {
            local,
            counters: std::array::from_fn(|_| std::array::from_fn(|_| AtomicU64::new(0))),
            last_notice: std::array::from_fn(|_| std::array::from_fn(|_| AtomicU64::new(0))),
            reported: std::array::from_fn(|_| std::array::from_fn(|_| AtomicU64::new(0))),
        }
    }
    pub(super) fn failure(&self, signal: usize, phase: usize) {
        let count = self.counters[signal][phase].fetch_add(1, Ordering::Relaxed) + 1;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let last = self.last_notice[signal][phase].load(Ordering::Relaxed);
        if (last == 0 || now.saturating_sub(last) >= 30)
            && self.last_notice[signal][phase]
                .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            self.notice(signal, phase, count, false, None);
        }
    }
    pub(super) fn export_failure(&self, signal: usize, error: &impl std::fmt::Display) {
        let count = self.counters[signal][1].fetch_add(1, Ordering::Relaxed) + 1;
        self.notice(signal, 1, count, false, Some(&error.to_string()));
    }
    fn notice(&self, signal: usize, phase: usize, count: u64, summary: bool, error: Option<&str>) {
        let previous = self.reported[signal][phase].fetch_max(count, Ordering::Relaxed);
        if count <= previous {
            return;
        }
        // Report exporter failures on the independent stderr sink, without recursively exporting them.
        let notice = serde_json::json!({
            "timestamp_unix_millis": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),
            "level":"WARN", "fields": {
                "observation":"telemetry_failure", "signal":SIGNALS[signal],
                "phase":PHASES[phase], "failures":count, "degraded":true,
                "suppressed": count.saturating_sub(previous).saturating_sub(u64::from(!summary)),
                "summary": summary, "error": error
            }, "context": {}
        });
        // The writer counts and returns I/O failures; do not recursively log a stderr failure.
        let _ = writeln!(self.local.make_writer(), "{notice}");
    }
    pub(super) fn flush(&self) {
        for signal in 0..SIGNALS.len() {
            for phase in 0..PHASES.len() {
                self.notice(signal, phase, self.read(signal, phase), true, None);
            }
        }
    }
    pub(super) fn read(&self, signal: usize, phase: usize) -> u64 {
        let count = self.counters[signal][phase].load(Ordering::Relaxed);
        count
            + match (signal, phase) {
                (1, 4) => self.local.failed(),
                _ => 0,
            }
    }
}
