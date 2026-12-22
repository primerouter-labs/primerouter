use crate::{
    DistributionKind, InstallRequest, Product, UpdateReady, target_arch_compatible,
    target_os_compatible, verify_install_request,
};
#[cfg(not(windows))]
use crate::{
    InstallOutcome, InstallResult, UPDATE_OPERATION_ID_ENV, UPDATE_READY_FILE_ENV,
    install_result_path,
};
#[cfg(not(windows))]
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs::{self, OpenOptions};
#[cfg(not(windows))]
use std::io::Read;
use std::io::{self, Write};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(not(windows))]
use std::path::Component;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::launch as launch_windows_helper;

use primerouter_error_contract::{
    ApiStatus, ErrorCause, ErrorContract, FailureRecord, OperationContext,
};

#[derive(Debug, Clone, Copy, ApiStatus)]
pub enum InstallerStatus {
    #[api_status(
        http = 500,
        biz = 360101,
        code = "INSTALLER_REQUEST_INVALID",
        message = "Install request is invalid"
    )]
    Request,
    #[api_status(
        http = 500,
        biz = 360102,
        code = "INSTALLER_EXTRACTION_FAILED",
        message = "Update package could not be extracted"
    )]
    Extraction,
    #[api_status(
        http = 500,
        biz = 360103,
        code = "INSTALLER_MANIFEST_INVALID",
        message = "Package manifest is invalid"
    )]
    Manifest,
    #[api_status(
        http = 500,
        biz = 360104,
        code = "INSTALLER_LAUNCH_FAILED",
        message = "Installed client could not be started"
    )]
    Launch,
    #[api_status(
        http = 500,
        biz = 360105,
        code = "INSTALLER_READINESS_FAILED",
        message = "Installed client did not become ready"
    )]
    Readiness,
    #[api_status(
        http = 500,
        biz = 360106,
        code = "INSTALLER_PROCESS_STOP_FAILED",
        message = "Client process could not be stopped"
    )]
    ProcessStop,
    #[api_status(
        http = 500,
        biz = 360107,
        code = "INSTALLER_STATE_WRITE_FAILED",
        message = "Installer state could not be saved"
    )]
    StateWrite,
    #[api_status(
        http = 500,
        biz = 360108,
        code = "INSTALLER_ACTIVATION_FAILED",
        message = "Update activation failed"
    )]
    Activation,
    #[api_status(
        http = 500,
        biz = 360109,
        code = "INSTALLER_LOCK_UNAVAILABLE",
        message = "Another installer is active"
    )]
    Lock,
}

#[derive(Debug)]
pub struct InstallerError {
    status: InstallerStatus,
    cause: ErrorCause,
    context: OperationContext,
    related: Vec<FailureRecord>,
}
impl InstallerError {
    fn message(
        status: InstallerStatus,
        operation: &'static str,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            status,
            cause: ErrorCause::message(detail),
            context: OperationContext::new(operation),
            related: Vec::new(),
        }
    }
    fn source(
        status: InstallerStatus,
        operation: &'static str,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        let known = &source as &(dyn std::error::Error + 'static);
        let record = known
            .downcast_ref::<InstallerError>()
            .map(ErrorContract::failure_record)
            .or_else(|| {
                known
                    .downcast_ref::<crate::UpdateError>()
                    .map(ErrorContract::failure_record)
            });
        Self {
            status,
            cause: ErrorCause::source(source),
            context: OperationContext::new(operation),
            related: record.into_iter().collect(),
        }
    }
    fn with_detail(
        status: InstallerStatus,
        operation: &'static str,
        detail: impl Into<String>,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        let mut result = Self::source(status, operation, source);
        // detail remains local diagnostic context, never a public parameter.
        result.cause = ErrorCause::with_detail(detail, result.cause);
        result
    }
}
impl ErrorContract for InstallerError {
    fn identity(&self) -> primerouter_error_contract::RemoteErrorIdentity {
        self.status.descriptor_value().identity()
    }
    fn failure_record(&self) -> FailureRecord {
        let mut result = FailureRecord::new(self.identity()).context(self.context.clone());
        result.causes = self.related.clone();
        result
    }
}
impl std::fmt::Display for InstallerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}: {}: {}",
            self.status.error_code(),
            self.context.operation,
            self.cause
        )
    }
}
impl std::error::Error for InstallerError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.cause)
    }
}

