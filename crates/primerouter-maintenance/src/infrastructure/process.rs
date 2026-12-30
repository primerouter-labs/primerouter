use super::LocalResetErrorCode;
use std::io;
use std::time::{Duration, Instant};

pub(super) fn wait_for_files_unused(paths: &[std::path::PathBuf]) -> io::Result<()> {
    // WebView and owned child processes can release their handles just after parent exit.
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let result = paths
            .iter()
            .try_for_each(|path| super::paths::preflight(path))
            .and_then(|()| ensure_files_unused(paths));
        match result {
            Ok(()) => return Ok(()),
            Err(error) if Instant::now() >= until => return Err(error),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn match_roots(paths: &[std::path::PathBuf]) -> Vec<std::path::PathBuf> {
    let mut roots = Vec::with_capacity(paths.len());
    for path in paths {
        roots.push(path.clone());
        if let Ok(canonical) = path.canonicalize()
            && canonical != *path
        {
            roots.push(canonical);
        }
    }
    roots
}

fn ensure_files_unused(paths: &[std::path::PathBuf]) -> io::Result<()> {
    let roots = match_roots(paths);
    let cwd = std::env::current_dir()?;
    if roots.iter().any(|root| cwd.starts_with(root)) {
        return Err(io::Error::other(format!(
            "{}: leave the product data directory first",
            LocalResetErrorCode::WorkingDirectory
        )));
    }
    open_files_unused(paths)
}

#[cfg(target_os = "linux")]
fn open_files_unused(paths: &[std::path::PathBuf]) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let roots = match_roots(paths);
    for process in std::fs::read_dir("/proc")? {
        let process = process?;
        let Some(pid) = process
            .file_name()
            .to_str()
            .and_then(|v| v.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == std::process::id() {
            continue;
        }
        let metadata = match process.metadata() {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if metadata.uid() != unsafe { libc::geteuid() } {
            continue;
        }
        for kind in ["cwd", "exe"] {
            let path = match std::fs::read_link(process.path().join(kind)) {
                Ok(v) => v,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            if roots.iter().any(|root| path.starts_with(root)) {
                return Err(io::Error::other(format!(
                    "{}: PID {pid}; close the process first",
                    LocalResetErrorCode::OpenDirectoryOrProgram
                )));
            }
        }
        let fds = match std::fs::read_dir(process.path().join("fd")) {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        for fd in fds {
            let path = match std::fs::read_link(fd?.path()) {
                Ok(v) => v,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            if roots.iter().any(|root| path.starts_with(root)) {
                return Err(io::Error::other(format!(
                    "{}: PID {pid}; close the process before recovery",
                    LocalResetErrorCode::OpenFiles
                )));
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn open_files_unused(paths: &[std::path::PathBuf]) -> io::Result<()> {
    for path in paths.iter().filter(|path| path.exists()) {
        let target = path.canonicalize().unwrap_or_else(|_| path.clone());
        let mut command = std::process::Command::new("/usr/sbin/lsof");
        command.args(["-F", "p"]);
        if target.is_dir() {
            command.arg("+D").arg(&target);
        } else {
            command.arg("--").arg(&target);
        }
        let output = command.output()?;
        // macOS `lsof` can emit benign stderr warnings for unrelated FUSE or
        // mounted filesystems even when inspecting the target path succeeded.
        if !matches!(output.status.code(), Some(0 | 1)) {
            return Err(io::Error::other(format!(
                "{}; no data deleted",
                LocalResetErrorCode::OpenFileInspectionFailed
            )));
        }
        if output
            .stdout
            .split(|v| *v == b'\n')
            .any(|line| line.first() == Some(&b'p'))
        {
            return Err(io::Error::other(format!(
                "{}; close programs using the product data first",
                LocalResetErrorCode::OpenFiles
            )));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn open_files_unused(_paths: &[std::path::PathBuf]) -> io::Result<()> {
    Ok(())
}

#[cfg(target_os = "linux")]
fn linux_process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => {
            let state = stat
                .rsplit_once(") ")
                .and_then(|(_, rest)| rest.bytes().next());
            !matches!(state, Some(b'Z' | b'X' | b'x'))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(_) => {
            let Ok(raw_pid) = libc::pid_t::try_from(pid) else {
                return false;
            };
            let rc = unsafe { libc::kill(raw_pid, 0) };
            rc == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
        }
    }
}

#[cfg(unix)]
pub(super) fn wait_for_parent(pid: u32) -> io::Result<()> {
    // A child can only wait for the actual launching parent, never an arbitrary user-supplied PID.
    if pid == 0 {
        return Err(io::Error::other(
            LocalResetErrorCode::ParentMismatch.as_str(),
        ));
    }
    let parent = unsafe { libc::getppid() } as u32;
    let adopted_after_exit = parent == 1 || {
        #[cfg(target_os = "linux")]
        {
            // On Linux, a child subreaper such as `systemd --user` can adopt the helper
            // instead of PID 1 when the launching parent exits before getppid().
            !linux_process_alive(pid)
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    };
    if parent != pid && !adopted_after_exit {
        return Err(io::Error::other(
            LocalResetErrorCode::ParentMismatch.as_str(),
        ));
    }
    let until = Instant::now() + Duration::from_secs(45);
    while unsafe { libc::getppid() } as u32 == pid {
        if Instant::now() >= until {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "{}; nothing deleted",
                    LocalResetErrorCode::ParentStillRunning
                ),
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

#[cfg(windows)]
fn entries() -> io::Result<Vec<windows_sys::Win32::System::Diagnostics::ToolHelp::PROCESSENTRY32W>>
{
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut output = Vec::new();
        let mut available = Process32FirstW(snapshot, &mut entry);
        while available != 0 {
            output.push(entry);
            available = Process32NextW(snapshot, &mut entry);
        }
        let error = io::Error::last_os_error();
        CloseHandle(snapshot);
        if error.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
            return Err(error);
        }
        Ok(output)
    }
}

#[cfg(windows)]
pub(super) fn wait_for_parent(pid: u32) -> io::Result<()> {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    let parent = entries()?
        .into_iter()
        .find(|entry| entry.th32ProcessID == std::process::id())
        .ok_or_else(|| io::Error::other(LocalResetErrorCode::ParentUnknown.as_str()))?
        .th32ParentProcessID;
    if parent != pid {
        return Err(io::Error::other(
            LocalResetErrorCode::ParentMismatch.as_str(),
        ));
    }
    unsafe {
        // Retain the process handle while waiting; PID reuse cannot make an active parent look closed.
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if process.is_null() {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
                Ok(())
            } else {
                Err(error)
            };
        }
        let status = WaitForSingleObject(process, 45_000);
        CloseHandle(process);
        if status != WAIT_OBJECT_0 {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "{}; nothing deleted",
                    LocalResetErrorCode::ParentStillRunning
                ),
            ));
        }
    }
    Ok(())
}
