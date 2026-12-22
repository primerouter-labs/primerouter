use crate::domain::{network_health::ClientNetworkHealth, partner_context::PartnerClientContext};

#[async_trait::async_trait]
pub trait ClientNetworkProbe: Send + Sync {
    fn snapshot(&self, context: &PartnerClientContext) -> Option<ClientNetworkHealth>;
    async fn refresh(&self, context: &PartnerClientContext) -> ClientNetworkHealth;
}
