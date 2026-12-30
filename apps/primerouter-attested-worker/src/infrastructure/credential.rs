use crate::application::observation::{Activity, ResourceGuard};
use crate::domain::credential::{
    PartnerCredentialFence, PartnerCredentialRefreshUpdate, PartnerCredentialRegistration,
    PartnerCredentialRemovalOutcome, PartnerCredentialRole, StoredPartnerCredential,
    VerifiedTierMap,
};
use crate::domain::error::AttestedWorkerError;
use crate::ports::credential::{
    CredentialRepositoryResult, ModerationCredentialPermit, ModerationCredentialPermitFuture,
    ModerationCredentialRuntime, PartnerCredentialRepository,
};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use tokio::sync::Notify;

#[derive(Default)]
struct PartnerCredentialStoreState {
    attested_worker_generation: Option<u64>,
    records_by_binding_id: HashMap<String, StoredPartnerCredential>,
    prepared_moderation: HashMap<String, (Option<usize>, Vec<String>)>,
    pending_moderation_activations: HashSet<String>,
    moderation_cutover: bool,
    verified_tier_map: VerifiedTierMap,
    max_revision_by_registration_id: HashMap<String, u64>,
    removed_binding_fences: HashMap<String, PartnerCredentialFence>,
    refresh_operations_by_id: HashMap<String, OAuthRefreshOperationState>,
    moderation_capacity_by_binding_id: HashMap<String, Arc<ModerationCapacity>>,
    moderation_runtime_snapshot_active: bool,
}

struct ModerationCapacity {
    limit: AtomicUsize,
    in_flight: AtomicUsize,
    schedulable_profile_keys: RwLock<HashSet<String>>,
}

impl ModerationCapacity {
    fn new(limit: Option<usize>, schedulable_profile_keys: &[String]) -> Self {
        Self {
            limit: AtomicUsize::new(limit.unwrap_or(0)),
            in_flight: AtomicUsize::new(0),
            schedulable_profile_keys: RwLock::new(
                schedulable_profile_keys.iter().cloned().collect(),
            ),
        }
    }

    fn update(&self, limit: Option<usize>, schedulable_profile_keys: &[String]) {
        self.limit.store(limit.unwrap_or(0), Ordering::Release);
        *self
            .schedulable_profile_keys
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            schedulable_profile_keys.iter().cloned().collect();
    }

    fn disable(&self) {
        self.schedulable_profile_keys
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    fn is_schedulable(&self, profile_key: &str) -> bool {
        self.schedulable_profile_keys
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(profile_key)
    }

    fn try_acquire(&self, profile_key: &str) -> bool {
        if !self.is_schedulable(profile_key) {
            return false;
        }
        let mut current = self.in_flight.load(Ordering::Acquire);
        loop {
            let limit = self.limit.load(Ordering::Acquire);
            if limit != 0 && current >= limit {
                return false;
            }
            let Some(next) = current.checked_add(1) else {
                return false;
            };
            match self.in_flight.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(observed) => current = observed,
            }
        }
    }
}

struct ModerationPermitGuard {
    _resource: ResourceGuard,
    capacity: Arc<ModerationCapacity>,
    changed: Arc<Notify>,
}

impl Drop for ModerationPermitGuard {
    fn drop(&mut self) {
        self.capacity.in_flight.fetch_sub(1, Ordering::AcqRel);
        self.changed.notify_one();
    }
}

#[derive(Clone)]
enum OAuthRefreshOperationState {
    InFlight {
        fence: PartnerCredentialFence,
        expected_token_revision: u64,
        expected_sync_key_id: String,
    },
    Completed(primerouter_trust::PartnerCredentialRefreshResultPayload),
}

#[derive(Clone, Default)]
pub struct PartnerCredentialStore {
    state: Arc<RwLock<PartnerCredentialStoreState>>,
    moderation_capacity_changed: Arc<Notify>,
}

impl PartnerCredentialStore {
    pub(crate) fn local_credential_count(&self) -> u64 {
        self.state
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .records_by_binding_id
            .len() as u64
    }
}

