use crate::domain::agent_launch::{
    Agent, LaunchStatus, Launched, claude_desktop_files, claude_desktop_profile_id,
    configuration as configuration_bytes,
};
use crate::domain::tool_config::{Error, ErrorCode, Result, Source};
use crate::infrastructure::tool_config::{private_permissions, read_private_file, replace_file};
use crate::ports::agent_launch::AgentLauncher;
use std::fs;
#[cfg(target_os = "macos")]
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

pub(crate) struct NativeAgentLauncher {
    app: AppHandle,
    root: PathBuf,
    home: PathBuf,
}

enum ProgramSource {
    Saved,
    Discovered,
    Picked,
}

enum ProgramLookup {
    Found {
        path: PathBuf,
        source: ProgramSource,
    },
    NotInstalled,
    Cancelled,
}

impl NativeAgentLauncher {
    pub(crate) fn new(app: AppHandle, root: PathBuf, home: PathBuf) -> Self {
        Self { app, root, home }
    }

    fn program_selection_path(&self, agent: Agent) -> PathBuf {
        self.root.join(agent.id()).join("program.json")
    }

    fn save_program(&self, agent: Agent, program: &Path) -> Result<()> {
        let selection = self.program_selection_path(agent);
        private_directory(selection.parent().expect("program directory"))?;
        let bytes = serde_json::to_vec(program).map_err(|error| at(&selection, error))?;
        replace_file(&selection, Some(&bytes))
    }

    fn program(
        &self,
        agent: Agent,
        title: &str,
        pick_if_missing: bool,
        force_pick: bool,
    ) -> Result<ProgramLookup> {
        if !force_pick {
            let selection = self.program_selection_path(agent);
            if let Some(bytes) = read_private_file(&selection)? {
                let saved: PathBuf =
                    serde_json::from_slice(&bytes).map_err(|error| at(&selection, error))?;
                if let Ok(program) = executable(saved) {
                    return Ok(ProgramLookup::Found {
                        path: program,
                        source: ProgramSource::Saved,
                    });
                }
            }
            if let Some(program) = installed_program(agent, &self.home) {
                return Ok(ProgramLookup::Found {
                    path: program,
                    source: ProgramSource::Discovered,
                });
            }
            if !pick_if_missing {
                return Ok(ProgramLookup::NotInstalled);
            }
        }
        let Some(file) = self
            .app
            .dialog()
            .file()
            .set_title(title)
            .blocking_pick_file()
        else {
            return Ok(ProgramLookup::Cancelled);
        };
        let program = file
            .into_path()
            .map_err(|error| Error::new(ErrorCode::Io).with_source(error))?;
        let program = executable(program)?;
        Ok(ProgramLookup::Found {
            path: program,
            source: ProgramSource::Picked,
        })
    }

    #[cfg(windows)]
    fn windows_msix_key_root(&self, key_id: &str) -> Result<PathBuf> {
        if !is_safe_path_segment(key_id) {
            return Err(Error::new(ErrorCode::InvalidConfig));
        }
        // Keep isolated MSIX data outside %LOCALAPPDATA% / %APPDATA% so Windows
        // FileSystemWriteVirtualization does not redirect writes.
        let base = self.home.join(".primerouter");
        private_directory(&base)?;
        let launchers = base.join("agent-launchers");
        private_directory(&launchers)?;
        let profiles = launchers.join("profiles");
        private_directory(&profiles)?;
        let key_root = profiles.join(key_id);
        private_directory(&key_root)?;
        Ok(key_root)
    }

    fn profile_key_root(&self, key_id: &str, msix_safe: bool) -> Result<PathBuf> {
        if !is_safe_path_segment(key_id) {
            return Err(Error::new(ErrorCode::InvalidConfig));
        }
        #[cfg(windows)]
        if msix_safe {
            return self.windows_msix_key_root(key_id);
        }
        #[cfg(not(windows))]
        let _ = msix_safe;
        let profiles = self.root.join("profiles");
        private_directory(&profiles)?;
        let key_root = profiles.join(key_id);
        private_directory(&key_root)?;
        Ok(key_root)
    }

