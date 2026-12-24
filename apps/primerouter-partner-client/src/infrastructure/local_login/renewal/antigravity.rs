use super::{
    CREDENTIAL_OVERRIDE_KEYS, ChildGuard, OfficialCliRenewal, RENEWAL_TIMEOUT, failure, now_unix,
    resolve_executable,
};
#[cfg(windows)]
use super::{CREATE_NO_WINDOW, env_path, windows_local_appdata};
use crate::domain::{
    error::{PartnerClientApiStatus, PartnerClientResult},
    local_login::LocalLoginRenewalTarget,
};
use std::{
    ffi::OsString,
    fs,
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const GET_USER_STATUS_PATH: &str = "/exa.language_server_pb.LanguageServerService/GetUserStatus";
const CLOUD_CODE_ENDPOINT: &str = "https://daily-cloudcode-pa.googleapis.com";
const API_SERVER_URL: &str = "https://generativelanguage.googleapis.com";
const POST_RESPONSE_SETTLE: Duration = Duration::from_secs(5);
const MAX_RESPONSE_BYTES: usize = 64 * 1024;

enum RpcOutcome {
    Updated,
    ChildExited,
    Success,
    Unauthenticated,
    Retryable,
}

impl OfficialCliRenewal {
    pub(super) fn antigravity(&self, target: &LocalLoginRenewalTarget) -> PartnerClientResult<()> {
        let expired_or_rejected = target.rejected || target.expires_at <= now_unix();
        if !expired_or_rejected && antigravity_desktop_running() {
            return if self.updated(target)? {
                Ok(())
            } else {
                Err(failure(PartnerClientApiStatus::LocalLoginRenewalUnchanged))
            };
        }

        let binary = find_antigravity_language_server(&self.reader.home)
            .ok_or_else(|| failure(PartnerClientApiStatus::LocalLoginCliUnavailable))?;
        let workspace = self.workspace(target.provider)?;
        let port = pick_ephemeral_port()?;
        let csrf_token = uuid::Uuid::now_v7().to_string();

        let mut gemini_dir_arg = OsString::from("--gemini_dir=");
        gemini_dir_arg.push(&self.reader.gemini_home);

        let mut command = Command::new(&binary);
        command
            .args([
                "--standalone",
                "--headless",
                "--disable_telemetry=true",
                "--override_ide_name=antigravity",
                "--subclient_type=hub",
                "--app_data_dir=antigravity",
            ])
            .arg(format!("--http_server_port={port}"))
            .arg("--https_server_port=0")
            .arg(format!("--csrf_token={csrf_token}"))
            .arg(gemini_dir_arg)
            .arg(format!("--cloud_code_endpoint={CLOUD_CODE_ENDPOINT}"))
            .arg(format!("--api_server_url={API_SERVER_URL}"))
            .arg(format!("--inference_api_server_url={CLOUD_CODE_ENDPOINT}"))
            .current_dir(&workspace)
            .env("HOME", &self.reader.home)
            .env("NO_BROWSER", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        command.env("BROWSER", "/usr/bin/true");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.env("USERPROFILE", &self.reader.home);
            command.creation_flags(CREATE_NO_WINDOW);
        }
        for key in CREDENTIAL_OVERRIDE_KEYS {
            command.env_remove(key);
        }

        let mut child = ChildGuard(
            command
                .spawn()
                .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?,
        );

        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let deadline = Instant::now() + RENEWAL_TIMEOUT;

        let mut initial_stream = None;
        while Instant::now() < deadline {
            if self.poll_updated(target)? {
                return Ok(());
            }
            if child
                .0
                .try_wait()
                .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?
                .is_some()
            {
                return if self.updated(target)? {
                    Ok(())
                } else {
                    Err(failure(PartnerClientApiStatus::LocalLoginRenewalFailed))
                };
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match TcpStream::connect_timeout(&addr, remaining.min(Duration::from_millis(200))) {
                Ok(stream) => {
                    initial_stream = Some(stream);
                    break;
                }
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }

        let Some(first_stream) = initial_stream else {
            return if self.updated(target)? {
                Ok(())
            } else {
                Err(failure(PartnerClientApiStatus::LocalLoginRenewalFailed))
            };
        };

        let mut stream = Some(first_stream);
        let mut saw_unauthenticated = false;
        while Instant::now() < deadline {
            let Some(mut active_stream) = stream.take() else {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                match TcpStream::connect_timeout(&addr, remaining.min(Duration::from_secs(2))) {
                    Ok(next) => {
                        stream = Some(next);
                        continue;
                    }
                    Err(_) => {
                        if self.poll_updated(target)? {
                            return Ok(());
                        }
                        if child
                            .0
                            .try_wait()
                            .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?
                            .is_some()
                        {
                            return if self.updated(target)? {
                                Ok(())
                            } else {
                                Err(failure(PartnerClientApiStatus::LocalLoginRenewalFailed))
                            };
                        }
                        std::thread::sleep(Duration::from_millis(200));
                        continue;
                    }
                }
            };

            match self.send_get_user_status(
                &mut active_stream,
                port,
                &csrf_token,
                target,
                &mut child,
                deadline,
            )? {
                RpcOutcome::Updated => return Ok(()),
                RpcOutcome::ChildExited => {
                    return if self.updated(target)? {
                        Ok(())
                    } else {
                        Err(failure(PartnerClientApiStatus::LocalLoginRenewalFailed))
                    };
                }
                RpcOutcome::Success => {
                    saw_unauthenticated = false;
                    break;
                }
                RpcOutcome::Unauthenticated => {
                    saw_unauthenticated = true;
                }
                RpcOutcome::Retryable => {}
            }
            drop(active_stream);

            let retry_at = (Instant::now() + Duration::from_secs(1)).min(deadline);
            while Instant::now() < retry_at {
                if self.poll_updated(target)? {
                    return Ok(());
                }
                if child
                    .0
                    .try_wait()
                    .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?
                    .is_some()
                {
                    return if self.updated(target)? {
                        Ok(())
                    } else {
                        Err(failure(PartnerClientApiStatus::LocalLoginRenewalFailed))
                    };
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }

        let settle_deadline = (Instant::now() + POST_RESPONSE_SETTLE).min(deadline);
        while Instant::now() < settle_deadline {
            if self.poll_updated(target)? {
                return Ok(());
            }
            if child
                .0
                .try_wait()
                .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?
                .is_some()
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }

        if self.updated(target)? {
            Ok(())
        } else if saw_unauthenticated {
            Err(failure(PartnerClientApiStatus::LocalLoginCliSignInRequired))
        } else {
            Err(failure(PartnerClientApiStatus::LocalLoginRenewalUnchanged))
        }
    }

    fn poll_updated(&self, target: &LocalLoginRenewalTarget) -> PartnerClientResult<bool> {
        match self.updated(target) {
            Ok(updated) => Ok(updated),
            // Keyring/file replacements can transiently hide or truncate the entry mid-write.
            Err(error)
                if matches!(
                    error.status(),
                    PartnerClientApiStatus::LocalLoginMissing
                        | PartnerClientApiStatus::LocalLoginInvalid
                        | PartnerClientApiStatus::LocalLoginUnavailable
                ) =>
            {
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    fn send_get_user_status(
        &self,
        stream: &mut TcpStream,
        port: u16,
        csrf_token: &str,
        target: &LocalLoginRenewalTarget,
        child: &mut ChildGuard,
        deadline: Instant,
    ) -> PartnerClientResult<RpcOutcome> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(RpcOutcome::Retryable);
        }
        let body = "{}";
        let request = format!(
            "POST {GET_USER_STATUS_PATH} HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Content-Type: application/json\r\n\
             Connect-Protocol-Version: 1\r\n\
             x-codeium-csrf-token: {csrf_token}\r\n\
             Content-Length: {}\r\n\
             Connection: close\r\n\r\n\
             {body}",
            body.len()
        );
        let _ = stream.set_write_timeout(Some(remaining.min(Duration::from_secs(5))));
        if stream.write_all(request.as_bytes()).is_err() || stream.flush().is_err() {
            return Ok(RpcOutcome::Retryable);
        }
        let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
        let mut response = Vec::new();
        let mut chunk = [0u8; 4096];
        while Instant::now() < deadline {
            if self.poll_updated(target)? {
                return Ok(RpcOutcome::Updated);
            }
            if child
                .0
                .try_wait()
                .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?
                .is_some()
            {
                return Ok(RpcOutcome::ChildExited);
            }
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    let allowed = MAX_RESPONSE_BYTES.saturating_sub(response.len());
                    if allowed > 0 {
                        response.extend_from_slice(&chunk[..read.min(allowed)]);
                    }
                    if response.len() >= MAX_RESPONSE_BYTES {
                        break;
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                    ) => {}
                Err(_) => return Ok(RpcOutcome::Retryable),
            }
        }
        if self.poll_updated(target)? {
            return Ok(RpcOutcome::Updated);
        }
        if response.is_empty() {
            return Ok(RpcOutcome::Retryable);
        }
        let text = String::from_utf8_lossy(&response);
        let status_code = text
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok());
        let lower = text.to_ascii_lowercase();
        if status_code == Some(401)
            || lower.contains("\"code\":\"unauthenticated\"")
            || lower.contains("\"code\": \"unauthenticated\"")
        {
            return Ok(RpcOutcome::Unauthenticated);
        }
        if status_code.is_some_and(|code| (200..300).contains(&code)) {
            return Ok(RpcOutcome::Success);
        }
        Ok(RpcOutcome::Retryable)
    }
}

fn pick_ephemeral_port() -> PartnerClientResult<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?;
    let port = listener
        .local_addr()
        .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?
        .port();
    drop(listener);
    Ok(port)
}

fn antigravity_desktop_running() -> bool {
    #[cfg(target_os = "macos")]
    {
        Command::new("/usr/bin/pgrep")
            .args(["-x", "Antigravity"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq Antigravity.exe", "/NH"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .is_ok_and(|output| {
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout)
                        .to_ascii_lowercase()
                        .contains("antigravity.exe")
            })
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        ["Antigravity", "antigravity"].into_iter().any(|name| {
            Command::new("pgrep")
                .args(["-x", name])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        })
    }
}

fn find_antigravity_language_server(home: &Path) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let dirs = [
            PathBuf::from("/Applications/Antigravity.app/Contents/Resources/bin"),
            home.join("Applications/Antigravity.app/Contents/Resources/bin"),
        ];
        for dir in dirs {
            if let Some(binary) = find_server_in_dir(&dir, &["language_server"]) {
                return Some(binary);
            }
        }
        None
    }
    #[cfg(target_os = "windows")]
    {
        let local_appdata = windows_local_appdata(home);
        let mut dirs = vec![
            local_appdata
                .join("Programs")
                .join("Antigravity")
                .join("resources")
                .join("bin"),
            local_appdata
                .join("Antigravity")
                .join("resources")
                .join("bin"),
            env_path("ProgramFiles")
                .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
                .join("Antigravity")
                .join("resources")
                .join("bin"),
        ];
        if let Some(program_files_x86) = env_path("ProgramFiles(x86)") {
            dirs.push(
                program_files_x86
                    .join("Antigravity")
                    .join("resources")
                    .join("bin"),
            );
        }
        for dir in dirs {
            if let Some(binary) = find_server_in_dir(
                &dir,
                &["language_server_windows_x64.exe", "language_server.exe"],
            ) {
                return Some(binary);
            }
        }
        for install_dir in windows_antigravity_uninstall_dirs() {
            if let Some(binary) = find_server_in_dir(
                &install_dir.join("resources").join("bin"),
                &["language_server_windows_x64.exe", "language_server.exe"],
            ) {
                return Some(binary);
            }
        }
        None
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let dirs = [
            PathBuf::from("/usr/share/antigravity/resources/bin"),
            PathBuf::from("/opt/Antigravity/resources/bin"),
            PathBuf::from("/usr/lib/antigravity/resources/bin"),
            home.join(".local/share/antigravity/resources/bin"),
        ];
        for dir in dirs {
            if let Some(binary) = find_server_in_dir(&dir, &["language_server"]) {
                return Some(binary);
            }
        }
        None
    }
}

