use crate::domain::error::AttestedWorkerResult;
use crate::domain::moderation_config::{
    ModerationAction, ModerationDecisionSource, ModerationExecutionStatus,
    ModerationReportExecutionMode,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub(crate) struct ModerationClassification {
    pub(crate) category: String,
    pub(crate) confidence: f64,
    pub(crate) reason: String,
}

pub(crate) struct ModerationResultCommand {
    pub(crate) classifications: Vec<ModerationClassification>,
    pub(crate) moderation_decision_id: String,
    pub(crate) actual_calls_json: String,
    pub(crate) upstream_signal_rule_id: String,
    pub(crate) execution_mode: ModerationReportExecutionMode,
    pub(crate) request_id: String,
    pub(crate) execution_id: String,
    pub(crate) policy_version: u64,
    pub(crate) profile_key: String,
    pub(crate) moderation_account_id: String,
    pub(crate) moderation_model: String,
    pub(crate) execution_status: ModerationExecutionStatus,
    pub(crate) violated: bool,
    pub(crate) category: Option<String>,
    pub(crate) confidence: Option<f64>,
    pub(crate) reason: Option<String>,
    pub(crate) action: ModerationAction,
    pub(crate) evidence_text: Option<String>,
    pub(crate) decision_source: ModerationDecisionSource,
    pub(crate) evidence_media_type: String,
    pub(crate) evidence_sha256: Option<String>,
    pub(crate) evidence_start_char: Option<usize>,
    pub(crate) evidence_end_char: Option<usize>,
    pub(crate) moderation_stage: String,
    pub(crate) cache_hit: bool,
    pub(crate) error_code: Option<String>,
    pub(crate) latency_millis: u64,
    pub(crate) input_char_count: usize,
    pub(crate) chunk_count: usize,
    pub(crate) model_call_count: usize,
    pub(crate) cache_hit_count: usize,
    pub(crate) queue_wait_millis: u64,
    pub(crate) review_scope: String,
    pub(crate) fallback_reason: Option<String>,
    pub(crate) full_input_token_count: usize,
    pub(crate) target_token_count: usize,
    pub(crate) context_token_count: usize,
    pub(crate) reused_part_count: usize,
}

pub(crate) type ModerationResultFuture<'a> =
    Pin<Box<dyn Future<Output = AttestedWorkerResult<()>> + Send + 'a>>;

pub(crate) trait ModerationResultReporter: Send + Sync + 'static {
    fn report_moderation_result<'a>(
        &'a self,
        command: ModerationResultCommand,
    ) -> ModerationResultFuture<'a>;
}

pub(crate) type SharedModerationResultReporter = Arc<dyn ModerationResultReporter>;