    fn prepare_claude_desktop(&self, program: &Path, source: &Source) -> Result<Command> {
        let key_root = self.profile_key_root(&source.key_id, true)?;
        #[cfg(windows)]
        let (isolated_root, user_data_dir, claude_config_dir) = {
            let isolated_root = key_root.join(Agent::ClaudeDesktop.id());
            private_directory(&isolated_root)?;
            // Pre-creating <isolated_root>\Claude-3p prevents legacy %APPDATA%\Claude-3p migration.
            let user_data_dir = isolated_root.join("Claude-3p");
            private_directory(&user_data_dir)?;
            let claude_config_dir = isolated_root.join("claude-config");
            private_directory(&claude_config_dir)?;
            (Some(isolated_root), user_data_dir, claude_config_dir)
        };
        #[cfg(not(windows))]
        let (isolated_root, user_data_dir, claude_config_dir): (
            Option<PathBuf>,
            PathBuf,
            PathBuf,
        ) = {
            // Suffix `-3p` is required on macOS so Claude Desktop's userData resolver stays inside it.
            let user_data_dir = key_root.join("claude-desktop-3p");
            private_directory(&user_data_dir)?;
            let claude_config_dir = key_root.join("claude-desktop-config");
            private_directory(&claude_config_dir)?;
            (None, user_data_dir, claude_config_dir)
        };

        let config_library = user_data_dir.join("configLibrary");
        private_directory(&config_library)?;
        let desktop_config_path = user_data_dir.join("claude_desktop_config.json");
        let meta_path = config_library.join("_meta.json");
        let profile_id = claude_desktop_profile_id(source);
        let profile_path = config_library.join(format!("{profile_id}.json"));

        let existing_desktop_config = read_private_file(&desktop_config_path)?;
        let existing_meta = read_private_file(&meta_path)?;
        let existing_profile = read_private_file(&profile_path)?;
        let rendered = claude_desktop_files(
            source,
            existing_desktop_config.as_deref(),
            existing_meta.as_deref(),
            existing_profile.as_deref(),
        )?;
        debug_assert_eq!(rendered.profile_id, profile_id);
        replace_file(&desktop_config_path, Some(&rendered.desktop_config))?;
        replace_file(&meta_path, Some(&rendered.meta))?;
        replace_file(&profile_path, Some(&rendered.profile))?;

        let mut command = Command::new(program);
        for name in CLAUDE_CONNECTION_ENV {
            command.env_remove(name);
        }
        let no_proxy = loopback_no_proxy_value();
        command
            .env_remove("CLAUDE_USER_DATA_DIR")
            .env("CLAUDE_CONFIG_DIR", &claude_config_dir)
            .env("NO_PROXY", &no_proxy)
            .env("no_proxy", &no_proxy)
            .arg(format!("--user-data-dir={}", user_data_dir.display()));
        if let Some(local_appdata) = isolated_root {
            command.env("LOCALAPPDATA", local_appdata);
        }
        Ok(command)
    }
}

