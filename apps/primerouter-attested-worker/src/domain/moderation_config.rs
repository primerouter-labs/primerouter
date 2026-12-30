use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use primerouter_error_contract::ErrorCause;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock, RwLock};

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ModerationOutputMode {
    JsonSchema,
    ForcedTool,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModerationFailureMode {
    Allow,
    Block,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModerationAction {
    Allow,
    Flag,
    Block,
    Suspend,
}

impl ModerationAction {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "ALLOW",
            Self::Flag => "FLAG",
            Self::Block => "BLOCK",
            Self::Suspend => "SUSPEND",
        }
    }

    pub(crate) const fn rank(self) -> u8 {
        match self {
            Self::Suspend => 3,
            Self::Block => 2,
            Self::Flag => 1,
            Self::Allow => 0,
        }
    }

    pub(crate) const fn classification_level(self) -> u8 {
        match self {
            Self::Flag => 1,
            Self::Block | Self::Suspend => 2,
            Self::Allow => 0,
        }
    }

    pub(crate) const fn is_blocking(self) -> bool {
        matches!(self, Self::Block | Self::Suspend)
    }

    pub(crate) const fn is_threshold_action(self) -> bool {
        matches!(self, Self::Flag | Self::Block | Self::Suspend)
    }

    pub(crate) const fn is_upstream_signal_action(self) -> bool {
        matches!(self, Self::Flag | Self::Suspend)
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModerationExecutionStatus {
    Completed,
    Error,
}

impl ModerationExecutionStatus {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "COMPLETED",
            Self::Error => "ERROR",
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModerationDecisionSource {
    Model,
    UpstreamSignal,
}

impl ModerationDecisionSource {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Model => "MODEL",
            Self::UpstreamSignal => "UPSTREAM_SIGNAL",
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModerationReportExecutionMode {
    Sync,
    Async,
    Observe,
}

impl ModerationReportExecutionMode {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Sync => "SYNC",
            Self::Async => "ASYNC",
            Self::Observe => "OBSERVE",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModerationSettings {
    #[serde(default = "default_max_chunk_tokens")]
    pub(crate) max_chunk_tokens: usize,
    pub(crate) chunk_overlap_tokens: usize,
    pub(crate) context_window_tokens: usize,
    pub(crate) review_input_images: bool,
    pub(crate) max_chunks: usize,
    pub(crate) max_model_calls: usize,
    pub(crate) max_execution_millis: u64,
    pub(crate) chunk_concurrency: usize,
    pub(crate) max_review_images: usize,
    pub(crate) max_review_image_bytes: usize,
    pub(crate) request_wrapper_reserve_tokens: usize,
    pub(crate) image_input_reserve_tokens: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModerationProfile {
    pub(crate) priority: usize,
    pub(crate) reasoning_effort: String,
    pub(crate) effective_reasoning_effort: String,
    pub(crate) provider: String,
    pub(crate) channel: String,
    pub(crate) model: String,
    #[allow(dead_code)]
    pub(crate) output_mode: ModerationOutputMode,
    #[serde(skip)]
    pub(crate) selected_categories: Vec<String>,
    pub(crate) max_input_tokens: usize,
    pub(crate) failure_mode: ModerationFailureMode,
    #[serde(skip)]
    pub(crate) prompt: String,
    pub(crate) output_schema: Value,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ActiveModerationConfig {
    pub(crate) version: u64,
    #[serde(skip)]
    pub(crate) config_sha256: String,
    pub(crate) enabled: bool,
    pub(crate) base_prompt: String,
    pub(crate) review_prompt: String,
    pub(crate) categories: HashMap<String, ModerationCategoryDefinition>,
    #[serde(default)]
    pub(crate) upstream_signal_rules: Vec<crate::domain::upstream_signal::UpstreamSignalRule>,
    pub(crate) settings: ModerationSettings,
    pub(crate) profiles: HashMap<String, ModerationProfile>,
    pub(crate) threshold_schemes: Vec<ModerationThresholdScheme>,
    #[serde(rename = "updated_at")]
    pub(crate) _updated_at: u64,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModerationCategoryDefinition {
    pub(crate) name: String,
    pub(crate) description: String,
}

static ACTIVE: OnceLock<RwLock<Arc<ActiveModerationConfig>>> = OnceLock::new();

pub(crate) fn compile(
    payload_json: &str,
    expected_sha256: &str,
) -> AttestedWorkerResult<ActiveModerationConfig> {
    let actual = hex_sha256(payload_json);
    if !actual.eq_ignore_ascii_case(expected_sha256.trim()) {
        return Err(runtime_error(
            AttestedWorkerRuntimeStatus::ModerationConfigHashMismatch,
            ErrorCause::message("Relay moderation config digest mismatch"),
        ));
    }
    let mut parsed: ActiveModerationConfig =
        serde_json::from_str(payload_json).map_err(|error| {
            runtime_error(
                AttestedWorkerRuntimeStatus::ModerationConfigJsonInvalid,
                ErrorCause::source(error),
            )
        })?;
    parsed.config_sha256 = actual;
    let mut signal_ids = std::collections::HashSet::new();
    if parsed.upstream_signal_rules.len() > 128
        || parsed
            .upstream_signal_rules
            .iter()
            .any(|rule| !rule.valid() || !signal_ids.insert(rule.id.clone()))
    {
        return Err(runtime_error(
            AttestedWorkerRuntimeStatus::ModerationConfigJsonInvalid,
            ErrorCause::message("upstream signal rules are invalid or duplicated"),
        ));
    }
    validate_settings(&parsed.settings)?;
    if parsed.base_prompt.trim().is_empty() || parsed.review_prompt.trim().is_empty() {
        return Err(runtime_error(
            AttestedWorkerRuntimeStatus::ModerationConfigJsonInvalid,
            ErrorCause::message("moderation classifier prompt templates are empty"),
        ));
    }
    let mut priorities = std::collections::HashSet::new();
    for profile in parsed.profiles.values() {
        use crate::domain::reasoning_policy::BoundReasoningEffort;
        if !(1..=32).contains(&profile.priority)
            || (profile.reasoning_effort != BoundReasoningEffort::DEFAULT_WIRE
                && profile.reasoning_effort != profile.effective_reasoning_effort)
            || (profile.effective_reasoning_effort == BoundReasoningEffort::UNSPECIFIED_WIRE
                && profile.reasoning_effort != BoundReasoningEffort::DEFAULT_WIRE)
            || crate::domain::completion_ingress::validate_bound_reasoning_effort(
                &profile.effective_reasoning_effort,
            )
            .is_err()
            || !priorities.insert(profile.priority)
            || profile.provider.trim().is_empty()
            || profile.channel.trim().is_empty()
            || profile.model.trim().is_empty()
            || profile.max_input_tokens == 0
            || !profile
                .output_schema
                .pointer("/properties/category")
                .is_some_and(Value::is_object)
            || parsed
                .settings
                .chunk_overlap_tokens
                .saturating_add(parsed.settings.context_window_tokens)
                >= profile.max_input_tokens
        {
            return Err(runtime_error(
                AttestedWorkerRuntimeStatus::ModerationConfigJsonInvalid,
                ErrorCause::message("moderation profile is incomplete"),
            ));
        }
    }
    if parsed.categories.iter().any(|(code, definition)| {
        code.trim().is_empty() || code.chars().count() > 64 || definition.name.trim().is_empty()
    }) {
        return Err(runtime_error(
            AttestedWorkerRuntimeStatus::ModerationConfigJsonInvalid,
            ErrorCause::message("moderation category definition is invalid"),
        ));
    }
    let mut scheme_ids = HashSet::new();
    for scheme in &parsed.threshold_schemes {
        if !scheme.valid()
            || !scheme_ids.insert(&scheme.id)
            || scheme
                .category_rules
                .keys()
                .any(|code| !parsed.categories.contains_key(code))
        {
            return Err(runtime_error(
                AttestedWorkerRuntimeStatus::ModerationConfigJsonInvalid,
                ErrorCause::message("moderation threshold scheme is invalid or duplicated"),
            ));
        }
    }
    Ok(parsed)
}

pub(crate) fn install(payload_json: &str, expected_sha256: &str) -> AttestedWorkerResult<()> {
    let parsed = compile(payload_json, expected_sha256)?;
    let active = ACTIVE.get_or_init(|| RwLock::new(Arc::new(parsed.clone())));
    let mut guard = active
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = Arc::new(parsed);
    Ok(())
}

fn validate_settings(settings: &ModerationSettings) -> AttestedWorkerResult<()> {
    if settings.max_chunk_tokens == 0
        || settings.chunk_overlap_tokens >= settings.max_chunk_tokens
        || settings.max_chunks == 0
        || settings.max_model_calls == 0
        || settings.max_execution_millis == 0
        || settings.chunk_concurrency == 0
        || settings.max_review_images == 0
        || settings.max_review_image_bytes == 0
        || settings.request_wrapper_reserve_tokens == 0
        || settings.image_input_reserve_tokens == 0
    {
        return Err(runtime_error(
            AttestedWorkerRuntimeStatus::ModerationConfigJsonInvalid,
            ErrorCause::message("moderation settings are outside the supported range"),
        ));
    }
    Ok(())
}

fn default_max_chunk_tokens() -> usize {
    256_000
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModerationThresholdStep {
    pub(crate) threshold_basis_points: u32,
    pub(crate) action: ModerationAction,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModerationThresholdScheme {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) category_rules: HashMap<String, Vec<ModerationThresholdStep>>,
}

impl ModerationThresholdScheme {
    fn valid(&self) -> bool {
        !self.id.trim().is_empty()
            && !self.name.trim().is_empty()
            && !self.category_rules.is_empty()
            && self.category_rules.iter().all(|(category, steps)| {
                !category.trim().is_empty()
                    && !steps.is_empty()
                    && steps.iter().all(|step| {
                        step.threshold_basis_points <= 10_000
                            && step.action.is_threshold_action()
                    })
                    && steps.windows(2).all(|pair| {
                        pair[0].threshold_basis_points < pair[1].threshold_basis_points
                            && pair[0].action.rank() < pair[1].action.rank()
                    })
            })
    }

    pub(crate) fn action_for_decision(
        &self,
        violated: bool,
        category: Option<&str>,
        confidence: f64,
        asynchronous: bool,
    ) -> AttestedWorkerResult<(ModerationAction, u8)> {
        if !violated {
            return Ok((ModerationAction::Allow, 0));
        }
        if !confidence.is_finite() || !(0.0..=1.0).contains(&confidence) || category.is_none() {
            return Err(runtime_error(
                AttestedWorkerRuntimeStatus::ModerationResultInvalid,
                ErrorCause::message("classifier category or confidence is invalid"),
            ));
        }
        let action = category
            .and_then(|value| self.category_rules.get(value))
            .and_then(|steps| {
                steps
                    .iter()
                    .rev()
                    .filter(|step| !asynchronous || step.action != ModerationAction::Block)
                    .find(|step| confidence >= step.threshold_basis_points as f64 / 10_000.0)
            })
            .map(|step| step.action)
            .unwrap_or(ModerationAction::Allow);
        Ok((action, action.classification_level()))
    }

    pub(crate) fn strongest_action(&self, asynchronous: bool) -> ModerationAction {
        self.category_rules
            .values()
            .flatten()
            .filter(|step| !asynchronous || step.action != ModerationAction::Block)
            .map(|step| step.action)
            .fold(ModerationAction::Allow, |current, action| {
                if action.rank() > current.rank() {
                    action
                } else {
                    current
                }
            })
    }
}

impl ActiveModerationConfig {
    pub(crate) fn classifier_profile(
        &self,
        profile: &ModerationProfile,
        scheme: &ModerationThresholdScheme,
    ) -> AttestedWorkerResult<ModerationProfile> {
        let mut selected = profile.clone();
        selected.selected_categories = scheme.category_rules.keys().cloned().collect();
        selected.selected_categories.sort();
        let definitions = selected.selected_categories.iter().map(|code| {
            let definition = self.categories.get(code).ok_or_else(|| runtime_error(
                AttestedWorkerRuntimeStatus::ModerationConfigJsonInvalid,ErrorCause::message("selected category has no published definition"),
            ))?;
            Ok(serde_json::json!({"code": code, "name": definition.name, "description": definition.description}))
        }).collect::<AttestedWorkerResult<Vec<_>>>()?;
        selected.prompt = format!(
            "{}\n\n{}\n\nConfigured category definitions (return the category code):\n{}",
            self.base_prompt,
            self.review_prompt
                .replace("{{categories}}", &selected.selected_categories.join(", ")),
            serde_json::to_string(&definitions).map_err(|error| runtime_error(
                AttestedWorkerRuntimeStatus::ModerationConfigJsonInvalid,
                ErrorCause::source(error),
            ))?
        );
        let category = selected
            .output_schema
            .pointer_mut("/properties/category")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| {
                runtime_error(
                    AttestedWorkerRuntimeStatus::ModerationConfigJsonInvalid,
                    ErrorCause::message("moderation classifier schema has no category property"),
                )
            })?;
        let mut allowed = vec![Value::Null];
        allowed.extend(
            selected
                .selected_categories
                .iter()
                .cloned()
                .map(Value::String),
        );
        category.insert("enum".to_string(), Value::Array(allowed));
        if let Some(category) = selected
            .output_schema
            .pointer_mut("/properties/violations/items/properties/category")
            .and_then(Value::as_object_mut)
        {
            category.insert(
                "enum".to_string(),
                serde_json::json!(selected.selected_categories),
            );
            selected.prompt.push_str("\nReturn every supported violation in violations, each with its own category code, confidence and reason. For clean input return violations=[]. Do not choose policy thresholds or enforcement; those are resolved separately.");
        }
        Ok(selected)
    }

    pub(crate) fn selected_scheme(
        &self,
        scheme_id: &str,
    ) -> AttestedWorkerResult<&ModerationThresholdScheme> {
        let scheme = self
            .threshold_schemes
            .iter()
            .find(|scheme| scheme.id == scheme_id)
            .ok_or_else(|| {
                runtime_error(
                    AttestedWorkerRuntimeStatus::ModerationConfigJsonInvalid,
                    ErrorCause::message("Relay selected a missing moderation threshold scheme"),
                )
            })?;
        if self.profiles.is_empty() {
            return Err(runtime_error(
                AttestedWorkerRuntimeStatus::ModerationConfigJsonInvalid,
                ErrorCause::message(
                    "selected moderation threshold scheme has no classifier profile",
                ),
            ));
        }
        Ok(scheme)
    }
}

pub(crate) fn current() -> AttestedWorkerResult<Arc<ActiveModerationConfig>> {
    ACTIVE
        .get()
        .map(|active| {
            active
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
        })
        .ok_or_else(|| {
            runtime_error(
                AttestedWorkerRuntimeStatus::ModerationConfigUnavailable,
                ErrorCause::message("moderation config has not been installed"),
            )
        })
}

fn hex_sha256(value: &str) -> String {
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn runtime_error(status: AttestedWorkerRuntimeStatus, message: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(status, "load Relay moderation config", message)
}
