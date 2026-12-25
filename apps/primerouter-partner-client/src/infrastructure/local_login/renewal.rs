use super::OfficialLocalLoginReader;
use crate::{
    domain::{
        error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult},
        local_login::{LocalLoginProvider, LocalLoginReadMode, LocalLoginRenewalTarget},
    },
    ports::local_login::{LocalLoginReader, OfficialLocalLoginRenewal},
};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, mpsc},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

mod antigravity;

pub(super) const RENEWAL_TIMEOUT: Duration = Duration::from_secs(60);
#[cfg(windows)]
pub(super) const CREATE_NO_WINDOW: u32 = 0x08000000;
pub(super) const CREDENTIAL_OVERRIDE_KEYS: &[&str] = &[
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "CODEX_ACCESS_TOKEN",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_AGENT_SDK_AUTH_TOKEN",
    "GEMINI_API_KEY",
    "GOOGLE_APPLICATION_CREDENTIALS",
];

pub(crate) struct OfficialCliRenewal {
    reader: Arc<OfficialLocalLoginReader>,
}

impl OfficialCliRenewal {
    pub(crate) fn new(reader: Arc<OfficialLocalLoginReader>) -> Self {
        Self { reader }
    }

    pub(super) fn updated(&self, target: &LocalLoginRenewalTarget) -> PartnerClientResult<bool> {
        let snapshot = self
            .reader
            .read(target.provider, LocalLoginReadMode::Silent)
            .map_err(|error| error.into_client_error())?;
        if !snapshot.matches_source(&target.source_id) || snapshot.identity != target.identity {
            return Err(failure(PartnerClientApiStatus::LocalLoginChanged));
        }
        let now = now_unix();
        Ok(snapshot
            .credential
            .access_token_expires_at_unix
            .is_some_and(|expiry| {
                expiry > now
                    && (snapshot.credential.access_token != target.access_token
                        || expiry > target.expires_at)
            }))
    }

