//! Admission and drain accounting share one lock, so zero cannot race a new admission.
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum WorkerDrainLeaseKind {
    Requests = 0,
    Sessions = 1,
    Maintenance = 2,
}

impl WorkerDrainLeaseKind {
    pub(crate) const ALL: [Self; 3] = [Self::Requests, Self::Sessions, Self::Maintenance];

    pub(crate) const fn index(self) -> usize {
        self as usize
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Requests => "requests",
            Self::Sessions => "sessions",
            Self::Maintenance => "maintenance",
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum WorkerLifecycleAction {
    Drain,
    Stop,
    ForceStop,
}

impl WorkerLifecycleAction {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "DRAIN" => Some(Self::Drain),
            "STOP" => Some(Self::Stop),
            "FORCE_STOP" => Some(Self::ForceStop),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum WorkerLifecyclePhase {
    Draining,
    Stopping,
}

impl WorkerLifecyclePhase {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Draining => "DRAINING",
            Self::Stopping => "STOPPING",
        }
    }
}

#[derive(Default, Clone)]
pub(crate) struct Snapshot {
    pub(crate) drain_id: String,
    pub(crate) stopping: bool,
    pub(crate) counts: [u64; 3],
}

impl Snapshot {
    pub(crate) fn count(&self, kind: WorkerDrainLeaseKind) -> u64 {
        self.counts[kind.index()]
    }

    pub(crate) fn phase(&self) -> WorkerLifecyclePhase {
        if self.stopping {
            WorkerLifecyclePhase::Stopping
        } else {
            WorkerLifecyclePhase::Draining
        }
    }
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
struct LeaseInner(WorkerDrainLeaseKind);
impl Drop for LeaseInner {
    fn drop(&mut self) {
        let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
        s.counts[self.0.index()] -= 1;
    }
}
pub(crate) fn enter(kind: WorkerDrainLeaseKind) -> Option<Lease> {
    let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
    if !s.drain_id.is_empty() {
        return None;
    }
    s.counts[kind.index()] += 1;
    Some(Lease {
        _inner: Arc::new(LeaseInner(kind)),
    })
}
pub(crate) fn snapshot() -> Snapshot {
    state().lock().unwrap_or_else(|e| e.into_inner()).clone()
}
pub(crate) fn command(id: &str, action: Option<WorkerLifecycleAction>) -> Snapshot {
    let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
    if !id.is_empty() && (s.drain_id.is_empty() || s.drain_id == id) {
        match action {
            Some(WorkerLifecycleAction::Drain) => s.drain_id = id.to_owned(),
            Some(WorkerLifecycleAction::Stop) if !s.drain_id.is_empty() => {
                if s.counts.iter().all(|v| *v == 0) {
                    s.stopping = true;
                }
            }
            Some(WorkerLifecycleAction::ForceStop) if !s.drain_id.is_empty() => {
                s.stopping = true;
            }
            _ => {}
        }
    }
    s.clone()
}

// Existing admitted work can spawn asynchronous review after DRAIN; it still belongs to drain accounting.
pub(crate) fn hold_existing(kind: WorkerDrainLeaseKind) -> Lease {
    state().lock().unwrap_or_else(|e| e.into_inner()).counts[kind.index()] += 1;
    Lease {
        _inner: Arc::new(LeaseInner(kind)),
    }
}
