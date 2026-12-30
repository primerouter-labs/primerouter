//! Fixed-root, offline recovery. Never load configuration, a database or the network.
mod paths;
mod process;
use crate::{LocalResetErrorCode, Product, text};
use fs2::FileExt;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

/// Shared by storage and maintenance, independently of startup/configuration success.
pub fn data_root(product: Product) -> io::Result<PathBuf> {
    paths::data_root(product)
}

/// Held until the entire process exits, including partial startup and background work.
pub struct RuntimeLease {
    _file: File,
}

pub fn acquire_runtime(product: Product) -> io::Result<RuntimeLease> {
    let file = lease_file(product)?;
    FileExt::try_lock_shared(&file).map_err(|_| {
        io::Error::new(
            io::ErrorKind::WouldBlock,
            format!("{}: recovery owns this product", LocalResetErrorCode::Busy),
        )
    })?;
    Ok(RuntimeLease { _file: file })
}

fn lease_file(product: Product) -> io::Result<File> {
    let path = paths::control(product)?.join("runtime.lock");
    paths::validate(&path)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path)
}

pub fn planned_paths(product: Product) -> io::Result<Vec<PathBuf>> {
    paths::plan(product)
}

static HANDOFF: AtomicBool = AtomicBool::new(false);

/// Called after explicit confirmation; the same executable waits for its parent to exit.
pub fn schedule_reset(product: Product, confirmation: &str, locale: &str) -> io::Result<()> {
    if confirmation != product.confirmation() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            LocalResetErrorCode::ConfirmationRequired.as_str(),
        ));
    }
    if HANDOFF.swap(true, Ordering::AcqRel) {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            LocalResetErrorCode::AlreadyScheduled.as_str(),
        ));
    }
    let result = spawn_helper(product, locale, true);
    if result.is_err() {
        HANDOFF.store(false, Ordering::Release);
    }
    result
}

fn spawn_helper(product: Product, locale: &str, restart: bool) -> io::Result<()> {
    let _ = planned_paths(product)?;
    let executable = std::env::current_exe()?;
    let mut command = Command::new(&executable);
    command
        .args([
            "maintenance",
            "reset-local-data",
            "--confirm",
            product.confirmation(),
            "--lang",
            text::language(locale),
            "--wait-for-parent",
        ])
        .arg(std::process::id().to_string())
        .current_dir(
            executable
                .parent()
                .ok_or_else(|| io::Error::other(LocalResetErrorCode::ProgramParentMissing.as_str()))?,
        );
    if restart {
        command.arg("--restart");
    }
    command.spawn()?;
    Ok(())
}

pub struct Outcome {
    pub message: String,
    pub failed: bool,
    /// A scheduled helper or a helper that completed must not open another desktop window.
    pub scheduled: bool,
}

/// Dispatch before Tokio, configuration, SQLx, login, updater and HTTP bootstrap.
pub fn dispatch(product: Product) -> Option<Outcome> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.first().map(String::as_str) != Some("maintenance") {
        return None;
    }
    let locale = args
        .windows(2)
        .find(|v| v[0] == "--lang")
        .map(|v| v[1].as_str())
        .unwrap_or("en");
    Some(match dispatch_inner(product, &args, locale) {
        Ok((message, scheduled)) => Outcome {
            message,
            failed: false,
            scheduled,
        },
        Err(error) => Outcome {
            message: format!("{}\n{error}", text::labels(locale).failed),
            failed: true,
            scheduled: false,
        },
    })
}

fn dispatch_inner(product: Product, args: &[String], locale: &str) -> io::Result<(String, bool)> {
    let usage =
        "maintenance reset-local-data [--confirm RESET-…-CLIENT] [--lang en|zh|ru] [--restart]";
    if args.get(1).map(String::as_str) != Some("reset-local-data") {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, usage));
    }
    let mut confirm = None;
    let mut parent = None;
    let mut restart = false;
    let mut language = false;
    let mut index = 2;
    while index < args.len() {
        match args[index].as_str() {
            "--restart" if !restart => {
                restart = true;
                index += 1;
            }
            "--confirm" | "--lang" | "--wait-for-parent" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, usage))?;
                match args[index].as_str() {
                    "--confirm" if confirm.is_none() => confirm = Some(value.as_str()),
                    "--wait-for-parent" if parent.is_none() => {
                        parent = Some(value.parse::<u32>().map_err(io::Error::other)?)
                    }
                    "--lang" if !language && matches!(value.as_str(), "en" | "zh" | "ru") => {
                        language = true
                    }
                    _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, usage)),
                }
                index += 2;
            }
            _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, usage)),
        }
    }
    if confirm.is_some() && confirm != Some(product.confirmation()) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            LocalResetErrorCode::ConfirmationMismatch.as_str(),
        ));
    }
    let plan = planned_paths(product)?;
    if confirm.is_none() {
        if parent.is_some() {
            return Err(io::Error::other(
                LocalResetErrorCode::ConfirmationRequired.as_str(),
            ));
        }
        return Ok((
            format!(
                "{}\n{}\n{}\n{}\n--confirm {}",
                product.name(),
                text::labels(locale).scope,
                text::labels(locale).warning,
                plan.iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n"),
                product.confirmation()
            ),
            false,
        ));
    }
    let Some(parent) = parent else {
        spawn_helper(product, locale, restart)?;
        return Ok((text::labels(locale).scheduled.into(), true));
    };
    process::wait_for_parent(parent)?;
    let lock = lease_file(product)?;
    FileExt::try_lock_exclusive(&lock).map_err(|_| {
        io::Error::new(
            io::ErrorKind::WouldBlock,
            format!(
                "{}: close other instances of this product",
                LocalResetErrorCode::ActiveInstance
            ),
        )
    })?;
    process::wait_for_files_unused(&plan)?;
    let log_path = paths::control(product)?.join("last-reset.txt");
    paths::validate(&log_path)?;
    let mut log = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(log_path)?;
    let result = (|| {
        for path in &plan {
            writeln!(log, "deleting {}", path.display())?;
            log.sync_all()?;
            paths::remove(path)?;
            writeln!(log, "deleted {}", path.display())?;
        }
        log.sync_all()
    })();
    if let Err(error) = result {
        let _ = writeln!(log, "failed (partial deletion possible): {error}");
        let _ = log.sync_all();
        return Err(error);
    }
    drop(lock);
    if restart {
        let executable = std::env::current_exe()?;
        Command::new(&executable)
            .current_dir(
                executable
                    .parent()
                    .ok_or_else(|| io::Error::other(LocalResetErrorCode::ProgramParentMissing.as_str()))?,
            )
            .spawn()
            .map_err(|error| {
                io::Error::other(format!(
                    "{}: reopen the current program: {error}",
                    LocalResetErrorCode::RestartFailed
                ))
            })?;
    }
    Ok((text::labels(locale).complete.into(), true))
}
