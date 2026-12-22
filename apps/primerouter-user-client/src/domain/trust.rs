use primerouter_trust::{AttestationDocument, CpaTrustPolicy, CpaTrustState, TeeProfile};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

use crate::domain::provider_api::InboundOperation;

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct ClientTeeRegistry {
    pub(crate) available: bool,
    pub(crate) registry_json: Option<String>,
    pub(crate) release_sequence: Option<u64>,
    pub(crate) bundle_sha256: Option<String>,
    pub(crate) signing_key_id: Option<String>,
    pub(crate) published_at: Option<String>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct PrepareRelayRealtimeRoute {
    pub(crate) codex_thread: Option<primerouter_compat_contract::agent::CodexThreadContext>,
    pub(crate) user_client_json: String,
    pub(crate) request_id: String,
    pub(crate) provider_code: String,
    pub(crate) provider_pinned: bool,
    pub(crate) candidate_provider_codes: Vec<String>,
    pub(crate) model: String,
    pub(crate) cached_tee_registry_sha256: String,
    pub(crate) nonce_b64: String,
    pub(crate) cache_session_key: Option<String>,
    pub(crate) reasoning_effort: Option<String>,
    pub(crate) reasoning_intent: Option<primerouter_core::relay::RequestReasoningIntent>,
    pub(crate) inbound_operation: InboundOperation,
    pub(crate) client_request_source: String,
    pub(crate) client_request_source_version: String,
    pub(crate) client_operating_system: primerouter_compat_contract::agent::ClientOperatingSystem,
    pub(crate) service_tier: Option<String>,
    pub(crate) fallback_from_model: Option<String>,
}

impl PrepareRelayRealtimeRoute {
    pub(crate) fn new(
        request_id: impl Into<String>,
        provider_code: impl Into<String>,
        model: impl Into<String>,
        nonce_b64: impl Into<String>,
        inbound_operation: InboundOperation,
    ) -> Self {
        Self {
            codex_thread: None,
            request_id: request_id.into(),
            provider_code: provider_code.into(),
            provider_pinned: false,
            candidate_provider_codes: Vec::new(),
            model: model.into(),
            cached_tee_registry_sha256: String::new(),
            nonce_b64: nonce_b64.into(),
            cache_session_key: None,
            reasoning_effort: None,
            reasoning_intent: None,
            inbound_operation,
            client_request_source: Default::default(),
            client_request_source_version: String::new(),
            user_client_json: String::new(),
            client_operating_system: Default::default(),
            service_tier: None,
            fallback_from_model: None,
        }
    }

    pub(crate) fn with_fallback_from_model(
        mut self,
        fallback_from_model: impl Into<String>,
    ) -> Self {
        self.fallback_from_model = Some(fallback_from_model.into());
        self
    }

    pub(crate) fn with_cache_session_key(mut self, cache_session_key: impl Into<String>) -> Self {
        self.cache_session_key = Some(cache_session_key.into());
        self
    }

    pub(crate) fn with_reasoning_effort(mut self, reasoning_effort: impl Into<String>) -> Self {
        self.reasoning_effort = Some(reasoning_effort.into());
        self
    }

    pub(crate) fn with_service_tier(mut self, service_tier: impl Into<String>) -> Self {
        self.service_tier = Some(service_tier.into());
        self
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct PreparedRelayRealtimeRoute {
    pub(crate) request_id: String,
    pub(crate) provider_code: String,
    pub(crate) model: String,
    pub(crate) route_token: String,
    pub(crate) attested_worker_tee_profile: TeeProfile,
    pub(crate) attested_worker_version: String,
    pub(crate) worker_git_commit: String,
    pub(crate) cpa_version: String,
    pub(crate) cpa_git_commit: String,
    pub(crate) cpa_binary_sha256: String,
    pub(crate) tee_registry_sha256: String,
    pub(crate) tee_registry_json: Option<String>,
    pub(crate) attestation_document: AttestationDocument,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum TeeTrustMode {
    #[default]
    TrustRegistryAll,
    ManualAllowlist,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeeTrustPolicy {
    #[serde(default)]
    pub(crate) mode: TeeTrustMode,
    #[serde(default)]
    pub(crate) trusted_profile_ids: Vec<String>,
    #[serde(default)]
    pub(crate) blocked_profile_ids: Vec<String>,
}

impl Default for TeeTrustPolicy {
    fn default() -> Self {
        Self {
            mode: TeeTrustMode::TrustRegistryAll,
            trusted_profile_ids: Vec::new(),
            blocked_profile_ids: Vec::new(),
        }
    }
}

impl TeeTrustPolicy {
    pub(crate) fn normalized(self) -> Self {
        Self {
            mode: self.mode,
            trusted_profile_ids: unique_profile_ids(self.trusted_profile_ids),
            blocked_profile_ids: unique_profile_ids(self.blocked_profile_ids),
        }
    }

    pub(crate) fn allows_profile(&self, profile_id: &str) -> bool {
        let profile_id = profile_id.trim();
        if profile_id.is_empty() {
            return false;
        }
        match self.mode {
            TeeTrustMode::TrustRegistryAll => !self
                .blocked_profile_ids
                .iter()
                .any(|id| id.as_str() == profile_id),
            TeeTrustMode::ManualAllowlist => self
                .trusted_profile_ids
                .iter()
                .any(|id| id.as_str() == profile_id),
        }
    }

    pub(crate) fn profile_state(&self, profile_id: &str) -> TeeTrustProfileState {
        let profile_id = profile_id.trim();
        if self
            .blocked_profile_ids
            .iter()
            .any(|id| id.as_str() == profile_id)
        {
            return TeeTrustProfileState::Blocked;
        }
        if self.allows_profile(profile_id) {
            return TeeTrustProfileState::Trusted;
        }
        TeeTrustProfileState::Untrusted
    }
}

#[derive(Debug, Clone, Copy, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum TeeTrustProfileState {
    Trusted,
    Blocked,
    Untrusted,
}

fn unique_profile_ids(values: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for value in values {
        let value = value.trim();
        if value.is_empty() || !seen.insert(value.to_string()) {
            continue;
        }
        result.push(value.to_string());
    }
    result
}

/// The original attestation carries hardware evidence and its certificate chain.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HistoricalTeeProof {
    pub challenge_request_id: String,
    pub attested_worker_version: String,
    pub attestation_document_json: String,
    pub registry_json: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientTrustPolicyBundle {
    #[serde(flatten)]
    pub(crate) tee: TeeTrustPolicy,
    #[serde(default)]
    pub(crate) cpa_policy: CpaTrustPolicy,
    #[serde(default)]
    pub(crate) upstream_domain_policy: crate::domain::allowed_domains::UpstreamDomainPolicy,
}

impl ClientTrustPolicyBundle {
    pub(crate) fn normalized(self) -> Self {
        Self {
            tee: self.tee.normalized(),
            cpa_policy: self.cpa_policy.normalized(),
            upstream_domain_policy: self.upstream_domain_policy.normalized(),
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct ClientTrustReleaseHistoryQuery {
    pub(crate) kind: String,
    pub(crate) status: Option<String>,
    pub(crate) page_no: u32,
    pub(crate) page_size: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientTrustReleaseHistoryPage {
    pub(crate) items: Vec<ClientTrustReleaseHistoryItem>,
    pub(crate) total: u64,
    pub(crate) page_no: u32,
    pub(crate) page_size: u32,
    pub(crate) total_pages: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientTrustReleaseHistoryItem {
    pub(crate) kind: String,
    pub(crate) release_id: String,
    pub(crate) version: String,
    pub(crate) release_sequence: Option<u64>,
    pub(crate) git_commit: Option<String>,
    pub(crate) digest: String,
    pub(crate) registry_sha256: Option<String>,
    pub(crate) status: String,
    pub(crate) timestamp_unix_millis: u64,
    pub(crate) issued_at_unix_millis: Option<u64>,
    pub(crate) published_at_unix_millis: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientTeeReleaseHistoryItem {
    pub(crate) release_id: String,
    pub(crate) release_version: String,
    pub(crate) release_sequence: u64,
    pub(crate) git_commit: Option<String>,
    pub(crate) bundle_sha256: String,
    pub(crate) registry_sha256: String,
    pub(crate) status: String,
    pub(crate) issued_at_unix_millis: u64,
    pub(crate) published_at_unix_millis: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientCpaReleaseHistoryItem {
    pub(crate) release_id: String,
    pub(crate) version: String,
    pub(crate) git_commit: String,
    pub(crate) binary_sha256: String,
    pub(crate) status: String,
    pub(crate) activated_at_unix_millis: Option<u64>,
    pub(crate) created_at_unix_millis: u64,
    #[serde(default)]
    pub(crate) state: Option<CpaTrustState>,
}

#[derive(Debug, Clone, Default, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientCpaRuntimeStatus {
    pub(crate) available: bool,
    pub(crate) active_version: Option<String>,
    pub(crate) active_git_commit: Option<String>,
    pub(crate) active_binary_sha256: Option<String>,
    pub(crate) activated_at_unix_millis: Option<u64>,
    pub(crate) observed_version: Option<String>,
    pub(crate) observed_git_commit: Option<String>,
    pub(crate) observed_binary_sha256: Option<String>,
    pub(crate) previous_observed_binary_sha256: Option<String>,
    pub(crate) hot_swap_detected: bool,
    pub(crate) last_observed_at_unix: Option<u64>,
    pub(crate) state: Option<CpaTrustState>,
}
