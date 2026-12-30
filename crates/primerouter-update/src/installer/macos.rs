//! Same-filesystem installation of the already verified native .app archive.
use super::*;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;

pub(super) fn install_bundle(
    request: &InstallRequest,
    package: &[u8],
) -> Result<Activation, InstallerError> {
    if PackageFormat::parse(&request.package_format) != Some(PackageFormat::TarGz)
        || request
            .destination_path
            .extension()
            .is_none_or(|value| value != "app")
    {
        return Err(InstallerError::message(
            InstallerStatus::Request,
            "install_bundle",
            "macOS desktop updates require a native .app tar.gz archive",
        ));
    }
    let installed = fs::symlink_metadata(&request.destination_path).map_err(|error| {
        InstallerError::source(InstallerStatus::Activation, "install_bundle", error)
    })?;
    if !installed.is_dir() || installed.file_type().is_symlink() {
        return Err(InstallerError::message(
            InstallerStatus::Request,
            "install_bundle",
            "installed application must be a real bundle directory",
        ));
    }
    fs::create_dir_all(&request.install_root).map_err(|error| {
        InstallerError::source(InstallerStatus::Activation, "install_bundle", error)
    })?;
    let _lock = InstallLock::acquire(&request.install_root, &request.operation_id)?;
    let stage = stage_directory(request)?;
    let result = (|| {
        let bundle_name = match request.product {
            Product::UserClient => "PrimeRouter.app",
            Product::PartnerClient => "PrimeRouter Partner.app",
        };
        unpack_bundle(request, &stage, bundle_name, package)?;
        let staged = stage.join(bundle_name);
        let executable = format!(
            "Contents/MacOS/{}",
            match request.product {
                Product::UserClient => "primerouter-user-desktop",
                Product::PartnerClient => "primerouter-partner-desktop",
            }
        );
        PackageManifest {
            entrypoint: format!("{bundle_name}/{executable}"),
        }
        .validated_entrypoint(&stage)?;
        stop_original(request)?;
        let source = CString::new(staged.as_os_str().as_bytes()).map_err(|error| {
            InstallerError::source(InstallerStatus::Activation, "install_bundle", error)
        })?;
        let target =
            CString::new(request.destination_path.as_os_str().as_bytes()).map_err(|error| {
                InstallerError::source(InstallerStatus::Activation, "install_bundle", error)
            })?;
        atomic_write_file(
            &request.handoff_path.with_extension("activation"),
            request.operation_id.as_bytes(),
        )?;
        // Both bundles are on the same filesystem. Never move the installed app
        // out of the way first and never revert to it after a startup failure.
        if unsafe { libc::renamex_np(source.as_ptr(), target.as_ptr(), libc::RENAME_SWAP) } != 0 {
            return Err(InstallerError::source(
                InstallerStatus::Activation,
                "install_bundle",
                io::Error::last_os_error(),
            ));
        }
        launch_installed(request, &request.destination_path.join(executable))
    })();
    // After exchange, stage contains the old bundle. It is disposable installation
    // debris, never a data-recovery copy or an automatically selected older version.
    let _ = fs::remove_dir_all(&stage);
    result
}

fn unpack_bundle(
    request: &InstallRequest,
    stage: &Path,
    bundle_name: &str,
    package: &[u8],
) -> Result<(), InstallerError> {
    let mut archive = tar::Archive::new(GzDecoder::new(std::io::Cursor::new(package)));
    let mut extracted = 0_u64;
    let mut links = Vec::new();
    let limit = request
        .size_bytes
        .saturating_mul(20)
        .clamp(512 * 1024 * 1024, 8 * 1024 * 1024 * 1024);
    for entry in archive.entries().map_err(|error| {
        InstallerError::source(InstallerStatus::Extraction, "unpack_bundle", error)
    })? {
        let mut entry = entry.map_err(|error| {
            InstallerError::source(InstallerStatus::Extraction, "unpack_bundle", error)
        })?;
        let relative = entry
            .path()
            .map_err(|error| {
                InstallerError::source(InstallerStatus::Extraction, "unpack_bundle", error)
            })?
            .into_owned();
        let components: Vec<_> = relative
            .components()
            .filter(|value| *value != Component::CurDir)
            .collect();
        if components.first() != Some(&Component::Normal(std::ffi::OsStr::new(bundle_name)))
            || components
                .iter()
                .any(|value| !matches!(value, Component::Normal(_)))
        {
            return Err(InstallerError::message(
                InstallerStatus::Extraction,
                "unpack_bundle",
                "archive entry must stay in the canonical application bundle",
            ));
        }
        let kind = entry.header().entry_type();
        if kind.is_symlink() {
            if components.len() < 2 {
                return Err(InstallerError::message(
                    InstallerStatus::Extraction,
                    "unpack_bundle",
                    "bundle root cannot be a symbolic link",
                ));
            }
            links.push(stage.join(&relative));
            let link = entry
                .link_name()
                .map_err(|error| {
                    InstallerError::source(InstallerStatus::Extraction, "unpack_bundle", error)
                })?
                .ok_or_else(|| {
                    InstallerError::message(
                        InstallerStatus::Extraction,
                        "unpack_bundle",
                        "symbolic link has no relative target",
                    )
                })?;
            let mut depth = components.len().saturating_sub(1);
            for component in link.components() {
                match component {
                    Component::Normal(_) => depth += 1,
                    Component::CurDir => {}
                    Component::ParentDir if depth > 1 => depth -= 1,
                    _ => {
                        return Err(InstallerError::message(
                            InstallerStatus::Extraction,
                            "unpack_bundle",
                            "application link escapes its bundle",
                        ));
                    }
                }
            }
        } else if !kind.is_file() && !kind.is_dir() {
            return Err(InstallerError::message(
                InstallerStatus::Extraction,
                "unpack_bundle",
                "unsupported archive entry type",
            ));
        }
        // Do not extract through an earlier symbolic-link directory. Framework
        // aliases themselves are retained; their real files live under Versions/A.
        let mut parent = stage.to_path_buf();
        for component in components.iter().take(components.len().saturating_sub(1)) {
            parent.push(component.as_os_str());
            if fs::symlink_metadata(&parent).is_ok_and(|value| value.file_type().is_symlink()) {
                return Err(InstallerError::message(
                    InstallerStatus::Extraction,
                    "unpack_bundle",
                    "archive entry traverses a symbolic link",
                ));
            }
        }
        extracted = extracted
            .checked_add(entry.size())
            .filter(|value| *value <= limit)
            .ok_or_else(|| {
                InstallerError::message(
                    InstallerStatus::Extraction,
                    "unpack_bundle",
                    "archive exceeds extracted-size limit",
                )
            })?;
        if !entry.unpack_in(stage).map_err(|error| {
            InstallerError::source(InstallerStatus::Extraction, "unpack_bundle", error)
        })? {
            return Err(InstallerError::message(
                InstallerStatus::Extraction,
                "unpack_bundle",
                "archive entry escaped staging",
            ));
        }
    }
    let root = stage.join(bundle_name).canonicalize().map_err(|error| {
        InstallerError::source(InstallerStatus::Extraction, "unpack_bundle", error)
    })?;
    for link in links {
        let resolved = link.canonicalize().map_err(|error| {
            InstallerError::source(InstallerStatus::Extraction, "unpack_bundle", error)
        })?;
        if !resolved.starts_with(&root) {
            return Err(InstallerError::message(
                InstallerStatus::Extraction,
                "unpack_bundle",
                "symbolic-link chain escapes the application bundle",
            ));
        }
    }
    Ok(())
}
