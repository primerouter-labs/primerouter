use std::time::{SystemTime, UNIX_EPOCH};

use crate::application::oauth::oauth_credential_request;
use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError};
use crate::domain::oauth::{
    AntigravityCredentialImportRequest, ClaudeCredentialImportRequest,
    LlmProviderOAuthAuthUrlRequest, LlmProviderOAuthAuthUrlView, LlmProviderOAuthCredential,
    LlmProviderOAuthExchangeCodeRequest, OpenAiCodexCredentialImportRequest,
};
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
use crate::domain::proxy::{
    PartnerProxyAccountView, PartnerProxyDataItem, PartnerProxyListQuery, PartnerProxyPage,
    PartnerProxyProbeResult, PartnerProxyQualityReport, PartnerProxyView,
};
use crate::infrastructure::credential::{OAuthAccountStore, embedded_partner_client_error};
use crate::infrastructure::database::PartnerDatabase;
use crate::ports::account::{
    AccountCommandCoordinator, Clock, LocalOAuthAccountRepository,
    LocalOAuthAccountRepositoryFactory, PartnerAccountRelay, PortResult,
};
use crate::ports::oauth::{LocalOAuthAccountSaver, OAuthProvider};
use crate::ports::proxy::LocalProxyRepository;
use primerouter_core::account::AccountPurpose;
use primerouter_trust::PartnerProxyConfig;

impl LocalOAuthAccountRepositoryFactory for PartnerDatabase {
    fn apply_deletion_facts(
        &self,
        config: &PartnerClientContext,
        facts: &[crate::domain::account_deletion::PartnerAccountDeletionFact],
    ) -> PortResult<()> {
        crate::infrastructure::account_deletion::apply_deletion_facts(self, config, facts)
    }

    fn load(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<Box<dyn LocalOAuthAccountRepository>> {
        OAuthAccountStore::load(self, config)
            .map(|store| Box::new(store) as Box<dyn LocalOAuthAccountRepository>)
            .map_err(local_account_store_read_error)
    }
}

impl LocalProxyRepository for PartnerDatabase {
    fn bound_configs(&self) -> PortResult<Vec<PartnerProxyConfig>> {
        self.bound_partner_proxy_configs()
            .map_err(proxy_store_read_error)
    }

    fn list(&self, user_id: &str) -> PortResult<Vec<PartnerProxyView>> {
        self.list_partner_proxies(user_id)
            .map_err(proxy_store_list_error)
    }

    fn page(
        &self,
        user_id: &str,
        query: PartnerProxyListQuery,
        now: u64,
    ) -> PortResult<PartnerProxyPage> {
        self.page_partner_proxies(user_id, query, now)
            .map_err(proxy_store_list_error)
    }

    fn save(
        &self,
        user_id: &str,
        proxy: PartnerProxyConfig,
        expiry_warn_days: u16,
        clear_password: bool,
        now: u64,
    ) -> PortResult<(PartnerProxyView, Vec<String>)> {
        self.save_partner_proxy(user_id, proxy, expiry_warn_days, clear_password, now)
            .map_err(proxy_store_write_error)
    }

    fn delete(&self, user_id: &str, proxy_id: &str) -> PortResult<bool> {
        self.delete_partner_proxy(user_id, proxy_id)
            .map_err(proxy_store_delete_error)
    }

    fn config(&self, user_id: &str, proxy_id: &str) -> PortResult<Option<PartnerProxyConfig>> {
        self.partner_proxy_config(user_id, proxy_id)
            .map_err(proxy_store_read_error)
    }

    fn data_items(&self, user_id: &str) -> PortResult<Vec<PartnerProxyDataItem>> {
        self.partner_proxy_data_items(user_id)
            .map_err(proxy_store_read_error)
    }

    fn set_enabled(
        &self,
        user_id: &str,
        proxy_id: &str,
        enabled: bool,
        now: u64,
    ) -> PortResult<bool> {
        self.set_partner_proxy_enabled(user_id, proxy_id, enabled, now)
            .map_err(proxy_store_status_write_error)
    }

