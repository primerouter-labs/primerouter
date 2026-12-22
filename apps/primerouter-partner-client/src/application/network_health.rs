use crate::domain::{network_health::ClientNetworkHealth, partner_context::PartnerClientContext};
use crate::ports::network_health::ClientNetworkProbe;
use std::sync::Arc;

pub struct ClientNetworkHealthService {
    probe: Arc<dyn ClientNetworkProbe>,
}
impl ClientNetworkHealthService {
    pub fn new(probe: Arc<dyn ClientNetworkProbe>) -> Self {
        Self { probe }
    }
    pub async fn load(
        &self,
        context: &PartnerClientContext,
        force: bool,
    ) -> Option<ClientNetworkHealth> {
        if force {
            Some(self.probe.refresh(context).await)
        } else {
            self.probe.snapshot(context)
        }
    }
}
