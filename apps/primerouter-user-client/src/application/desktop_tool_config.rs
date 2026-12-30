use crate::domain::client_config::ClientRuntimeConfig;
use crate::domain::desktop_tool_config::{
    DesktopToolConfigAccessError, DesktopToolConfigModel, DesktopToolConfigSource,
};
use crate::ports::dashboard::ClientPolicyRelay;
use crate::ports::model_catalog::ModelCatalogSource;
use crate::ports::user_session::ClientUserRepository;

pub(crate) fn resolve_codex_model_catalog_json(
    runtime: &ClientRuntimeConfig,
    repository: &dyn ClientUserRepository,
    model_catalog: &dyn ModelCatalogSource,
    credential: &str,
) -> Result<String, DesktopToolConfigAccessError> {
    use DesktopToolConfigAccessError as Error;
    if !runtime.desktop_mode {
        return Err(Error::Forbidden);
    }
    let resolved = repository
        .resolve_credential(credential)
        .map_err(|_| Error::Unavailable)?
        .ok_or(Error::UnknownKey)?;
    let config = runtime.for_user(&resolved);
    let models = crate::application::model_catalog::load_codex_model_list(
        model_catalog,
        &config,
        None,
    )
    .map_err(|_| Error::Unavailable)?;
    if models.models.is_empty() {
        return Err(Error::Unavailable);
    }
    let mut text = serde_json::to_string_pretty(&models).map_err(|_| Error::Unavailable)?;
    text.push('\n');
    Ok(text)
}

pub(crate) fn resolve_source(
    runtime: &ClientRuntimeConfig,
    repository: &dyn ClientUserRepository,
    relay: &dyn ClientPolicyRelay,
    credential: &str,
) -> Result<DesktopToolConfigSource, DesktopToolConfigAccessError> {
    use DesktopToolConfigAccessError as Error;
    if !runtime.desktop_mode {
        return Err(Error::Forbidden);
    }
    let resolved = repository
        .resolve_credential(credential)
        .map_err(|_| Error::Unavailable)?
        .ok_or(Error::UnknownKey)?;
    let label = resolved
        .api_key_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| crate::domain::client_config::api_key_preview(&resolved.client_api_key))
        .unwrap_or_else(|| resolved.api_key_id.clone());
    let config = runtime.for_user(&resolved);
    let models = agent_models(relay, &config).map_err(|_| Error::Unavailable)?;
    Ok(DesktopToolConfigSource {
        local_key_id: resolved.api_key_id,
        label,
        credential: credential.to_owned(),
        can_import: !models.is_empty(),
        models,
    })
}