pub fn run_internal_update_mode(product: Product) -> bool {
    if env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new("--internal-update")) {
        return false;
    }
    if let Err(error) = run_command(product) {
        eprintln!("PrimeRouter installer: {error}");
        std::process::exit(1);
    }
    true
}

fn run_command(product: Product) -> Result<(), InstallerError> {
    let mut args = env::args_os().skip(2);
    match args
        .next()
        .and_then(|value| value.into_string().ok())
        .as_deref()
    {
        Some("apply") => {
            let request = required_path(args.next(), "install request")?;
            if args.next().is_some() {
                return Err(InstallerError::message(
                    InstallerStatus::Request,
                    "run_command",
                    "unexpected installer arguments".to_string(),
                ));
            }
            apply_request_path(&request, product)
        }
        _ => Err(InstallerError::message(
            InstallerStatus::Request,
            "run_command",
            "usage: CLIENT --internal-update apply <request.json>".to_string(),
        )),
    }
}

fn required_path(value: Option<std::ffi::OsString>, name: &str) -> Result<PathBuf, InstallerError> {
    value.map(PathBuf::from).ok_or_else(|| {
        InstallerError::message(
            InstallerStatus::Request,
            "required_path",
            format!("{name} is required"),
        )
    })
}

fn apply_request_path(path: &Path, product: Product) -> Result<(), InstallerError> {
    if !path.is_absolute() {
        return Err(InstallerError::message(
            InstallerStatus::Request,
            "apply_request_path",
            "install request path must be absolute".to_string(),
        ));
    }
    let request = load_install_request(path)?;
    if request.product != product {
        return Err(InstallerError::message(
            InstallerStatus::Request,
            "apply_request_path",
            "install request product does not match this Client".to_string(),
        ));
    }
    #[cfg(windows)]
    {
        windows::launch(path)?;
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        let result = apply_request(&request);
        write_install_result(path, &request, &result)?;
        result.map(|_| ())
    }
}

fn load_install_request(path: &Path) -> Result<InstallRequest, InstallerError> {
    let bytes = fs::read(path).map_err(|error| {
        InstallerError::with_detail(
            InstallerStatus::Request,
            "load_install_request",
            format!("read {}: {error}", path.display()),
            error,
        )
    })?;
    serde_json::from_slice(&bytes).map_err(|error| {
        InstallerError::with_detail(
            InstallerStatus::Request,
            "load_install_request",
            format!("invalid install request: {error}"),
            error,
        )
    })
}

#[cfg(not(windows))]
struct Activation {
    outcome: InstallOutcome,
    launched_pid: u32,
}

#[cfg(not(windows))]
fn write_install_result(
    request_path: &Path,
    request: &InstallRequest,
    result: &Result<Activation, InstallerError>,
) -> Result<(), InstallerError> {
    let output = InstallResult {
        operation_id: request.operation_id.clone(),
        outcome: result
            .as_ref()
            .map_or(InstallOutcome::Failed, |value| value.outcome),
        failure: result.as_ref().err().map(ErrorContract::failure_record),
        detail: result.as_ref().err().map(ToString::to_string),
        launched_pid: result.as_ref().ok().map(|value| value.launched_pid),
        completed_at: unix_millis(),
        mutation_started: fs::read(request.handoff_path.with_extension("activation"))
            .is_ok_and(|value| value == request.operation_id.as_bytes()),
        installer_exit_code: None,
    };
    let bytes = serde_json::to_vec_pretty(&output).map_err(|error| {
        InstallerError::source(InstallerStatus::StateWrite, "write_install_result", error)
    })?;
    atomic_write_file(&install_result_path(request_path), &bytes)
}

