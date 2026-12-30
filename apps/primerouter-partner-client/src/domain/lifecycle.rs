use std::collections::HashSet;

use crate::domain::account_command::{
    AccountCommandPhase, AccountCommandType, AccountCommandView, AccountRecovery,
};
use crate::domain::error::{PartnerClientError, PartnerClientResult};
use crate::domain::oauth_account::{LocalAccountIntent, OAuthAccountView};
use crate::domain::option_text::first_non_empty;
use crate::domain::partner_llm_account::{
    LifecycleRowIntent, LifecycleSummaryPhase, PartnerAccountActions,
    PartnerAccountAuthorizationProjection, PartnerAccountAuthorizationState,
    PartnerAccountAvailabilityProjection, PartnerAccountAvailabilityState,
    PartnerAccountConcurrencyProjection, PartnerAccountCredentialProjection,
    PartnerAccountCredentialState, PartnerAccountDeploymentProjection,
    PartnerAccountDeploymentState, PartnerAccountLifecycleSummary, PartnerAccountMaintenanceOwner,
    PartnerAccountQuotaProjection, PartnerAccountQuotaState, PartnerAccountRateLimitProjection,
    PartnerAccountRegistrationProjection, PartnerAccountRegistrationState,
    PartnerAccountWorkerRuntimeProjection, PartnerAccountWorkerRuntimeState,
    PartnerCredentialBindingStatus, PartnerLlmAccountLifecycleView, PartnerLlmAccountResponse,
    PartnerLlmAccountServingState, ServingReasonDimension,
};
use primerouter_core::account::AccountPurpose;
use primerouter_trust::PartnerCredentialAuthMode;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum PartnerAccountLifecycleCode {
    LocalOnly,
    Deleting,
    UserActionRequired,
    CommandBlocked,
    DeploymentPending,
    Ready,
    ServingBlocked,
    ServingPending,
}

impl PartnerAccountLifecycleCode {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::LocalOnly => "PARTNER_ACCOUNT_LOCAL_ONLY",
            Self::Deleting => "PARTNER_ACCOUNT_DELETING",
            Self::UserActionRequired => "PARTNER_ACCOUNT_USER_ACTION_REQUIRED",
            Self::CommandBlocked => "PARTNER_ACCOUNT_COMMAND_BLOCKED",
            Self::DeploymentPending => "PARTNER_ACCOUNT_DEPLOYMENT_PENDING",
            Self::Ready => "PARTNER_ACCOUNT_READY",
            Self::ServingBlocked => "PARTNER_ACCOUNT_SERVING_BLOCKED",
            Self::ServingPending => "PARTNER_ACCOUNT_SERVING_PENDING",
        }
    }
}

pub fn merge_partner_llm_account_lifecycle(
    current_partner_instance_id: &str,
    now_unix: u64,
    local_accounts: Vec<OAuthAccountView>,
    remote_accounts: Vec<PartnerLlmAccountResponse>,
) -> PartnerClientResult<Vec<PartnerLlmAccountLifecycleView>> {
    let mut consumed_remote = HashSet::new();
    let mut rows = Vec::new();

    for local in local_accounts {
        let remote_index =
            local
                .credential_registration_id
                .as_deref()
                .and_then(|registration_id| {
                    remote_accounts
                        .iter()
                        .enumerate()
                        .find_map(|(index, remote)| {
                            (!consumed_remote.contains(&index)
                                && remote.credential_registration_id == registration_id)
                                .then_some(index)
                        })
                });
        let remote = remote_index.map(|index| {
            consumed_remote.insert(index);
            remote_accounts[index].clone()
        });
        rows.push(build_row(
            current_partner_instance_id,
            now_unix,
            Some(local),
            remote,
        )?);
    }

    for (index, remote) in remote_accounts.into_iter().enumerate() {
        if consumed_remote.contains(&index) {
            continue;
        }
        rows.push(build_row(
            current_partner_instance_id,
            now_unix,
            None,
            Some(remote),
        )?);
    }

    rows.sort_by(|left, right| {
        lifecycle_updated_at(right)
            .cmp(&lifecycle_updated_at(left))
            .then_with(|| left.display_name.cmp(&right.display_name))
    });
    Ok(rows)
}

