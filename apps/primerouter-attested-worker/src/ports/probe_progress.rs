use crate::domain::error_classifier::UpstreamFailureDecision;
pub(crate) use primerouter_core::relay::{ProbeStage, ProbeStepState as ProbeState};
use std::{future::Future, pin::Pin};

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
