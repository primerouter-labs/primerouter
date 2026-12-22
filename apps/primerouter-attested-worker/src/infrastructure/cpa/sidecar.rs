//! CPA sidecar process supervision, memfd sealing, dual-UDS blue-green hot-swap, and
//! credential/config reconciliation.

use crate::application::config::AttestedWorkerConfig;
use crate::application::observation;
use crate::domain::cpa::{
    CpaAttestationMetadata, CpaAuthListResponse, CpaHealthResponse, CpaProbeResponse,
    CpaRuntimeSnapshot, build_cpa_credential_put_body, overlay_security_locked_config,
    sha256_hex_bytes,
};
use crate::domain::credential::{PartnerCredentialFence, StoredPartnerCredential};
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::infrastructure::cpa::proxy_bridge::CpaEgressProxyBridge;
use crate::infrastructure::cpa::uds_client;
use crate::ports::credential::SharedPartnerCredentialRepository;
use bytes::Bytes;
use hyper::{Method, StatusCode};
use rand::RngCore;
use rand::rngs::OsRng;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tonic::transport::Channel;

#[derive(Clone)]
struct StoredBinaryPayload {
    metadata: CpaAttestationMetadata,
    raw_binary: Arc<Vec<u8>>,
}

#[derive(Clone, Default)]
struct StoredConfigPayload {
    revision: u64,
    source_sha256: String,
    merged_yaml: String,
    merged_sha256: String,
}

pub(crate) struct ActiveSidecarHandle {
    pub(crate) uds_path: PathBuf,
    pub(crate) auth_secret: String,
    metadata: CpaAttestationMetadata,
    pid: u32,
    in_flight: AtomicUsize,
    drain_notify: tokio::sync::Notify,
    #[cfg(not(target_os = "linux"))]
    temp_binary_path: Option<PathBuf>,
    #[cfg(target_os = "linux")]
    _memfd: Option<std::os::fd::OwnedFd>,
}

impl ActiveSidecarHandle {
    pub(crate) fn enter_request(self: &Arc<Self>) -> ActiveSidecarLease {
        self.in_flight.fetch_add(1, Ordering::AcqRel);
        ActiveSidecarLease {
            handle: self.clone(),
        }
    }

    pub(crate) fn uds_path(&self) -> &Path {
        &self.uds_path
    }

    pub(crate) fn binary_sha256(&self) -> &str {
        &self.metadata.binary_sha256
    }

    pub(crate) fn auth_secret(&self) -> &str {
        &self.auth_secret
    }
}

pub(crate) struct ActiveSidecarLease {
    handle: Arc<ActiveSidecarHandle>,
}

impl Drop for ActiveSidecarLease {
    fn drop(&mut self) {
        if self.handle.in_flight.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.handle.drain_notify.notify_waiters();
        }
    }
}

struct RunningChild {
    generation: u64,
    handle: Arc<ActiveSidecarHandle>,
    child: Child,
    unhydrated_binding_ids: Vec<String>,
}

pub(crate) struct CpaSidecarManager {
    credentials: SharedPartnerCredentialRepository,
    bridge: Arc<CpaEgressProxyBridge>,
    workdir: PathBuf,
    generation_seq: AtomicU64,
    active_handle: RwLock<Option<Arc<ActiveSidecarHandle>>>,
    stored_binary: RwLock<Option<StoredBinaryPayload>>,
    stored_config: RwLock<StoredConfigPayload>,
    discovered_models: RwLock<HashMap<String, Vec<String>>>,
    in_flight_probes: Mutex<HashSet<String>>,
    swap_lock: tokio::sync::Mutex<()>,
    replacing: AtomicBool,
    restarts: AtomicU64,
    hot_swaps: AtomicU64,
    loaded_credentials: AtomicU32,
    current_pid: AtomicU32,
    running_child: Mutex<Option<Child>>,
}