#[cfg(not(windows))]
fn apply_request(request: &InstallRequest) -> Result<Activation, InstallerError> {
    validate_request_paths(request)?;
    // Recheck at the local process boundary and consume these same verified bytes.
    // This never downloads or returns to source selection after an install failure.
    let package = verify_install_request(request).map_err(|error| {
        InstallerError::source(InstallerStatus::Request, "apply_request", error)
    })?;
    match request.distribution_kind {
        DistributionKind::Standalone => apply_file_package(request, &package),
        #[cfg(target_os = "macos")]
        DistributionKind::Desktop => macos::install_bundle(request, &package),
        _ => Err(InstallerError::message(
            InstallerStatus::Request,
            "apply_request",
            "this distribution must be updated with its package manager",
        )),
    }
}

pub(crate) fn installation_destination(
    kind: DistributionKind,
    executable: &Path,
) -> io::Result<PathBuf> {
    if kind == DistributionKind::Desktop {
        #[cfg(target_os = "macos")]
        return executable
            .ancestors()
            .find(|path| path.extension().is_some_and(|value| value == "app"))
            .ok_or_else(|| io::Error::other("desktop executable is not inside an installed .app"))?
            .canonicalize();
        #[cfg(target_os = "linux")]
        return Err(io::Error::other(
            "Linux desktop installations use the system package manager",
        ));
    }
    // NSIS and Windows PowerShell consume ordinary Win32 paths. Resolve the
    // actual executable without a verbatim prefix when the path permits it.
    #[cfg(windows)]
    return dunce::canonicalize(executable);
    #[cfg(not(windows))]
    executable.canonicalize()
}