    fn save_probe_result(
        &self,
        user_id: &str,
        proxy_id: &str,
        result: &PartnerProxyProbeResult,
    ) -> PortResult<()> {
        self.save_partner_proxy_probe_result(user_id, proxy_id, result)
            .map_err(proxy_probe_result_store_error)
    }

    fn save_quality_report(
        &self,
        user_id: &str,
        proxy_id: &str,
        report: &PartnerProxyQualityReport,
    ) -> PortResult<()> {
        self.save_partner_proxy_quality_report(user_id, proxy_id, report)
            .map_err(proxy_quality_result_store_error)
    }

    fn accounts(&self, user_id: &str, proxy_id: &str) -> PortResult<Vec<PartnerProxyAccountView>> {
        self.partner_proxy_accounts(user_id, proxy_id)
            .map_err(proxy_account_list_error)
    }

    fn bind_account(
        &self,
        user_id: &str,
        account_key: &str,
        egress_source: primerouter_trust::PartnerAccountEgressSource,
        proxy_id: Option<&str>,
        now: u64,
    ) -> PortResult<()> {
        self.configure_account_egress(user_id, account_key, egress_source, proxy_id, now)
            .map_err(proxy_account_binding_error)
    }
}

impl LocalOAuthAccountRepository for OAuthAccountStore {
    fn accounts(&self) -> PortResult<Vec<StoredOAuthAccount>> {
        self.accounts().map_err(local_account_store_read_error)
    }

    fn changed_view(
        &self,
        change: &crate::domain::partner_llm_account::PartnerAccountChange,
    ) -> PortResult<Option<OAuthAccountView>> {
        self.changed_view(change)
            .map_err(local_account_store_read_error)
    }

    fn views(&self) -> PortResult<Vec<OAuthAccountView>> {
        self.views().map_err(local_account_store_read_error)
    }

    fn account(&self, account_key: &str) -> PortResult<Option<StoredOAuthAccount>> {
        self.account(account_key)
            .map_err(local_account_store_read_error)
    }

    fn upsert_from_request(
        &mut self,
        llm_provider_code: &str,
        request: ProvisionCredentialRequest,
        target_worker_name: Option<&str>,
        recovery: CredentialImportRecovery,
        now_unix: u64,
    ) -> PortResult<String> {
        self.upsert_from_request_with_recovery_and_target(
            llm_provider_code,
            request,
            target_worker_name,
            recovery,
            now_unix,
        )
        .map_err(local_account_store_write_error)
    }