    pub(super) fn workspace(&self, provider: LocalLoginProvider) -> PartnerClientResult<PathBuf> {
        let root = primerouter_maintenance::data_root(primerouter_maintenance::Product::Partner)
            .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?
            .join("official-login-renewal")
            .join(provider.key());
        fs::create_dir_all(&root)
            .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?;
        if fs::symlink_metadata(&root)
            .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?
            .file_type()
            .is_symlink()
            || fs::read_dir(&root)
                .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?
                .any(|entry| entry.map_or(true, |entry| entry.file_name() != ".DS_Store"))
        {
            return Err(failure(PartnerClientApiStatus::LocalLoginRenewalFailed));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&root, fs::Permissions::from_mode(0o700))
                .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?;
        }
        let canonical = root
            .canonicalize()
            .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?;
        Ok(strip_windows_verbatim_path(canonical))
    }

    fn codex(&self, binary: &Path, target: &LocalLoginRenewalTarget) -> PartnerClientResult<()> {
        let mut command = Command::new(binary);
        command
            .arg("app-server")
            .current_dir(self.workspace(target.provider)?)
            .env("HOME", &self.reader.home)
            .env("CODEX_HOME", &self.reader.codex_home)
            .env("NO_BROWSER", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(path) = extended_path(binary) {
            command.env("PATH", path);
        }
        #[cfg(unix)]
        command.env("BROWSER", "/usr/bin/true");
        for key in CREDENTIAL_OVERRIDE_KEYS {
            command.env_remove(key);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.env("USERPROFILE", &self.reader.home);
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = ChildGuard(
            command
                .spawn()
                .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?,
        );
        let mut input = child
            .0
            .stdin
            .take()
            .ok_or_else(|| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?;
        let output = child
            .0
            .stdout
            .take()
            .ok_or_else(|| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?;
        let (sender, receiver) = mpsc::sync_channel(32);
        std::thread::spawn(move || {
            for line in BufReader::new(output).split(b'\n') {
                let Ok(line) = line else { break };
                if line.len() > 1024 * 1024 || sender.send(line).is_err() {
                    break;
                }
            }
        });
        send(
            &mut input,
            &json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"primerouter_partner","title":"PrimeRouter Partner","version":env!("CARGO_PKG_VERSION")}}}),
        )?;
        let deadline = Instant::now() + RENEWAL_TIMEOUT;
        let mut requested = false;
        while Instant::now() < deadline {
            if self.updated(target)? {
                return Ok(());
            }
            if let Ok(line) = receiver.recv_timeout(Duration::from_millis(200)) {
                let Ok(response) = serde_json::from_slice::<Value>(&line) else {
                    continue;
                };
                if response.get("error").is_some() && matches!(response["id"].as_i64(), Some(1 | 2))
                {
                    return Err(failure(PartnerClientApiStatus::LocalLoginRenewalFailed));
                }
                if response["id"] == 1 && !requested {
                    send(&mut input, &json!({"method":"initialized"}))?;
                    send(
                        &mut input,
                        &json!({"id":2,"method":"account/read","params":{"refreshToken":true}}),
                    )?;
                    requested = true;
                }
                if response["id"] == 2 {
                    if response["result"].get("account").is_none() {
                        return Err(failure(PartnerClientApiStatus::LocalLoginRenewalFailed));
                    }
                    if response["result"]["account"].is_null() {
                        return Err(failure(PartnerClientApiStatus::LocalLoginCliSignInRequired));
                    }
                    return if self.updated(target)? {
                        Ok(())
                    } else {
                        Err(failure(PartnerClientApiStatus::LocalLoginRenewalUnchanged))
                    };
                }
            }
            if child
                .0
                .try_wait()
                .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?
                .is_some()
            {
                return Err(failure(PartnerClientApiStatus::LocalLoginRenewalFailed));
            }
        }
        Err(failure(PartnerClientApiStatus::LocalLoginRenewalUnchanged))
    }

    fn claude(&self, binary: &Path, target: &LocalLoginRenewalTarget) -> PartnerClientResult<()> {
        let workspace = self.workspace(target.provider)?;
        self.require_claude_subscription(binary, &workspace)?;
        let pty = native_pty_system()
            .openpty(PtySize {
                rows: 32,
                cols: 140,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?;
        let mut command = build_pty_command(binary, &["--safe-mode", "--setting-sources", "local"]);
        command.cwd(&workspace);
        command.env("HOME", &self.reader.home);
        #[cfg(windows)]
        command.env("USERPROFILE", &self.reader.home);
        if let Some(path) = extended_path(binary) {
            command.env("PATH", path);
        }
        if self.reader.claude_custom {
            command.env("CLAUDE_CONFIG_DIR", &self.reader.claude_home);
        } else {
            command.env_remove("CLAUDE_CONFIG_DIR");
        }
        for key in CREDENTIAL_OVERRIDE_KEYS {
            command.env_remove(key);
        }
        command.env_remove("CLAUDE_CODE_SIMPLE");
        command.env_remove("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC");
        command.env("NO_BROWSER", "1");
        #[cfg(unix)]
        command.env("BROWSER", "/usr/bin/true");
        command.env("DISABLE_AUTOUPDATER", "1");
        command.env("DISABLE_TELEMETRY", "1");
        command.env("TERM", "xterm-256color");
        let child = pty
            .slave
            .spawn_command(command)
            .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?;
        let mut child = PtyChildGuard(Some(child));
        drop(pty.slave);
        let mut input = pty
            .master
            .take_writer()
            .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?;
        let mut output = pty
            .master
            .try_clone_reader()
            .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?;
        let (sender, receiver) = mpsc::sync_channel(32);
        std::thread::spawn(move || {
            let mut bytes = [0u8; 8192];
            while let Ok(length) = output.read(&mut bytes) {
                if length == 0 || sender.send(bytes[..length].to_vec()).is_err() {
                    break;
                }
            }
        });
        let mut text = String::new();
        let mut trusted = false;
        let deadline = Instant::now() + RENEWAL_TIMEOUT;
        while Instant::now() < deadline {
            if self.updated(target)? {
                return Ok(());
            }
            if let Ok(bytes) = receiver.recv_timeout(Duration::from_millis(200)) {
                text.push_str(&String::from_utf8_lossy(&bytes));
                if text.len() > 128 * 1024 {
                    text.clear();
                }
                let cleaned = strip_ansi(&text);
                let compact: String = cleaned
                    .chars()
                    .filter(|character| !character.is_whitespace())
                    .collect();
                if compact.contains("Pleaserun/login") || compact.contains("/logintoauthenticate") {
                    return Err(failure(PartnerClientApiStatus::LocalLoginCliSignInRequired));
                }
                let directory: String = workspace
                    .to_string_lossy()
                    .chars()
                    .filter(|character| !character.is_whitespace())
                    .collect();
                let (compact_cmp, directory_cmp) = if cfg!(windows) {
                    (compact.to_ascii_lowercase(), directory.to_ascii_lowercase())
                } else {
                    (compact.clone(), directory)
                };
                // Trust applies only to the empty Partner-owned renewal directory; no user prompt is submitted.
                if !trusted
                    && compact.contains("Accessingworkspace:")
                    && compact_cmp.contains(&directory_cmp)
                    && compact.contains("Yes,Itrustthisfolder")
                {
                    let no_before_yes = compact
                        .find("No,exit")
                        .zip(compact.find("Yes,Itrustthisfolder"))
                        .is_some_and(|(no_pos, yes_pos)| no_pos < yes_pos);
                    if no_before_yes {
                        input
                            .write_all(b"\x1b[B")
                            .and_then(|_| input.flush())
                            .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?;
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    input
                        .write_all(b"\r")
                        .and_then(|_| input.flush())
                        .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?;
                    trusted = true;
                }
            }
            if child
                .0
                .as_mut()
                .expect("renewal child remains owned until scope exit")
                .try_wait()
                .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?
                .is_some()
            {
                break;
            }
        }
        if self.updated(target)? {
            Ok(())
        } else {
            Err(failure(PartnerClientApiStatus::LocalLoginRenewalUnchanged))
        }
    }

    fn require_claude_subscription(
        &self,
        binary: &Path,
        workspace: &Path,
    ) -> PartnerClientResult<()> {
        let mut command = Command::new(binary);
        command
            .args([
                "--safe-mode",
                "--setting-sources",
                "local",
                "auth",
                "status",
                "--json",
            ])
            .current_dir(workspace)
            .env("HOME", &self.reader.home)
            .env("NO_BROWSER", "1")
            .env("DISABLE_AUTOUPDATER", "1")
            .env("DISABLE_TELEMETRY", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(path) = extended_path(binary) {
            command.env("PATH", path);
        }
        #[cfg(unix)]
        command.env("BROWSER", "/usr/bin/true");
        if self.reader.claude_custom {
            command.env("CLAUDE_CONFIG_DIR", &self.reader.claude_home);
        } else {
            command.env_remove("CLAUDE_CONFIG_DIR");
        }
        for key in CREDENTIAL_OVERRIDE_KEYS {
            command.env_remove(key);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.env("USERPROFILE", &self.reader.home);
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = ChildGuard(command.spawn().map_err(|error| {
            tracing::warn!(%error, binary = %binary.display(), "Failed to spawn Claude CLI auth status check");
            failure(PartnerClientApiStatus::LocalLoginRenewalFailed)
        })?);
        let mut output = child
            .0
            .stdout
            .take()
            .ok_or_else(|| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?;
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = output.by_ref().take(65536).read_to_end(&mut bytes);
            let _ = sender.send(bytes);
        });
        let bytes = receiver.recv_timeout(Duration::from_secs(15)).map_err(|_| {
            tracing::warn!(binary = %binary.display(), "Timed out waiting for Claude CLI auth status");
            failure(PartnerClientApiStatus::LocalLoginRenewalFailed)
        })?;
        let status: Value = serde_json::from_slice(&bytes).map_err(|error| {
            tracing::warn!(%error, binary = %binary.display(), "Claude CLI auth status returned non-JSON output");
            failure(PartnerClientApiStatus::LocalLoginRenewalFailed)
        })?;
        if status["apiProvider"] != "firstParty" {
            return Err(failure(
                PartnerClientApiStatus::LocalLoginNonOfficialProvider,
            ));
        }
        if status["authMethod"] != "claude.ai" {
            return Err(failure(PartnerClientApiStatus::LocalLoginApiKey));
        }
        if status["loggedIn"] != true {
            return Err(failure(PartnerClientApiStatus::LocalLoginTokenMissing));
        }
        Ok(())
    }
}

impl OfficialLocalLoginRenewal for OfficialCliRenewal {
    fn renew(&self, target: &LocalLoginRenewalTarget) -> PartnerClientResult<()> {
        if self.updated(target)? {
            return Ok(());
        }
        match target.provider {
            LocalLoginProvider::Codex => {
                let binary = find_cli("codex", &self.reader.home)
                    .ok_or_else(|| failure(PartnerClientApiStatus::LocalLoginCliUnavailable))?;
                self.codex(&binary, target)
            }
            LocalLoginProvider::Claude => {
                let binary = find_cli("claude", &self.reader.home)
                    .ok_or_else(|| failure(PartnerClientApiStatus::LocalLoginCliUnavailable))?;
                self.claude(&binary, target)
            }
            LocalLoginProvider::Antigravity => self.antigravity(target),
            LocalLoginProvider::ClaudeDesktop | LocalLoginProvider::Kiro => {
                Err(failure(PartnerClientApiStatus::LocalLoginCliUnavailable))
            }
        }
    }
}

pub(super) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

pub(super) fn strip_windows_verbatim_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        if let Some(stripped) = raw.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
    }
    path
}

fn is_windows_batch(binary: &Path) -> bool {
    #[cfg(windows)]
    {
        binary
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
    }
    #[cfg(not(windows))]
    {
        let _ = binary;
        false
    }
}

fn build_pty_command(binary: &Path, args: &[&str]) -> CommandBuilder {
    let mut command = if is_windows_batch(binary) {
        let mut cmd = CommandBuilder::new("cmd.exe");
        cmd.arg("/D");
        cmd.arg("/C");
        cmd.arg(binary);
        cmd
    } else {
        CommandBuilder::new(binary)
    };
    for arg in args {
        command.arg(arg);
    }
    command
}

fn strip_ansi(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            i += 1;
            if i >= bytes.len() {
                break;
            }
            match bytes[i] {
                b'[' => {
                    // CSI sequence: ESC [ <params/intermediates> <final byte 0x40..=0x7E>
                    i += 1;
                    while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                        i += 1;
                    }
                    if i < bytes.len() {
                        i += 1;
                    }
                }
                b']' => {
                    // OSC sequence: ESC ] ... (BEL or ESC \)
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == 0x07 {
                            i += 1;
                            break;
                        }
                        if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                }
                _ => {
                    // 2-byte ESC sequence (e.g. ESC 7, ESC 8, ESC =, ESC >)
                    i += 1;
                }
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(super) fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

#[cfg(windows)]
pub(super) fn windows_local_appdata(home: &Path) -> PathBuf {
    env_path("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData").join("Local"))
}

#[cfg(windows)]
fn windows_appdata(home: &Path) -> PathBuf {
    env_path("APPDATA").unwrap_or_else(|| home.join("AppData").join("Roaming"))
}

fn extended_path(binary: &Path) -> Option<OsString> {
    let mut entries: Vec<PathBuf> = Vec::new();
    if let Some(parent) = binary
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        entries.push(parent.to_path_buf());
    }
    #[cfg(target_os = "macos")]
    {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
            let dir = PathBuf::from(dir);
            if !entries.contains(&dir) {
                entries.push(dir);
            }
        }
    }
    if let Some(existing) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&existing) {
            if !dir.as_os_str().is_empty() && !entries.contains(&dir) {
                entries.push(dir);
            }
        }
    }
    std::env::join_paths(entries).ok()
}

