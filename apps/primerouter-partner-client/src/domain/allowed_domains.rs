use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use primerouter_trust::domain_allowlist;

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

/// Official API Key exact hosts for BYOK accounts targeting platform-defined API Key channels.
pub(crate) fn official_api_key_exact_hosts(provider_code: &str) -> &'static [&'static str] {
    let Ok(code) = primerouter_core::provider::LlmProviderCode::new(provider_code) else {
        return &[];
    };
    if code.is_anthropic_family() {
        &["api.anthropic.com"]
    } else if code.is_openai_family() {
        &["api.openai.com"]
    } else if code.is_google() {
        &[
            "generativelanguage.googleapis.com",
            "aiplatform.googleapis.com",
        ]
    } else if code.as_str() == "deepseek" {
        &["api.deepseek.com"]
    } else {
        &[]
    }
}

pub(crate) fn extract_exact_hosts_from_execution_config(
    config: &serde_json::Value,
) -> PartnerClientResult<Vec<String>> {
    let mut urls = Vec::new();
    if let Some(endpoints) = config.get("endpoints").and_then(serde_json::Value::as_array) {
        for endpoint in endpoints {
            if let Some(url) = endpoint.get("url").and_then(serde_json::Value::as_str) {
                let trimmed = url.trim();
                if !trimmed.is_empty() {
                    urls.push(trimmed);
                }
            }
        }
    }
    if let Some(models_url) = config.get("modelsUrl").and_then(serde_json::Value::as_str) {
        let trimmed = models_url.trim();
        if !trimmed.is_empty() {
            urls.push(trimmed);
        }
    }
    let mut hosts = Vec::new();
    for url in urls {
        let host = domain_allowlist::extract_url_exact_host(url).map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::TeeTrustPolicyDenied,
                format!("invalid BYOK execution endpoint URL '{url}': {error}"),
            )
        })?;
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    if hosts.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::TeeTrustPolicyDenied,
            "BYOK execution configuration contains no valid upstream endpoints",
        ));
    }
    Ok(hosts)
}

pub(crate) fn resolve_official_channel_domains(
    provider_code: &str,
    relay_domains: &[String],
    persisted_domains: &[String],
    confirmed_domains: &[String],
    silent_sync: bool,
) -> PartnerClientResult<Vec<String>> {
    let preset: Vec<String> = preset_domains_for_provider(provider_code)
        .iter()
        .map(|value| (*value).to_string())
        .collect();

    if !persisted_domains.is_empty() {
        let persisted = domain_allowlist::normalize_allowed_domains(persisted_domains, false)
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::TeeTrustPolicyDenied,
                    format!("persisted allowed upstream domains are invalid: {error}"),
                )
            })?;
        if !relay_domains.is_empty() {
            let candidate = domain_allowlist::normalize_allowed_domains(relay_domains, false)
                .map_err(|error| {
                    PartnerClientError::new(
                        PartnerClientApiStatus::TeeTrustPolicyDenied,
                        format!("Relay channel allowed upstream domains are invalid: {error}"),
                    )
                })?;
            let mut trusted = persisted.clone();
            for domain in &preset {
                if !trusted.contains(domain) {
                    trusted.push(domain.clone());
                }
            }
            if !silent_sync {
                for domain in confirmed_domains {
                    if let Ok(normalized) = domain_allowlist::normalize_root_domain(domain)
                        && !trusted.contains(&normalized)
                    {
                        trusted.push(normalized);
                    }
                }
            }
            if !domain_allowlist::is_subset_of(&candidate, false, &trusted) {
                return Err(PartnerClientError::new(
                    PartnerClientApiStatus::TeeTrustPolicyDenied,
                    format!(
                        "Relay channel allowed upstream domains [{}] exceed locally approved domains [{}]; explicit confirmation is required",
                        candidate.join(", "),
                        trusted.join(", ")
                    ),
                ));
            }
            if !silent_sync && !confirmed_domains.is_empty() {
                return Ok(candidate);
            }
        }
        return Ok(persisted);
    }

    let candidate = if relay_domains.is_empty() {
        if !preset.is_empty() {
            preset.clone()
        } else {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::TeeTrustPolicyDenied,
                format!(
                    "channel for provider '{provider_code}' has no allowed upstream domains configured"
                ),
            ));
        }
    } else {
        domain_allowlist::normalize_allowed_domains(relay_domains, false).map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::TeeTrustPolicyDenied,
                format!("Relay channel allowed upstream domains are invalid: {error}"),
            )
        })?
    };

    if !preset.is_empty() && domain_allowlist::is_subset_of(&candidate, false, &preset) {
        return Ok(candidate);
    }

    if !silent_sync && !confirmed_domains.is_empty() {
        let mut approved = preset;
        for domain in confirmed_domains {
            let normalized = domain_allowlist::normalize_root_domain(domain).map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::TeeTrustPolicyDenied,
                    format!("confirmed allowed upstream domain '{domain}' is invalid: {error}"),
                )
            })?;
            if !approved.contains(&normalized) {
                approved.push(normalized);
            }
        }
        if domain_allowlist::is_subset_of(&candidate, false, &approved) {
            return Ok(candidate);
        }
    }

    Err(PartnerClientError::new(
        PartnerClientApiStatus::TeeTrustPolicyDenied,
        format!(
            "allowed upstream domains [{}] for provider '{provider_code}' are outside built-in presets and require explicit confirmation via confirmedAllowedUpstreamDomains",
            candidate.join(", ")
        ),
    ))
}

pub(crate) fn parse_stored_domains_json(raw: Option<&str>) -> Vec<String> {
    let Some(text) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(text).unwrap_or_default()
}
