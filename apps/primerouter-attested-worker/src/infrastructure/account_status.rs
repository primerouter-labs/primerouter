use crate::application::config::AttestedWorkerConfig;
use crate::domain::error::AttestedWorkerError;
use crate::domain::error::AttestedWorkerRuntimeStatus;
use crate::infrastructure::coordinator_error::AttestedWorkerCoordinatorError;
use crate::infrastructure::relay::{
    PartnerLlmAccountStatusReport, report_partner_llm_account_status,
};
use crate::ports::account_status::{
    PartnerLlmAccountStatusCommand, PartnerLlmAccountStatusReporter,
};
use tonic::transport::Channel;

#[derive(Clone)]
pub(crate) struct RelayPartnerLlmAccountStatusReporter {
    config: AttestedWorkerConfig,
    relay_channel: Channel,
}

impl RelayPartnerLlmAccountStatusReporter {
    pub(crate) fn new(config: AttestedWorkerConfig, relay_channel: Channel) -> Self {
        Self {
            config,
            relay_channel,
        }
    }
}

impl PartnerLlmAccountStatusReporter for RelayPartnerLlmAccountStatusReporter {
    fn report_partner_llm_account_status<'a>(
        &'a self,
        command: PartnerLlmAccountStatusCommand,
    ) -> crate::ports::account_status::PartnerLlmAccountStatusFuture<'a> {
        Box::pin(crate::application::observation::observe(
            "sync.account_status",
            async move {
                report_partner_llm_account_status(
                    &self.config,
                    &self.relay_channel,
                    PartnerLlmAccountStatusReport {
                        request_id: command.request_id.as_deref(),
                        llm_provider_id: &command.llm_provider_id,
                        channel_id: &command.channel_id,
                        partner_llm_account_key: &command.partner_llm_account_key,
                        upstream_account_id: command.upstream_account_id.as_deref(),
                        account_tier: command.account_tier.as_deref(),
                        account_email: command.account_email.as_deref(),
                        subscription: command.subscription,
                        successful: command.successful,
                        failure: command.failure.as_ref(),
                        quota_windows: &command.quota_windows,
                        quota_windows_authoritative: command.quota_windows_authoritative,
                        success_scope: command.success_scope,
                        access_token_expires_at_unix: command.access_token_expires_at_unix,
                        credential_registration_id: &command.credential_registration_id,
                        binding_id: &command.binding_id,
                        runtime_config_revision: command.runtime_config_revision,
                        attested_worker_generation: command.attested_worker_generation,
                        token_revision: command.token_revision,
                        tier_map_version: command.tier_map_version,
                        operation_type: command.operation_type.as_deref(),
                        model: command.model.as_deref(),
                        capabilities_json: command.capabilities_json.as_deref(),
                        route_observation: command.route_observation.as_ref(),
                        probe_started_at_unix_millis: command.probe_started_at_unix_millis,
                        upstream_route_config_revision: command.upstream_route_config_revision,
                        route_latency_millis: command.route_latency_millis,
                        connection_metrics: command.connection_metrics.as_ref(),
                    },
                )
                .await
                .map(|_| ())
                .map_err(|error| {
                    if matches!(&error, AttestedWorkerCoordinatorError::Request { .. }) {
                        return error.into_account_status_error();
                    }
                    let status = match &error {
                        AttestedWorkerCoordinatorError::BootstrapConfig { .. } => {
                            AttestedWorkerRuntimeStatus::WorkerRuntimePolicyInitialUnavailable
                        }
                        AttestedWorkerCoordinatorError::Connect { .. } => {
                            AttestedWorkerRuntimeStatus::AccountStatusRelayConnectFailed
                        }
                        AttestedWorkerCoordinatorError::MissingAttestedWorkerApiKey => {
                            AttestedWorkerRuntimeStatus::AccountStatusWorkerApiKeyMissing
                        }
                        AttestedWorkerCoordinatorError::InvalidMetadata { .. } => {
                            AttestedWorkerRuntimeStatus::AccountStatusMetadataInvalid
                        }
                        AttestedWorkerCoordinatorError::Request { .. } => unreachable!(
                            "coordinator request failures are mapped before runtime failures"
                        ),
                        AttestedWorkerCoordinatorError::PartnerRouteUnavailable { .. }
                        | AttestedWorkerCoordinatorError::PartnerConnectFrameSendFailed
                        | AttestedWorkerCoordinatorError::PartnerConnectResultTimedOut
                        | AttestedWorkerCoordinatorError::PartnerConnectResultStreamClosed
                        | AttestedWorkerCoordinatorError::PartnerConnectResultFrameInvalid
                        | AttestedWorkerCoordinatorError::PartnerConnectFailureIdentityMissing
                        | AttestedWorkerCoordinatorError::PartnerConnectFailureErrorCodeInvalid
                        | AttestedWorkerCoordinatorError::PartnerConnectFailureMessageMissing
                        | AttestedWorkerCoordinatorError::PartnerConnectFailureMessageInvalid
                        | AttestedWorkerCoordinatorError::PartnerConnectFailureBizCodeInvalid
                        | AttestedWorkerCoordinatorError::PartnerConnectFailureHttpCodeInvalid
                        | AttestedWorkerCoordinatorError::PartnerConnectFailureIdentityInvalid
                        | AttestedWorkerCoordinatorError::PartnerConnectSuccessPipeIdMissing
                        | AttestedWorkerCoordinatorError::PartnerConnectSuccessPipeIdInvalid => {
                            unreachable!(
                                "partner upstream error cannot result from account status reporting"
                            )
                        }
                    };
                    AttestedWorkerError::runtime(status, "report partner LLM account status", error)
                })
            },
        ))
    }
}