impl AgentLauncher for NativeAgentLauncher {
    fn launch(
        &self,
        agent: Agent,
        source: &Source,
        codex_model_catalog_json: Option<&str>,
        program_title: &str,
        pick_if_missing: bool,
        force_pick: bool,
    ) -> Result<Option<Launched>> {
        private_directory(&self.root)?;
        let (program, program_source) =
            match self.program(agent, program_title, pick_if_missing, force_pick)? {
                ProgramLookup::Found { path, source } => (path, source),
                ProgramLookup::NotInstalled => {
                    return Ok(Some(Launched {
                        agent,
                        status: LaunchStatus::NotInstalled,
                    }));
                }
                ProgramLookup::Cancelled => return Ok(None),
            };
        let spawn_result = if matches!(agent, Agent::ClaudeDesktop) {
            let command = self.prepare_claude_desktop(&program, source)?;
            spawn(command, &program)
        } else {
            let key_root = self.profile_key_root(
                &source.key_id,
                matches!(agent, Agent::CodexApp | Agent::CodexCli),
            )?;
            let profile = key_root.join(agent.id());
            private_directory(&profile)?;
            let managed_catalog_path = if matches!(agent, Agent::CodexApp | Agent::CodexCli) {
                let catalog_json = codex_model_catalog_json
                    .ok_or_else(|| Error::new(ErrorCode::SourceUnavailable))?;
                let catalog_path = profile.join(
                    crate::domain::tool_config::render::CODEX_MODEL_CATALOG_FILENAME,
                );
                // Write the model catalog file before config.toml so Codex never reads a missing path.
                replace_file(&catalog_path, Some(catalog_json.as_bytes()))?;
                Some(catalog_path.to_string_lossy().into_owned())
            } else {
                None
            };
            let configuration = profile.join(match agent {
                Agent::ClaudeCode => "settings.json",
                Agent::CodexApp | Agent::CodexCli => "config.toml",
                Agent::ClaudeDesktop => unreachable!(),
            });
            let original = read_private_file(&configuration)?;
            let rendered = configuration_bytes(
                agent,
                source,
                original.as_deref(),
                &profile,
                managed_catalog_path.as_deref(),
            )?;
            replace_file(&configuration, Some(&rendered))?;
            match agent {
                Agent::ClaudeCode => launch_claude(&program, &profile, &configuration),
                Agent::CodexApp => launch_codex(&program, &profile),
                Agent::CodexCli => launch_codex_cli(&program, &profile),
                Agent::ClaudeDesktop => unreachable!(),
            }
        };
        if let Err(error) = spawn_result {
            if matches!(program_source, ProgramSource::Saved) {
                let _ = replace_file(&self.program_selection_path(agent), None);
            }
            return Err(error);
        }
        if matches!(program_source, ProgramSource::Picked) {
            self.save_program(agent, &program)?;
        }
        Ok(Some(Launched {
            agent,
            status: LaunchStatus::Launched,
        }))
    }
}

fn private_directory(path: &Path) -> Result<()> {
    fs::create_dir_all(path).map_err(|error| at(path, error))?;
    private_permissions(path, true)
}

fn at(path: &Path, error: impl std::error::Error + Send + Sync + 'static) -> Error {
    Error::at(ErrorCode::Io, &path.to_string_lossy()).with_source(error)
}

fn program_exists(path: &Path) -> bool {
    if path.is_file() {
        return true;
    }
    #[cfg(windows)]
    {
        // MSIX App Execution Aliases (IO_REPARSE_TAG_APPEXECLINK) can fail
        // `fs::metadata` while `fs::symlink_metadata` reports a non-directory entry.
        return fs::symlink_metadata(path).is_ok_and(|metadata| !metadata.is_dir());
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
const CREATE_NEW_CONSOLE: u32 = 0x00000010;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[cfg(windows)]
fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

#[cfg(windows)]
fn windows_local_appdata(home: &Path) -> PathBuf {
    env_path("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData").join("Local"))
}

#[cfg(windows)]
fn windows_appdata(home: &Path) -> PathBuf {
    env_path("APPDATA").unwrap_or_else(|| home.join("AppData").join("Roaming"))
}

#[cfg(windows)]
fn windows_apps_package_aliases(
    windows_apps: &Path,
    family_prefix: &str,
    aliases: &[&str],
) -> Vec<PathBuf> {
    let prefix = family_prefix.to_ascii_lowercase();
    let Ok(entries) = fs::read_dir(windows_apps) else {
        return Vec::new();
    };
    let mut package_dirs: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.to_ascii_lowercase().starts_with(&prefix)
                && entry.file_type().is_ok_and(|file_type| file_type.is_dir())
            {
                Some(entry.path())
            } else {
                None
            }
        })
        .collect();
    package_dirs.sort();
    let mut candidates = Vec::new();
    for dir in package_dirs {
        for alias in aliases {
            candidates.push(dir.join(alias));
        }
    }
    candidates
}

#[cfg(windows)]
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WindowsAppxPackage {
    install_location: Option<String>,
    package_family_name: Option<String>,
}

#[cfg(windows)]
fn windows_appx_package(name: &str) -> Option<WindowsAppxPackage> {
    use std::os::windows::process::CommandExt;
    let script = format!(
        "[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false); \
         $p = Get-AppxPackage -Name {} -ErrorAction SilentlyContinue | Select-Object -First 1; \
         if ($p) {{ @{{ installLocation = $p.InstallLocation; packageFamilyName = $p.PackageFamilyName }} | ConvertTo-Json -Compress }}",
        powershell_quote(name),
    );
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let trimmed = stdout.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return None;
    }
    serde_json::from_str(trimmed).ok()
}