impl CpaSidecarManager {
    pub(crate) async fn start(
        config: AttestedWorkerConfig,
        relay_channel: Channel,
        credentials: SharedPartnerCredentialRepository,
    ) -> AttestedWorkerResult<Self> {
        #[cfg(target_os = "macos")]
        let workdir = {
            // The macOS user temp path leaves limited space in sockaddr_un.
            let incarnation = sha256_hex_bytes(config.worker_incarnation_id.as_bytes());
            std::env::temp_dir().join(format!("cpa-{}", &incarnation[..24]))
        };
        #[cfg(not(target_os = "macos"))]
        let workdir = std::env::temp_dir().join(format!(
            "primerouter-cpa-{}",
            sanitize_path_component(&config.worker_incarnation_id)
        ));
        std::fs::create_dir_all(&workdir).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                "create isolated CPA runtime directory",
                error,
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&workdir, std::fs::Permissions::from_mode(0o700)).map_err(
                |error| {
                    AttestedWorkerError::runtime(
                        AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                        "set permissions on isolated CPA runtime directory",
                        error,
                    )
                },
            )?;
        }
        #[cfg(target_os = "linux")]
        {
            use std::ffi::CString;
            use std::os::unix::ffi::OsStrExt;
            let (uid, gid) = cpa_sidecar_credentials();
            unsafe {
                if libc::geteuid() == 0 {
                    let c_workdir = CString::new(workdir.as_os_str().as_bytes()).map_err(|_| {
                        AttestedWorkerError::runtime_message(
                            AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                            "encode isolated CPA runtime directory path",
                            "CPA runtime directory path contains interior NUL byte",
                        )
                    })?;
                    if libc::chown(c_workdir.as_ptr(), uid, gid) != 0 {
                        return Err(AttestedWorkerError::runtime(
                            AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                            "chown isolated CPA runtime directory for sidecar uid/gid",
                            std::io::Error::last_os_error(),
                        ));
                    }
                }
            }
        }
        let bridge = Arc::new(CpaEgressProxyBridge::start(config, relay_channel).await?);
        Ok(Self {
            credentials,
            bridge,
            workdir,
            generation_seq: AtomicU64::new(0),
            active_handle: RwLock::new(None),
            stored_binary: RwLock::new(None),
            stored_config: RwLock::new(StoredConfigPayload::default()),
            discovered_models: RwLock::new(HashMap::new()),
            in_flight_probes: Mutex::new(HashSet::new()),
            swap_lock: tokio::sync::Mutex::new(()),
            replacing: AtomicBool::new(false),
            restarts: AtomicU64::new(0),
            hot_swaps: AtomicU64::new(0),
            loaded_credentials: AtomicU32::new(0),
            current_pid: AtomicU32::new(0),
            running_child: Mutex::new(None),
        })
    }

    pub(crate) fn active_handle(&self) -> AttestedWorkerResult<Arc<ActiveSidecarHandle>> {
        self.active_handle
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::WorkerRuntimePolicyNotLoaded,
                    "acquire active CPA sidecar handle",
                    "no CPA binary release is currently active",
                )
            })
    }

    pub(crate) fn active_release(&self) -> Option<CpaAttestationMetadata> {
        self.active_handle
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .map(|handle| handle.metadata.clone())
    }

    pub(crate) fn record_discovered_models(&self, binding_id: &str, models: Vec<String>) {
        if models.is_empty() {
            return;
        }
        self.discovered_models
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(binding_id.to_owned(), models);
    }

    fn cached_discovered_models(&self, binding_id: &str) -> Vec<String> {
        self.discovered_models
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(binding_id)
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) fn runtime_snapshot(&self) -> CpaRuntimeSnapshot {
        let active = self
            .active_handle
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let config = self
            .stored_config
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let pid = self.current_pid.load(Ordering::Relaxed);
        CpaRuntimeSnapshot {
            active_release: active.as_ref().map(|h| h.metadata.clone()),
            config_revision: config.revision,
            config_sha256: config.source_sha256,
            loaded_credential_count: self.loaded_credentials.load(Ordering::Relaxed),
            up: active.is_some() && pid != 0,
            pid: (pid != 0).then_some(pid),
            restarts: self.restarts.load(Ordering::Relaxed),
            hot_swaps: self.hot_swaps.load(Ordering::Relaxed),
        }
    }

    /// Deploy a new CPA binary release via dual-UDS blue-green hot-swap.
    pub(crate) async fn deploy_binary_release(
        self: &Arc<Self>,
        metadata: CpaAttestationMetadata,
        zstd_bytes: &[u8],
    ) -> AttestedWorkerResult<()> {
        observation::observe("cpa.binary_swap", async {
            if metadata.release_id.trim().is_empty()
                || metadata.version.trim().is_empty()
                || metadata.git_commit.trim().is_empty()
                || metadata.binary_sha256.len() != 64
                || !metadata
                    .binary_sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit())
            {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
                    "validate CPA binary release metadata",
                    "CPA binary release metadata or binary sha256 is invalid",
                ));
            }
            if zstd_bytes.is_empty() {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
                    "decompress CPA binary release",
                    "CPA binary release zstd payload is empty",
                ));
            }
            let raw_binary = zstd::stream::decode_all(std::io::Cursor::new(zstd_bytes)).map_err(
                |error| {
                    AttestedWorkerError::runtime(
                        AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
                        "decompress CPA zstd binary payload",
                        error,
                    )
                },
            )?;
            let actual_sha = sha256_hex_bytes(&raw_binary);
            if actual_sha != metadata.binary_sha256.to_ascii_lowercase() {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
                    "verify CPA binary digest",
                    format!(
                        "CPA binary sha256 mismatch: expected {}, got {actual_sha}",
                        metadata.binary_sha256
                    ),
                ));
            }

            let binary = StoredBinaryPayload {
                metadata: CpaAttestationMetadata {
                    binary_sha256: actual_sha,
                    ..metadata
                },
                raw_binary: Arc::new(raw_binary),
            };

            let _guard = self.swap_lock.lock().await;
            if self
                .stored_binary
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .as_ref()
                .is_some_and(|current| {
                    current.metadata.binary_sha256 == binary.metadata.binary_sha256
                })
                && self
                    .active_handle
                    .read()
                    .unwrap_or_else(|p| p.into_inner())
                    .is_some()
            {
                return Ok(());
            }

            let running = self.spawn_and_hydrate(&binary).await?;
            let unhydrated_binding_ids = running.unhydrated_binding_ids;
            let is_hot_swap = self
                .active_handle
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .is_some();

            *self.stored_binary.write().unwrap_or_else(|p| p.into_inner()) = Some(binary);
            let old_handle = self
                .active_handle
                .write()
                .unwrap_or_else(|p| p.into_inner())
                .replace(running.handle.clone());
            self.current_pid.store(running.handle.pid, Ordering::Relaxed);
            self.replacing.store(true, Ordering::Release);
            let old_child = self
                .running_child
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .replace(running.child);
            if is_hot_swap {
                self.hot_swaps.fetch_add(1, Ordering::Relaxed);
            }
            self.spawn_crash_watcher(running.generation);

            if let Some(old) = old_handle {
                let old_pid = old.pid;
                tokio::spawn(async move {
                    drain_and_terminate_old_sidecar(old, old_child, old_pid).await;
                });
            }
            self.replacing.store(false, Ordering::Release);
            drop(_guard);
            self.schedule_cold_start_probes(unhydrated_binding_ids);
            Ok(())
        })
        .await
    }

    /// Overlay Worker security-locked fields over Relay business YAML and push to active sidecar.
    pub(crate) async fn apply_config_revision(
        self: &Arc<Self>,
        revision: u64,
        business_yaml: &str,
    ) -> AttestedWorkerResult<String> {
        observation::observe("cpa.config_apply", async {
            let source_sha256 = sha256_hex_bytes(business_yaml.as_bytes());
            let (merged_yaml, merged_sha256) = overlay_security_locked_config(business_yaml)?;
            let new_config = StoredConfigPayload {
                revision,
                source_sha256: source_sha256.clone(),
                merged_yaml: merged_yaml.clone(),
                merged_sha256,
            };
            let _guard = self.swap_lock.lock().await;
            let handle = self
                .active_handle
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            if let Some(handle) = handle {
                push_config_to_handle(&handle, revision, &merged_yaml).await?;
            }
            tracing::info!(
                name: "worker.observation",
                target: observation::TARGET,
                observation = "runtime",
                stage = "cpa.config_apply",
                revision,
                source_sha256 = new_config.source_sha256.as_str(),
                merged_sha256 = new_config.merged_sha256.as_str(),
                "Applied CPA YAML configuration revision"
            );
            *self.stored_config.write().unwrap_or_else(|p| p.into_inner()) = new_config;
            Ok(source_sha256)
        })
        .await
    }

    pub(crate) fn has_accepted_binding(&self, fence: &PartnerCredentialFence) -> bool {
        self.credentials.get_for_maintenance(fence).is_some()
    }

    pub(crate) async fn probe_new_credential(
        &self,
        credential: &StoredPartnerCredential,
    ) -> AttestedWorkerResult<uds_client::BufferedUdsResponse> {
        // A candidate is absent from the accepted inventory until its profile is verified.
        let _guard = self.swap_lock.lock().await;
        let handle = self.active_handle()?;
        let auth_id = format!("profile-probe-{}", random_hex_secret());
        let proxy_url = self.bridge.register_proxy(&auth_id, credential);
        let probe = async {
            push_credential_to_handle(&handle, &auth_id, credential, proxy_url, Vec::new()).await?;
            let path = format!("/internal/auth/{auth_id}/probe");
            uds_client::send_buffered(
                handle.uds_path(),
                handle.auth_secret(),
                Method::POST,
                &path,
                &[],
                Bytes::new(),
            )
            .await
        }
        .await;
        self.bridge.remove(&auth_id);
        let cleanup = delete_credential_from_handle(&handle, &auth_id).await;
        if let Err(error) = &cleanup {
            tracing::warn!(error = %error, "could not remove CPA profile probe credential");
        }
        let response = probe?;
        cleanup?;
        Ok(response)
    }

    pub(crate) async fn refresh_new_credential(
        &self,
        credential: &StoredPartnerCredential,
    ) -> AttestedWorkerResult<uds_client::BufferedUdsResponse> {
        // A bootstrap candidate is absent from the accepted inventory until refresh and probe pass.
        let _guard = self.swap_lock.lock().await;
        let handle = self.active_handle()?;
        let _lease = handle.enter_request();
        let auth_id = format!("oauth-refresh-{}", random_hex_secret());
        let proxy_url = self.bridge.register_proxy(&auth_id, credential);
        let refresh = async {
            push_credential_to_handle(&handle, &auth_id, credential, proxy_url, Vec::new()).await?;
            let path = format!("/internal/auth/{auth_id}/refresh");
            uds_client::send_buffered(
                handle.uds_path(),
                handle.auth_secret(),
                Method::POST,
                &path,
                &[],
                Bytes::new(),
            )
            .await
        }
        .await;
        self.bridge.remove(&auth_id);
        let cleanup = delete_credential_from_handle(&handle, &auth_id).await;
        if let Err(error) = &cleanup {
            tracing::warn!(error = %error, "could not remove CPA bootstrap refresh credential");
        }
        let response = refresh?;
        cleanup?;
        Ok(response)
    }

    /// Dual-write a CPA OAuth credential into the active sidecar and reconcile loaded count.
    pub(crate) async fn upsert_credential(
        self: &Arc<Self>,
        credential: &StoredPartnerCredential,
    ) -> AttestedWorkerResult<()> {
        self.upsert_credential_inner(credential, true).await
    }

    pub(crate) async fn upsert_credential_without_auto_probe(
        self: &Arc<Self>,
        credential: &StoredPartnerCredential,
    ) -> AttestedWorkerResult<()> {
        self.upsert_credential_inner(credential, false).await
    }

    async fn upsert_credential_inner(
        self: &Arc<Self>,
        credential: &StoredPartnerCredential,
        trigger_auto_probe: bool,
    ) -> AttestedWorkerResult<()> {
        if !credential.is_cpa_oauth() {
            return Ok(());
        }
        let mut unhydrated_binding_ids = Vec::new();
        {
            let _guard = self.swap_lock.lock().await;
            let handle = self.active_handle()?;
            let proxy_url = self.bridge.proxy_url_for(credential);
            let discovered_models = self.cached_discovered_models(credential.binding_id());
            let needs_probe = trigger_auto_probe && discovered_models.is_empty();
            if let Err(error) = push_credential_to_handle(
                &handle,
                credential.binding_id(),
                credential,
                proxy_url,
                discovered_models,
            )
            .await
            {
                self.bridge.remove(credential.binding_id());
                return Err(error);
            }
            if needs_probe {
                unhydrated_binding_ids.push(credential.binding_id().to_owned());
            }
            match self.reconcile_with_handle(&handle).await {
                Ok(reconciled_unhydrated) => {
                    if trigger_auto_probe {
                        unhydrated_binding_ids.extend(reconciled_unhydrated);
                    }
                }
                Err(error) => {
                    tracing::warn!(
                        name: "worker.observation",
                        target: observation::TARGET,
                        observation = "runtime_failure",
                        stage = "cpa.reconcile",
                        error_code = error.error_code(),
                        "CPA credential reconciliation check failed after upsert"
                    );
                    return Err(error);
                }
            }
        }
        self.schedule_cold_start_probes(unhydrated_binding_ids);
        Ok(())
    }

    pub(crate) async fn remove_credential(&self, auth_id: &str) -> AttestedWorkerResult<()> {
        let _guard = self.swap_lock.lock().await;
        let handle = self
            .active_handle
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(handle) = &handle {
            delete_credential_from_handle(handle, auth_id).await?;
        }
        self.bridge.remove(auth_id);
        self.discovered_models
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(auth_id);
        if let Some(handle) = handle {
            let _ = self.reconcile_with_handle(&handle).await;
        } else {
            self.loaded_credentials.store(0, Ordering::Relaxed);
        }
        Ok(())
    }

    fn schedule_cold_start_probes(self: &Arc<Self>, binding_ids: Vec<String>) {
        for binding_id in binding_ids {
            if !self.cached_discovered_models(&binding_id).is_empty() {
                continue;
            }
            let inserted = self
                .in_flight_probes
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(binding_id.clone());
            if !inserted {
                continue;
            }
            let manager = self.clone();
            tokio::spawn(async move {
                let _guard = ProbeInFlightGuard {
                    manager: manager.clone(),
                    binding_id: binding_id.clone(),
                };
                let handle = match manager.active_handle() {
                    Ok(handle) => handle,
                    Err(error) => {
                        tracing::warn!(
                            name: "worker.observation",
                            target: observation::TARGET,
                            observation = "runtime_failure",
                            stage = "cpa.cold_start_probe",
                            binding_id = binding_id.as_str(),
                            error_code = error.error_code(),
                            error = %error,
                            "Skipping CPA cold-start model discovery probe because no sidecar is active"
                        );
                        return;
                    }
                };
                let _lease = handle.enter_request();
                let path = format!("/internal/auth/{binding_id}/probe");
                match uds_client::send_buffered(
                    handle.uds_path(),
                    handle.auth_secret(),
                    Method::POST,
                    &path,
                    &[],
                    Bytes::new(),
                )
                .await
                {
                    Ok(response) => {
                        if let Ok(parsed) = serde_json::from_slice::<CpaProbeResponse>(&response.body)
                            && response.status.is_success()
                            && parsed.ok
                        {
                            if !parsed.models.is_empty() {
                                let stored_cred = manager
                                    .credentials
                                    .list_for_reconciliation()
                                    .into_iter()
                                    .find(|cred| cred.binding_id() == binding_id);
                                if let Some(cred) = stored_cred {
                                    let model_count = parsed.models.len();
                                    manager.record_discovered_models(&binding_id, parsed.models);
                                    tracing::info!(
                                        name: "worker.observation",
                                        target: observation::TARGET,
                                        observation = "runtime",
                                        stage = "cpa.cold_start_probe",
                                        binding_id = binding_id.as_str(),
                                        model_count,
                                        "Hydrated CPA discovered models on cold start"
                                    );
                                    if let Ok(current) = manager.active_handle()
                                        && current.uds_path() != handle.uds_path()
                                        && let Err(error) = manager
                                            .upsert_credential_without_auto_probe(&cred)
                                            .await
                                    {
                                        tracing::warn!(
                                            name: "worker.observation",
                                            target: observation::TARGET,
                                            observation = "runtime_failure",
                                            stage = "cpa.cold_start_probe",
                                            binding_id = binding_id.as_str(),
                                            error_code = error.error_code(),
                                            error = %error,
                                            "Failed to forward cold-start discovered models to hot-swapped CPA sidecar"
                                        );
                                    }
                                }
                            }
                        } else {
                            tracing::warn!(
                                name: "worker.observation",
                                target: observation::TARGET,
                                observation = "runtime_failure",
                                stage = "cpa.cold_start_probe",
                                binding_id = binding_id.as_str(),
                                http_status = u64::from(response.status.as_u16()),
                                "CPA cold-start model discovery probe did not succeed"
                            );
                        }
                    }
                    Err(error) => {
                        tracing::warn!(
                            name: "worker.observation",
                            target: observation::TARGET,
                            observation = "runtime_failure",
                            stage = "cpa.cold_start_probe",
                            binding_id = binding_id.as_str(),
                            error_code = error.error_code(),
                            error = %error,
                            "CPA cold-start model discovery probe failed"
                        );
                    }
                }
            });
        }
    }

    async fn spawn_and_hydrate(
        self: &Arc<Self>,
        binary: &StoredBinaryPayload,
    ) -> AttestedWorkerResult<RunningChild> {
        let generation = self.generation_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let uds_path = self.workdir.join(format!("cpa-{generation}.sock"));
        let _ = std::fs::remove_file(&uds_path);
        let auth_secret = random_hex_secret();

        let (child, handle) =
            spawn_isolated_sidecar(&self.workdir, &uds_path, &auth_secret, binary, generation)?;

        let config_snapshot = self
            .stored_config
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let mut unhydrated_binding_ids = match self.hydrate_standby(&handle, &config_snapshot).await
        {
            Ok(ids) => ids,
            Err(error) => {
                cleanup_failed_spawn(child, &handle);
                return Err(error);
            }
        };

        match self.reconcile_with_handle(&handle).await {
            Ok(ids) => unhydrated_binding_ids.extend(ids),
            Err(error) => {
                cleanup_failed_spawn(child, &handle);
                return Err(error);
            }
        }

        Ok(RunningChild {
            generation,
            handle: Arc::new(handle),
            child,
            unhydrated_binding_ids,
        })
    }

    async fn hydrate_standby(
        &self,
        handle: &ActiveSidecarHandle,
        config: &StoredConfigPayload,
    ) -> AttestedWorkerResult<Vec<String>> {
        wait_for_health(handle).await?;
        if !config.merged_yaml.is_empty() {
            push_config_to_handle(handle, config.revision, &config.merged_yaml).await?;
        }
        let stored_cpa: Vec<StoredPartnerCredential> = self
            .credentials
            .list_for_reconciliation()
            .into_iter()
            .filter(|cred| cred.is_cpa_oauth())
            .collect();
        let mut unhydrated_binding_ids = Vec::new();
        for cred in &stored_cpa {
            let proxy_url = self.bridge.proxy_url_for(cred);
            let discovered_models = self.cached_discovered_models(cred.binding_id());
            if discovered_models.is_empty() {
                unhydrated_binding_ids.push(cred.binding_id().to_owned());
            }
            push_credential_to_handle(
                handle,
                cred.binding_id(),
                cred,
                proxy_url,
                discovered_models,
            )
            .await?;
        }
        Ok(unhydrated_binding_ids)
    }

    async fn reconcile_with_handle(
        &self,
        handle: &ActiveSidecarHandle,
    ) -> AttestedWorkerResult<Vec<String>> {
        let response = uds_client::send_buffered(
            handle.uds_path(),
            handle.auth_secret(),
            Method::GET,
            "/internal/auth",
            &[],
            Bytes::new(),
        )
        .await?;
        if !response.status.is_success() {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                "list CPA sidecar credentials",
                format!(
                    "CPA /internal/auth returned HTTP {}",
                    response.status.as_u16()
                ),
            ));
        }
        let parsed: CpaAuthListResponse = serde_json::from_slice(&response.body).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
                "parse CPA /internal/auth list",
                error,
            )
        })?;
        let sidecar_ids: HashSet<String> = parsed
            .items
            .into_iter()
            .map(|entry| entry.auth_id)
            .collect();
        let store_cpa: Vec<StoredPartnerCredential> = self
            .credentials
            .list_for_reconciliation()
            .into_iter()
            .filter(|cred| cred.is_cpa_oauth())
            .collect();
        let store_ids: HashSet<String> = store_cpa
            .iter()
            .map(|cred| cred.binding_id().to_string())
            .collect();

        // Push any credentials present in Worker store but missing from CPA.
        let mut unhydrated_binding_ids = Vec::new();
        for cred in &store_cpa {
            if !sidecar_ids.contains(cred.binding_id()) {
                let proxy_url = self.bridge.proxy_url_for(cred);
                let discovered_models = self.cached_discovered_models(cred.binding_id());
                if discovered_models.is_empty() {
                    unhydrated_binding_ids.push(cred.binding_id().to_owned());
                }
                push_credential_to_handle(
                    handle,
                    cred.binding_id(),
                    cred,
                    proxy_url,
                    discovered_models,
                )
                .await?;
            }
        }
        // Remove any stale credentials in CPA no longer present in Worker store.
        for auth_id in &sidecar_ids {
            if !store_ids.contains(auth_id) {
                delete_credential_from_handle(handle, auth_id).await?;
            }
        }
        self.bridge.retain_only(&store_ids);
        self.discovered_models
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|auth_id, _| store_ids.contains(auth_id));
        let count = u32::try_from(store_ids.len()).unwrap_or(u32::MAX);
        self.loaded_credentials.store(count, Ordering::Relaxed);
        Ok(unhydrated_binding_ids)
    }

    fn spawn_crash_watcher(self: &Arc<Self>, generation: u64) {
        let manager = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                if crate::domain::lifecycle::snapshot().stopping {
                    return;
                }
                let current_gen = manager.generation_seq.load(Ordering::Acquire);
                if current_gen != generation {
                    return;
                }
                let exited_status = {
                    let mut guard = manager
                        .running_child
                        .lock()
                        .unwrap_or_else(|p| p.into_inner());
                    let Some(child) = guard.as_mut() else {
                        return;
                    };
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            let _ = guard.take();
                            Some(Ok(status))
                        }
                        Ok(None) => None,
                        Err(error) => {
                            let _ = guard.take();
                            Some(Err(error))
                        }
                    }
                };
                let Some(exit) = exited_status else {
                    continue;
                };
                if manager.replacing.load(Ordering::Acquire)
                    || crate::domain::lifecycle::snapshot().stopping
                {
                    return;
                }
                manager.current_pid.store(0, Ordering::Relaxed);
                manager.restarts.fetch_add(1, Ordering::Relaxed);
                tracing::error!(
                    name: "worker.observation",
                    target: observation::TARGET,
                    observation = "runtime_failure",
                    stage = "cpa.sidecar",
                    exit = ?exit,
                    "CPA sidecar exited unexpectedly; restarting and re-hydrating from PartnerCredentialStore"
                );
                let _guard = manager.swap_lock.lock().await;
                if manager.generation_seq.load(Ordering::Acquire) != generation {
                    return;
                }
                let binary = manager
                    .stored_binary
                    .read()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                let Some(binary) = binary else {
                    return;
                };
                match manager.spawn_and_hydrate(&binary).await {
                    Ok(restarted) => {
                        let new_gen = restarted.generation;
                        let new_pid = restarted.handle.pid;
                        let unhydrated_binding_ids = restarted.unhydrated_binding_ids;
                        *manager
                            .active_handle
                            .write()
                            .unwrap_or_else(|p| p.into_inner()) = Some(restarted.handle);
                        *manager
                            .running_child
                            .lock()
                            .unwrap_or_else(|p| p.into_inner()) = Some(restarted.child);
                        manager.current_pid.store(new_pid, Ordering::Relaxed);
                        manager.spawn_crash_watcher(new_gen);
                        drop(_guard);
                        manager.schedule_cold_start_probes(unhydrated_binding_ids);
                        return;
                    }
                    Err(error) => {
                        tracing::error!(
                            name: "worker.observation",
                            target: observation::TARGET,
                            observation = "runtime_failure",
                            stage = "cpa.sidecar.restart",
                            error_code = error.error_code(),
                            "CPA sidecar auto-restart failed; retrying"
                        );
                    }
                }
            }
        });
    }
}

