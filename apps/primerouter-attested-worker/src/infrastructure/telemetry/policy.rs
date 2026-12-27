//! Per-Worker control state. No request content, destinations, credentials or metric policy.
use opentelemetry::trace::{Link, SpanContext, SpanKind, TraceContextExt, TraceId};
use opentelemetry::{Context, KeyValue};
use opentelemetry_sdk::trace::{SamplingDecision, SamplingResult, ShouldSample};
use std::sync::{OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum TelemetryLogLevel {
    Info,
    Debug,
    Trace,
}

impl TelemetryLogLevel {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw {
            "INFO" => Some(Self::Info),
            "DEBUG" => Some(Self::Debug),
            "TRACE" => Some(Self::Trace),
            _ => None,
        }
    }

    pub(crate) const fn to_tracing_level(self) -> tracing::Level {
        match self {
            Self::Info => tracing::Level::INFO,
            Self::Debug => tracing::Level::DEBUG,
            Self::Trace => tracing::Level::TRACE,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Policy {
    pub id: String,
    pub level: tracing::Level,
    pub logs: u32,
    pub traces: u32,
    pub expires: u64,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            id: String::new(),
            level: tracing::Level::INFO,
            logs: 10000,
            traces: 10000,
            expires: 0,
        }
    }
}
static CURRENT: OnceLock<RwLock<Policy>> = OnceLock::new();
fn state() -> &'static RwLock<Policy> {
    CURRENT.get_or_init(|| RwLock::new(Policy::default()))
}
pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}
pub(super) fn current() -> Policy {
    let value = state().read().unwrap_or_else(|e| e.into_inner()).clone();
    if value.expires != 0 && value.expires <= now_ms() {
        Policy {
            id: value.id,
            ..Policy::default()
        }
    } else {
        value
    }
}
pub(super) fn initialize(level: tracing::Level) {
    state().write().unwrap_or_else(|e| e.into_inner()).level = level;
}
pub(super) fn apply(
    value: &primerouter_proto::attested_worker_coordinator::WorkerTelemetryPolicy,
) -> Result<(), ()> {
    let level = TelemetryLogLevel::parse(&value.log_level)
        .ok_or(())?
        .to_tracing_level();
    let now = now_ms();
    if uuid::Uuid::parse_str(&value.policy_id).is_err()
        || value.success_log_sample_permyriad > 10000
        || value.trace_sample_permyriad > 10000
        || (value.expires_at_unix_millis != 0
            && (value.expires_at_unix_millis <= now
                || value.expires_at_unix_millis > now.saturating_add(3_600_000)))
        || (value.expires_at_unix_millis == 0
            && (level != tracing::Level::INFO
                || value.success_log_sample_permyriad != 10000
                || value.trace_sample_permyriad != 10000))
    {
        return Err(());
    }
    *state().write().unwrap_or_else(|e| e.into_inner()) = Policy {
        id: value.policy_id.clone(),
        level,
        logs: value.success_log_sample_permyriad,
        traces: value.trace_sample_permyriad,
        expires: value.expires_at_unix_millis,
    };
    tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
        observation = "configuration", stage = "telemetry.policy", state = "applied",
        policy_id = value.policy_id.as_str(), log_level = value.log_level.as_str(),
        success_log_sample_permyriad = value.success_log_sample_permyriad,
        trace_sample_permyriad = value.trace_sample_permyriad,
        expires_at_unix_millis = value.expires_at_unix_millis);
    Ok(())
}
pub(super) fn selected(identity: &[u8], rate: u32) -> bool {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(identity);
    u64::from_be_bytes(digest[..8].try_into().expect("SHA256 prefix")) % 10000 < u64::from(rate)
}
#[derive(Clone, Debug)]
pub(super) struct DynamicSampler;
impl ShouldSample for DynamicSampler {
    fn should_sample(
        &self,
        parent: Option<&Context>,
        trace_id: TraceId,
        _name: &str,
        _kind: &SpanKind,
        _attributes: &[KeyValue],
        _links: &[Link],
    ) -> SamplingResult {
        let local: Option<SpanContext> = parent
            .map(|cx| cx.span().span_context().clone())
            .filter(|cx| cx.is_valid() && !cx.is_remote());
        let sampled = local
            .as_ref()
            .map(|cx| cx.is_sampled())
            .unwrap_or_else(|| selected(&trace_id.to_bytes(), current().traces));
        SamplingResult {
            decision: if sampled {
                SamplingDecision::RecordAndSample
            } else {
                SamplingDecision::Drop
            },
            attributes: vec![],
            trace_state: local.map(|cx| cx.trace_state().clone()).unwrap_or_default(),
        }
    }
}
