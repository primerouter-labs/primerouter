use crate::domain::user::ClientUser;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub(crate) fn api_key_preview(api_key: &str) -> Option<String> {
    let api_key = api_key.trim();
    if api_key.is_empty() {
        return None;
    }
    let chars: Vec<char> = api_key.chars().collect();
    if chars.len() <= 14 {
        return Some("[configured]".to_string());
    }
    let prefix: String = chars[..6].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    Some(format!("{prefix}...{suffix}"))
}

pub const PRODUCTION_CLIENT_BIND_ADDR: &str = "127.0.0.1:18000";
pub const DOCKER_COMPOSE_CLIENT_BIND_ADDR: &str = "0.0.0.0:18000";
pub const PRODUCTION_RELAY_SERVICE_URL: &str = "https://api.primerouter.com";
pub const PRODUCTION_RELAY_GRPC_TARGET: &str = "https://api.primerouter.com:443";
pub const PRODUCTION_PORTAL_BASE_URL: &str = "https://primerouter.com";

#[derive(Debug, Clone)]
pub struct ClientServiceConfig {
    pub client_instance: crate::domain::client_instance::UserClientInstance,
    pub user_id: String,
    pub api_key_id: String,
    pub username: Option<String>,
    pub api_key_name: Option<String>,
    pub bind_addr: String,
    pub relay_service_url: String,
    pub relay_grpc_target: String,
    pub portal_base_url: String,
    pub client_api_key: String,
    pub provider: String,
    pub provider_pinned: bool,
    pub tee_registry_public_key_b64: String,
    pub attestation_verifier: std::sync::Arc<dyn primerouter_trust::AttestationVerifier>,
    pub attestation_max_age_seconds: u64,
    pub responses_state_path: Option<String>,
    pub responses_state_capacity: usize,
    pub(crate) model_providers:
        std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    pub(crate) effort_variant_groups:
        std::collections::BTreeMap<String, crate::domain::client_policy::EffortVariantGroup>,
    pub(crate) allowed_text_models: Vec<String>,
    pub(crate) model_reasoning_capabilities: std::collections::BTreeMap<
        String,
        std::collections::BTreeMap<String, crate::domain::client_policy::ClientReasoningCapability>,
    >,
    pub(crate) model_authors: std::collections::BTreeMap<String, String>,
    pub(crate) model_fallbacks: std::collections::BTreeMap<String, Vec<String>>,
    pub(crate) org_gateway_mode: bool,
    pub(crate) managed_by_org: bool,
    pub(crate) org_id: Option<String>,
    pub(crate) byok_models: std::collections::BTreeSet<String>,
    pub(crate) allowed_domains: crate::domain::client_policy::CatalogAllowedDomains,
    pub(crate) speed_modes: KeySpeedModes,
    pub(crate) last_conversation_models:
        std::sync::Arc<std::sync::RwLock<std::collections::BTreeMap<(String, String), String>>>,
    pub desktop_mode: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct TitleFallbackResolution {
    pub(crate) model: String,
    pub(crate) is_effort_variant: bool,
    pub(crate) lowest_effort: Option<String>,
}

impl ClientServiceConfig {
    pub(crate) fn record_last_conversation_model(&self, model: &str) {
        let model = model.trim();
        if model.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.last_conversation_models.write() {
            guard.insert(
                (self.user_id.clone(), self.api_key_id.clone()),
                model.to_string(),
            );
        }
    }

    pub(crate) fn last_conversation_model(&self) -> Option<String> {
        self.last_conversation_models.read().ok().and_then(|guard| {
            guard
                .get(&(self.user_id.clone(), self.api_key_id.clone()))
                .cloned()
        })
    }

    pub(crate) fn reasoning_capability(
        &self,
        model: &str,
        operation: &str,
    ) -> Option<&crate::domain::client_policy::ClientReasoningCapability> {
        self.model_reasoning_capabilities
            .get(model)
            .and_then(|ops| ops.get(operation))
    }

    pub(crate) fn lowest_supported_effort(&self, model: &str, operation: &str) -> Option<String> {
        let capability = self.reasoning_capability(model, operation)?;
        if !capability.efforts_configured || capability.supports_reasoning == Some(false) {
            return None;
        }
        capability
            .supported_efforts
            .iter()
            .map(|effort| effort.trim().to_ascii_lowercase())
            .filter(|effort| !effort.is_empty())
            .min_by(|left, right| {
                (
                    crate::domain::client_policy::effort_sort_rank(left),
                    left.as_str(),
                )
                    .cmp(&(
                        crate::domain::client_policy::effort_sort_rank(right),
                        right.as_str(),
                    ))
            })
    }