struct ProbeInFlightGuard {
    manager: Arc<CpaSidecarManager>,
    binding_id: String,
}

impl Drop for ProbeInFlightGuard {
    fn drop(&mut self) {
        self.manager
            .in_flight_probes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.binding_id);
    }
}

async fn wait_for_health(handle: &ActiveSidecarHandle) -> AttestedWorkerResult<()> {
    for attempt in 0..100 {
        if let Ok(response) = uds_client::send_buffered(
            handle.uds_path(),
            handle.auth_secret(),
            Method::GET,
            "/internal/health",
            &[],
            Bytes::new(),
        )
        .await
            && response.status.is_success()
        {
            if let Ok(health) = serde_json::from_slice::<CpaHealthResponse>(&response.body)
                && health.ok
            {
                return Ok(());
            }
            if response.status == StatusCode::OK {
                return Ok(());
            }
        }
        if attempt < 99 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    Err(AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
        "wait for CPA sidecar health check",
        "CPA sidecar did not pass /internal/health before startup deadline",
    ))
}

async fn push_config_to_handle(
    handle: &ActiveSidecarHandle,
    _revision: u64,
    merged_yaml: &str,
) -> AttestedWorkerResult<()> {
    let response = uds_client::send_buffered(
        handle.uds_path(),
        handle.auth_secret(),
        Method::PUT,
        "/internal/config",
        &[("content-type", "application/yaml")],
        Bytes::from(merged_yaml.as_bytes().to_vec()),
    )
    .await?;
    if !response.status.is_success() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::WorkerRuntimePolicyJsonInvalid,
            "push merged YAML config to CPA sidecar",
            format!(
                "CPA /internal/config returned HTTP {}: {}",
                response.status.as_u16(),
                String::from_utf8_lossy(&response.body)
            ),
        ));
    }
    Ok(())
}