fn build_row(
    current_partner_instance_id: &str,
    now_unix: u64,
    local: Option<OAuthAccountView>,
    remote: Option<PartnerLlmAccountResponse>,
) -> PartnerClientResult<PartnerLlmAccountLifecycleView> {
    let provider = first_non_empty([
        local.as_ref().map(|value| value.llm_provider_code.as_str()),
        remote
            .as_ref()
            .map(|value| value.llm_provider_code.as_str()),
    ])
    .ok_or_else(|| {
        PartnerClientError::new(
            crate::domain::error::PartnerClientApiStatus::CredentialLifecycleProviderCodeMissing,
            "LLM provider code is missing from account lifecycle data",
        )
    })?
    .to_string();
    let channel_id = remote.as_ref().map(|value| value.channel_id.clone());
    let channel_code = first_non_empty([
        local
            .as_ref()
            .and_then(|value| value.channel_code.as_deref()),
        remote.as_ref().map(|value| value.channel_code.as_str()),
    ])
    .map(str::to_string);
    let upstream_account_id = first_non_empty([
        local
            .as_ref()
            .map(|value| value.upstream_account_id.as_str()),
        remote
            .as_ref()
            .map(|value| value.upstream_account_id.as_str()),
    ])
    .map(str::to_string);
    let lifecycle_key = local
        .as_ref()
        .map(|value| value.local_account_id.clone())
        .or_else(|| {
            remote
                .as_ref()
                .map(|value| value.credential_registration_id.clone())
        })
        .ok_or_else(|| {
            PartnerClientError::new(
                crate::domain::error::PartnerClientApiStatus::RelayResponsePayloadInvalid,
                "account lifecycle row does not contain a stable identity",
            )
        })?;
    let email = first_non_empty([
        local.as_ref().and_then(|value| value.email.as_deref()),
        remote
            .as_ref()
            .and_then(|value| value.account_email.as_deref()),
    ]);
    let preferred_label = first_non_empty([
        local
            .as_ref()
            .map(|value| value.label.as_str())
            .filter(|label| !label.starts_with("arn:aws:") || email.is_none()),
        remote
            .as_ref()
            .map(|value| value.account_display_name.as_str())
            .filter(|label| !label.starts_with("arn:aws:") || email.is_none()),
    ]);
    let display_name = first_non_empty([
        preferred_label,
        email,
        local.as_ref().map(|value| value.label.as_str()),
        remote
            .as_ref()
            .map(|value| value.account_display_name.as_str()),
    ])
    .map(str::to_string)
    .unwrap_or_else(|| format!("{provider} account"));
    let intent = local
        .as_ref()
        .map(|value| LifecycleRowIntent::from(value.desired_intent))
        .unwrap_or(LifecycleRowIntent::RemoteOnly);
    let remote_facts_current = match (local.as_ref(), remote.as_ref()) {
        (Some(local), Some(remote)) => {
            credential_registration_matches(local, remote)
                && local.runtime_config_revision == remote.runtime_config_revision
                && local.runtime_config_revision_id == remote.runtime_config_revision_id
                && local.token_revision == remote.token_revision
        }
        (None, Some(_)) => true,
        _ => false,
    };
    let credential = credential_projection(local.as_ref(), now_unix);
    let registration = registration_projection(local.as_ref(), remote.as_ref());
    let maintenance_owner = if remote.as_ref().is_some_and(|value| {
        !current_partner_instance_id.is_empty()
            && !value
                .partner_instance_id
                .eq_ignore_ascii_case(current_partner_instance_id)
    }) {
        PartnerAccountMaintenanceOwner::OtherClient
    } else {
        PartnerAccountMaintenanceOwner::ThisClient
    };
    // A former Client's local revision cannot override the active owner's binding.
    let deployment_local = local
        .as_ref()
        .filter(|_| maintenance_owner == PartnerAccountMaintenanceOwner::ThisClient);
    let mut deployment = deployment_projection(deployment_local, remote.as_ref());
    if maintenance_owner == PartnerAccountMaintenanceOwner::ThisClient
        && ((!remote_facts_current && local.is_some() && remote.is_some())
            || !deployment_target_matches(local.as_ref(), remote.as_ref()))
    {
        deployment.state = PartnerAccountDeploymentState::Stale;
    }
    // Relay describes the deployed credential, even while this Client has a different
    // local target. Revision equality is synchronization evidence, not a fact filter.
    let authorization = authorization_projection(remote.as_ref());
    let quota = quota_projection(remote.as_ref());
    let rate_limit = rate_limit_projection(remote.as_ref());
    let concurrency = concurrency_projection(remote.as_ref());
    let worker_runtime = worker_runtime_projection(remote.as_ref());
    let availability = availability_projection(remote.as_ref());
    let local_target_superseded = local
        .as_ref()
        .zip(remote.as_ref())
        .is_some_and(|(local, remote)| local_target_is_superseded(local, remote));
    let takeover_pending = local.as_ref().is_some_and(|local| local.takeover_pending);
    let local_credential_relevant =
        (maintenance_owner == PartnerAccountMaintenanceOwner::ThisClient || takeover_pending)
            && local.is_some()
            && !local_target_superseded;
    let replacement_pending = local_credential_relevant
        && local
            .as_ref()
            .zip(remote.as_ref())
            .is_some_and(|(local, remote)| local.token_revision > remote.token_revision);
    let remote_maintained = (maintenance_owner == PartnerAccountMaintenanceOwner::OtherClient
        && !takeover_pending)
        || local_target_superseded;
    let summary_deployment = if remote_maintained {
        deployment_projection(None, remote.as_ref())
    } else {
        deployment.clone()
    };
    let summary_intent = if remote_maintained && intent != LifecycleRowIntent::DeleteRequested {
        LifecycleRowIntent::RemoteOnly
    } else {
        intent
    };
    let summary = summary_projection(
        summary_intent,
        &credential,
        &registration,
        &summary_deployment,
        remote.as_ref(),
        local_credential_relevant,
        replacement_pending,
    );
    let mut row = PartnerLlmAccountLifecycleView {
        lifecycle_key,
        display_name,
        llm_provider_code: provider,
        channel_id,
        channel_code,
        upstream_account_id,
        remote_facts_current,
        maintenance_owner,
        intent,
        credential,
        registration,
        deployment,
        authorization,
        quota,
        rate_limit,
        concurrency,
        worker_runtime,
        availability,
        summary,
        actions: PartnerAccountActions::default(),
        local,
        remote,
        account_command: None,
    };
    refresh_account_actions(&mut row);
    Ok(row)
}