fn validate_request_paths(request: &InstallRequest) -> Result<(), InstallerError> {
    if !target_os_compatible(&request.target_os, target_os())
        || !target_arch_compatible(&request.target_arch, target_arch())
    {
        return Err(InstallerError::message(
            InstallerStatus::Request,
            "validate_request_paths",
            "artifact target does not match this host".to_string(),
        ));
    }
    if semver::Version::parse(&request.version).is_err() {
        return Err(InstallerError::message(
            InstallerStatus::Request,
            "validate_request_paths",
            "invalid release version".to_string(),
        ));
    }
    if uuid::Uuid::parse_str(&request.operation_id).is_err()
        || !request.ready_path.is_absolute()
        || !request.handoff_path.is_absolute()
        || !request.destination_path.is_absolute()
    {
        return Err(InstallerError::message(
            InstallerStatus::Request,
            "validate_request_paths",
            "invalid installation identity or paths",
        ));
    }
    if !request.package_path.is_absolute() || !request.package_path.is_file() {
        return Err(InstallerError::message(
            InstallerStatus::Request,
            "validate_request_paths",
            "artifact file does not exist".to_string(),
        ));
    }
    if !request.install_root.is_absolute() {
        return Err(InstallerError::message(
            InstallerStatus::Request,
            "validate_request_paths",
            "install root must be absolute".to_string(),
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn stage_directory(request: &InstallRequest) -> Result<PathBuf, InstallerError> {
    let parent = request.destination_path.parent().ok_or_else(|| {
        InstallerError::message(
            InstallerStatus::Request,
            "stage_directory",
            "installation path has no parent",
        )
    })?;
    let stage = parent.join(format!(".primerouter-update-{}", request.operation_id));
    fs::create_dir(&stage).map_err(|error| {
        InstallerError::source(InstallerStatus::Activation, "stage_directory", error)
    })?;
    Ok(stage)
}

#[cfg(not(windows))]
fn stop_original(request: &InstallRequest) -> Result<(), InstallerError> {
    atomic_write_file(&request.handoff_path, request.operation_id.as_bytes())?;
    thread::sleep(Duration::from_millis(1500));
    if request.graceful_exit {
        wait_for_process_exit(request.current_pid, Duration::from_secs(45))
    } else {
        stop_process(request.current_pid)
    }
}

#[cfg(not(windows))]
fn apply_file_package(
    request: &InstallRequest,
    package: &[u8],
) -> Result<Activation, InstallerError> {
    let metadata = fs::symlink_metadata(&request.destination_path).map_err(|error| {
        InstallerError::source(InstallerStatus::Activation, "apply_file_package", error)
    })?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(InstallerError::message(
            InstallerStatus::Request,
            "apply_file_package",
            "destination must be a regular executable file",
        ));
    }
    fs::create_dir_all(&request.install_root).map_err(|error| {
        InstallerError::source(InstallerStatus::Activation, "apply_file_package", error)
    })?;
    let _lock = InstallLock::acquire(&request.install_root, &request.operation_id)?;
    let staging = stage_directory(request)?;
    let result = (|| {
        unpack_package(request, &staging, package)?;
        let payload = load_package_manifest(&staging, request)?.validated_entrypoint(&staging)?;
        make_executable(&payload).map_err(|error| {
            InstallerError::source(InstallerStatus::Activation, "apply_file_package", error)
        })?;
        stop_original(request)?;
        atomic_write_file(
            &request.handoff_path.with_extension("activation"),
            request.operation_id.as_bytes(),
        )?;
        replace_file(&payload, &request.destination_path)?;
        launch_installed(request, &request.destination_path)
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}

#[cfg(not(windows))]
fn launch_installed(
    request: &InstallRequest,
    executable: &Path,
) -> Result<Activation, InstallerError> {
    if let Some(parent) = request.ready_path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            InstallerError::source(InstallerStatus::Readiness, "launch_installed", error)
        })?;
    }
    let _ = fs::remove_file(&request.ready_path);
    let mut child = spawn_detached(executable, request).map_err(|error| {
        InstallerError::source(InstallerStatus::Launch, "launch_installed", error)
    })?;
    let launched_pid = child.id();
    let confirmed = wait_for_client_ready(&mut child, request)?;
    // Keep a running GUI (including its startup-error/reset UI) alive on timeout.
    Ok(Activation {
        outcome: if confirmed {
            InstallOutcome::Completed
        } else {
            InstallOutcome::PendingConfirmation
        },
        launched_pid,
    })
}

#[cfg(not(windows))]
fn spawn_detached(path: &Path, request: &InstallRequest) -> io::Result<std::process::Child> {
    let mut command = Command::new(path);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env(UPDATE_READY_FILE_ENV, &request.ready_path)
        .env(UPDATE_OPERATION_ID_ENV, &request.operation_id);
    configure_background_process(&mut command);
    command.spawn()
}

#[cfg(unix)]
fn configure_background_process(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

#[cfg(windows)]
fn configure_background_process(command: &mut Command) {
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(any(unix, windows)))]
fn configure_background_process(_command: &mut Command) {}

pub(crate) fn confirmed_startup(request: &InstallRequest, launched_pid: Option<u32>) -> bool {
    let Some(ready) = fs::read(&request.ready_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<UpdateReady>(&bytes).ok())
    else {
        return false;
    };
    let destination_matches = ready
        .destination_path
        .canonicalize()
        .ok()
        .zip(request.destination_path.canonicalize().ok())
        .is_some_and(|(actual, expected)| actual == expected);
    let correlated =
        launched_pid.is_none_or(|pid| launched_process(ready.pid, pid)) || destination_matches;
    ready.operation_id == request.operation_id
        && ready.version == request.version
        && ready.ready_at >= request.started_at
        && process_exists(ready.pid)
        && correlated
        && destination_matches
}

fn launched_process(pid: u32, launcher: u32) -> bool {
    pid == launcher
}

#[cfg(not(windows))]
fn wait_for_client_ready(
    child: &mut std::process::Child,
    request: &InstallRequest,
) -> Result<bool, InstallerError> {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if confirmed_startup(request, Some(child.id())) {
            thread::sleep(Duration::from_millis(500));
            if confirmed_startup(request, Some(child.id())) {
                return Ok(true);
            }
        }
        if let Some(status) = child.try_wait().map_err(|error| {
            InstallerError::source(InstallerStatus::Readiness, "wait_for_client_ready", error)
        })? {
            return Err(InstallerError::message(
                InstallerStatus::Readiness,
                "wait_for_client_ready",
                format!("updated client exited before readiness: {status}"),
            ));
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(not(windows))]
struct PackageManifest {
    entrypoint: String,
}

#[cfg(not(windows))]
fn load_package_manifest(
    staging: &Path,
    request: &InstallRequest,
) -> Result<PackageManifest, InstallerError> {
    let manifest = PackageManifest {
        entrypoint: canonical_entrypoint(
            request.product,
            request.distribution_kind,
            &request.target_os,
        )?,
    };
    for entry in fs::read_dir(staging).map_err(|error| {
        InstallerError::source(InstallerStatus::Manifest, "load_package_manifest", error)
    })? {
        let entry = entry.map_err(|error| {
            InstallerError::source(InstallerStatus::Manifest, "load_package_manifest", error)
        })?;
        if entry.file_name() != std::ffi::OsStr::new(&manifest.entrypoint) {
            return Err(InstallerError::message(
                InstallerStatus::Manifest,
                "load_package_manifest",
                "package must contain only the canonical CLI payload".to_owned(),
            ));
        }
    }
    manifest.validated_entrypoint(staging)?;
    Ok(manifest)
}

#[cfg(not(windows))]
fn canonical_entrypoint(
    product: Product,
    distribution: DistributionKind,
    os: &str,
) -> Result<String, InstallerError> {
    if distribution != DistributionKind::Standalone {
        return Err(InstallerError::message(
            InstallerStatus::Manifest,
            "canonical_entrypoint",
            "only standalone CLI packages use this installer".to_owned(),
        ));
    }
    let partner = product == Product::PartnerClient;
    match os {
        "windows" => Ok(if partner {
            "PrimeRouter Partner CLI.exe"
        } else {
            "PrimeRouter CLI.exe"
        }
        .into()),
        "linux" | "macos" => Ok(if partner {
            "primerouter-partner-cli"
        } else {
            "primerouter-cli"
        }
        .into()),
        _ => Err(InstallerError::message(
            InstallerStatus::Manifest,
            "canonical_entrypoint",
            "unsupported CLI payload platform".to_owned(),
        )),
    }
}

#[cfg(not(windows))]
impl PackageManifest {
    fn validated_entrypoint(&self, root: &Path) -> Result<PathBuf, InstallerError> {
        let entrypoint = safe_join(root, &self.entrypoint)?;
        let mut path = root.to_path_buf();
        for component in Path::new(&self.entrypoint).components() {
            path.push(component);
            let metadata = fs::symlink_metadata(&path).map_err(|error| {
                InstallerError::with_detail(
                    InstallerStatus::Manifest,
                    "validated_entrypoint",
                    format!("package payload is missing: {}: {error}", path.display()),
                    error,
                )
            })?;
            if metadata.file_type().is_symlink()
                || (path != entrypoint && !metadata.is_dir())
                || (path == entrypoint && (!metadata.is_file() || metadata.len() == 0))
            {
                return Err(InstallerError::message(
                    InstallerStatus::Manifest,
                    "validated_entrypoint",
                    "package payload must be a nonempty regular file within real directories"
                        .to_string(),
                ));
            }
        }
        Ok(entrypoint)
    }
}

#[cfg(not(windows))]
fn unpack_package(
    request: &InstallRequest,
    destination: &Path,
    package: &[u8],
) -> Result<(), InstallerError> {
    if request.package_format != "tar.gz" {
        return Err(InstallerError::message(
            InstallerStatus::Extraction,
            "unpack_package",
            "CLI releases require tar.gz".to_owned(),
        ));
    }
    let extracted_limit = request
        .size_bytes
        .saturating_mul(20)
        .clamp(512 * 1024 * 1024, 8 * 1024 * 1024 * 1024);
    unpack_tar(
        GzDecoder::new(std::io::Cursor::new(package)),
        destination,
        extracted_limit,
    )
}

#[cfg(not(windows))]
fn unpack_tar(
    reader: impl Read,
    destination: &Path,
    extracted_limit: u64,
) -> Result<(), InstallerError> {
    let mut archive = tar::Archive::new(reader);
    let mut extracted = 0_u64;
    for entry in archive
        .entries()
        .map_err(|error| InstallerError::source(InstallerStatus::Extraction, "unpack_tar", error))?
    {
        let mut entry = entry.map_err(|error| {
            InstallerError::source(InstallerStatus::Extraction, "unpack_tar", error)
        })?;
        let entry_type = entry.header().entry_type();
        if !entry_type.is_file() && !entry_type.is_dir() {
            return Err(InstallerError::message(
                InstallerStatus::Extraction,
                "unpack_tar",
                "tar packages may contain only regular files and directories".to_string(),
            ));
        }
        extracted = extracted
            .checked_add(entry.size())
            .filter(|value| *value <= extracted_limit)
            .ok_or_else(|| {
                InstallerError::message(
                    InstallerStatus::Extraction,
                    "unpack_tar",
                    "tar package exceeds the extracted-size limit".to_string(),
                )
            })?;
        let unpacked = entry.unpack_in(destination).map_err(|error| {
            InstallerError::with_detail(
                InstallerStatus::Extraction,
                "unpack_tar",
                format!("unsafe or invalid tar entry: {error}"),
                error,
            )
        })?;
        if !unpacked {
            return Err(InstallerError::message(
                InstallerStatus::Extraction,
                "unpack_tar",
                "tar entry escaped the package directory".to_string(),
            ));
        }
    }
    Ok(())
}

fn atomic_write_file(path: &Path, contents: &[u8]) -> Result<(), InstallerError> {
    let parent = path.parent().ok_or_else(|| {
        InstallerError::message(
            InstallerStatus::StateWrite,
            "atomic_write_file",
            "output path has no parent directory".to_string(),
        )
    })?;
    fs::create_dir_all(parent).map_err(|error| {
        InstallerError::source(InstallerStatus::StateWrite, "atomic_write_file", error)
    })?;
    let temporary = parent.join(format!(
        ".{}.{}.{}.tmp",
        path.file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("primerouter-update"),
        std::process::id(),
        uuid::Uuid::now_v7()
    ));
    let result = (|| {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)
            .map_err(|error| {
                InstallerError::source(InstallerStatus::StateWrite, "atomic_write_file", error)
            })?;
        file.write_all(contents).map_err(|error| {
            InstallerError::source(InstallerStatus::StateWrite, "atomic_write_file", error)
        })?;
        file.sync_all().map_err(|error| {
            InstallerError::source(InstallerStatus::StateWrite, "atomic_write_file", error)
        })?;
        drop(file);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temporary, fs::Permissions::from_mode(0o644)).map_err(
                |error| {
                    InstallerError::source(InstallerStatus::StateWrite, "atomic_write_file", error)
                },
            )?;
        }
        replace_file(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(not(windows))]
fn replace_file(source: &Path, destination: &Path) -> Result<(), InstallerError> {
    fs::rename(source, destination)
        .map_err(|error| InstallerError::source(InstallerStatus::StateWrite, "replace_file", error))
}

#[cfg(windows)]
fn replace_file(source: &Path, destination: &Path) -> Result<(), InstallerError> {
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
        return Err(InstallerError::source(
            InstallerStatus::StateWrite,
            "replace_file",
            std::io::Error::last_os_error(),
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
struct InstallLock {
    path: PathBuf,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct InstallLockMetadata {
    operation_id: String,
    installer_pid: u32,
    created_at: u64,
}

pub(crate) fn record_install_process(
    request_path: &Path,
    operation_id: &str,
    pid: u32,
) -> Result<(), InstallerError> {
    let metadata = InstallLockMetadata {
        operation_id: operation_id.to_string(),
        installer_pid: pid,
        created_at: unix_millis(),
    };
    let bytes = serde_json::to_vec(&metadata).map_err(|error| {
        InstallerError::source(InstallerStatus::StateWrite, "record_install_process", error)
    })?;
    atomic_write_file(&request_path.with_extension("process.json"), &bytes)
}

pub(crate) fn install_process_active(
    request_path: &Path,
    install_root: &Path,
    operation_id: &str,
) -> bool {
    [
        request_path.with_extension("process.json"),
        install_root.join(".update.lock"),
    ]
    .iter()
    .any(|path| {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<InstallLockMetadata>(&bytes).ok())
            .is_some_and(|metadata| {
                metadata.operation_id == operation_id && process_exists(metadata.installer_pid)
            })
    })
}

#[cfg(not(windows))]
impl InstallLock {
    fn acquire(root: &Path, operation_id: &str) -> Result<Self, InstallerError> {
        let path = root.join(".update.lock");
        for _ in 0..2 {
            match OpenOptions::new().create_new(true).write(true).open(&path) {
                Ok(mut file) => {
                    let metadata = InstallLockMetadata {
                        operation_id: operation_id.to_string(),
                        installer_pid: std::process::id(),
                        created_at: unix_millis(),
                    };
                    let bytes = serde_json::to_vec(&metadata).map_err(|error| {
                        InstallerError::source(InstallerStatus::Lock, "acquire", error)
                    })?;
                    file.write_all(&bytes).map_err(|error| {
                        InstallerError::source(InstallerStatus::Lock, "acquire", error)
                    })?;
                    file.sync_all().map_err(|error| {
                        InstallerError::source(InstallerStatus::Lock, "acquire", error)
                    })?;
                    return Ok(Self { path });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    let metadata = fs::read(&path).ok().and_then(|bytes| {
                        serde_json::from_slice::<InstallLockMetadata>(&bytes).ok()
                    });
                    let active = metadata.is_none_or(|value| process_exists(value.installer_pid));
                    if active {
                        return Err(InstallerError::message(
                            InstallerStatus::Lock,
                            "acquire",
                            "another update is active".to_string(),
                        ));
                    }
                    fs::remove_file(&path).map_err(|error| {
                        InstallerError::with_detail(
                            InstallerStatus::Lock,
                            "acquire",
                            format!("remove stale update lock: {error}"),
                            error,
                        )
                    })?;
                }
                Err(error) => {
                    return Err(InstallerError::message(
                        InstallerStatus::Lock,
                        "acquire",
                        format!("create update lock: {error}"),
                    ));
                }
            }
        }
        Err(InstallerError::message(
            InstallerStatus::Lock,
            "acquire",
            "could not acquire update lock".to_string(),
        ))
    }
}

fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(not(windows))]
impl Drop for InstallLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(not(windows))]
fn safe_join(root: &Path, relative: &str) -> Result<PathBuf, InstallerError> {
    let path = Path::new(relative);
    if path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(InstallerError::message(
            InstallerStatus::Extraction,
            "safe_join",
            "package entrypoint must be a safe relative path".to_string(),
        ));
    }
    Ok(root.join(path))
}

#[cfg(not(windows))]
fn wait_for_process_exit(pid: u32, timeout: Duration) -> Result<(), InstallerError> {
    if pid == 0 || pid == std::process::id() {
        return Ok(());
    }
    let deadline = Instant::now() + timeout;
    while process_exists(pid) {
        if Instant::now() >= deadline {
            return Err(InstallerError::message(
                InstallerStatus::ProcessStop,
                "wait_for_process_exit",
                format!("process {pid} did not stop before update timeout"),
            ));
        }
        thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

#[cfg(not(windows))]
fn stop_process(pid: u32) -> Result<(), InstallerError> {
    let _ = terminate_process(pid);
    if wait_for_process_exit(pid, Duration::from_secs(5)).is_ok() {
        return Ok(());
    }
    force_terminate_process(pid)?;
    wait_for_process_exit(pid, Duration::from_secs(10))
}

pub(crate) fn stop_child(child: &mut std::process::Child) -> Result<(), InstallerError> {
    if child
        .try_wait()
        .map_err(|error| InstallerError::source(InstallerStatus::ProcessStop, "stop_child", error))?
        .is_some()
    {
        return Ok(());
    }
    let _ = terminate_process(child.id());
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if child
            .try_wait()
            .map_err(|error| {
                InstallerError::source(InstallerStatus::ProcessStop, "stop_child", error)
            })?
            .is_some()
        {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    force_terminate_process(child.id())?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if child
            .try_wait()
            .map_err(|error| {
                InstallerError::source(InstallerStatus::ProcessStop, "stop_child", error)
            })?
            .is_some()
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(InstallerError::message(
                InstallerStatus::ProcessStop,
                "stop_child",
                format!("process {} did not stop before update timeout", child.id()),
            ));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn force_terminate_process(pid: u32) -> Result<(), InstallerError> {
    if pid == 0 || pid == std::process::id() || !process_exists(pid) {
        return Ok(());
    }
    #[cfg(unix)]
    let status = Command::new("kill")
        .args(["-KILL", &pid.to_string()])
        .status();
    #[cfg(windows)]
    let status = Command::new("taskkill")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["/F", "/PID", &pid.to_string()])
        .status();
    if status
        .map_err(|error| {
            InstallerError::source(
                InstallerStatus::ProcessStop,
                "force_terminate_process",
                error,
            )
        })?
        .success()
        || !process_exists(pid)
    {
        Ok(())
    } else {
        Err(InstallerError::message(
            InstallerStatus::ProcessStop,
            "force_terminate_process",
            format!("could not force-stop process {pid}"),
        ))
    }
}

#[cfg(unix)]
fn terminate_process(pid: u32) -> Result<(), InstallerError> {
    if pid == 0 || pid == std::process::id() || !process_exists(pid) {
        return Ok(());
    }
    let status = Command::new("kill")
        .arg("-TERM")
        .arg(pid.to_string())
        .status()
        .map_err(|error| {
            InstallerError::source(InstallerStatus::ProcessStop, "terminate_process", error)
        })?;
    if status.success() {
        Ok(())
    } else {
        Err(InstallerError::message(
            InstallerStatus::ProcessStop,
            "terminate_process",
            format!("could not stop process {pid}"),
        ))
    }
}

#[cfg(windows)]
fn terminate_process(pid: u32) -> Result<(), InstallerError> {
    if pid == 0 || pid == std::process::id() || !process_exists(pid) {
        return Ok(());
    }
    let status = Command::new("taskkill")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["/PID", &pid.to_string()])
        .status()
        .map_err(|error| {
            InstallerError::source(InstallerStatus::ProcessStop, "terminate_process", error)
        })?;
    if status.success() {
        Ok(())
    } else {
        Err(InstallerError::message(
            InstallerStatus::ProcessStop,
            "terminate_process",
            format!("could not stop process {pid}"),
        ))
    }
}

#[cfg(unix)]
fn process_exists(pid: u32) -> bool {
    Command::new("kill")
        .arg("-0")
        .arg(pid.to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(windows)]
fn process_exists(pid: u32) -> bool {
    Command::new("tasklist")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output()
        .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).contains(&pid.to_string()))
}

#[cfg(unix)]
fn make_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_mode(permissions.mode() | 0o700);
    fs::set_permissions(path, permissions)
}

fn target_os() -> &'static str {
    match env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        _ => "linux",
    }
}

fn target_arch() -> &'static str {
    match env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        value => value,
    }
}
