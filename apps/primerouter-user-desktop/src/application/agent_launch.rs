use crate::domain::agent_launch::{Launched, Request};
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
        self.launcher.launch(
            request.agent,
            &source,
            &request.program_title,
            request.pick_if_missing,
            request.force_pick,
        )
    }
}
