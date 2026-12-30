use super::{
    DesktopCapabilityOperation, DesktopReasoningEffort, Document, Error, ErrorCode, Model, Result,
    Source, providers, render,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use uuid::Uuid;

const DESKTOP_BLOCKED_TOKENS: &[&str] = &[
    "ark-code",
    "astron",
    "command-r",
    "deepseek",
    "doubao",
    "gemini",
    "gemma",
    "glm",
    "gpt",
    "grok",
    "hermes",
    "hy3",
    "kimi",
    "lfm",
    "llama",
    "longcat",
    "mimo",
    "minimax",
    "mistral",
    "mixtral",
    "moonshot",
    "nemotron",
    "openai",
    "phi-",
    "qianfan",
    "qwen",
    "tc-code",
    "yi-",
    "stepfun",
    "step-3",
    "seed-",
    "bytedance",
    "hunyuan",
    "granite",
    "amazon.nova",
    "nova-",
    "devstral",
    "ministral",
    "ernie",
    "codex",
    "arcee",
    "trinity",
    "abab",
    "jamba",
    "arctic",
    "solar",
    "mercury",
    "zamba",
    "kat-coder",
    "dpsk",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ClaudeDesktopDeploymentMode {
    FirstParty,
    ThirdParty,
}

impl ClaudeDesktopDeploymentMode {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::FirstParty => "1p",
            Self::ThirdParty => "3p",
        }
    }

    pub(crate) fn from_config(config: &Value) -> Option<Self> {
        match config["deploymentMode"].as_str()? {
            "1p" => Some(Self::FirstParty),
            "3p" => Some(Self::ThirdParty),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Undo {
    pub operation_id: Uuid,
    pub documents: Vec<Document>,
}

pub(crate) fn object(bytes: Option<&[u8]>) -> Result<Value> {
    let value: Value = bytes
        .map(serde_json::from_slice)
        .transpose()
        .map_err(|error| Error::new(ErrorCode::InvalidConfig).with_source(error))?
        .unwrap_or_else(|| json!({}));
    if !value.is_object() {
        return Err(Error::new(ErrorCode::InvalidConfig));
    }
    Ok(value)
}

pub(crate) fn profiles(meta: &Value) -> Result<Vec<(Uuid, String)>> {
    let Some(entries) = meta.get("entries") else {
        return Ok(Vec::new());
    };
    entries
        .as_array()
        .ok_or_else(|| Error::new(ErrorCode::InvalidConfig))?
        .iter()
        .map(|entry| {
            let id = profile_id(
                entry["id"]
                    .as_str()
                    .ok_or_else(|| Error::new(ErrorCode::InvalidConfig))?,
            )?;
            let name = entry["name"]
                .as_str()
                .ok_or_else(|| Error::new(ErrorCode::InvalidConfig))?;
            Ok((id, name.to_owned()))
        })
        .collect()
}

pub(crate) fn profile_id(id: &str) -> Result<Uuid> {
    Uuid::parse_str(id).map_err(|error| Error::new(ErrorCode::InvalidConfig).with_source(error))
}

pub(crate) fn register(meta: &mut Value, id: Uuid, name: &str) -> Result<()> {
    let entries = meta
        .as_object_mut()
        .expect("object is parsed")
        .entry("entries")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| Error::new(ErrorCode::InvalidConfig))?;
    if let Some(entry) = entries
        .iter_mut()
        .find(|entry| entry["id"] == id.to_string())
    {
        entry["name"] = json!(name);
    } else {
        entries.push(json!({"id":id,"name":name}));
    }
    Ok(())
}

fn anthropic_family_tier(model_id: &str) -> Option<&'static str> {
    let lower = model_id.trim().to_ascii_lowercase();
    let rest = lower.strip_prefix("claude-")?;
    for tier in ["opus", "sonnet", "haiku", "fable"] {
        if rest == tier
            || rest.starts_with(&format!("{tier}-"))
            || rest.starts_with(&format!("{tier}."))
            || rest.starts_with(&format!("{tier}@"))
        {
            return Some(tier);
        }
    }
    None
}

fn claude_version_sort_key(model_id: &str) -> Vec<u64> {
    let lower = model_id.trim().to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("claude-") else {
        return Vec::new();
    };
    let rest = rest
        .split_once('-')
        .map(|(_, tail)| tail)
        .unwrap_or_default();
    let mut parts = Vec::new();
    for segment in rest.split(['-', '.', '@']) {
        if let Ok(number) = segment.parse::<u64>() {
            parts.push(number);
        } else {
            break;
        }
    }
    parts
}

fn is_desktop_gateway_model(model_id: &str) -> bool {
    let lower = model_id.trim().to_ascii_lowercase();
    if lower.is_empty()
        || DESKTOP_BLOCKED_TOKENS
            .iter()
            .any(|token| lower.contains(token))
    {
        return false;
    }
    lower.contains("claude")
        || lower.contains("anthropic")
        || anthropic_family_tier(&lower).is_some()
}

fn max_effort_for(model: &Model) -> Option<&'static str> {
    let capability = model
        .reasoning_capabilities
        .get(DesktopCapabilityOperation::ClaudeMessages.as_str())?;
    if !capability.efforts_configured || capability.supports_reasoning == Some(false) {
        return None;
    }
    DesktopReasoningEffort::ORDERED
        .iter()
        .rev()
        .copied()
        .find(|level| {
            capability
                .supported_efforts
                .iter()
                .any(|effort| DesktopReasoningEffort::parse(effort) == Some(*level))
        })
        .map(DesktopReasoningEffort::as_str)
}

