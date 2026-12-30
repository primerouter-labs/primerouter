use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use primerouter_trust::domain_allowlist;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Built-in public root-domain presets for official public providers.
pub(crate) fn preset_domains_for_provider(provider_code: &str) -> &'static [&'static str] {
    let Ok(code) = primerouter_core::provider::LlmProviderCode::new(provider_code) else {
        return &[];
    };
    if code.is_anthropic_family() {
        &["anthropic.com", "claude.ai", "claude.com"]
    } else if code.is_openai_family() {
        &["openai.com", "chatgpt.com"]
    } else if code.is_google() {
        &["googleapis.com", "google.com"]
    } else {
        match code.as_str() {
            "deepseek" => &["deepseek.com"],
            "kiro" | "kiro_cpa" => &["kiro.dev", "amazonaws.com", "awsapps.com", "aws.dev"],
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) enum BuyerAllowedDomainsResolution {
    Enforce(Vec<String>),
    AllowByokExactHosts,
}

impl Default for BuyerAllowedDomainsResolution {
    fn default() -> Self {
        Self::Enforce(Vec::new())
    }
}

impl BuyerAllowedDomainsResolution {
    pub(crate) fn wire_domains(&self) -> &[String] {
        match self {
            Self::Enforce(domains) => domains.as_slice(),
            Self::AllowByokExactHosts => &[],
        }
    }

    pub(crate) fn allow_byok_exact_hosts(&self) -> bool {
        matches!(self, Self::AllowByokExactHosts)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpstreamDomainPolicy {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) confirmed_domains: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) confirmed_domains_by_provider: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) confirmed_org_ids: Vec<String>,
}

impl UpstreamDomainPolicy {
    pub(crate) fn normalized(self) -> Self {
        let confirmed_domains = normalize_lenient_root_domains(self.confirmed_domains);
        let mut confirmed_domains_by_provider = BTreeMap::new();
        for (provider, domains) in self.confirmed_domains_by_provider {
            let key = provider.trim().to_ascii_lowercase();
            if key.is_empty() {
                continue;
            }
            let normalized = normalize_lenient_root_domains(domains);
            if !normalized.is_empty() {
                confirmed_domains_by_provider.insert(key, normalized);
            }
        }
        let confirmed_org_ids = normalize_org_ids(self.confirmed_org_ids);
        Self {
            confirmed_domains,
            confirmed_domains_by_provider,
            confirmed_org_ids,
        }
    }

    pub(crate) fn validated(self) -> UserClientResult<Self> {
        let confirmed_domains = validate_strict_root_domains(&self.confirmed_domains)?;
        let mut confirmed_domains_by_provider = BTreeMap::new();
        for (provider, domains) in self.confirmed_domains_by_provider {
            let key = provider.trim().to_ascii_lowercase();
            if key.is_empty() {
                continue;
            }
            let validated = validate_strict_root_domains(&domains)?;
            if !validated.is_empty() {
                confirmed_domains_by_provider.insert(key, validated);
            }
        }
        let confirmed_org_ids = validate_strict_org_ids(&self.confirmed_org_ids)?;
        Ok(Self {
            confirmed_domains,
            confirmed_domains_by_provider,
            confirmed_org_ids,
        })
    }

    pub(crate) fn confirmed_for_provider(&self, provider_code: &str) -> Vec<String> {
        let mut combined = self.confirmed_domains.clone();
        let key = provider_code.trim().to_ascii_lowercase();
        if let Some(provider_domains) = self.confirmed_domains_by_provider.get(&key) {
            for domain in provider_domains {
                if !combined.contains(domain) {
                    combined.push(domain.clone());
                }
            }
        }
        combined
    }

    pub(crate) fn confirms_org(&self, org_id: &str) -> bool {
        let target = org_id.trim();
        !target.is_empty()
            && self
                .confirmed_org_ids
                .iter()
                .any(|entry| entry == target)
    }
}

pub(crate) fn resolve_buyer_allowed_domains(
    config: &ClientServiceConfig,
    provider_code: &str,
    model: &str,
    user_policy: &UpstreamDomainPolicy,
) -> UserClientResult<BuyerAllowedDomainsResolution> {
    let preset: Vec<String> = preset_domains_for_provider(provider_code)
        .iter()
        .map(|value| (*value).to_string())
        .collect();
    let is_byok_model = config.is_byok_model(model);
    let is_org_or_byok_route = config.org_gateway_mode || config.managed_by_org || is_byok_model;
    let org_id = config
        .org_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let local_org_byok_authorized =
        config.org_gateway_mode || org_id.is_some_and(|id| user_policy.confirms_org(id));

    if is_org_or_byok_route {
        if local_org_byok_authorized {
            return Ok(BuyerAllowedDomainsResolution::AllowByokExactHosts);
        }
        // Never allow untrusted Relay catalog flags alone to skip domain enforcement.
        // For non-BYOK models with a built-in official preset, fall through to normal
        // preset enforcement; otherwise fail closed until the user locally confirms the org.
        if is_byok_model || preset.is_empty() {
            let org_detail = match org_id {
                Some(id) => format!(
                    "organization '{id}' is not locally confirmed; confirm it in the Outbound Allowlist page or via PUT /_primerouter/client/trust/policy"
                ),
                None => "enterprise/BYOK route has no locally confirmed organization trust root; confirm it in the Outbound Allowlist page or via PUT /_primerouter/client/trust/policy".to_string(),
            };
            return Err(UserClientError::new(
                UserClientApiStatus::TeeTrustPolicyDenied,
                format!(
                    "Enterprise/BYOK outbound domain authorization required for provider '{provider_code}' model '{model}': {org_detail}"
                ),
            ));
        }
    }

    let advertised = config.candidate_allowed_domains(provider_code, model);
    let candidate = if advertised.is_empty() {
        if !preset.is_empty() {
            preset.clone()
        } else {
            return Err(UserClientError::new(
                UserClientApiStatus::TeeTrustPolicyDenied,
                format!(
                    "provider '{provider_code}' has no allowed upstream domains configured for model '{model}'"
                ),
            ));
        }
    } else {
        domain_allowlist::normalize_allowed_domains(&advertised, false).map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::TeeTrustPolicyDenied,
                format!(
                    "Relay advertised invalid allowed upstream domains for provider '{provider_code}': {error}"
                ),
            )
        })?
    };

    let mut approved = preset;
    for domain in user_policy.confirmed_for_provider(provider_code) {
        if !approved.contains(&domain) {
            approved.push(domain);
        }
    }

    if !approved.is_empty() && domain_allowlist::is_subset_of(&candidate, false, &approved) {
        return Ok(BuyerAllowedDomainsResolution::Enforce(candidate));
    }

    let unapproved: Vec<String> = candidate
        .iter()
        .filter(|domain| {
            approved.is_empty()
                || !domain_allowlist::is_subset_of(std::slice::from_ref(*domain), false, &approved)
        })
        .cloned()
        .collect();
    Err(UserClientError::new(
        UserClientApiStatus::TeeTrustPolicyDenied,
        format!(
            "Upstream outbound domain confirmation required for provider '{provider_code}': unapproved domains [{}] (candidate domains: [{}])",
            unapproved.join(", "),
            candidate.join(", ")
        ),
    ))
}

