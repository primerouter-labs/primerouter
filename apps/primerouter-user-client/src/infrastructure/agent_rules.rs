use crate::ports::agent_rules::{ClientAgentRuleCache, ClientAgentRuleSource};
use primerouter_agent_context::rules::AgentRuleDocument;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const REFRESH_INTERVAL: Duration = Duration::from_secs(300);

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    revision: u64,
    schema_version: u32,
    payload_json: String,
    payload_sha256: String,
}
struct Snapshot {
    revision: u64,
    hash: String,
    document: Arc<AgentRuleDocument>,
}

pub(crate) struct CachedAgentRules {
    relay_url: String,
    cache: Arc<dyn ClientAgentRuleCache + Send + Sync>,
    active: RwLock<Snapshot>,
    refresh: Mutex<()>,
}

impl CachedAgentRules {
    pub(crate) fn new(
        relay_url: String,
        cache: Arc<dyn ClientAgentRuleCache + Send + Sync>,
    ) -> Self {
        let value = Self {
            relay_url: relay_url.trim_end_matches('/').to_string(),
            cache,
            active: RwLock::new(Snapshot {
                revision: 0,
                hash: String::new(),
                document: Arc::new(AgentRuleDocument::baseline()),
            }),
            refresh: Mutex::new(()),
        };
        let cached = match value.cache.load_agent_rules(&value.relay_url) {
            Ok(envelope) => envelope,
            Err(_) => {
                tracing::warn!(
                    "Agent rule cache could not be read; keeping the reviewed built-in baseline"
                );
                None
            }
        };
        if let Some(envelope) = cached {
            if let Ok((signed, document)) = value.verify(&envelope) {
                *value
                    .active
                    .write()
                    .unwrap_or_else(|error| error.into_inner()) = Snapshot {
                    revision: signed.revision,
                    hash: signed.payload_sha256,
                    document: Arc::new(document),
                };
            } else {
                tracing::warn!("Agent rule cache rejected; keeping the reviewed built-in baseline");
            }
        }
        value
    }
    pub(crate) fn start_background(self: &Arc<Self>) -> std::io::Result<()> {
        let weak = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("client-agent-rules-sync".into())
            .spawn(move || {
                let mut next = std::time::Instant::now();
                loop {
                    let Some(value) = weak.upgrade() else { break };
                    if std::time::Instant::now() >= next {
                        if let Err(error) = value.refresh() {
                            tracing::warn!(
                                %error,
                                "Agent rule refresh rejected; keeping last valid snapshot"
                            );
                        }
                        next = std::time::Instant::now() + REFRESH_INTERVAL;
                    }
                    drop(value);
                    std::thread::sleep(Duration::from_secs(1));
                }
            })?;
        Ok(())
    }
    fn verify(&self, text: &str) -> Result<(Envelope, AgentRuleDocument), String> {
        let envelope: Envelope =
            serde_json::from_str(text).map_err(|_| "invalid release envelope")?;
        if envelope.revision == 0
            || envelope.schema_version != primerouter_agent_context::rules::AGENT_RULE_SCHEMA_VERSION
        {
            return Err("unsupported release schema".into());
        }
        let hash = format!("{:x}", Sha256::digest(envelope.payload_json.as_bytes()));
        if hash != envelope.payload_sha256 {
            return Err("release digest mismatch".into());
        }
        let document: AgentRuleDocument = serde_json::from_str(&envelope.payload_json)
            .map_err(|_| "invalid Agent rule document")?;
        if document.schema_version != envelope.schema_version {
            return Err("release payload schema mismatch".into());
        }
        document.validate().map_err(str::to_string)?;
        Ok((envelope, document))
    }
    fn refresh(&self) -> Result<(), String> {
        let Ok(_guard) = self.refresh.try_lock() else {
            return Ok(());
        };
        let snapshot = self
            .active
            .read()
            .unwrap_or_else(|error| error.into_inner());
        let etag = if snapshot.revision == 0 {
            String::new()
        } else {
            format!("\"{}-{}\"", snapshot.revision, snapshot.hash)
        };
        drop(snapshot);
        let Some(bytes) = primerouter_transport::http::relay_client::get_conditional_public_json(
            &format!("{}/client/agent-rule-bundles/active", self.relay_url),
            &etag,
            None,
        )
        .map_err(|error| error.to_string())?
        else {
            return Ok(());
        };
        let text = String::from_utf8(bytes).map_err(|_| "invalid Agent rule release encoding")?;
        let (signed, document) = self.verify(&text)?;
        let active = self
            .active
            .read()
            .unwrap_or_else(|error| error.into_inner());
        if signed.revision == active.revision && signed.payload_sha256 == active.hash {
            return Ok(());
        }
        drop(active);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        self.cache
            .save_agent_rules(&self.relay_url, &text, now)
            .map_err(|_| "persist Agent rule release")?;
        *self
            .active
            .write()
            .unwrap_or_else(|error| error.into_inner()) = Snapshot {
            revision: signed.revision,
            hash: signed.payload_sha256,
            document: Arc::new(document),
        };
        Ok(())
    }
}
impl ClientAgentRuleSource for CachedAgentRules {
    fn snapshot(&self) -> Arc<AgentRuleDocument> {
        self.active
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .document
            .clone()
    }
}
