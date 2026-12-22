use crate::domain::partner_context::PartnerClientContext;
use crate::domain::upstream_agent::{
    partner_upstream_agent_key, should_start_partner_upstream_agent,
};
use crate::ports::upstream_agent::PartnerUpstreamAgentRuntime;

pub fn start_partner_upstream_agent(
    runtime: &dyn PartnerUpstreamAgentRuntime,
    config: PartnerClientContext,
) {
    if !should_start_partner_upstream_agent(&config.partner_api_key) {
        return;
    }
    let agent_key = partner_upstream_agent_key(
        &config.relay_grpc_target,
        &config.user_id,
        &config.client_instance_id,
        &config.partner_api_key,
    );
    let Some(generation) = runtime.activate_generation(agent_key) else {
        return;
    };
    runtime.spawn_agent_generation(config, generation);
}
