use super::error::{PartnerWebError, PartnerWebResult};
use crate::application::account::PartnerAccountUseCases;
use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::oauth_account::OAuthAccountView;
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::partner_llm_account::{
    LlmProviderChannelTreeResponse, PartnerLlmAccountBatchDeleteRequest,
    PartnerLlmAccountBatchProvisionRequest, PartnerLlmAccountBatchResult,
    PartnerLlmAccountBatchSelectionRequest, PartnerLlmAccountBatchUpdateRequest,
    PartnerLlmAccountConfigurationUpdate, PartnerLlmAccountConnectionTestOptions,
    PartnerLlmAccountConnectionTestRequest, PartnerLlmAccountConnectionTestResult,
    PartnerLlmAccountErrorEventPage, PartnerLlmAccountErrorEventQuery,
    PartnerLlmAccountLifecycleView, PartnerLlmAccountPrivateSpacesUpdate,
    PartnerLlmAccountSettingsUpdate, PartnerPrivateSpaceResponse,
};
use crate::domain::proxy::{
    PartnerProxyAccountView, PartnerProxyBatchImportRequest, PartnerProxyBatchImportResult,
    PartnerProxyBatchProbeRequest, PartnerProxyBatchProbeResult, PartnerProxyBatchUpdateRequest,
    PartnerProxyBatchUpdateResult, PartnerProxyDataFile, PartnerProxyImportResult,
    PartnerProxyListQuery, PartnerProxyPage, PartnerProxyProbeResult, PartnerProxyQualityReport,
    PartnerProxyUrlView, PartnerProxyView, SavePartnerProxyRequest,
};

pub fn partner_llm_account_lifecycle(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
) -> PartnerWebResult<crate::domain::partner_llm_account::PartnerLlmAccountLifecycleSnapshot> {
    use_cases
        .partner_llm_account_lifecycle(config)
        .map_err(PartnerWebError::from)
}

pub fn llm_provider_channel_tree(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
) -> PartnerWebResult<Vec<LlmProviderChannelTreeResponse>> {
    use_cases
        .llm_provider_channel_tree(config)
        .map_err(PartnerWebError::from)
}

pub fn partner_private_spaces(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
) -> PartnerWebResult<Vec<PartnerPrivateSpaceResponse>> {
    use_cases
        .partner_private_spaces(config)
        .map_err(PartnerWebError::from)
}

pub fn update_remote_partner_llm_account_routing(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    settings: PartnerLlmAccountConfigurationUpdate,
) -> PartnerWebResult<crate::domain::account_command::AccountCommandView> {
    use_cases
        .update_remote_partner_llm_account_routing(config, settings)
        .map_err(PartnerWebError::from)
}

pub fn account_command(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    command_id: &str,
) -> PartnerWebResult<crate::domain::account_command::AccountCommandView> {
    use_cases
        .account_command(config, command_id)
        .map_err(PartnerWebError::from)
}

pub fn update_remote_partner_llm_account_settings(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    settings: PartnerLlmAccountSettingsUpdate,
) -> PartnerWebResult<Vec<PartnerLlmAccountLifecycleView>> {
    use_cases
        .update_remote_partner_llm_account_settings(config, settings)
        .map_err(PartnerWebError::from)
}

pub fn update_remote_partner_llm_account_private_spaces(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    update: PartnerLlmAccountPrivateSpacesUpdate,
) -> PartnerWebResult<Vec<PartnerLlmAccountLifecycleView>> {
    use_cases
        .update_remote_partner_llm_account_private_spaces(config, update)
        .map_err(PartnerWebError::from)
}

pub fn recheck_remote_partner_llm_account(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    account_id: String,
    request_id: Option<String>,
) -> PartnerWebResult<Vec<PartnerLlmAccountLifecycleView>> {
    use_cases
        .recheck_remote_partner_llm_account(config, account_id, request_id)
        .map_err(PartnerWebError::from)
}

pub fn batch_update_partner_llm_accounts(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    request: PartnerLlmAccountBatchUpdateRequest,
) -> PartnerWebResult<PartnerLlmAccountBatchResult> {
    use_cases
        .batch_update_partner_llm_accounts(config, request)
        .map_err(PartnerWebError::from)
}

pub fn batch_recheck_partner_llm_accounts(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    request: PartnerLlmAccountBatchSelectionRequest,
) -> PartnerWebResult<PartnerLlmAccountBatchResult> {
    use_cases
        .batch_recheck_partner_llm_accounts(config, request)
        .map_err(PartnerWebError::from)
}

