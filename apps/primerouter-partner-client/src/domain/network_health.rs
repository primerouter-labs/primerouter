use crate::domain::proxy::PartnerProxyQualityItem;
use crate::domain::upstream_agent::PartnerInstanceAccess;
use primerouter_core::egress::EgressObservation;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientNetworkHealth {
    pub egress: Option<EgressObservation>,
    pub egress_error: Option<String>,
    pub targets: Vec<PartnerProxyQualityItem>,
    pub targets_error: Option<String>,
    pub control_stream_status: PartnerInstanceAccess,
    pub control_stream_error: Option<String>,
    pub checked_at_unix_millis: u64,
}
