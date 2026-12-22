use crate::application::account_probe::probe_partner_llm_account;
use crate::domain::credential::{PartnerCredentialFence, StoredPartnerCredential};
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use crate::ports::account_probe::{PartnerLlmAccountProbe, PartnerLlmAccountProbePort};
use crate::ports::account_status::{
    PartnerLlmAccountStatusCommand, PartnerLlmAccountStatusReporter,
};
use crate::ports::credential::PartnerCredentialRepository;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const OPERATION_TYPE_PROBE: &str = "PARTNER_LLM_ACCOUNT_PROBE";
pub(crate) const OPERATION_TYPE_USAGE_REFRESH: &str = "PARTNER_LLM_ACCOUNT_USAGE_REFRESH";
pub(crate) const OPERATION_TYPE_PROFILE_REFRESH: &str = "PARTNER_LLM_ACCOUNT_PROFILE_REFRESH";

pub(crate) struct ProbePartnerLlmAccountCommand {
    pub(crate) request_id: String,
    pub(crate) llm_provider_code: String,
    pub(crate) channel_id: String,
    pub(crate) partner_llm_account_key: String,
    pub(crate) fence: PartnerCredentialFence,
    pub(crate) upstream_route: AttestedWorkerUpstreamRoute,
    pub(crate) request_fingerprint: Option<RequestFingerprintContext>,
    pub(crate) upstream_route_config_revision: u64,
}

pub(crate) async fn probe_partner_llm_account_job(
    partner_credentials: &dyn PartnerCredentialRepository,
    account_probe: &dyn PartnerLlmAccountProbePort,
    status_reporter: &dyn PartnerLlmAccountStatusReporter,
    command: ProbePartnerLlmAccountCommand,
    progress: &dyn crate::ports::probe_progress::ProbeProgress,
) -> AttestedWorkerResult<()> {
    run_profile_refresh_job(
        partner_credentials,
        account_probe,
        status_reporter,
        command,
        progress,
        OPERATION_TYPE_PROBE,
        true,
    )
    .await
}

pub(crate) async fn refresh_partner_llm_account_profile_job(
    partner_credentials: &dyn PartnerCredentialRepository,
    account_probe: &dyn PartnerLlmAccountProbePort,
    status_reporter: &dyn PartnerLlmAccountStatusReporter,
    command: ProbePartnerLlmAccountCommand,
    progress: &dyn crate::ports::probe_progress::ProbeProgress,
) -> AttestedWorkerResult<()> {
    run_profile_refresh_job(
        partner_credentials,
        account_probe,
        status_reporter,
        command,
        progress,
        OPERATION_TYPE_PROFILE_REFRESH,
        true,
    )
    .await
}

async fn run_profile_refresh_job(
    partner_credentials: &dyn PartnerCredentialRepository,
    account_probe: &dyn PartnerLlmAccountProbePort,
    status_reporter: &dyn PartnerLlmAccountStatusReporter,
    command: ProbePartnerLlmAccountCommand,
    progress: &dyn crate::ports::probe_progress::ProbeProgress,
    operation_type: &'static str,
    include_probe_context: bool,
) -> AttestedWorkerResult<()> {
    use crate::ports::probe_progress::{ProbeStage, ProbeState};
    let credential = credential_for_job(partner_credentials, &command)?;
    progress
        .report(ProbeStage::Credential, ProbeState::Succeeded, None)
        .await;
    let probe_started_at_unix_millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| {
            AttestedWorkerError::runtime(
                crate::domain::error::AttestedWorkerRuntimeStatus::AccountProbeClockReadFailed,
                "read probe start time",
                error,
            )
        })?
        .as_millis() as u64;
    let probe = probe_partner_llm_account(
        account_probe,
        &credential,
        command.upstream_route.clone(),
        command.request_fingerprint.as_ref(),
        Some(progress),
    )
    .await;
    let mut credential_updated = false;
    if probe.account_tier_verified() {
        credential_updated |= partner_credentials
            .update_verified_account_tier(&credential.fence, probe.account_tier())?;
    }
    if probe.profile.organization_id.is_some()
        || probe.profile.organization_role.is_some()
        || probe.profile.rate_limit_tier.is_some()
    {
        credential_updated |= partner_credentials.update_account_profile_identity(
            &credential.fence,
            probe.profile.organization_id.as_deref(),
            probe.profile.organization_role.as_deref(),
            probe.profile.rate_limit_tier.as_deref(),
        )?;
    }
    if credential_updated
        && let Some(updated) = partner_credentials.get_for_maintenance(&credential.fence)
    {
        crate::infrastructure::compat_session::on_credential_updated(&updated);
    }
    if let Some(project_id) = probe.profile.project_id.as_deref() {
        partner_credentials.update_antigravity_project_id(&credential.fence, project_id)?;
    }
    let web_search_model_ids =
        crate::domain::credential::extract_web_search_model_ids(probe.capabilities_json.as_deref());
    let web_search_api_providers = crate::domain::credential::extract_web_search_api_providers(
        probe.capabilities_json.as_deref(),
    );
    if !web_search_model_ids.is_empty() || !web_search_api_providers.is_empty() {
        partner_credentials.update_antigravity_web_search_models(
            &credential.fence,
            &web_search_model_ids,
            &web_search_api_providers,
        )?;
    }
    progress
        .report(ProbeStage::Persist, ProbeState::Running, None)
        .await;
    let result = report_probe(
        status_reporter,
        &command,
        &credential,
        &probe,
        probe_started_at_unix_millis,
        operation_type,
        include_probe_context,
        partner_credentials.verified_tier_map_version(),
    )
    .await;
    if result.is_ok() {
        progress
            .report(ProbeStage::Persist, ProbeState::Succeeded, None)
            .await;
    }
    result
}

