use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::model_catalog::CodexModelConfiguration;
use crate::ports::model_catalog::CodexModelConfigurationSource;
use primerouter_transport::http::client_content::ClientContentCache;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

const PLATFORMS: [&str; 3] = ["macos", "linux", "windows"];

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
}

impl CachedCodexModelCatalog {
    pub(crate) fn new(relay: &str, disk: Arc<dyn ClientContentCache>) -> Arc<Self> {
        let value = Arc::new(Self {
            relay: relay.trim_end_matches('/').into(),
            disk,
            entries: RwLock::new(HashMap::new()),
        });
        for platform in PLATFORMS {
            if let Ok(Some(text)) = value.disk.read_content(&value.key(platform), None)
                && let Ok((envelope, catalog)) = Self::decode(&text, platform)
            {
                value
                    .entries
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(platform.into(), (envelope, catalog));
            }
        }
        value
    }

    fn key(&self, platform: &str) -> String {
        format!("codex-model-catalog-v1:{}:{platform}", self.relay)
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
        let etag = self
            .entries
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(platform)
            .map(|(envelope, _)| {
                format!(
                    "\"{}-{}\"",
                    envelope.client_version, envelope.payload_sha256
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
        self.disk
            .write_content(&self.key(platform), None, &text)
            .map_err(|e| e.to_string())?;
        self.entries
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(platform.into(), (envelope, catalog));
        Ok(())
    }

    pub(crate) fn start_background(self: &Arc<Self>) -> std::io::Result<()> {
        let weak = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("codex-catalog-sync".into())
            .spawn(move || {
                let mut next = Instant::now();
                loop {
                    let Some(value) = weak.upgrade() else { break };
                    if Instant::now() >= next {
                        for platform in PLATFORMS {
                            if let Err(error) = value.refresh(platform) {
                                tracing::warn!(
                                    platform = %platform,
                                    %error,
                                    "Codex catalog refresh failed; retaining cached descriptors"
                                );
                            }
                        }
                        next = Instant::now() + Duration::from_secs(300);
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
        let platform = platform.unwrap_or(if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(target_os = "windows") {
            "windows"
        } else {
            "linux"
        });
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
}