    fn delete_if_current(
        &mut self,
        account_key: &str,
        credential_registration_id: Option<&str>,
        secret_fingerprint: &str,
        runtime_config_revision: u64,
    ) -> PortResult<bool> {
        self.delete_if_current(
            account_key,
            credential_registration_id,
            secret_fingerprint,
            runtime_config_revision,
        )
        .map_err(local_account_store_delete_error)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct HttpPartnerAccountRelay;

impl PartnerAccountRelay for HttpPartnerAccountRelay {
    fn account_projection(
        &self,
        config: &PartnerClientContext,
        registration_id: &str,
        purpose: AccountPurpose,
    ) -> PortResult<PartnerLlmAccountResponse> {
        crate::infrastructure::partner_llm_account::account_projection(
            config,
            registration_id,
            purpose,
        )
    }

    fn deletion_facts(
        &self,
        config: &PartnerClientContext,
        credential_registration_ids: &[String],
    ) -> PortResult<Vec<crate::domain::account_deletion::PartnerAccountDeletionFact>> {
        crate::infrastructure::partner_llm_account::query_account_deletions(
            config,
            credential_registration_ids,
        )
    }

    fn moderation_inventory_access(&self, config: &PartnerClientContext) -> PortResult<bool> {
        crate::infrastructure::partner_llm_account::moderation_inventory_access(config)
    }
    fn can_provision_moderation(&self, config: &PartnerClientContext) -> PortResult<bool> {
        crate::infrastructure::partner_llm_account::check_moderation_account_provisioning(config)
    }
    fn upload_available(&self, config: &PartnerClientContext) -> PortResult<bool> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct UploadStatus {
            upload_allowed: bool,
        }
        let url = format!(
            "{}/partner-e2ee-operator/status",
            config.relay_service_url.trim_end_matches('/')
        );
        let body = crate::infrastructure::relay::get_json_from_relay(config, &url)?;
        let status: UploadStatus =
            crate::infrastructure::relay::decode_api_response(&body, "check upload availability")?;
        Ok(status.upload_allowed)
    }
    fn upload_workers(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<Vec<crate::domain::credential::UploadWorker>> {
        let url = format!(
            "{}/admin/moderation/upload-workers",
            config.relay_service_url.trim_end_matches('/')
        );
        let body = crate::infrastructure::relay::get_json_from_relay(config, &url)?;
        crate::infrastructure::relay::decode_api_response(&body, "list moderation upload Workers")
    }
    fn lifecycle_inventory(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<PartnerAccountInventory> {
        crate::infrastructure::partner_llm_account::load_partner_account_inventory(config)
    }

    fn list_llm_provider_channel_tree(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<Vec<LlmProviderChannelTreeResponse>> {
        crate::infrastructure::partner_llm_account::list_llm_provider_channel_tree(config)
    }

    fn list_partner_private_spaces(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<Vec<PartnerPrivateSpaceResponse>> {
        crate::infrastructure::partner_llm_account::list_partner_private_spaces(config)
    }

    fn refresh_partner_llm_account_token(
        &self,
        config: &PartnerClientContext,
        registration_id: &str,
        purpose: AccountPurpose,
    ) -> PortResult<()> {
        crate::infrastructure::partner_llm_account::refresh_partner_llm_account_token(
            config,
            registration_id,
            purpose,
        )
    }

    fn recheck_partner_llm_account(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: &str,
        account_purpose: AccountPurpose,
        request_id: Option<&str>,
    ) -> PortResult<PartnerLlmAccountResponse> {
        crate::infrastructure::partner_llm_account::recheck_partner_llm_account(
            config,
            credential_registration_id,
            account_purpose,
            request_id,
        )
    }

    fn refresh_partner_llm_account_usage(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: &str,
        account_purpose: AccountPurpose,
    ) -> PortResult<PartnerLlmAccountResponse> {
        crate::infrastructure::partner_llm_account::refresh_partner_llm_account_usage(
            config,
            credential_registration_id,
            account_purpose,
        )
    }

    fn account_reset_result(
        &self,
        config: &PartnerClientContext,
        account_id: &str,
        operation_id: &str,
    ) -> PortResult<primerouter_core::account_benefits::AccountResetLookup> {
        crate::infrastructure::partner_llm_account::account_reset_result(
            config,
            account_id,
            operation_id,
        )
    }

    fn set_worker_deployment(
        &self,
        config: &PartnerClientContext,
        registration_id: &str,
        enabled: bool,
    ) -> PortResult<()> {
        crate::infrastructure::partner_llm_account::set_worker_deployment(
            config,
            registration_id,
            enabled,
        )
    }

    fn credential_provision_evidence(
        &self,
        config: &PartnerClientContext,
        provision_id: &str,
    ) -> PortResult<crate::domain::partner_llm_account::CredentialProvisionEvidence> {
        crate::infrastructure::partner_llm_account::credential_provision_evidence(
            config,
            provision_id,
        )
    }

    fn account_benefits(
        &self,
        config: &PartnerClientContext,
        account_id: &str,
    ) -> PortResult<primerouter_core::account_benefits::AccountBenefits> {
        crate::infrastructure::partner_llm_account::account_benefits(config, account_id)
    }

    fn reset_account_benefits(
        &self,
        config: &PartnerClientContext,
        account_id: &str,
        operation_id: &str,
    ) -> PortResult<primerouter_core::account_benefits::AccountResetResult> {
        crate::infrastructure::partner_llm_account::reset_account_benefits(
            config,
            account_id,
            operation_id,
        )
    }

    fn list_partner_llm_account_errors(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: &str,
        account_purpose: AccountPurpose,
        query: PartnerLlmAccountErrorEventQuery,
    ) -> PortResult<PartnerLlmAccountErrorEventPage> {
        crate::infrastructure::partner_llm_account::list_partner_llm_account_errors(
            config,
            credential_registration_id,
            account_purpose,
            query,
        )
    }

    fn list_partner_llm_account_error_history(
        &self,
        config: &PartnerClientContext,
        query: PartnerLlmAccountErrorEventQuery,
    ) -> PortResult<PartnerLlmAccountErrorEventPage> {
        crate::infrastructure::partner_llm_account::list_partner_llm_account_error_history(
            config, query,
        )
    }

    fn partner_llm_account_connection_test_options(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: &str,
        account_purpose: AccountPurpose,
    ) -> PortResult<PartnerLlmAccountConnectionTestOptions> {
        crate::infrastructure::partner_llm_account::partner_llm_account_connection_test_options(
            config,
            credential_registration_id,
            account_purpose,
        )
    }

    fn test_partner_llm_account_connection(
        &self,
        config: &PartnerClientContext,
        credential_registration_id: &str,
        account_purpose: AccountPurpose,
        request: &PartnerLlmAccountConnectionTestRequest,
    ) -> PortResult<PartnerLlmAccountConnectionTestResult> {
        crate::infrastructure::partner_llm_account::test_partner_llm_account_connection(
            config,
            credential_registration_id,
            account_purpose,
            request,
        )
    }
}

impl AccountCommandCoordinator for PartnerDatabase {
    fn enqueue_provision(
        &self,
        config: &PartnerClientContext,
        account_key: &str,
        target_worker_name: Option<&str>,
        purpose_transition: bool,
        retry_failed: bool,
        refresh_token: bool,
    ) -> PortResult<crate::domain::account_command::AccountCommandView> {
        crate::infrastructure::coordination::enqueue_ensure_deployed(
            self,
            config,
            account_key,
            target_worker_name,
            purpose_transition,
            retry_failed,
            refresh_token,
        )
        .map_err(account_command_enqueue_error)
    }

    fn enqueue_delete(
        &self,
        config: &PartnerClientContext,
        account: Option<&StoredOAuthAccount>,
        credential_registration_id: &str,
        account_purpose: AccountPurpose,
    ) -> PortResult<crate::domain::account_command::AccountCommandView> {
        crate::infrastructure::coordination::enqueue_delete_account(
            self,
            config,
            account,
            credential_registration_id,
            account_purpose,
        )
        .map_err(account_command_enqueue_error)
    }

    fn enqueue_routing_configuration(
        &self,
        config: &PartnerClientContext,
        registration_id: &str,
        routing_enabled: Option<bool>,
        public_route_enabled: Option<bool>,
    ) -> PortResult<crate::domain::account_command::AccountCommandView> {
        crate::infrastructure::coordination::enqueue_routing_configuration(
            self,
            config,
            registration_id,
            routing_enabled,
            public_route_enabled,
        )
        .map_err(account_command_enqueue_error)
    }

    fn account_command(
        &self,
        config: &PartnerClientContext,
        command_id: &str,
    ) -> PortResult<crate::domain::account_command::AccountCommandView> {
        crate::infrastructure::coordination::account_command(self, config, command_id)
            .map_err(account_command_list_error)
    }

    fn enqueue_account_configuration(
        &self,
        config: &PartnerClientContext,
        remote: &PartnerLlmAccountResponse,
        update: PartnerLlmAccountConfigurationUpdate,
    ) -> PortResult<crate::domain::account_command::AccountCommandView> {
        crate::infrastructure::coordination::enqueue_account_configuration(
            self, config, remote, update,
        )
        .map_err(account_command_enqueue_error)
    }

    fn list_actionable(
        &self,
        config: &PartnerClientContext,
    ) -> PortResult<Vec<crate::domain::account_command::AccountCommandView>> {
        crate::infrastructure::coordination::list_actionable_account_commands(self, config)
            .map_err(account_command_list_error)
    }

    fn supersede_deployments(
        &self,
        config: &PartnerClientContext,
        local_account_id: Option<&str>,
        credential_registration_id: Option<&str>,
        include_terminal: bool,
    ) -> PortResult<u64> {
        crate::infrastructure::coordination::supersede_deployments(
            self,
            config,
            local_account_id,
            credential_registration_id,
            include_terminal,
        )
        .map_err(account_command_enqueue_error)
    }
}

macro_rules! store_error_mapper {
    ($name:ident, $status:ident) => {
        fn $name(error: std::io::Error) -> PartnerClientError {
            PartnerClientError::new(PartnerClientApiStatus::$status, error.to_string())
                .with_source(error)
        }
    };
}

store_error_mapper!(local_account_store_read_error, LocalAccountStoreReadFailed);
fn local_account_store_write_error(error: std::io::Error) -> PartnerClientError {
    embedded_partner_client_error(&error).unwrap_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::LocalAccountStoreWriteFailed,
            error.to_string(),
        )
        .with_source(error)
    })
}
store_error_mapper!(
    local_account_store_delete_error,
    LocalAccountStoreDeleteFailed
);
store_error_mapper!(proxy_store_list_error, ProxyStoreListFailed);
store_error_mapper!(proxy_store_read_error, ProxyStoreReadFailed);
store_error_mapper!(proxy_store_write_error, ProxyStoreWriteFailed);
store_error_mapper!(proxy_store_delete_error, ProxyStoreDeleteFailed);
store_error_mapper!(proxy_store_status_write_error, ProxyStoreStatusWriteFailed);
store_error_mapper!(proxy_probe_result_store_error, ProxyProbeResultStoreFailed);
store_error_mapper!(
    proxy_quality_result_store_error,
    ProxyQualityResultStoreFailed
);
store_error_mapper!(proxy_account_list_error, ProxyAccountListFailed);
store_error_mapper!(proxy_account_binding_error, ProxyAccountBindingFailed);
store_error_mapper!(account_command_enqueue_error, AccountCommandEnqueueFailed);
store_error_mapper!(
    account_command_list_error,
    AccountCommandActionableListFailed
);

#[derive(Debug, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_unix(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0)
    }
}

impl OAuthProvider for PartnerDatabase {
    fn generate_openai_codex_auth_url(
        &self,
        config: &PartnerClientContext,
        request: LlmProviderOAuthAuthUrlRequest,
    ) -> crate::ports::oauth::PortResult<LlmProviderOAuthAuthUrlView> {
        crate::infrastructure::oauth::generate_openai_codex_auth_url(self, config, request)
    }

