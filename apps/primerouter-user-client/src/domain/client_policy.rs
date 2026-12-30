use crate::domain::error::UserClientError;
use primerouter_core::account::ChannelTypeCode;
use primerouter_core::model::CanonicalReasoningEffort;
use primerouter_core::relay::{
    ModerationExecutionMode, PrivateSpaceRouteStatus, RelayRouteScope as LocalKeyRouteScope,
    RelayRouteScopeType as LocalKeyRouteScopeType,
};
use serde::{Deserialize, Serialize};

pub(crate) fn rejects_platform_key(error: &UserClientError) -> bool {
    use crate::domain::error_codes as codes;
    error.remote_error().is_some_and(|remote| {
        matches!(
            remote.biz_code(),
            codes::API_KEY_NOT_FOUND
                | codes::API_KEY_INACTIVE
                | codes::API_KEY_EXPIRED
                | codes::CLIENT_API_KEY_NOT_FOUND
                | codes::CLIENT_API_KEY_INACTIVE
        )
    })
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientPolicySyncStatus {
    pub(crate) syncing: bool,
    pub(crate) failed: bool,
    pub(crate) last_attempt_at: Option<u64>,
    pub(crate) last_success_at: Option<u64>,
    #[serde(skip)]
    pub(crate) platform_key_rejection: Option<UserClientError>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientByokCatalogModel {
    #[serde(default)]
    pub(crate) agent_models: Vec<ClientApiKeyCatalogModel>,
    pub(crate) model: String,
    #[serde(default)]
    pub(crate) display_name: Option<String>,
    #[serde(default, alias = "llmProviderCode")]
    pub(crate) provider_code: Option<String>,
    #[serde(default)]
    pub(crate) max_input_tokens: Option<u64>,
    #[serde(default)]
    pub(crate) supports_image_input: Option<bool>,
    #[serde(default)]
    pub(crate) supported_reasoning_efforts: Vec<String>,
    #[serde(default)]
    pub(crate) speed_modes: Vec<String>,
}

pub(crate) fn deserialize_model_fallbacks<'de, D>(
    deserializer: D,
) -> Result<std::collections::BTreeMap<String, Vec<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw: Option<std::collections::BTreeMap<String, Vec<String>>> =
        Option::deserialize(deserializer)?;
    let mut out = std::collections::BTreeMap::new();
    for (key, list) in raw.unwrap_or_default() {
        let mut targets = Vec::new();
        for item in list {
            let trimmed = item.trim();
            if !trimmed.is_empty() && !targets.iter().any(|existing| existing == trimmed) {
                targets.push(trimmed.to_string());
            }
        }
        let trimmed_key = key.trim();
        if !trimmed_key.is_empty() && !targets.is_empty() {
            out.insert(trimmed_key.to_string(), targets);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientEnterpriseCatalogSummary {
    pub(crate) managed_by_org: bool,
    #[serde(default)]
    pub(crate) org_id: Option<String>,
    #[serde(default)]
    pub(crate) org_name: Option<String>,
    #[serde(default)]
    pub(crate) workspace_id: Option<String>,
    #[serde(default)]
    pub(crate) workspace_name: Option<String>,
    #[serde(default)]
    pub(crate) api_key_expires_at_ms: Option<i64>,
    #[serde(default)]
    pub(crate) org_gateway_base_url: Option<String>,
    #[serde(default)]
    pub(crate) require_central_gateway: bool,
    #[serde(default)]
    pub(crate) allow_platform_fallback: Option<bool>,
    #[serde(default)]
    pub(crate) allowed_speeds: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_model_fallbacks")]
    pub(crate) model_fallbacks: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub(crate) member_budget: Option<serde_json::Value>,
    pub(crate) models: Vec<ClientWorkspaceModel>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientWorkspaceModel {
    model: String,
    display_name: String,
    author_name: Option<String>,
    max_input_tokens: Option<u64>,
    supports_image_input: bool,
    supported_reasoning_efforts: std::collections::BTreeSet<String>,
    speed_modes: std::collections::BTreeSet<String>,
    image_sizes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model_type: Option<primerouter_core::ModelType>,
    effort_variant: Option<ClientModelEffortVariant>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientApiKeyAccessibleCatalog {
    #[serde(default)]
    pub(crate) model_authors: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) model_author_names: std::collections::BTreeMap<String, String>,
    pub(crate) providers: Vec<ClientApiKeyAccessibleProvider>,
    pub(crate) image_model_prices: Vec<ClientImageModelPrice>,
    pub(crate) route_information: Vec<ClientRouteInformation>,
    #[serde(default)]
    pub(crate) managed_by_org: bool,
    #[serde(default)]
    pub(crate) org_id: Option<String>,
    #[serde(default)]
    pub(crate) org_name: Option<String>,
    #[serde(default)]
    pub(crate) workspace_id: Option<String>,
    #[serde(default)]
    pub(crate) workspace_name: Option<String>,
    #[serde(default)]
    pub(crate) api_key_expires_at_ms: Option<i64>,
    #[serde(default)]
    pub(crate) org_gateway_base_url: Option<String>,
    #[serde(default)]
    pub(crate) require_central_gateway: bool,
    #[serde(default)]
    pub(crate) allow_platform_fallback: Option<bool>,
    #[serde(default)]
    pub(crate) allowed_speeds: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_model_fallbacks")]
    pub(crate) model_fallbacks: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub(crate) member_budget: Option<serde_json::Value>,
    #[serde(default)]
    pub(crate) byok_models: Vec<ClientByokCatalogModel>,
}

impl ClientApiKeyAccessibleCatalog {
    pub(crate) fn managed_byok_options(&self) -> impl Iterator<Item = (&str, &ClientApiKeyCatalogModel)> {
        self.byok_models.iter().flat_map(|entry| {
            entry.provider_code.as_deref().into_iter().flat_map(move |provider| {
                entry.agent_models.iter().map(move |model| (provider, model))
            })
        })
    }

    pub(crate) fn enterprise_summary(&self) -> Option<ClientEnterpriseCatalogSummary> {
        if !self.managed_by_org
            && self.org_id.is_none()
            && self.byok_models.is_empty()
            && self.org_gateway_base_url.is_none()
        {
            return None;
        }
        Some(ClientEnterpriseCatalogSummary {
            managed_by_org: self.managed_by_org,
            org_id: self.org_id.clone(),
            org_name: self.org_name.clone(),
            workspace_id: self.workspace_id.clone(),
            workspace_name: self.workspace_name.clone(),
            api_key_expires_at_ms: self.api_key_expires_at_ms,
            org_gateway_base_url: self.org_gateway_base_url.clone(),
            require_central_gateway: self.require_central_gateway,
            allow_platform_fallback: self.allow_platform_fallback,
            allowed_speeds: self.allowed_speeds.clone(),
            model_fallbacks: self.model_fallbacks.clone(),
            member_budget: self.member_budget.clone(),
            models: self.workspace_models(),
        })
    }

    pub(crate) fn workspace_model_names(&self) -> Option<std::collections::BTreeMap<String, String>> {
        self.managed_by_org.then(|| {
            self.workspace_models()
                .into_iter()
                .filter_map(|model| {
                    let name = model
                        .effort_variant
                        .as_ref()
                        .and_then(ClientModelEffortVariant::normalized_display_name)
                        .unwrap_or(model.display_name.trim());
                    if name.is_empty() || name == model.model {
                        return None;
                    }
                    Some((model.model, name.to_owned()))
                })
                .collect()
        })
    }

    pub(crate) fn catalog_model_display_names(&self) -> std::collections::BTreeMap<String, String> {
        let mut names = std::collections::BTreeMap::new();
        let mut record = |id: &str, display_name: &str, fallback: Option<&str>| {
            let id = id.trim();
            if id.is_empty() {
                return;
            }
            let name = display_name.trim();
            let chosen = if !name.is_empty() && name != id {
                Some(name)
            } else {
                fallback
                    .map(str::trim)
                    .filter(|value| !value.is_empty() && *value != id)
            };
            if let Some(chosen) = chosen {
                names.entry(id.to_owned()).or_insert_with(|| chosen.to_owned());
            }
        };
        let record_catalog_model =
            |record: &mut dyn FnMut(&str, &str, Option<&str>), model: &ClientApiKeyCatalogModel| {
                let fallback = model
                    .effort_variant
                    .as_ref()
                    .and_then(ClientModelEffortVariant::normalized_display_name);
                record(&model.model, &model.display_name, fallback);
                if let Some(variant) = model.effort_variant.as_ref()
                    && let Some(base_model) = variant.normalized_base_model()
                    && let Some(base_name) = variant.normalized_display_name()
                {
                    record(base_model, base_name, None);
                }
            };
        for provider in &self.providers {
            for model in &provider.models {
                record_catalog_model(&mut record, model);
            }
            for channel in &provider.channels {
                for model in &channel.models {
                    record_catalog_model(&mut record, model);
                }
                for plan in &channel.plans {
                    for model in &plan.models {
                        record_catalog_model(&mut record, model);
                    }
                }
            }
        }
        for model in &self.byok_models {
            record(
                &model.model,
                model.display_name.as_deref().unwrap_or_default(),
                None,
            );
            for agent_model in &model.agent_models {
                record_catalog_model(&mut record, agent_model);
            }
        }
        for spec in &self.image_model_prices {
            record(&spec.model, &spec.display_name, None);
        }
        names
    }

    // Relay applies workspace permissions before publishing this catalog. Managed providers
    // deliberately omit channels, including for models available only in a private space.
    fn workspace_models(&self) -> Vec<ClientWorkspaceModel> {
        let mut models = std::collections::BTreeMap::<&str, ClientWorkspaceModel>::new();
        let entry = |id: &str, name: &str| ClientWorkspaceModel {
            model: id.to_owned(),
            display_name: name.to_owned(),
            author_name: self
                .model_authors
                .get(id)
                .map(|code| self.model_author_names.get(code).unwrap_or(code).clone()),
            ..Default::default()
        };
        for model in self.providers.iter().flat_map(|provider| &provider.models) {
            let item = models
                .entry(&model.model)
                .or_insert_with(|| entry(&model.model, &model.display_name));
            item.max_input_tokens = item.max_input_tokens.max(model.max_input_tokens);
            item.supports_image_input |= model.supports_image_input;
            item.supported_reasoning_efforts
                .extend(model.supported_reasoning_efforts.iter().cloned());
            if item.effort_variant.is_none() {
                item.effort_variant.clone_from(&model.effort_variant);
            }
            if item.model_type.is_none() {
                item.model_type = model.model_type;
            }
            if let Some(modes) = model.price_summary["serviceTierMultipliers"].as_array() {
                item.speed_modes.extend(
                    modes
                        .iter()
                        .filter_map(|mode| mode["serviceTier"].as_str().map(str::to_owned)),
                );
            }
        }
        for model in &self.byok_models {
            let item = models.entry(&model.model).or_insert_with(|| {
                entry(
                    &model.model,
                    model.display_name.as_deref().unwrap_or(&model.model),
                )
            });
            item.max_input_tokens = item.max_input_tokens.max(model.max_input_tokens);
            item.supports_image_input |= model.supports_image_input == Some(true);
            item.supported_reasoning_efforts
                .extend(model.supported_reasoning_efforts.iter().cloned());
            item.speed_modes.extend(model.speed_modes.iter().cloned());
        }
        for spec in &self.image_model_prices {
            let item = models
                .entry(&spec.model)
                .or_insert_with(|| entry(&spec.model, &spec.display_name));
            if !item.image_sizes.contains(&spec.size) {
                item.image_sizes.push(spec.size.clone());
            }
        }
        for (model, item) in &mut models {
            let speeds = self.model_authors.get(*model).and_then(|author| self.allowed_speeds.get(author));
            item.speed_modes.retain(|mode| speeds.is_some_and(|allowed| allowed.contains(mode)));
        }
        models.into_values().collect()
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientRouteInformation {
    pub(crate) provider_code: String,
    pub(crate) channel_id: String,
    pub(crate) channel_code: String,
    pub(crate) plan_id: Option<String>,
    pub(crate) private_space_id: Option<String>,
    pub(crate) moderation: ClientModerationPreview,
    pub(crate) models: Vec<ClientModelSupply>,
    pub(crate) images: Vec<ClientImageSupply>,
    pub(crate) observed_at: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientModerationPreview {
    pub(crate) default_decision: ClientReviewDecision,
    #[serde(default)]
    pub(crate) review_targets: Vec<ClientReviewTarget>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientReviewTarget {
    pub(crate) priority: u32,
    pub(crate) provider_code: String,
    pub(crate) provider_name: String,
    pub(crate) channel_code: String,
    pub(crate) channel_name: String,
    pub(crate) model: String,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ReviewDecisionSource {
    PolicyDisabled,
    UserRule,
    UserDefault,
    ChannelRule,
    Default,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ReviewRuleLogic {
    All,
    Any,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientReviewDecision {
    pub(crate) source: ReviewDecisionSource,
    pub(crate) matched_rule_order: Option<u32>,
    pub(crate) plan: ClientReviewPlan,
    pub(crate) violation_lookback_days: Option<u32>,
    pub(crate) rules: Vec<ClientReviewRule>,
    pub(crate) default_plan: Option<ClientReviewPlan>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientReviewRule {
    pub(crate) order: u32,
    pub(crate) logic: ReviewRuleLogic,
    pub(crate) matched: bool,
    pub(crate) selected: bool,
    pub(crate) plan: ClientReviewPlan,
    pub(crate) conditions: Vec<ClientReviewCondition>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientReviewCondition {
    pub(crate) field: String,
    pub(crate) operator: String,
    pub(crate) value: serde_json::Value,
    pub(crate) actual: Option<serde_json::Value>,
    pub(crate) category: String,
    pub(crate) matched: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientReviewPlan {
    pub(crate) mode: ModerationExecutionMode,
    pub(crate) sample_rate_basis_points: u32,
    pub(crate) billing_multiplier: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientModelSupply {
    pub(crate) model: String,
    pub(crate) minimum_ratio: Option<serde_json::Value>,
    #[serde(default)]
    pub(crate) median_ratio: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientImageSupply {
    pub(crate) image_model_spec_id: String,
    pub(crate) minimum_unit_price_usd: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientApiKeyAccessibleProvider {
    pub(crate) llm_provider_id: String,
    pub(crate) provider_code: String,
    pub(crate) llm_provider_name: String,
    pub(crate) all_models_allowed: bool,
    pub(crate) models: Vec<ClientApiKeyCatalogModel>,
    pub(crate) channels: Vec<ClientApiKeyAccessibleChannel>,
    pub(crate) sort_order: i32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientApiKeyAccessibleChannel {
    pub(crate) channel_id: String,
    pub(crate) channel_code: String,
    pub(crate) channel_name: String,
    pub(crate) channel_type_code: ChannelTypeCode,
    pub(crate) channel_type_name: String,
    pub(crate) all_models_allowed: bool,
    pub(crate) models: Vec<ClientApiKeyCatalogModel>,
    pub(crate) plans: Vec<ClientApiKeyAccessiblePlan>,
    #[serde(default)]
    pub(crate) allowed_upstream_domains: Vec<String>,
    pub(crate) sort_order: i32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientApiKeyAccessiblePlan {
    pub(crate) plan_id: String,
    pub(crate) plan_code: String,
    pub(crate) plan_name: String,
    pub(crate) all_models_allowed: bool,
    pub(crate) models: Vec<ClientApiKeyCatalogModel>,
    pub(crate) sort_order: i32,
}

#[derive(Debug, Clone, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientModelEffortVariant {
    pub(crate) base_model: String,
    pub(crate) base_display_name: String,
    pub(crate) effort: String,
    #[serde(default)]
    pub(crate) is_default: bool,
}

impl ClientModelEffortVariant {
    pub(crate) fn normalized_base_model(&self) -> Option<&str> {
        let value = self.base_model.trim();
        (!value.is_empty()).then_some(value)
    }

    pub(crate) fn normalized_display_name(&self) -> Option<&str> {
        let value = self.base_display_name.trim();
        (!value.is_empty()).then_some(value)
    }

    pub(crate) fn normalized_effort(&self) -> Option<String> {
        let value = self.effort.trim().to_ascii_lowercase();
        (!value.is_empty()).then_some(value)
    }
}

#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub(crate) struct EffortVariantGroup {
    pub(crate) variants: std::collections::BTreeMap<String, String>,
    pub(crate) default_model: Option<String>,
}

/// Client-local Codex reasoning effort preset (keeps `ultra`/`persistent`
/// strictly outside public canonical `ReasoningEffort` per architecture rules).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum CodexEffortPreset {
    Canonical(CanonicalReasoningEffort),
    Ultra,
    Persistent,
}

impl CodexEffortPreset {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("ultra") {
            Some(Self::Ultra)
        } else if trimmed.eq_ignore_ascii_case("persistent") {
            Some(Self::Persistent)
        } else {
            CanonicalReasoningEffort::parse(trimmed).map(Self::Canonical)
        }
    }

    pub(crate) const fn sort_rank(self) -> usize {
        match self {
            Self::Canonical(CanonicalReasoningEffort::None) => 0,
            Self::Canonical(CanonicalReasoningEffort::Minimal) => 1,
            Self::Canonical(CanonicalReasoningEffort::Low) => 2,
            Self::Canonical(CanonicalReasoningEffort::Medium) => 3,
            Self::Canonical(CanonicalReasoningEffort::High) => 4,
            Self::Canonical(CanonicalReasoningEffort::Xhigh) => 5,
            Self::Canonical(CanonicalReasoningEffort::Max) => 6,
            Self::Ultra => 7,
            Self::Persistent => 8,
            Self::Canonical(CanonicalReasoningEffort::Disabled) => usize::MAX,
        }
    }

    pub(crate) const fn description(self) -> &'static str {
        match self {
            Self::Canonical(CanonicalReasoningEffort::None) => "Disable reasoning",
            Self::Canonical(CanonicalReasoningEffort::Minimal) => {
                "Fastest responses with minimal reasoning"
            }
            Self::Canonical(CanonicalReasoningEffort::Low) => {
                "Fast responses with lighter reasoning"
            }
            Self::Canonical(CanonicalReasoningEffort::Medium) => {
                "Balances speed and reasoning depth for everyday tasks"
            }
            Self::Canonical(CanonicalReasoningEffort::High) => {
                "Greater reasoning depth for complex problems"
            }
            Self::Canonical(CanonicalReasoningEffort::Xhigh) => {
                "Extra high reasoning depth for complex problems"
            }
            Self::Canonical(CanonicalReasoningEffort::Max) => {
                "Maximum reasoning depth for the hardest problems"
            }
            Self::Ultra => "Maximum reasoning with automatic task delegation",
            Self::Persistent => "Keep working on long-running tasks",
            Self::Canonical(CanonicalReasoningEffort::Disabled) => "Disable reasoning",
        }
    }
}

pub(crate) fn effort_sort_rank(effort: &str) -> usize {
    CodexEffortPreset::parse(effort)
        .map(CodexEffortPreset::sort_rank)
        .unwrap_or(usize::MAX)
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientApiKeyCatalogModel {
    pub(crate) model_id: String,
    pub(crate) max_input_tokens: Option<u64>,
    pub(crate) model: String,
    pub(crate) display_name: String,
    #[serde(default)]
    pub(crate) price_summary: serde_json::Value,
    pub(crate) supported_reasoning_efforts: Vec<String>,
    pub(crate) reasoning_capabilities:
        std::collections::BTreeMap<String, ClientReasoningCapability>,
    pub(crate) sort_order: i32,
    #[serde(default)]
    pub(crate) api_key_max_sell_ratio: Option<serde_json::Value>,
    #[serde(default)]
    pub(crate) api_key_model_price_override: bool,
    #[serde(default)]
    pub(crate) api_key_price_source: String,
    #[serde(default)]
    pub(crate) supports_image_input: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) model_type: Option<primerouter_core::ModelType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) effort_variant: Option<ClientModelEffortVariant>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientReasoningCapability {
    #[serde(default)]
    pub supports_reasoning: Option<bool>,
    #[serde(default)]
    pub can_disable_reasoning: Option<bool>,
    #[serde(default)]
    pub efforts_configured: bool,
    #[serde(default)]
    pub supported_efforts: Vec<String>,
    pub default_effort: Option<String>,
    #[serde(default)]
    pub accepts_default: bool,
    #[serde(default)]
    pub thinking_modes: Vec<String>,
}

impl ClientReasoningCapability {
    pub(crate) fn merge(&mut self, other: &Self) {
        // A model shared by several routes cannot advertise a capability that
        // is unknown or contradicted on another eligible route.
        if self.supports_reasoning != other.supports_reasoning {
            self.supports_reasoning = None;
        }
        if self.can_disable_reasoning != other.can_disable_reasoning {
            self.can_disable_reasoning = None;
        }
        self.thinking_modes
            .retain(|mode| other.thinking_modes.contains(mode));
        self.efforts_configured &= other.efforts_configured;
        if self.efforts_configured {
            self.supported_efforts
                .extend(other.supported_efforts.clone());
            self.supported_efforts
                .retain(|effort| !effort.eq_ignore_ascii_case(CanonicalReasoningEffort::None.as_str()));
            self.supported_efforts.sort();
            self.supported_efforts.dedup();
            if self.default_effort.is_none() {
                self.default_effort.clone_from(&other.default_effort);
            }
            if self
                .default_effort
                .as_deref()
                .is_some_and(|effort| effort.eq_ignore_ascii_case(CanonicalReasoningEffort::None.as_str()))
            {
                self.default_effort = None;
            }
        } else {
            self.supported_efforts.clear();
            self.default_effort = None;
        }
        self.accepts_default |= other.accepts_default;
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientImageModelPrice {
    pub(crate) provider_code: String,
    pub(crate) image_model_spec_id: String,
    pub(crate) model_id: String,
    pub(crate) model: String,
    pub(crate) display_name: String,
    pub(crate) size: String,

    pub(crate) unit_price_usd: serde_json::Value,
    pub(crate) input_text_unit_price_usd: Option<serde_json::Value>,
    pub(crate) input_image_unit_price_usd: Option<serde_json::Value>,
    pub(crate) cache_read_text_unit_price_usd: Option<serde_json::Value>,
    pub(crate) cache_read_image_unit_price_usd: Option<serde_json::Value>,
    pub(crate) sort_order: i32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientLocalKeyRouteOptions {
    pub(crate) routes: Vec<ClientLocalKeyRouteOption>,
    pub(crate) private_spaces: Vec<ClientPrivateSpaceIdentity>,
    pub(crate) image_specs: Vec<ClientLocalKeyImageSpecOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) enterprise: Option<ClientEnterpriseCatalogSummary>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientPrivateSpaceIdentity {
    pub(crate) private_space_id: String,
    pub(crate) space_code: String,
    pub(crate) space_name: String,
    pub(crate) member_status: String,
    pub(crate) space_status: String,
    pub(crate) access_configured: bool,
    pub(crate) route_status: PrivateSpaceRouteStatus,
    pub(crate) reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientLocalKeyRouteOption {
    pub(crate) id: String,
    pub(crate) source_type: ClientLocalKeyRouteSource,
    pub(crate) provider_code: String,
    pub(crate) provider_name: String,
    pub(crate) channel_code: String,
    pub(crate) channel_name: String,
    pub(crate) plan_code: Option<String>,
    pub(crate) plan_name: Option<String>,
    pub(crate) private_space_id: Option<String>,
    pub(crate) private_space_code: Option<String>,
    pub(crate) private_space_name: Option<String>,
    pub(crate) price_acceptance_mode: Option<ClientPrivateSpacePriceAcceptanceMode>,
    pub(crate) accepted_max_sell_ratio: Option<serde_json::Value>,
    pub(crate) maximum_price_ratio: Option<serde_json::Value>,
    pub(crate) models: Vec<ClientLocalKeyModelOption>,
    pub(crate) scope: LocalKeyRouteScope,
    pub(crate) information: Option<ClientRouteInformation>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ClientLocalKeyRouteSource {
    PublicMarket,
    PrivateChannel,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ClientPrivateSpacePriceAcceptanceMode {
    LockedAtAcceptance,
    FollowApiKeyCap,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientLocalKeyModelOption {
    pub(crate) model: String,
    pub(crate) max_input_tokens: Option<u64>,
    pub(crate) display_name: String,
    pub(crate) price_summary: serde_json::Value,
    pub(crate) price_ratio: Option<serde_json::Value>,
    pub(crate) price_ratio_overridden: bool,
    pub(crate) price_source: String,
    pub(crate) supports_image_input: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) model_type: Option<primerouter_core::ModelType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) effort_variant: Option<ClientModelEffortVariant>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientLocalKeyImageSpecOption {
    pub(crate) image_model_spec_id: String,
    pub(crate) model_id: String,
    pub(crate) model: String,
    pub(crate) display_name: String,
    pub(crate) size: String,

    pub(crate) unit_price_usd: Option<serde_json::Value>,
    pub(crate) input_text_unit_price_usd: Option<serde_json::Value>,
    pub(crate) input_image_unit_price_usd: Option<serde_json::Value>,
    pub(crate) cache_read_text_unit_price_usd: Option<serde_json::Value>,
    pub(crate) cache_read_image_unit_price_usd: Option<serde_json::Value>,
    pub(crate) sort_order: i32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientApiKeyPrivateSpaceCoverage {
    pub(crate) spaces: Vec<ClientApiKeyPrivateSpaceCoverageSpace>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientApiKeyPrivateSpaceCoverageSpace {
    pub(crate) private_space_id: String,
    pub(crate) space_code: String,
    pub(crate) space_name: String,
    pub(crate) member_status: String,
    pub(crate) space_status: String,
    pub(crate) access_configured: bool,
    #[serde(default)]
    pub(crate) price_acceptance_mode: Option<ClientPrivateSpacePriceAcceptanceMode>,
    #[serde(default)]
    pub(crate) accepted_max_sell_ratio: Option<serde_json::Value>,
    pub(crate) route_status: PrivateSpaceRouteStatus,
    pub(crate) routable_route_count: i32,
    pub(crate) reasons: Vec<String>,
    pub(crate) routes: Vec<ClientApiKeyPrivateSpaceCoverageRoute>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientApiKeyPrivateSpaceCoverageRoute {
    pub(crate) llm_provider_id: String,
    pub(crate) llm_provider_code: String,
    pub(crate) llm_provider_name: String,
    pub(crate) channel_id: String,
    pub(crate) channel_code: String,
    pub(crate) channel_name: String,
    pub(crate) plan_id: Option<String>,
    pub(crate) plan_name: Option<String>,
    pub(crate) status: PrivateSpaceRouteStatus,
    pub(crate) all_models_allowed: bool,
    pub(crate) models: Vec<String>,
    pub(crate) model_price_ratios: std::collections::BTreeMap<String, Option<serde_json::Value>>,
    pub(crate) model_price_override_models: Vec<String>,
    pub(crate) model_price_sources: std::collections::BTreeMap<String, String>,
    pub(crate) default_price_source: String,
    pub(crate) image_generation_enabled: bool,
    pub(crate) image_prices: Vec<ClientApiKeyPrivateSpaceCoverageImagePrice>,
    #[serde(default)]
    pub(crate) seller_price_ratio: Option<serde_json::Value>,
    #[serde(default)]
    pub(crate) api_key_max_sell_ratio: Option<serde_json::Value>,
    #[serde(default)]
    pub(crate) allowed_upstream_domains: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientApiKeyPrivateSpaceCoverageImagePrice {
    pub(crate) image_model_spec_id: String,
    pub(crate) model_id: String,
    pub(crate) model: String,
    pub(crate) display_name: String,
    pub(crate) size: String,

    pub(crate) unit_price_usd: serde_json::Value,
}

pub(crate) fn local_key_route_options(
    catalog: &ClientApiKeyAccessibleCatalog,
) -> Vec<ClientLocalKeyRouteOption> {
    let mut routes = Vec::new();
    for provider in sorted_accessible_providers(&catalog.providers) {
        for channel in sorted_accessible_channels(&provider.channels) {
            if channel.plans.is_empty() {
                push_public_route(&mut routes, provider, channel, None, catalog);
                continue;
            }

            for plan in sorted_accessible_plans(&channel.plans) {
                push_public_route(&mut routes, provider, channel, Some(plan), catalog);
            }
        }
    }
    routes
}

pub(crate) fn private_space_route_options(
    catalog: &ClientApiKeyAccessibleCatalog,
    coverage: &ClientApiKeyPrivateSpaceCoverage,
) -> Vec<ClientLocalKeyRouteOption> {
    let mut routes = Vec::new();
    for space in &coverage.spaces {
        if space.routable_route_count <= 0 || space.route_status == PrivateSpaceRouteStatus::Unroutable {
            continue;
        }
        for route in &space.routes {
            if route.status == PrivateSpaceRouteStatus::Unroutable {
                continue;
            }
            let Some(provider_code) = non_empty(&route.llm_provider_code) else {
                continue;
            };
            let Some(channel_code) = non_empty(&route.channel_code) else {
                continue;
            };
            let catalog_models = catalog_models_for_private_route(catalog, route);
            let models = if route.all_models_allowed {
                catalog_models
            } else {
                catalog_models
                    .into_iter()
                    .filter(|model| route.models.iter().any(|allowed| allowed == &model.model))
                    .collect()
            };
            if models.is_empty() {
                continue;
            }
            let plan_code = coverage_plan_code(catalog, route);
            if route.plan_id.is_some() && plan_code.is_none() {
                continue;
            }
            let scope = LocalKeyRouteScope {
                scope_type: LocalKeyRouteScopeType::PrivateSpace,
                provider_code: Some(provider_code.clone()),
                channel_code: Some(channel_code.clone()),
                plan_code: plan_code.clone(),
                private_space_id: Some(space.private_space_id.clone()),
                private_space_code: Some(space.space_code.clone()),
                org_byok_pool_id: None,
                all_models_allowed: true,
                models: Vec::new(),
            };
            let Ok(scope) = scope.normalized() else {
                continue;
            };
            routes.push(ClientLocalKeyRouteOption {
                id: scope_id(&scope),
                source_type: ClientLocalKeyRouteSource::PrivateChannel,
                information: route_information(
                    catalog,
                    &provider_code,
                    &channel_code,
                    route.plan_id.as_deref(),
                    Some(&space.private_space_id),
                ),
                provider_code,
                provider_name: preferred_name(&route.llm_provider_name, &route.llm_provider_code),
                channel_code,
                channel_name: preferred_name(&route.channel_name, &route.channel_code),
                plan_code: plan_code.clone(),
                plan_name: route.plan_name.clone(),
                private_space_id: Some(space.private_space_id.clone()),
                private_space_code: Some(space.space_code.clone()),
                private_space_name: Some(space.space_name.clone()),
                price_acceptance_mode: space.price_acceptance_mode,
                accepted_max_sell_ratio: space.accepted_max_sell_ratio.clone(),
                maximum_price_ratio: route.api_key_max_sell_ratio.clone(),
                models,
                scope,
            });
        }
    }
    routes
}

pub(crate) fn catalog_model_providers(
    catalog: &ClientApiKeyAccessibleCatalog,
    coverage: &ClientApiKeyPrivateSpaceCoverage,
    requested_provider: Option<&str>,
) -> std::collections::BTreeMap<String, std::collections::BTreeSet<String>> {
    let mut result =
        std::collections::BTreeMap::<String, std::collections::BTreeSet<String>>::new();
    let mut add = |provider: &str, model: &str| {
        let provider = provider.trim();
        let model = model.trim();
        if provider.is_empty() || model.is_empty() {
            return;
        }
        if requested_provider.is_some_and(|value| !value.eq_ignore_ascii_case(provider)) {
            return;
        }
        result
            .entry(model.to_string())
            .or_default()
            .insert(provider.to_string());
    };
    for provider in &catalog.providers {
        for model in provider
            .models
            .iter()
            .chain(provider.channels.iter().flat_map(|channel| {
                channel
                    .models
                    .iter()
                    .chain(channel.plans.iter().flat_map(|plan| plan.models.iter()))
            }))
        {
            add(&provider.provider_code, &model.model);
        }
    }
    for image in &catalog.image_model_prices {
        add(&image.provider_code, &image.model);
    }
    for byok in &catalog.byok_models {
        let provider = byok
            .provider_code
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("custom");
        add(provider, &byok.model);
    }
    for space in &coverage.spaces {
        if space.route_status == PrivateSpaceRouteStatus::Unroutable {
            continue;
        }
        for route in &space.routes {
            if route.status == PrivateSpaceRouteStatus::Unroutable {
                continue;
            }
            let Some(provider_code) = non_empty(&route.llm_provider_code) else {
                continue;
            };
            for model in &route.models {
                add(&provider_code, model);
            }
            for image in &route.image_prices {
                add(&provider_code, &image.model);
            }
            if route.all_models_allowed {
                for model in catalog_models_for_private_route(catalog, route) {
                    add(&provider_code, &model.model);
                }
            }
        }
    }
    result
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CatalogAllowedDomains {
    pub(crate) by_provider_model:
        std::collections::BTreeMap<(String, String), std::collections::BTreeSet<String>>,
    pub(crate) by_provider:
        std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
}

pub(crate) fn catalog_allowed_domains(
    catalog: &ClientApiKeyAccessibleCatalog,
    coverage: &ClientApiKeyPrivateSpaceCoverage,
    requested_provider: Option<&str>,
) -> CatalogAllowedDomains {
    let mut result = CatalogAllowedDomains::default();
    let mut record = |provider: &str, model: Option<&str>, domains: &[String]| {
        let provider_key = provider.trim().to_ascii_lowercase();
        if provider_key.is_empty() {
            return;
        }
        if requested_provider.is_some_and(|value| !value.eq_ignore_ascii_case(&provider_key)) {
            return;
        }
        let cleaned: Vec<String> = domains
            .iter()
            .map(|domain| domain.trim())
            .filter(|domain| !domain.is_empty())
            .map(str::to_string)
            .collect();
        if cleaned.is_empty() {
            return;
        }
        let provider_entry = result.by_provider.entry(provider_key.clone()).or_default();
        for domain in &cleaned {
            provider_entry.insert(domain.clone());
        }
        if let Some(model) = model.map(str::trim).filter(|value| !value.is_empty()) {
            let entry = result
                .by_provider_model
                .entry((provider_key, model.to_string()))
                .or_default();
            for domain in cleaned {
                entry.insert(domain);
            }
        }
    };

    for provider in &catalog.providers {
        for channel in &provider.channels {
            if channel.allowed_upstream_domains.is_empty() {
                continue;
            }
            record(
                &provider.provider_code,
                None,
                &channel.allowed_upstream_domains,
            );
            for model in channel
                .models
                .iter()
                .chain(channel.plans.iter().flat_map(|plan| plan.models.iter()))
            {
                record(
                    &provider.provider_code,
                    Some(&model.model),
                    &channel.allowed_upstream_domains,
                );
            }
        }
    }

    for space in &coverage.spaces {
        if space.route_status == PrivateSpaceRouteStatus::Unroutable {
            continue;
        }
        for route in &space.routes {
            if route.status == PrivateSpaceRouteStatus::Unroutable || route.allowed_upstream_domains.is_empty() {
                continue;
            }
            let Some(provider_code) = non_empty(&route.llm_provider_code) else {
                continue;
            };
            record(&provider_code, None, &route.allowed_upstream_domains);
            for model in &route.models {
                record(&provider_code, Some(model), &route.allowed_upstream_domains);
            }
            for image in &route.image_prices {
                record(
                    &provider_code,
                    Some(&image.model),
                    &route.allowed_upstream_domains,
                );
            }
            if route.all_models_allowed {
                for model in catalog_models_for_private_route(catalog, route) {
                    record(
                        &provider_code,
                        Some(&model.model),
                        &route.allowed_upstream_domains,
                    );
                }
            }
        }
    }

    result
}

pub(crate) fn catalog_byok_models(
    catalog: &ClientApiKeyAccessibleCatalog,
) -> std::collections::BTreeSet<String> {
    let mut models = std::collections::BTreeSet::new();
    for entry in &catalog.byok_models {
        let model = entry.model.trim();
        if !model.is_empty() {
            models.insert(model.to_string());
        }
        for agent_model in &entry.agent_models {
            let name = agent_model.model.trim();
            if !name.is_empty() {
                models.insert(name.to_string());
            }
        }
    }
    models
}

pub(crate) fn catalog_effort_variant_groups(
    catalog: &ClientApiKeyAccessibleCatalog,
    coverage: &ClientApiKeyPrivateSpaceCoverage,
    requested_provider: Option<&str>,
) -> std::collections::BTreeMap<String, EffortVariantGroup> {
    let mut non_variant_models = std::collections::BTreeSet::<String>::new();
    let mut variant_entries = Vec::<(String, ClientModelEffortVariant)>::new();
    let mut observe = |provider: &str, model: &str, variant: Option<&ClientModelEffortVariant>| {
        let provider = provider.trim();
        let model = model.trim();
        if provider.is_empty() || model.is_empty() {
            return;
        }
        if requested_provider.is_some_and(|value| !value.eq_ignore_ascii_case(provider)) {
            return;
        }
        if let Some(variant) = variant
            && variant.normalized_base_model().is_some()
            && variant.normalized_effort().is_some()
        {
            variant_entries.push((model.to_string(), variant.clone()));
        } else {
            non_variant_models.insert(model.to_string());
        }
    };
    for provider in &catalog.providers {
        for model in provider
            .models
            .iter()
            .chain(provider.channels.iter().flat_map(|channel| {
                channel
                    .models
                    .iter()
                    .chain(channel.plans.iter().flat_map(|plan| plan.models.iter()))
            }))
        {
            observe(
                &provider.provider_code,
                &model.model,
                model.effort_variant.as_ref(),
            );
        }
    }
    for (provider, model) in catalog.managed_byok_options() {
        observe(provider, &model.model, model.effort_variant.as_ref());
    }
    for image in &catalog.image_model_prices {
        observe(&image.provider_code, &image.model, None);
    }
    for space in &coverage.spaces {
        if space.route_status == PrivateSpaceRouteStatus::Unroutable {
            continue;
        }
        for route in &space.routes {
            if route.status == PrivateSpaceRouteStatus::Unroutable {
                continue;
            }
            let Some(provider_code) = non_empty(&route.llm_provider_code) else {
                continue;
            };
            let private_models = catalog_models_for_private_route(catalog, route);
            let allowed_models: Vec<_> = if route.all_models_allowed {
                private_models
            } else {
                private_models
                    .into_iter()
                    .filter(|model| route.models.iter().any(|allowed| allowed == &model.model))
                    .collect()
            };
            for model in &allowed_models {
                observe(&provider_code, &model.model, model.effort_variant.as_ref());
            }
            if !route.all_models_allowed {
                for model_name in &route.models {
                    if !allowed_models
                        .iter()
                        .any(|candidate| &candidate.model == model_name)
                    {
                        observe(&provider_code, model_name, None);
                    }
                }
            }
            for image in &route.image_prices {
                observe(&provider_code, &image.model, None);
            }
        }
    }

    let mut groups = std::collections::BTreeMap::<String, EffortVariantGroup>::new();
    for (exact_model, variant) in variant_entries {
        let Some(base_model) = variant.normalized_base_model() else {
            continue;
        };
        if non_variant_models.contains(base_model) {
            continue;
        }
        let Some(effort) = variant.normalized_effort() else {
            continue;
        };
        let group = groups.entry(base_model.to_string()).or_default();
        group.variants.insert(effort, exact_model.clone());
        if variant.is_default {
            group.default_model = Some(exact_model);
        }
    }
    groups
}

pub(crate) fn catalog_allowed_text_models(
    catalog: &ClientApiKeyAccessibleCatalog,
    coverage: &ClientApiKeyPrivateSpaceCoverage,
    requested_provider: Option<&str>,
) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::<String>::new();
    let mut result = Vec::new();
    let mut push_model = |provider: &str, model: &str| {
        let provider = provider.trim();
        let model = model.trim();
        if provider.is_empty() || model.is_empty() {
            return;
        }
        if requested_provider.is_some_and(|value| !value.eq_ignore_ascii_case(provider)) {
            return;
        }
        if seen.insert(model.to_string()) {
            result.push(model.to_string());
        }
    };
    for provider in sorted_accessible_providers(&catalog.providers) {
        let mut provider_models = provider.models.iter().collect::<Vec<_>>();
        provider_models.sort_by(|left, right| {
            left.sort_order
                .cmp(&right.sort_order)
                .then_with(|| left.model.cmp(&right.model))
        });
        for model in provider_models {
            push_model(&provider.provider_code, &model.model);
        }
        for channel in sorted_accessible_channels(&provider.channels) {
            let mut channel_models = channel.models.iter().collect::<Vec<_>>();
            channel_models.sort_by(|left, right| {
                left.sort_order
                    .cmp(&right.sort_order)
                    .then_with(|| left.model.cmp(&right.model))
            });
            for model in channel_models {
                push_model(&provider.provider_code, &model.model);
            }
            for plan in sorted_accessible_plans(&channel.plans) {
                let mut plan_models = plan.models.iter().collect::<Vec<_>>();
                plan_models.sort_by(|left, right| {
                    left.sort_order
                        .cmp(&right.sort_order)
                        .then_with(|| left.model.cmp(&right.model))
                });
                for model in plan_models {
                    push_model(&provider.provider_code, &model.model);
                }
            }
        }
    }
    for byok in &catalog.byok_models {
        let provider = byok
            .provider_code
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("custom");
        push_model(provider, &byok.model);
    }
    for space in &coverage.spaces {
        if space.route_status == PrivateSpaceRouteStatus::Unroutable {
            continue;
        }
        for route in &space.routes {
            if route.status == PrivateSpaceRouteStatus::Unroutable {
                continue;
            }
            let Some(provider_code) = non_empty(&route.llm_provider_code) else {
                continue;
            };
            if route.all_models_allowed {
                for model in catalog_models_for_private_route(catalog, route) {
                    push_model(&provider_code, &model.model);
                }
            } else {
                for model in &route.models {
                    push_model(&provider_code, model);
                }
            }
        }
    }
    result
}

pub(crate) fn catalog_model_reasoning_capabilities(
    catalog: &ClientApiKeyAccessibleCatalog,
    coverage: &ClientApiKeyPrivateSpaceCoverage,
    requested_provider: Option<&str>,
) -> std::collections::BTreeMap<String, std::collections::BTreeMap<String, ClientReasoningCapability>>
{
    let mut result = std::collections::BTreeMap::<
        String,
        std::collections::BTreeMap<String, ClientReasoningCapability>,
    >::new();
    let mut observe = |provider: &str, model: &ClientApiKeyCatalogModel| {
        let provider = provider.trim();
        let name = model.model.trim();
        if provider.is_empty() || name.is_empty() || model.reasoning_capabilities.is_empty() {
            return;
        }
        if requested_provider.is_some_and(|value| !value.eq_ignore_ascii_case(provider)) {
            return;
        }
        let ops = result.entry(name.to_string()).or_default();
        for (operation, capability) in &model.reasoning_capabilities {
            ops.entry(operation.clone())
                .and_modify(|existing| existing.merge(capability))
                .or_insert_with(|| capability.clone());
        }
    };
    for provider in &catalog.providers {
        for model in provider
            .models
            .iter()
            .chain(provider.channels.iter().flat_map(|channel| {
                channel
                    .models
                    .iter()
                    .chain(channel.plans.iter().flat_map(|plan| plan.models.iter()))
            }))
        {
            observe(&provider.provider_code, model);
        }
    }
    for (provider, model) in catalog.managed_byok_options() {
        observe(provider, model);
    }
    for space in &coverage.spaces {
        if space.route_status == PrivateSpaceRouteStatus::Unroutable {
            continue;
        }
        for route in &space.routes {
            if route.status == PrivateSpaceRouteStatus::Unroutable {
                continue;
            }
            let Some(provider_code) = non_empty(&route.llm_provider_code) else {
                continue;
            };
            for model in catalog_raw_models_for_private_route(catalog, route) {
                if route.all_models_allowed
                    || route.models.iter().any(|allowed| allowed == &model.model)
                {
                    observe(&provider_code, model);
                }
            }
        }
    }
    result
}

fn catalog_raw_models_for_private_route<'a>(
    catalog: &'a ClientApiKeyAccessibleCatalog,
    route: &ClientApiKeyPrivateSpaceCoverageRoute,
) -> &'a [ClientApiKeyCatalogModel] {
    let Some(provider) = catalog.providers.iter().find(|provider| {
        provider
            .provider_code
            .eq_ignore_ascii_case(route.llm_provider_code.trim())
    }) else {
        return &[];
    };
    let Some(channel) = provider.channels.iter().find(|channel| {
        channel
            .channel_code
            .eq_ignore_ascii_case(route.channel_code.trim())
    }) else {
        return &[];
    };
    match route
        .plan_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(plan_id) => channel
            .plans
            .iter()
            .find(|plan| plan.plan_id == plan_id)
            .map(|plan| plan.models.as_slice())
            .unwrap_or(&[]),
        None => channel.models.as_slice(),
    }
}

pub(crate) fn sorted_accessible_providers(
    providers: &[ClientApiKeyAccessibleProvider],
) -> Vec<&ClientApiKeyAccessibleProvider> {
    let mut providers = providers.iter().collect::<Vec<_>>();
    providers.sort_by(|left, right| {
        left.sort_order
            .cmp(&right.sort_order)
            .then_with(|| left.provider_code.cmp(&right.provider_code))
    });
    providers
}

pub(crate) fn sorted_accessible_channels(
    channels: &[ClientApiKeyAccessibleChannel],
) -> Vec<&ClientApiKeyAccessibleChannel> {
    let mut channels = channels.iter().collect::<Vec<_>>();
    channels.sort_by(|left, right| {
        left.sort_order
            .cmp(&right.sort_order)
            .then_with(|| left.channel_code.cmp(&right.channel_code))
    });
    channels
}

pub(crate) fn sorted_accessible_plans(
    plans: &[ClientApiKeyAccessiblePlan],
) -> Vec<&ClientApiKeyAccessiblePlan> {
    let mut plans = plans.iter().collect::<Vec<_>>();
    plans.sort_by(|left, right| {
        left.sort_order
            .cmp(&right.sort_order)
            .then_with(|| left.plan_name.cmp(&right.plan_name))
            .then_with(|| left.plan_id.cmp(&right.plan_id))
    });
    plans
}

fn push_public_route(
    routes: &mut Vec<ClientLocalKeyRouteOption>,
    provider: &ClientApiKeyAccessibleProvider,
    channel: &ClientApiKeyAccessibleChannel,
    plan: Option<&ClientApiKeyAccessiblePlan>,
    catalog: &ClientApiKeyAccessibleCatalog,
) {
    let scope = LocalKeyRouteScope {
        scope_type: if plan.is_some() {
            LocalKeyRouteScopeType::Plan
        } else {
            LocalKeyRouteScopeType::Channel
        },
        provider_code: Some(provider.provider_code.clone()),
        channel_code: Some(channel.channel_code.clone()),
        plan_code: plan.map(|value| value.plan_code.clone()),
        private_space_id: None,
        private_space_code: None,
        org_byok_pool_id: None,
        all_models_allowed: true,
        models: Vec::new(),
    };
    let Ok(scope) = scope.normalized() else {
        return;
    };
    let models =
        model_options(plan.map_or(channel.models.as_slice(), |value| value.models.as_slice()));
    if models.is_empty() {
        return;
    }
    let maximum_price_ratio = maximum_model_price_ratio(&models);
    routes.push(ClientLocalKeyRouteOption {
        id: scope_id(&scope),
        source_type: ClientLocalKeyRouteSource::PublicMarket,
        information: route_information(
            catalog,
            &provider.provider_code,
            &channel.channel_code,
            plan.map(|value| value.plan_id.as_str()),
            None,
        ),
        provider_code: provider.provider_code.clone(),
        provider_name: preferred_name(&provider.llm_provider_name, &provider.provider_code),
        channel_code: channel.channel_code.clone(),
        channel_name: preferred_name(&channel.channel_name, &channel.channel_code),
        plan_code: plan.map(|value| value.plan_code.clone()),
        plan_name: plan.map(|value| value.plan_name.clone()),
        private_space_id: None,
        private_space_code: None,
        private_space_name: None,
        price_acceptance_mode: None,
        accepted_max_sell_ratio: None,
        maximum_price_ratio,
        models,
        scope,
    });
}

fn route_information(
    catalog: &ClientApiKeyAccessibleCatalog,
    provider: &str,
    channel: &str,
    plan: Option<&str>,
    private_space: Option<&str>,
) -> Option<ClientRouteInformation> {
    catalog
        .route_information
        .iter()
        .find(|information| {
            information.provider_code == provider
                && information.channel_code == channel
                && information.plan_id.as_deref() == plan
                && information.private_space_id.as_deref() == private_space
        })
        .cloned()
}

fn catalog_models_for_private_route(
    catalog: &ClientApiKeyAccessibleCatalog,
    route: &ClientApiKeyPrivateSpaceCoverageRoute,
) -> Vec<ClientLocalKeyModelOption> {
    let Some(provider) = catalog.providers.iter().find(|provider| {
        provider
            .provider_code
            .eq_ignore_ascii_case(route.llm_provider_code.trim())
    }) else {
        return Vec::new();
    };
    let Some(channel) = provider.channels.iter().find(|channel| {
        channel
            .channel_code
            .eq_ignore_ascii_case(route.channel_code.trim())
    }) else {
        return Vec::new();
    };
    let mut models = match route
        .plan_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(plan_id) => channel
            .plans
            .iter()
            .find(|plan| plan.plan_id == plan_id)
            .map(|plan| model_options(&plan.models))
            .unwrap_or_default(),
        None => model_options(&channel.models),
    };
    for model in &mut models {
        model.price_ratio = route
            .model_price_ratios
            .get(&model.model)
            .cloned()
            .flatten()
            .or_else(|| route.seller_price_ratio.clone());
        model.price_ratio_overridden = route
            .model_price_override_models
            .iter()
            .any(|overridden| overridden == &model.model);
        model.price_source = route
            .model_price_sources
            .get(&model.model)
            .cloned()
            .unwrap_or_else(|| route.default_price_source.clone());
    }
    models
}

pub(crate) fn public_image_spec_options<'a>(
    acceptances: impl Iterator<Item = &'a ClientImageModelPrice>,
) -> Vec<ClientLocalKeyImageSpecOption> {
    let mut options = acceptances
        .filter_map(|acceptance| {
            Some(ClientLocalKeyImageSpecOption {
                image_model_spec_id: non_empty(&acceptance.image_model_spec_id)?,
                model_id: non_empty(&acceptance.model_id)?,
                model: (!acceptance.model.trim().is_empty()).then(|| acceptance.model.clone())?,
                display_name: acceptance.display_name.clone(),
                size: non_empty(&acceptance.size)?,

                unit_price_usd: Some(acceptance.unit_price_usd.clone()),
                input_text_unit_price_usd: acceptance.input_text_unit_price_usd.clone(),
                input_image_unit_price_usd: acceptance.input_image_unit_price_usd.clone(),
                cache_read_text_unit_price_usd: acceptance.cache_read_text_unit_price_usd.clone(),
                cache_read_image_unit_price_usd: acceptance.cache_read_image_unit_price_usd.clone(),
                sort_order: acceptance.sort_order,
            })
        })
        .collect::<Vec<_>>();
    sort_image_spec_options(&mut options);
    options.dedup_by(|left, right| left.image_model_spec_id == right.image_model_spec_id);
    options
}

fn sort_image_spec_options(options: &mut [ClientLocalKeyImageSpecOption]) {
    options.sort_by(|left, right| {
        left.sort_order
            .cmp(&right.sort_order)
            .then_with(|| left.model.cmp(&right.model))
            .then_with(|| left.size.cmp(&right.size))
            .then_with(|| left.image_model_spec_id.cmp(&right.image_model_spec_id))
    });
}

fn model_options(models: &[ClientApiKeyCatalogModel]) -> Vec<ClientLocalKeyModelOption> {
    let mut options = Vec::new();
    for model in models {
        if model.model.trim().is_empty() {
            continue;
        }
        let model_name = model.model.clone();
        if options
            .iter()
            .any(|existing: &ClientLocalKeyModelOption| existing.model == model_name)
        {
            continue;
        }
        options.push(ClientLocalKeyModelOption {
            model: model_name,
            max_input_tokens: model.max_input_tokens,
            display_name: model.display_name.clone(),
            price_summary: model.price_summary.clone(),
            price_ratio: model.api_key_max_sell_ratio.clone(),
            price_ratio_overridden: model.api_key_model_price_override,
            price_source: model.api_key_price_source.clone(),
            supports_image_input: model.supports_image_input,
            model_type: model.model_type,
            effort_variant: model.effort_variant.clone(),
        });
    }
    options
}

fn maximum_model_price_ratio(models: &[ClientLocalKeyModelOption]) -> Option<serde_json::Value> {
    models
        .iter()
        .filter_map(|model| {
            model
                .price_ratio
                .as_ref()
                .and_then(numeric_price_ratio)
                .map(|ratio| (ratio, &model.price_ratio))
        })
        .max_by(|left, right| left.0.total_cmp(&right.0))
        .and_then(|(_, value)| value.clone())
}

fn numeric_price_ratio(value: &serde_json::Value) -> Option<f64> {
    let ratio = value
        .as_f64()
        .or_else(|| value.as_str().and_then(|value| value.parse().ok()))?;
    ratio.is_finite().then_some(ratio)
}

fn non_empty(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn coverage_plan_code(
    catalog: &ClientApiKeyAccessibleCatalog,
    route: &ClientApiKeyPrivateSpaceCoverageRoute,
) -> Option<String> {
    let id = route.plan_id.as_deref()?;
    catalog
        .providers
        .iter()
        .find(|p| p.provider_code == route.llm_provider_code)?
        .channels
        .iter()
        .find(|c| c.channel_code == route.channel_code)?
        .plans
        .iter()
        .find(|p| p.plan_id == id)
        .map(|p| p.plan_code.clone())
}

fn scope_id(scope: &LocalKeyRouteScope) -> String {
    let models = scope.models.join(",");
    [
        scope.scope_type.as_str(),
        scope.provider_code.as_deref().unwrap_or("*"),
        scope.channel_code.as_deref().unwrap_or("*"),
        scope.plan_code.as_deref().unwrap_or("*"),
        scope.private_space_id.as_deref().unwrap_or("*"),
        scope.private_space_code.as_deref().unwrap_or("*"),
        if scope.all_models_allowed { "*" } else { "" },
        models.as_str(),
    ]
    .join(":")
}

fn preferred_name(name: &str, code: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        code.trim().to_string()
    } else {
        name.to_string()
    }
}
