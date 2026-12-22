use crate::application::trust::{ClientTeeTrustStatus, ClientTrustService};
use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::UserClientResult;
use crate::domain::trust::{
    ClientTrustReleaseHistoryPage, ClientTrustReleaseHistoryQuery, TeeTrustPolicy,
};
use primerouter_trust::CpaTrustPolicy;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientTeeTrustPolicyUpdateRequest {
    #[serde(default)]
    pub(crate) policy: Option<TeeTrustPolicy>,
    #[serde(default)]
    pub(crate) cpa_policy: Option<CpaTrustPolicy>,
    #[serde(default)]
    pub(crate) upstream_domain_policy: Option<crate::domain::allowed_domains::UpstreamDomainPolicy>,
}

pub(crate) fn client_tee_trust_status(
    service: &ClientTrustService<'_>,
    config: &ClientServiceConfig,
) -> UserClientResult<ClientTeeTrustStatus> {
    service.trust_status(config)
}

pub(crate) fn client_trust_release_history_page(
    service: &ClientTrustService<'_>,
    config: &ClientServiceConfig,
    query: &ClientTrustReleaseHistoryQuery,
) -> UserClientResult<ClientTrustReleaseHistoryPage> {
    service.trust_release_history_page(config, query)
}

pub(crate) fn save_client_tee_trust_policy(
    service: &ClientTrustService<'_>,
    config: &ClientServiceConfig,
    request: ClientTeeTrustPolicyUpdateRequest,
) -> UserClientResult<ClientTeeTrustStatus> {
    service.save_trust_policy(
        config,
        request.policy,
        request.cpa_policy,
        request.upstream_domain_policy,
    )?;
    service.trust_status(config)
}
