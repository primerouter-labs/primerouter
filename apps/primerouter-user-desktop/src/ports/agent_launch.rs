use crate::domain::agent_launch::{Agent, Launched};
use crate::domain::tool_config::{Result, Source};

pub(crate) trait AgentLauncher: Send + Sync {
    fn launch(
        &self,
        agent: Agent,
        source: &Source,
        codex_model_catalog_json: Option<&str>,
        program_title: &str,
        pick_if_missing: bool,
        force_pick: bool,
    ) -> Result<Option<Launched>>;
}
