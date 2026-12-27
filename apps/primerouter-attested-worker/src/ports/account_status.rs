use crate::domain::account_status::{AccountProbeRouteObservation, AccountSuccessScope};
use crate::domain::error::AttestedWorkerResult;
use crate::domain::error_classifier::{QuotaWindowSnapshot, UpstreamFailureDecision};
use primerouter_core::account::AccountOperationType;
use primerouter_trust::UsageReceiptLatencyMetrics;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub(crate) type PartnerLlmAccountStatusFuture<'a> =
    Pin<Box<dyn Future<Output = AttestedWorkerResult<()>> + Send + 'a>>;

pub(crate) struct PartnerLlmAccountStatusCommand {
    pub(crate) request_id: Option<String>,
    pub(crate) llm_provider_id: String,
    pub(crate) channel_id: String,
    pub(crate) partner_llm_account_key: String,
    pub(crate) upstream_account_id: Option<String>,
    pub(crate) account_tier: Option<String>,
    pub(crate) account_email: Option<String>,
    pub(crate) subscription: Option<crate::domain::account_status::SubscriptionObservation>,
    pub(crate) successful: bool,
    pub(crate) failure: Option<UpstreamFailureDecision>,
    pub(crate) quota_windows: Vec<QuotaWindowSnapshot>,
    pub(crate) quota_windows_authoritative: bool,
    pub(crate) success_scope: AccountSuccessScope,
    pub(crate) access_token_expires_at_unix: Option<u64>,
    pub(crate) credential_registration_id: String,
    pub(crate) binding_id: String,
    pub(crate) runtime_config_revision: Option<u64>,
    pub(crate) attested_worker_generation: u64,
    pub(crate) token_revision: u64,
    pub(crate) tier_map_version: u64,
    pub(crate) operation_type: Option<AccountOperationType>,
    pub(crate) model: Option<String>,
    pub(crate) capabilities_json: Option<String>,
    pub(crate) route_observation: Option<AccountProbeRouteObservation>,
    pub(crate) probe_started_at_unix_millis: Option<u64>,
    pub(crate) upstream_route_config_revision: Option<u64>,
    pub(crate) route_latency_millis: Option<u64>,
    pub(crate) connection_metrics: Option<UsageReceiptLatencyMetrics>,
}

pub(crate) trait PartnerLlmAccountStatusReporter: Send + Sync + 'static {
    fn report_partner_llm_account_status<'a>(
        &'a self,
        command: PartnerLlmAccountStatusCommand,
    ) -> PartnerLlmAccountStatusFuture<'a>;
}

pub(crate) type SharedPartnerLlmAccountStatusReporter = Arc<dyn PartnerLlmAccountStatusReporter>;
