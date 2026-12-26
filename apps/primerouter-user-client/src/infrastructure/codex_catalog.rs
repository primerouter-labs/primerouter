use crate::application::model_catalog::CatalogChangeNotifier;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::model_catalog::CodexModelConfiguration;
use crate::ports::model_catalog::CodexModelConfigurationSource;
use primerouter_transport::http::client_content::ClientContentCache;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

const PLATFORMS: [&str; 3] = ["macos", "linux", "windows"];
const REFRESH_INTERVAL: Duration = Duration::from_secs(300);

fn host_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    client_version: String,
    platforms: Vec<String>,
    payload_sha256: String,
    payload_json: String,
}

pub(crate) struct CachedCodexModelCatalog {
    relay: String,
    disk: Arc<dyn ClientContentCache>,
    entries: RwLock<HashMap<String, (Envelope, CodexModelConfiguration)>>,
    in_flight: Mutex<HashMap<String, Arc<OnceLock<Result<(), String>>>>>,
    notifier: Arc<CatalogChangeNotifier>,
}

impl CachedCodexModelCatalog {
    pub(crate) fn new(
        relay: &str,
        disk: Arc<dyn ClientContentCache>,
        notifier: Arc<CatalogChangeNotifier>,
    ) -> Arc<Self> {
        let value = Arc::new(Self {
            relay: relay.trim_end_matches('/').into(),
            disk,
            entries: RwLock::new(HashMap::new()),
            in_flight: Mutex::new(HashMap::new()),
            notifier,
        });
        let host = host_platform();
        let mut candidates = Vec::with_capacity(PLATFORMS.len());
        candidates.push(host);
        for platform in PLATFORMS {
            if platform != host {
                candidates.push(platform);
            }
        }
        for platform in candidates {
            if value
                .entries
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(platform)
            {
                continue;
            }
            if let Ok(Some(text)) = value.disk.read_content(&value.key(platform), None)
                && let Ok((envelope, catalog)) = Self::decode(&text, platform)
            {
                value.store_in_memory(envelope, catalog);
            }
        }
        value
    }

    fn key(&self, platform: &str) -> String {
        format!("codex-model-catalog-v1:{}:{platform}", self.relay)
    }

    fn store_in_memory(&self, envelope: Envelope, catalog: CodexModelConfiguration) {
        let mut entries = self.entries.write().unwrap_or_else(|e| e.into_inner());
        for supported in &envelope.platforms {
            entries.insert(supported.clone(), (envelope.clone(), catalog.clone()));
        }
    }

    fn decode(text: &str, platform: &str) -> Result<(Envelope, CodexModelConfiguration), String> {
        let envelope: Envelope = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if !envelope.platforms.iter().any(|value| value == platform)
            || envelope.client_version.is_empty()
            || format!("{:x}", Sha256::digest(envelope.payload_json.as_bytes()))
                != envelope.payload_sha256
        {
            return Err("Invalid official Codex catalog provenance or digest".into());
        }
        let catalog: CodexModelConfiguration =
            serde_json::from_str(&envelope.payload_json).map_err(|e| e.to_string())?;
        let mut names = BTreeSet::new();
        if catalog.models.is_empty()
            || !catalog.default_model.is_object()
            || catalog.models.iter().any(|model| {
                model
                    .get("slug")
                    .and_then(|v| v.as_str())
                    .is_none_or(|name| name.is_empty() || !names.insert(name))
            })
        {
            return Err("Invalid official Codex model descriptors".into());
        }
        Ok((envelope, catalog))
    }

    fn refresh(&self, platform: &str) -> Result<(), String> {
        // Join any in-flight refresh for the same platform so concurrent requests never duplicate downloads.
        let attempt = self
            .in_flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(platform.to_owned())
            .or_insert_with(|| Arc::new(OnceLock::new()))
            .clone();
        attempt
            .get_or_init(|| {
                let result = self.fetch_and_store(platform);
                self.in_flight
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(platform);
                result
            })
            .clone()
    }

    fn fetch_and_store(&self, platform: &str) -> Result<(), String> {
        let (etag, previous_sha256) = self
            .entries
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(platform)
            .map(|(envelope, _)| {
                (
                    format!(
                        "\"{}-{}\"",
                        envelope.client_version, envelope.payload_sha256
                    ),
                    Some(envelope.payload_sha256.clone()),
                )
            })
            .unwrap_or_default();
        let Some(bytes) = primerouter_transport::http::relay_client::get_conditional_public_json(
            &format!(
                "{}/client/codex-models/active?platform={platform}",
                self.relay
            ),
            &etag,
            Some(8 * 1024 * 1024),
        )
        .map_err(|e| e.to_string())?
        else {
            return Ok(());
        };
        let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
        let (envelope, catalog) = Self::decode(&text, platform)?;
        let changed = previous_sha256.as_deref() != Some(envelope.payload_sha256.as_str());
        self.disk
            .write_content(&self.key(platform), None, &text)
            .map_err(|e| e.to_string())?;
        self.store_in_memory(envelope, catalog);
        if changed {
            self.notifier.notify();
        }
        Ok(())
    }

    pub(crate) fn start_background(self: &Arc<Self>) -> std::io::Result<()> {
        let weak = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("codex-catalog-sync".into())
            .spawn(move || {
                let platform = host_platform();
                let mut next = Instant::now();
                let mut retry_failures: u32 = 0;
                loop {
                    let Some(value) = weak.upgrade() else { break };
                    if Instant::now() >= next {
                        if let Err(error) = value.refresh(platform) {
                            tracing::warn!(
                                platform = %platform,
                                %error,
                                "Codex catalog refresh failed; retaining cached descriptors"
                            );
                            retry_failures = retry_failures.saturating_add(1);
                            let backoff_secs =
                                (5_u64 << retry_failures.saturating_sub(1).min(3)).min(60);
                            next = Instant::now() + Duration::from_secs(backoff_secs);
                        } else {
                            retry_failures = 0;
                            next = Instant::now() + REFRESH_INTERVAL;
                        }
                    }
                    drop(value);
                    std::thread::sleep(Duration::from_secs(1));
                }
            })?;
        Ok(())
    }
}

impl CodexModelConfigurationSource for CachedCodexModelCatalog {
    fn current(&self, platform: Option<&str>) -> UserClientResult<CodexModelConfiguration> {
        let platform = platform.unwrap_or(host_platform());
        if let Some(catalog) = self
            .entries
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(platform)
            .map(|(_, catalog)| catalog.clone())
        {
            return Ok(catalog);
        }
        if let Err(error) = self.refresh(platform) {
            tracing::warn!(platform = %platform, %error, "Codex on-demand catalog refresh failed");
        }
        self.entries
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(platform)
            .map(|(_, catalog)| catalog.clone())
            .ok_or_else(|| {
                UserClientError::new(
                    UserClientApiStatus::LocalKeyModelCapacityUnavailable,
                    "The requested platform's official Codex catalog has not synchronized yet.",
                )
            })
    }

    fn ensure_cached(&self) -> Result<(), String> {
        let platform = host_platform();
        if self
            .entries
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(platform)
        {
            return Ok(());
        }
        self.refresh(platform)
    }
}