    pub(crate) fn effort_variant_group_for(
        &self,
        model: &str,
    ) -> Option<&crate::domain::client_policy::EffortVariantGroup> {
        let model = model.trim();
        if let Some(group) = self.effort_variant_groups.get(model) {
            return Some(group);
        }
        if let Some(group) = self
            .effort_variant_groups
            .values()
            .find(|group| group.variants.values().any(|exact| exact == model))
        {
            return Some(group);
        }
        for suffix in [
            "-none", "-minimal", "-low", "-medium", "-high", "-xhigh", "-max", "-ultra",
        ] {
            if let Some(base) = model.strip_suffix(suffix)
                && let Some(group) = self.effort_variant_groups.get(base)
            {
                return Some(group);
            }
        }
        None
    }

    fn lowest_variant_in_group(
        group: &crate::domain::client_policy::EffortVariantGroup,
    ) -> Option<String> {
        group
            .variants
            .iter()
            .min_by(|(left, _), (right, _)| {
                (
                    crate::domain::client_policy::effort_sort_rank(left),
                    left.as_str(),
                )
                    .cmp(&(
                        crate::domain::client_policy::effort_sort_rank(right),
                        right.as_str(),
                    ))
            })
            .map(|(_, exact)| exact.clone())
    }

    pub(crate) fn resolve_title_fallback(
        &self,
        operation: Option<crate::domain::provider_api::InboundOperation>,
    ) -> Option<TitleFallbackResolution> {
        let capability_op = operation.map(|op| match op {
            crate::domain::provider_api::InboundOperation::OpenAiResponsesWebsocket => {
                primerouter_core::protocol::operation::OPENAI_RESPONSES
            }
            other => other.as_wire_name(),
        });
        let resolve_candidate = |candidate: &str| -> Option<TitleFallbackResolution> {
            if let Some(group) = self.effort_variant_group_for(candidate) {
                let model = Self::lowest_variant_in_group(group)?;
                return Some(TitleFallbackResolution {
                    model,
                    is_effort_variant: true,
                    lowest_effort: None,
                });
            }
            if self.model_providers.contains_key(candidate) {
                let lowest_effort =
                    capability_op.and_then(|op| self.lowest_supported_effort(candidate, op));
                return Some(TitleFallbackResolution {
                    model: candidate.to_string(),
                    is_effort_variant: false,
                    lowest_effort,
                });
            }
            None
        };

        if let Some(last) = self.last_conversation_model()
            && let Some(resolved) = resolve_candidate(&last)
        {
            return Some(resolved);
        }
        if let Some(op) = capability_op {
            for candidate in &self.allowed_text_models {
                if self.reasoning_capability(candidate, op).is_some()
                    && let Some(resolved) = resolve_candidate(candidate)
                {
                    return Some(resolved);
                }
            }
        }
        for candidate in &self.allowed_text_models {
            if let Some(resolved) = resolve_candidate(candidate) {
                return Some(resolved);
            }
        }
        for candidate in self.model_providers.keys() {
            if let Some(resolved) = resolve_candidate(candidate) {
                return Some(resolved);
            }
        }
        None
    }

    pub(crate) fn resolve_effort_variant_model_for_search(
        &self,
        requested_model: &str,
        requested_effort: Option<&str>,
    ) -> String {
        let requested_model = requested_model.trim();
        if self.model_providers.contains_key(requested_model) {
            return requested_model.to_string();
        }
        let Some(group) = self.effort_variant_groups.get(requested_model) else {
            return requested_model.to_string();
        };
        if let Some(effort) = requested_effort
            .map(str::trim)
            .filter(|value| !value.is_empty())
            && let Some(exact) = group.variants.get(&effort.to_ascii_lowercase())
        {
            return exact.clone();
        }
        group
            .default_model
            .clone()
            .or_else(|| Self::lowest_variant_in_group(group))
            .unwrap_or_else(|| requested_model.to_string())
    }

    pub(crate) fn speed_modes(&self) -> crate::domain::user::ModelSpeedModes {
        self.speed_modes
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&(self.user_id.clone(), self.api_key_id.clone()))
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) fn catalog_contains_model_or_variant(&self, model: &str) -> bool {
        self.model_providers.contains_key(model) || self.effort_variant_groups.contains_key(model)
    }

    pub(crate) fn is_byok_model(&self, model: &str) -> bool {
        self.byok_models.contains(model.trim())
    }

    pub(crate) fn candidate_allowed_domains(&self, provider_code: &str, model: &str) -> Vec<String> {
        let provider_key = provider_code.trim().to_ascii_lowercase();
        let model_key = model.trim();
        if !provider_key.is_empty()
            && !model_key.is_empty()
            && let Some(domains) = self
                .allowed_domains
                .by_provider_model
                .get(&(provider_key.clone(), model_key.to_string()))
            && !domains.is_empty()
        {
            return domains.iter().cloned().collect();
        }
        if !provider_key.is_empty()
            && let Some(domains) = self.allowed_domains.by_provider.get(&provider_key)
            && !domains.is_empty()
        {
            return domains.iter().cloned().collect();
        }
        Vec::new()
    }