    fn generate_claude_code_auth_url(
        &self,
        config: &PartnerClientContext,
    ) -> crate::ports::oauth::PortResult<LlmProviderOAuthAuthUrlView> {
        crate::infrastructure::oauth::generate_claude_code_auth_url(self, config)
    }

    fn generate_claude_setup_token_auth_url(
        &self,
        config: &PartnerClientContext,
    ) -> crate::ports::oauth::PortResult<LlmProviderOAuthAuthUrlView> {
        crate::infrastructure::oauth::generate_claude_setup_token_auth_url(self, config)
    }

    fn exchange_openai_codex_code(
        &self,
        config: &PartnerClientContext,
        request: LlmProviderOAuthExchangeCodeRequest,
    ) -> crate::ports::oauth::PortResult<LlmProviderOAuthCredential> {
        crate::infrastructure::oauth::exchange_openai_codex_code(self, config, request)
    }

    fn exchange_claude_code(
        &self,
        config: &PartnerClientContext,
        request: LlmProviderOAuthExchangeCodeRequest,
    ) -> crate::ports::oauth::PortResult<LlmProviderOAuthCredential> {
        crate::infrastructure::oauth::exchange_claude_code(self, config, request)
    }

    fn import_openai_codex_credential(
        &self,
        config: &PartnerClientContext,
        request: OpenAiCodexCredentialImportRequest,
    ) -> crate::ports::oauth::PortResult<LlmProviderOAuthCredential> {
        crate::infrastructure::oauth::import_openai_codex_credential(self, config, request)
    }

