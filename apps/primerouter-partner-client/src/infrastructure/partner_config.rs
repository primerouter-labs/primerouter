use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::partner_context::PartnerClientContext;
use crate::infrastructure::relay::{decode_api_response, get_json_from_relay};
use serde::Deserialize;
use std::collections::HashMap;
use std::fmt::{Debug, Formatter};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const PARTNER_CONFIG_TTL: Duration = Duration::from_secs(300);

#[derive(Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerOAuthClientConfig {
    pub(crate) client_id: String,
    #[serde(default)]
    pub(crate) client_secret: Option<String>,
    #[serde(default)]
    pub(crate) token_url: Option<String>,
    #[serde(default)]
    pub(crate) authorize_url: Option<String>,
    #[serde(default)]
    pub(crate) scope: Option<String>,
}

impl Debug for PartnerOAuthClientConfig {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PartnerOAuthClientConfig")
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .field("token_url", &self.token_url)
            .field("authorize_url", &self.authorize_url)
            .field("scope", &self.scope)
            .finish()
    }
}

impl PartnerOAuthClientConfig {
    pub(crate) fn trimmed_client_id(&self) -> Option<&str> {
        let value = self.client_id.trim();
        (!value.is_empty()).then_some(value)
    }

    pub(crate) fn trimmed_client_secret(&self) -> Option<&str> {
        self.client_secret
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    pub(crate) fn trimmed_token_url(&self) -> Option<&str> {
        self.token_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    pub(crate) fn trimmed_authorize_url(&self) -> Option<&str> {
        self.authorize_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    pub(crate) fn trimmed_scope(&self) -> Option<&str> {
        self.scope
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerConfig {
    #[serde(default)]
    pub(crate) oauth_clients: HashMap<String, HashMap<String, PartnerOAuthClientConfig>>,
    #[serde(default)]
    pub(crate) client_versions: HashMap<String, String>,
}

impl PartnerConfig {
    pub(crate) fn oauth_client(
        &self,
        provider: &str,
        channels: &[&str],
    ) -> Option<&PartnerOAuthClientConfig> {
        let provider_clients = self.oauth_clients.get(provider)?;
        for channel in channels {
            if let Some(entry) = provider_clients.get(*channel)
                && entry.trimmed_client_id().is_some()
            {
                return Some(entry);
            }
        }
        None
    }

    pub(crate) fn client_version(&self, client: &str) -> Option<&str> {
        self.client_versions
            .get(client)
            .map(String::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }
}

#[derive(Clone)]
struct CachedPartnerConfig {
    config: PartnerConfig,
    fetched_at: Instant,
}

fn cache() -> &'static Mutex<HashMap<String, CachedPartnerConfig>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedPartnerConfig>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cache_key(config: &PartnerClientContext) -> String {
    config
        .relay_service_url
        .trim()
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

fn cached_partner_config(key: &str) -> Option<PartnerConfig> {
    cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(key)
        .filter(|entry| entry.fetched_at.elapsed() < PARTNER_CONFIG_TTL)
        .map(|entry| entry.config.clone())
}

fn fetch_partner_config_bytes(
    config: &PartnerClientContext,
    url: &str,
) -> PartnerClientResult<Vec<u8>> {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        let owned_config = config.clone();
        let owned_url = url.to_string();
        let run = move || {
            std::thread::spawn(move || get_json_from_relay(&owned_config, &owned_url))
                .join()
                .map_err(|_| {
                    PartnerClientError::new(
                        PartnerClientApiStatus::RelayHttpRequestFailed,
                        "partner config request thread panicked",
                    )
                })?
        };
        return match handle.runtime_flavor() {
            tokio::runtime::RuntimeFlavor::MultiThread => tokio::task::block_in_place(run),
            _ => run(),
        };
    }
    get_json_from_relay(config, url)
}

pub(crate) fn fetch_partner_config(
    config: &PartnerClientContext,
) -> PartnerClientResult<PartnerConfig> {
    let key = cache_key(config);
    if let Some(cached) = cached_partner_config(&key) {
        return Ok(cached);
    }
    let base_url = config.relay_service_url.trim().trim_end_matches('/');
    let url = format!("{base_url}/partner/config");
    let body = fetch_partner_config_bytes(config, &url)?;
    let parsed: PartnerConfig = decode_api_response(&body, "partner config")?;
    cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            key,
            CachedPartnerConfig {
                config: parsed.clone(),
                fetched_at: Instant::now(),
            },
        );
    Ok(parsed)
}

pub(crate) fn fetch_oauth_client(
    config: &PartnerClientContext,
    provider: &str,
    channels: &[&str],
    require_secret: bool,
) -> PartnerClientResult<(PartnerOAuthClientConfig, PartnerConfig)> {
    let key = cache_key(config);
    if let Some(cached) = cached_partner_config(&key) {
        if let Some(client) = cached
            .oauth_client(provider, channels)
            .filter(|entry| !require_secret || entry.trimmed_client_secret().is_some())
            .cloned()
        {
            return Ok((client, cached));
        }
        cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&key);
    }
    let fresh = fetch_partner_config(config)?;
    let channel_label = channels.first().copied().unwrap_or_default();
    let client = fresh
        .oauth_client(provider, channels)
        .cloned()
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::RelayResponseDataMissing,
                format!("Relay partner config is missing oauthClients.{provider}.{channel_label}"),
            )
        })?;
    if require_secret && client.trimmed_client_secret().is_none() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::RelayResponseDataMissing,
            format!(
                "Relay partner config is missing oauthClients.{provider}.{channel_label}.clientSecret"
            ),
        ));
    }
    Ok((client, fresh))
}
