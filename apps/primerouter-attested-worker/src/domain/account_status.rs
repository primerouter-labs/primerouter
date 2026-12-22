use crate::domain::upstream_route::AttestedWorkerUpstreamRouteMode;
use primerouter_core::egress::EgressObservation;

pub(crate) const SUCCESS_SCOPE_AUTH: &str = "AUTH";
pub(crate) const SUCCESS_SCOPE_CONNECTIVITY: &str = "CONNECTIVITY";
pub(crate) const SUCCESS_SCOPE_FULL: &str = "FULL";

#[derive(Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SubscriptionObservation {
    pub(crate) active: bool,
    pub(crate) will_renew: Option<bool>,
    pub(crate) expires_at_unix: Option<u64>,
    pub(crate) renewal_at_unix: Option<u64>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) enum AccountProbeRouteObservation {
    AttestedWorker,
    PartnerClient,
    ProxyAttempted {
        display_name: String,
        via_partner: bool,
    },
    ProxyVerified {
        display_name: String,
        observation: EgressObservation,
        via_partner: bool,
    },
}

impl AccountProbeRouteObservation {
    pub(crate) fn direct(mode: &AttestedWorkerUpstreamRouteMode) -> Self {
        match mode {
            AttestedWorkerUpstreamRouteMode::AttestedWorker => Self::AttestedWorker,
            AttestedWorkerUpstreamRouteMode::Partner => Self::PartnerClient,
        }
    }

    pub(crate) fn egress_source(&self) -> &'static str {
        match self {
            Self::AttestedWorker => "ATTESTED_WORKER",
            Self::PartnerClient => "PARTNER_CLIENT",
            Self::ProxyAttempted {
                via_partner: true, ..
            }
            | Self::ProxyVerified {
                via_partner: true, ..
            } => "PARTNER_PROXY",
            Self::ProxyAttempted { .. } | Self::ProxyVerified { .. } => "PROXY",
        }
    }

    pub(crate) fn proxy_display_name(&self) -> Option<&str> {
        match self {
            Self::ProxyAttempted { display_name, .. }
            | Self::ProxyVerified { display_name, .. } => Some(display_name),
            Self::AttestedWorker | Self::PartnerClient => None,
        }
    }

    pub(crate) fn verified_proxy_observation(&self) -> Option<&EgressObservation> {
        match self {
            Self::ProxyVerified { observation, .. } => Some(observation),
            Self::AttestedWorker | Self::PartnerClient | Self::ProxyAttempted { .. } => None,
        }
    }
}
