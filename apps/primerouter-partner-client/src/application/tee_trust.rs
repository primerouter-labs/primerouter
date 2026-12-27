use std::sync::Arc;

use primerouter_trust::{CpaTrustPolicy, verify_tee_registry_signature_with_keys};

use crate::domain::error::PartnerClientResult;
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::tee_trust::{
    PartnerCpaReleaseHistoryItem, PartnerCpaRuntimeStatus, PartnerTrustPolicyUpdateRequest,
    PartnerTrustReleaseHistoryPage, PartnerTrustReleaseHistoryQuery, TeeTrustPolicy,
    TeeTrustRegistryErrorCode, TeeTrustRegistryStatus, TeeTrustStatus, TrustReleaseHistoryKind,
    TrustReleaseStatus, tee_trust_profile,
};
use crate::infrastructure::trust::session::observed_partner_cpa_state;
use crate::ports::tee_trust::{
    PartnerTeeRegistryReader, PartnerTeeSessionCache, PartnerTeeTrustPolicyRepository,
};

pub(crate) struct PartnerTeeTrustUseCases {
    pub(crate) policies: Arc<dyn PartnerTeeTrustPolicyRepository + Send + Sync>,
    pub(crate) registry: Arc<dyn PartnerTeeRegistryReader + Send + Sync>,
    pub(crate) sessions: Arc<dyn PartnerTeeSessionCache + Send + Sync>,
}

impl PartnerTeeTrustUseCases {
    pub(crate) fn status(
        &self,
        config: &PartnerClientContext,
    ) -> PartnerClientResult<TeeTrustStatus> {
        let bundle = self.policies.load(&config.user_id)?.normalized();
        let policy = bundle.tee;
        let cpa_policy = bundle.cpa_policy;
        let (registry, profiles) = match self.registry.load_registry(config) {
            Err(_) => (
                unverified_registry(false, TeeTrustRegistryErrorCode::RelayUnavailable),
                Vec::new(),
            ),
            Ok(document) if !document.available => (
                unverified_registry(false, TeeTrustRegistryErrorCode::RegistryUnavailable),
                Vec::new(),
            ),
            Ok(document) => match document.registry_json {
                None => (
                    unverified_registry(true, TeeTrustRegistryErrorCode::RegistryResponseInvalid),
                    Vec::new(),
                ),
                Some(json) => match verify_tee_registry_signature_with_keys(
                    &json,
                    &config.tee_registry_public_key_b64,
                ) {
                    Err(_) => (
                        unverified_registry(
                            true,
                            TeeTrustRegistryErrorCode::RegistrySignatureInvalid,
                        ),
                        Vec::new(),
                    ),
                    Ok(registry) => {
                        let verifier = config.attestation_verifier.as_ref();
                        let profiles = registry
                            .profiles
                            .iter()
                            .filter(|profile| {
                                profile.tee_profile == verifier.tee_profile()
                                    && profile.evidence_format == verifier.evidence_format()
                            })
                            .map(|profile| tee_trust_profile(profile, &policy, verifier))
                            .collect::<PartnerClientResult<Vec<_>>>()?;
                        (
                            TeeTrustRegistryStatus {
                                available: true,
                                verified: true,
                                version: Some(registry.version),
                                published_at: document.published_at,
                                profile_count: profiles.len(),
                                error_code: None,
                            },
                            profiles,
                        )
                    }
                },
            },
        };
        let active_cpa_query = PartnerTrustReleaseHistoryQuery {
            kind: Some(TrustReleaseHistoryKind::Cpa.as_wire_name().to_string()),
            status: Some(TrustReleaseStatus::Active.as_wire_name().to_string()),
            page_no: Some(1),
            page_size: Some(10),
        };
        let cpa_releases = match self
            .registry
            .load_release_history_page(config, &active_cpa_query)
        {
            Ok(page) => page
                .items
                .into_iter()
                .filter(|item| {
                    item.kind == TrustReleaseHistoryKind::Cpa
                        && item.status == TrustReleaseStatus::Active
                })
                .map(|item| PartnerCpaReleaseHistoryItem {
                    release_id: item.release_id,
                    version: item.version,
                    git_commit: item.git_commit.unwrap_or_default(),
                    state: Some(cpa_policy.cpa_state(&item.digest)),
                    binary_sha256: item.digest,
                    status: item.status,
                    activated_at_unix_millis: item.published_at_unix_millis,
                    created_at_unix_millis: item
                        .issued_at_unix_millis
                        .unwrap_or(item.timestamp_unix_millis),
                })
                .collect::<Vec<_>>(),
            Err(_) => Vec::new(),
        };
        let cpa_runtime = build_partner_cpa_runtime(&config.user_id, &cpa_policy, &cpa_releases);
        Ok(TeeTrustStatus {
            policy,
            cpa_policy,
            registry,
            profiles,
            cpa_runtime,
            tee_releases: Vec::new(),
            cpa_releases,
            attestation_max_age_seconds: config.attestation_max_age_seconds,
        })
    }