    pub(crate) fn fallback_models_for(&self, original_model: &str) -> &[String] {
        self.model_fallbacks
            .get(original_model.trim())
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(crate) fn providers_for_model_or_variant(
        &self,
        model: &str,
    ) -> std::collections::BTreeSet<String> {
        if let Some(providers) = self.model_providers.get(model) {
            return providers.clone();
        }
        let mut providers = std::collections::BTreeSet::new();
        if let Some(group) = self.effort_variant_groups.get(model) {
            for exact_model in group.variants.values() {
                if let Some(exact_providers) = self.model_providers.get(exact_model) {
                    providers.extend(exact_providers.iter().cloned());
                }
            }
        }
        providers
    }

    pub(crate) fn resolve_effort_variant_model(
        &self,
        requested_model: &str,
        requested_effort: Option<&str>,
    ) -> crate::domain::error::UserClientResult<String> {
        use crate::domain::error::{UserClientApiStatus, UserClientError};
        let requested_model = requested_model.trim();
        if self.model_providers.contains_key(requested_model) {
            return Ok(requested_model.to_string());
        }
        let Some(group) = self.effort_variant_groups.get(requested_model) else {
            return Ok(requested_model.to_string());
        };
        let mut available: Vec<&str> = group.variants.keys().map(String::as_str).collect();
        available.sort_by_key(|effort| {
            (
                crate::domain::client_policy::effort_sort_rank(effort),
                *effort,
            )
        });
        match requested_effort
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(raw_effort) => {
                let effort = raw_effort.to_ascii_lowercase();
                group.variants.get(&effort).cloned().ok_or_else(|| {
                    UserClientError::new(
                        UserClientApiStatus::CompletionRouteHintInvalid,
                        format!(
                            "Reasoning effort '{effort}' is not enabled for model '{requested_model}' on this API key (available: {})",
                            available.join(", ")
                        ),
                    )
                })
            }
            None => group.default_model.clone().ok_or_else(|| {
                UserClientError::new(
                    UserClientApiStatus::CompletionRouteHintInvalid,
                    format!(
                        "Default reasoning effort is not enabled for model '{requested_model}' on this API key; specify one of: {}",
                        available.join(", ")
                    ),
                )
            }),
        }
    }

    pub(crate) fn routing_target_for_model(
        &self,
        model: &str,
    ) -> crate::domain::error::UserClientResult<(String, Vec<String>)> {
        use crate::domain::error::{UserClientApiStatus, UserClientError};
        if self.provider_pinned && !self.provider.is_empty() {
            return Ok((self.provider.clone(), Vec::new()));
        }
        let providers = self.model_providers.get(model);
        if let Some(providers) = providers
            && !providers.is_empty()
        {
            let candidates = providers.iter().cloned().collect::<Vec<_>>();
            let fallback_provider =
                if !self.provider.is_empty() && providers.contains(&self.provider) {
                    self.provider.clone()
                } else {
                    candidates[0].clone()
                };
            return Ok((fallback_provider, candidates));
        }
        if !self.provider.is_empty() {
            return Ok((self.provider.clone(), vec![self.provider.clone()]));
        }
        Err(UserClientError::new(
            UserClientApiStatus::LocalKeyRequestScopeDenied,
            "The requested model is not in this API key's accessible catalog",
        ))
    }