    fn import_claude_credential(
        &self,
        config: &PartnerClientContext,
        request: ClaudeCredentialImportRequest,
    ) -> crate::ports::oauth::PortResult<LlmProviderOAuthCredential> {
        crate::infrastructure::oauth::import_claude_credential(self, config, request)
    }

    fn import_antigravity_credential(
        &self,
        config: &PartnerClientContext,
        request: AntigravityCredentialImportRequest,
    ) -> crate::ports::oauth::PortResult<LlmProviderOAuthCredential> {
        crate::infrastructure::oauth::import_antigravity_credential(self, config, request)
    }

    fn resolve_imported_oauth_credential(
        &self,
        config: &PartnerClientContext,
        request: &mut ProvisionCredentialRequest,
    ) -> crate::ports::oauth::PortResult<()> {
        crate::infrastructure::oauth::resolve_imported_oauth_credential(self, config, request)
    }

    fn antigravity_session_status(
        &self,
        config: &PartnerClientContext,
        session_id: &str,
    ) -> crate::ports::oauth::PortResult<crate::domain::oauth::AntigravityOAuthSessionStatusView>
    {
        crate::infrastructure::oauth::antigravity_oauth_session_status(&config.user_id, session_id)
    }

    fn generate_antigravity_native_auth_url(
        &self,
        config: &PartnerClientContext,
        request: LlmProviderOAuthAuthUrlRequest,
    ) -> crate::ports::oauth::PortResult<LlmProviderOAuthAuthUrlView> {
        crate::infrastructure::oauth::generate_antigravity_native_auth_url(self, config, request)
    }

