use crate::domain::agent_launch::{Agent, Launched, Request};
use crate::domain::tool_config::{Error, ErrorCode, Result};
use crate::ports::agent_launch::AgentLauncher;
use crate::ports::tool_config::SourceResolver;
use std::sync::Arc;

pub(crate) struct AgentLaunchService {
    source: Arc<dyn SourceResolver>,
    launcher: Arc<dyn AgentLauncher>,
}

impl AgentLaunchService {
    pub(crate) fn new(source: Arc<dyn SourceResolver>, launcher: Arc<dyn AgentLauncher>) -> Self {
        Self { source, launcher }
    }

    pub(crate) fn launch(&self, request: Request) -> Result<Option<Launched>> {
        let source = self.source.resolve(&request.credential)?;
        if !source.can_import {
            return Err(Error::new(ErrorCode::SourceUnavailable));
        }
        let codex_model_catalog_json = if matches!(request.agent, Agent::CodexApp | Agent::CodexCli)
        {
            Some(
                self.source
                    .resolve_codex_model_catalog_json(&request.credential)?,
            )
        } else {
            None
        };
        self.launcher.launch(
            request.agent,
            &source,
            codex_model_catalog_json.as_deref(),
            &request.program_title,
            request.pick_if_missing,
            request.force_pick,
        )
    }
}
