use crate::application::upstream_agent::start_partner_upstream_agent;
use crate::domain::partner_context::PartnerClientContext;
use crate::infrastructure::coordination::{
    start_account_command_executor, stop_account_command_executor,
};
use crate::infrastructure::database::PartnerDatabase;
use crate::infrastructure::upstream_agent::TonicPartnerUpstreamAgentRuntime;

pub fn start_partner_background_runtime(database: PartnerDatabase, config: PartnerClientContext) {
    let runtime = TonicPartnerUpstreamAgentRuntime::new(database.clone());
    start_partner_upstream_agent(&runtime, config.clone());
    start_account_command_executor(database, config);
}

pub(crate) async fn stop_partner_background_runtime(user_id: &str) {
    crate::infrastructure::upstream_agent::stop_partner_upstream_agent(user_id);
    stop_account_command_executor(user_id).await;
}
