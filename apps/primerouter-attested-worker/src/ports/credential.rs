use crate::domain::credential::{
    PartnerCredentialFence, PartnerCredentialRefreshUpdate, PartnerCredentialRegistration,
    PartnerCredentialRemovalOutcome, StoredPartnerCredential,
};
use crate::domain::error::AttestedWorkerResult;
use primerouter_trust::PartnerCredentialRefreshResultPayload;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub(crate) type CredentialRepositoryResult<T> = AttestedWorkerResult<T>;

pub(crate) struct ModerationCredentialPermit {
    credential: StoredPartnerCredential,
    _permit: Box<dyn Send + Sync>,
}

impl ModerationCredentialPermit {
    pub(crate) fn new(
        credential: StoredPartnerCredential,
        permit: impl Send + Sync + 'static,
    ) -> Self {
        Self {
            credential,
            _permit: Box::new(permit),
        }
    }

    pub(crate) fn credential(&self) -> &StoredPartnerCredential {
        &self.credential
    }
}

pub(crate) type ModerationCredentialPermitFuture<'a> =
    Pin<Box<dyn Future<Output = Option<ModerationCredentialPermit>> + Send + 'a>>;

pub(crate) struct ModerationCredentialRuntime {
    pub(crate) fence: PartnerCredentialFence,
    pub(crate) max_concurrency: Option<usize>,
    pub(crate) schedulable_profile_keys: Vec<String>,
}

pub(crate) trait PartnerCredentialRepository: Send + Sync + 'static {
    fn upsert(&self, registration: PartnerCredentialRegistration)
    -> CredentialRepositoryResult<()>;

    fn remove_exact(
        &self,
        fence: &PartnerCredentialFence,
        expected_token_revision: Option<u64>,
    ) -> CredentialRepositoryResult<PartnerCredentialRemovalOutcome>;

    fn get(&self, fence: &PartnerCredentialFence) -> Option<StoredPartnerCredential>;

    fn get_for_maintenance(
        &self,
        fence: &PartnerCredentialFence,
    ) -> Option<StoredPartnerCredential>;

    fn list_moderation(
        &self,
        llm_provider_code: &str,
        channel_code: &str,
        profile_key: &str,
    ) -> Vec<StoredPartnerCredential>;

    fn acquire_moderation<'a>(
        &'a self,
        preferred_binding_ids: &'a [String],
        excluded_binding_ids: &'a [String],
        llm_provider_code: &'a str,
        channel_code: &'a str,
        profile_key: &'a str,
    ) -> ModerationCredentialPermitFuture<'a>;

    fn set_moderation_cutover(&self, in_progress: bool);
    fn replace_moderation_runtime(
        &self,
        accounts: &[ModerationCredentialRuntime],
    ) -> CredentialRepositoryResult<()>;

    fn disable_moderation_scheduling(&self);

    fn activate(
        &self,
        fence: &PartnerCredentialFence,
        token_revision: u64,
    ) -> CredentialRepositoryResult<bool>;

    fn update_verified_account_tier(
        &self,
        fence: &PartnerCredentialFence,
        account_tier: &str,
    ) -> CredentialRepositoryResult<bool>;

    fn update_account_profile_identity(
        &self,
        fence: &PartnerCredentialFence,
        organization_id: Option<&str>,
        organization_role: Option<&str>,
        rate_limit_tier: Option<&str>,
    ) -> CredentialRepositoryResult<bool>;

    fn update_antigravity_project_id(
        &self,
        fence: &PartnerCredentialFence,
        project_id: &str,
    ) -> CredentialRepositoryResult<bool>;

    fn update_antigravity_web_search_models(
        &self,
        fence: &PartnerCredentialFence,
        model_ids: &[String],
        api_providers: &std::collections::BTreeMap<String, String>,
    ) -> CredentialRepositoryResult<bool>;

    fn verified_tier_map_version(&self) -> u64;

    fn begin_oauth_refresh(
        &self,
        operation_id: &str,
        fence: &PartnerCredentialFence,
        expected_token_revision: u64,
        expected_sync_key_id: &str,
    ) -> CredentialRepositoryResult<Option<PartnerCredentialRefreshResultPayload>>;

    fn cancel_oauth_refresh(&self, operation_id: &str, fence: &PartnerCredentialFence);

    fn apply_oauth_refresh(
        &self,
        update: PartnerCredentialRefreshUpdate,
    ) -> CredentialRepositoryResult<PartnerCredentialRefreshResultPayload>;

    fn len(&self) -> usize;

    fn has_registration_bindings(&self, credential_registration_id: &str) -> bool;

    fn list_for_reconciliation(&self) -> Vec<StoredPartnerCredential>;
}

pub(crate) type SharedPartnerCredentialRepository = Arc<dyn PartnerCredentialRepository>;
