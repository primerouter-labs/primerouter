//! Independent OS handoff: the target executable is never the replacing process.
use super::*;
use sha2::Digest;

pub(crate) fn launch(request_path: &Path) -> Result<std::process::Child, InstallerError> {
    let mut request = load_install_request(request_path)?;
    validate_request_paths(&request)?;
    // A previously authorized request may still contain Rust verbatim syntax.
    // NSIS consumes the equivalent ordinary Win32 installation directory.
    request.destination_path = dunce::simplified(&request.destination_path).to_path_buf();
    let package = verify_install_request(&request).map_err(|error| {
        InstallerError::source(InstallerStatus::Request, "launch_windows_helper", error)
    })?;
    let verified =
        request_path.with_extension(if request.distribution_kind == DistributionKind::Desktop {
            "verified.exe"
        } else {
            "verified.tar.gz"
        });
    atomic_write_file(&verified, &package)?;
    request.package_path = verified;
    let transport = serde_json::to_vec(&request).map_err(|error| {
        InstallerError::source(InstallerStatus::Request, "launch_windows_helper", error)
    })?;
    atomic_write_file(request_path, &transport)?;
    let request_sha = format!("{:x}", sha2::Sha256::digest(&transport));
    let script = request_path.with_extension("ps1");
    atomic_write_file(&script, include_bytes!("windows.ps1"))?;
    let system_root = env::var_os("SystemRoot")
        .map(PathBuf::from)
        .ok_or_else(|| {
            InstallerError::message(
                InstallerStatus::Launch,
                "launch_windows_helper",
                "SystemRoot is unavailable",
            )
        })?;
    let mut command =
        Command::new(system_root.join("System32/WindowsPowerShell/v1.0/powershell.exe"));
    command
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(script)
        .arg("-RequestPath")
        .arg(request_path)
        .arg("-RequestSha256")
        .arg(request_sha)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure_background_process(&mut command);
    command.spawn().map_err(|error| {
        InstallerError::source(InstallerStatus::Launch, "launch_windows_helper", error)
    })
}
