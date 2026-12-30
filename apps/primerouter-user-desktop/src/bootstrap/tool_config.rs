use crate::application::agent_launch::AgentLaunchService;
use crate::application::tool_config::ToolConfigService;
use crate::domain::tool_config::{Document, Tool};
use crate::infrastructure::agent_launch::NativeAgentLauncher;
use crate::infrastructure::tool_config::{NativeConfigFiles, NativeSource};
use primerouter_desktop_shell::error::DesktopShellError;
use primerouter_user_client::bootstrap::DesktopUserClientServer;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{Manager, ipc::CapabilityBuilder};

pub(super) fn install(
    app: &tauri::AppHandle,
    server: Arc<DesktopUserClientServer>,
    data_dir: &Path,
) -> Result<(), DesktopShellError> {
    let home = home()?;
    let mut paths = BTreeMap::new();
    paths.insert(
        (Tool::Codex, Document::Primary),
        root("CODEX_HOME", &home.join(".codex")).join("config.toml"),
    );
    paths.insert(
        (Tool::Claude, Document::Primary),
        root("CLAUDE_CONFIG_DIR", &home.join(".claude")).join("settings.json"),
    );
    let claude_connections = paths[&(Tool::Claude, Document::Primary)]
        .with_file_name(format!("primerouter-{}-connections.json", Tool::Claude.id()));
    paths.insert((Tool::Claude, Document::Connections), claude_connections);

    let desktop_root = claude_desktop_root(&home);
    paths.insert(
        (Tool::ClaudeDesktop, Document::Primary),
        desktop_root.join("Claude-3p/configLibrary/_meta.json"),
    );
    paths.insert(
        (Tool::ClaudeDesktop, Document::DesktopConfig),
        desktop_root.join("Claude/claude_desktop_config.json"),
    );
    paths.insert(
        (Tool::ClaudeDesktop, Document::DesktopThirdParty),
        desktop_root.join("Claude-3p/claude_desktop_config.json"),
    );
    paths.insert(
        (Tool::ClaudeDesktop, Document::Connections),
        data_dir.join("tool-config-backups/claude-desktop/state/last-change.json"),
    );
    let primary_codex_config = paths[&(Tool::Codex, Document::Primary)].clone();
    let launchers_root = data_dir.join("agent-launchers");
    let files = NativeConfigFiles::new(paths, data_dir.join("tool-config-backups"))
        .map_err(DesktopShellError::startup_typed)?;
    app.manage(Arc::new(ToolConfigService::new(
        Arc::new(NativeSource(Arc::clone(&server))),
        Arc::new(files),
    )));
    app.manage(Arc::new(AgentLaunchService::new(
        Arc::new(NativeSource(Arc::clone(&server))),
        Arc::new(NativeAgentLauncher::new(
            app.clone(),
            launchers_root.clone(),
            home.clone(),
        )),
    )));
    crate::infrastructure::codex_catalog_sync::start_codex_catalog_sync(
        &server,
        primary_codex_config,
        launchers_root,
        home,
    )?;
    app.add_capability(
        CapabilityBuilder::new("desktop-tool-config")
            .window(primerouter_desktop_shell::MAIN_WINDOW_LABEL)
            .local(false)
            .remote(format!("{}/*", server.local_url().trim_end_matches('/')))
            .permission("allow-desktop-tool-provider-catalog")
            .permission("allow-desktop-agent-launch")
            .permission("allow-desktop-tool-config-editor")
            .permission("allow-desktop-tool-provider-preview")
            .permission("allow-desktop-tool-config-restore-preview")
            .permission("allow-desktop-tool-config-apply"),
    )?;
    Ok(())
}

fn home() -> std::io::Result<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("PRIMEROUTER_DESKTOP_TEST_HOME") {
        return absolute(path.into());
    }
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .map(absolute)
        .transpose()?
        .ok_or_else(|| std::io::Error::other("User home directory not available"))
}

fn root(variable: &str, default: &Path) -> PathBuf {
    #[cfg(debug_assertions)]
    if std::env::var_os("PRIMEROUTER_DESKTOP_TEST_HOME").is_some() {
        return default.to_path_buf();
    }
    std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| default.to_path_buf())
}

fn absolute(path: PathBuf) -> std::io::Result<PathBuf> {
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(std::io::Error::other(
            "User home directory must be absolute",
        ))
    }
}

fn claude_desktop_root(home: &Path) -> PathBuf {
    let default = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else if cfg!(windows) {
        home.join("AppData/Local")
    } else {
        home.join(".config")
    };
    if cfg!(target_os = "macos") {
        default
    } else if cfg!(windows) {
        root("LOCALAPPDATA", &default)
    } else if std::env::var_os("FLATPAK_ID").is_some() {
        default
    } else {
        root("XDG_CONFIG_HOME", &default)
    }
}
