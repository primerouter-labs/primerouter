use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use primerouter_error_contract::ErrorCause;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::{Arc, OnceLock, RwLock};

pub(crate) const WORKER_RUNTIME_POLICY_CAPABILITIES: &[&str] = &[
    "worker-runtime-policy-v1",
    "codex-sticky-rate-limit-retry-v1",
    "worker-runtime-timeouts-v1",
    "network-route-v1",
];

#[derive(Clone, Debug)]
pub(crate) struct ActiveWorkerRuntimePolicy {
    pub revision: u64,
    pub payload_sha256: String,
    pub document: WorkerRuntimePolicyDocument,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WorkerRuntimePolicyDocument {
    pub schema_version: u32,
    pub network_route: NetworkRoutePolicy,
    pub control: ControlPolicy,
    pub registry: RegistryPolicy,
    pub upstream: UpstreamPolicy,
    pub probe: ProbePolicy,
    pub retry: RetryPolicy,
    pub cache: CachePolicy,
    pub http_transport: HttpTransportPolicy,
    pub moderation: ModerationRuntimePolicy,
    pub codex_responses_websocket: CodexResponsesWebSocketPolicy,
    pub realtime: RealtimePolicy,
    pub rpc: RpcPolicy,
    pub attestation: AttestationPolicy,
    pub buffers: BufferPolicy,
}

// Shared platform policy is delivered at runtime. Only Relay evaluates health/leases.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NetworkRoutePolicy {
    pub failure_threshold: u64,
    pub failure_window_ms: u64,
    pub sample_window_ms: u64,
    pub max_samples: u64,
    pub prior_successes: u64,
    pub prior_samples: u64,
    pub initial_cooldown_ms: u64,
    pub second_cooldown_ms: u64,
    pub max_cooldown_ms: u64,
    pub recovery_successes: u64,
    pub trial_lease_ms: u64,
    pub rpc_timeout_ms: u64,
    pub report_retry_delay_ms: u64,
    pub report_max_attempts: u64,
    pub codex_ws_retry_budget: u64,
    pub codex_ws_retry_delay_ms: u64,
    pub neutral_trial_delay_ms: u64,
    pub lease_renew_interval_ms: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ControlPolicy {
    pub reconnect_delay_ms: u64,
    pub heartbeat_interval_ms: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RegistryPolicy {
    pub heartbeat_interval_ms: u64,
    pub egress_observation_interval_ms: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UpstreamPolicy {
    pub request_timeout_ms: u64,
    pub text_stream_idle_timeout_ms: u64,
    pub image_stream_idle_timeout_ms: u64,
    pub completion_account_retry_control_timeout_ms: u64,
    pub partner_connect_result_timeout_ms: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ProbePolicy {
    pub account_maintenance_timeout_ms: u64,
    pub account_benefits_timeout_ms: u64,
    pub benefits_query_timeout_ms: u64,
    pub benefits_mutation_timeout_ms: u64,
    pub reset_verification_timeout_ms: u64,
    pub reset_usage_refresh_timeout_ms: u64,
    pub route_latency_timeout_ms: u64,
    pub monitor_timeout_ms: u64,
    pub monitor_ping_timeout_ms: u64,
    pub degraded_threshold_ms: u64,
    pub response_excerpt_chars: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RetryPolicy {
    pub codex_sticky_rate_limit_window_ms: u64,
    pub codex_sticky_rate_limit_delay_ms: u64,
    pub codex_sticky_rate_limit_max_delay_ms: u64,
    pub probe_transport_delays_ms: Vec<u64>,
    pub upstream_signal_initial_delay_ms: u64,
    pub upstream_signal_max_delay_ms: u64,
    pub upstream_signal_pending_reports: usize,
    pub moderation_call_max_attempts: usize,
    pub moderation_retry_delay_ms: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CachePolicy {
    pub moderation_decision_ttl_ms: u64,
    pub moderation_decision_max_entries: usize,
    pub moderation_session_ttl_ms: u64,
    pub moderation_session_max_entries: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct HttpTransportPolicy {
    pub raw_http1_pool: TransportPoolPolicy,
    pub raw_websocket_http1_pool: TransportPoolPolicy,
    pub http2_client_pool: TransportPoolPolicy,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TransportPoolPolicy {
    pub enabled: bool,
    pub idle_timeout_seconds: u64,
    pub max_entries: usize,
    pub max_idle_per_key: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ModerationRuntimePolicy {
    pub call_timeout_ms: u64,
    pub failure_cooldown_ms: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CodexResponsesWebSocketPolicy {
    pub connect_timeout_ms: u64,
    pub write_timeout_ms: u64,
    pub read_timeout_ms: u64,
    pub acquire_wait_timeout_ms: u64,
    pub connection_max_age_ms: u64,
    pub health_check_idle_ms: u64,
    pub health_check_timeout_ms: u64,
    pub binding_ttl_ms: u64,
    pub max_active_per_pool: usize,
    pub max_idle_per_pool: usize,
    pub min_idle_per_pool: usize,
    pub prewarm_enabled: bool,
    pub prewarm_cooldown_ms: u64,
    pub prewarm_failure_suppress: usize,
    pub prewarm_failure_window_ms: u64,
    pub background_sweep_interval_ms: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RealtimePolicy {
    pub detached_retention_ms: u64,
    pub idle_ping_interval_ms: u64,
    pub idle_ping_timeout_ms: u64,
    pub responses_preflight_ping_idle_ms: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RpcPolicy {
    pub moderation_result_timeout_ms: u64,
    pub telemetry_shutdown_timeout_ms: u64,
    pub protocol_schema_timeout_ms: u64,
    pub compatibility_artifact_timeout_ms: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AttestationPolicy {
    pub certificate_connect_timeout_ms: u64,
    pub certificate_request_timeout_ms: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BufferPolicy {
    pub completion_request_start_max_bytes: usize,
    pub partial_sse_line_max_bytes: usize,
    pub upstream_signal_frame_max_bytes: usize,
    pub transport_reason_max_chars: usize,
}

impl ActiveWorkerRuntimePolicy {
    pub(crate) fn compile(
        schema_version: u32,
        revision: u64,
        payload_json: &str,
        payload_sha256: &str,
        required_capabilities: &[String],
    ) -> AttestedWorkerResult<Self> {
        if schema_version != 1 {
            return Err(policy_error(
                AttestedWorkerRuntimeStatus::WorkerRuntimePolicySchemaUnsupported,
                ErrorCause::message(format!("unsupported schema version {schema_version}")),
            ));
        }
        let actual_hash = format!("{:x}", Sha256::digest(payload_json.as_bytes()));
        if actual_hash != payload_sha256 {
            return Err(policy_error(
                AttestedWorkerRuntimeStatus::WorkerRuntimePolicyHashMismatch,
                ErrorCause::message("payload SHA-256 mismatch"),
            ));
        }
        let supported = WORKER_RUNTIME_POLICY_CAPABILITIES
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        let missing = required_capabilities
            .iter()
            .map(String::as_str)
            .filter(|capability| !supported.contains(capability))
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            return Err(policy_error(
                AttestedWorkerRuntimeStatus::WorkerRuntimePolicyCapabilityUnsupported,
                ErrorCause::message(format!("unsupported capabilities: {}", missing.join(", "))),
            ));
        }
        let document: WorkerRuntimePolicyDocument =
            serde_json::from_str(payload_json).map_err(|error| {
                policy_error(
                    AttestedWorkerRuntimeStatus::WorkerRuntimePolicyJsonInvalid,
                    ErrorCause::source(error),
                )
            })?;
        if document.schema_version != schema_version {
            return Err(policy_error(
                AttestedWorkerRuntimeStatus::WorkerRuntimePolicySchemaUnsupported,
                ErrorCause::message("envelope and payload schema versions differ"),
            ));
        }
        document.validate()?;
        Ok(Self {
            revision,
            payload_sha256: payload_sha256.to_string(),
            document,
        })
    }
}

impl WorkerRuntimePolicyDocument {
    fn validate(&self) -> AttestedWorkerResult<()> {
        let required_durations = [
            self.control.reconnect_delay_ms,
            self.control.heartbeat_interval_ms,
            self.registry.heartbeat_interval_ms,
            self.registry.egress_observation_interval_ms,
            self.upstream.request_timeout_ms,
            self.upstream.text_stream_idle_timeout_ms,
            self.upstream.image_stream_idle_timeout_ms,
            self.upstream.completion_account_retry_control_timeout_ms,
            self.upstream.partner_connect_result_timeout_ms,
            self.probe.account_maintenance_timeout_ms,
            self.probe.account_benefits_timeout_ms,
            self.probe.benefits_query_timeout_ms,
            self.probe.benefits_mutation_timeout_ms,
            self.probe.reset_verification_timeout_ms,
            self.probe.reset_usage_refresh_timeout_ms,
            self.probe.route_latency_timeout_ms,
            self.probe.monitor_timeout_ms,
            self.probe.monitor_ping_timeout_ms,
            self.retry.upstream_signal_initial_delay_ms,
            self.retry.upstream_signal_max_delay_ms,
            self.retry.moderation_retry_delay_ms,
            self.retry.codex_sticky_rate_limit_window_ms,
            self.retry.codex_sticky_rate_limit_delay_ms,
            self.retry.codex_sticky_rate_limit_max_delay_ms,
            self.cache.moderation_decision_ttl_ms,
            self.cache.moderation_session_ttl_ms,
            self.http_transport.raw_http1_pool.idle_timeout_seconds,
            self.http_transport
                .raw_websocket_http1_pool
                .idle_timeout_seconds,
            self.http_transport.http2_client_pool.idle_timeout_seconds,
            self.moderation.call_timeout_ms,
            self.moderation.failure_cooldown_ms,
            self.codex_responses_websocket.connect_timeout_ms,
            self.codex_responses_websocket.write_timeout_ms,
            self.codex_responses_websocket.read_timeout_ms,
            self.codex_responses_websocket.acquire_wait_timeout_ms,
            self.codex_responses_websocket.connection_max_age_ms,
            self.codex_responses_websocket.health_check_idle_ms,
            self.codex_responses_websocket.health_check_timeout_ms,
            self.codex_responses_websocket.binding_ttl_ms,
            self.codex_responses_websocket.prewarm_cooldown_ms,
            self.codex_responses_websocket.prewarm_failure_window_ms,
            self.codex_responses_websocket.background_sweep_interval_ms,
            self.realtime.detached_retention_ms,
            self.realtime.idle_ping_interval_ms,
            self.realtime.idle_ping_timeout_ms,
            self.realtime.responses_preflight_ping_idle_ms,
            self.rpc.moderation_result_timeout_ms,
            self.rpc.telemetry_shutdown_timeout_ms,
            self.rpc.protocol_schema_timeout_ms,
            self.rpc.compatibility_artifact_timeout_ms,
            self.attestation.certificate_connect_timeout_ms,
            self.attestation.certificate_request_timeout_ms,
        ];
        let required_counts = [
            self.probe.response_excerpt_chars,
            self.retry.upstream_signal_pending_reports,
            self.retry.moderation_call_max_attempts,
            self.cache.moderation_decision_max_entries,
            self.cache.moderation_session_max_entries,
            self.http_transport.raw_http1_pool.max_entries,
            self.http_transport.raw_http1_pool.max_idle_per_key,
            self.http_transport.raw_websocket_http1_pool.max_entries,
            self.http_transport
                .raw_websocket_http1_pool
                .max_idle_per_key,
            self.http_transport.http2_client_pool.max_entries,
            self.http_transport.http2_client_pool.max_idle_per_key,
            self.codex_responses_websocket.max_active_per_pool,
            self.codex_responses_websocket.prewarm_failure_suppress,
            self.buffers.completion_request_start_max_bytes,
            self.buffers.partial_sse_line_max_bytes,
            self.buffers.upstream_signal_frame_max_bytes,
            self.buffers.transport_reason_max_chars,
        ];
        let n = &self.network_route;
        if n.trial_lease_ms > 86_400_000
            || n.report_retry_delay_ms > 60_000
            || n.lease_renew_interval_ms == 0
            || n.lease_renew_interval_ms > n.trial_lease_ms / 3
            || n.codex_ws_retry_budget == 0
            || n.codex_ws_retry_budget > 20
            || n.codex_ws_retry_delay_ms == 0
            || n.codex_ws_retry_delay_ms > 60_000
            || n.trial_lease_ms < self.upstream.request_timeout_ms
            || n.rpc_timeout_ms == 0
            || n.rpc_timeout_ms > 60_000
            || n.report_retry_delay_ms == 0
            || n.report_max_attempts == 0
            || n.report_max_attempts > 10
        {
            return Err(policy_error(
                AttestedWorkerRuntimeStatus::WorkerRuntimePolicyJsonInvalid,
                ErrorCause::message("invalid bounded network route runtime policy"),
            ));
        }
        if required_durations.contains(&0)
            || self.retry.codex_sticky_rate_limit_delay_ms
                > self.retry.codex_sticky_rate_limit_max_delay_ms
            || self.retry.codex_sticky_rate_limit_max_delay_ms
                > self.retry.codex_sticky_rate_limit_window_ms
            || self.retry.codex_sticky_rate_limit_max_delay_ms
                >= self.upstream.completion_account_retry_control_timeout_ms
            || required_counts.contains(&0)
            || self.retry.probe_transport_delays_ms.contains(&0)
            || self.codex_responses_websocket.max_idle_per_pool
                > self.codex_responses_websocket.max_active_per_pool
            || self.codex_responses_websocket.min_idle_per_pool
                > self.codex_responses_websocket.max_idle_per_pool
        {
            return Err(policy_error(
                AttestedWorkerRuntimeStatus::WorkerRuntimePolicyJsonInvalid,
                ErrorCause::message(
                    "runtime policy contains an unusable duration, count, or pool relationship",
                ),
            ));
        }
        Ok(())
    }
}

pub(crate) fn install_initial(policy: ActiveWorkerRuntimePolicy) -> AttestedWorkerResult<()> {
    active_store()
        .set(RwLock::new(Arc::new(policy)))
        .map_err(|_| {
            policy_error(
                AttestedWorkerRuntimeStatus::WorkerRuntimePolicyRevisionStale,
                ErrorCause::message("initial runtime policy is already installed"),
            )
        })
}

pub(crate) fn activate(policy: ActiveWorkerRuntimePolicy) -> AttestedWorkerResult<()> {
    let store = active_store().get().ok_or_else(|| {
        policy_error(
            AttestedWorkerRuntimeStatus::WorkerRuntimePolicyNotLoaded,
            ErrorCause::message("initial runtime policy is not installed"),
        )
    })?;
    let mut current = store.write().map_err(|_| {
        policy_error(
            AttestedWorkerRuntimeStatus::WorkerRuntimePolicyNotLoaded,
            ErrorCause::message("runtime policy store is poisoned"),
        )
    })?;
    *current = Arc::new(policy);
    Ok(())
}

pub(crate) fn current() -> AttestedWorkerResult<Arc<ActiveWorkerRuntimePolicy>> {
    current_if_installed()?.ok_or_else(|| {
        policy_error(
            AttestedWorkerRuntimeStatus::WorkerRuntimePolicyNotLoaded,
            ErrorCause::message("runtime policy is not initialized"),
        )
    })
}

pub(crate) fn current_if_installed() -> AttestedWorkerResult<Option<Arc<ActiveWorkerRuntimePolicy>>>
{
    let Some(store) = active_store().get() else {
        return Ok(None);
    };
    store
        .read()
        .map(|policy| Some(Arc::clone(&policy)))
        .map_err(|_| {
            policy_error(
                AttestedWorkerRuntimeStatus::WorkerRuntimePolicyNotLoaded,
                ErrorCause::message("runtime policy store is poisoned"),
            )
        })
}

fn active_store() -> &'static OnceLock<RwLock<Arc<ActiveWorkerRuntimePolicy>>> {
    static ACTIVE: OnceLock<RwLock<Arc<ActiveWorkerRuntimePolicy>>> = OnceLock::new();
    &ACTIVE
}

fn policy_error(status: AttestedWorkerRuntimeStatus, message: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(status, "apply Worker runtime policy", message)
}
