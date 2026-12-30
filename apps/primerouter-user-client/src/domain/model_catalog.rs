use crate::domain::client_config::ClientServiceConfig;
use crate::domain::client_policy::{
    ClientApiKeyAccessibleCatalog, ClientApiKeyCatalogModel, ClientApiKeyPrivateSpaceCoverage,
    ClientReasoningCapability, catalog_effort_variant_groups, effort_sort_rank,
    local_key_route_options, private_space_route_options,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodexModelList {
    pub models: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CodexModelConfiguration {
    pub(crate) models: Vec<serde_json::Value>,
    pub(crate) default_model: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
pub struct ModelList {
    pub object: String,
    pub data: Vec<Model>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
pub struct Model {
    pub id: String,
    pub object: String,
    pub created: u64,
    pub owned_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_1m: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefer_1m: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_image_input: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anthropic_family_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_family_default: Option<bool>,
}

pub(crate) fn visible_models<'a>(
    config: &ClientServiceConfig,
    catalog: &'a ClientApiKeyAccessibleCatalog,
    coverage: &ClientApiKeyPrivateSpaceCoverage,
) -> BTreeMap<(String, String), Vec<&'a ClientApiKeyCatalogModel>> {
    // Organization catalogs contain authorized models directly and omit channel identities.
    if catalog.managed_by_org {
        let mut visible = BTreeMap::<_, Vec<_>>::new();
        let providers = catalog.providers.iter().flat_map(|provider| {
            provider.models.iter().map(|model| (provider.provider_code.as_str(), model))
        });
        for (provider, model) in providers.chain(catalog.managed_byok_options()) {
            if config.provider.is_empty() || config.provider.eq_ignore_ascii_case(provider) {
                visible.entry((provider.to_owned(), model.model.clone())).or_default().push(model);
            }
        }
        return visible;
    }
    let mut routes = local_key_route_options(catalog);
    routes.extend(private_space_route_options(catalog, coverage));
    let mut visible = BTreeMap::<_, Vec<_>>::new();
    for route in routes {
        if !config.provider.is_empty()
            && !config.provider.eq_ignore_ascii_case(&route.provider_code)
        {
            continue;
        }
        let Some(provider) = catalog
            .providers
            .iter()
            .find(|value| value.provider_code == route.provider_code)
        else {
            continue;
        };
        let Some(channel) = provider
            .channels
            .iter()
            .find(|value| value.channel_code == route.channel_code)
        else {
            continue;
        };
        let models = match &route.plan_code {
            Some(id) => channel
                .plans
                .iter()
                .find(|value| &value.plan_code == id)
                .map(|value| value.models.as_slice())
                .unwrap_or_default(),
            None => channel.models.as_slice(),
        };
        for model in models {
            if !route.models.iter().any(|value| value.model == model.model) {
                continue;
            }
            visible
                .entry((provider.provider_code.clone(), model.model.clone()))
                .or_default()
                .push(model);
        }
    }
    visible
}

struct ProjectedModelMeta {
    providers: BTreeSet<String>,
    display_name: Option<String>,
    max_input_tokens: Option<u64>,
    supports_image_input: Option<bool>,
}

fn provider_display_names(catalog: &ClientApiKeyAccessibleCatalog) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for provider in &catalog.providers {
        let code = provider.provider_code.trim();
        if code.is_empty() {
            continue;
        }
        let name = provider.llm_provider_name.trim();
        let label = if name.is_empty() { code } else { name };
        map.entry(code.to_ascii_lowercase())
            .or_insert_with(|| label.to_owned());
    }
    map
}

fn append_label_qualifier(label: &str, qualifier: &str) -> String {
    let label = label.trim();
    let qualifier = qualifier.trim();
    if qualifier.is_empty() {
        return label.to_owned();
    }
    let suffix = format!("({qualifier})");
    if label
        .to_ascii_lowercase()
        .ends_with(&suffix.to_ascii_lowercase())
    {
        label.to_owned()
    } else {
        format!("{label} ({qualifier})")
    }
}

pub(crate) fn disambiguate_model_labels<T, FId, FLabel, FProvider, FSet>(
    items: &mut [T],
    id_of: FId,
    label_of: FLabel,
    provider_of: FProvider,
    mut set_label: FSet,
) where
    FId: Fn(&T) -> &str,
    FLabel: Fn(&T) -> Option<&str>,
    FProvider: Fn(&T) -> String,
    FSet: FnMut(&mut T, String),
{
    let effective = |item: &T| -> String {
        label_of(item)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| id_of(item).trim())
            .to_owned()
    };
    let mut label_counts = BTreeMap::<String, usize>::new();
    for item in items.iter() {
        let key = effective(item).to_ascii_lowercase();
        if !key.is_empty() {
            *label_counts.entry(key).or_default() += 1;
        }
    }
    let mut label_provider_counts = BTreeMap::<(String, String), usize>::new();
    for item in items.iter() {
        let label_key = effective(item).to_ascii_lowercase();
        if label_counts.get(&label_key).copied().unwrap_or(0) <= 1 {
            continue;
        }
        let provider = provider_of(item);
        let provider = provider.trim();
        if !provider.is_empty() {
            *label_provider_counts
                .entry((label_key, provider.to_ascii_lowercase()))
                .or_default() += 1;
        }
    }
    for item in items.iter_mut() {
        let label = effective(item);
        let label_key = label.to_ascii_lowercase();
        if label_counts.get(&label_key).copied().unwrap_or(0) <= 1 {
            continue;
        }
        let provider = provider_of(item);
        let provider = provider.trim();
        let next = if !provider.is_empty()
            && label_provider_counts
                .get(&(label_key.clone(), provider.to_ascii_lowercase()))
                .copied()
                .unwrap_or(0)
                == 1
        {
            append_label_qualifier(&label, provider)
        } else {
            append_label_qualifier(&label, id_of(item))
        };
        set_label(item, next);
    }
}