pub fn attach_account_commands(
    rows: &mut [PartnerLlmAccountLifecycleView],
    commands: &[AccountCommandView],
) {
    for row in rows {
        let matching =
            commands
                .iter()
                .filter(|command| {
                    if command.command_type == AccountCommandType::SyncConfiguration {
                        return row.remote.as_ref().is_some_and(|remote| {
                            command.credential_registration_id.as_deref()
                                == Some(remote.credential_registration_id.as_str())
                        });
                    }
                    if let Some(local) = row.local.as_ref() {
                        let same_account =
                            command.account_key.as_deref() == Some(local.account_key.as_str())
                                || command.credential_registration_id.as_deref().is_some_and(
                                    |id| local.credential_registration_id.as_deref() == Some(id),
                                );
                        return same_account
                            && command
                                .runtime_config_revision_id
                                .as_deref()
                                .is_none_or(|id| id == local.runtime_config_revision_id)
                            && command
                                .token_revision
                                .is_none_or(|revision| revision == local.token_revision);
                    }
                    row.remote.as_ref().is_some_and(|remote| {
                        command.credential_registration_id.as_deref()
                            == Some(remote.credential_registration_id.as_str())
                    })
                })
                .collect::<Vec<_>>();
        let account_command = matching
            .into_iter()
            .filter(|command| account_command_is_relevant(row, command))
            .min_by_key(|command| account_command_display_priority(row, command))
            .cloned();
        row.account_command = account_command;
        apply_account_command_summary(row);
        refresh_account_actions(row);
    }
}

fn apply_account_command_summary(row: &mut PartnerLlmAccountLifecycleView) {
    if row.summary.phase == LifecycleSummaryPhase::LocalOnly {
        return;
    }
    let Some(command) = row.account_command.as_ref() else {
        return;
    };
    if row.summary.phase == LifecycleSummaryPhase::Deleting
        && !(command.command_type == AccountCommandType::DeleteAccount
            && command.phase == AccountCommandPhase::Terminal)
    {
        return;
    }
    let command_user_action = user_action_recovery(command.recovery);
    if row.summary.user_action_required
        && (!command_user_action
            || recovery_priority(row.summary.recovery) <= recovery_priority(command.recovery))
    {
        return;
    }
    if let Some(failure) = command
        .operation_history
        .attempts
        .iter()
        .find(|attempt| {
            Some(&attempt.attempt_id)
                == command
                    .operation_history
                    .current_failure_attempt_id
                    .as_ref()
        })
        .and_then(|attempt| attempt.failure.as_ref())
    {
        row.summary.message = Some(failure.identity.message().to_string());
    }
    row.summary.recovery = command.recovery;
    let user_action_required = command_user_action;
    row.summary.user_action_required = user_action_required;
    match command.phase {
        AccountCommandPhase::Terminal if user_action_required => {
            row.summary.phase = LifecycleSummaryPhase::ActionRequired;
            row.summary.code = PartnerAccountLifecycleCode::UserActionRequired
                .as_str()
                .to_string();
        }
        AccountCommandPhase::Terminal => {
            row.summary.phase = LifecycleSummaryPhase::Blocked;
            row.summary.code = PartnerAccountLifecycleCode::CommandBlocked
                .as_str()
                .to_string();
        }
        AccountCommandPhase::Queued
        | AccountCommandPhase::Running
        | AccountCommandPhase::Waiting
            if user_action_required =>
        {
            row.summary.phase = LifecycleSummaryPhase::ActionRequired;
            row.summary.code = PartnerAccountLifecycleCode::UserActionRequired
                .as_str()
                .to_string();
        }
        AccountCommandPhase::Queued
        | AccountCommandPhase::Running
        | AccountCommandPhase::Waiting => {
            row.summary.phase = LifecycleSummaryPhase::Pending;
            row.summary.code = PartnerAccountLifecycleCode::DeploymentPending
                .as_str()
                .to_string();
        }
        AccountCommandPhase::Succeeded
        | AccountCommandPhase::Superseded
        | AccountCommandPhase::Cancelled => {}
    }
}

