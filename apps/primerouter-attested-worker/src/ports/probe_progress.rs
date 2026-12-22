use crate::domain::error_classifier::UpstreamFailureDecision;
use std::{future::Future, pin::Pin};

#[derive(Clone, Copy)]
pub(crate) enum ProbeStage {
    Credential,
    Egress,
    Authorization,
    Quota,
    Capabilities,
    Persist,
}
impl ProbeStage {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Credential => "CREDENTIAL",
            Self::Egress => "EGRESS",
            Self::Authorization => "AUTHORIZATION",
            Self::Quota => "QUOTA",
            Self::Capabilities => "CAPABILITIES",
            Self::Persist => "PERSIST",
        }
    }
}
#[derive(Clone, Copy)]
pub(crate) enum ProbeState {
    Running,
    Succeeded,
    Failed,
    Skipped,
}
impl ProbeState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Running => "RUNNING",
            Self::Succeeded => "SUCCEEDED",
            Self::Failed => "FAILED",
            Self::Skipped => "SKIPPED",
        }
    }
}
pub(crate) trait ProbeProgress: Send + Sync {
    fn report<'a>(
        &'a self,
        stage: ProbeStage,
        state: ProbeState,
        failure: Option<&'a UpstreamFailureDecision>,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
}

pub(crate) async fn report(
    progress: Option<&dyn ProbeProgress>,
    stage: ProbeStage,
    state: ProbeState,
) {
    if let Some(progress) = progress {
        progress.report(stage, state, None).await;
    }
}

pub(crate) async fn finish(
    progress: Option<&dyn ProbeProgress>,
    stage: ProbeStage,
    success: bool,
    failure: Option<&UpstreamFailureDecision>,
) {
    if let Some(progress) = progress {
        progress
            .report(
                stage,
                if success {
                    ProbeState::Succeeded
                } else {
                    ProbeState::Failed
                },
                failure,
            )
            .await;
    }
}