pub(crate) fn anthropic_family_tier(model_id: &str) -> Option<&'static str> {
    let lower = model_id.trim().to_ascii_lowercase();
    let rest = lower.strip_prefix("claude-")?;
    for tier in ["opus", "sonnet", "haiku"] {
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

pub(crate) fn claude_version_sort_key(model_id: &str) -> Vec<u64> {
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

pub(crate) fn project_models(
    config: &ClientServiceConfig,
    catalog: &ClientApiKeyAccessibleCatalog,
    coverage: &ClientApiKeyPrivateSpaceCoverage,
) -> ModelList {
    let requested_provider = (!config.provider.is_empty()).then_some(config.provider.as_str());
    let variant_groups = catalog_effort_variant_groups(catalog, coverage, requested_provider);
    let mut exact_to_base = BTreeMap::<String, String>::new();
    for (base_model, group) in &variant_groups {
        for exact_model in group.variants.values() {
            exact_to_base.insert(exact_model.clone(), base_model.clone());
        }
    }
    let mut entries = BTreeMap::<String, ProjectedModelMeta>::new();
    for ((provider, model), options) in visible_models(config, catalog, coverage) {
        let projected = exact_to_base.get(&model).cloned().unwrap_or(model);
        let display_name = options
            .iter()
            .find_map(|item| {
                item.effort_variant
                    .as_ref()
                    .and_then(|v| v.normalized_display_name())
                    .filter(|_| projected != item.model)
                    .map(str::to_owned)
            })
            .or_else(|| {
                options
                    .iter()
                    .map(|item| item.display_name.trim())
                    .find(|name| !name.is_empty())
                    .map(str::to_owned)
            });
        let max_input = options
            .iter()
            .filter_map(|item| item.max_input_tokens.filter(|limit| *limit > 0))
            .min();
        let supports_image = options.iter().any(|item| item.supports_image_input);
        entries
            .entry(projected)
            .and_modify(|existing| {
                existing.providers.insert(provider.clone());
                if existing.display_name.is_none() {
                    existing.display_name = display_name.clone();
                }
                existing.max_input_tokens = match (existing.max_input_tokens, max_input) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                };
                if supports_image {
                    existing.supports_image_input = Some(true);
                }
            })
            .or_insert_with(|| {
                let mut providers = BTreeSet::new();
                providers.insert(provider.clone());
                ProjectedModelMeta {
                    providers,
                    display_name,
                    max_input_tokens: max_input,
                    supports_image_input: Some(supports_image),
                }
            });
    }
    for (model, providers) in
        crate::domain::client_policy::catalog_model_providers(catalog, coverage, requested_provider)
    {
        let projected = exact_to_base.get(&model).cloned().unwrap_or(model);
        entries
            .entry(projected)
            .and_modify(|existing| existing.providers.extend(providers.iter().cloned()))
            .or_insert(ProjectedModelMeta {
                providers,
                display_name: None,
                max_input_tokens: None,
                supports_image_input: None,
            });
    }

    let mut tier_defaults = BTreeMap::<&'static str, String>::new();
    for model in entries.keys() {
        let Some(tier) = anthropic_family_tier(model) else {
            continue;
        };
        let replace = match tier_defaults.get(tier) {
            None => true,
            Some(current) => {
                (claude_version_sort_key(model), model.as_str())
                    > (claude_version_sort_key(current), current.as_str())
            }
        };
        if replace {
            tier_defaults.insert(tier, model.clone());
        }
    }

    let provider_names = provider_display_names(catalog);
    let mut data: Vec<Model> = entries
        .into_iter()
        .filter_map(|(model, meta)| {
            let owned_by = requested_provider
                .and_then(|preferred| {
                    meta.providers
                        .iter()
                        .find(|candidate| candidate.eq_ignore_ascii_case(preferred))
                })
                .or_else(|| meta.providers.first())?
                .clone();
            let max_input_tokens = meta.max_input_tokens;
            let supports_1m = max_input_tokens.map(|limit| limit >= 1_000_000);
            let prefer_1m = supports_1m.filter(|enabled| *enabled);
            let tier = anthropic_family_tier(&model);
            let is_family_default = tier
                .and_then(|name| tier_defaults.get(name))
                .is_some_and(|default_id| default_id == &model)
                .then_some(true);
            Some(Model {
                id: model,
                object: "model".into(),
                created: 0,
                owned_by,
                display_name: meta.display_name,
                max_input_tokens,
                supports_1m,
                prefer_1m,
                supports_image_input: meta.supports_image_input,
                anthropic_family_tier: tier.map(str::to_owned),
                is_family_default,
            })
        })
        .collect();
    data.sort_by(|left, right| {
        left.owned_by
            .cmp(&right.owned_by)
            .then_with(|| left.id.cmp(&right.id))
    });
    disambiguate_model_labels(
        &mut data,
        |item| item.id.as_str(),
        |item| item.display_name.as_deref(),
        |item| {
            provider_names
                .get(&item.owned_by.to_ascii_lowercase())
                .cloned()
                .unwrap_or_else(|| item.owned_by.clone())
        },
        |item, label| item.display_name = Some(label),
    );

    ModelList {
        object: "list".into(),
        data,
    }
}

enum CodexProjectedEntry<'a> {
    Exact(Vec<&'a ClientApiKeyCatalogModel>),
    EffortGroup {
        display_name: String,
        variants: Vec<(String, bool, Vec<&'a ClientApiKeyCatalogModel>)>,
    },
}

pub(crate) fn project_codex_models(
    config: &ClientServiceConfig,
    catalog: &ClientApiKeyAccessibleCatalog,
    coverage: &ClientApiKeyPrivateSpaceCoverage,
    descriptors: &CodexModelConfiguration,
) -> CodexModelList {
    let visible = visible_models(config, catalog, coverage);
    let persistent_capable_models: BTreeSet<String> = if catalog.managed_by_org {
        visible
            .keys()
            .filter(|(provider, _)| {
                primerouter_core::protocol::ProviderId::parse(provider)
                    == Some(primerouter_core::protocol::ProviderId::OpenAi)
            })
            .map(|(_, model)| model.clone())
            .collect()
    } else {
        let mut routes = local_key_route_options(catalog);
        routes.extend(private_space_route_options(catalog, coverage));
        let mut allowed = BTreeSet::new();
        for route in routes {
            if primerouter_core::protocol::ProviderId::parse(&route.provider_code)
                != Some(primerouter_core::protocol::ProviderId::OpenAi)
                || primerouter_core::protocol::ChannelKind::parse(&route.channel_code)
                    == Some(primerouter_core::protocol::ChannelKind::ApiKey)
            {
                continue;
            }
            for model in route.models {
                allowed.insert(model.model);
            }
        }
        allowed
    };
    let responses_capable: Vec<_> = visible
        .iter()
        .filter(|(_, options)| {
            options.iter().any(|value| {
                value
                    .reasoning_capabilities
                    .contains_key(primerouter_core::protocol::operation::OPENAI_RESPONSES)
            })
        })
        .collect();
    let non_variant_names: BTreeSet<&str> = responses_capable
        .iter()
        .filter(|(_, options)| {
            options.iter().any(|value| {
                value.effort_variant.as_ref().is_none_or(|variant| {
                    variant.normalized_base_model().is_none()
                        || variant.normalized_effort().is_none()
                })
            })
        })
        .map(|((_, name), _)| name.as_str())
        .collect();

    let mut slug_providers = BTreeMap::<String, BTreeSet<String>>::new();
    let mut grouped = BTreeMap::<String, CodexProjectedEntry<'_>>::new();
    for ((provider, name), options) in responses_capable {
        let variant = options[0].effort_variant.as_ref().filter(|variant| {
            variant.normalized_base_model().is_some()
                && variant.normalized_effort().is_some()
                && options.iter().all(|item| {
                    item.effort_variant
                        .as_ref()
                        .and_then(|v| v.normalized_base_model())
                        == variant.normalized_base_model()
                        && item
                            .effort_variant
                            .as_ref()
                            .and_then(|v| v.normalized_effort())
                            == variant.normalized_effort()
                })
        });
        if let Some(variant) = variant
            && let Some(base_model) = variant.normalized_base_model()
            && let Some(effort) = variant.normalized_effort()
            && !non_variant_names.contains(base_model)
        {
            slug_providers
                .entry(base_model.to_string())
                .or_default()
                .insert(provider.clone());
            let display_name = variant
                .normalized_display_name()
                .unwrap_or(base_model)
                .to_string();
            let entry = grouped
                .entry(base_model.to_string())
                .or_insert_with(|| CodexProjectedEntry::EffortGroup {
                    display_name: display_name.clone(),
                    variants: Vec::new(),
                });
            if let CodexProjectedEntry::EffortGroup {
                display_name: existing_name,
                variants,
            } = entry
            {
                if existing_name.is_empty() && !display_name.is_empty() {
                    *existing_name = display_name;
                }
                variants.push((effort, variant.is_default, options.clone()));
            }
        } else {
            slug_providers
                .entry(name.clone())
                .or_default()
                .insert(provider.clone());
            match grouped.entry(name.clone()) {
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert(CodexProjectedEntry::Exact(options.clone()));
                }
                std::collections::btree_map::Entry::Occupied(mut slot) => {
                    if let CodexProjectedEntry::Exact(existing) = slot.get_mut() {
                        existing.extend(options.iter().copied());
                    }
                }
            }
        }
    }

    let provider_names = provider_display_names(catalog);
    let mut projected = Vec::<(i32, String, String, serde_json::Value)>::new();
    for (slug, entry) in &grouped {
        // Exclude unqualified model names that are ambiguous across providers.
        let Some(providers) = slug_providers.get(slug) else {
            continue;
        };
        if providers.len() != 1 {
            continue;
        }
        let provider_code = providers.iter().next().map(String::as_str).unwrap_or_default();
        // Codex CLI/App reserves the literal `"auto"` slug for OpenAI's built-in Auto
        // router UI (hiding reasoning controls and locking mid-thread switches). Exclude
        // non-OpenAI models named `"auto"` (such as Kiro's `auto`) from the Codex catalog
        // while keeping them available in `/v1/models` and direct API requests.
        if slug.eq_ignore_ascii_case("auto")
            && primerouter_core::protocol::ProviderId::parse(provider_code)
                != Some(primerouter_core::protocol::ProviderId::OpenAi)
        {
            continue;
        }
        let provider_label = provider_names
            .get(&provider_code.to_ascii_lowercase())
            .cloned()
            .unwrap_or_else(|| provider_code.to_owned());
        match entry {
            CodexProjectedEntry::EffortGroup {
                display_name,
                variants,
            } => {
                let mut efforts: Vec<String> = variants
                    .iter()
                    .map(|(effort, _, _)| effort.clone())
                    .collect();
                efforts.sort_by_key(|effort| (effort_sort_rank(effort), effort.clone()));
                efforts.dedup();
                let default_effort = variants
                    .iter()
                    .find(|(_, is_default, _)| *is_default)
                    .map(|(effort, _, _)| effort.clone())
                    .filter(|effort| efforts.contains(effort))
                    .or_else(|| {
                        efforts
                            .iter()
                            .find(|effort| {
                                effort.as_str()
                                    != primerouter_core::CanonicalReasoningEffort::None.as_str()
                            })
                            .cloned()
                    })
                    .or_else(|| efforts.first().cloned());
                let all_options: Vec<_> = variants
                    .iter()
                    .flat_map(|(_, _, opts)| opts.iter().copied())
                    .collect();
                let sort_order = min_sort_order(&all_options);
                let configured_context = configured_context_window(&all_options);
                let supports_image = all_options.iter().any(|value| value.supports_image_input);
                let has_reasoning_effort = efforts.iter().any(|effort| {
                    effort != primerouter_core::CanonicalReasoningEffort::None.as_str()
                });
                let merged_capability = merged_responses_capability(&all_options);
                let supports_reasoning_summary = has_reasoning_effort
                    || merged_capability
                        .as_ref()
                        .is_none_or(|(cap, _)| cap.supports_reasoning != Some(false));
                let Some(descriptor) = build_codex_model_descriptor(
                    descriptors,
                    slug,
                    if display_name.is_empty() {
                        slug
                    } else {
                        display_name
                    },
                    Some(&efforts),
                    default_effort.as_deref(),
                    supports_reasoning_summary,
                    configured_context,
                    supports_image,
                    false,
                ) else {
                    continue;
                };
                projected.push((sort_order, slug.clone(), provider_label, descriptor));
            }
            CodexProjectedEntry::Exact(options) => {
                let Some((capability, cap_count)) = merged_responses_capability(options) else {
                    continue;
                };
                let all_routes_reported = cap_count == options.len();
                let efforts_configured = all_routes_reported && capability.efforts_configured;
                let can_disable_reasoning =
                    all_routes_reported && capability.can_disable_reasoning == Some(true);
                let none_effort = primerouter_core::CanonicalReasoningEffort::None.as_str();
                let mut efforts: Vec<String> = if efforts_configured
                    && capability.supports_reasoning != Some(false)
                {
                    capability
                        .supported_efforts
                        .iter()
                        .map(|effort| effort.to_ascii_lowercase())
                        .filter(|effort| effort != none_effort)
                        .collect()
                } else {
                    Vec::new()
                };
                // The native Responses protocol uses none to disable reasoning.
                if can_disable_reasoning {
                    efforts.push(none_effort.into());
                }
                efforts.sort_by_key(|effort| (effort_sort_rank(effort), effort.clone()));
                efforts.dedup();
                let default_effort = if efforts_configured
                    && capability.supports_reasoning != Some(false)
                {
                    capability
                        .default_effort
                        .as_deref()
                        .map(str::to_ascii_lowercase)
                        .filter(|value| value != none_effort && efforts.contains(value))
                } else {
                    None
                };
                let supports_reasoning_summary = capability.supports_reasoning != Some(false);
                let display_name = options
                    .iter()
                    .map(|value| value.display_name.trim())
                    .find(|name| !name.is_empty())
                    .unwrap_or(slug.as_str());
                let sort_order = min_sort_order(options);
                let configured_context = configured_context_window(options);
                let supports_image = options.iter().any(|value| value.supports_image_input);
                let override_efforts = (efforts_configured || can_disable_reasoning)
                    .then_some(efforts.as_slice());
                let allow_persistent = primerouter_core::protocol::ProviderId::parse(provider_code)
                    == Some(primerouter_core::protocol::ProviderId::OpenAi)
                    && persistent_capable_models.contains(slug);
                let Some(descriptor) = build_codex_model_descriptor(
                    descriptors,
                    slug,
                    display_name,
                    override_efforts,
                    default_effort.as_deref(),
                    supports_reasoning_summary,
                    configured_context,
                    supports_image,
                    allow_persistent,
                ) else {
                    continue;
                };
                projected.push((sort_order, slug.clone(), provider_label, descriptor));
            }
        }
    }

    projected.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    disambiguate_model_labels(
        &mut projected,
        |(_, slug, _, _)| slug.as_str(),
        |(_, _, _, descriptor)| descriptor.get("display_name").and_then(|value| value.as_str()),
        |(_, _, provider_label, _)| provider_label.clone(),
        |(_, _, _, descriptor), next_label| {
            if let Some(object) = descriptor.as_object_mut() {
                let previous = object
                    .get("display_name")
                    .and_then(|value| value.as_str())
                    .map(str::to_owned);
                object.insert("display_name".into(), next_label.clone().into());
                if previous
                    .as_deref()
                    .is_some_and(|prev| object.get("description").and_then(|v| v.as_str()) == Some(prev))
                {
                    object.insert("description".into(), next_label.into());
                }
            }
        },
    );
    let models = projected
        .into_iter()
        .enumerate()
        .map(|(priority, (_, _, _, mut descriptor))| {
            if let Some(object) = descriptor.as_object_mut() {
                object.insert("priority".into(), serde_json::json!(priority));
            }
            descriptor
        })
        .collect();
    CodexModelList { models }
}

fn merged_responses_capability(
    options: &[&ClientApiKeyCatalogModel],
) -> Option<(ClientReasoningCapability, usize)> {
    let mut merged: Option<ClientReasoningCapability> = None;
    let mut count = 0usize;
    for value in options {
        let Some(capability) = value
            .reasoning_capabilities
            .get(primerouter_core::protocol::operation::OPENAI_RESPONSES)
        else {
            continue;
        };
        count += 1;
        match &mut merged {
            Some(existing) => existing.merge(capability),
            None => merged = Some(capability.clone()),
        }
    }
    merged.map(|capability| (capability, count))
}

fn min_sort_order(options: &[&ClientApiKeyCatalogModel]) -> i32 {
    options
        .iter()
        .map(|value| value.sort_order)
        .min()
        .unwrap_or(0)
}

fn configured_context_window(options: &[&ClientApiKeyCatalogModel]) -> Option<u64> {
    options
        .iter()
        .filter_map(|value| value.max_input_tokens.filter(|limit| *limit > 0))
        .min()
}

fn codex_reasoning_effort_description(effort: &str) -> &str {
    crate::domain::client_policy::CodexEffortPreset::parse(effort)
        .map(crate::domain::client_policy::CodexEffortPreset::description)
        .unwrap_or(effort)
}

#[allow(clippy::too_many_arguments)]
fn build_codex_model_descriptor(
    descriptors: &CodexModelConfiguration,
    slug: &str,
    display_name: &str,
    override_efforts: Option<&[String]>,
    default_effort: Option<&str>,
    supports_reasoning_summary: bool,
    configured_context: Option<u64>,
    supports_image_input: bool,
    allow_persistent: bool,
) -> Option<serde_json::Value> {
    let official = descriptors
        .models
        .iter()
        .find(|value| value.get("slug").and_then(|v| v.as_str()) == Some(slug));
    let is_official = official.is_some();
    let mut descriptor = official.unwrap_or(&descriptors.default_model).clone();
    let object = descriptor.as_object_mut()?;

    object.insert("slug".into(), slug.into());
    let trimmed_display_name = display_name.trim();
    if (!is_official && !trimmed_display_name.is_empty())
        || object
            .get("display_name")
            .and_then(|value| value.as_str())
            .map(str::trim)
            .is_none_or(str::is_empty)
    {
        object.insert(
            "display_name".into(),
            if trimmed_display_name.is_empty() {
                slug
            } else {
                trimmed_display_name
            }
            .into(),
        );
    }
    if !is_official
        && object
            .get("description")
            .and_then(|value| value.as_str())
            .map(str::trim)
            .is_none_or(str::is_empty)
    {
        object.insert(
            "description".into(),
            if trimmed_display_name.is_empty() {
                slug
            } else {
                trimmed_display_name
            }
            .into(),
        );
    }

    if let Some(efforts) = override_efforts {
        let existing_levels = object
            .get("supported_reasoning_levels")
            .and_then(|value| value.as_array())
            .cloned()
            .unwrap_or_default();
        let mut levels: Vec<serde_json::Value> = efforts
            .iter()
            .map(|effort| {
                existing_levels
                    .iter()
                    .find(|item| item.get("effort").and_then(|v| v.as_str()) == Some(effort))
                    .cloned()
                    .unwrap_or_else(|| {
                        serde_json::json!({
                            "effort": effort,
                            "description": codex_reasoning_effort_description(effort),
                        })
                    })
            })
            .collect();
        use crate::domain::client_policy::CodexEffortPreset;
        use primerouter_core::CanonicalReasoningEffort;
        if is_official
            && efforts.iter().any(|e| {
                matches!(
                    CanonicalReasoningEffort::parse(e),
                    Some(CanonicalReasoningEffort::Max | CanonicalReasoningEffort::Xhigh)
                )
            })
            && !efforts
                .iter()
                .any(|e| CodexEffortPreset::parse(e) == Some(CodexEffortPreset::Ultra))
            && let Some(ultra) = existing_levels.iter().find(|item| {
                item.get("effort")
                    .and_then(|v| v.as_str())
                    .and_then(CodexEffortPreset::parse)
                    == Some(CodexEffortPreset::Ultra)
            })
        {
            levels.push(ultra.clone());
        }
        if is_official
            && allow_persistent
            && !efforts.is_empty()
            && !efforts
                .iter()
                .any(|e| CodexEffortPreset::parse(e) == Some(CodexEffortPreset::Persistent))
            && let Some(persistent) = existing_levels.iter().find(|item| {
                item.get("effort")
                    .and_then(|v| v.as_str())
                    .and_then(CodexEffortPreset::parse)
                    == Some(CodexEffortPreset::Persistent)
            })
        {
            levels.push(persistent.clone());
        }
        object.insert(
            "supported_reasoning_levels".into(),
            serde_json::Value::Array(levels),
        );
        let existing_default = object
            .get("default_reasoning_level")
            .and_then(|value| value.as_str())
            .map(str::to_ascii_lowercase)
            .filter(|value| efforts.contains(value));
        let resolved_default = default_effort
            .map(str::to_owned)
            .or(existing_default)
            .or_else(|| {
                efforts
                    .iter()
                    .find(|effort| effort.as_str() != CanonicalReasoningEffort::None.as_str())
                    .cloned()
            });
        object.insert(
            "default_reasoning_level".into(),
            resolved_default
                .map(serde_json::Value::String)
                .unwrap_or(serde_json::Value::Null),
        );
    } else if !is_official {
        object.insert("supported_reasoning_levels".into(), serde_json::json!([]));
        object.insert("default_reasoning_level".into(), serde_json::Value::Null);
    }

    if !supports_reasoning_summary {
        object.insert("supports_reasoning_summary_parameter".into(), false.into());
        object.insert("default_reasoning_summary".into(), "none".into());
    }

    if is_official {
        if let Some(limit) = configured_context {
            if let Some(current) = object.get("context_window").and_then(|v| v.as_u64())
                && limit < current
            {
                object.insert("context_window".into(), limit.into());
            }
            if let Some(current_max) = object.get("max_context_window").and_then(|v| v.as_u64())
                && limit < current_max
            {
                object.insert("max_context_window".into(), limit.into());
            }
        }
    } else {
        if let Some(context) = configured_context {
            object.insert("context_window".into(), context.into());
            object.insert("max_context_window".into(), context.into());
        }
        object.insert(
            "input_modalities".into(),
            if supports_image_input {
                serde_json::json!(["text", "image"])
            } else {
                serde_json::json!(["text"])
            },
        );
    }

    // Codex 0.172.0+ `ApplyPatchToolType` only accepts `"freeform"` or `null` (the legacy
    // `"function"` variant was removed and fails serde decoding for the entire catalog).
    if object
        .get("apply_patch_tool_type")
        .and_then(|value| value.as_str())
        .is_some_and(|value| value.eq_ignore_ascii_case("function"))
    {
        object.insert("apply_patch_tool_type".into(), serde_json::Value::Null);
    }

    let preserve_hidden = is_official
        && object
            .get("visibility")
            .and_then(|value| value.as_str())
            .is_some_and(|value| value.eq_ignore_ascii_case("hide"));
    if !preserve_hidden {
        object.insert("visibility".into(), "list".into());
    }
    object.insert("supported_in_api".into(), true.into());
    Some(descriptor)
}