async fn push_credential_to_handle(
    handle: &ActiveSidecarHandle,
    auth_id: &str,
    credential: &StoredPartnerCredential,
    proxy_url: String,
    discovered_models: Vec<String>,
) -> AttestedWorkerResult<()> {
    let put_body = build_cpa_credential_put_body(credential, proxy_url, discovered_models)?;
    let bytes = serde_json::to_vec(&put_body).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::UpstreamJsonRequestSerializationFailed,
            "serialize CPA /internal/auth payload",
            error,
        )
    })?;
    let path = format!("/internal/auth/{auth_id}");
    let response = uds_client::send_buffered(
        handle.uds_path(),
        handle.auth_secret(),
        Method::PUT,
        &path,
        &[("content-type", "application/json")],
        Bytes::from(bytes),
    )
    .await?;
    if !response.status.is_success() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
            "push credential to CPA sidecar",
            format!(
                "CPA PUT /internal/auth returned HTTP {}: {}",
                response.status.as_u16(),
                String::from_utf8_lossy(&response.body)
            ),
        ));
    }
    Ok(())
}

async fn delete_credential_from_handle(
    handle: &ActiveSidecarHandle,
    auth_id: &str,
) -> AttestedWorkerResult<()> {
    let path = format!("/internal/auth/{auth_id}");
    let response = uds_client::send_buffered(
        handle.uds_path(),
        handle.auth_secret(),
        Method::DELETE,
        &path,
        &[],
        Bytes::new(),
    )
    .await?;
    if !response.status.is_success() && response.status != StatusCode::NOT_FOUND {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
            "delete CPA sidecar credential",
            format!("CPA /internal/auth DELETE returned HTTP {}", response.status),
        ));
    }
    Ok(())
}