pub(crate) fn agent_models(
    relay: &dyn ClientPolicyRelay,
    config: &crate::domain::client_config::ClientServiceConfig,
) -> crate::domain::error::UserClientResult<Vec<DesktopToolConfigModel>> {
    let catalog = relay.current_catalog(config)?;
    let coverage = relay.current_private_space_coverage(config)?;
    let visible = crate::domain::model_catalog::visible_models(config, &catalog, &coverage);
    let non_variant_names: std::collections::BTreeSet<&str> = visible
        .values()
        .flatten()
        .filter(|model| {
            model.max_input_tokens.is_some_and(|limit| limit > 0)
                && model.effort_variant.as_ref().is_none_or(|variant| {
                    variant.normalized_base_model().is_none()
                        || variant.normalized_effort().is_none()
                })
        })
        .map(|model| model.model.as_str())
        .collect();
    let mut target_providers =
        std::collections::BTreeMap::<String, std::collections::BTreeSet<String>>::new();
    let mut variant_efforts = std::collections::BTreeMap::<String, Vec<(String, bool)>>::new();
    let mut models = Vec::<DesktopToolConfigModel>::new();
    for ((provider_code, _), candidates) in &visible {
        let provider_name = catalog.providers.iter()
            .find(|provider| provider.provider_code.eq_ignore_ascii_case(provider_code))
            .map(|provider| &provider.llm_provider_name)
            .unwrap_or(provider_code);
        for model in candidates {
            let Some(max_input_tokens) = model.max_input_tokens.filter(|limit| *limit > 0) else {
                continue;
            };
            let capabilities = model.reasoning_capabilities.clone();
            let supports_image_input = model.supports_image_input;
            let sort_order = model.sort_order;
            let aggregated_variant = model.effort_variant.as_ref().and_then(|variant| {
                let base_model = variant.normalized_base_model()?;
                let effort = variant.normalized_effort()?;
                (!non_variant_names.contains(base_model)).then(|| {
                    (
                        base_model.to_string(),
                        variant
                            .normalized_display_name()
                            .unwrap_or(base_model)
                            .to_string(),
                        effort,
                        variant.is_default,
                    )
                })
            });
            let (target_id, target_name) = match &aggregated_variant {
                Some((base_model, base_display_name, effort, is_default)) => {
                    variant_efforts
                        .entry(base_model.clone())
                        .or_default()
                        .push((effort.clone(), *is_default));
                    (base_model.clone(), base_display_name.clone())
                }
                None => (model.model.clone(), model.display_name.clone()),
            };
            target_providers
                .entry(target_id.clone())
                .or_default()
                .insert(provider_code.to_ascii_lowercase());
            if let Some(existing) = models.iter_mut().find(|existing| existing.id == target_id) {
                existing.max_input_tokens = existing.max_input_tokens.min(max_input_tokens);
                existing.supports_image_input |= supports_image_input;
                existing.sort_order = existing.sort_order.min(sort_order);
                for (operation, capability) in capabilities {
                    let current = existing
                        .reasoning_capabilities
                        .entry(operation)
                        .or_insert_with(|| capability.clone());
                    current.merge(&capability);
                }
                existing.supported_reasoning_efforts =
                    configured_efforts(&existing.reasoning_capabilities);
                existing.reasoning = reasoning_support(&existing.reasoning_capabilities);
                continue;
            }
            let reasoning = reasoning_support(&capabilities);
            models.push(DesktopToolConfigModel {
                id: target_id,
                name: target_name,
                provider: provider_name.clone(),
                max_input_tokens,
                supports_image_input,
                sort_order,
                reasoning,
                supported_reasoning_efforts: configured_efforts(&capabilities),
                reasoning_capabilities: capabilities,
            });
        }
    }
    // Exclude unqualified model IDs that are ambiguous across providers.
    models.retain(|model| {
        target_providers
            .get(&model.id)
            .map(std::collections::BTreeSet::len)
            == Some(1)
    });
    for model in &mut models {
        let Some(entries) = variant_efforts.get(&model.id) else {
            continue;
        };
        let none_effort = primerouter_core::CanonicalReasoningEffort::None.as_str();
        let has_none_variant = entries.iter().any(|(effort, _)| effort == none_effort);
        let mut efforts: Vec<String> = entries
            .iter()
            .map(|(effort, _)| effort.clone())
            .filter(|effort| effort != none_effort)
            .collect();
        efforts.sort_by_key(|effort| {
            (
                crate::domain::client_policy::effort_sort_rank(effort),
                effort.clone(),
            )
        });
        efforts.dedup();
        let has_default = entries.iter().any(|(_, is_default)| *is_default);
        let default_effort = entries
            .iter()
            .find(|(effort, is_default)| *is_default && effort != none_effort)
            .map(|(effort, _)| effort.clone())
            .or_else(|| efforts.first().cloned());
        let supports_reasoning = !efforts.is_empty();
        for capability in model.reasoning_capabilities.values_mut() {
            capability.supports_reasoning = Some(supports_reasoning);
            if has_none_variant {
                capability.can_disable_reasoning = Some(true);
            }
            capability.efforts_configured = true;
            capability.supported_efforts = efforts.clone();
            capability.default_effort = default_effort.clone();
            capability.accepts_default = has_default;
        }
        model.supported_reasoning_efforts = efforts;
        model.reasoning = Some(supports_reasoning);
    }
    models.sort_by(|left, right| {
        left.sort_order
            .cmp(&right.sort_order)
            .then_with(|| left.id.cmp(&right.id))
    });
    crate::domain::model_catalog::disambiguate_model_labels(
        &mut models,
        |model| model.id.as_str(),
        |model| Some(model.name.as_str()),
        |model| model.provider.clone(),
        |model, label| model.name = label,
    );
    Ok(models)
}

fn configured_efforts(
    capabilities: &std::collections::BTreeMap<
        String,
        crate::domain::client_policy::ClientReasoningCapability,
    >,
) -> Vec<String> {
    if capabilities.values().any(|value| !value.efforts_configured) {
        return Vec::new();
    }
    let mut efforts: Vec<_> = capabilities
        .values()
        .filter(|value| value.supports_reasoning != Some(false))
        .flat_map(|value| &value.supported_efforts)
        .map(|effort| effort.to_ascii_lowercase())
        .filter(|effort| effort != primerouter_core::CanonicalReasoningEffort::None.as_str())
        .collect();
    efforts.sort();
    efforts.dedup();
    efforts
}

fn reasoning_support(
    capabilities: &std::collections::BTreeMap<
        String,
        crate::domain::client_policy::ClientReasoningCapability,
    >,
) -> Option<bool> {
    if capabilities
        .values()
        .any(|value| value.supports_reasoning == Some(true))
    {
        Some(true)
    } else if !capabilities.is_empty()
        && capabilities
            .values()
            .all(|value| value.supports_reasoning == Some(false))
    {
        Some(false)
    } else {
        None
    }
}
