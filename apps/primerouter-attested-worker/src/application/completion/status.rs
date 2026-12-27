use crate::domain::account_status::AccountSuccessScope;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error_classifier::QuotaWindowSnapshot;
use crate::ports::account_status::{
    PartnerLlmAccountStatusCommand, SharedPartnerLlmAccountStatusReporter,
};

pub(super) fn report_completion_rate_limits(
    status_reporter: SharedPartnerLlmAccountStatusReporter,
    credential: &StoredPartnerCredential,
    completion: &CompletionRequest,
    quota_windows: Vec<QuotaWindowSnapshot>,
) {
    if quota_windows.is_empty() {
        return;
    }
    let command = PartnerLlmAccountStatusCommand {
        request_id: None,
        llm_provider_id: credential.llm_provider_id.clone(),
        channel_id: credential.channel_id.clone(),
        partner_llm_account_key: credential.partner_llm_account_key.clone(),
        upstream_account_id: Some(credential.upstream_account_id.clone()),
        account_tier: Some(credential.account_tier.clone()),
        account_email: None,
        subscription: None,
        successful: true,
        failure: None,
        quota_windows,
        quota_windows_authoritative: false,
        success_scope: AccountSuccessScope::Full,
        access_token_expires_at_unix: None,
        credential_registration_id: credential.credential_registration_id().to_string(),
        binding_id: credential.binding_id().to_string(),
        runtime_config_revision: Some(credential.runtime_config_revision()),
        attested_worker_generation: credential.attested_worker_generation(),
        token_revision: credential.token_revision(),
        tier_map_version: 0,
        operation_type: None,
        model: Some(completion.model().clone()),
        capabilities_json: None,
        route_observation: None,
        probe_started_at_unix_millis: None,
        upstream_route_config_revision: None,
        route_latency_millis: None,
        connection_metrics: None,
    };
    spawn_partner_llm_account_status_report(status_reporter, command);
}

fn spawn_partner_llm_account_status_report(
    status_reporter: SharedPartnerLlmAccountStatusReporter,
    command: PartnerLlmAccountStatusCommand,
) {
    tokio::spawn(async move {
        let _ = status_reporter
            .report_partner_llm_account_status(command)
            .await;
    });
}