async fn drain_and_terminate_old_sidecar(
    old_handle: Arc<ActiveSidecarHandle>,
    old_child: Option<Child>,
    old_pid: u32,
) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while old_handle.in_flight.load(Ordering::Acquire) > 0 {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        let _ = tokio::time::timeout(remaining, old_handle.drain_notify.notified()).await;
    }
    #[cfg(unix)]
    if old_pid > 0 {
        unsafe {
            libc::kill(old_pid as libc::pid_t, libc::SIGTERM);
        }
    }
    if let Some(mut child) = old_child {
        if tokio::time::timeout(Duration::from_secs(5), child.wait())
            .await
            .is_err()
        {
            let _ = child.start_kill();
            let _ = child.wait().await;
        }
    }
    let _ = std::fs::remove_file(&old_handle.uds_path);
    #[cfg(not(target_os = "linux"))]
    if let Some(path) = &old_handle.temp_binary_path {
        let _ = std::fs::remove_file(path);
    }
}

fn cleanup_failed_spawn(mut child: Child, handle: &ActiveSidecarHandle) {
    let _ = child.start_kill();
    let _ = std::fs::remove_file(&handle.uds_path);
    #[cfg(not(target_os = "linux"))]
    if let Some(path) = &handle.temp_binary_path {
        let _ = std::fs::remove_file(path);
    }
}

