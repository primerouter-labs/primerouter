use crate::domain::error::UserClientResult;
use primerouter_agent_context::rules::AgentRuleDocument;
use std::sync::Arc;

pub(crate) trait ClientAgentRuleSource {
    fn snapshot(&self) -> Arc<AgentRuleDocument>;
}
pub(crate) trait ClientAgentRuleCache {
    fn load_agent_rules(&self, relay_url: &str) -> UserClientResult<Option<String>>;
    fn save_agent_rules(&self, relay_url: &str, envelope: &str, now: u64) -> UserClientResult<()>;
}
