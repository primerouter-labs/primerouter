use crate::domain::mihomo::{
    Apply, Error, NodeDelayResult, NodeProbeResult, Proxy, Result, Snapshot,
};
use crate::ports::MihomoAccess;
use std::sync::Arc;

pub(crate) struct MihomoService {
    adapter: Arc<dyn MihomoAccess>,
}

impl MihomoService {
    pub fn new(adapter: Arc<dyn MihomoAccess>) -> Self {
        Self { adapter }
    }
    pub async fn load(&self, path: Option<&str>) -> Result<Snapshot> {
        self.adapter.load(path).await
    }
    pub async fn import(&self, request: Apply) -> Result<Vec<Proxy>> {
        if request.nodes.is_empty() || request.nodes.len() > 128 {
            return Err(Error::new(
                crate::domain::mihomo::MihomoStatus::InvalidConfig,
            ));
        }
        self.adapter.import(&request.nodes).await
    }
    pub async fn probe_node(&self, node_id: &str) -> Result<NodeProbeResult> {
        if node_id.len() != 64 || !node_id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::new(
                crate::domain::mihomo::MihomoStatus::InvalidConfig,
            ));
        }
        self.adapter.probe_node(node_id).await
    }
    pub async fn probe_delay(&self, node_id: &str) -> Result<NodeDelayResult> {
        if node_id.len() != 64 || !node_id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::new(
                crate::domain::mihomo::MihomoStatus::InvalidConfig,
            ));
        }
        self.adapter.probe_delay(node_id).await
    }
}
