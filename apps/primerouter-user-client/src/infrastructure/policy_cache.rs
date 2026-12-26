use crate::application::model_catalog::CatalogChangeNotifier;
use crate::domain::client_config::{ClientRuntimeConfig, ClientServiceConfig};
use crate::domain::client_policy::{
    ClientApiKeyAccessibleCatalog, ClientApiKeyPrivateSpaceCoverage, ClientPolicySyncStatus,
};
use crate::domain::error::{UserClientApiStatus, UserClientError};
use crate::domain::user::ClientAccountScope;
use crate::infrastructure::dashboard::HttpClientPolicyRelay;
use crate::ports::dashboard::{ClientPolicyRelay, ClientPolicySource, PortResult};
use crate::ports::user_session::ClientUserRepository;
use primerouter_transport::http::client_content::ClientContentCache;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const REFRESH_INTERVAL: Duration = Duration::from_secs(300);

#[derive(Default)]
struct Entry {
    // Read-only UI preview. Never persisted or consulted for request routing.
    routing_preview: Mutex<Option<serde_json::Value>>,
    snapshot: Mutex<SnapshotState>,
    refresh: Mutex<Option<Arc<OnceLock<ClientPolicySyncStatus>>>>,
}

#[derive(Default)]
struct SnapshotState {
    snapshot: Snapshot,
    persisted_content_hash: Option<[u8; 32]>,
}

#[derive(Default, Deserialize, Serialize)]
struct Snapshot {
    catalog: Option<ClientApiKeyAccessibleCatalog>,
    coverage: Option<ClientApiKeyPrivateSpaceCoverage>,
    status: ClientPolicySyncStatus,
}

#[derive(Serialize)]
struct PolicyContentHashInput<'a> {
    catalog: &'a ClientApiKeyAccessibleCatalog,
    coverage: &'a ClientApiKeyPrivateSpaceCoverage,
}

fn policy_content_hash(
    catalog: &ClientApiKeyAccessibleCatalog,
    coverage: &ClientApiKeyPrivateSpaceCoverage,
) -> Option<[u8; 32]> {
    let bytes = serde_json::to_vec(&PolicyContentHashInput { catalog, coverage }).ok()?;
    let digest = Sha256::digest(&bytes);
    let mut hash = [0_u8; 32];
    hash.copy_from_slice(&digest);
    Some(hash)
}

pub(crate) struct CachedClientPolicyRelay {
    entries: Mutex<HashMap<String, Arc<Entry>>>,
    disk: Arc<dyn ClientContentCache + Send + Sync>,
    notifier: Arc<CatalogChangeNotifier>,
}