pub(crate) async fn refresh_partner_llm_account_usage_job(
    partner_credentials: &dyn PartnerCredentialRepository,
    account_probe: &dyn PartnerLlmAccountProbePort,
    status_reporter: &dyn PartnerLlmAccountStatusReporter,
    command: ProbePartnerLlmAccountCommand,
) -> AttestedWorkerResult<PartnerLlmAccountProbe> {
    let credential = credential_for_job(partner_credentials, &command)?;
    let probe = account_probe
        .refresh_stored_partner_llm_account_usage(
            command.upstream_route.clone(),
            &credential,
            command.request_fingerprint.as_ref(),
        )
        .await;
    let mut credential_updated = false;
    if probe.account_tier_verified() {
        credential_updated |= partner_credentials
            .update_verified_account_tier(&credential.fence, probe.account_tier())?;
    }
    if probe.profile.organization_id.is_some()
        || probe.profile.organization_role.is_some()
        || probe.profile.rate_limit_tier.is_some()
    {
        credential_updated |= partner_credentials.update_account_profile_identity(
            &credential.fence,
            probe.profile.organization_id.as_deref(),
            probe.profile.organization_role.as_deref(),
            probe.profile.rate_limit_tier.as_deref(),
        )?;
    }
    if credential_updated
        && let Some(updated) = partner_credentials.get_for_maintenance(&credential.fence)
    {
        crate::infrastructure::compat_session::on_credential_updated(&updated);
    }
    if let Some(project_id) = probe.profile.project_id.as_deref() {
        partner_credentials.update_antigravity_project_id(&credential.fence, project_id)?;
    }
    let web_search_model_ids =
        crate::domain::credential::extract_web_search_model_ids(probe.capabilities_json.as_deref());
    let web_search_api_providers = crate::domain::credential::extract_web_search_api_providers(
        probe.capabilities_json.as_deref(),
    );
    if !web_search_model_ids.is_empty() || !web_search_api_providers.is_empty() {
        partner_credentials.update_antigravity_web_search_models(
            &credential.fence,
            &web_search_model_ids,
            &web_search_api_providers,
        )?;
    }
    report_probe(
        status_reporter,
        &command,
        &credential,
        &probe,
        0,
        OPERATION_TYPE_USAGE_REFRESH,
        false,
        partner_credentials.verified_tier_map_version(),
    )
    .await?;
    Ok(probe)
}

