use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct OpenAiResponsesWsRuntimePolicy {
    pub(super) connect_timeout: Duration,
    pub(super) write_timeout: Duration,
    pub(super) read_timeout: Duration,
    pub(super) acquire_wait_timeout: Duration,
    pub(super) max_active_per_pool: usize,
    pub(super) max_idle_per_pool: usize,
    pub(super) min_idle_per_pool: usize,
    pub(super) prewarm_enabled: bool,
}

impl Default for OpenAiResponsesWsRuntimePolicy {
    fn default() -> Self {
        let runtime_policy = crate::domain::worker_runtime_policy::current()
            .expect("Worker runtime policy must be installed before opening Responses WebSockets");
        let policy = &runtime_policy.document.codex_responses_websocket;
        Self {
            connect_timeout: Duration::from_millis(policy.connect_timeout_ms),
            write_timeout: Duration::from_millis(policy.write_timeout_ms),
            read_timeout: Duration::from_millis(policy.read_timeout_ms),
            acquire_wait_timeout: Duration::from_millis(policy.acquire_wait_timeout_ms),
            max_active_per_pool: policy.max_active_per_pool,
            max_idle_per_pool: if cfg!(feature = "transport-fingerprint") {
                policy.max_idle_per_pool
            } else {
                0
            },
            min_idle_per_pool: if cfg!(feature = "transport-fingerprint") {
                policy.min_idle_per_pool
            } else {
                0
            },
            prewarm_enabled: cfg!(feature = "transport-fingerprint") && policy.prewarm_enabled,
        }
    }
}