pub fn batch_provision_partner_llm_accounts(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    request: PartnerLlmAccountBatchProvisionRequest,
) -> PartnerWebResult<PartnerLlmAccountBatchResult> {
    use_cases
        .batch_provision_partner_llm_accounts(config, request)
        .map_err(PartnerWebError::from)
}

pub fn batch_delete_partner_llm_accounts(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    request: PartnerLlmAccountBatchDeleteRequest,
) -> PartnerWebResult<PartnerLlmAccountBatchResult> {
    use_cases
        .batch_delete_partner_llm_accounts(config, request)
        .map_err(PartnerWebError::from)
}

pub fn refresh_remote_partner_llm_account_usage(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    account_id: String,
) -> PartnerWebResult<Vec<PartnerLlmAccountLifecycleView>> {
    use_cases
        .refresh_remote_partner_llm_account_usage(config, account_id)
        .map_err(PartnerWebError::from)
}

pub fn account_reset_result(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    account_id: String,
    operation_id: String,
) -> PartnerWebResult<primerouter_core::account_benefits::AccountResetLookup> {
    use_cases
        .account_reset_result(config, account_id, operation_id)
        .map_err(PartnerWebError::from)
}

pub fn credential_provision_evidence(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    provision_id: String,
) -> PartnerWebResult<crate::domain::partner_llm_account::CredentialProvisionEvidence> {
    use_cases
        .credential_provision_evidence(config, provision_id)
        .map_err(PartnerWebError::from)
}

pub fn account_benefits(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    account_id: String,
) -> PartnerWebResult<primerouter_core::account_benefits::AccountBenefits> {
    use_cases
        .account_benefits(config, account_id)
        .map_err(PartnerWebError::from)
}

pub fn reset_account_benefits(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    account_id: String,
    operation_id: String,
) -> PartnerWebResult<primerouter_core::account_benefits::AccountResetResult> {
    use_cases
        .reset_account_benefits(config, account_id, operation_id)
        .map_err(PartnerWebError::from)
}

pub fn partner_llm_account_errors(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    account_id: String,
    query: PartnerLlmAccountErrorEventQuery,
) -> PartnerWebResult<PartnerLlmAccountErrorEventPage> {
    use_cases
        .partner_llm_account_errors(config, account_id, query)
        .map_err(PartnerWebError::from)
}

pub fn partner_llm_account_error_history(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    query: PartnerLlmAccountErrorEventQuery,
) -> PartnerWebResult<PartnerLlmAccountErrorEventPage> {
    use_cases
        .partner_llm_account_error_history(config, query)
        .map_err(PartnerWebError::from)
}

pub fn partner_llm_account_connection_test_options(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    account_id: String,
) -> PartnerWebResult<PartnerLlmAccountConnectionTestOptions> {
    use_cases
        .partner_llm_account_connection_test_options(config, account_id)
        .map_err(PartnerWebError::from)
}

pub fn prepare_partner_llm_account_connection_test(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    account_id: &str,
    request: PartnerLlmAccountConnectionTestRequest,
) -> PartnerWebResult<(
    primerouter_core::account::AccountPurpose,
    PartnerLlmAccountConnectionTestRequest,
)> {
    use_cases
        .prepare_partner_llm_account_connection_test(config, account_id, request)
        .map_err(PartnerWebError::from)
}

pub fn test_partner_llm_account_connection(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    account_id: String,
    request: PartnerLlmAccountConnectionTestRequest,
) -> PartnerWebResult<PartnerLlmAccountConnectionTestResult> {
    use_cases
        .test_partner_llm_account_connection(config, account_id, request)
        .map_err(PartnerWebError::from)
}

pub fn save_partner_llm_account(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    request: ProvisionCredentialRequest,
) -> PartnerWebResult<OAuthAccountView> {
    use_cases
        .save_partner_llm_account(config, request)
        .map_err(PartnerWebError::from)
}

pub fn delete_partner_llm_account(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    account_key: String,
) -> PartnerWebResult<Vec<OAuthAccountView>> {
    use_cases
        .delete_partner_llm_account(config, account_key)
        .map_err(PartnerWebError::from)
}

pub fn unload_worker_credential(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    registration_id: String,
) -> PartnerWebResult<()> {
    use_cases.unload_worker_credential(config, registration_id).map_err(PartnerWebError::from)
}