#[cfg(windows)]
fn windows_codex_app_appx_candidates(local_appdata: &Path) -> Vec<PathBuf> {
    let Some(package) = windows_appx_package("OpenAI.Codex") else {
        return Vec::new();
    };
    let windows_apps = local_appdata.join("Microsoft").join("WindowsApps");
    let mut candidates = Vec::new();
    if let Some(family) = package
        .package_family_name
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        let package_aliases = windows_apps.join(family);
        candidates.push(package_aliases.join("codex-desktop.exe"));
        candidates.push(package_aliases.join("chatgpt-desktop.exe"));
        candidates.push(package_aliases.join("ChatGPT.exe"));
    }
    candidates.push(windows_apps.join("chatgpt-desktop.exe"));
    if let Some(install_location) = package
        .install_location
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        let root = PathBuf::from(install_location);
        candidates.push(root.join("app").join("Codex.exe"));
        candidates.push(root.join("app").join("ChatGPT.exe"));
    }
    candidates
}

#[cfg(windows)]
fn windows_claude_desktop_appx_candidates(local_appdata: &Path) -> Vec<PathBuf> {
    let Some(package) = windows_appx_package("Claude*") else {
        return Vec::new();
    };
    let windows_apps = local_appdata.join("Microsoft").join("WindowsApps");
    let mut candidates = Vec::new();
    if let Some(family) = package
        .package_family_name
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        candidates.push(windows_apps.join(family).join("claude-desktop.exe"));
    }
    if let Some(install_location) = package
        .install_location
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        candidates.push(PathBuf::from(install_location).join("app").join("Claude.exe"));
    }
    candidates
}

#[cfg(windows)]
fn push_windows_cli_pair(candidates: &mut Vec<PathBuf>, dir: PathBuf, bin_stem: &str) {
    candidates.push(dir.join(format!("{bin_stem}.exe")));
    candidates.push(dir.join(format!("{bin_stem}.cmd")));
}

#[cfg(windows)]
fn push_windows_cli_candidates(home: &Path, bin_stem: &str, candidates: &mut Vec<PathBuf>) {
    let appdata = windows_appdata(home);
    let local_appdata = windows_local_appdata(home);

    push_windows_cli_pair(candidates, appdata.join("npm"), bin_stem);
    push_windows_cli_pair(candidates, home.join(".npm-global").join("bin"), bin_stem);

    if let Some(pnpm_home) = env_path("PNPM_HOME") {
        push_windows_cli_pair(candidates, pnpm_home, bin_stem);
    }
    push_windows_cli_pair(candidates, local_appdata.join("pnpm"), bin_stem);

    if let Some(bun_install) = env_path("BUN_INSTALL") {
        push_windows_cli_pair(candidates, bun_install.join("bin"), bin_stem);
    }
    push_windows_cli_pair(candidates, home.join(".bun").join("bin"), bin_stem);

    if let Some(volta_home) = env_path("VOLTA_HOME") {
        push_windows_cli_pair(candidates, volta_home.join("bin"), bin_stem);
    }
    push_windows_cli_pair(candidates, home.join(".volta").join("bin"), bin_stem);

    if let Some(cargo_home) = env_path("CARGO_HOME") {
        push_windows_cli_pair(candidates, cargo_home.join("bin"), bin_stem);
    }
    push_windows_cli_pair(candidates, home.join(".cargo").join("bin"), bin_stem);

    push_windows_cli_pair(candidates, home.join(".local").join("bin"), bin_stem);
    push_windows_cli_pair(
        candidates,
        local_appdata.join("Programs").join(bin_stem),
        bin_stem,
    );

    if let Some(scoop) = env_path("SCOOP") {
        push_windows_cli_pair(candidates, scoop.join("shims"), bin_stem);
    }
    push_windows_cli_pair(candidates, home.join("scoop").join("shims"), bin_stem);

    push_windows_cli_pair(
        candidates,
        local_appdata.join("Microsoft").join("WinGet").join("Links"),
        bin_stem,
    );
    push_windows_cli_pair(
        candidates,
        local_appdata.join("Microsoft").join("WindowsApps"),
        bin_stem,
    );
}