impl CachedClientPolicyRelay {
    pub(crate) fn new(
        disk: Arc<dyn ClientContentCache + Send + Sync>,
        notifier: Arc<CatalogChangeNotifier>,
    ) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            disk,
            notifier,
        }
    }

    fn key(config: &ClientServiceConfig) -> String {
        format!(
            "client-policy-v1:{}:{}:{}:{:x}",
            config.relay_service_url,
            config.user_id,
            config.api_key_id,
            Sha256::digest(config.client_api_key.as_bytes())
        )
    }

    fn entry(&self, config: &ClientServiceConfig) -> Arc<Entry> {
        let key = Self::key(config);
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .entry(key.clone())
            .or_insert_with(|| {
                let mut snapshot: Snapshot = self
                    .disk
                    .read_content(&key, Some(&config.user_id))
                    .ok()
                    .flatten()
                    .and_then(|value| serde_json::from_str(&value).ok())
                    .unwrap_or_default();
                snapshot.status.syncing = false;
                let persisted_content_hash = snapshot
                    .catalog
                    .as_ref()
                    .zip(snapshot.coverage.as_ref())
                    .and_then(|(catalog, coverage)| policy_content_hash(catalog, coverage));
                Arc::new(Entry {
                    routing_preview: Mutex::new(None),
                    snapshot: Mutex::new(SnapshotState {
                        snapshot,
                        persisted_content_hash,
                    }),
                    refresh: Mutex::new(None),
                })
            })
            .clone()
    }

    pub(crate) fn start_background(
        self: &Arc<Self>,
        runtime: ClientRuntimeConfig,
        users: Arc<dyn ClientUserRepository + Send + Sync>,
    ) -> std::io::Result<()> {
        let weak = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("client-policy-sync".into())
            .spawn(move || {
                let mut next_refresh = Instant::now();
                let mut retry_failures: u32 = 0;
                loop {
                    let Some(cache) = weak.upgrade() else {
                        break;
                    };
                    if Instant::now() >= next_refresh {
                        let mut any_failed = false;
                        match users.stored_users() {
                            Ok(stored) => {
                                for user in stored {
                                    let status = cache.refresh_policy(&runtime.for_user(&user));
                                    if status.failed && status.platform_key_rejection.is_none() {
                                        any_failed = true;
                                    }
                                }
                            }
                            Err(_) => any_failed = true,
                        }
                        if any_failed {
                            retry_failures = retry_failures.saturating_add(1);
                            let backoff_secs =
                                (5_u64 << retry_failures.saturating_sub(1).min(3)).min(60);
                            next_refresh = Instant::now() + Duration::from_secs(backoff_secs);
                        } else {
                            retry_failures = 0;
                            next_refresh = Instant::now() + REFRESH_INTERVAL;
                        }
                    }
                    drop(cache);
                    std::thread::sleep(Duration::from_secs(1));
                }
            })?;
        Ok(())
    }
}

impl ClientPolicySource for CachedClientPolicyRelay {
    fn current_catalog(
        &self,
        config: &ClientServiceConfig,
    ) -> PortResult<ClientApiKeyAccessibleCatalog> {
        let cached = self
            .entry(config)
            .snapshot
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .snapshot
            .catalog
            .clone();
        if let Some(catalog) = cached {
            return Ok(catalog);
        }
        let status = self.refresh_policy(config);
        if let Some(error) = status.platform_key_rejection {
            return Err(error);
        }
        self.entry(config)
            .snapshot
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .snapshot
            .catalog
            .clone()
            .ok_or_else(missing_snapshot)
    }

    fn current_private_space_coverage(
        &self,
        config: &ClientServiceConfig,
    ) -> PortResult<ClientApiKeyPrivateSpaceCoverage> {
        let cached = self
            .entry(config)
            .snapshot
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .snapshot
            .coverage
            .clone();
        if let Some(coverage) = cached {
            return Ok(coverage);
        }
        let status = self.refresh_policy(config);
        if let Some(error) = status.platform_key_rejection {
            return Err(error);
        }
        self.entry(config)
            .snapshot
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .snapshot
            .coverage
            .clone()
            .ok_or_else(missing_snapshot)
    }
}

impl ClientPolicyRelay for CachedClientPolicyRelay {
    fn cached_account_scope(&self, config: &ClientServiceConfig) -> Option<ClientAccountScope> {
        let entry = self.entry(config);
        let state = entry
            .snapshot
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let catalog = state.snapshot.catalog.as_ref()?;
        Some(ClientAccountScope {
            managed_by_org: catalog.managed_by_org,
            org_id: catalog.org_id.clone(),
            org_name: catalog.org_name.clone(),
            workspace_name: catalog.workspace_name.clone(),
        })
    }