fn account_command_is_relevant(
    row: &PartnerLlmAccountLifecycleView,
    command: &AccountCommandView,
) -> bool {
    match command.command_type {
        AccountCommandType::DeleteAccount => {
            row.summary.phase == LifecycleSummaryPhase::Deleting
                || (row.local.is_none() && row.remote.is_some())
        }
        AccountCommandType::EnsureDeployed => {
            row.intent == LifecycleRowIntent::Active
                && !row
                    .local
                    .as_ref()
                    .zip(row.remote.as_ref())
                    .is_some_and(|(local, remote)| local_target_is_superseded(local, remote))
                && (row.maintenance_owner == PartnerAccountMaintenanceOwner::ThisClient
                    || row
                        .local
                        .as_ref()
                        .is_some_and(|local| local.takeover_pending))
                && !account_deployment_is_current(row)
        }
        // Routing/profile intent belongs to the registration, not a local token revision.
        AccountCommandType::SyncConfiguration => row.remote.is_some(),
        AccountCommandType::TeeRollout => {
            row.intent == LifecycleRowIntent::Active
                && row.maintenance_owner == PartnerAccountMaintenanceOwner::ThisClient
                && (command.phase != AccountCommandPhase::Terminal
                    || !account_deployment_is_current(row))
        }
    }
}

fn credential_projection(
    local: Option<&OAuthAccountView>,
    now_unix: u64,
) -> PartnerAccountCredentialProjection {
    let state = match local {
        None => PartnerAccountCredentialState::Absent,
        Some(local) if local.oauth_refresh_due(now_unix) && !local.refresh_token_present => {
            PartnerAccountCredentialState::ReauthorizationRequired
        }
        Some(_) => PartnerAccountCredentialState::Present,
    };
    PartnerAccountCredentialProjection {
        state,
        kind: local.map(|value| value.credential_kind),
        runtime_config_revision: local.map(|value| value.runtime_config_revision),
        runtime_config_revision_id: local.map(|value| value.runtime_config_revision_id.clone()),
        token_revision: local.map(|value| value.token_revision),
    }
}

fn authorization_projection(
    remote: Option<&PartnerLlmAccountResponse>,
) -> PartnerAccountAuthorizationProjection {
    let reasons = serving_reasons(remote, &[ServingReasonDimension::Authorization]);
    let state = remote
        .map(|value| value.status_snapshot.auth_status)
        .unwrap_or(PartnerAccountAuthorizationState::PendingCheck);
    let reason_code = reasons.first().map(|reason| reason.code.clone());
    PartnerAccountAuthorizationProjection {
        state,
        observed_at: remote.and_then(|value| value.status_snapshot.last_observed_at.clone()),
        reason_code,
        reasons,
    }
}

fn quota_projection(remote: Option<&PartnerLlmAccountResponse>) -> PartnerAccountQuotaProjection {
    PartnerAccountQuotaProjection {
        state: remote
            .map(|value| value.status_snapshot.quota_status)
            .unwrap_or(PartnerAccountQuotaState::PendingCheck),
        observed_at: remote.and_then(|value| value.status_snapshot.last_observed_at.clone()),
        reasons: serving_reasons(remote, &[ServingReasonDimension::Quota]),
    }
}

fn rate_limit_projection(
    remote: Option<&PartnerLlmAccountResponse>,
) -> PartnerAccountRateLimitProjection {
    PartnerAccountRateLimitProjection {
        state: remote
            .map(|value| value.status_snapshot.rate_limit_status)
            .unwrap_or(
                crate::domain::partner_llm_account::PartnerAccountRateLimitState::PendingCheck,
            ),
        observed_at: remote.and_then(|value| value.status_snapshot.last_observed_at.clone()),
        reasons: serving_reasons(remote, &[ServingReasonDimension::RateLimit]),
    }
}

fn concurrency_projection(
    remote: Option<&PartnerLlmAccountResponse>,
) -> PartnerAccountConcurrencyProjection {
    PartnerAccountConcurrencyProjection {
        state: remote
            .map(|value| value.status_snapshot.concurrency_status)
            .unwrap_or(
                crate::domain::partner_llm_account::PartnerAccountConcurrencyState::PendingCheck,
            ),
        observed_at: remote.and_then(|value| value.status_snapshot.last_observed_at.clone()),
        reasons: serving_reasons(remote, &[ServingReasonDimension::Concurrency]),
    }
}

fn worker_runtime_projection(
    remote: Option<&PartnerLlmAccountResponse>,
) -> PartnerAccountWorkerRuntimeProjection {
    PartnerAccountWorkerRuntimeProjection {
        state: remote
            .and_then(|value| {
                value
                    .worker_runtime_status
                    .map(PartnerAccountWorkerRuntimeState::from)
            })
            .unwrap_or(PartnerAccountWorkerRuntimeState::Unobserved),
        generation: remote.and_then(|value| value.worker_runtime_generation),
        reasons: serving_reasons(remote, &[ServingReasonDimension::WorkerRuntime]),
    }
}