impl PartnerCredentialRepository for PartnerCredentialStore {
    fn upsert(
        &self,
        registration: PartnerCredentialRegistration,
    ) -> CredentialRepositoryResult<()> {
        let bootstrap_refresh = registration.bootstrap_refresh;
        let retain_existing_bindings = registration.retain_existing_bindings;
        let moderation_max_concurrency = registration.moderation_max_concurrency;
        let moderation_schedulable_profile_keys =
            registration.moderation_schedulable_profile_keys.clone();
        if matches!(
            registration.role,
            PartnerCredentialRole::Moderation | PartnerCredentialRole::StandbyModeration
        ) {
            validate_moderation_runtime_metadata(
                moderation_max_concurrency,
                &moderation_schedulable_profile_keys,
            )?;
        } else if moderation_max_concurrency.is_some()
            || !moderation_schedulable_profile_keys.is_empty()
        {
            return Err(invalid_moderation_runtime_metadata(
                "non-moderation credentials must not carry moderation runtime metadata",
            ));
        }
        registration
            .fence
            .validate()
            .map_err(|field| AttestedWorkerError::InvalidCredentialFence { field })?;
        let mut incoming = StoredPartnerCredential::from_registration(registration);
        let moderation_preparation = incoming.is_moderation_material().then(|| {
            (
                moderation_max_concurrency,
                moderation_schedulable_profile_keys.clone(),
            )
        });
        let mut state = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if let Some(current_generation) = state.attested_worker_generation {
            if current_generation != incoming.attested_worker_generation() {
                return Err(AttestedWorkerError::AttestedWorkerGenerationMismatch {
                    expected_generation: current_generation,
                    actual_generation: incoming.attested_worker_generation(),
                });
            }
        } else {
            state.attested_worker_generation = Some(incoming.attested_worker_generation());
        }

        if state
            .removed_binding_fences
            .contains_key(incoming.binding_id())
        {
            return Err(AttestedWorkerError::CredentialBindingConflict {
                binding_id: incoming.binding_id().to_string(),
            });
        }

        if let Some(current_revision) = state
            .max_revision_by_registration_id
            .get(incoming.credential_registration_id())
            .copied()
            && incoming.runtime_config_revision() < current_revision
        {
            return Err(AttestedWorkerError::StaleCredentialProvision {
                credential_registration_id: incoming.credential_registration_id().to_string(),
                incoming_revision: incoming.runtime_config_revision(),
                current_revision,
            });
        }

        if let Some(current) = state.records_by_binding_id.get_mut(incoming.binding_id()) {
            let same_credential = current.matches_fence(&incoming.fence)
                && current.same_credential_material(&incoming);
            let bootstrap_replacement = bootstrap_refresh
                && current.matches_fence(&incoming.fence)
                && current.token_revision() == incoming.token_revision()
                && current.runtime_config_revision() == incoming.runtime_config_revision();
            if same_credential {
                current.refresh_moderation_fingerprint_from(&incoming);
                current.update_account_profile_identity(
                    incoming.organization_id.as_deref(),
                    incoming.organization_role.as_deref(),
                    incoming.rate_limit_tier.as_deref(),
                );
                current.update_antigravity_project_id(incoming.antigravity_project_id.as_deref());
                current.update_antigravity_web_search_models(
                    &incoming.antigravity_web_search_model_ids,
                    &incoming.antigravity_web_search_api_providers,
                );
                if incoming.is_moderation_material() && !retain_existing_bindings {
                    install_moderation_capacity(
                        &mut state,
                        incoming.binding_id(),
                        moderation_max_concurrency,
                        &moderation_schedulable_profile_keys,
                    );
                    self.moderation_capacity_changed.notify_waiters();
                }
                return Ok(());
            }
            if bootstrap_replacement {
                inherit_antigravity_web_search_metadata(&mut incoming, current);
                let binding_id = incoming.binding_id().to_string();
                let moderation = incoming.is_moderation_material();
                state
                    .records_by_binding_id
                    .insert(binding_id.clone(), incoming);
                if moderation && !retain_existing_bindings {
                    install_moderation_capacity(
                        &mut state,
                        &binding_id,
                        moderation_max_concurrency,
                        &moderation_schedulable_profile_keys,
                    );
                } else {
                    state.moderation_capacity_by_binding_id.remove(&binding_id);
                }
                self.moderation_capacity_changed.notify_waiters();
                return Ok(());
            }
            return Err(AttestedWorkerError::CredentialBindingConflict {
                binding_id: incoming.binding_id().to_string(),
            });
        }

        if let Some(current) = state
            .records_by_binding_id
            .values()
            .filter(|current| {
                current.credential_registration_id() == incoming.credential_registration_id()
            })
            .max_by_key(|current| current.runtime_config_revision())
        {
            if incoming.runtime_config_revision() < current.runtime_config_revision() {
                return Err(AttestedWorkerError::StaleCredentialProvision {
                    credential_registration_id: incoming.credential_registration_id().to_string(),
                    incoming_revision: incoming.runtime_config_revision(),
                    current_revision: current.runtime_config_revision(),
                });
            }
            if incoming.runtime_config_revision() == current.runtime_config_revision()
                && !incoming.same_runtime_config(current)
            {
                return Err(AttestedWorkerError::RuntimeConfigRevisionConflict {
                    credential_registration_id: incoming.credential_registration_id().to_string(),
                    runtime_config_revision: incoming.runtime_config_revision(),
                });
            }
            if incoming.runtime_config_revision() == current.runtime_config_revision()
                && incoming.token_revision() < current.token_revision()
            {
                return Err(AttestedWorkerError::StaleCredentialTokenProvision {
                    credential_registration_id: incoming.credential_registration_id().to_string(),
                    incoming_token_revision: incoming.token_revision(),
                    current_token_revision: current.token_revision(),
                });
            }
            if incoming.runtime_config_revision() == current.runtime_config_revision()
                && incoming.token_revision() == current.token_revision()
                && incoming.binding_id() < current.binding_id()
            {
                return Err(AttestedWorkerError::CredentialBindingConflict {
                    binding_id: incoming.binding_id().to_string(),
                });
            }
        }

        let mut prior_bindings: Vec<&StoredPartnerCredential> = state
            .records_by_binding_id
            .values()
            .filter(|current| {
                current.credential_registration_id() == incoming.credential_registration_id()
            })
            .collect();
        prior_bindings.sort_by(|left, right| {
            right
                .runtime_config_revision()
                .cmp(&left.runtime_config_revision())
                .then_with(|| right.token_revision().cmp(&left.token_revision()))
                .then_with(|| right.binding_id().cmp(left.binding_id()))
        });
        for prior in prior_bindings {
            inherit_antigravity_web_search_metadata(&mut incoming, prior);
        }

        if !retain_existing_bindings {
            let removed_binding_ids = state
                .records_by_binding_id
                .iter()
                .filter(|(_, current)| {
                    current.credential_registration_id() == incoming.credential_registration_id()
                })
                .map(|(binding_id, _)| binding_id.clone())
                .collect::<Vec<_>>();
            state.records_by_binding_id.retain(|_, current| {
                current.credential_registration_id() != incoming.credential_registration_id()
            });
            for binding_id in removed_binding_ids {
                state.moderation_capacity_by_binding_id.remove(&binding_id);
            }

            state.max_revision_by_registration_id.insert(
                incoming.credential_registration_id().to_string(),
                incoming.runtime_config_revision(),
            );
        }
        state
            .records_by_binding_id
            .insert(incoming.binding_id().to_string(), incoming.clone());
        if let Some(metadata) = moderation_preparation {
            state
                .prepared_moderation
                .insert(incoming.binding_id().to_string(), metadata);
        }
        if incoming.is_moderation_material() {
            install_moderation_capacity(
                &mut state,
                incoming.binding_id(),
                moderation_max_concurrency,
                if retain_existing_bindings {
                    &[]
                } else {
                    &moderation_schedulable_profile_keys
                },
            );
        }
        let credentials = state
            .records_by_binding_id
            .values()
            .cloned()
            .collect::<Vec<_>>();
        state.verified_tier_map.rebuild(credentials.iter());
        self.moderation_capacity_changed.notify_waiters();
        Ok(())
    }