    fn routing_preview(&self, config: &ClientServiceConfig) -> Option<serde_json::Value> {
        self.entry(config)
            .routing_preview
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    fn platform_routing(&self, config: &ClientServiceConfig) -> PortResult<serde_json::Value> {
        let entry = self.entry(config);
        let result = HttpClientPolicyRelay.platform_routing(config);
        *entry
            .routing_preview
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = result.as_ref().ok().cloned();
        result
    }

    fn save_platform_routing(
        &self,
        config: &ClientServiceConfig,
        policy: &serde_json::Value,
    ) -> PortResult<serde_json::Value> {
        let saved = HttpClientPolicyRelay.save_platform_routing(config, policy)?;
        self.entry(config)
            .routing_preview
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        self.refresh_policy(config);
        Ok(saved)
    }

    fn refresh_policy(&self, config: &ClientServiceConfig) -> ClientPolicySyncStatus {
        let entry = self.entry(config);
        // Join only an in-flight attempt; each waiter receives that attempt's completed result.
        let attempt = entry
            .refresh
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get_or_insert_with(|| Arc::new(OnceLock::new()))
            .clone();
        attempt
            .get_or_init(|| {
                {
                    let mut state = entry
                        .snapshot
                        .lock()
                        .unwrap_or_else(|error| error.into_inner());
                    state.snapshot.status.syncing = true;
                    state.snapshot.status.last_attempt_at = Some(now_millis());
                }
                let result = HttpClientPolicyRelay
                    .current_catalog(config)
                    .and_then(|catalog| {
                        HttpClientPolicyRelay
                            .current_private_space_coverage(config)
                            .map(|coverage| (catalog, coverage))
                    });
                let next_content_hash = result
                    .as_ref()
                    .ok()
                    .and_then(|(catalog, coverage)| policy_content_hash(catalog, coverage));
                let (status, payload_to_write) = {
                    let mut state = entry
                        .snapshot
                        .lock()
                        .unwrap_or_else(|error| error.into_inner());
                    state.snapshot.status.syncing = false;
                    state.snapshot.status.failed = result.is_err();
                    if let Err(error) = &result {
                        if crate::domain::client_policy::rejects_platform_key(error) {
                            state.snapshot.status.platform_key_rejection = Some(error.clone());
                            entry
                                .routing_preview
                                .lock()
                                .unwrap_or_else(|error| error.into_inner())
                                .take();
                        }
                        tracing::warn!(?error, "Client policy synchronization failed");
                    }
                    let mut payload_to_write = None;
                    if let Ok((catalog, coverage)) = result {
                        state.snapshot.status.platform_key_rejection = None;
                        state.snapshot.catalog = Some(catalog);
                        state.snapshot.coverage = Some(coverage);
                        state.snapshot.status.last_success_at = Some(now_millis());
                        let content_changed = next_content_hash.is_none()
                            || state.persisted_content_hash != next_content_hash;
                        if content_changed {
                            match serde_json::to_string(&state.snapshot) {
                                Ok(value) => {
                                    payload_to_write = Some((value, next_content_hash));
                                }
                                Err(error) => {
                                    tracing::warn!(%error, "Serialize Client policy snapshot failed")
                                }
                            }
                        }
                    }
                    (state.snapshot.status.clone(), payload_to_write)
                };
                // Perform SQLite persistence after releasing entry.snapshot.lock().
                let catalog_changed = payload_to_write.is_some();
                if let Some((value, written_hash)) = payload_to_write {
                    match self.disk.write_content(
                        &Self::key(config),
                        Some(&config.user_id),
                        &value,
                    ) {
                        Ok(()) => {
                            let mut state = entry
                                .snapshot
                                .lock()
                                .unwrap_or_else(|error| error.into_inner());
                            state.persisted_content_hash = written_hash;
                        }
                        Err(error) => {
                            tracing::warn!(%error, "Persist Client policy snapshot failed");
                        }
                    }
                }
                // Do not cache completed attempts for future explicit refreshes (including revocations).
                entry
                    .refresh
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .take();
                if catalog_changed {
                    self.notifier.notify();
                }
                status
            })
            .clone()
    }

    fn policy_sync_status(&self, config: &ClientServiceConfig) -> ClientPolicySyncStatus {
        self.entry(config)
            .snapshot
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .snapshot
            .status
            .clone()
    }
}

fn missing_snapshot() -> UserClientError {
    UserClientError::new(
        UserClientApiStatus::LocalKeyModelCapacityUnavailable,
        "No validated policy snapshot is available. Sync the Client policy before using local keys.",
    )
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
