use super::{ReadError, read_text};
use serde_json::Value;
use std::{collections::HashMap, path::Path};
use url::Url;

const CLAUDE_PROVIDER_ENV_KEYS: &[&str] = &[
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_UNIX_SOCKET",
    "SESSION_INGRESS_URL",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_ANTHROPIC_AWS",
    "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
    "CLAUDE_CODE_USE_MANTLE",
    "CLAUDE_CODE_USE_GATEWAY",
    "CLAUDE_CODE_CUSTOM_OAUTH_URL",
    "CLAUDE_CODE_GATEWAY_TOKEN_FILE_DESCRIPTOR",
    "CLAUDE_CODE_HOST_CREDS_FILE",
    "CLAUDE_SECURESTORAGE_CONFIG_DIR",
];

pub(super) fn require_official_codex(config: &toml::Table) -> Result<(), ReadError> {
    // The verified release rejects legacy selected profiles rather than applying them.
    if config.contains_key("profile") {
        return Err(ReadError::Unsupported);
    }
    // The provider ID selects a configuration entry; neither it nor its display
    // name establishes the endpoint or authentication used by Codex.
    let selected = optional_toml_string(config, "model_provider")?.unwrap_or("openai");
    let providers = config
        .get("model_providers")
        .map(|value| value.as_table().ok_or(ReadError::Invalid))
        .transpose()?;
    let provider = providers
        .and_then(|providers| providers.get(selected))
        .map(|value| value.as_table().ok_or(ReadError::Invalid))
        .transpose()?;
    // Only the built-in entry exists without an explicit provider table.
    if provider.is_none() && selected != "openai" {
        return Err(ReadError::Invalid);
    }
    let provider_url = provider
        .map(|provider| optional_toml_string(provider, "base_url"))
        .transpose()?
        .flatten();
    let endpoint = match provider_url {
        Some(endpoint) => Some(endpoint),
        None if selected == "openai" => {
            optional_toml_string(config, "openai_base_url")?.filter(|value| !value.is_empty())
        }
        // With ChatGPT authentication, an unset provider URL uses Codex's
        // official ChatGPT endpoint. The reader checks the login below.
        None => None,
    };
    if let Some(endpoint) = endpoint
        && !official_https_endpoint(endpoint, "chatgpt.com")
        && !official_https_endpoint(endpoint, "api.openai.com")
    {
        return Err(ReadError::NonOfficialProvider);
    }
    if let Some(endpoint) = optional_toml_string(config, "chatgpt_base_url")?
        && !official_https_endpoint(endpoint, "chatgpt.com")
    {
        return Err(ReadError::NonOfficialProvider);
    }
    if let Some(provider) = provider {
        // These credentials take precedence over the saved ChatGPT login.
        if optional_toml_string(provider, "env_key")?.is_some()
            || optional_toml_string(provider, "experimental_bearer_token")?.is_some()
        {
            return Err(ReadError::ApiKey);
        }
        if provider.contains_key("auth") {
            return Err(ReadError::Unsupported);
        }
    }
    if let Ok(endpoint) = std::env::var("CODEX_REFRESH_TOKEN_URL_OVERRIDE")
        && !official_https_endpoint(&endpoint, "auth.openai.com")
    {
        return Err(ReadError::NonOfficialProvider);
    }
    if std::env::var("CODEX_APP_SERVER_LOGIN_CLIENT_ID")
        .ok()
        .is_some_and(|id| !id.is_empty() && id != "app_EMoamEEZ73f0CkXaXp7hrann")
    {
        return Err(ReadError::NonOfficialProvider);
    }
    Ok(())
}

pub(super) fn official_claude_configuration(
    home: &Path,
    claude_home: &Path,
    custom: bool,
) -> Result<Value, ReadError> {
    let config = optional_json(&if custom {
        claude_home.join(".claude.json")
    } else {
        home.join(".claude.json")
    })?;
    let settings = optional_json(&claude_home.join("settings.json"))?;
    // Official Claude Code applies global config, then user settings over process env.
    let mut environment: HashMap<String, String> = CLAUDE_PROVIDER_ENV_KEYS
        .iter()
        .filter_map(|key| {
            std::env::var(key)
                .ok()
                .map(|value| ((*key).to_string(), value))
        })
        .collect();
    for source in [&config, &settings] {
        if let Some(env) = source.get("env") {
            let env = env.as_object().ok_or(ReadError::Invalid)?;
            for (key, value) in env {
                if CLAUDE_PROVIDER_ENV_KEYS.contains(&key.as_str()) {
                    environment.insert(
                        key.clone(),
                        value.as_str().ok_or(ReadError::Invalid)?.to_string(),
                    );
                }
            }
        }
    }
    let enabled = |key: &str| {
        environment.get(key).is_some_and(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
    };
    let present = |key: &str| environment.get(key).is_some_and(|value| !value.is_empty());
    if [
        "CLAUDE_CODE_USE_BEDROCK",
        "CLAUDE_CODE_USE_VERTEX",
        "CLAUDE_CODE_USE_FOUNDRY",
        "CLAUDE_CODE_USE_ANTHROPIC_AWS",
        "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
        "CLAUDE_CODE_USE_MANTLE",
        "CLAUDE_CODE_USE_GATEWAY",
    ]
    .iter()
    .any(|key| enabled(key))
        || [
            "CLAUDE_CODE_CUSTOM_OAUTH_URL",
            "ANTHROPIC_UNIX_SOCKET",
            "SESSION_INGRESS_URL",
            "CLAUDE_CODE_GATEWAY_TOKEN_FILE_DESCRIPTOR",
            "CLAUDE_CODE_HOST_CREDS_FILE",
        ]
        .iter()
        .any(|key| present(key))
        || environment
            .get("ANTHROPIC_BASE_URL")
            .is_some_and(|endpoint| {
                !endpoint.is_empty() && !official_https_endpoint(endpoint, "api.anthropic.com")
            })
    {
        return Err(ReadError::NonOfficialProvider);
    }
    if present("CLAUDE_SECURESTORAGE_CONFIG_DIR") {
        return Err(ReadError::Unsupported);
    }
    Ok(config)
}

fn optional_json(path: &Path) -> Result<Value, ReadError> {
    match read_text(path) {
        Ok(text) => {
            let value: Value = serde_json::from_str(&text).map_err(|_| ReadError::Invalid)?;
            if !value.is_object() {
                return Err(ReadError::Invalid);
            }
            Ok(value)
        }
        Err(ReadError::Missing) => Ok(serde_json::json!({})),
        Err(error) => Err(error),
    }
}

fn optional_toml_string<'a>(
    config: &'a toml::Table,
    key: &str,
) -> Result<Option<&'a str>, ReadError> {
    match config.get(key) {
        None => Ok(None),
        Some(toml::Value::String(value)) => Ok(Some(value)),
        _ => Err(ReadError::Invalid),
    }
}

fn official_https_endpoint(value: &str, host: &str) -> bool {
    Url::parse(value).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some(host)
            && url.port_or_known_default() == Some(443)
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    })
}