fn spawn_isolated_sidecar(
    workdir: &Path,
    uds_path: &Path,
    auth_secret: &str,
    binary: &StoredBinaryPayload,
    generation: u64,
) -> AttestedWorkerResult<(Child, ActiveSidecarHandle)> {
    let args = [
        "--uds".to_string(),
        uds_path.to_string_lossy().into_owned(),
        "--auth-secret".to_string(),
        auth_secret.to_string(),
    ];

    #[cfg(target_os = "linux")]
    let (mut cmd, memfd) = {
        use std::ffi::CString;
        use std::io::Write;
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

        let name = CString::new("primerouter-cpa-sidecar").expect("valid cstr");
        let raw_fd = unsafe {
            libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING)
        };
        if raw_fd < 0 {
            return Err(AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                "create memfd for CPA sidecar",
                std::io::Error::last_os_error(),
            ));
        }
        let owned_fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
        {
            let mut file = std::fs::File::from(
                owned_fd
                    .try_clone()
                    .map_err(|error| {
                        AttestedWorkerError::runtime(
                            AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                            "clone CPA memfd handle",
                            error,
                        )
                    })?,
            );
            file.write_all(&binary.raw_binary).map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                    "write CPA binary to memfd",
                    error,
                )
            })?;
        }
        unsafe {
            if libc::fchmod(owned_fd.as_raw_fd(), 0o555) != 0 {
                return Err(AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                    "chmod CPA memfd executable",
                    std::io::Error::last_os_error(),
                ));
            }
            let seals = libc::F_SEAL_WRITE
                | libc::F_SEAL_SHRINK
                | libc::F_SEAL_GROW
                | libc::F_SEAL_SEAL;
            if libc::fcntl(owned_fd.as_raw_fd(), libc::F_ADD_SEALS, seals) != 0 {
                return Err(AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                    "seal CPA memfd",
                    std::io::Error::last_os_error(),
                ));
            }
        }
        let fd_path = format!("/proc/self/fd/{}", owned_fd.as_raw_fd());
        let cmd = Command::new(fd_path);
        (cmd, Some(owned_fd))
    };

    #[cfg(not(target_os = "linux"))]
    let (mut cmd, temp_binary_path) = {
        use std::os::unix::fs::PermissionsExt;
        let path = workdir.join(format!("cpa-bin-{generation}"));
        std::fs::write(&path, binary.raw_binary.as_slice()).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                "write CPA binary to controlled dev directory",
                error,
            )
        })?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                "chmod CPA binary executable",
                error,
            )
        })?;
        (Command::new(&path), Some(path))
    };

    cmd.args(&args)
        .current_dir(workdir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", workdir)
        .env("TMPDIR", workdir)
        .env("NO_PROXY", "127.0.0.1,localhost")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(target_os = "linux")]
    unsafe {
        let (uid, gid) = cpa_sidecar_credentials();
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::geteuid() == 0 {
                if libc::setgroups(0, std::ptr::null()) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::setgid(gid) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::setuid(uid) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                // Dropping euid 0 -> unprivileged clears PR_SET_DUMPABLE, which makes
                // /proc/self/fd root-owned (0500) and causes execve("/proc/self/fd/N")
                // to fail with EACCES. Re-enable dumpable before exec so the child can
                // traverse its own /proc/self/fd entry for the sealed memfd.
                if libc::prctl(libc::PR_SET_DUMPABLE, 1, 0, 0, 0) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }

    let mut child = cmd.spawn().map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
            "spawn isolated CPA sidecar process",
            error,
        )
    })?;
    let pid = child.id().unwrap_or(0);
    if let Some(stderr) = child.stderr.take() {
        tokio::spawn(bridge_cpa_stderr_logs(stderr, generation));
    }
    if let Some(stdout) = child.stdout.take() {
        tokio::spawn(drain_cpa_stdout_logs(stdout, generation));
    }

    let handle = ActiveSidecarHandle {
        uds_path: uds_path.to_path_buf(),
        auth_secret: auth_secret.to_string(),
        metadata: binary.metadata.clone(),
        pid,
        in_flight: AtomicUsize::new(0),
        drain_notify: tokio::sync::Notify::new(),
        #[cfg(not(target_os = "linux"))]
        temp_binary_path,
        #[cfg(target_os = "linux")]
        _memfd: memfd,
    };
    Ok((child, handle))
}