#[cfg(windows)]
fn windows_appx_fallback_candidates(agent: Agent, home: &Path) -> Vec<PathBuf> {
    let local_appdata = windows_local_appdata(home);
    match agent {
        Agent::CodexApp => windows_codex_app_appx_candidates(&local_appdata),
        Agent::CodexCli => windows_appx_package("OpenAI.Codex")
            .and_then(|package| package.install_location)
            .filter(|value| !value.is_empty())
            .map(|install_location| {
                vec![
                    PathBuf::from(install_location)
                        .join("app")
                        .join("resources")
                        .join("codex.exe"),
                ]
            })
            .unwrap_or_default(),
        Agent::ClaudeDesktop => windows_claude_desktop_appx_candidates(&local_appdata),
        Agent::ClaudeCode => Vec::new(),
    }
}

#[cfg(not(windows))]
fn push_unix_cli_candidates(home: &Path, bin_name: &str, candidates: &mut Vec<PathBuf>) {
    candidates.push(home.join(".npm-global/bin").join(bin_name));
    candidates.push(home.join(".local/bin").join(bin_name));
    candidates.push(home.join(".volta/bin").join(bin_name));
    candidates.push(home.join(".fnm/aliases/default/bin").join(bin_name));
    candidates.push(home.join(".local/share/pnpm").join(bin_name));
    candidates.push(home.join(".bun/bin").join(bin_name));
    #[cfg(target_os = "macos")]
    {
        candidates.push(PathBuf::from("/opt/homebrew/bin").join(bin_name));
        candidates.push(PathBuf::from("/usr/local/bin").join(bin_name));
    }
    let nvm_versions = home.join(".nvm/versions/node");
    if let Ok(entries) = fs::read_dir(&nvm_versions) {
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|ft| ft.is_dir()))
            .map(|entry| entry.path())
            .collect();
        dirs.sort();
        dirs.reverse();
        for dir in dirs {
            candidates.push(dir.join("bin").join(bin_name));
        }
    }
}

fn installed_program(agent: Agent, home: &Path) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    match agent {
        Agent::ClaudeCode => {
            #[cfg(not(windows))]
            push_unix_cli_candidates(home, "claude", &mut candidates);
            #[cfg(windows)]
            push_windows_cli_candidates(home, "claude", &mut candidates);
        }
        Agent::ClaudeDesktop => {
            #[cfg(target_os = "macos")]
            for root in [PathBuf::from("/Applications"), home.join("Applications")] {
                candidates.push(root.join("Claude.app/Contents/MacOS/Claude"));
            }
            #[cfg(windows)]
            {
                let local_appdata = windows_local_appdata(home);
                candidates.push(
                    local_appdata
                        .join("Microsoft")
                        .join("WindowsApps")
                        .join("claude-desktop.exe"),
                );
                candidates.push(local_appdata.join("AnthropicClaude").join("claude.exe"));
            }
        }
        Agent::CodexApp => {
            #[cfg(target_os = "macos")]
            for root in [PathBuf::from("/Applications"), home.join("Applications")] {
                candidates.push(root.join("Codex.app/Contents/MacOS/Codex"));
                // Only the ChatGPT distribution that embeds Codex is a Codex App.
                if root
                    .join("ChatGPT.app/Contents/Resources/codex-cli")
                    .is_dir()
                {
                    candidates.push(root.join("ChatGPT.app/Contents/MacOS/ChatGPT"));
                }
            }
            #[cfg(windows)]
            {
                let local_appdata = windows_local_appdata(home);
                let windows_apps = local_appdata.join("Microsoft").join("WindowsApps");
                // Package-scoped OpenAI.Codex_* aliases disambiguate Codex App from
                // regular ChatGPT Desktop and avoid matching a CLI `codex.exe` alias.
                candidates.extend(windows_apps_package_aliases(
                    &windows_apps,
                    "OpenAI.Codex_",
                    &["codex-desktop.exe", "chatgpt-desktop.exe", "ChatGPT.exe"],
                ));
                candidates.push(windows_apps.join("codex-desktop.exe"));
                candidates.push(local_appdata.join("Programs").join("Codex").join("Codex.exe"));
                candidates.push(local_appdata.join("Codex").join("Codex.exe"));
            }
        }
        Agent::CodexCli => {
            #[cfg(not(windows))]
            push_unix_cli_candidates(home, "codex", &mut candidates);
            #[cfg(windows)]
            push_windows_cli_candidates(home, "codex", &mut candidates);
        }
    }
    let names: &[&str] = match agent {
        #[cfg(windows)]
        Agent::ClaudeCode => &["claude.exe", "claude.cmd", "claude.bat"],
        #[cfg(not(windows))]
        Agent::ClaudeCode => &["claude"],
        #[cfg(windows)]
        Agent::CodexCli => &["codex.exe", "codex.cmd", "codex.bat"],
        #[cfg(not(windows))]
        Agent::CodexCli => &["codex"],
        // `codex` / `claude` on PATH can be the CLI, not the desktop app.
        Agent::CodexApp | Agent::ClaudeDesktop => &[],
    };
    if !names.is_empty()
        && let Some(path) = std::env::var_os("PATH")
    {
        for directory in std::env::split_paths(&path)
            .filter(|directory| !directory.as_os_str().is_empty())
        {
            candidates.extend(names.iter().map(|name| directory.join(name)));
        }
    }
    if let Some(program) = candidates.into_iter().find(|path| program_exists(path)) {
        return Some(program);
    }
    #[cfg(windows)]
    {
        windows_appx_fallback_candidates(agent, home)
            .into_iter()
            .find(|path| program_exists(path))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn invalid_program(path: &Path) -> Error {
    Error::at(ErrorCode::InvalidConfig, &path.to_string_lossy())
}

#[cfg(target_os = "macos")]
fn resolve_macos_bundle(path: PathBuf) -> Result<PathBuf> {
    if !path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("app"))
        || !path.is_dir()
    {
        return Ok(path);
    }
    let info = path.join("Contents/Info.plist");
    if !info.is_file() {
        return Err(invalid_program(&path));
    }
    let output = Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleExecutable", "raw", "-o", "-"])
        .arg(&info)
        .output()
        .map_err(|error| at(&info, error))?;
    if !output.status.success() {
        return Err(invalid_program(&info).with_source(io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )));
    }
    let name = String::from_utf8(output.stdout)
        .map_err(|error| invalid_program(&info).with_source(error))?;
    let name = name.trim();
    if name.is_empty() {
        return Err(invalid_program(&info));
    }
    Ok(path.join("Contents/MacOS").join(name))
}