pub fn delete_remote_partner_llm_account(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    credential_registration_id: String,
) -> PartnerWebResult<Vec<PartnerLlmAccountLifecycleView>> {
    use_cases
        .delete_remote_partner_llm_account(config, credential_registration_id)
        .map_err(PartnerWebError::from)
}

pub fn provision_saved_partner_llm_account(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    account_key: String,
    target_worker_name: Option<String>,
) -> PartnerWebResult<serde_json::Value> {
    use_cases
        .provision_saved_partner_llm_account(config, account_key, target_worker_name)
        .map_err(PartnerWebError::from)
}

pub fn partner_proxies(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
) -> PartnerWebResult<Vec<PartnerProxyView>> {
    use_cases
        .partner_proxies(config)
        .map_err(PartnerWebError::from)
}

pub fn partner_proxy_page(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    query: PartnerProxyListQuery,
) -> PartnerWebResult<PartnerProxyPage> {
    use_cases
        .partner_proxy_page(config, query)
        .map_err(PartnerWebError::from)
}

pub fn batch_import_partner_proxies(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    request: PartnerProxyBatchImportRequest,
) -> PartnerWebResult<PartnerProxyBatchImportResult> {
    use_cases
        .batch_import_partner_proxies(config, request)
        .map_err(PartnerWebError::from)
}

pub fn batch_update_partner_proxies(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    request: PartnerProxyBatchUpdateRequest,
) -> PartnerWebResult<PartnerProxyBatchUpdateResult> {
    use_cases
        .batch_update_partner_proxies(config, request)
        .map_err(PartnerWebError::from)
}

pub fn batch_probe_partner_proxies(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    request: PartnerProxyBatchProbeRequest,
) -> PartnerWebResult<PartnerProxyBatchProbeResult> {
    use_cases
        .batch_probe_partner_proxies(config, request)
        .map_err(PartnerWebError::from)
}

pub fn export_partner_proxies(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
) -> PartnerWebResult<PartnerProxyDataFile> {
    use_cases
        .export_partner_proxies(config)
        .map_err(PartnerWebError::from)
}

pub fn import_partner_proxies(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    data: PartnerProxyDataFile,
) -> PartnerWebResult<PartnerProxyImportResult> {
    use_cases
        .import_partner_proxies(config, data)
        .map_err(PartnerWebError::from)
}

pub fn partner_proxy_urls(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    proxy_id: String,
) -> PartnerWebResult<PartnerProxyUrlView> {
    use_cases
        .partner_proxy_urls(config, &proxy_id)
        .map_err(PartnerWebError::from)
}

pub fn save_partner_proxy(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    request: SavePartnerProxyRequest,
) -> PartnerWebResult<PartnerProxyView> {
    use_cases
        .save_partner_proxy(config, request)
        .map_err(PartnerWebError::from)
}

pub fn delete_partner_proxy(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    proxy_id: String,
) -> PartnerWebResult<()> {
    use_cases
        .delete_partner_proxy(config, &proxy_id)
        .map_err(PartnerWebError::from)
}

pub fn set_partner_proxy_enabled(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    proxy_id: String,
    enabled: bool,
) -> PartnerWebResult<PartnerProxyView> {
    use_cases
        .set_partner_proxy_enabled(config, &proxy_id, enabled)
        .map_err(PartnerWebError::from)
}

pub fn probe_partner_proxy(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    proxy_id: String,
) -> PartnerWebResult<PartnerProxyProbeResult> {
    use_cases
        .probe_partner_proxy(config, &proxy_id)
        .map_err(PartnerWebError::from)
}

pub fn partner_proxy_accounts(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    proxy_id: String,
) -> PartnerWebResult<Vec<PartnerProxyAccountView>> {
    use_cases
        .partner_proxy_accounts(config, &proxy_id)
        .map_err(PartnerWebError::from)
}

pub fn check_partner_proxy_quality(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    proxy_id: String,
) -> PartnerWebResult<PartnerProxyQualityReport> {
    use_cases
        .check_partner_proxy_quality(config, &proxy_id)
        .map_err(PartnerWebError::from)
}

pub fn configure_partner_account_egress(
    use_cases: &PartnerAccountUseCases,
    config: &PartnerClientContext,
    account_key: String,
    egress_source: primerouter_trust::PartnerAccountEgressSource,
    proxy_id: Option<String>,
) -> PartnerWebResult<serde_json::Value> {
    use_cases
        .configure_partner_account_egress(config, &account_key, egress_source, proxy_id.as_deref())
        .map_err(PartnerWebError::from)
}