    fn remove_exact(
        &self,
        fence: &PartnerCredentialFence,
        expected_token_revision: Option<u64>,
    ) -> CredentialRepositoryResult<PartnerCredentialRemovalOutcome> {
        fence
            .validate()
            .map_err(|field| AttestedWorkerError::InvalidCredentialFence { field })?;
        let mut state = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(current) = state.records_by_binding_id.get(&fence.binding_id) else {
            // Removal may overtake an in-flight provision. Fence the binding
            // under the same lock even though no local record was removed.
            state
                .removed_binding_fences
                .insert(fence.binding_id.clone(), fence.clone());
            return Ok(PartnerCredentialRemovalOutcome::Absent);
        };
        if !current.matches_fence(fence) {
            return Ok(PartnerCredentialRemovalOutcome::FenceMismatch);
        }
        if expected_token_revision.is_some_and(|revision| revision != current.token_revision()) {
            return Ok(PartnerCredentialRemovalOutcome::TokenRevisionMismatch);
        }
        state.records_by_binding_id.remove(&fence.binding_id);
        state
            .moderation_capacity_by_binding_id
            .remove(&fence.binding_id);
        state
            .refresh_operations_by_id
            .retain(|_, operation| match operation {
                OAuthRefreshOperationState::InFlight {
                    fence: operation_fence,
                    ..
                } => operation_fence.binding_id != fence.binding_id,
                OAuthRefreshOperationState::Completed(result) => {
                    result.binding_id != fence.binding_id
                }
            });
        state
            .removed_binding_fences
            .insert(fence.binding_id.clone(), fence.clone());
        let credentials = state
            .records_by_binding_id
            .values()
            .cloned()
            .collect::<Vec<_>>();
        state.verified_tier_map.rebuild(credentials.iter());
        self.moderation_capacity_changed.notify_waiters();
        Ok(PartnerCredentialRemovalOutcome::Removed)
    }