#[cfg(unix)]
fn executable(path: PathBuf) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    #[cfg(target_os = "macos")]
    let path = resolve_macos_bundle(path)?;
    let metadata =
        fs::metadata(&path).map_err(|error| invalid_program(&path).with_source(error))?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        return Err(invalid_program(&path));
    }
    Ok(path)
}

#[cfg(windows)]
fn executable(path: PathBuf) -> Result<PathBuf> {
    if path.is_dir() || !program_exists(&path) {
        return Err(invalid_program(&path));
    }
    // Reject `.lnk` shortcuts and non-executable files; MSIX App Execution Aliases
    // end in `.exe` and are accepted via `program_exists`.
    let executable_ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("exe")
                || ext.eq_ignore_ascii_case("cmd")
                || ext.eq_ignore_ascii_case("bat")
                || ext.eq_ignore_ascii_case("com")
        });
    if !executable_ext {
        return Err(invalid_program(&path));
    }
    Ok(path)
}

const CODEX_CONNECTION_ENV: &[&str] = &[
    "OPENAI_API_KEY",
    "OPENAI_BASE_URL",
    "CODEX_APP_SERVER_OPENAI_BASE_URL",
    "CODEX_APP_SERVER_CHATGPT_BASE_URL",
];

pub(crate) fn codex_profile_config_paths(launchers_root: &Path, home: &Path) -> Vec<PathBuf> {
    let mut profile_roots = Vec::new();
    #[cfg(windows)]
    {
        profile_roots.push(home.join(".primerouter").join("agent-launchers").join("profiles"));
    }
    #[cfg(not(windows))]
    let _ = home;
    profile_roots.push(launchers_root.join("profiles"));

    let mut configs = Vec::new();
    for root in profile_roots {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !entry.file_type().is_ok_and(|file_type| file_type.is_dir()) {
                continue;
            }
            for agent in [Agent::CodexApp, Agent::CodexCli] {
                let config = path.join(agent.id()).join("config.toml");
                if config.is_file() && !configs.contains(&config) {
                    configs.push(config);
                }
            }
        }
    }
    configs
}

