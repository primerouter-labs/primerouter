//! Strict typed ABI v1 binding, credential ledger, session anchor, and plan-mode context structs.
//! Replaces all legacy string-keyed context maps on the wire.
use crate::{
    protocol::{
        AntigravitySearchApiProvider, CanonicalReasoningEffort, ClientSurface, PlatformKey,
        ServiceTier,
    },
    transport::WireHeader,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindingMode {
    #[default]
    Continue,
    Rebuild,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BindingContext {
    pub mode: BindingMode,
    /// Stable nonsecret incarnation rotating on every binding transition (including A -> B -> A).
    pub binding_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<ServiceTier>,
    /// Stored upstream continuation header token, cleared on Rebuild.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_token: Option<String>,
}

/// Binding-verified cryptographic continuation credentials recovered by Worker (never forged by caller).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CredentialLedger {
    /// Upstream-issued tool/reasoning signature keyed by emitted `call_id` for the active `binding_id`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tool_signatures: BTreeMap<String, String>,
    /// SHA-256 hex digests of reasoning signatures verified as issued by the active `binding_id`.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub verified_reasoning_hashes: BTreeSet<String>,
}

impl CredentialLedger {
    pub fn is_empty(&self) -> bool {
        self.tool_signatures.is_empty() && self.verified_reasoning_hashes.is_empty()
    }

    pub fn merge(&mut self, other: Self) {
        self.tool_signatures.extend(other.tool_signatures);
        self.verified_reasoning_hashes
            .extend(other.verified_reasoning_hashes);
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OsEnvironment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_installation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_edition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<String>,
}

/// First actual native base observation, reported by Worker/WASM and frozen by the active binding.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InitialContentFacts {
    pub turn_id: String,
    pub observed_at_unix_millis: u64,
}

/// Existing review selection and lineage binding, independent of wire format.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReviewerContextFacts {
    pub bound: bool,
    pub warmup: bool,
    pub client_parent_thread_id: String,
}

/// Actual request-event identity and observation, retained across its retry.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestEvent {
    pub id: String,
    pub observed_at_unix_millis: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SupplierIdentityFacts {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_number: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_started_at_unix_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_response_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<ReviewerContextFacts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_content_facts: Option<InitialContentFacts>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ObservationClock {
    pub observed_at_unix_millis: u64,
    pub timezone: String,
    /// Optional explicit local YYYY-MM-DD override for deterministic native fixture replay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_date_override: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectionAnchor {
    pub identity: SupplierIdentityFacts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<CanonicalReasoningEffort>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<WireHeader>,
    /// Opaque vendor-specific JSON context passed verbatim into private WASM without host interpretation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opaque_vendor_context: Option<Value>,
}

/// Complete typed session context crossing the ABI v1 wire boundary.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionAnchor {
    pub client_surface: ClientSurface,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<PlatformKey>,
    #[serde(default)]
    pub os_env: OsEnvironment,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_cwd: Option<String>,
    pub identity: SupplierIdentityFacts,
    pub clock: ObservationClock,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_event: Option<RequestEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<ConnectionAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_api_provider: Option<AntigravitySearchApiProvider>,
    /// Opaque vendor-specific JSON context passed verbatim into private WASM without host interpretation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opaque_vendor_context: Option<Value>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanMode {
    #[default]
    Default,
    PlanActive,
    PlanExiting,
    Auto,
    Manual,
}

/// Typed plan-mode state computed in Stage 2.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanContext {
    pub mode: PlanMode,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller_plan_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplier_plan_file: Option<String>,
    #[serde(default)]
    pub has_exit_plan_mode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_plan_mode_alias: Option<String>,
}