pub(super) fn resolve_executable(candidate: PathBuf) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let exists = candidate.is_file()
            || fs::symlink_metadata(&candidate).is_ok_and(|metadata| !metadata.is_dir());
        if !exists {
            return None;
        }
        if candidate.is_absolute() {
            Some(candidate)
        } else {
            match std::env::current_dir() {
                Ok(cwd) => Some(cwd.join(&candidate)),
                Err(_) => Some(candidate),
            }
        }
    }
    #[cfg(not(windows))]
    {
        if !candidate.is_file() {
            return None;
        }
        let resolved = candidate.canonicalize().ok()?;
        let metadata = fs::metadata(&resolved).ok()?;
        if !metadata.is_file() {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o111 == 0 {
                return None;
            }
        }
        Some(resolved)
    }
}

#[cfg(windows)]
fn windows_appx_install_location(name: &str) -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    let quoted = format!("'{}'", name.replace('\'', "''"));
    let script = format!(
        "[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false); \
         $p = Get-AppxPackage -Name {quoted} -ErrorAction SilentlyContinue | Select-Object -First 1; \
         if ($p -and $p.InstallLocation) {{ $p.InstallLocation }}"
    );
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let trimmed = stdout.trim_start_matches('\u{feff}').trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

fn find_cli(name: &str, home: &Path) -> Option<PathBuf> {
    let mut directories: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths)
                .filter(|dir| !dir.as_os_str().is_empty())
                .collect()
        })
        .unwrap_or_default();

    #[cfg(not(windows))]
    {
        directories.push(home.join(".local/bin"));
        directories.push(home.join(".npm-global/bin"));
        if let Some(pnpm_home) = env_path("PNPM_HOME") {
            directories.push(pnpm_home);
        }
        directories.push(home.join(".local/share/pnpm"));
        if let Some(bun_install) = env_path("BUN_INSTALL") {
            directories.push(bun_install.join("bin"));
        }
        directories.push(home.join(".bun/bin"));
        if let Some(volta_home) = env_path("VOLTA_HOME") {
            directories.push(volta_home.join("bin"));
        }
        directories.push(home.join(".volta/bin"));
        directories.push(home.join(".fnm/aliases/default/bin"));
        if let Some(cargo_home) = env_path("CARGO_HOME") {
            directories.push(cargo_home.join("bin"));
        }
        directories.push(home.join(".cargo/bin"));
        directories.push(PathBuf::from("/opt/homebrew/bin"));
        directories.push(PathBuf::from("/usr/local/bin"));
        if let Ok(entries) = fs::read_dir(home.join(".nvm/versions/node")) {
            let mut versions: Vec<PathBuf> = entries
                .flatten()
                .filter(|entry| entry.file_type().is_ok_and(|ft| ft.is_dir()))
                .map(|entry| entry.path())
                .collect();
            versions.sort();
            versions.reverse();
            for version in versions {
                directories.push(version.join("bin"));
            }
        }
    }

    #[cfg(windows)]
    {
        let appdata = windows_appdata(home);
        let local_appdata = windows_local_appdata(home);
        directories.push(appdata.join("npm"));
        directories.push(home.join(".npm-global").join("bin"));
        if let Some(pnpm_home) = env_path("PNPM_HOME") {
            directories.push(pnpm_home);
        }
        directories.push(local_appdata.join("pnpm"));
        if let Some(bun_install) = env_path("BUN_INSTALL") {
            directories.push(bun_install.join("bin"));
        }
        directories.push(home.join(".bun").join("bin"));
        if let Some(volta_home) = env_path("VOLTA_HOME") {
            directories.push(volta_home.join("bin"));
        }
        directories.push(home.join(".volta").join("bin"));
        if let Some(cargo_home) = env_path("CARGO_HOME") {
            directories.push(cargo_home.join("bin"));
        }
        directories.push(home.join(".cargo").join("bin"));
        directories.push(home.join(".local").join("bin"));
        if let Some(scoop) = env_path("SCOOP") {
            directories.push(scoop.join("shims"));
        }
        directories.push(home.join("scoop").join("shims"));
        directories.push(local_appdata.join("Microsoft").join("WinGet").join("Links"));
        directories.push(local_appdata.join("Microsoft").join("WindowsApps"));
        if name == "claude" {
            directories.push(local_appdata.join("Programs").join("claude"));
        }
    }

    let primary_name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    for directory in &directories {
        if let Some(resolved) = resolve_executable(directory.join(&primary_name)) {
            return Some(resolved);
        }
    }

    if name == "codex" {
        #[cfg(target_os = "macos")]
        {
            for candidate in [
                PathBuf::from("/Applications/Codex.app/Contents/Resources/codex"),
                home.join("Applications/Codex.app/Contents/Resources/codex"),
                PathBuf::from("/Applications/ChatGPT.app/Contents/Resources/codex-cli/codex"),
                home.join("Applications/ChatGPT.app/Contents/Resources/codex-cli/codex"),
            ] {
                if let Some(resolved) = resolve_executable(candidate) {
                    return Some(resolved);
                }
            }
        }
        #[cfg(windows)]
        {
            let local_appdata = windows_local_appdata(home);
            if let Some(resolved) = find_windows_codex_desktop_bin(&local_appdata) {
                return Some(resolved);
            }
            for candidate in [
                local_appdata
                    .join("Programs")
                    .join("Codex")
                    .join("resources")
                    .join("codex.exe"),
                local_appdata
                    .join("Codex")
                    .join("resources")
                    .join("codex.exe"),
            ] {
                if let Some(resolved) = resolve_executable(candidate) {
                    return Some(resolved);
                }
            }
            if let Some(install_location) = windows_appx_install_location("OpenAI.Codex") {
                let candidate = install_location
                    .join("app")
                    .join("resources")
                    .join("codex.exe");
                if let Some(resolved) = resolve_executable(candidate) {
                    return Some(resolved);
                }
            }
        }
    }

    if name == "claude"
        && let Some(resolved) = find_claude_desktop_embedded_cli(home)
    {
        return Some(resolved);
    }

    #[cfg(windows)]
    {
        for bin_name in [format!("{name}.cmd"), format!("{name}.bat")] {
            for directory in &directories {
                if let Some(resolved) = resolve_executable(directory.join(&bin_name)) {
                    return Some(resolved);
                }
            }
        }
    }

    None
}