async fn bridge_cpa_stderr_logs(stderr: tokio::process::ChildStderr, generation: u64) {
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
            let level = value
                .get("level")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("info");
            let event = value
                .get("event")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("cpa.log");
            let request_id = value
                .get("request_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let account_key = value
                .get("account_key")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let channel_code = value
                .get("channel_code")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let msg = value
                .get("msg")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let error = value
                .get("error")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            match level {
                "error" => tracing::error!(
                    name: "worker.observation",
                    target: observation::TARGET,
                    observation = "cpa_sidecar",
                    stage = event,
                    generation,
                    request.id = request_id,
                    account_key,
                    channel_code,
                    error,
                    "{msg}"
                ),
                "warn" | "warning" => tracing::warn!(
                    name: "worker.observation",
                    target: observation::TARGET,
                    observation = "cpa_sidecar",
                    stage = event,
                    generation,
                    request.id = request_id,
                    account_key,
                    channel_code,
                    error,
                    "{msg}"
                ),
                _ => tracing::info!(
                    name: "worker.observation",
                    target: observation::TARGET,
                    observation = "cpa_sidecar",
                    stage = event,
                    generation,
                    request.id = request_id,
                    account_key,
                    channel_code,
                    error,
                    "{msg}"
                ),
            }
        } else {
            tracing::warn!(
                name: "worker.observation",
                target: observation::TARGET,
                observation = "cpa_sidecar",
                stage = "cpa.stderr_unstructured",
                generation,
                "CPA sidecar emitted unstructured stderr line"
            );
        }
    }
}