fn loopback_no_proxy_value() -> String {
    let existing = std::env::var("NO_PROXY")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            std::env::var("no_proxy")
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .unwrap_or_default();
    let mut entries: Vec<String> = existing
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect();
    for host in ["127.0.0.1", "localhost", "::1"] {
        if !entries
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(host))
        {
            entries.push(host.to_owned());
        }
    }
    entries.join(",")
}

fn launch_codex(program: &Path, profile: &Path) -> Result<()> {
    let desktop = profile.join("desktop");
    let sqlite = profile.join("sqlite");
    private_directory(&desktop)?;
    private_directory(&sqlite)?;
    let mut command = Command::new(program);
    for name in CODEX_CONNECTION_ENV {
        command.env_remove(name);
    }
    let no_proxy = loopback_no_proxy_value();
    command
        .env("CODEX_HOME", profile)
        .env("CODEX_SQLITE_HOME", sqlite)
        .env("CODEX_ELECTRON_USER_DATA_PATH", &desktop)
        .env("CODEX_APP_SERVER_FORCE_CLI", "1")
        .env("NO_PROXY", &no_proxy)
        .env("no_proxy", &no_proxy)
        .arg(format!("--user-data-dir={}", desktop.display()));
    spawn(command, program)
}

#[cfg(unix)]
fn unix_script_path_prefix(program: &Path) -> String {
    let mut parts = Vec::new();
    if let Some(parent) = program.parent().filter(|p| !p.as_os_str().is_empty()) {
        parts.push(parent.to_string_lossy().into_owned());
    }
    #[cfg(target_os = "macos")]
    {
        parts.push("/opt/homebrew/bin".into());
        parts.push("/usr/local/bin".into());
    }
    parts.join(":")
}

#[cfg(unix)]
fn launch_codex_cli(program: &Path, profile: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let sqlite = profile.join("sqlite");
    private_directory(&sqlite)?;
    let script = profile.join(format!("launch-{}.command", uuid::Uuid::now_v7()));
    let path_prefix = unix_script_path_prefix(program);
    let path_export = if path_prefix.is_empty() {
        String::new()
    } else {
        format!("export PATH={}:\"$PATH\"\n", shell_quote(&path_prefix))
    };
    let no_proxy = loopback_no_proxy_value();
    let contents = format!(
        "#!/bin/sh\nset -e\ntrap 'rm -- \"$0\"' EXIT\n{path_export}unset {}\nexport CODEX_HOME={}\nexport CODEX_SQLITE_HOME={}\nexport NO_PROXY={}\nexport no_proxy={}\n{}\n",
        CODEX_CONNECTION_ENV.join(" "),
        shell_quote(&profile.to_string_lossy()),
        shell_quote(&sqlite.to_string_lossy()),
        shell_quote(&no_proxy),
        shell_quote(&no_proxy),
        shell_quote(&program.to_string_lossy()),
    );
    replace_file(&script, Some(contents.as_bytes()))?;
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700))
        .map_err(|error| at(&script, error))?;
    #[cfg(target_os = "macos")]
    let command = {
        let mut command = Command::new("/usr/bin/open");
        command.args(["-a", "Terminal"]).arg(&script);
        command
    };
    #[cfg(not(target_os = "macos"))]
    let command = {
        let mut command = Command::new("x-terminal-emulator");
        command.arg("-e").arg(&script);
        command
    };
    spawn(command, program)
}

#[cfg(windows)]
fn launch_codex_cli(program: &Path, profile: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    let sqlite = profile.join("sqlite");
    private_directory(&sqlite)?;
    let mut contents = String::from("$ErrorActionPreference = 'Stop'\r\n");
    for name in CODEX_CONNECTION_ENV {
        contents.push_str(&format!(
            "[Environment]::SetEnvironmentVariable('{name}', $null, 'Process')\r\n"
        ));
    }
    let no_proxy = loopback_no_proxy_value();
    contents.push_str(&format!(
        "$env:CODEX_HOME = {}\r\n$env:CODEX_SQLITE_HOME = {}\r\n$env:NO_PROXY = {}\r\n$env:no_proxy = {}\r\n& {}\r\n",
        powershell_quote(&profile.to_string_lossy()),
        powershell_quote(&sqlite.to_string_lossy()),
        powershell_quote(&no_proxy),
        powershell_quote(&no_proxy),
        powershell_quote(&program.to_string_lossy()),
    ));
    let mut command = Command::new("powershell.exe");
    command
        .args(["-NoProfile", "-NoExit", "-Command"])
        .arg(contents)
        .creation_flags(CREATE_NEW_CONSOLE);
    spawn(command, program)
}