    pub(crate) fn provider_for_model(
        &self,
        model: &str,
    ) -> crate::domain::error::UserClientResult<&str> {
        use crate::domain::error::{UserClientApiStatus, UserClientError};
        if self.provider_pinned && !self.provider.is_empty() {
            return Ok(&self.provider);
        }
        if let Some(providers) = self.model_providers.get(model)
            && !providers.is_empty()
        {
            if !self.provider.is_empty() && providers.contains(&self.provider) {
                return Ok(&self.provider);
            }
            if let Some(first) = providers.first() {
                return Ok(first.as_str());
            }
        }
        if !self.provider.is_empty() {
            return Ok(&self.provider);
        }
        Err(UserClientError::new(
            UserClientApiStatus::LocalKeyRequestScopeDenied,
            "The requested model is not in this API key's accessible catalog",
        ))
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ClientStorageDriver {
    Sqlite,
    Mysql,
}

#[derive(Debug, Clone)]
pub struct ClientStorageConfig {
    pub driver: ClientStorageDriver,
    pub database_url: String,
}

#[derive(Clone)]
pub struct OrgGatewayConfig {
    pub org_gateway_key: String,
    pub org_id: String,
}

impl std::fmt::Debug for OrgGatewayConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OrgGatewayConfig")
            .field("org_id", &self.org_id)
            .field("org_gateway_key", &"[redacted]")
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct ClientRuntimeConfig {
    pub client_instance: crate::domain::client_instance::UserClientInstance,
    pub bind_addr: String,
    pub relay_service_url: String,
    pub relay_grpc_target: String,
    pub portal_base_url: String,
    pub tee_registry_public_key_b64: String,
    pub attestation_verifier: std::sync::Arc<dyn primerouter_trust::AttestationVerifier>,
    pub network_config_locked: bool,
    pub attestation_max_age_seconds: u64,
    pub responses_state_path: Option<String>,
    pub responses_state_capacity: usize,
    pub storage: ClientStorageConfig,
    pub desktop_mode: bool,
    pub org_gateway: Option<OrgGatewayConfig>,
    pub(crate) desktop_capability_hash: Option<String>,
    pub(crate) speed_modes: KeySpeedModes,
    pub(crate) last_conversation_models:
        std::sync::Arc<std::sync::RwLock<std::collections::BTreeMap<(String, String), String>>>,
}

type KeySpeedModes = std::sync::Arc<
    std::sync::RwLock<
        std::collections::BTreeMap<(String, String), crate::domain::user::ModelSpeedModes>,
    >,
>;

impl ClientRuntimeConfig {
    pub(crate) fn set_speed_modes(
        &self,
        user_id: &str,
        api_key_id: &str,
        modes: crate::domain::user::ModelSpeedModes,
    ) {
        self.speed_modes
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert((user_id.to_string(), api_key_id.to_string()), modes);
    }

    pub(crate) fn response_history_path(&self, user_id: &str, api_key_id: &str) -> Option<String> {
        tenant_response_state_path(
            self.responses_state_path.as_deref(),
            &format!("{user_id}/{api_key_id}"),
        )
    }

    pub fn for_user(&self, user: &ClientUser) -> ClientServiceConfig {
        if !user.api_key_id.is_empty() {
            self.speed_modes
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .entry((user.user_id.clone(), user.api_key_id.clone()))
                .or_insert_with(|| user.speed_modes.clone());
        }
        ClientServiceConfig {
            client_instance: self.client_instance.clone(),
            user_id: user.user_id.clone(),
            api_key_id: user.api_key_id.clone(),
            username: user.username.clone(),
            api_key_name: user.api_key_name.clone(),
            bind_addr: self.bind_addr.clone(),
            relay_service_url: self.relay_service_url.clone(),
            relay_grpc_target: self.relay_grpc_target.clone(),
            portal_base_url: self.portal_base_url.clone(),
            client_api_key: user.client_api_key.clone(),
            provider: String::new(),
            provider_pinned: false,
            tee_registry_public_key_b64: self.tee_registry_public_key_b64.clone(),
            attestation_verifier: self.attestation_verifier.clone(),
            attestation_max_age_seconds: self.attestation_max_age_seconds,
            responses_state_path: self.response_history_path(&user.user_id, &user.api_key_id),
            responses_state_capacity: self.responses_state_capacity,
            model_providers: std::collections::BTreeMap::new(),
            effort_variant_groups: std::collections::BTreeMap::new(),
            allowed_text_models: Vec::new(),
            model_reasoning_capabilities: std::collections::BTreeMap::new(),
            model_authors: std::collections::BTreeMap::new(),
            model_fallbacks: std::collections::BTreeMap::new(),
            org_gateway_mode: false,
            managed_by_org: false,
            org_id: None,
            byok_models: std::collections::BTreeSet::new(),
            allowed_domains: crate::domain::client_policy::CatalogAllowedDomains::default(),
            speed_modes: std::sync::Arc::clone(&self.speed_modes),
            last_conversation_models: std::sync::Arc::clone(&self.last_conversation_models),
            desktop_mode: self.desktop_mode,
        }
    }
}

fn tenant_response_state_path(base: Option<&str>, user_id: &str) -> Option<String> {
    let base = base.map(str::trim).filter(|value| !value.is_empty())?;
    let digest = format!("{:x}", Sha256::digest(user_id.trim().as_bytes()));
    let path = Path::new(base);
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("responses");
    let extension = path.extension().and_then(|value| value.to_str());
    let file_name = match extension {
        Some(extension) => format!("{stem}-{}.{}", &digest[..16], extension),
        None => format!("{stem}-{}", &digest[..16]),
    };
    Some(
        PathBuf::from(parent)
            .join(file_name)
            .to_string_lossy()
            .into_owned(),
    )
}