    fn get(&self, fence: &PartnerCredentialFence) -> Option<StoredPartnerCredential> {
        let mut observation = Activity::new("credential.read");
        let value = (|| {
            if fence.validate().is_err() {
                return None;
            }
            let state = self
                .state
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !state.verified_tier_map.contains_binding(&fence.binding_id) {
                return None;
            }
            state
                .records_by_binding_id
                .get(&fence.binding_id)
                .filter(|credential| credential.matches_fence(fence) && credential.is_routable())
                .cloned()
        })();
        observation.finish(if value.is_some() {
            crate::application::observation::ActivityOutcome::Hit
        } else {
            crate::application::observation::ActivityOutcome::Miss
        });
        value
    }

    fn get_for_maintenance(
        &self,
        fence: &PartnerCredentialFence,
    ) -> Option<StoredPartnerCredential> {
        let mut observation = Activity::new("credential.read_maintenance");
        let value = (|| {
            if fence.validate().is_err() {
                return None;
            }
            let state = self
                .state
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let credential = state
                .records_by_binding_id
                .get(&fence.binding_id)
                .filter(|credential| credential.matches_fence(fence) && credential.is_refreshable())
                .cloned();
            credential
        })();
        observation.finish(if value.is_some() {
            crate::application::observation::ActivityOutcome::Hit
        } else {
            crate::application::observation::ActivityOutcome::Miss
        });
        value
    }

    fn list_moderation(
        &self,
        llm_provider_code: &str,
        channel_code: &str,
        profile_key: &str,
    ) -> Vec<StoredPartnerCredential> {
        let state = self
            .state
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !state.moderation_runtime_snapshot_active {
            return Vec::new();
        }
        let mut credentials = state
            .records_by_binding_id
            .values()
            .filter(|credential| {
                credential.is_moderation()
                    && credential
                        .llm_provider_code
                        .eq_ignore_ascii_case(llm_provider_code.trim())
                    && credential
                        .channel_code
                        .eq_ignore_ascii_case(channel_code.trim())
                    && state
                        .moderation_capacity_by_binding_id
                        .get(credential.binding_id())
                        .is_some_and(|capacity| capacity.is_schedulable(profile_key))
            })
            .cloned()
            .collect::<Vec<_>>();
        credentials.sort_by(|left, right| {
            left.credential_registration_id()
                .cmp(right.credential_registration_id())
        });
        credentials
    }

