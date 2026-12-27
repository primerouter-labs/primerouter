use crate::domain::account_status::{AccountProbeRouteObservation, AccountSuccessScope};
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error_classifier::{QuotaWindowSnapshot, UpstreamFailureDecision};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use primerouter_trust::{PartnerCredentialPayload, UsageReceiptLatencyMetrics};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub(crate) type PartnerLlmAccountProbeFuture<'a> =
    Pin<Box<dyn Future<Output = PartnerLlmAccountProbe> + Send + 'a>>;

pub(crate) struct AccountBenefitsReport {
    pub(crate) benefits: primerouter_core::account_benefits::AccountBenefits,
    pub(crate) reset_scope_key: String,
    pub(crate) reset_result: Option<primerouter_core::account_benefits::AccountResetResult>,
}

#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub(crate) struct PartnerLlmAccountProfile {
    pub(crate) account_tier: String,
    pub(crate) account_tier_verified: bool,
    pub(crate) email: Option<String>,
    pub(crate) organization_id: Option<String>,
    pub(crate) organization_role: Option<String>,
    pub(crate) rate_limit_tier: Option<String>,
    pub(crate) project_id: Option<String>,
    pub(crate) subscription: Option<crate::domain::account_status::SubscriptionObservation>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PartnerLlmAccountProbe {
    pub(crate) profile: PartnerLlmAccountProfile,
    pub(crate) successful: bool,
    pub(crate) failure: Option<UpstreamFailureDecision>,
    pub(crate) quota_windows: Vec<QuotaWindowSnapshot>,
    pub(crate) quota_windows_authoritative: bool,
    pub(crate) success_scope: AccountSuccessScope,
    pub(crate) capabilities_json: Option<String>,
    pub(crate) route_observation: Option<AccountProbeRouteObservation>,
    pub(crate) route_latency_millis: Option<u64>,
    pub(crate) connection_metrics: Option<UsageReceiptLatencyMetrics>,
}

impl PartnerLlmAccountProbe {
    pub(crate) fn account_tier(&self) -> &str {
        &self.profile.account_tier
    }

    pub(crate) fn account_tier_verified(&self) -> bool {
        self.profile.account_tier_verified
    }

    pub(crate) fn account_email(&self) -> Option<&str> {
        self.profile.email.as_deref()
    }
}
pub(crate) trait PartnerLlmAccountProbePort: Send + Sync + 'static {
    fn account_benefits<'a>(
        &'a self,
        upstream_route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        request_fingerprint: Option<&'a RequestFingerprintContext>,
        reset_operation: Option<(&'a str, &'a str)>,
    ) -> Pin<
        Box<
            dyn Future<Output = crate::domain::error::AttestedWorkerResult<AccountBenefitsReport>>
                + Send
                + 'a,
        >,
    >;
    fn probe_partner_credential_profile<'a>(
        &'a self,
        upstream_route: AttestedWorkerUpstreamRoute,
        llm_provider_id: &'a str,
        llm_provider_code: &'a str,
        channel_id: &'a str,
        channel_code: &'a str,
        credential: &'a PartnerCredentialPayload,
        request_fingerprint: Option<&'a RequestFingerprintContext>,
    ) -> PartnerLlmAccountProbeFuture<'a>;

    fn probe_stored_partner_llm_account<'a>(
        &'a self,
        upstream_route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        request_fingerprint: Option<&'a RequestFingerprintContext>,
        progress: Option<&'a dyn crate::ports::probe_progress::ProbeProgress>,
    ) -> PartnerLlmAccountProbeFuture<'a>;

    fn refresh_stored_partner_llm_account_usage<'a>(
        &'a self,
        upstream_route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        request_fingerprint: Option<&'a RequestFingerprintContext>,
    ) -> PartnerLlmAccountProbeFuture<'a>;
}

pub(crate) type SharedPartnerLlmAccountProbePort = Arc<dyn PartnerLlmAccountProbePort>;