fn availability_projection(
    remote: Option<&PartnerLlmAccountResponse>,
) -> PartnerAccountAvailabilityProjection {
    match remote {
        Some(remote) => PartnerAccountAvailabilityProjection {
            state: PartnerAccountAvailabilityState::from(remote.serving.state),
            effective: remote.serving.routing_effective,
            evaluated_at: Some(remote.serving.evaluated_at.clone()),
        },
        None => PartnerAccountAvailabilityProjection {
            state: PartnerAccountAvailabilityState::Unregistered,
            effective: false,
            evaluated_at: None,
        },
    }
}

fn serving_reasons(
    remote: Option<&PartnerLlmAccountResponse>,
    dimensions: &[ServingReasonDimension],
) -> Vec<crate::domain::partner_llm_account::PartnerLlmAccountServingReasonResponse> {
    let Some(remote) = remote else {
        return Vec::new();
    };
    remote
        .serving
        .blockers
        .iter()
        .chain(remote.serving.warnings.iter())
        .filter(|reason| dimensions.contains(&reason.dimension))
        .cloned()
        .collect()
}

fn registration_projection(
    local: Option<&OAuthAccountView>,
    remote: Option<&PartnerLlmAccountResponse>,
) -> PartnerAccountRegistrationProjection {
    PartnerAccountRegistrationProjection {
        state: remote
            .map(|value| value.registration_status)
            .unwrap_or(PartnerAccountRegistrationState::Unregistered),
        credential_registration_id: remote
            .map(|value| value.credential_registration_id.clone())
            .or_else(|| local.and_then(|value| value.credential_registration_id.clone())),
        runtime_config_revision: remote
            .map(|value| value.runtime_config_revision)
            .or_else(|| local.map(|value| value.runtime_config_revision)),
    }
}

fn deployment_projection(
    local: Option<&OAuthAccountView>,
    remote: Option<&PartnerLlmAccountResponse>,
) -> PartnerAccountDeploymentProjection {
    let state =
        if local.is_some_and(|value| value.desired_intent == LocalAccountIntent::LocalOnly) {
            PartnerAccountDeploymentState::NotRequested
        } else {
            match remote {
                Some(remote) => remote
                    .binding_status
                    .map(PartnerAccountDeploymentState::from)
                    .unwrap_or(PartnerAccountDeploymentState::Missing),
                None => PartnerAccountDeploymentState::NotRequested,
            }
        };
    PartnerAccountDeploymentProjection {
        state,
        binding_id: remote.and_then(|value| value.active_binding_id.clone()),
        attested_worker_generation: remote.and_then(|value| value.attested_worker_generation),
        reasons: serving_reasons(remote, &[ServingReasonDimension::WorkerBinding]),
    }
}

fn summary_projection(
    intent: LifecycleRowIntent,
    credential: &PartnerAccountCredentialProjection,
    registration: &PartnerAccountRegistrationProjection,
    deployment: &PartnerAccountDeploymentProjection,
    remote: Option<&PartnerLlmAccountResponse>,
    local_credential_relevant: bool,
    replacement_pending: bool,
) -> PartnerAccountLifecycleSummary {
    let remote_reason = remote.and_then(|value| value.serving.primary_reason.as_ref());
    let remote_action = remote.and_then(|value| {
        let mut selected = None;
        for reason in &value.serving.blockers {
            let Some(evidence) = reason.evidence.as_ref() else {
                continue;
            };
            let recovery = evidence.recovery.to_account_recovery();
            if recovery == AccountRecovery::None
                || (replacement_pending && recovery == AccountRecovery::Reauthorize)
            {
                continue;
            }
            if selected
                .is_none_or(|(_, current)| recovery_priority(recovery) < recovery_priority(current))
            {
                selected = Some((reason, recovery));
            }
        }
        selected
    });
    let remote_recovery = remote_action
        .map(|(_, recovery)| recovery)
        .unwrap_or(AccountRecovery::None);
    let deleting = intent == LifecycleRowIntent::DeleteRequested
        || matches!(
            registration.state,
            PartnerAccountRegistrationState::DeletePending
                | PartnerAccountRegistrationState::Deleted
        );
    let recovery = if deleting {
        AccountRecovery::None
    } else if local_credential_relevant
        && credential.state == PartnerAccountCredentialState::ReauthorizationRequired
    {
        AccountRecovery::Reauthorize
    } else {
        remote_recovery
    };
    let user_action_required = user_action_recovery(recovery);
    let (phase, code) = if intent == LifecycleRowIntent::LocalOnly {
        (
            LifecycleSummaryPhase::LocalOnly,
            PartnerAccountLifecycleCode::LocalOnly,
        )
    } else if deleting {
        (
            LifecycleSummaryPhase::Deleting,
            PartnerAccountLifecycleCode::Deleting,
        )
    } else if user_action_required {
        (
            LifecycleSummaryPhase::ActionRequired,
            PartnerAccountLifecycleCode::UserActionRequired,
        )
    } else if registration.state == PartnerAccountRegistrationState::Unregistered
        || deployment.state != PartnerAccountDeploymentState::Loaded
    {
        (
            LifecycleSummaryPhase::Pending,
            PartnerAccountLifecycleCode::DeploymentPending,
        )
    } else if remote
        .is_some_and(|value| value.serving.state == PartnerLlmAccountServingState::Ready)
    {
        (
            LifecycleSummaryPhase::Ready,
            PartnerAccountLifecycleCode::Ready,
        )
    } else if remote
        .is_some_and(|value| value.serving.state == PartnerLlmAccountServingState::Blocked)
    {
        (
            LifecycleSummaryPhase::Blocked,
            PartnerAccountLifecycleCode::ServingBlocked,
        )
    } else {
        (
            LifecycleSummaryPhase::Pending,
            PartnerAccountLifecycleCode::ServingPending,
        )
    };
    PartnerAccountLifecycleSummary {
        phase,
        code: code.as_str().to_string(),
        message: remote_action
            .map(|(reason, _)| reason)
            .or(remote_reason)
            .and_then(|reason| {
                reason
                    .evidence
                    .as_ref()
                    .and_then(|evidence| evidence.message.clone())
            }),
        recovery,
        user_action_required,
    }
}