pub(crate) async fn account_benefits_job(
    partner_credentials: &dyn PartnerCredentialRepository,
    account_probe: &dyn PartnerLlmAccountProbePort,
    status_reporter: &dyn PartnerLlmAccountStatusReporter,
    command: ProbePartnerLlmAccountCommand,
    reset_scope: Option<&str>,
) -> AttestedWorkerResult<crate::ports::account_probe::AccountBenefitsReport> {
    let credential = credential_for_job(partner_credentials, &command)?;
    let mut report = account_probe
        .account_benefits(
            command.upstream_route.clone(),
            &credential,
            command.request_fingerprint.as_ref(),
            reset_scope.map(|scope| (command.request_id.as_str(), scope)),
        )
        .await?;
    if report
        .reset_result
        .as_ref()
        .is_some_and(|result| matches!(result.outcome.as_str(), "RESET" | "ALREADY_USED"))
    {
        let refreshed = tokio::time::timeout(
            std::time::Duration::from_millis(
                crate::domain::worker_runtime_policy::current()?
                    .document
                    .probe
                    .reset_usage_refresh_timeout_ms,
            ),
            refresh_partner_llm_account_usage_job(
                partner_credentials,
                account_probe,
                status_reporter,
                command,
            ),
        )
        .await;
        if let Some(result) = report.reset_result.as_mut() {
            result.quota_refreshed =
                refreshed.is_ok_and(|result| result.is_ok_and(|probe| probe.successful));
        }
    }
    Ok(report)
}

fn credential_for_job(
    partner_credentials: &dyn PartnerCredentialRepository,
    command: &ProbePartnerLlmAccountCommand,
) -> AttestedWorkerResult<StoredPartnerCredential> {
    if command.request_id.trim().is_empty()
        || command.llm_provider_code.trim().is_empty()
        || command.channel_id.trim().is_empty()
        || command.partner_llm_account_key.trim().is_empty()
        || command.fence.validate().is_err()
    {
        return Err(AttestedWorkerError::MissingPartnerLlmAccountMaintenanceFields);
    }
    let credential = partner_credentials
        .get_for_maintenance(&command.fence)
        .ok_or_else(
            || AttestedWorkerError::SelectedPartnerCredentialUnavailable {
                llm_provider_code: command.llm_provider_code.clone(),
                model: String::new(),
                partner_llm_account_key: command.partner_llm_account_key.clone(),
                realtime: false,
            },
        )?;
    if credential.llm_provider_code != command.llm_provider_code
        || credential.channel_id != command.channel_id
        || credential.partner_llm_account_key != command.partner_llm_account_key
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::AccountProbeCredentialIdentityMismatch,
            "validate account probe credential",
            "credential provider, channel, or account key does not match the probe request",
        ));
    }
    credential.require_fresh_access_token()?;
    Ok(credential)
}

async fn report_probe(
    status_reporter: &dyn PartnerLlmAccountStatusReporter,
    command: &ProbePartnerLlmAccountCommand,
    credential: &StoredPartnerCredential,
    probe: &PartnerLlmAccountProbe,
    probe_started_at_unix_millis: u64,
    operation_type: &'static str,
    include_probe_context: bool,
    tier_map_version: u64,
) -> AttestedWorkerResult<()> {
    status_reporter
        .report_partner_llm_account_status(PartnerLlmAccountStatusCommand {
            request_id: Some(command.request_id.clone()),
            llm_provider_id: credential.llm_provider_id.clone(),
            channel_id: command.channel_id.clone(),
            partner_llm_account_key: command.partner_llm_account_key.clone(),
            upstream_account_id: Some(credential.upstream_account_id.clone()),
            account_tier: probe
                .account_tier_verified()
                .then(|| probe.account_tier().to_string()),
            account_email: probe.account_email().map(str::to_string),
            subscription: probe.profile.subscription.clone(),
            successful: probe.successful,
            failure: probe.failure.clone(),
            quota_windows: probe.quota_windows.clone(),
            quota_windows_authoritative: probe.quota_windows_authoritative,
            success_scope: probe.success_scope,
            access_token_expires_at_unix: credential.access_token_expires_at_unix,
            credential_registration_id: credential.credential_registration_id().to_string(),
            binding_id: credential.binding_id().to_string(),
            runtime_config_revision: Some(credential.runtime_config_revision()),
            attested_worker_generation: credential.attested_worker_generation(),
            token_revision: credential.token_revision(),
            tier_map_version,
            operation_type: Some(operation_type.to_string()),
            model: None,
            capabilities_json: probe.capabilities_json.clone(),
            route_observation: probe.route_observation.clone(),
            probe_started_at_unix_millis: include_probe_context
                .then_some(probe_started_at_unix_millis),
            upstream_route_config_revision: include_probe_context
                .then_some(command.upstream_route_config_revision),
            route_latency_millis: include_probe_context
                .then_some(probe.route_latency_millis)
                .flatten(),
            connection_metrics: include_probe_context
                .then(|| probe.connection_metrics.clone())
                .flatten(),
        })
        .await
}
