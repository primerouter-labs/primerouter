use crate::domain::error::UserClientResult;
use primerouter_public_api::PublicProtocolContract;
use std::sync::Arc;

pub(crate) trait ClientPublicProtocolSource {
    fn snapshot(&self) -> Arc<PublicProtocolContract>;
}
pub(crate) struct PinnedPublicProtocol(pub Arc<PublicProtocolContract>);
impl ClientPublicProtocolSource for PinnedPublicProtocol {
    fn snapshot(&self) -> Arc<PublicProtocolContract> {
        self.0.clone()
    }
}
pub(crate) trait ClientPublicProtocolCache {
    fn load_public_protocol(&self, relay: &str) -> UserClientResult<Option<String>>;
    fn save_public_protocol(&self, relay: &str, envelope: &str, now: u64) -> UserClientResult<()>;
}