    fn exchange_antigravity_native_code(
        &self,
        config: &PartnerClientContext,
        request: LlmProviderOAuthExchangeCodeRequest,
    ) -> crate::ports::oauth::PortResult<LlmProviderOAuthCredential> {
        crate::infrastructure::oauth::exchange_antigravity_native_code(self, config, request)
    }

    fn start_kiro_device_auth(
        &self,
        config: &PartnerClientContext,
        request: crate::domain::oauth::KiroDeviceAuthStartRequest,
    ) -> crate::ports::oauth::PortResult<crate::domain::oauth::KiroDeviceAuthStartView> {
        crate::infrastructure::oauth::start_kiro_device_auth(config, request)
    }

    fn poll_kiro_device_auth(
        &self,
        config: &PartnerClientContext,
        request: &crate::domain::oauth::KiroDeviceAuthPollRequest,
    ) -> crate::ports::oauth::PortResult<Option<LlmProviderOAuthCredential>> {
        crate::infrastructure::oauth::poll_kiro_device_auth(config, request)
    }

    fn import_kiro_credential(
        &self,
        config: &PartnerClientContext,
        request: crate::domain::oauth::KiroCredentialImportRequest,
    ) -> crate::ports::oauth::PortResult<LlmProviderOAuthCredential> {
        crate::infrastructure::oauth::import_kiro_credential(config, request)
    }
}

impl LocalOAuthAccountSaver for PartnerDatabase {
    fn save_oauth_credential(
        &self,
        config: &PartnerClientContext,
        credential: LlmProviderOAuthCredential,
    ) -> crate::ports::oauth::PortResult<OAuthAccountView> {
        let use_cases = crate::application::account::PartnerAccountUseCases {
            local_accounts: std::sync::Arc::new(self.clone()),
            relay: std::sync::Arc::new(HttpPartnerAccountRelay),
            coordinator: std::sync::Arc::new(self.clone()),
            clock: std::sync::Arc::new(SystemClock),
            proxies: std::sync::Arc::new(self.clone()),
            proxy_prober: std::sync::Arc::new(
                crate::infrastructure::proxy_probe::HttpPartnerProxyProber,
            ),
            oauth: std::sync::Arc::new(self.clone()),
            desktop_proxies: None,
            desktop_proxy_wake: None,
        };
        use_cases.save_partner_llm_account(config, oauth_credential_request(config, credential))
    }
}
