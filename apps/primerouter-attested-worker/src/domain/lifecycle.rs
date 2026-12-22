//! Admission and drain accounting share one lock, so zero cannot race a new admission.
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Default, Clone)]
pub(crate) struct Snapshot {
    pub(crate) drain_id: String,
    pub(crate) stopping: bool,
    pub(crate) counts: [u64; 3],
}
static STATE: OnceLock<Mutex<Snapshot>> = OnceLock::new();
fn state() -> &'static Mutex<Snapshot> {
    STATE.get_or_init(Mutex::default)
}

#[derive(Clone)]
pub(crate) struct Lease {
    // The last owner releases the drain count through LeaseInner::drop.
    _inner: Arc<LeaseInner>,
}
struct LeaseInner(usize);
impl Drop for LeaseInner {
    fn drop(&mut self) {
        let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
        s.counts[self.0] -= 1;
    }
}
pub(crate) fn enter(kind: usize) -> Option<Lease> {
    let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
    if !s.drain_id.is_empty() {
        return None;
    }
    s.counts[kind] += 1;
    Some(Lease {
        _inner: Arc::new(LeaseInner(kind)),
    })
}
pub(crate) fn snapshot() -> Snapshot {
    state().lock().unwrap_or_else(|e| e.into_inner()).clone()
}
pub(crate) fn command(id: &str, action: &str) -> Snapshot {
    let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
    if !id.is_empty() && (s.drain_id.is_empty() || s.drain_id == id) {
        match action {
            "DRAIN" => s.drain_id = id.to_owned(),
            "STOP" | "FORCE_STOP" if !s.drain_id.is_empty() => {
                if action == "FORCE_STOP" || s.counts.iter().all(|v| *v == 0) {
                    s.stopping = true;
                }
            }
            _ => {}
        }
    }
    s.clone()
}

// Existing admitted work can spawn asynchronous review after DRAIN; it still belongs to drain accounting.
pub(crate) fn hold_existing(kind: usize) -> Lease {
    state().lock().unwrap_or_else(|e| e.into_inner()).counts[kind] += 1;
    Lease {
        _inner: Arc::new(LeaseInner(kind)),
    }
}