async fn drain_cpa_stdout_logs(stdout: tokio::process::ChildStdout, generation: u64) {
    let mut lines = BufReader::new(stdout).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if !line.trim().is_empty() {
            tracing::debug!(
                stage = "cpa.stdout",
                generation,
                "CPA sidecar stdout output omitted"
            );
        }
    }
}

fn random_hex_secret() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    sha256_hex_bytes(&bytes)
}

#[cfg(target_os = "linux")]
fn cpa_sidecar_credentials() -> (u32, u32) {
    let uid = std::env::var("PRIMEROUTER_CPA_UID")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(65534);
    let gid = std::env::var("PRIMEROUTER_CPA_GID")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(65534);
    (uid, gid)
}

#[cfg(not(target_os = "macos"))]
fn sanitize_path_component(input: &str) -> String {
    input
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Read current resident set size (bytes) of CPA sidecar from Linux kernel procfs.
#[cfg(target_os = "linux")]
pub(crate) fn cpa_process_rss_bytes(pid: u32) -> std::io::Result<u64> {
    let path = format!("/proc/{pid}/status");
    let text = std::fs::read_to_string(path)?;
    let value = text
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "VmRSS missing"))?;
    let mut words = value.split_whitespace();
    let kib = words
        .next()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "VmRSS value missing"))?
        .parse::<u64>()
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    if words.next() != Some("kB") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "unsupported kernel memory unit",
        ));
    }
    Ok(kib * 1024)
}