fn refresh_account_actions(row: &mut PartnerLlmAccountLifecycleView) {
    let running_command = row
        .account_command
        .as_ref()
        .is_some_and(|command| command.phase == AccountCommandPhase::Running);
    let deleting = row.intent == LifecycleRowIntent::DeleteRequested
        || row.summary.phase == LifecycleSummaryPhase::Deleting
        || matches!(
            row.registration.state,
            PartnerAccountRegistrationState::DeletePending
                | PartnerAccountRegistrationState::Deleted
        );
    let failed_delete = row.account_command.as_ref().is_some_and(|command| {
        command.command_type == AccountCommandType::DeleteAccount
            && command.phase == AccountCommandPhase::Terminal
    });
    let has_local = row.local.is_some();
    let has_remote = row.remote.is_some();
    let worker_deployment_enabled = row
        .remote
        .as_ref()
        .is_none_or(|remote| remote.worker_deployment_enabled);
    let upload_busy = row.account_command.as_ref().is_some_and(|command| {
        matches!(
            command.command_type,
            AccountCommandType::EnsureDeployed | AccountCommandType::TeeRollout
        ) && matches!(
            command.phase,
            AccountCommandPhase::Queued | AccountCommandPhase::Running
        )
    });
    let uploadable_deployment = row.intent == LifecycleRowIntent::Active
        && matches!(
            row.registration.state,
            PartnerAccountRegistrationState::Active | PartnerAccountRegistrationState::Unregistered
        )
        && (!matches!(
            row.deployment.state,
            PartnerAccountDeploymentState::Loaded | PartnerAccountDeploymentState::DeletePending
        ) || !worker_deployment_enabled
            || row
                .account_command
                .as_ref()
                .is_some_and(|command| command.command_type == AccountCommandType::TeeRollout));
    let can_upload = !deleting
        && !upload_busy
        && row.local.as_ref().is_some_and(|local| {
            let staged_takeover = local.takeover_pending
                && row.remote.as_ref().is_some_and(|remote| {
                    remote.runtime_config_revision.checked_add(1)
                        == Some(local.runtime_config_revision)
                        && remote.token_revision < local.token_revision
                });
            let local_candidate = row.maintenance_owner
                == PartnerAccountMaintenanceOwner::ThisClient
                && row
                    .remote
                    .as_ref()
                    .is_none_or(|remote| !local_target_is_superseded(local, remote))
                && ((row.intent == LifecycleRowIntent::LocalOnly && !has_remote)
                    || uploadable_deployment);
            staged_takeover || local_candidate
        });
    let byok_account = row
        .remote
        .as_ref()
        .is_some_and(|account| account.account_purpose == AccountPurpose::Byok);
    let loaded_online = has_remote
        && (byok_account || row.maintenance_owner == PartnerAccountMaintenanceOwner::ThisClient)
        && row.remote.as_ref().is_some_and(|remote| {
            remote.binding_status == Some(PartnerCredentialBindingStatus::Loaded)
        })
        && row.worker_runtime.state == PartnerAccountWorkerRuntimeState::Online;
    let standard_account = row
        .remote
        .as_ref()
        .map(|account| account.account_purpose)
        .or_else(|| row.local.as_ref().map(|account| account.account_purpose))
        != Some(AccountPurpose::Moderation);

    row.actions = PartnerAccountActions {
        refresh_token: has_local
            && worker_deployment_enabled
            && !deleting
            && !upload_busy
            && !(loaded_online
                && row.authorization.state == PartnerAccountAuthorizationState::Refreshing)
            && row.maintenance_owner == PartnerAccountMaintenanceOwner::ThisClient
            && row.local.as_ref().is_some_and(|local| {
                let auth_mode = local
                    .auth_mode
                    .as_deref()
                    .and_then(PartnerCredentialAuthMode::from_wire_name);
                local.refresh_owner == primerouter_trust::PartnerCredentialRefreshOwner::Worker
                    && matches!(
                        auth_mode,
                        Some(
                            PartnerCredentialAuthMode::Codex
                                | PartnerCredentialAuthMode::ClaudeOAuth
                                | PartnerCredentialAuthMode::AntigravityOAuth
                                | PartnerCredentialAuthMode::KiroCpaOAuth
                        )
                    )
                    && local.refresh_token_present
                    && row
                        .remote
                        .as_ref()
                        .is_none_or(|remote| !local_target_is_superseded(local, remote))
            }),
        upload: can_upload,
        unload: !byok_account
            && !deleting
            && worker_deployment_enabled
            && row.remote.as_ref().is_some_and(|remote| {
                remote.registration_status == PartnerAccountRegistrationState::Active
                    && remote.binding_status == Some(PartnerCredentialBindingStatus::Loaded)
            }),
        replace_credential: !byok_account
            && (has_local || has_remote)
            && !deleting
            && (!has_local
                || row.maintenance_owner == PartnerAccountMaintenanceOwner::OtherClient
                || row.local.as_ref().map(|a| a.refresh_owner)
                    != Some(primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient)),
        edit: has_remote && !deleting,
        update_routing: has_remote && standard_account && !deleting,
        configure_private_spaces: has_remote && standard_account && !byok_account && !deleting,
        configure_egress: has_local
            && !deleting
            && row.maintenance_owner == PartnerAccountMaintenanceOwner::ThisClient,
        test_connection: loaded_online && !deleting,
        recheck: loaded_online && standard_account && !deleting,
        refresh_usage: loaded_online
            && standard_account
            && !deleting
            && row.remote.as_ref().is_some_and(|account| {
                matches!(
                    account.credential_auth_mode,
                    PartnerCredentialAuthMode::Codex
                        | PartnerCredentialAuthMode::CodexPat
                        | PartnerCredentialAuthMode::ClaudeOAuth
                        | PartnerCredentialAuthMode::AntigravityOAuth
                        | PartnerCredentialAuthMode::KiroCpaOAuth
                )
            }),
        view_model_capabilities: has_remote,
        view_errors: has_local || has_remote,
        delete: (has_local || has_remote) && !running_command && (!deleting || failed_delete),
    };
}

