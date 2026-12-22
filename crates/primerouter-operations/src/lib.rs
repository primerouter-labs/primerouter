//! Bounded Client maintenance metadata. No request payloads, credentials or diagnostic strings.
use primerouter_error_contract::{FailureRecord, OperationContext};
use serde::{Deserialize, Serialize};

const COMPLETED_ATTEMPTS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Outcome {
    Running,
    Succeeded,
    Failed,
    Interrupted,
    Superseded,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationAttempt {
    pub attempt_id: String,
    pub operation_id: String,
    pub operation: String,
    pub phase: String,
    pub outcome: Outcome,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub failure: Option<FailureRecord>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationHistory {
    pub current_failure_attempt_id: Option<String>,
    pub attempts: Vec<OperationAttempt>,
}

impl OperationHistory {
    pub fn begin(&mut self, operation_id: &str, operation: &str, phase: &str, now: u64) -> String {
        let attempt_id = uuid::Uuid::now_v7().to_string();
        self.attempts.push(OperationAttempt {
            attempt_id: attempt_id.clone(),
            operation_id: operation_id.into(),
            operation: operation.into(),
            phase: phase.into(),
            outcome: Outcome::Running,
            started_at: now,
            finished_at: None,
            failure: None,
        });
        self.current_failure_attempt_id = None;
        self.prune();
        attempt_id
    }

    pub fn finish(
        &mut self,
        attempt_id: &str,
        outcome: Outcome,
        failure: Option<FailureRecord>,
        now: u64,
    ) {
        let is_current = self
            .attempts
            .last()
            .is_some_and(|attempt| attempt.attempt_id == attempt_id);
        if let Some(attempt) = self
            .attempts
            .iter_mut()
            .find(|value| value.attempt_id == attempt_id)
            && attempt.outcome == Outcome::Running
        {
            attempt.outcome = outcome;
            attempt.finished_at = Some(now);
            attempt.failure = failure.map(|record| {
                record.context(OperationContext {
                    operation: attempt.operation.clone(),
                    phase: Some(attempt.phase.clone()),
                    request_id: None,
                    attempt_id: Some(attempt.attempt_id.clone()),
                })
            });
            if is_current && attempt.failure.is_some() {
                self.current_failure_attempt_id = Some(attempt_id.into());
            }
        }
        self.prune();
    }

    pub fn recent_failure(&self) -> Option<&OperationAttempt> {
        self.attempts
            .iter()
            .rev()
            .find(|attempt| attempt.failure.is_some())
    }

    pub fn interrupt_running(&mut self, failure: FailureRecord, now: u64) {
        let running: Vec<_> = self
            .attempts
            .iter()
            .filter(|attempt| attempt.outcome == Outcome::Running)
            .map(|attempt| attempt.attempt_id.clone())
            .collect();
        for id in running {
            self.finish(&id, Outcome::Interrupted, Some(failure.clone()), now);
        }
    }

    pub fn active_attempt_id(&self, operation_id: &str) -> Option<&str> {
        self.attempts
            .iter()
            .rev()
            .find(|attempt| {
                attempt.operation_id == operation_id && attempt.outcome == Outcome::Running
            })
            .map(|attempt| attempt.attempt_id.as_str())
    }

    fn prune(&mut self) {
        let recent_failure = self
            .recent_failure()
            .map(|attempt| attempt.attempt_id.clone());
        let completed = self
            .attempts
            .iter()
            .filter(|attempt| attempt.outcome != Outcome::Running)
            .count();
        let mut remove = completed.saturating_sub(COMPLETED_ATTEMPTS);
        self.attempts.retain(|attempt| {
            let protected = attempt.outcome == Outcome::Running
                || self.current_failure_attempt_id.as_ref() == Some(&attempt.attempt_id)
                || recent_failure.as_ref() == Some(&attempt.attempt_id);
            if remove > 0 && !protected {
                remove -= 1;
                false
            } else {
                true
            }
        });
    }
}
