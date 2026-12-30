use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use reqwest::blocking::{Client, Response};
use reqwest::header::{CONTENT_RANGE, RANGE};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::{Display, Formatter};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
#[cfg(not(windows))]
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use url::Url;

mod installer;

/// The shell only supplies normal process shutdown, after installer handoff.
struct ReadyContext {
    build: BuildInfo,
    state_dir: PathBuf,
    executable: PathBuf,
}
static READY_CONTEXT: OnceLock<ReadyContext> = OnceLock::new();
static EXIT_HANDLER: OnceLock<Arc<dyn Fn() + Send + Sync>> = OnceLock::new();
pub fn register_exit_handler(handler: Arc<dyn Fn() + Send + Sync>) {
    let _ = EXIT_HANDLER.set(handler);
}

pub use installer::run_internal_update_mode;

pub const SIGNATURE_DOMAIN: &str = "primerouter-artifact-v1";
pub const UPDATE_OPERATION_ID_ENV: &str = "PRIMEROUTER_UPDATE_OPERATION_ID";
pub const UPDATE_READY_FILE_ENV: &str = "PRIMEROUTER_UPDATE_READY_FILE";
pub const BUILD_DISTRIBUTION: Option<&str> = option_env!("PRIMEROUTER_DISTRIBUTION");
pub const UPDATE_PUBLIC_KEY_B64: &str = "vU/bAyr429A5O/T1tulf0YrzS0QjC4Yzi6EYd7zoOiY=";
pub const TARGET_WILDCARD: &str = "any";
pub const TARGET_ARCH_UNIVERSAL: &str = "universal";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageFormat {
    TarGz,
}

impl PackageFormat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TarGz => "tar.gz",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "tar.gz" => Some(Self::TarGz),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateOperationKind {
    Update,
    UpdateCheck,
    UpdateInstall,
}

impl UpdateOperationKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Update => "UPDATE",
            Self::UpdateCheck => "UPDATE_CHECK",
            Self::UpdateInstall => "UPDATE_INSTALL",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateOperationPhase {
    Resolve,
    Prepare,
    Download,
    Verify,
    Install,
    Result,
    Persist,
}

impl UpdateOperationPhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Resolve => "RESOLVE",
            Self::Prepare => "PREPARE",
            Self::Download => "DOWNLOAD",
            Self::Verify => "VERIFY",
            Self::Install => "INSTALL",
            Self::Result => "RESULT",
            Self::Persist => "PERSIST",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Product {
    UserClient,
    PartnerClient,
}

impl Product {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "USER_CLIENT" => Some(Self::UserClient),
            "PARTNER_CLIENT" => Some(Self::PartnerClient),
            _ => None,
        }
    }

    pub fn wire_name(self) -> &'static str {
        match self {
            Self::UserClient => "USER_CLIENT",
            Self::PartnerClient => "PARTNER_CLIENT",
        }
    }

    pub fn directory_name(self) -> &'static str {
        match self {
            Self::UserClient => "user-client",
            Self::PartnerClient => "partner-client",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DistributionKind {
    SourceBuild,
    Standalone,
    Desktop,
    DockerCompose,
}

impl DistributionKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "SOURCE_BUILD" => Some(Self::SourceBuild),
            "STANDALONE" => Some(Self::Standalone),
            "DESKTOP" => Some(Self::Desktop),
            "DOCKER_COMPOSE" => Some(Self::DockerCompose),
            _ => None,
        }
    }

    pub fn wire_name(self) -> &'static str {
        match self {
            Self::SourceBuild => "SOURCE_BUILD",
            Self::Standalone => "STANDALONE",
            Self::Desktop => "DESKTOP",
            Self::DockerCompose => "DOCKER_COMPOSE",
        }
    }

    pub fn installable(self) -> bool {
        matches!(self, Self::Standalone | Self::Desktop)
    }

    pub fn directory_name(self) -> &'static str {
        match self {
            Self::SourceBuild => "source-build",
            Self::Standalone => "standalone",
            Self::Desktop => "desktop",
            Self::DockerCompose => "docker-compose",
        }
    }

    pub fn from_build_stamp() -> Self {
        BUILD_DISTRIBUTION
            .and_then(Self::parse)
            .unwrap_or(Self::SourceBuild)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UpdatePhase {
    Idle,
    Checking,
    Available,
    Downloading,
    Verifying,
    ReadyToInstall,
    Installing,
    PendingConfirmation,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildInfo {
    pub product: Product,
    pub distribution_kind: DistributionKind,
    pub version: String,
    pub target_os: String,
    pub target_arch: String,
    pub instance_id: String,
    pub install_supported: bool,
}

impl BuildInfo {
    pub fn detect(product: Product, version: impl Into<String>, instance_id: String) -> Self {
        let distribution_kind = DistributionKind::from_build_stamp();
        Self {
            product,
            distribution_kind,
            version: version.into(),
            target_os: target_os().to_string(),
            target_arch: target_arch().to_string(),
            instance_id,
            install_supported: distribution_kind.installable(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct UpdateConfig {
    pub relay_base_url: String,
    pub build: BuildInfo,
    pub state_dir: PathBuf,
    pub install_root: PathBuf,
    pub installer_executable: PathBuf,
    pub request_timeout: Duration,
    pub download_idle_timeout: Duration,
}

impl UpdateConfig {
    pub fn detect(
        product: Product,
        version: impl Into<String>,
        relay_base_url: impl Into<String>,
    ) -> Result<Self, UpdateError> {
        let state_dir = primerouter_maintenance::data_root(match product {
            Product::UserClient => primerouter_maintenance::Product::User,
            Product::PartnerClient => primerouter_maintenance::Product::Partner,
        })
        .map_err(|error| UpdateError::Io(ErrorCause::source(error)))?
        .join("updates");
        let instance_id = load_or_create_instance_id(&state_dir)?;
        let mut build = BuildInfo::detect(product, version, instance_id);
        let install_root = require_absolute_path(
            "PRIMEROUTER_INSTALL_ROOT",
            env_path("PRIMEROUTER_INSTALL_ROOT").unwrap_or_else(|| state_dir.join("installer")),
        )?;
        let installer_executable = std::env::current_exe().map_err(|error| {
            UpdateError::Configuration(ErrorCause::with_detail(
                format!("cannot locate this Client: {error}"),
                error,
            ))
        })?;
        build.install_supported &= match build.distribution_kind {
            DistributionKind::Standalone => installer_executable.is_file(),
            DistributionKind::Desktop => {
                installer_executable.is_file() && !cfg!(target_os = "linux")
            }
            DistributionKind::SourceBuild | DistributionKind::DockerCompose => false,
        };
        Ok(Self {
            relay_base_url: relay_base_url.into(),
            build,
            state_dir,
            install_root,
            installer_executable,
            request_timeout: Duration::from_secs(30),
            download_idle_timeout: Duration::from_secs(30),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadSource {
    pub name: String,
    pub url: String,
    pub priority: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateArtifact {
    pub distribution_kind: DistributionKind,
    pub target_os: String,
    pub target_arch: String,
    pub package_format: String,
    pub file_name: String,
    pub content_type: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub signature_b64: String,
    pub sources: Vec<DownloadSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateResolution {
    pub product: Product,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub required: bool,
    pub minimum_version: Option<String>,
    pub release_notes: Option<String>,
    pub published_time: Option<u64>,
    pub artifact: Option<UpdateArtifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSnapshot {
    pub build: BuildInfo,
    #[serde(default = "default_auto_update_enabled")]
    pub auto_update_enabled: bool,
    pub phase: UpdatePhase,
    pub resolution: Option<UpdateResolution>,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub active_source: Option<String>,
    pub operation_history: OperationHistory,
    pub checked_at: Option<u64>,
    pub operation_id: Option<String>,
    pub automatic_install_blocked: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallRequest {
    pub operation_id: String,
    pub product: Product,
    pub version: String,
    pub distribution_kind: DistributionKind,
    pub target_os: String,
    pub target_arch: String,
    pub package_format: String,
    pub package_path: PathBuf,
    pub destination_path: PathBuf,
    pub install_root: PathBuf,
    pub sha256: String,
    pub size_bytes: u64,
    pub signature_b64: String,
    pub current_pid: u32,
    pub ready_path: PathBuf,
    pub handoff_path: PathBuf,
    pub started_at: u64,
    pub graceful_exit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallResult {
    pub operation_id: String,
    pub outcome: InstallOutcome,
    pub failure: Option<FailureRecord>,
    pub detail: Option<String>,
    pub launched_pid: Option<u32>,
    pub completed_at: u64,
    pub mutation_started: bool,
    pub installer_exit_code: Option<i32>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InstallOutcome {
    Completed,
    Failed,
    PendingConfirmation,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateReady {
    operation_id: String,
    version: String,
    pid: u32,
    ready_at: u64,
    destination_path: PathBuf,
}

#[derive(Debug, Deserialize)]
struct RelayEnvelope<T> {
    data: Option<T>,
    message: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct RejectedArtifact {
    identity: String,
    attempts: u32,
    retry_at_ms: u64,
}

use primerouter_error_contract::{ErrorCause, ErrorContract, FailureRecord};
use primerouter_operations::{OperationHistory, Outcome};

#[derive(Debug, ErrorContract)]
pub enum UpdateError {
    #[error_contract(
        http = 500,
        biz = 360001,
        code = "UPDATE_CONFIGURATION_INVALID",
        message = "Update configuration is invalid"
    )]
    Configuration(#[error_source] ErrorCause),
    #[error_contract(
        http = 409,
        biz = 360002,
        code = "UPDATE_BUSY",
        message = "An update operation is already in progress"
    )]
    Busy(#[error_source] ErrorCause),
    #[error_contract(
        http = 502,
        biz = 360003,
        code = "UPDATE_NETWORK_FAILED",
        message = "Update network request failed"
    )]
    Network(#[error_source] ErrorCause),
    #[error_contract(
        http = 502,
        biz = 360004,
        code = "UPDATE_PROTOCOL_INVALID",
        message = "Update response or package metadata is invalid"
    )]
    Protocol(#[error_source] ErrorCause),
    #[error_contract(
        http = 502,
        biz = 360005,
        code = "UPDATE_VERIFICATION_FAILED",
        message = "Update verification failed"
    )]
    Verification(#[error_source] ErrorCause),
    #[error_contract(
        http = 500,
        biz = 360006,
        code = "UPDATE_IO_FAILED",
        message = "Update file operation failed"
    )]
    Io(#[error_source] ErrorCause),
    #[error_contract(
        http = 409,
        biz = 360007,
        code = "UPDATE_INSTALL_UNAVAILABLE",
        message = "This client cannot install the update"
    )]
    InstallUnavailable(#[error_source] ErrorCause),
    #[error_contract(
        http = 500,
        biz = 360008,
        code = "UPDATE_INSTALLER_FAILED",
        message = "Update installer failed"
    )]
    Installer(#[error_source] ErrorCause),
    #[error_contract(
        http = 500,
        biz = 360009,
        code = "UPDATE_LEGACY_OPERATION_FAILURE",
        message = "A previous update operation failed"
    )]
    LegacyOperationFailure,
    #[error_contract(
        http = 500,
        biz = 360010,
        code = "UPDATE_OPERATION_INTERRUPTED",
        message = "The update operation was interrupted"
    )]
    OperationInterrupted,
    #[error_contract(
        http = 500,
        biz = 360011,
        code = "UPDATE_INSTALLER_RESULT_MISSING",
        message = "The installer stopped without reporting a result"
    )]
    InstallerResultMissing,
    #[error_contract(
        http = 502,
        biz = 360012,
        code = "UPDATE_DOWNLOAD_SOURCES_EXHAUSTED",
        message = "All update download sources failed"
    )]
    DownloadSourcesExhausted {
        #[error_causes]
        attempts: Vec<UpdateError>,
    },
}

impl Display for UpdateError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let identity = self.identity();
        write!(
            f,
            "{} ({}): {}",
            identity.error_code(),
            identity.biz_code(),
            identity.message()
        )?;
        if let Some(cause) = std::error::Error::source(self) {
            write!(f, ": {cause}")?;
        }
        Ok(())
    }
}
impl std::error::Error for UpdateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Configuration(cause) => Some(cause),
            Self::Busy(cause) => Some(cause),
            Self::Network(cause) => Some(cause),
            Self::Protocol(cause) => Some(cause),
            Self::Verification(cause) => Some(cause),
            Self::Io(cause) => Some(cause),
            Self::InstallUnavailable(cause) => Some(cause),
            Self::Installer(cause) => Some(cause),
            Self::DownloadSourcesExhausted { attempts } => attempts
                .last()
                .map(|e| e as &(dyn std::error::Error + 'static)),
            _ => None,
        }
    }
}
impl From<std::io::Error> for UpdateError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(ErrorCause::source(error))
    }
}