fn normalize_lenient_root_domains(values: Vec<String>) -> Vec<String> {
    let mut normalized = Vec::new();
    for value in values {
        if let Ok(domain) = domain_allowlist::normalize_root_domain(&value)
            && !normalized.contains(&domain)
        {
            normalized.push(domain);
        }
    }
    normalized
}

fn validate_strict_root_domains(values: &[String]) -> UserClientResult<Vec<String>> {
    let mut normalized = Vec::new();
    for value in values {
        let domain = domain_allowlist::normalize_root_domain(value).map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::TeeTrustPolicyDenied,
                format!("invalid allowed upstream domain '{value}': {error}"),
            )
        })?;
        if !normalized.contains(&domain) {
            normalized.push(domain);
        }
    }
    Ok(normalized)
}

fn normalize_org_ids(values: Vec<String>) -> Vec<String> {
    let mut normalized = Vec::new();
    for value in values {
        let trimmed = value.trim();
        if !trimmed.is_empty() && !normalized.iter().any(|existing| existing == trimmed) {
            normalized.push(trimmed.to_string());
        }
    }
    normalized
}

fn validate_strict_org_ids(values: &[String]) -> UserClientResult<Vec<String>> {
    let mut normalized = Vec::new();
    for value in values {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(UserClientError::new(
                UserClientApiStatus::TeeTrustPolicyDenied,
                "confirmedOrgIds must not contain empty organization IDs",
            ));
        }
        if !normalized.iter().any(|existing| existing == trimmed) {
            normalized.push(trimmed.to_string());
        }
    }
    Ok(normalized)
}