    pub(crate) fn release_history_page(
        &self,
        config: &PartnerClientContext,
        query: &PartnerTrustReleaseHistoryQuery,
    ) -> PartnerClientResult<PartnerTrustReleaseHistoryPage> {
        self.registry.load_release_history_page(config, query)
    }

    pub(crate) fn save_policy(
        &self,
        config: &PartnerClientContext,
        update: PartnerTrustPolicyUpdateRequest,
        now_unix: u64,
    ) -> PartnerClientResult<TeeTrustStatus> {
        let mut bundle = self.policies.load(&config.user_id)?.normalized();
        if let Some(policy) = update.policy {
            bundle.tee = policy.normalized();
        } else if update.mode.is_some()
            || update.trusted_profile_ids.is_some()
            || update.blocked_profile_ids.is_some()
        {
            bundle.tee = TeeTrustPolicy {
                mode: update.mode.unwrap_or(bundle.tee.mode),
                trusted_profile_ids: update
                    .trusted_profile_ids
                    .unwrap_or(bundle.tee.trusted_profile_ids),
                blocked_profile_ids: update
                    .blocked_profile_ids
                    .unwrap_or(bundle.tee.blocked_profile_ids),
            }
            .normalized();
        }
        if let Some(cpa_policy) = update.cpa_policy {
            bundle.cpa_policy = cpa_policy.normalized();
        }
        self.policies.save(&config.user_id, &bundle, now_unix)?;
        self.sessions.evict(config)?;
        crate::infrastructure::coordination::request_policy_recovery(&config.user_id);
        self.status(config)
    }
}

fn build_partner_cpa_runtime(
    user_id: &str,
    cpa_policy: &CpaTrustPolicy,
    cpa_releases: &[crate::domain::tee_trust::PartnerCpaReleaseHistoryItem],
) -> PartnerCpaRuntimeStatus {
    let active = cpa_releases
        .iter()
        .find(|item| item.status == TrustReleaseStatus::Active);
    let observed = observed_partner_cpa_state(user_id);
    let active_binary_sha256 = active.map(|item| item.binary_sha256.clone());
    let observed_binary_sha256 = observed.as_ref().map(|item| item.binary_sha256.clone());
    let registry_mismatch = match (&active_binary_sha256, &observed_binary_sha256) {
        (Some(active_sha), Some(obs_sha)) => !active_sha.eq_ignore_ascii_case(obs_sha),
        _ => false,
    };
    let state = observed_binary_sha256
        .as_deref()
        .or(active_binary_sha256.as_deref())
        .map(|sha| cpa_policy.cpa_state(sha));
    PartnerCpaRuntimeStatus {
        available: active.is_some() || observed.is_some(),
        active_version: active.map(|item| item.version.clone()),
        active_git_commit: active.map(|item| item.git_commit.clone()),
        active_binary_sha256,
        activated_at_unix_millis: active.and_then(|item| item.activated_at_unix_millis),
        observed_version: observed.as_ref().map(|item| item.version.clone()),
        observed_git_commit: observed.as_ref().map(|item| item.git_commit.clone()),
        observed_binary_sha256,
        previous_observed_binary_sha256: observed
            .as_ref()
            .and_then(|item| item.previous_binary_sha256.clone()),
        hot_swap_detected: observed
            .as_ref()
            .is_some_and(|item| item.hot_swap_detected)
            || registry_mismatch,
        last_observed_at_unix: observed.as_ref().map(|item| item.last_observed_at_unix),
        state,
    }
}

fn unverified_registry(
    available: bool,
    error_code: TeeTrustRegistryErrorCode,
) -> TeeTrustRegistryStatus {
    TeeTrustRegistryStatus {
        available,
        verified: false,
        version: None,
        published_at: None,
        profile_count: 0,
        error_code: Some(error_code),
    }
}
