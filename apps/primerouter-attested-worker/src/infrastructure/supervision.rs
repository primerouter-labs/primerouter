//! Own the existing long-lived control tasks; request/maintenance jobs stay request-scoped.
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use futures_util::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
use tokio::task::{AbortHandle, JoinError, JoinHandle};

#[derive(Default)]
pub(crate) struct CriticalTasks {
    pending: FuturesUnordered<BoxFuture<'static, (&'static str, Result<(), JoinError>)>>,
    abort: Vec<AbortHandle>,
}

impl CriticalTasks {
    pub(crate) fn watch(&mut self, stage: &'static str, task: JoinHandle<()>) {
        self.abort.push(task.abort_handle());
        self.pending
            .push(Box::pin(async move { (stage, task.await) }));
    }

    /// Also watch tasks while the remaining initial control snapshots are being installed.
    pub(crate) async fn supervise<T>(
        &mut self,
        operation: impl std::future::Future<Output = AttestedWorkerResult<T>>,
    ) -> AttestedWorkerResult<T> {
        tokio::select! {
            biased;
            Some((stage, result)) = self.pending.next(), if !self.pending.is_empty() => {
                tracing::error!(name: "worker.observation", target: crate::application::observation::TARGET,
                    observation = "runtime_failure", stage,
                    result = "unexpected_exit");
                match result {
                    Err(error) if error.is_panic() => {
                        // The original hook already recorded safe source metadata. Preserve
                        // its payload only for unwinding; never format or log it.
                        std::panic::resume_unwind(error.into_panic())
                    }
                    Err(error) => Err(AttestedWorkerError::runtime(
                        AttestedWorkerRuntimeStatus::CriticalTaskExited, stage, error,
                    )),
                    Ok(()) => Err(AttestedWorkerError::runtime_message(
                        AttestedWorkerRuntimeStatus::CriticalTaskExited, stage,
                        "critical task returned unexpectedly",
                    )),
                }
            }
            result = operation => result,
        }
    }
}

impl Drop for CriticalTasks {
    fn drop(&mut self) {
        for task in &self.abort {
            task.abort();
        }
    }
}
