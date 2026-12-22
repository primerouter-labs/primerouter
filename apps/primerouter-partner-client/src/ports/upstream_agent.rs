use crate::domain::partner_context::PartnerClientContext;

pub trait PartnerUpstreamAgentRuntime {
    fn activate_generation(&self, agent_key: String) -> Option<u64>;
    fn spawn_agent_generation(&self, config: PartnerClientContext, generation: u64);
}