    fn acquire_moderation<'a>(
        &'a self,
        preferred_binding_ids: &'a [String],
        excluded_binding_ids: &'a [String],
        llm_provider_code: &'a str,
        channel_code: &'a str,
        profile_key: &'a str,
    ) -> ModerationCredentialPermitFuture<'a> {
        Box::pin(async move {
            let mut observation = Activity::new("moderation.queue");
            let _waiter = ResourceGuard::new("moderation_waiters");
            loop {
                let notified = self.moderation_capacity_changed.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                let candidate = {
                    let state = self
                        .state
                        .read()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if !state.moderation_runtime_snapshot_active {
                        observation.finish(
                            crate::application::observation::ActivityOutcome::Unavailable,
                        );
                        return None;
                    }
                    let mut binding_ids = preferred_binding_ids.to_vec();
                    let mut known_binding_ids = binding_ids.iter().cloned().collect::<HashSet<_>>();
                    let excluded_binding_ids =
                        excluded_binding_ids.iter().cloned().collect::<HashSet<_>>();
                    let mut newly_matching_binding_ids = state
                        .records_by_binding_id
                        .values()
                        .filter(|credential| {
                            credential.is_moderation()
                                && credential
                                    .llm_provider_code
                                    .eq_ignore_ascii_case(llm_provider_code.trim())
                                && credential
                                    .channel_code
                                    .eq_ignore_ascii_case(channel_code.trim())
                                && !known_binding_ids.contains(credential.binding_id())
                                && !excluded_binding_ids.contains(credential.binding_id())
                        })
                        .map(|credential| credential.binding_id().to_string())
                        .collect::<Vec<_>>();
                    newly_matching_binding_ids.sort();
                    for binding_id in newly_matching_binding_ids {
                        if known_binding_ids.insert(binding_id.clone()) {
                            binding_ids.push(binding_id);
                        }
                    }
                    let mut loaded = false;
                    let mut acquired = None;
                    for binding_id in &binding_ids {
                        let Some(credential) = state.records_by_binding_id.get(binding_id) else {
                            continue;
                        };
                        if !credential.is_moderation() {
                            continue;
                        }
                        match state.moderation_capacity_by_binding_id.get(binding_id) {
                            Some(capacity) if capacity.is_schedulable(profile_key) => {
                                loaded = true;
                                if capacity.try_acquire(profile_key) {
                                    acquired = Some(ModerationCredentialPermit::new(
                                        credential.clone(),
                                        ModerationPermitGuard {
                                            _resource: ResourceGuard::new("moderation_permits"),
                                            capacity: capacity.clone(),
                                            changed: self.moderation_capacity_changed.clone(),
                                        },
                                    ));
                                    break;
                                }
                            }
                            Some(_) => {}
                            None => {}
                        }
                    }
                    (loaded, acquired)
                };
                if let Some(permit) = candidate.1 {
                    observation.finish(crate::application::observation::ActivityOutcome::Acquired);
                    return Some(permit);
                }
                if !candidate.0 {
                    observation.finish(
                        crate::application::observation::ActivityOutcome::Unavailable,
                    );
                    return None;
                }
                notified.as_mut().await;
            }
        })
    }

    fn set_moderation_cutover(&self, in_progress: bool) {
        self.state
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .moderation_cutover = in_progress;
    }

    fn replace_moderation_runtime(
        &self,
        accounts: &[ModerationCredentialRuntime],
    ) -> CredentialRepositoryResult<()> {
        let mut binding_ids = HashSet::new();
        for account in accounts {
            account
                .fence
                .validate()
                .map_err(|field| AttestedWorkerError::InvalidCredentialFence { field })?;
            validate_moderation_runtime_metadata(
                account.max_concurrency,
                &account.schedulable_profile_keys,
            )?;
            if !binding_ids.insert(account.fence.binding_id.as_str()) {
                return Err(invalid_moderation_runtime_metadata(
                    "moderation runtime snapshot contains a duplicate binding ID",
                ));
            }
        }

        let mut state = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !state.moderation_cutover {
            state.pending_moderation_activations.clear();
        }
        for (id, capacity) in &state.moderation_capacity_by_binding_id {
            if !state.pending_moderation_activations.contains(id) {
                capacity.disable();
            }
        }
        for account in accounts {
            let Some(credential) = state.records_by_binding_id.get(&account.fence.binding_id)
            else {
                continue;
            };
            if !credential.matches_fence(&account.fence) || !credential.is_moderation() {
                continue;
            }
            let Some(capacity) = state
                .moderation_capacity_by_binding_id
                .get(&account.fence.binding_id)
            else {
                continue;
            };
            capacity.update(account.max_concurrency, &account.schedulable_profile_keys);
        }
        state.moderation_runtime_snapshot_active = true;
        drop(state);
        self.moderation_capacity_changed.notify_waiters();
        Ok(())
    }

    fn disable_moderation_scheduling(&self) {
        let mut state = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.moderation_runtime_snapshot_active = false;
        for capacity in state.moderation_capacity_by_binding_id.values() {
            capacity.disable();
        }
        drop(state);
        self.moderation_capacity_changed.notify_waiters();
    }

    fn activate(
        &self,
        fence: &PartnerCredentialFence,
        token_revision: u64,
    ) -> CredentialRepositoryResult<bool> {
        fence
            .validate()
            .map_err(|field| AttestedWorkerError::InvalidCredentialFence { field })?;
        let mut state = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(credential) = state.records_by_binding_id.get_mut(&fence.binding_id) else {
            return Ok(false);
        };
        if !credential.matches_fence(fence) {
            return Ok(false);
        }
        let moderation = credential.is_moderation_material();
        let activated = credential.activate(token_revision);
        if activated && moderation {
            if let Some((limit, profiles)) =
                state.prepared_moderation.get(&fence.binding_id).cloned()
            {
                install_moderation_capacity(&mut state, &fence.binding_id, limit, &profiles);
                state
                    .pending_moderation_activations
                    .insert(fence.binding_id.clone());
            }
        }
        Ok(activated)
    }

    fn update_verified_account_tier(
        &self,
        fence: &PartnerCredentialFence,
        account_tier: &str,
    ) -> CredentialRepositoryResult<bool> {
        fence
            .validate()
            .map_err(|field| AttestedWorkerError::InvalidCredentialFence { field })?;
        let mut state = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(current) = state.records_by_binding_id.get_mut(&fence.binding_id) else {
            return Ok(false);
        };
        if !current.matches_fence(fence) {
            return Ok(false);
        }
        let changed = current.update_verified_account_tier(account_tier);
        if changed {
            let credentials = state
                .records_by_binding_id
                .values()
                .cloned()
                .collect::<Vec<_>>();
            state.verified_tier_map.rebuild(credentials.iter());
        }
        Ok(changed)
    }

    fn update_account_profile_identity(
        &self,
        fence: &PartnerCredentialFence,
        organization_id: Option<&str>,
        organization_role: Option<&str>,
        rate_limit_tier: Option<&str>,
    ) -> CredentialRepositoryResult<bool> {
        fence
            .validate()
            .map_err(|field| AttestedWorkerError::InvalidCredentialFence { field })?;
        let mut state = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(current) = state.records_by_binding_id.get_mut(&fence.binding_id) else {
            return Ok(false);
        };
        if !current.matches_fence(fence) {
            return Ok(false);
        }
        Ok(current.update_account_profile_identity(
            organization_id,
            organization_role,
            rate_limit_tier,
        ))
    }

    fn update_antigravity_project_id(
        &self,
        fence: &PartnerCredentialFence,
        project_id: &str,
    ) -> CredentialRepositoryResult<bool> {
        fence
            .validate()
            .map_err(|field| AttestedWorkerError::InvalidCredentialFence { field })?;
        let mut state = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(current) = state.records_by_binding_id.get_mut(&fence.binding_id) else {
            return Ok(false);
        };
        if !current.matches_fence(fence) {
            return Ok(false);
        }
        Ok(current.update_antigravity_project_id(Some(project_id)))
    }

    fn update_antigravity_web_search_models(
        &self,
        fence: &PartnerCredentialFence,
        model_ids: &[String],
        api_providers: &std::collections::BTreeMap<String, String>,
    ) -> CredentialRepositoryResult<bool> {
        fence
            .validate()
            .map_err(|field| AttestedWorkerError::InvalidCredentialFence { field })?;
        let mut state = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (registration_id, updated) = {
            let Some(current) = state.records_by_binding_id.get_mut(&fence.binding_id) else {
                return Ok(false);
            };
            if !current.matches_fence(fence) {
                return Ok(false);
            }
            let updated = current.update_antigravity_web_search_models(model_ids, api_providers);
            (current.credential_registration_id().to_string(), updated)
        };
        let mut sibling_updated = false;
        for (binding_id, sibling) in state.records_by_binding_id.iter_mut() {
            if binding_id != &fence.binding_id
                && sibling.credential_registration_id() == registration_id
                && (sibling.antigravity_web_search_model_ids.is_empty()
                    || sibling.antigravity_web_search_api_providers.is_empty())
            {
                let fill_ids = if sibling.antigravity_web_search_model_ids.is_empty() {
                    model_ids
                } else {
                    &[]
                };
                let empty_providers = std::collections::BTreeMap::new();
                let fill_providers = if sibling.antigravity_web_search_api_providers.is_empty() {
                    api_providers
                } else {
                    &empty_providers
                };
                sibling_updated |=
                    sibling.update_antigravity_web_search_models(fill_ids, fill_providers);
            }
        }
        Ok(updated || sibling_updated)
    }

    fn verified_tier_map_version(&self) -> u64 {
        self.state
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .verified_tier_map
            .version()
    }

    fn begin_oauth_refresh(
        &self,
        operation_id: &str,
        fence: &PartnerCredentialFence,
        expected_token_revision: u64,
        expected_sync_key_id: &str,
    ) -> CredentialRepositoryResult<Option<primerouter_trust::PartnerCredentialRefreshResultPayload>>
    {
        fence
            .validate()
            .map_err(|field| AttestedWorkerError::InvalidCredentialFence { field })?;
        let mut state = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(operation) = state.refresh_operations_by_id.get(operation_id) {
            return match operation {
                OAuthRefreshOperationState::Completed(result)
                    if result.binding_id == fence.binding_id
                        && result.previous_token_revision == expected_token_revision
                        && result.sync_key_id == expected_sync_key_id => Ok(Some(result.clone())),
                OAuthRefreshOperationState::InFlight {
                    fence: current_fence,
                    expected_token_revision: current_revision,
                    expected_sync_key_id: current_sync_key_id,
                } if current_fence == fence
                    && *current_revision == expected_token_revision
                    && current_sync_key_id == expected_sync_key_id => Err(AttestedWorkerError::runtime_message(
                        crate::domain::error::AttestedWorkerRuntimeStatus::OAuthRefreshOperationConflict,
                        "begin OAuth credential refresh",
                        "refresh operation is already in progress",
                    )),
                _ => Err(AttestedWorkerError::runtime_message(
                    crate::domain::error::AttestedWorkerRuntimeStatus::OAuthRefreshOperationConflict,
                    "begin OAuth credential refresh",
                    "refresh operation id was already used with different fences",
                )),
            };
        }
        let current = state
            .records_by_binding_id
            .get(&fence.binding_id)
            .filter(|credential| credential.matches_fence(fence) && credential.is_refreshable())
            .ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    crate::domain::error::AttestedWorkerRuntimeStatus::OAuthRefreshCredentialUnavailable,
                    "begin OAuth credential refresh",
                    "the exact credential binding is not loaded",
                )
            })?;
        if current.token_revision() != expected_token_revision {
            return Err(AttestedWorkerError::runtime_message(
                crate::domain::error::AttestedWorkerRuntimeStatus::OAuthRefreshTokenRevisionMismatch,
                "begin OAuth credential refresh",
                "token revision does not match the loaded credential",
            ));
        }
        if current.sync_key_id() != expected_sync_key_id {
            return Err(AttestedWorkerError::runtime_message(
                crate::domain::error::AttestedWorkerRuntimeStatus::OAuthRefreshSyncKeyMismatch,
                "begin OAuth credential refresh",
                "Partner Client sync key id does not match",
            ));
        }
        state.refresh_operations_by_id.insert(
            operation_id.to_string(),
            OAuthRefreshOperationState::InFlight {
                fence: fence.clone(),
                expected_token_revision,
                expected_sync_key_id: expected_sync_key_id.to_string(),
            },
        );
        Ok(None)
    }

    fn cancel_oauth_refresh(&self, operation_id: &str, fence: &PartnerCredentialFence) {
        let mut state = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if matches!(
            state.refresh_operations_by_id.get(operation_id),
            Some(OAuthRefreshOperationState::InFlight { fence: current, .. }) if current == fence
        ) {
            state.refresh_operations_by_id.remove(operation_id);
        }
    }

    fn apply_oauth_refresh(
        &self,
        update: PartnerCredentialRefreshUpdate,
    ) -> CredentialRepositoryResult<primerouter_trust::PartnerCredentialRefreshResultPayload> {
        update
            .fence
            .validate()
            .map_err(|field| AttestedWorkerError::InvalidCredentialFence { field })?;
        if update.operation_id.trim().is_empty() || update.expected_sync_key_id.trim().is_empty() {
            return Err(AttestedWorkerError::runtime_message(
                crate::domain::error::AttestedWorkerRuntimeStatus::OAuthRefreshFieldsMissing,
                "apply OAuth credential refresh",
                "operation id and sync key id are required",
            ));
        }
        let mut state = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match state.refresh_operations_by_id.get(&update.operation_id) {
            Some(OAuthRefreshOperationState::Completed(result))
                if result.binding_id == update.fence.binding_id
                    && result.previous_token_revision == update.expected_token_revision
                    && result.sync_key_id == update.expected_sync_key_id =>
            {
                return Ok(result.clone());
            }
            Some(OAuthRefreshOperationState::InFlight {
                fence,
                expected_token_revision,
                expected_sync_key_id,
            }) if fence == &update.fence
                && *expected_token_revision == update.expected_token_revision
                && expected_sync_key_id == &update.expected_sync_key_id => {}
            _ => {
                return Err(AttestedWorkerError::runtime_message(
                    crate::domain::error::AttestedWorkerRuntimeStatus::OAuthRefreshOperationConflict,
                    "apply OAuth credential refresh",
                    "refresh operation was not reserved with matching fences",
                ));
            }
        }
        let current = state
            .records_by_binding_id
            .get_mut(&update.fence.binding_id)
            .filter(|credential| credential.matches_fence(&update.fence))
            .ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    crate::domain::error::AttestedWorkerRuntimeStatus::OAuthRefreshCredentialUnavailable,
                    "apply OAuth credential refresh",
                    "the exact credential binding is not loaded",
                )
            })?;
        if current.token_revision() != update.expected_token_revision {
            return Err(AttestedWorkerError::runtime_message(
                crate::domain::error::AttestedWorkerRuntimeStatus::OAuthRefreshTokenRevisionMismatch,
                "apply OAuth credential refresh",
                format!(
                    "expected token revision {}, current token revision {}",
                    update.expected_token_revision,
                    current.token_revision()
                ),
            ));
        }
        if current.sync_key_id() != update.expected_sync_key_id {
            return Err(AttestedWorkerError::runtime_message(
                crate::domain::error::AttestedWorkerRuntimeStatus::OAuthRefreshSyncKeyMismatch,
                "apply OAuth credential refresh",
                "Partner Client sync key id does not match",
            ));
        }
        let operation_id = update.operation_id.clone();
        let binding_id = update.fence.binding_id.clone();
        let result = current.apply_refresh(update);
        state.refresh_operations_by_id.retain(|_, operation| {
            !matches!(
                operation,
                OAuthRefreshOperationState::Completed(previous)
                    if previous.binding_id == binding_id
            )
        });
        state.refresh_operations_by_id.insert(
            operation_id,
            OAuthRefreshOperationState::Completed(result.clone()),
        );
        Ok(result)
    }

    fn len(&self) -> usize {
        self.state
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .records_by_binding_id
            .len()
    }

    fn has_registration_bindings(&self, credential_registration_id: &str) -> bool {
        self.state
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .records_by_binding_id
            .values()
            .any(|credential| {
                credential.credential_registration_id() == credential_registration_id
            })
    }

    fn list_for_reconciliation(&self) -> Vec<StoredPartnerCredential> {
        self.state
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .records_by_binding_id
            .values()
            .cloned()
            .collect()
    }
}