fn find_newest_executable(roots: &[PathBuf], file_name: &str, max_depth: usize) -> Option<PathBuf> {
    let mut stack: Vec<(PathBuf, usize)> = roots.iter().cloned().map(|root| (root, 0)).collect();
    let mut best: Option<(SystemTime, PathBuf)> = None;
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                if depth < max_depth {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            let matches_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    if cfg!(windows) {
                        name.eq_ignore_ascii_case(file_name)
                    } else {
                        name == file_name
                    }
                });
            if !matches_name {
                continue;
            }
            let Some(resolved) = resolve_executable(path) else {
                continue;
            };
            let modified = fs::metadata(&resolved)
                .and_then(|meta| meta.modified())
                .unwrap_or(UNIX_EPOCH);
            if best
                .as_ref()
                .is_none_or(|(best_time, best_path)| (modified, &resolved) > (*best_time, best_path))
            {
                best = Some((modified, resolved));
            }
        }
    }
    best.map(|(_, path)| path)
}

fn find_claude_desktop_embedded_cli(home: &Path) -> Option<PathBuf> {
    let roots: Vec<PathBuf> = super::claude_desktop::desktop_dirs(home)
        .into_iter()
        .map(|dir| dir.join("claude-code"))
        .filter(|dir| dir.is_dir())
        .collect();
    if roots.is_empty() {
        return None;
    }
    let bin_name = if cfg!(windows) { "claude.exe" } else { "claude" };
    find_newest_executable(&roots, bin_name, 2)
}