fn recovery_priority(value: AccountRecovery) -> u8 {
    match value {
        AccountRecovery::Reauthorize => 0,
        AccountRecovery::ReplaceCredential => 1,
        AccountRecovery::PartnerAuthentication => 2,
        AccountRecovery::ClientUpdate => 3,
        AccountRecovery::OperatorIntervention => 4,
        AccountRecovery::RuntimeSession | AccountRecovery::WorkerOnline => 5,
        AccountRecovery::PolicyChange => 6,
        AccountRecovery::None
        | AccountRecovery::Timer
        | AccountRecovery::RelayReconciliation => 7,
    }
}

fn user_action_recovery(value: AccountRecovery) -> bool {
    matches!(
        value,
        AccountRecovery::PartnerAuthentication
            | AccountRecovery::Reauthorize
            | AccountRecovery::ReplaceCredential
            | AccountRecovery::ClientUpdate
            | AccountRecovery::OperatorIntervention
    )
}

/// A stale local target must not rotate or re-upload an authoritative newer credential.
pub(crate) fn local_target_is_superseded(
    local: &OAuthAccountView,
    remote: &PartnerLlmAccountResponse,
) -> bool {
    remote.token_revision > local.token_revision
        || (remote.token_revision == local.token_revision
            && (remote.runtime_config_revision > local.runtime_config_revision
                || (remote.runtime_config_revision == local.runtime_config_revision
                    && remote.runtime_config_revision_id != local.runtime_config_revision_id)))
}

pub fn binding_needs_upload(
    current_partner_instance_id: &str,
    local: &OAuthAccountView,
    remote: &PartnerLlmAccountResponse,
) -> bool {
    if local.desired_intent != LocalAccountIntent::Active
        || !remote.worker_deployment_enabled
        || remote.registration_status != PartnerAccountRegistrationState::Active
        || !remote
            .partner_instance_id
            .eq_ignore_ascii_case(current_partner_instance_id)
        || credential_authorization_blocks_upload(local.token_revision, remote)
        || local_target_is_superseded(local, remote)
    {
        return false;
    }
    matches!(remote.worker_runtime_status,
        Some(crate::domain::partner_llm_account::PartnerLlmAccountWorkerRuntimeStatus::Offline
            | crate::domain::partner_llm_account::PartnerLlmAccountWorkerRuntimeStatus::GenerationStale))
        || remote.binding_status != Some(PartnerCredentialBindingStatus::Loaded)
        || local.credential_registration_id.as_deref()
            != Some(remote.credential_registration_id.as_str())
        || remote.runtime_config_revision != local.runtime_config_revision
        || remote.runtime_config_revision_id != local.runtime_config_revision_id
        || remote.token_revision != local.token_revision
        || !deployment_target_matches(Some(local), Some(remote))
        || remote.active_binding_id.is_none()
        || remote.attested_worker_generation.is_none()
}