pub(crate) fn inference_models(source: &Source) -> Result<Vec<Value>> {
    let eligible: Vec<&Model> = source
        .models
        .iter()
        .filter(|model| {
            model
                .reasoning_capabilities
                .contains_key(DesktopCapabilityOperation::ClaudeMessages.as_str())
                && is_desktop_gateway_model(&model.id)
        })
        .collect();
    if eligible.is_empty() {
        return Err(Error::new(ErrorCode::NoClaudeModels));
    }
    let mut tier_defaults = BTreeMap::<&'static str, &str>::new();
    for model in &eligible {
        let Some(tier) = anthropic_family_tier(&model.id) else {
            continue;
        };
        let replace = match tier_defaults.get(tier) {
            None => true,
            Some(current) => {
                (claude_version_sort_key(&model.id), model.id.as_str())
                    > (claude_version_sort_key(current), *current)
            }
        };
        if replace {
            tier_defaults.insert(tier, model.id.as_str());
        }
    }
    let labels = super::render::disambiguated_model_labels(&eligible);
    let items = eligible
        .into_iter()
        .zip(labels)
        .map(|(model, label)| {
            let mut entry = serde_json::Map::new();
            entry.insert("name".into(), json!(model.id));
            if !label.trim().is_empty() && label != model.id {
                entry.insert("labelOverride".into(), json!(label));
            }
            if model.max_input_tokens >= 1_000_000 {
                entry.insert("supports1m".into(), json!(true));
                entry.insert("prefer1m".into(), json!(true));
            }
            if let Some(tier) = anthropic_family_tier(&model.id) {
                entry.insert("anthropicFamilyTier".into(), json!(tier));
                if tier_defaults.get(tier).copied() == Some(model.id.as_str()) {
                    entry.insert("isFamilyDefault".into(), json!(true));
                }
            }
            if let Some(effort) = max_effort_for(model) {
                entry.insert("maxEffort".into(), json!(effort));
            }
            Value::Object(entry)
        })
        .collect();
    Ok(items)
}

pub(crate) fn apply_model_catalog(
    source: &Source,
    mut profile: Value,
    enabled: bool,
) -> Result<Value> {
    let fields = profile.as_object_mut().expect("object is parsed");
    if enabled {
        let models = inference_models(source)?;
        fields.insert("modelDiscoveryEnabled".into(), json!(false));
        fields.insert("inferenceModels".into(), Value::Array(models));
    } else {
        fields.insert("modelDiscoveryEnabled".into(), json!(true));
        fields.remove("inferenceModels");
    }
    Ok(profile)
}

pub(crate) fn gateway(
    source: &Source,
    mut profile: Value,
    write_model_catalog: Option<bool>,
) -> Result<Value> {
    profile["inferenceProvider"] = json!("gateway");
    profile["inferenceGatewayBaseUrl"] = json!(source.gateway_url);
    profile["inferenceGatewayAuthScheme"] = json!("bearer");
    profile["inferenceGatewayApiKey"] = json!(source.credential);
    let fields = profile.as_object_mut().expect("object is parsed");
    fields
        .entry("disableDeploymentModeChooser")
        .or_insert(json!(true));
    apply_model_catalog(source, profile, write_model_catalog.unwrap_or(true))
}

pub(crate) fn has_model_catalog(profile: &Value) -> bool {
    profile
        .get("inferenceModels")
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty())
}

pub(crate) fn provider(
    id: Uuid,
    name: String,
    profile: &Value,
    active: bool,
) -> providers::Provider {
    let urls: Vec<_> = profile["inferenceGatewayBaseUrl"]
        .as_str()
        .into_iter()
        .collect();
    let mut row = render::provider(
        id.to_string(),
        name,
        active,
        &urls,
        (profile["inferenceProvider"] == "gateway").then_some("anthropic-messages"),
        false,
    );
    row.saved = true;
    row
}

pub(crate) fn official(active: bool) -> providers::Provider {
    render::provider(
        "anthropic".into(),
        "Claude Desktop".into(),
        active,
        &["https://claude.ai"],
        None,
        true,
    )
}

