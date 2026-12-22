use crate::domain::mihomo::{NodeDelayResult, NodeProbeResult, Proxy, Result, Snapshot};
use async_trait::async_trait;

#[async_trait]
pub(crate) trait MihomoAccess: Send + Sync {
    async fn load(&self, path: Option<&str>) -> Result<Snapshot>;
    async fn import(&self, nodes: &[String]) -> Result<Vec<Proxy>>;
    async fn probe_node(&self, node_id: &str) -> Result<NodeProbeResult>;
    async fn probe_delay(&self, node_id: &str) -> Result<NodeDelayResult>;
}