fn install_moderation_capacity(
    state: &mut PartnerCredentialStoreState,
    binding_id: &str,
    max_concurrency: Option<usize>,
    schedulable_profile_keys: &[String],
) {
    if let Some(current) = state.moderation_capacity_by_binding_id.get(binding_id) {
        current.update(max_concurrency, schedulable_profile_keys);
        return;
    }
    state.moderation_capacity_by_binding_id.insert(
        binding_id.to_string(),
        Arc::new(ModerationCapacity::new(
            max_concurrency,
            schedulable_profile_keys,
        )),
    );
}

fn validate_moderation_runtime_metadata(
    max_concurrency: Option<usize>,
    schedulable_profile_keys: &[String],
) -> CredentialRepositoryResult<()> {
    if max_concurrency == Some(0) {
        return Err(invalid_moderation_runtime_metadata(
            "moderation max concurrency must be positive when present",
        ));
    }
    let mut profile_keys = HashSet::new();
    for profile_key in schedulable_profile_keys {
        if profile_key.is_empty() || profile_key.trim() != profile_key {
            return Err(invalid_moderation_runtime_metadata(
                "moderation schedulable profile keys must be non-empty normalized text",
            ));
        }
        if !profile_keys.insert(profile_key) {
            return Err(invalid_moderation_runtime_metadata(
                "moderation schedulable profile keys must be unique",
            ));
        }
    }
    Ok(())
}

