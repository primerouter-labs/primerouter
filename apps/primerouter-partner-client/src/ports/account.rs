use crate::domain::account_command::AccountCommandView;
use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::error::PartnerClientError;
use crate::domain::oauth_account::{
    CredentialImportRecovery, OAuthAccountView, StoredOAuthAccount,
};
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::partner_llm_account::{
    LlmProviderChannelTreeResponse, PartnerAccountInventory, PartnerLlmAccountConfigurationUpdate,
    PartnerLlmAccountConnectionTestOptions, PartnerLlmAccountConnectionTestRequest,
    PartnerLlmAccountConnectionTestResult, PartnerLlmAccountErrorEventPage,
    PartnerLlmAccountErrorEventQuery, PartnerLlmAccountResponse, PartnerPrivateSpaceResponse,
};
use primerouter_core::account::AccountPurpose;

pub type PortResult<T> = Result<T, PartnerClientError>;

pub trait LocalOAuthAccountRepository {
    fn accounts(&self) -> PortResult<Vec<StoredOAuthAccount>>;
    fn changed_view(
        &self,
        change: &crate::domain::partner_llm_account::PartnerAccountChange,
    ) -> PortResult<Option<OAuthAccountView>>;
    fn views(&self) -> PortResult<Vec<OAuthAccountView>>;
    fn account(&self, account_key: &str) -> PortResult<Option<StoredOAuthAccount>>;
    fn upsert_from_request(
        &mut self,
        llm_provider_code: &str,
        request: ProvisionCredentialRequest,
        target_worker_name: Option<&str>,
        recovery: CredentialImportRecovery,
        now_unix: u64,
    ) -> PortResult<String>;
    fn delete_if_current(
        &mut self,
        account_key: &str,
        credential_registration_id: Option<&str>,
        secret_fingerprint: &str,
        runtime_config_revision: u64,
    ) -> PortResult<bool>;
}

pub trait LocalOAuthAccountRepositoryFactory {
    fn apply_deletion_facts(
        &self,
        config: &PartnerClientContext,
        facts: &[crate::domain::account_deletion::PartnerAccountDeletionFact],
    ) -> PortResult<()>;

    fn load(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<Box<dyn LocalOAuthAccountRepository>>;
}

pub trait PartnerAccountRelay {
    fn set_worker_deployment(
        &self,
        config: &PartnerClientContext,
        registration_id: &str,
        enabled: bool,
    ) -> PortResult<()>;

    fn deletion_facts(
        &self,
        config: &PartnerClientContext,
        credential_registration_ids: &[String],
    ) -> PortResult<Vec<crate::domain::account_deletion::PartnerAccountDeletionFact>>;

    fn account_reset_result(
        &self,
        config: &PartnerClientContext,
        account_id: &str,
        operation_id: &str,
    ) -> PortResult<primerouter_core::account_benefits::AccountResetLookup>;
    fn credential_provision_evidence(
        &self,
        config: &PartnerClientContext,
        provision_id: &str,
    ) -> PortResult<crate::domain::partner_llm_account::CredentialProvisionEvidence>;

    fn account_benefits(
        &self,
        config: &PartnerClientContext,
        account_id: &str,
    ) -> PortResult<primerouter_core::account_benefits::AccountBenefits>;
    fn reset_account_benefits(
        &self,
        config: &PartnerClientContext,
        account_id: &str,
        operation_id: &str,
    ) -> PortResult<primerouter_core::account_benefits::AccountResetResult>;
    fn moderation_inventory_access(&self, config: &PartnerClientContext) -> PortResult<bool>;
    fn can_provision_moderation(&self, config: &PartnerClientContext) -> PortResult<bool>;
    fn upload_available(&self, config: &PartnerClientContext) -> PortResult<bool>;
    fn upload_workers(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<Vec<crate::domain::credential::UploadWorker>>;
    fn account_projection(
        &self,
        config: &PartnerClientContext,
        registration_id: &str,
        purpose: AccountPurpose,
    ) -> PortResult<PartnerLlmAccountResponse>;
    fn lifecycle_inventory(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<PartnerAccountInventory>;
    fn list_llm_provider_channel_tree(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<Vec<LlmProviderChannelTreeResponse>>;
    fn list_partner_private_spaces(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<Vec<PartnerPrivateSpaceResponse>>;
    fn refresh_partner_llm_account_token(
        &self,
        config: &PartnerClientContext,
        registration_id: &str,
        purpose: AccountPurpose,
    ) -> PortResult<()>;
    fn recheck_partner_llm_account(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: &str,
        account_purpose: AccountPurpose,
        request_id: Option<&str>,
    ) -> PortResult<PartnerLlmAccountResponse>;
    fn partner_llm_account_connection_test_options(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: &str,
        account_purpose: AccountPurpose,
    ) -> PortResult<PartnerLlmAccountConnectionTestOptions>;
    fn test_partner_llm_account_connection(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: &str,
        account_purpose: AccountPurpose,
        request: &PartnerLlmAccountConnectionTestRequest,
    ) -> PortResult<PartnerLlmAccountConnectionTestResult>;
    fn refresh_partner_llm_account_usage(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: &str,
        account_purpose: AccountPurpose,
    ) -> PortResult<PartnerLlmAccountResponse>;
    fn list_partner_llm_account_errors(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: &str,
        account_purpose: AccountPurpose,
        query: PartnerLlmAccountErrorEventQuery,
    ) -> PortResult<PartnerLlmAccountErrorEventPage>;
    fn list_partner_llm_account_error_history(
        &self,
        config: &PartnerClientContext,
        query: PartnerLlmAccountErrorEventQuery,
    ) -> PortResult<PartnerLlmAccountErrorEventPage>;
}

pub trait AccountCommandCoordinator {
    fn enqueue_provision(
        &self,
        config: &PartnerClientContext,
        account_key: &str,
        target_worker_name: Option<&str>,
        purpose_transition: bool,
        retry_failed: bool,
        refresh_token: bool,
    ) -> PortResult<AccountCommandView>;

    fn enqueue_delete(
        &self,
        config: &PartnerClientContext,
        account: Option<&StoredOAuthAccount>,
        credential_registration_id: &str,
        account_purpose: AccountPurpose,
    ) -> PortResult<AccountCommandView>;

    fn enqueue_routing_configuration(
        &self,
        config: &PartnerClientContext,
        registration_id: &str,
        routing_enabled: Option<bool>,
        public_route_enabled: Option<bool>,
    ) -> PortResult<AccountCommandView>;

    fn account_command(
        &self,
        config: &PartnerClientContext,
        command_id: &str,
    ) -> PortResult<AccountCommandView>;

    fn enqueue_account_configuration(
        &self,
        config: &PartnerClientContext,
        remote: &PartnerLlmAccountResponse,
        update: PartnerLlmAccountConfigurationUpdate,
    ) -> PortResult<AccountCommandView>;

    fn list_actionable(&self, config: &PartnerClientContext)
    -> PortResult<Vec<AccountCommandView>>;

    fn supersede_deployments(
        &self,
        config: &PartnerClientContext,
        local_account_id: Option<&str>,
        credential_registration_id: Option<&str>,
        include_terminal: bool,
    ) -> PortResult<u64>;
}

pub trait Clock {
    fn now_unix(&self) -> u64;
}
