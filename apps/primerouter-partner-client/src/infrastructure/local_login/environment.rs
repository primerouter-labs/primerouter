use crate::domain::local_login::LocalLoginReadError;
use primerouter_trust::{LocalInstallationFingerprint, PartnerCredentialAuthMode};

pub(super) fn capture(
    source_id: &str,
    installation_id: String,
    auth_mode: PartnerCredentialAuthMode,
    client_surface: &str,
    configuration_directory: &std::path::Path,
) -> Result<LocalInstallationFingerprint, LocalLoginReadError> {
    let info = os_info::get();
    let platform = match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        _ => return Err(LocalLoginReadError::Unsupported),
    };
    let architecture = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => return Err(LocalLoginReadError::Unsupported),
    };
    if !matches!(
        (platform, architecture),
        ("macos", "arm64") | ("macos", "x64") | ("windows", "x64")
    ) {
        return Err(LocalLoginReadError::Unsupported);
    }
    #[cfg(unix)]
    let kernel_version = {
        let output = std::process::Command::new("uname")
            .arg("-r")
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|_| LocalLoginReadError::Unavailable)?;
        if !output.status.success() {
            return Err(LocalLoginReadError::Unavailable);
        }
        String::from_utf8(output.stdout)
            .map_err(|_| LocalLoginReadError::Invalid)?
            .trim()
            .to_string()
    };
    #[cfg(not(unix))]
    let kernel_version = info.version().to_string();
    let snapshot = LocalInstallationFingerprint {
        source_id: source_id.to_string(),
        installation_id,
        client_surface: client_surface.to_string(),
        username: whoami::fallible::username().map_err(|_| LocalLoginReadError::Unavailable)?,
        platform: platform.to_string(),
        architecture: architecture.to_string(),
        os_name: info.os_type().to_string(),
        os_version: info.version().to_string(),
        kernel_version,
        configuration_directory: Some(
            configuration_directory
                .to_str()
                .ok_or(LocalLoginReadError::Invalid)?
                .to_string(),
        ),
        os_edition: (platform == "windows" && auth_mode == PartnerCredentialAuthMode::ClaudeOAuth)
            .then(|| info.edition().map(str::to_string))
            .flatten(),
    };
    if !snapshot.valid_for(auth_mode) || snapshot.os_version == "unknown" {
        return Err(LocalLoginReadError::FingerprintUnavailable);
    }
    Ok(snapshot)
}