#[cfg(windows)]
fn find_windows_codex_desktop_bin(local_appdata: &Path) -> Option<PathBuf> {
    let mut roots = Vec::new();
    let direct = local_appdata.join("OpenAI").join("Codex").join("bin");
    if direct.is_dir() {
        roots.push(direct);
    }
    if let Ok(entries) = fs::read_dir(local_appdata.join("Packages")) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !name
                .get(..13)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("OpenAI.Codex_"))
            {
                continue;
            }
            let virtualized = entry
                .path()
                .join("LocalCache")
                .join("Local")
                .join("OpenAI")
                .join("Codex")
                .join("bin");
            if virtualized.is_dir() {
                roots.push(virtualized);
            }
        }
    }
    if roots.is_empty() {
        return None;
    }
    find_newest_executable(&roots, "codex.exe", 2)
}

fn send(input: &mut impl Write, message: &Value) -> PartnerClientResult<()> {
    serde_json::to_writer(&mut *input, message)
        .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))?;
    input
        .write_all(b"\n")
        .and_then(|_| input.flush())
        .map_err(|_| failure(PartnerClientApiStatus::LocalLoginRenewalFailed))
}
pub(super) fn failure(status: PartnerClientApiStatus) -> PartnerClientError {
    PartnerClientError::new(status, "Official CLI renewal did not complete")
}
pub(super) struct ChildGuard(pub(super) Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}
struct PtyChildGuard(Option<Box<dyn portable_pty::Child + Send + Sync>>);
impl Drop for PtyChildGuard {
    fn drop(&mut self) {
        let Some(mut child) = self.0.take() else {
            return;
        };
        if child.try_wait().ok().flatten().is_none() {
            let _ = child.kill();
        }
        // PTY shutdown can wait for master handles held by this scope. Reap
        // separately so returning can close those handles instead of deadlocking.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}