// These select a different backend or credential before the gateway settings.
// Clear them only in the new terminal session, never in the owner's shell/files.
const CLAUDE_CONNECTION_ENV: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_UNIX_SOCKET",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_ANTHROPIC_AWS",
    "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
    "CLAUDE_CODE_USE_MANTLE",
    "CLAUDE_CODE_USE_GATEWAY",
];

#[cfg(unix)]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(unix)]
fn launch_claude(program: &Path, profile: &Path, settings: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let script = profile.join(format!("launch-{}.command", uuid::Uuid::now_v7()));
    let path_prefix = unix_script_path_prefix(program);
    let path_export = if path_prefix.is_empty() {
        String::new()
    } else {
        format!("export PATH={}:\"$PATH\"\n", shell_quote(&path_prefix))
    };
    let no_proxy = loopback_no_proxy_value();
    let contents = format!(
        "#!/bin/sh\nset -e\ntrap 'rm -- \"$0\"' EXIT\n{path_export}unset {}\nexport CLAUDE_CONFIG_DIR={}\nexport NO_PROXY={}\nexport no_proxy={}\n{} --settings {}\n",
        CLAUDE_CONNECTION_ENV.join(" "),
        shell_quote(&profile.to_string_lossy()),
        shell_quote(&no_proxy),
        shell_quote(&no_proxy),
        shell_quote(&program.to_string_lossy()),
        shell_quote(&settings.to_string_lossy()),
    );
    replace_file(&script, Some(contents.as_bytes()))?;
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700))
        .map_err(|error| at(&script, error))?;
    #[cfg(target_os = "macos")]
    let command = {
        let mut command = Command::new("/usr/bin/open");
        command.args(["-a", "Terminal"]).arg(&script);
        command
    };
    #[cfg(not(target_os = "macos"))]
    let command = {
        let mut command = Command::new("x-terminal-emulator");
        command.arg("-e").arg(&script);
        command
    };
    spawn(command, program)
}

#[cfg(windows)]
fn powershell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

#[cfg(windows)]
fn launch_claude(program: &Path, profile: &Path, settings: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    let mut contents = String::from("$ErrorActionPreference = 'Stop'\r\n");
    for name in CLAUDE_CONNECTION_ENV {
        contents.push_str(&format!(
            "[Environment]::SetEnvironmentVariable('{name}', $null, 'Process')\r\n"
        ));
    }
    let no_proxy = loopback_no_proxy_value();
    contents.push_str(&format!(
        "$env:CLAUDE_CONFIG_DIR = {}\r\n$env:NO_PROXY = {}\r\n$env:no_proxy = {}\r\n& {} --settings {}\r\n",
        powershell_quote(&profile.to_string_lossy()),
        powershell_quote(&no_proxy),
        powershell_quote(&no_proxy),
        powershell_quote(&program.to_string_lossy()),
        powershell_quote(&settings.to_string_lossy()),
    ));
    let mut command = Command::new("powershell.exe");
    command
        .args(["-NoProfile", "-NoExit", "-Command"])
        .arg(contents)
        .creation_flags(CREATE_NEW_CONSOLE);
    spawn(command, program)
}

fn is_safe_path_segment(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn spawn(mut command: Command, program: &Path) -> Result<()> {
    let mut child = command.spawn().map_err(|error| at(program, error))?;
    let program = program.to_path_buf();
    std::thread::Builder::new()
        .name("agent-launch".into())
        .spawn(move || match child.wait() {
            Ok(status) if status.success() => {}
            Ok(status) => tracing::warn!(program = %program.display(), %status, "Agent launcher exited with non-zero status"),
            Err(error) => tracing::warn!(program = %program.display(), %error, "Agent launcher failed"),
        })
        .map_err(|error| Error::new(ErrorCode::Io).with_source(error))?;
    Ok(())
}