fn find_server_in_dir(dir: &Path, preferred: &[&str]) -> Option<PathBuf> {
    for name in preferred {
        if let Some(resolved) = resolve_executable(dir.join(name)) {
            return Some(resolved);
        }
    }
    let entries = fs::read_dir(dir).ok()?;
    let mut candidates: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                return false;
            };
            let lower = name.to_ascii_lowercase();
            if cfg!(windows) {
                lower.starts_with("language_server") && lower.ends_with(".exe")
            } else {
                lower.starts_with("language_server") && !lower.contains('.')
            }
        })
        .collect();
    candidates.sort();
    candidates.into_iter().find_map(resolve_executable)
}

#[cfg(windows)]
fn windows_antigravity_uninstall_dirs() -> Vec<PathBuf> {
    use std::os::windows::process::CommandExt;
    let script = "[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false); \
        $keys = @( \
            'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*', \
            'HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*', \
            'HKLM:\\Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*' \
        ); \
        Get-ItemProperty $keys -ErrorAction SilentlyContinue | \
        Where-Object { $_.DisplayName -and $_.DisplayName -like 'Antigravity*' } | \
        ForEach-Object { \
            if ($_.InstallLocation) { $_.InstallLocation.Trim().Trim('\"') } \
            if ($_.UninstallString) { \
                $u = $_.UninstallString.Trim(); \
                if ($u.StartsWith('\"')) { \
                    $end = $u.IndexOf('\"', 1); \
                    if ($end -gt 1) { Split-Path -Parent $u.Substring(1, $end - 1) } \
                } else { \
                    $exe = ($u -split '\\s+')[0]; \
                    if ($exe) { Split-Path -Parent $exe } \
                } \
            } \
        }";
    let Ok(output) = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut dirs = Vec::new();
    for line in stdout.trim_start_matches('\u{feff}').lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = PathBuf::from(trimmed);
        if path.is_dir() && !dirs.contains(&path) {
            dirs.push(path);
        }
    }
    dirs
}