fn deployment_target_matches(
    local: Option<&OAuthAccountView>,
    remote: Option<&PartnerLlmAccountResponse>,
) -> bool {
    match (local, remote) {
        (Some(local), Some(remote)) if local.account_purpose == AccountPurpose::Moderation => local
            .target_worker_name
            .as_deref()
            .is_some_and(|target| Some(target) == remote.worker_name.as_deref()),
        _ => true,
    }
}

fn account_command_display_priority(
    row: &PartnerLlmAccountLifecycleView,
    command: &AccountCommandView,
) -> (u8, u8, u64) {
    let type_priority = if row.summary.phase == LifecycleSummaryPhase::Deleting {
        match command.command_type {
            AccountCommandType::DeleteAccount => 0,
            AccountCommandType::EnsureDeployed => 1,
            AccountCommandType::SyncConfiguration => 2,
            AccountCommandType::TeeRollout => 3,
        }
    } else if !account_deployment_is_current(row) {
        match command.command_type {
            AccountCommandType::EnsureDeployed => 0,
            AccountCommandType::SyncConfiguration => 1,
            AccountCommandType::TeeRollout => 2,
            AccountCommandType::DeleteAccount => 3,
        }
    } else {
        match command.command_type {
            AccountCommandType::SyncConfiguration => 0,
            AccountCommandType::TeeRollout => 1,
            AccountCommandType::EnsureDeployed => 2,
            AccountCommandType::DeleteAccount => 3,
        }
    };
    let phase_priority = match command.phase {
        AccountCommandPhase::Terminal => 0,
        AccountCommandPhase::Waiting => 1,
        AccountCommandPhase::Running => 2,
        AccountCommandPhase::Queued => 3,
        AccountCommandPhase::Succeeded
        | AccountCommandPhase::Superseded
        | AccountCommandPhase::Cancelled => 4,
    };
    (type_priority, phase_priority, u64::MAX - command.created_at)
}

fn account_deployment_is_current(row: &PartnerLlmAccountLifecycleView) -> bool {
    row.remote_facts_current
        && row.registration.state == PartnerAccountRegistrationState::Active
        && row.deployment.state == PartnerAccountDeploymentState::Loaded
}

pub fn credential_registration_matches(
    local: &OAuthAccountView,
    remote: &PartnerLlmAccountResponse,
) -> bool {
    local.credential_registration_id.as_deref() == Some(remote.credential_registration_id.as_str())
}

pub(crate) fn credential_authorization_blocks_upload(
    local_token_revision: u64,
    remote: &PartnerLlmAccountResponse,
) -> bool {
    local_token_revision == remote.token_revision
        && matches!(
            remote.status_snapshot.auth_status,
            PartnerAccountAuthorizationState::Refreshing
                | PartnerAccountAuthorizationState::AccessBlocked
                | PartnerAccountAuthorizationState::AuthError
        )
}

fn lifecycle_updated_at(row: &PartnerLlmAccountLifecycleView) -> i64 {
    let remote = row
        .remote
        .as_ref()
        .map(|value| parse_timestamp_millis(&value.updated_at))
        .unwrap_or(0);
    if remote > 0 {
        return remote;
    }
    row.local
        .as_ref()
        .and_then(|value| i64::try_from(value.updated_at_unix).ok())
        .and_then(|seconds| seconds.checked_mul(1000))
        .unwrap_or(0)
}

fn parse_timestamp_millis(raw: &str) -> i64 {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return 0;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        return dt.timestamp_millis();
    }
    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S%.f")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S%.f"))
    {
        return naive.and_utc().timestamp_millis();
    }
    if let Ok(numeric) = trimmed.parse::<i64>() {
        return if numeric < 100_000_000_000 {
            numeric.saturating_mul(1000)
        } else {
            numeric
        };
    }
    0
}

/// Absence identifies candidates for an explicit deletion query, never deletion itself.
pub(crate) fn missing_registration_ids(
    local: &[crate::domain::oauth_account::OAuthAccountView],
    remote: &[crate::domain::partner_llm_account::PartnerLlmAccountResponse],
) -> Vec<String> {
    local
        .iter()
        .filter_map(|account| account.credential_registration_id.as_ref())
        .filter(|id| {
            !remote
                .iter()
                .any(|account| &account.credential_registration_id == *id)
        })
        .cloned()
        .collect()
}
