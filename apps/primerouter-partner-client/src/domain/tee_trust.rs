use std::collections::BTreeSet;

use primerouter_trust::{CpaTrustPolicy, CpaTrustState, TeeProfilePolicy};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::domain::error::{PartnerClientError, PartnerClientResult};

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
        if profile_id.is_empty() || contains(&self.blocked_profile_ids, profile_id) {
            return false;
        }
        match self.mode {
            TeeTrustMode::TrustRegistryAll => true,
            TeeTrustMode::ManualAllowlist => contains(&self.trusted_profile_ids, profile_id),
        }
    }

    pub(crate) fn profile_state(&self, profile_id: &str) -> TeeTrustProfileState {
        if contains(&self.blocked_profile_ids, profile_id) {
            TeeTrustProfileState::Blocked
        } else if self.allows_profile(profile_id) {
            TeeTrustProfileState::Trusted
        } else {
            TeeTrustProfileState::Untrusted
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum TeeTrustProfileState {
    Trusted,
    Blocked,
    Untrusted,
}

#[derive(Debug, Clone)]
pub(crate) struct TeeRegistryDocument {
    pub(crate) available: bool,
    pub(crate) registry_json: Option<String>,
    pub(crate) published_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerTrustPolicyBundle {
    #[serde(flatten)]
    pub(crate) tee: TeeTrustPolicy,
    #[serde(default)]
    pub(crate) cpa_policy: CpaTrustPolicy,
}

impl PartnerTrustPolicyBundle {
    pub(crate) fn normalized(self) -> Self {
        Self {
            tee: self.tee.normalized(),
            cpa_policy: self.cpa_policy.normalized(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerTrustPolicyUpdateRequest {
    #[serde(default)]
    pub(crate) mode: Option<TeeTrustMode>,
    #[serde(default)]
    pub(crate) trusted_profile_ids: Option<Vec<String>>,
    #[serde(default)]
    pub(crate) blocked_profile_ids: Option<Vec<String>>,
    #[serde(default)]
    pub(crate) policy: Option<TeeTrustPolicy>,
    #[serde(default)]
    pub(crate) cpa_policy: Option<CpaTrustPolicy>,
}

#[derive(Debug, Clone, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerTrustReleaseHistoryQuery {
    #[serde(default)]
    pub(crate) kind: Option<String>,
    #[serde(default)]
    pub(crate) status: Option<String>,
    #[serde(default)]
    pub(crate) page_no: Option<u32>,
    #[serde(default)]
    pub(crate) page_size: Option<u32>,
}

impl PartnerTrustReleaseHistoryQuery {
    pub(crate) fn normalized_kind(&self) -> String {
        let trimmed = self.kind.as_deref().map(str::trim).unwrap_or_default();
        if trimmed.is_empty() {
            "all".to_string()
        } else {
            trimmed.to_ascii_lowercase()
        }
    }

    pub(crate) fn normalized_status(&self) -> Option<String> {
        self.status
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| value.to_ascii_uppercase())
    }

    pub(crate) fn normalized_page_no(&self) -> u32 {
        match self.page_no {
            Some(value) if value >= 1 => value,
            _ => 1,
        }
    }

    pub(crate) fn normalized_page_size(&self) -> u32 {
        match self.page_size {
            Some(value) if value >= 1 => value,
            _ => 20,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerTrustReleaseHistoryPageItem {
    pub(crate) kind: String,
    pub(crate) release_id: String,
    pub(crate) version: String,
    #[serde(default)]
    pub(crate) release_sequence: Option<u64>,
    #[serde(default)]
    pub(crate) git_commit: Option<String>,
    pub(crate) digest: String,
    #[serde(default)]
    pub(crate) registry_sha256: Option<String>,
    pub(crate) status: String,
    pub(crate) timestamp_unix_millis: u64,
    #[serde(default)]
    pub(crate) issued_at_unix_millis: Option<u64>,
    #[serde(default)]
    pub(crate) published_at_unix_millis: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerTrustReleaseHistoryPage {
    #[serde(default)]
    pub(crate) items: Vec<PartnerTrustReleaseHistoryPageItem>,
    pub(crate) total: u64,
    pub(crate) page_no: u32,
    pub(crate) page_size: u32,
    pub(crate) total_pages: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerTeeReleaseHistoryItem {
    pub(crate) release_id: String,
    pub(crate) release_version: String,
    pub(crate) release_sequence: u64,
    #[serde(default)]
    pub(crate) git_commit: Option<String>,
    pub(crate) bundle_sha256: String,
    pub(crate) registry_sha256: String,
    pub(crate) status: String,
    pub(crate) issued_at_unix_millis: u64,
    #[serde(default)]
    pub(crate) published_at_unix_millis: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerCpaReleaseHistoryItem {
    pub(crate) release_id: String,
    pub(crate) version: String,
    pub(crate) git_commit: String,
    pub(crate) binary_sha256: String,
    pub(crate) status: String,
    #[serde(default)]
    pub(crate) activated_at_unix_millis: Option<u64>,
    pub(crate) created_at_unix_millis: u64,
    #[serde(default)]
    pub(crate) state: Option<CpaTrustState>,
}

#[derive(Debug, Clone, Default, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerCpaRuntimeStatus {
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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeeTrustStatus {
    pub(crate) policy: TeeTrustPolicy,
    pub(crate) cpa_policy: CpaTrustPolicy,
    pub(crate) registry: TeeTrustRegistryStatus,
    pub(crate) profiles: Vec<TeeTrustProfile>,
    pub(crate) cpa_runtime: PartnerCpaRuntimeStatus,
    pub(crate) tee_releases: Vec<PartnerTeeReleaseHistoryItem>,
    pub(crate) cpa_releases: Vec<PartnerCpaReleaseHistoryItem>,
    pub(crate) attestation_max_age_seconds: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeeTrustRegistryStatus {
    pub(crate) available: bool,
    pub(crate) verified: bool,
    pub(crate) version: Option<String>,
    pub(crate) published_at: Option<String>,
    pub(crate) profile_count: usize,
    pub(crate) error_code: Option<TeeTrustRegistryErrorCode>,
}

#[derive(Debug, Clone, Copy, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum TeeTrustRegistryErrorCode {
    RelayUnavailable,
    RegistryUnavailable,
    RegistryResponseInvalid,
    RegistrySignatureInvalid,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeeTrustProfile {
    pub(crate) id: String,
    pub(crate) tee_profile: String,
    pub(crate) tee_profile_label: String,
    pub(crate) evidence_format: String,
    pub(crate) evidence_format_label: String,
    pub(crate) attested_worker_version: String,
    pub(crate) git_commit: Option<String>,
    pub(crate) claim_count: usize,
    pub(crate) claims: Vec<TeeTrustClaim>,
    pub(crate) state: TeeTrustProfileState,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeeTrustClaim {
    pub(crate) name: String,
    pub(crate) value: String,
}

pub(crate) fn tee_profile_id(profile: &TeeProfilePolicy) -> PartnerClientResult<String> {
    let claims_hash = tee_profile_claims_hash(profile)?;
    Ok(format!(
        "{}:{}:{}:{}",
        profile.tee_profile.as_wire_name(),
        profile.evidence_format.as_wire_name(),
        profile.attested_worker_version.trim(),
        claims_hash
    ))
}

pub(crate) fn tee_trust_profile(
    profile: &TeeProfilePolicy,
    policy: &TeeTrustPolicy,
    verifier: &dyn primerouter_trust::AttestationVerifier,
) -> PartnerClientResult<TeeTrustProfile> {
    let claims_hash = tee_profile_claims_hash(profile)?;
    let id = format!(
        "{}:{}:{}:{}",
        profile.tee_profile.as_wire_name(),
        profile.evidence_format.as_wire_name(),
        profile.attested_worker_version.trim(),
        claims_hash
    );
    Ok(TeeTrustProfile {
        state: policy.profile_state(&id),
        id,
        tee_profile: profile.tee_profile.as_wire_name().to_string(),
        tee_profile_label: verifier.profile_label().to_owned(),
        evidence_format: profile.evidence_format.as_wire_name().to_string(),
        evidence_format_label: verifier.evidence_label().to_owned(),
        attested_worker_version: profile.attested_worker_version.clone(),
        git_commit: profile.git_commit.clone(),
        claim_count: profile.claims.len(),
        claims: profile
            .claims
            .iter()
            .map(|claim| TeeTrustClaim {
                name: claim.name.clone(),
                value: claim.value.clone(),
            })
            .collect(),
    })
}

fn tee_profile_claims_hash(profile: &TeeProfilePolicy) -> PartnerClientResult<String> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct ClaimIdentity {
        name: String,
        value: String,
    }

    let mut claims = profile
        .claims
        .iter()
        .map(|claim| ClaimIdentity {
            name: claim.name.trim().to_string(),
            value: claim.value.trim().to_string(),
        })
        .collect::<Vec<_>>();
    claims.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then(left.value.cmp(&right.value))
    });
    let encoded = serde_json::to_vec(&claims).map_err(|error| {
        PartnerClientError::new(
            crate::domain::error::PartnerClientApiStatus::TeeProfileEncodingFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    Ok(Sha256::digest(encoded)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn contains(values: &[String], profile_id: &str) -> bool {
    values.iter().any(|value| value == profile_id)
}

fn unique_profile_ids(values: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    values
        .into_iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty() && seen.insert(value.clone()))
        .collect()
}