fn invalid_moderation_runtime_metadata(message: &str) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        crate::domain::error::AttestedWorkerRuntimeStatus::ModerationRuntimeMetadataInvalid,
        "update moderation account runtime metadata",
        message,
    )
}

fn inherit_antigravity_web_search_metadata(
    target: &mut StoredPartnerCredential,
    source: &StoredPartnerCredential,
) {
    if target.organization_id.is_none() {
        target.organization_id = source.organization_id.clone();
    }
    if target.organization_role.is_none() {
        target.organization_role = source.organization_role.clone();
    }
    if target.rate_limit_tier.is_none() {
        target.rate_limit_tier = source.rate_limit_tier.clone();
    }
    if target.antigravity_project_id.is_none() {
        target.update_antigravity_project_id(source.antigravity_project_id.as_deref());
    }
    if target.antigravity_web_search_model_ids.is_empty()
        && !source.antigravity_web_search_model_ids.is_empty()
    {
        target.antigravity_web_search_model_ids = source.antigravity_web_search_model_ids.clone();
    }
    if target.antigravity_web_search_api_providers.is_empty()
        && !source.antigravity_web_search_api_providers.is_empty()
    {
        target.antigravity_web_search_api_providers =
            source.antigravity_web_search_api_providers.clone();
    }
}