#[derive(Clone)]
pub struct UpdateManager {
    runtime: Arc<UpdateRuntime>,
    background_worker: bool,
}

struct UpdateRuntime {
    background_started: AtomicBool,
    background_stopped: AtomicBool,
    config: Arc<UpdateConfig>,
    state: Arc<Mutex<UpdateSnapshot>>,
    operation: Arc<Mutex<()>>,
    policy_checked: Arc<AtomicBool>,
    update_required: AtomicBool,
    wake: Arc<(Mutex<u64>, Condvar)>,
}

impl Drop for UpdateRuntime {
    fn drop(&mut self) {
        // Wake the weakly-owned worker when the last real manager is released.
        let mut generation = self.wake.0.lock().unwrap_or_else(|e| e.into_inner());
        *generation = generation.wrapping_add(1);
        self.wake.1.notify_all();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutingBlockReason {
    PolicyCheckPending,
    UpdateRequired,
}

impl UpdateManager {
    pub fn new(mut config: UpdateConfig) -> Result<Self, UpdateError> {
        config.build.install_supported &= config.build.distribution_kind.installable();
        Version::parse(&config.build.version).map_err(|error| {
            UpdateError::Configuration(ErrorCause::with_detail(
                format!("invalid build version: {error}"),
                error,
            ))
        })?;
        fs::create_dir_all(&config.state_dir)?;
        let state_path = config.state_dir.join("state.json");
        let initial = UpdateSnapshot {
            build: config.build.clone(),
            auto_update_enabled: config.build.install_supported,
            phase: UpdatePhase::Idle,
            resolution: None,
            downloaded_bytes: 0,
            total_bytes: None,
            active_source: None,
            operation_history: OperationHistory::default(),
            checked_at: None,
            operation_id: None,
            automatic_install_blocked: None,
        };
        let mut state = match fs::read(&state_path) {
            // This file is auxiliary UI state. A damaged file must not prevent startup.
            Ok(bytes) => match serde_json::from_slice::<UpdateSnapshot>(&bytes) {
                Ok(state) => state,
                Err(error) => {
                    eprintln!(
                        "PrimeRouter update state at {} could not be parsed ({error}); resetting auxiliary state",
                        state_path.display()
                    );
                    initial
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => initial,
            Err(error) => return Err(UpdateError::Io(ErrorCause::source(error))),
        };
        let install_result = apply_install_result(&mut state, &config.state_dir);
        if state.build.version != config.build.version && state.operation_id.is_none() {
            let _ = fs::remove_dir_all(config.state_dir.join("downloads"));
        }
        normalize_persisted_state(&mut state, &config.build);
        let (_, late_result) =
            recover_interrupted_install(&mut state, &config.state_dir, &config.install_root);
        let update_required = state
            .resolution
            .as_ref()
            .is_some_and(|resolution| resolution.required);
        atomic_write_json(&state_path, &state)?;
        if let Some(path) = install_result.or(late_result) {
            let _ = fs::remove_file(path);
        }
        let _ = READY_CONTEXT.set(ReadyContext {
            build: config.build.clone(),
            state_dir: config.state_dir.clone(),
            executable: config.installer_executable.clone(),
        });
        Ok(Self {
            background_worker: false,
            runtime: Arc::new(UpdateRuntime {
                background_started: AtomicBool::new(false),
                background_stopped: AtomicBool::new(false),
                config: Arc::new(config),
                state: Arc::new(Mutex::new(state)),
                operation: Arc::new(Mutex::new(())),
                policy_checked: Arc::new(AtomicBool::new(false)),
                update_required: AtomicBool::new(update_required),
                wake: Arc::new((Mutex::new(0), Condvar::new())),
            }),
        })
    }

    pub fn snapshot(&self) -> UpdateSnapshot {
        let mut state = self.lock_state();
        let previous_phase = state.phase;
        let result_path = apply_install_result(&mut state, &self.runtime.config.state_dir);
        let (recovered, late_result) = recover_interrupted_install(
            &mut state,
            &self.runtime.config.state_dir,
            &self.runtime.config.install_root,
        );
        let result_path = result_path.or(late_result);
        if result_path.is_some() || recovered || previous_phase != state.phase {
            match atomic_write_json(&self.runtime.config.state_dir.join("state.json"), &*state) {
                Ok(()) => {
                    if let Some(result_path) = result_path {
                        let _ = fs::remove_file(result_path);
                    }
                }
                Err(error) => {
                    eprintln!("PrimeRouter update state could not be persisted: {error}");
                }
            }
        }
        let mut snapshot = state.clone();
        if self.runtime.config.build.product == Product::PartnerClient {
            if let Some(artifact) = snapshot
                .resolution
                .as_mut()
                .and_then(|value| value.artifact.as_mut())
            {
                artifact.sources.clear();
            }
        }
        snapshot
    }

    pub fn routing_block_reason(&self) -> Option<RoutingBlockReason> {
        if self.runtime.config.build.distribution_kind == DistributionKind::SourceBuild {
            return None;
        }
        if !self.runtime.policy_checked.load(Ordering::Acquire) {
            return Some(RoutingBlockReason::PolicyCheckPending);
        }
        self.runtime
            .update_required
            .load(Ordering::Acquire)
            .then_some(RoutingBlockReason::UpdateRequired)
    }

    pub fn start_background_checks(&self) {
        self.start_background_checks_with_partner_api_key(|| {
            Err(UpdateError::Configuration(ErrorCause::message({
                let detail: String =
                    "the installation owner's Partner credential is unavailable".to_string();
                detail
            })))
        });
    }

    /// Read the current owner's credential only when an automatic Partner
    /// installation is needed. Never store it in update state.
    pub fn start_background_checks_with_partner_api_key(
        &self,
        partner_api_key: impl Fn() -> Result<String, UpdateError> + Send + 'static,
    ) {
        if self.runtime.background_started.swap(true, Ordering::AcqRel) {
            return;
        }
        let weak_runtime = Arc::downgrade(&self.runtime);
        let wake = self.runtime.wake.clone();
        thread::spawn(move || {
            let mut pending_policy_failures: u32 = 0;
            loop {
                let generation = *wake.0.lock().unwrap_or_else(|e| e.into_inner());
                let Some(runtime) = weak_runtime.upgrade() else {
                    break;
                };
                let manager = UpdateManager {
                    runtime,
                    background_worker: true,
                };
                if manager.is_shutting_down() {
                    break;
                }
                let result = manager.refresh_install_policy().and_then(|pending| {
                    if let Some(snapshot) = pending {
                        return Ok(snapshot);
                    }
                    manager.check().and_then(|snapshot| {
                        if manager.is_shutting_down()
                            || !snapshot.auto_update_enabled
                            || !snapshot.build.install_supported
                            || !snapshot
                                .resolution
                                .as_ref()
                                .is_some_and(|value| value.update_available)
                        {
                            return Ok(snapshot);
                        }
                        let credential = if snapshot.build.product == Product::PartnerClient {
                            Some(partner_api_key().inspect_err(|error| {
                                if let Ok(_operation) = manager.begin_operation()
                                    && manager.ensure_install_not_active().is_ok()
                                {
                                    manager.fail(error);
                                }
                            })?)
                        } else {
                            None
                        };
                        manager.install_authorized(credential.as_deref(), true)
                    })
                });
                let policy_checked = manager.runtime.policy_checked.load(Ordering::Acquire);
                let delay = if policy_checked || result.is_ok() {
                    pending_policy_failures = 0;
                    if result.is_ok() {
                        jittered_delay(
                            &manager.runtime.config.build.instance_id,
                            Duration::from_secs(30 * 60),
                            Duration::from_secs(5 * 60),
                        )
                    } else {
                        jittered_delay(
                            &manager.runtime.config.build.instance_id,
                            Duration::from_secs(30),
                            Duration::from_secs(30),
                        )
                    }
                } else {
                    pending_policy_failures = pending_policy_failures.saturating_add(1);
                    match pending_policy_failures {
                        1 => Duration::from_secs(2),
                        2 => Duration::from_secs(5),
                        3 => Duration::from_secs(15),
                        _ => jittered_delay(
                            &manager.runtime.config.build.instance_id,
                            Duration::from_secs(30),
                            Duration::from_secs(30),
                        ),
                    }
                };
                drop(manager);
                let guard = wake.0.lock().unwrap_or_else(|e| e.into_inner());
                let _ = wake.1.wait_timeout_while(guard, delay, |value| {
                    *value == generation && weak_runtime.strong_count() > 0
                });
            }
        });
    }

    /// Stop automatic work without waiting for network or installer processes.
    pub fn shutdown(&self) {
        self.runtime
            .background_stopped
            .store(true, Ordering::Release);
        let mut generation = self
            .runtime
            .wake
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *generation = generation.wrapping_add(1);
        self.runtime.wake.1.notify_all();
    }

    pub fn set_auto_update_enabled(&self, enabled: bool) -> Result<UpdateSnapshot, UpdateError> {
        if enabled && !self.runtime.config.build.install_supported {
            return Err(UpdateError::InstallUnavailable(ErrorCause::message({
                let detail: String = "this build cannot install automatic updates".to_string();
                detail
            })));
        }
        {
            let mut state = self.lock_state();
            let mut next = state.clone();
            next.auto_update_enabled = enabled;
            atomic_write_json(&self.runtime.config.state_dir.join("state.json"), &next)?;
            *state = next;
        }
        let mut generation = self
            .runtime
            .wake
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *generation = generation.wrapping_add(1);
        self.runtime.wake.1.notify_all();
        drop(generation);
        Ok(self.snapshot())
    }

    fn refresh_install_policy(&self) -> Result<Option<UpdateSnapshot>, UpdateError> {
        let snapshot = self.snapshot();
        if !matches!(
            snapshot.phase,
            UpdatePhase::Installing | UpdatePhase::PendingConfirmation
        ) {
            return Ok(None);
        }
        if !self.runtime.policy_checked.load(Ordering::Acquire) {
            let _operation = self.begin_operation()?;
            let resolution = self.resolve()?;
            self.mutate_state(|state| {
                state.resolution = Some(resolution);
                state.checked_at = Some(unix_millis());
            })?;
            self.runtime.policy_checked.store(true, Ordering::Release);
        }
        Ok(Some(self.snapshot()))
    }

    pub fn check(&self) -> Result<UpdateSnapshot, UpdateError> {
        let _operation = self.begin_operation()?;
        self.check_locked(false)
    }

    /// Verify the policy for this process before opening a routing session.
    /// A successful check that was already running also satisfies this request.
    pub fn routing_policy_requires_update(&self) -> Result<bool, UpdateError> {
        match self.routing_block_reason() {
            None => return Ok(false),
            Some(RoutingBlockReason::UpdateRequired) => return Ok(true),
            Some(RoutingBlockReason::PolicyCheckPending) => {}
        }
        let _operation = self
            .runtime
            .operation
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        self.ensure_running()?;
        match self.routing_block_reason() {
            None => Ok(false),
            Some(RoutingBlockReason::UpdateRequired) => Ok(true),
            Some(RoutingBlockReason::PolicyCheckPending) => {
                self.check_locked(true)?;
                Ok(self.routing_block_reason() == Some(RoutingBlockReason::UpdateRequired))
            }
        }
    }

    fn check_locked(&self, routing_policy_only: bool) -> Result<UpdateSnapshot, UpdateError> {
        let phase = self.snapshot().phase;
        if phase == UpdatePhase::PendingConfirmation
            || (routing_policy_only && phase == UpdatePhase::Installing)
        {
            // Policy-only refresh keeps the unresolved installation and its
            // operation identity intact. It cannot download or replay it.
            let resolution = self.resolve()?;
            self.mutate_state(|state| {
                state.resolution = Some(resolution);
                state.checked_at = Some(unix_millis());
            })?;
            self.runtime.policy_checked.store(true, Ordering::Release);
            return Ok(self.snapshot());
        }
        self.ensure_install_not_active()?;
        let operation_id = uuid::Uuid::now_v7().to_string();
        self.start_stage(
            &operation_id,
            UpdateOperationKind::UpdateCheck,
            UpdateOperationPhase::Resolve,
        )?;
        self.mutate_state(|state| {
            state.phase = UpdatePhase::Checking;
        })?;
        let result = self.resolve();
        match result {
            Ok(resolution) => {
                self.mutate_state(|state| {
                    state.phase = if resolution.update_available {
                        UpdatePhase::Available
                    } else {
                        UpdatePhase::Idle
                    };
                    state.checked_at = Some(unix_millis());
                    state.total_bytes = resolution.artifact.as_ref().map(|value| value.size_bytes);
                    state.resolution = Some(resolution);
                })?;
                self.finish_stage(Outcome::Succeeded, None)?;
                self.runtime.policy_checked.store(true, Ordering::Release);
                Ok(self.snapshot())
            }
            Err(error) => {
                self.fail(&error);
                Err(error)
            }
        }
    }

    pub fn install(&self) -> Result<UpdateSnapshot, UpdateError> {
        self.install_authorized(None, false)
    }

    /// Resolve protected Partner package sources using the installation owner's
    /// current credential. The credential is never persisted or sent to mirrors.
    pub fn install_with_partner_api_key(
        &self,
        api_key: &str,
    ) -> Result<UpdateSnapshot, UpdateError> {
        if self.runtime.config.build.product != Product::PartnerClient || api_key.trim().is_empty()
        {
            return Err(UpdateError::Configuration(ErrorCause::message({
                let detail: String = "a Partner credential is required".to_string();
                detail
            })));
        }
        self.install_authorized(Some(api_key), false)
    }

    fn install_authorized(
        &self,
        partner_api_key: Option<&str>,
        automatic: bool,
    ) -> Result<UpdateSnapshot, UpdateError> {
        let _operation = self.begin_operation()?;
        self.ensure_install_not_active()?;
        if automatic && !self.lock_state().auto_update_enabled {
            return Ok(self.snapshot());
        }
        if !self.runtime.config.build.install_supported {
            return Err(UpdateError::InstallUnavailable(ErrorCause::message({
                let detail: String = match self.runtime.config.build.distribution_kind {
                    DistributionKind::DockerCompose => {
                        "update this container with docker compose pull and docker compose up -d"
                    }
                    _ => "this build can check releases but cannot install them",
                }
                .to_string();
                detail
            })));
        }
        let operation_id = uuid::Uuid::now_v7().to_string();
        self.start_stage(
            &operation_id,
            UpdateOperationKind::UpdateInstall,
            UpdateOperationPhase::Resolve,
        )?;
        let result = (|| {
            self.mutate_state(|state| {
                state.phase = UpdatePhase::Checking;
            })?;
            let resolution = match self.resolve_authorized(partner_api_key) {
                Ok(resolution) => resolution,
                Err(error) => {
                    return Err(error);
                }
            };
            self.mutate_state(|state| {
                state.phase = if resolution.update_available {
                    UpdatePhase::Available
                } else {
                    UpdatePhase::Idle
                };
                state.checked_at = Some(unix_millis());
                state.total_bytes = resolution.artifact.as_ref().map(|value| value.size_bytes);
                state.resolution = Some(resolution.clone());
            })?;
            self.runtime.policy_checked.store(true, Ordering::Release);
            let resolution = Some(resolution)
                .filter(|value| value.update_available)
                .ok_or_else(|| {
                    UpdateError::InstallUnavailable(ErrorCause::message({
                        let detail: String = "no update is ready".to_string();
                        detail
                    }))
                })?;
            let version = resolution.latest_version.clone().ok_or_else(|| {
                UpdateError::Protocol(ErrorCause::message({
                    let detail: String = "release version is missing".to_string();
                    detail
                }))
            })?;
            let artifact = resolution.artifact.clone().ok_or_else(|| {
                UpdateError::Protocol(ErrorCause::message({
                    let detail: String = "release artifact is missing".to_string();
                    detail
                }))
            })?;
            if artifact.sources.is_empty() {
                return Err(UpdateError::InstallUnavailable(ErrorCause::message({
                    let detail: String = "authorized download sources are required".to_string();
                    detail
                })));
            }
            if automatic
                && self.lock_state().automatic_install_blocked.as_deref()
                    == Some(
                        signature_payload(self.runtime.config.build.product, &version, &artifact)
                            .as_str(),
                    )
            {
                self.finish_stage(Outcome::Superseded, None)?;
                return Ok(self.snapshot());
            }
            if automatic && self.artifact_retry_deferred(&version, &artifact)? {
                self.finish_stage(Outcome::Superseded, None)?;
                return Ok(self.snapshot());
            }
            self.start_stage(
                &operation_id,
                UpdateOperationKind::UpdateInstall,
                UpdateOperationPhase::Prepare,
            )?;
            let mut canceled = false;
            self.mutate_state(|state| {
                if automatic && !state.auto_update_enabled {
                    canceled = true;
                    return;
                }
                state.phase = UpdatePhase::Downloading;
                state.downloaded_bytes = 0;
                state.total_bytes = Some(artifact.size_bytes);
                state.operation_id = Some(operation_id.clone());
            })?;
            if canceled {
                self.finish_stage(Outcome::Superseded, None)?;
                return Ok(self.snapshot());
            }
            self.prepare_and_launch(&operation_id, &version, &artifact)?;
            Ok(self.snapshot())
        })();
        if let Err(error) = &result {
            self.fail(error);
        }
        result
    }

    fn resolve(&self) -> Result<UpdateResolution, UpdateError> {
        self.resolve_authorized(None)
    }

    fn resolve_authorized(
        &self,
        partner_api_key: Option<&str>,
    ) -> Result<UpdateResolution, UpdateError> {
        let endpoint = if partner_api_key.is_some() {
            "client-downloads/partner/update"
        } else {
            "client-updates/resolve"
        };
        let mut url = Url::parse(&format!(
            "{}/{endpoint}",
            self.runtime.config.relay_base_url.trim_end_matches('/')
        ))
        .map_err(|error| UpdateError::Configuration(ErrorCause::source(error)))?;
        url.query_pairs_mut()
            .append_pair("product", self.runtime.config.build.product.wire_name())
            .append_pair(
                "distributionKind",
                match self.runtime.config.build.distribution_kind {
                    DistributionKind::SourceBuild => DistributionKind::Standalone.wire_name(),
                    value => value.wire_name(),
                },
            )
            .append_pair("targetOs", &self.runtime.config.build.target_os)
            .append_pair("targetArch", &self.runtime.config.build.target_arch)
            .append_pair("currentVersion", &self.runtime.config.build.version);
        let client = self.http_client()?;
        let mut request = client.get(url);
        if let Some(api_key) = partner_api_key {
            let mut credential = reqwest::header::HeaderValue::from_str(api_key).map_err(|_| {
                UpdateError::Configuration(ErrorCause::message({
                    let detail: String = "invalid Partner credential".to_string();
                    detail
                }))
            })?;
            credential.set_sensitive(true);
            request = request.header("Partner-Api-Key", credential);
        }
        let response = request
            .send()
            .map_err(|error| UpdateError::Network(ErrorCause::source(error.without_url())))?;
        let status = response.status();
        if !status.is_success() {
            let detail = response
                .bytes()
                .ok()
                .and_then(|bytes| {
                    serde_json::from_slice::<RelayEnvelope<serde::de::IgnoredAny>>(&bytes)
                        .ok()
                        .and_then(|envelope| envelope.message)
                })
                .filter(|message| !message.trim().is_empty())
                .map(|message| format!("Relay returned HTTP {status}: {message}"))
                .unwrap_or_else(|| format!("Relay returned HTTP {status}"));
            return Err(UpdateError::Network(ErrorCause::message(detail)));
        }
        let envelope: RelayEnvelope<UpdateResolution> = response
            .json()
            .map_err(|error| UpdateError::Protocol(ErrorCause::source(error.without_url())))?;
        let mut resolution = envelope.data.ok_or_else(|| {
            UpdateError::Protocol(ErrorCause::message({
                let detail: String = "Relay response did not include data".to_string();
                detail
            }))
        })?;
        validate_resolution(&self.runtime.config.build, &resolution)?;
        if self.runtime.config.build.distribution_kind == DistributionKind::SourceBuild {
            resolution.required = false;
        }
        Ok(resolution)
    }

    fn prepare_and_launch(
        &self,
        operation_id: &str,
        version: &str,
        artifact: &UpdateArtifact,
    ) -> Result<(), UpdateError> {
        let download_dir = self
            .runtime
            .config
            .state_dir
            .join("downloads")
            .join(version);
        fs::create_dir_all(&download_dir)?;
        validate_artifact_file_name(&artifact.file_name)?;
        let package_path = download_dir.join(&artifact.file_name);
        self.download_with_fallback(version, artifact, &package_path)?;
        self.start_stage(
            operation_id,
            UpdateOperationKind::UpdateInstall,
            UpdateOperationPhase::Install,
        )?;
        self.mutate_state(|state| state.phase = UpdatePhase::ReadyToInstall)?;
        let request = InstallRequest {
            operation_id: operation_id.to_string(),
            product: self.runtime.config.build.product,
            version: version.to_string(),
            distribution_kind: self.runtime.config.build.distribution_kind,
            target_os: artifact.target_os.clone(),
            target_arch: artifact.target_arch.clone(),
            package_format: artifact.package_format.clone(),
            package_path,
            destination_path: installer::installation_destination(
                self.runtime.config.build.distribution_kind,
                &self.runtime.config.installer_executable,
            )
            .map_err(|error| UpdateError::Installer(ErrorCause::source(error)))?,
            install_root: self.runtime.config.install_root.clone(),
            sha256: artifact.sha256.clone(),
            size_bytes: artifact.size_bytes,
            signature_b64: artifact.signature_b64.clone(),
            current_pid: std::process::id(),
            ready_path: self
                .runtime
                .config
                .state_dir
                .join("readiness")
                .join(format!("{operation_id}.ready")),
            handoff_path: self
                .runtime
                .config
                .state_dir
                .join(format!("install-{operation_id}.handoff")),
            started_at: unix_millis(),
            graceful_exit: EXIT_HANDLER.get().is_some(),
        };
        let request_path = self
            .runtime
            .config
            .state_dir
            .join(format!("install-{operation_id}.json"));
        atomic_write_json(&request_path, &request)?;
        if self.is_shutting_down() {
            return Err(UpdateError::Busy(ErrorCause::message({
                let detail: String = "the Client is shutting down".into();
                detail
            })));
        }
        #[cfg(windows)]
        let mut child = installer::launch_windows_helper(&request_path)
            .map_err(|error| UpdateError::Installer(ErrorCause::typed(error)))?;
        #[cfg(not(windows))]
        let mut child = {
            let mut command = Command::new(&self.runtime.config.installer_executable);
            command
                .arg("--internal-update")
                .arg("apply")
                .arg(&request_path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            configure_background_process(&mut command);
            command
                .spawn()
                .map_err(|error| UpdateError::Installer(ErrorCause::source(error)))?
        };
        if let Err(error) =
            installer::record_install_process(&request_path, operation_id, child.id())
        {
            installer::stop_child(&mut child)
                .map_err(|error| UpdateError::Installer(ErrorCause::typed(error)))?;
            return Err(UpdateError::Installer(ErrorCause::typed(error)));
        }
        if let Err(error) = self.mutate_state(|state| {
            if state.operation_id.as_deref() == Some(operation_id) {
                state.phase = UpdatePhase::Installing;
            }
        }) {
            installer::stop_child(&mut child)
                .map_err(|cause| UpdateError::Installer(ErrorCause::typed(cause)))?;
            return Err(error);
        }
        thread::spawn(move || {
            let _ = child.wait();
        });
        let exit = EXIT_HANDLER.get().cloned();
        if exit.is_some() || cfg!(windows) {
            let request_path = request_path.clone();
            thread::spawn(move || {
                let deadline = std::time::Instant::now() + Duration::from_secs(120);
                while std::time::Instant::now() < deadline {
                    if fs::read(&request.handoff_path)
                        .is_ok_and(|bytes| bytes == request.operation_id.as_bytes())
                    {
                        // The installer prepared its complete local payload. Allow the
                        // owner HTTP response to flush, then use ordinary shell cleanup.
                        thread::sleep(Duration::from_millis(1500));
                        if let Some(exit) = exit {
                            exit();
                            return;
                        }
                        #[cfg(windows)]
                        std::process::exit(0);
                        #[cfg(not(windows))]
                        return;
                    }
                    if !installer::install_process_active(
                        &request_path,
                        &request.install_root,
                        &request.operation_id,
                    ) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            });
        }
        Ok(())
    }

    fn download_with_fallback(
        &self,
        version: &str,
        artifact: &UpdateArtifact,
        destination: &Path,
    ) -> Result<(), UpdateError> {
        let mut sources = artifact.sources.clone();
        sources.sort_by_key(|value| value.priority);
        let mut failures = Vec::new();
        let mut verification_failed = false;
        for source in sources {
            if self.is_shutting_down() {
                return Err(UpdateError::Busy(ErrorCause::message({
                    let detail: String = "the Client is shutting down".into();
                    detail
                })));
            }
            let operation_id = self.lock_state().operation_id.clone().ok_or_else(|| {
                UpdateError::Protocol(ErrorCause::message(
                    "download operation identity is missing",
                ))
            })?;
            self.start_stage(
                &operation_id,
                UpdateOperationKind::UpdateInstall,
                UpdateOperationPhase::Download,
            )?;
            self.mutate_state(|state| state.active_source = Some(source.name.clone()))?;
            let partial = source_partial_path(destination, &source);
            let attempt = self
                .download_source(&source, artifact.size_bytes, destination, &partial)
                .and_then(|()| {
                    self.start_stage(
                        &operation_id,
                        UpdateOperationKind::UpdateInstall,
                        UpdateOperationPhase::Verify,
                    )?;
                    self.mutate_state(|state| state.phase = UpdatePhase::Verifying)?;
                    verify_artifact(
                        self.runtime.config.build.product,
                        version,
                        artifact,
                        destination,
                        UPDATE_PUBLIC_KEY_B64,
                    )
                });
            match attempt {
                Ok(()) => {
                    self.clear_artifact_rejection()?;
                    self.finish_stage(Outcome::Succeeded, None)?;
                    return Ok(());
                }
                Err(error) => {
                    verification_failed |= matches!(&error, UpdateError::Verification(_));
                    self.finish_stage(Outcome::Failed, Some(error.failure_record()))?;
                    let _ = fs::remove_file(destination);
                    self.mutate_state(|state| {
                        state.phase = UpdatePhase::Downloading;
                        state.downloaded_bytes = 0;
                    })?;
                    failures.push(error);
                }
            }
        }
        if verification_failed {
            self.defer_rejected_artifact(version, artifact)?;
        }
        Err(UpdateError::DownloadSourcesExhausted { attempts: failures })
    }

    fn artifact_rejection(&self) -> Result<Option<RejectedArtifact>, UpdateError> {
        match fs::read(self.runtime.config.state_dir.join("rejected-artifact.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|error| UpdateError::Configuration(ErrorCause::source(error))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn artifact_retry_deferred(
        &self,
        version: &str,
        artifact: &UpdateArtifact,
    ) -> Result<bool, UpdateError> {
        let identity = artifact_retry_identity(version, artifact);
        Ok(self.artifact_rejection()?.is_some_and(|record| {
            record.identity == identity && unix_millis() < record.retry_at_ms
        }))
    }

    fn defer_rejected_artifact(
        &self,
        version: &str,
        artifact: &UpdateArtifact,
    ) -> Result<(), UpdateError> {
        let identity = artifact_retry_identity(version, artifact);
        let attempts = self
            .artifact_rejection()?
            .filter(|record| record.identity == identity)
            .map_or(1, |record| record.attempts.saturating_add(1));
        let hours = (1_u64 << attempts.saturating_sub(1).min(5)).min(24);
        atomic_write_json(
            &self.runtime.config.state_dir.join("rejected-artifact.json"),
            &RejectedArtifact {
                identity,
                attempts,
                retry_at_ms: unix_millis().saturating_add(hours * 3_600_000),
            },
        )
    }

    fn clear_artifact_rejection(&self) -> Result<(), UpdateError> {
        match fs::remove_file(self.runtime.config.state_dir.join("rejected-artifact.json")) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    fn download_source(
        &self,
        source: &DownloadSource,
        expected_size: u64,
        destination: &Path,
        partial: &Path,
    ) -> Result<(), UpdateError> {
        validate_download_url(&source.url)?;
        let existing = fs::metadata(partial).map(|value| value.len()).unwrap_or(0);
        if existing > expected_size {
            fs::remove_file(partial)?;
        }
        let offset = fs::metadata(partial).map(|value| value.len()).unwrap_or(0);
        if offset == expected_size {
            replace_file(partial, destination)?;
            self.mutate_state(|state| state.downloaded_bytes = expected_size)?;
            return Ok(());
        }
        let client = self.download_http_client()?;
        let mut request = client.get(&source.url);
        if offset > 0 {
            request = request.header(RANGE, format!("bytes={offset}-"));
        }
        let response = request.send().map_err(|error| {
            if error.is_timeout() {
                UpdateError::Network(ErrorCause::message({
                    let detail: String = format!(
                        "download source did not respond within {:?}",
                        self.runtime.config.download_idle_timeout
                    );
                    detail
                }))
            } else {
                UpdateError::Network(ErrorCause::source(error.without_url()))
            }
        })?;
        let append = offset > 0 && response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
        validate_download_response(&response, offset, append)?;
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(partial)?;
        let mut reader = response;
        let mut downloaded = if append { offset } else { 0 };
        let mut last_state_flush = Instant::now();
        if downloaded > 0 {
            self.mutate_state(|state| state.downloaded_bytes = downloaded)?;
            last_state_flush = Instant::now();
        }
        let mut buffer = [0_u8; 128 * 1024];
        loop {
            if self.is_shutting_down() {
                return Err(UpdateError::Busy(ErrorCause::message({
                    let detail: String = "the Client is shutting down".into();
                    detail
                })));
            }
            let count = reader.read(&mut buffer).map_err(|error| {
                if error
                    .get_ref()
                    .and_then(|cause| cause.downcast_ref::<reqwest::Error>())
                    .is_some_and(reqwest::Error::is_timeout)
                {
                    UpdateError::Network(ErrorCause::message({
                        let detail: String = format!(
                            "download stalled for {:?}",
                            self.runtime.config.download_idle_timeout
                        );
                        detail
                    }))
                } else {
                    let kind = error.kind();
                    let message = match error.into_inner() {
                        Some(cause) => match cause.downcast::<reqwest::Error>() {
                            Ok(cause) => cause.without_url().to_string(),
                            Err(_) => format!("could not read download body: {kind}"),
                        },
                        None => format!("could not read download body: {kind}"),
                    };
                    UpdateError::Network(ErrorCause::message({
                        let detail: String = message;
                        detail
                    }))
                }
            })?;
            if count == 0 {
                break;
            }
            let next_downloaded = downloaded.checked_add(count as u64).ok_or_else(|| {
                UpdateError::Verification(ErrorCause::message({
                    let detail: String = "download size overflow".to_string();
                    detail
                }))
            })?;
            if next_downloaded > expected_size {
                return Err(UpdateError::Verification(ErrorCause::message({
                    let detail: String =
                        format!("download exceeded the declared size of {expected_size} bytes");
                    detail
                })));
            }
            file.write_all(&buffer[..count])?;
            downloaded = next_downloaded;
            if last_state_flush.elapsed() >= Duration::from_secs(1) {
                self.mutate_state(|state| state.downloaded_bytes = downloaded)?;
                last_state_flush = Instant::now();
            } else {
                self.lock_state().downloaded_bytes = downloaded;
            }
        }
        file.sync_all()?;
        if downloaded != expected_size {
            return Err(UpdateError::Verification(ErrorCause::message({
                let detail: String =
                    format!("downloaded {downloaded} bytes, expected {expected_size}");
                detail
            })));
        }
        replace_file(partial, destination)?;
        self.mutate_state(|state| state.downloaded_bytes = downloaded)?;
        Ok(())
    }

    fn start_stage(
        &self,
        operation_id: &str,
        operation: UpdateOperationKind,
        phase: UpdateOperationPhase,
    ) -> Result<(), UpdateError> {
        self.mutate_state(|state| {
            if let Some(id) = state
                .operation_history
                .active_attempt_id(operation_id)
                .map(str::to_owned)
            {
                state
                    .operation_history
                    .finish(&id, Outcome::Succeeded, None, unix_millis());
            }
            state.operation_history.begin(
                operation_id,
                operation.as_str(),
                phase.as_str(),
                unix_millis(),
            );
        })
    }

    fn finish_stage(
        &self,
        outcome: Outcome,
        failure: Option<FailureRecord>,
    ) -> Result<(), UpdateError> {
        self.mutate_state(|state| {
            if let Some(attempt) = state
                .operation_history
                .attempts
                .last()
                .filter(|value| value.outcome == Outcome::Running)
            {
                let id = attempt.attempt_id.clone();
                state
                    .operation_history
                    .finish(&id, outcome, failure, unix_millis());
            }
        })
    }

    fn fail(&self, error: &UpdateError) {
        let pending = self.lock_state().operation_id.clone();
        let helper_active = pending.as_ref().is_some_and(|id| {
            installer::install_process_active(
                &self
                    .runtime
                    .config
                    .state_dir
                    .join(format!("install-{id}.json")),
                &self.runtime.config.install_root,
                id,
            )
        });
        let _ = self.mutate_state(|state| {
            let now = unix_millis();
            let id = match state.operation_history.attempts.last() {
                Some(attempt) if attempt.outcome == Outcome::Running => attempt.attempt_id.clone(),
                Some(attempt) => {
                    let operation_id = attempt.operation_id.clone();
                    let operation = attempt.operation.clone();
                    state.operation_history.begin(
                        &operation_id,
                        &operation,
                        UpdateOperationPhase::Result.as_str(),
                        now,
                    )
                }
                None => state.operation_history.begin(
                    &uuid::Uuid::now_v7().to_string(),
                    UpdateOperationKind::Update.as_str(),
                    UpdateOperationPhase::Result.as_str(),
                    now,
                ),
            };
            state
                .operation_history
                .finish(&id, Outcome::Failed, Some(error.failure_record()), now);
            state.phase = if helper_active {
                UpdatePhase::Installing
            } else {
                UpdatePhase::Failed
            };
            if !helper_active {
                state.operation_id = None;
            }
        });
    }

    fn mutate_state(&self, mutate: impl FnOnce(&mut UpdateSnapshot)) -> Result<(), UpdateError> {
        let mut state = self.lock_state();
        mutate(&mut state);
        self.runtime.update_required.store(
            state
                .resolution
                .as_ref()
                .is_some_and(|resolution| resolution.required),
            Ordering::Release,
        );
        if let Err(error) =
            atomic_write_json(&self.runtime.config.state_dir.join("state.json"), &*state)
        {
            let now = unix_millis();
            let operation_id = state
                .operation_history
                .attempts
                .last()
                .map(|attempt| attempt.operation_id.clone())
                .unwrap_or_else(|| uuid::Uuid::now_v7().to_string());
            state.operation_history.interrupt_running(
                UpdateError::OperationInterrupted
                    .failure_record()
                    .caused_by(error.failure_record()),
                now,
            );
            let id = state.operation_history.begin(
                &operation_id,
                UpdateOperationKind::Update.as_str(),
                UpdateOperationPhase::Persist.as_str(),
                now,
            );
            state
                .operation_history
                .finish(&id, Outcome::Failed, Some(error.failure_record()), now);
            state.phase = UpdatePhase::Failed;
            return Err(error);
        }
        Ok(())
    }

    fn lock_state(&self) -> MutexGuard<'_, UpdateSnapshot> {
        self.runtime
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn is_shutting_down(&self) -> bool {
        self.runtime.background_stopped.load(Ordering::Acquire)
            || (self.background_worker && Arc::strong_count(&self.runtime) == 1)
    }

    fn ensure_running(&self) -> Result<(), UpdateError> {
        if self.is_shutting_down() {
            return Err(UpdateError::Busy(ErrorCause::message({
                let detail: String = "the Client is shutting down".into();
                detail
            })));
        }
        Ok(())
    }

    fn begin_operation(&self) -> Result<MutexGuard<'_, ()>, UpdateError> {
        self.ensure_running()?;
        self.runtime.operation.try_lock().map_err(|_| {
            UpdateError::Busy(ErrorCause::message({
                let detail: String = "another update operation is in progress".to_string();
                detail
            }))
        })
    }

    fn ensure_install_not_active(&self) -> Result<(), UpdateError> {
        let phase = self.snapshot().phase;
        if matches!(
            phase,
            UpdatePhase::Downloading
                | UpdatePhase::Verifying
                | UpdatePhase::ReadyToInstall
                | UpdatePhase::Installing
                | UpdatePhase::PendingConfirmation
        ) {
            return Err(UpdateError::Busy(ErrorCause::message({
                let detail: String = "an update installation is already in progress".to_string();
                detail
            })));
        }
        Ok(())
    }

    fn http_client(&self) -> Result<Client, UpdateError> {
        Client::builder()
            .dns_resolver(primerouter_transport::dns::client_resolver())
            .redirect(reqwest::redirect::Policy::none())
            .timeout(self.runtime.config.request_timeout)
            .user_agent(format!(
                "PrimeRouter/{}/{} ({}/{})",
                self.runtime.config.build.product.directory_name(),
                self.runtime.config.build.version,
                self.runtime.config.build.target_os,
                self.runtime.config.build.target_arch
            ))
            .build()
            .map_err(|error| UpdateError::Configuration(ErrorCause::source(error)))
    }

    fn download_http_client(&self) -> Result<Client, UpdateError> {
        // In reqwest 0.12's blocking client, `ClientBuilder::timeout` applies per
        // blocking operation (`send()` and each `Response::read()` call), not as a
        // total transfer deadline. (`blocking::ClientBuilder` has no `read_timeout`.)
        Client::builder()
            .dns_resolver(primerouter_transport::dns::client_resolver())
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 5 {
                    return attempt.error("too many download redirects");
                }
                let next = attempt.url();
                if !next.username().is_empty() || next.password().is_some() {
                    return attempt.error("download redirect must not contain credentials");
                }
                let previous_was_https = attempt
                    .previous()
                    .iter()
                    .any(|url| url.scheme() == "https");
                let allow_debug_local = !previous_was_https && is_allowed_debug_local_http(next);
                if next.scheme() != "https" && !allow_debug_local {
                    return attempt.error("download redirect must use HTTPS");
                }
                attempt.follow()
            }))
            .connect_timeout(self.runtime.config.request_timeout)
            .timeout(self.runtime.config.download_idle_timeout)
            .user_agent(format!(
                "PrimeRouter/{}/{} ({}/{})",
                self.runtime.config.build.product.directory_name(),
                self.runtime.config.build.version,
                self.runtime.config.build.target_os,
                self.runtime.config.build.target_arch
            ))
            .build()
            .map_err(|error| UpdateError::Configuration(ErrorCause::source(error)))
    }
}

pub fn load_or_create_instance_id(state_dir: &Path) -> Result<String, UpdateError> {
    fs::create_dir_all(state_dir)?;
    let path = state_dir.join("instance-id");
    if let Ok(value) = fs::read_to_string(&path) {
        let value = value.trim();
        if uuid::Uuid::parse_str(value).is_ok() {
            return Ok(value.to_string());
        }
    }
    let value = uuid::Uuid::now_v7().to_string();
    fs::write(path, format!("{value}\n"))?;
    Ok(value)
}

pub fn mark_update_ready() -> Result<(), UpdateError> {
    // Embedded server readiness alone does not prove the native desktop completed
    // its setup. Desktop bootstrap acknowledges only after its usable UI is shown.
    if DistributionKind::from_build_stamp() == DistributionKind::Desktop {
        return Ok(());
    }
    write_ready_acknowledgement()
}

pub fn mark_desktop_update_ready() -> Result<(), UpdateError> {
    write_ready_acknowledgement()
}

fn write_ready_acknowledgement() -> Result<(), UpdateError> {
    let Some(context) = READY_CONTEXT.get() else {
        return Ok(());
    };
    let inherited = std::env::var_os(UPDATE_READY_FILE_ENV).map(PathBuf::from);
    let (path, operation_id) = if let Some(path) = inherited {
        let operation_id = std::env::var(UPDATE_OPERATION_ID_ENV)
            .map_err(|error| UpdateError::Configuration(ErrorCause::source(error)))?;
        (path, operation_id)
    } else {
        // Manual launch after an installer-requested reboot is still a real
        // startup acknowledgement, not inference from a version appearing.
        let Some(state) = load_json::<UpdateSnapshot>(&context.state_dir.join("state.json")) else {
            return Ok(());
        };
        let Some(id) = state.operation_id else {
            return Ok(());
        };
        let request_path = context.state_dir.join(format!("install-{id}.json"));
        let Some(request) = load_json::<InstallRequest>(&request_path) else {
            return Ok(());
        };
        let Some(result) = load_json::<InstallResult>(&install_result_path(&request_path)) else {
            return Ok(());
        };
        if result.outcome != InstallOutcome::PendingConfirmation || !result.mutation_started {
            return Ok(());
        }
        (request.ready_path, id)
    };
    if !path.is_absolute() {
        return Err(UpdateError::Configuration(ErrorCause::message(
            "update readiness path must be absolute",
        )));
    }
    uuid::Uuid::parse_str(&operation_id)
        .map_err(|error| UpdateError::Configuration(ErrorCause::source(error)))?;
    let Some(request) = load_json::<InstallRequest>(
        &context
            .state_dir
            .join(format!("install-{operation_id}.json")),
    ) else {
        return Ok(());
    };
    let destination =
        installer::installation_destination(context.build.distribution_kind, &context.executable)?;
    if request.operation_id != operation_id
        || request.product != context.build.product
        || request.distribution_kind != context.build.distribution_kind
        || request.version != context.build.version
        || request.destination_path.canonicalize()? != destination.canonicalize()?
        || request.ready_path != path
    {
        return Ok(());
    }
    // The original signed package identity remains independently verifiable even
    // when an OS installer consumed/removed its local package after reboot.
    verify_artifact_identity(
        request.product,
        &request.version,
        &install_request_artifact(&request),
        &request.sha256,
        UPDATE_PUBLIC_KEY_B64,
    )?;
    atomic_write_json(
        &path,
        &UpdateReady {
            operation_id,
            version: context.build.version.clone(),
            pid: std::process::id(),
            ready_at: unix_millis(),
            destination_path: destination,
        },
    )
}

pub fn install_result_path(request_path: &Path) -> PathBuf {
    request_path.with_extension("result.json")
}

/// Verify and return the exact immutable bytes the installer will consume.
/// The installer does not reopen a mutable pathname after this check.
pub fn verify_install_request(request: &InstallRequest) -> Result<Vec<u8>, UpdateError> {
    let mut file = File::open(&request.package_path)?;
    if file.metadata()?.len() != request.size_bytes {
        return Err(UpdateError::Verification(ErrorCause::message(
            "artifact size mismatch",
        )));
    }
    let limit = request
        .size_bytes
        .checked_add(1)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| {
            UpdateError::Verification(ErrorCause::message(
                "artifact does not fit the installation address space",
            ))
        })?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(limit)
        .map_err(|error| UpdateError::Verification(ErrorCause::source(error)))?;
    std::io::Read::by_ref(&mut file)
        .take(limit as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != request.size_bytes {
        return Err(UpdateError::Verification(ErrorCause::message(
            "artifact size changed during installation handoff",
        )));
    }
    let actual = format!("{:x}", Sha256::digest(&bytes));
    verify_artifact_identity(
        request.product,
        &request.version,
        &install_request_artifact(request),
        &actual,
        UPDATE_PUBLIC_KEY_B64,
    )?;
    Ok(bytes)
}

fn install_request_artifact(request: &InstallRequest) -> UpdateArtifact {
    UpdateArtifact {
        distribution_kind: request.distribution_kind,
        target_os: request.target_os.clone(),
        target_arch: request.target_arch.clone(),
        package_format: request.package_format.clone(),
        file_name: request
            .package_path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_string(),
        content_type: "application/octet-stream".to_string(),
        size_bytes: request.size_bytes,
        sha256: request.sha256.clone(),
        signature_b64: request.signature_b64.clone(),
        sources: Vec::new(),
    }
}

pub fn verify_artifact(
    product: Product,
    version: &str,
    artifact: &UpdateArtifact,
    path: &Path,
    public_key_b64: &str,
) -> Result<(), UpdateError> {
    if fs::metadata(path)?.len() != artifact.size_bytes {
        return Err(UpdateError::Verification(ErrorCause::message({
            let detail: String = "artifact size mismatch".to_string();
            detail
        })));
    }
    let actual_sha = sha256_file(path)?;
    verify_artifact_identity(product, version, artifact, &actual_sha, public_key_b64)
}

fn verify_artifact_identity(
    product: Product,
    version: &str,
    artifact: &UpdateArtifact,
    actual_sha: &str,
    public_key_b64: &str,
) -> Result<(), UpdateError> {
    if !actual_sha.eq_ignore_ascii_case(&artifact.sha256) {
        return Err(UpdateError::Verification(ErrorCause::message({
            let detail: String = "artifact SHA-256 mismatch".to_string();
            detail
        })));
    }
    let key_bytes = base64::engine::general_purpose::STANDARD
        .decode(public_key_b64.trim())
        .map_err(|error| {
            UpdateError::Verification(ErrorCause::with_detail(
                format!("invalid public key: {error}"),
                error,
            ))
        })?;
    let key_bytes: [u8; 32] = key_bytes.try_into().map_err(|_| {
        UpdateError::Verification(ErrorCause::message({
            let detail: String = "public key must contain 32 bytes".to_string();
            detail
        }))
    })?;
    let signature_bytes = base64::engine::general_purpose::STANDARD
        .decode(artifact.signature_b64.trim())
        .map_err(|error| {
            UpdateError::Verification(ErrorCause::with_detail(
                format!("invalid signature: {error}"),
                error,
            ))
        })?;
    let signature = Signature::from_slice(&signature_bytes)
        .map_err(|error| UpdateError::Verification(ErrorCause::source(error)))?;
    let key = VerifyingKey::from_bytes(&key_bytes)
        .map_err(|error| UpdateError::Verification(ErrorCause::source(error)))?;
    key.verify_strict(
        signature_payload(product, version, artifact).as_bytes(),
        &signature,
    )
    .map_err(|_| {
        UpdateError::Verification(ErrorCause::message({
            let detail: String = "artifact signature mismatch".to_string();
            detail
        }))
    })
}

pub fn signature_payload(product: Product, version: &str, artifact: &UpdateArtifact) -> String {
    [
        SIGNATURE_DOMAIN,
        product.wire_name(),
        version,
        artifact.distribution_kind.wire_name(),
        &artifact.target_os,
        &artifact.target_arch,
        &artifact.sha256,
        &artifact.size_bytes.to_string(),
        "",
    ]
    .join("\n")
}

fn validate_resolution(
    build: &BuildInfo,
    resolution: &UpdateResolution,
) -> Result<(), UpdateError> {
    if resolution.product != build.product {
        return Err(UpdateError::Protocol(ErrorCause::message({
            let detail: String = "release identity does not match this client".to_string();
            detail
        })));
    }
    if resolution.current_version != build.version {
        return Err(UpdateError::Protocol(ErrorCause::message({
            let detail: String = "Relay echoed a different current version".to_string();
            detail
        })));
    }
    let current = Version::parse(&build.version).map_err(|error| {
        UpdateError::Protocol(ErrorCause::with_detail(
            format!("invalid current version: {error}"),
            error,
        ))
    })?;
    let latest = resolution
        .latest_version
        .as_deref()
        .map(Version::parse)
        .transpose()
        .map_err(|error| {
            UpdateError::Protocol(ErrorCause::with_detail(
                format!("invalid release version: {error}"),
                error,
            ))
        })?;
    if resolution.update_available && latest.as_ref().is_none_or(|latest| latest <= &current) {
        return Err(UpdateError::Protocol(ErrorCause::message({
            let detail: String =
                "available update does not advance the current version".to_string();
            detail
        })));
    }
    if resolution.update_available != resolution.artifact.is_some() {
        return Err(UpdateError::Protocol(ErrorCause::message({
            let detail: String = "release availability and artifact do not match".to_string();
            detail
        })));
    }
    if let Some(minimum) = &resolution.minimum_version {
        Version::parse(minimum).map_err(|error| {
            UpdateError::Protocol(ErrorCause::with_detail(
                format!("invalid minimum version: {error}"),
                error,
            ))
        })?;
    }
    if let Some(artifact) = &resolution.artifact {
        validate_artifact_file_name(&artifact.file_name)?;
        let expected_distribution = match build.distribution_kind {
            DistributionKind::SourceBuild => DistributionKind::Standalone,
            value => value,
        };
        if artifact.distribution_kind != expected_distribution
            || !target_os_compatible(&artifact.target_os, &build.target_os)
            || !target_arch_compatible(&artifact.target_arch, &build.target_arch)
        {
            return Err(UpdateError::Protocol(ErrorCause::message({
                let detail: String = "artifact target does not match this client".to_string();
                detail
            })));
        }
        if artifact.sources.is_empty() && build.product != Product::PartnerClient {
            return Err(UpdateError::Protocol(ErrorCause::message({
                let detail: String = "artifact has no download sources".to_string();
                detail
            })));
        }
    }
    Ok(())
}

fn validate_artifact_file_name(value: &str) -> Result<(), UpdateError> {
    let path = Path::new(value);
    if value.is_empty()
        || value.len() > 255
        || value.chars().any(char::is_control)
        || path.file_name().and_then(|name| name.to_str()) != Some(value)
        || path.components().count() != 1
    {
        return Err(UpdateError::Protocol(ErrorCause::message({
            let detail: String =
                "artifact file name must be a single safe path component".to_string();
            detail
        })));
    }
    Ok(())
}

pub fn target_os_compatible(artifact: &str, host: &str) -> bool {
    artifact == host || artifact == TARGET_WILDCARD
}

pub fn target_arch_compatible(artifact: &str, host: &str) -> bool {
    artifact == host || matches!(artifact, TARGET_WILDCARD | TARGET_ARCH_UNIVERSAL)
}

fn default_auto_update_enabled() -> bool {
    true
}

fn normalize_persisted_state(state: &mut UpdateSnapshot, build: &BuildInfo) {
    let same_install_identity = state.build.product == build.product
        && state.build.distribution_kind == build.distribution_kind
        && state.build.target_os == build.target_os
        && state.build.target_arch == build.target_arch;
    let same_build = state.build.product == build.product
        && state.build.distribution_kind == build.distribution_kind
        && state.build.version == build.version
        && state.build.target_os == build.target_os
        && state.build.target_arch == build.target_arch;
    let pending_install = build.install_supported
        && same_install_identity
        && state.operation_id.is_some()
        && matches!(
            state.phase,
            UpdatePhase::Installing | UpdatePhase::PendingConfirmation
        );
    let pending_result_operation = state.operation_id.clone().filter(|_| pending_install);
    if !pending_install {
        state.operation_history.interrupt_running(
            UpdateError::OperationInterrupted.failure_record(),
            unix_millis(),
        );
    }
    state.build = build.clone();
    if !build.install_supported {
        state.auto_update_enabled = false;
    }
    if build.distribution_kind == DistributionKind::SourceBuild
        && let Some(resolution) = state.resolution.as_mut()
    {
        resolution.required = false;
    }
    if pending_install {
        if !same_build {
            state.resolution = None;
            state.checked_at = None;
        }
        return;
    }
    if !same_build {
        state.resolution = None;
        state.checked_at = None;
    }
    if !same_build
        || matches!(
            state.phase,
            UpdatePhase::Checking
                | UpdatePhase::Downloading
                | UpdatePhase::Verifying
                | UpdatePhase::ReadyToInstall
                | UpdatePhase::Installing
                | UpdatePhase::Completed
        )
    {
        state.phase = if state
            .resolution
            .as_ref()
            .is_some_and(|resolution| resolution.update_available)
        {
            UpdatePhase::Available
        } else {
            UpdatePhase::Idle
        };
        state.downloaded_bytes = 0;
        state.total_bytes = state
            .resolution
            .as_ref()
            .and_then(|resolution| resolution.artifact.as_ref())
            .map(|artifact| artifact.size_bytes);
        state.active_source = None;
        // The replacement process must check policy while the helper awaits readiness.
        state.operation_id = pending_result_operation;
    }
}

fn apply_install_result(state: &mut UpdateSnapshot, state_dir: &Path) -> Option<PathBuf> {
    let operation_id = state.operation_id.clone()?;
    let request_path = state_dir.join(format!("install-{operation_id}.json"));
    let result_path = install_result_path(&request_path);
    let mut result = load_json::<InstallResult>(&result_path)?;
    if result.operation_id != operation_id {
        return None;
    }
    if result.outcome == InstallOutcome::PendingConfirmation {
        if result.launched_pid.is_none()
            && !matches!(result.installer_exit_code, Some(0 | 1641 | 3010))
        {
            state.phase = UpdatePhase::PendingConfirmation;
            return None;
        }
        let confirmed = load_json::<InstallRequest>(&request_path)
            .is_some_and(|request| installer::confirmed_startup(&request, result.launched_pid));
        if confirmed {
            result.outcome = InstallOutcome::Completed;
        } else {
            state.phase = UpdatePhase::PendingConfirmation;
            return None;
        }
    }
    if result.outcome == InstallOutcome::Failed
        && result.installer_exit_code == Some(0)
        && load_json::<InstallRequest>(&request_path)
            .is_some_and(|request| installer::confirmed_startup(&request, None))
    {
        // A manually opened ready Client may already own the single-instance
        // window when NSIS finishes. Its genuine ack is stronger evidence than
        // the redundant launcher's successful early exit.
        result.outcome = InstallOutcome::Completed;
    }
    if result.outcome == InstallOutcome::Failed && result.mutation_started {
        if let Some(request) = load_json::<InstallRequest>(&request_path) {
            if installer::install_process_active(
                &request_path,
                &request.install_root,
                &operation_id,
            ) {
                state.phase = UpdatePhase::PendingConfirmation;
                return None;
            }
            // An owner may explicitly retry a proven finished failure, but an
            // automatic check must not replay a possibly partial installation.
            state.automatic_install_blocked = Some(signature_payload(
                request.product,
                &request.version,
                &install_request_artifact(&request),
            ));
        }
    }
    let succeeded = result.outcome == InstallOutcome::Completed;
    state.phase = if succeeded {
        UpdatePhase::Completed
    } else {
        UpdatePhase::Failed
    };
    if succeeded {
        state.automatic_install_blocked = None;
    }
    let attempt_id = state
        .operation_history
        .active_attempt_id(&operation_id)
        .map(str::to_owned)
        .unwrap_or_else(|| {
            state.operation_history.begin(
                &operation_id,
                UpdateOperationKind::UpdateInstall.as_str(),
                UpdateOperationPhase::Install.as_str(),
                result.completed_at,
            )
        });
    let failure = if succeeded {
        None
    } else {
        Some(result.failure.unwrap_or_else(|| {
            UpdateError::Installer(ErrorCause::message(
                result
                    .detail
                    .unwrap_or_else(|| "platform installation failed".into()),
            ))
            .failure_record()
        }))
    };
    state.operation_history.finish(
        &attempt_id,
        if succeeded {
            Outcome::Succeeded
        } else {
            Outcome::Failed
        },
        failure,
        result.completed_at,
    );
    state.operation_id = None;
    let _ = fs::remove_file(request_path.with_extension("process.json"));
    Some(result_path)
}

fn recover_interrupted_install(
    state: &mut UpdateSnapshot,
    state_dir: &Path,
    install_root: &Path,
) -> (bool, Option<PathBuf>) {
    let Some(operation_id) = state.operation_id.clone() else {
        return (false, None);
    };
    let request_path = state_dir.join(format!("install-{operation_id}.json"));
    if !matches!(
        state.phase,
        UpdatePhase::Installing | UpdatePhase::PendingConfirmation
    ) && !request_path.with_extension("process.json").is_file()
    {
        return (false, None);
    }
    if let Some(result_path) = apply_install_result(state, state_dir) {
        return (true, Some(result_path));
    }
    if state.phase == UpdatePhase::PendingConfirmation {
        return (false, None);
    }
    if installer::install_process_active(&request_path, install_root, &operation_id) {
        let changed = state.phase != UpdatePhase::Installing;
        state.phase = UpdatePhase::Installing;
        return (changed, None);
    }
    // A vanished helper without a result does not prove that an OS installation
    // failed, completed or is safe to replay. Keep its real uncertainty visible.
    let changed = state.phase != UpdatePhase::PendingConfirmation;
    state.phase = UpdatePhase::PendingConfirmation;
    (changed, None)
}

fn source_partial_path(destination: &Path, source: &DownloadSource) -> PathBuf {
    let digest = Sha256::digest(format!("{}\n{}", source.name, source.priority).as_bytes());
    let suffix = digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let file_name = destination
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("artifact");
    destination.with_file_name(format!("{file_name}.{suffix}.part"))
}

fn artifact_retry_identity(version: &str, artifact: &UpdateArtifact) -> String {
    let mut digest = Sha256::new();
    // Signed identity changes resume automatic installation. Expiring URL query
    // parameters must not defeat the rejection cooldown on every policy lookup.
    for value in [
        version,
        &artifact.file_name,
        &artifact.target_os,
        &artifact.target_arch,
        &artifact.package_format,
        &artifact.sha256,
        &artifact.signature_b64,
    ] {
        digest.update((value.len() as u64).to_le_bytes());
        digest.update(value.as_bytes());
    }
    digest.update(artifact.size_bytes.to_le_bytes());
    for source in &artifact.sources {
        let mut url = source.url.clone();
        if let Ok(mut parsed) = Url::parse(&url) {
            parsed.set_query(None);
            parsed.set_fragment(None);
            url = parsed.to_string();
        }
        for value in [&source.name, &url] {
            digest.update((value.len() as u64).to_le_bytes());
            digest.update(value.as_bytes());
        }
        digest.update(source.priority.to_le_bytes());
    }
    format!("{:x}", digest.finalize())
}

#[cfg(unix)]
fn configure_background_process(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

#[cfg(not(any(unix, windows)))]
fn configure_background_process(_command: &mut Command) {}

fn jittered_delay(instance_id: &str, base: Duration, window: Duration) -> Duration {
    let mut digest = Sha256::new();
    digest.update(instance_id.as_bytes());
    digest.update(unix_millis().to_le_bytes());
    let bytes = digest.finalize();
    let bucket = u64::from_le_bytes(bytes[..8].try_into().unwrap_or([0; 8]));
    let window_millis = window.as_millis() as u64;
    base + Duration::from_millis(if window_millis == 0 {
        0
    } else {
        bucket % window_millis
    })
}

fn is_allowed_debug_local_http(url: &Url) -> bool {
    cfg!(debug_assertions)
        && url.scheme() == "http"
        && match url.host() {
            Some(url::Host::Domain(domain)) => domain
                .trim_end_matches('.')
                .eq_ignore_ascii_case("localhost"),
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        }
}

fn validate_download_url(value: &str) -> Result<(), UpdateError> {
    let url =
        Url::parse(value).map_err(|error| UpdateError::Protocol(ErrorCause::source(error)))?;
    let allow_debug_local = is_allowed_debug_local_http(&url);
    if url.scheme() != "https" && !allow_debug_local {
        return Err(UpdateError::Protocol(ErrorCause::message({
            let detail: String = "download source must use HTTPS".to_string();
            detail
        })));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(UpdateError::Protocol(ErrorCause::message({
            let detail: String = "download source must not contain credentials".to_string();
            detail
        })));
    }
    Ok(())
}

fn validate_download_response(
    response: &Response,
    offset: u64,
    append: bool,
) -> Result<(), UpdateError> {
    if !response.status().is_success() {
        return Err(UpdateError::Network(ErrorCause::message({
            let detail: String = format!("HTTP {}", response.status());
            detail
        })));
    }
    if append {
        let expected = format!("bytes {offset}-");
        let range = response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !range.starts_with(&expected) {
            return Err(UpdateError::Protocol(ErrorCause::message({
                let detail: String = "invalid resumed download range".to_string();
                detail
            })));
        }
    }
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String, UpdateError> {
    let mut file = File::open(path)?;
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 128 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn atomic_write_json(path: &Path, value: &impl Serialize) -> Result<(), UpdateError> {
    let parent = path.parent().ok_or_else(|| {
        UpdateError::Io(ErrorCause::message("output path has no parent directory"))
    })?;
    fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("state");
    let temporary = parent.join(format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::now_v7()
    ));
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|error| UpdateError::Io(ErrorCause::source(error)))?;
    let result = (|| -> Result<(), UpdateError> {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        replace_file(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(not(windows))]
fn replace_file(source: &Path, destination: &Path) -> Result<(), UpdateError> {
    fs::rename(source, destination)?;
    Ok(())
}

#[cfg(windows)]
fn replace_file(source: &Path, destination: &Path) -> Result<(), UpdateError> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };

    let source = source
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let destination = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let moved = unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved == 0 {
        return Err(UpdateError::Io(ErrorCause::message({
            let detail: String = std::io::Error::last_os_error().to_string();
            detail
        })));
    }
    Ok(())
}

fn load_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0)
}

pub fn target_os() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        _ => "linux",
    }
}

pub fn target_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        value => value,
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|value| !value.as_os_str().is_empty())
}

fn require_absolute_path(name: &str, path: PathBuf) -> Result<PathBuf, UpdateError> {
    if !path.is_absolute() {
        return Err(UpdateError::Configuration(ErrorCause::message({
            let detail: String = format!("{name} must be an absolute path");
            detail
        })));
    }
    Ok(path)
}
