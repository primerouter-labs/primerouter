use super::{LocalResetErrorCode, Product};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

fn denied(path: &Path, reason: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "{}: {}: {reason}",
            LocalResetErrorCode::UnsafePath,
            path.display()
        ),
    )
}

pub(super) fn validate(path: &Path) -> io::Result<()> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::CurDir | Component::ParentDir))
    {
        return Err(denied(path, "absolute lexical path required"));
    }
    // Check the target path itself rather than rejecting standard OS/user symlinks
    // on ancestor directories (e.g. `/var -> /private/var` or a symlinked `$HOME`).
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(denied(path, "symlinks are not reset roots"));
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return Err(denied(path, "reparse points are not allowed"));
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(io::Error::new(
                error.kind(),
                format!("{}: {error}", path.display()),
            ));
        }
    }
    Ok(())
}

/// The same standard application root is used by desktop and standalone programs.
/// Program binaries must live outside this directory.
pub(super) fn data_root(product: Product) -> io::Result<PathBuf> {
    let base = dirs::data_local_dir()
        .ok_or_else(|| io::Error::other(LocalResetErrorCode::PlatformPathUnavailable.as_str()))?;
    let root = base.join(product.identifier());
    validate(&root)?;
    Ok(root)
}

pub(super) fn control(product: Product) -> io::Result<PathBuf> {
    let root = data_root(product)?.with_file_name(format!("{}.maintenance", product.identifier()));
    validate(&root)?;
    fs::create_dir_all(&root)?;
    validate(&root)?;
    Ok(root)
}

pub(super) fn plan(product: Product) -> io::Result<Vec<PathBuf>> {
    // No configuration, database URL, old installation roots or caller-supplied paths
    // participate in reset. External databases are never opened by maintenance.
    let root = data_root(product)?;
    let executable = std::env::current_exe()?.canonicalize()?;
    if root.exists() && executable.starts_with(root.canonicalize()?) {
        return Err(denied(
            &root,
            "program must be installed outside its data root",
        ));
    }
    Ok(vec![root])
}

fn linked(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    false
}

pub(super) fn preflight(path: &Path) -> io::Result<()> {
    validate(path)?;
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if linked(&meta) {
        return Err(denied(path, "symlinks are not reset roots"));
    }
    preflight_real(path, &meta)
}

fn preflight_entry(path: &Path) -> io::Result<()> {
    validate(
        path.parent()
            .ok_or_else(|| denied(path, "missing parent"))?,
    )?;
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if linked(&meta) {
        return Ok(());
    }
    validate(path)?;
    preflight_real(path, &meta)
}

fn preflight_real(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    if meta.is_dir() {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _probe = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .custom_flags(0x02000000)
                .open(path)
                .map_err(|error| {
                    io::Error::new(
                        error.kind(),
                        format!(
                            "{}: {}: {error}",
                            LocalResetErrorCode::DirectoryBusy,
                            path.display()
                        ),
                    )
                })?;
        }
        for entry in fs::read_dir(path)? {
            preflight_entry(&entry?.path())?;
        }
    } else if meta.is_file() {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _probe = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(path)
                .map_err(|error| {
                    io::Error::new(
                        error.kind(),
                        format!(
                            "{}: {}: {error}",
                            LocalResetErrorCode::FileBusy,
                            path.display()
                        ),
                    )
                })?;
        }
    }
    // Unlink leftover sockets and FIFOs inside the target root without reading
    // or preserving them.
    Ok(())
}

pub(super) fn remove(path: &Path) -> io::Result<bool> {
    validate(path)?;
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
        Err(error) => return Err(error),
    };
    if linked(&meta) {
        return Err(denied(path, "symlinks are not reset roots"));
    }
    remove_resolved(path, &meta)
}

fn remove_entry(path: &Path) -> io::Result<bool> {
    validate(
        path.parent()
            .ok_or_else(|| denied(path, "missing parent"))?,
    )?;
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
        Err(error) => return Err(error),
    };
    remove_resolved(path, &meta)
}

fn remove_resolved(path: &Path, meta: &fs::Metadata) -> io::Result<bool> {
    #[cfg(windows)]
    if !linked(meta) && meta.permissions().readonly() {
        let mut permissions = meta.permissions();
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)?;
    }
    if linked(meta) {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x10 != 0 {
                fs::remove_dir(path)?;
            } else {
                fs::remove_file(path)?;
            }
        }
        #[cfg(not(windows))]
        fs::remove_file(path)?;
    } else if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            remove_entry(&entry?.path())?;
        }
        fs::remove_dir(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(true)
}
