use crate::application::config::AttestedWorkerConfig;
use crate::domain::account_status::{AccountProbeRouteObservation, AccountSuccessScope};
use crate::domain::error_classifier::{QuotaWindowSnapshot, UpstreamFailureDecision};
use primerouter_core::account::AccountOperationType;
use primerouter_proto::attested_worker_coordinator::PartnerLlmAccountStatusReportRequest;
use primerouter_trust::{UsageReceiptLatencyMetrics, new_request_id};
use tonic::transport::Channel;

use super::coordinator::{coordinator_client, coordinator_request};
use super::coordinator_error::AttestedWorkerCoordinatorError;

pub(crate) struct PartnerLlmAccountStatusReport<'a> {
    pub request_id: Option<&'a str>,
    pub llm_provider_id: &'a str,
    pub channel_id: &'a str,
    pub partner_llm_account_key: &'a str,
    pub upstream_account_id: Option<&'a str>,
    pub account_tier: Option<&'a str>,
    pub account_email: Option<&'a str>,
    pub subscription: Option<crate::domain::account_status::SubscriptionObservation>,
    pub successful: bool,
    pub failure: Option<&'a UpstreamFailureDecision>,
    pub quota_windows: &'a [QuotaWindowSnapshot],
    pub quota_windows_authoritative: bool,
    pub success_scope: AccountSuccessScope,
    pub access_token_expires_at_unix: Option<u64>,
    pub credential_registration_id: &'a str,
    pub binding_id: &'a str,
    pub runtime_config_revision: Option<u64>,
    pub attested_worker_generation: u64,
    pub token_revision: u64,
    pub tier_map_version: u64,
    pub operation_type: Option<AccountOperationType>,
    pub model: Option<&'a str>,
    pub capabilities_json: Option<&'a str>,
    pub route_observation: Option<&'a AccountProbeRouteObservation>,
    pub probe_started_at_unix_millis: Option<u64>,
    pub upstream_route_config_revision: Option<u64>,
    pub route_latency_millis: Option<u64>,
    pub connection_metrics: Option<&'a UsageReceiptLatencyMetrics>,
}

pub(crate) async fn report_partner_llm_account_status(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    command: PartnerLlmAccountStatusReport<'_>,
) -> Result<(), AttestedWorkerCoordinatorError> {
    let mut client = coordinator_client(relay_channel);
    let request_id = command
        .request_id
        .map(str::to_string)
        .unwrap_or_else(|| new_request_id());
    let route_observation = command.route_observation;
    let verified_proxy_observation =
        route_observation.and_then(AccountProbeRouteObservation::verified_proxy_observation);
    let request = PartnerLlmAccountStatusReportRequest {
        request_id,
        llm_provider_id: command.llm_provider_id.to_string(),
        channel_id: command.channel_id.to_string(),
        partner_llm_account_key: command.partner_llm_account_key.to_string(),
        upstream_account_id: command.upstream_account_id.unwrap_or_default().to_string(),
        account_tier: command.account_tier.unwrap_or_default().to_string(),
        account_email: command.account_email.unwrap_or_default().to_string(),
        subscription_expires_at_unix: command
            .subscription
            .as_ref()
            .and_then(|value| value.expires_at_unix)
            .unwrap_or_default(),
        subscription_active: command.subscription.as_ref().map(|value| value.active),
        subscription_will_renew: command
            .subscription
            .as_ref()
            .and_then(|value| value.will_renew),
        subscription_renewal_at_unix: command
            .subscription
            .as_ref()
            .and_then(|value| value.renewal_at_unix)
            .unwrap_or_default(),
        successful: command.successful,
        failure: command.failure.map(UpstreamFailureDecision::to_proto),
        quota_windows: command
            .quota_windows
            .iter()
            .map(QuotaWindowSnapshot::to_proto)
            .collect(),
        quota_windows_authoritative: command.quota_windows_authoritative,
        success_scope: command.success_scope.as_str().to_string(),
        access_token_expires_at_unix: command.access_token_expires_at_unix.unwrap_or_default(),
        credential_registration_id: command.credential_registration_id.to_string(),
        binding_id: command.binding_id.to_string(),
        runtime_config_revision: command.runtime_config_revision.unwrap_or_default(),
        attested_worker_generation: command.attested_worker_generation,
        token_revision: Some(command.token_revision),
        tier_map_version: command.tier_map_version,
        operation_type: command
            .operation_type
            .map(AccountOperationType::as_str)
            .unwrap_or_default()
            .to_string(),
        model: command.model.unwrap_or_default().to_string(),
        capabilities_json: command.capabilities_json.unwrap_or_default().to_string(),
        proxy_display_name: route_observation
            .and_then(AccountProbeRouteObservation::proxy_display_name)
            .unwrap_or_default()
            .to_string(),
        observed_exit_ip: verified_proxy_observation
            .map(|value| value.ip.clone())
            .unwrap_or_default(),
        observed_exit_country: verified_proxy_observation
            .map(|value| value.country_code.clone())
            .unwrap_or_default(),
        observed_exit_region: verified_proxy_observation
            .map(|value| value.region.clone())
            .unwrap_or_default(),
        egress_verified_at_unix_millis: verified_proxy_observation
            .map(|value| value.verified_at_unix_millis)
            .unwrap_or_default(),
        egress_source: route_observation
            .map(|value| value.egress_source().as_wire_name())
            .unwrap_or_default()
            .to_string(),
        observed_exit_timezone: verified_proxy_observation
            .map(|value| value.timezone.clone())
            .unwrap_or_default(),
        probe_started_at_unix_millis: command.probe_started_at_unix_millis.unwrap_or_default(),
        upstream_route_config_revision: command.upstream_route_config_revision.unwrap_or_default(),
        route_latency_millis: command.route_latency_millis.unwrap_or_default(),
        connection_metrics_json: command
            .connection_metrics
            .map(|metrics| {
                serde_json::to_string(metrics)
                    .expect("connection metrics contain only JSON-serializable scalar fields")
            })
            .unwrap_or_default(),
    };
    client
        .report_partner_llm_account_status(coordinator_request(config, request)?)
        .await
        .map(|_| ())
        .map_err(|source| AttestedWorkerCoordinatorError::Request {
            method: "ReportPartnerLlmAccountStatus",
            source,
        })
}
