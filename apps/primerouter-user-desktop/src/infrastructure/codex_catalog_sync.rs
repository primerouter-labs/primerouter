use crate::domain::tool_config::render;
use crate::infrastructure::agent_launch::codex_profile_config_paths;
use crate::infrastructure::tool_config::{read_private_file, replace_file};
use primerouter_user_client::bootstrap::DesktopUserClientServer;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const SYNC_COALESCE_DELAY: Duration = Duration::from_millis(150);

pub(crate) fn start_codex_catalog_sync(
    server: &Arc<DesktopUserClientServer>,
    primary_codex_config: PathBuf,
    launchers_root: PathBuf,
    home: PathBuf,
) -> std::io::Result<()> {
    let signal = Arc::new((Mutex::new(true), Condvar::new()));
    let notify_signal = Arc::clone(&signal);
    server.register_catalog_change_listener(Arc::new(move || {
        let mut dirty = notify_signal
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        *dirty = true;
        notify_signal.1.notify_one();
    }));

    let weak_server = Arc::downgrade(server);
    std::thread::Builder::new()
        .name("codex-local-catalog-sync".into())
        .spawn(move || {
            loop {
                {
                    let mut dirty = signal.0.lock().unwrap_or_else(|error| error.into_inner());
                    while !*dirty {
                        let (guard, _) = signal
                            .1
                            .wait_timeout(dirty, Duration::from_secs(5))
                            .unwrap_or_else(|error| error.into_inner());
                        dirty = guard;
                        if weak_server.strong_count() == 0 {
                            return;
                        }
                    }
                    *dirty = false;
                }
                // Coalesce back-to-back policy and official Codex descriptor refreshes into one pass.
                std::thread::sleep(SYNC_COALESCE_DELAY);
                {
                    let mut dirty = signal.0.lock().unwrap_or_else(|error| error.into_inner());
                    *dirty = false;
                }
                let Some(server) = weak_server.upgrade() else {
                    return;
                };
                sync_all_managed_codex_catalogs(
                    &server,
                    &primary_codex_config,
                    &launchers_root,
                    &home,
                );
            }
        })?;
    Ok(())
}

fn sync_all_managed_codex_catalogs(
    server: &DesktopUserClientServer,
    primary_codex_config: &Path,
    launchers_root: &Path,
    home: &Path,
) {
    let mut targets = vec![primary_codex_config.to_path_buf()];
    for profile_config in codex_profile_config_paths(launchers_root, home) {
        if !targets.contains(&profile_config) {
            targets.push(profile_config);
        }
    }
    for config_path in targets {
        sync_single_codex_catalog(server, &config_path);
    }
}

fn sync_single_codex_catalog(server: &DesktopUserClientServer, config_path: &Path) {
    let Ok(Some(config_bytes)) = read_private_file(config_path) else {
        return;
    };
    let catalog_path = config_path.with_file_name(render::CODEX_MODEL_CATALOG_FILENAME);
    let catalog_path_str = catalog_path.to_string_lossy();
    if !matches!(
        render::codex_uses_managed_model_catalog(Some(&config_bytes), &catalog_path_str),
        Ok(true)
    ) {
        return;
    }
    let Ok(Some(token)) = render::codex_active_provider_token(Some(&config_bytes)) else {
        return;
    };
    let Ok(next_json) = server.codex_model_catalog_json(&token) else {
        return;
    };
    let existing = match read_private_file(&catalog_path) {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::warn!(path = %catalog_path.display(), %error, "failed to read managed Codex catalog");
            return;
        }
    };
    if existing.as_deref() == Some(next_json.as_bytes()) {
        return;
    }
    if let Err(error) = replace_file(&catalog_path, Some(next_json.as_bytes())) {
        tracing::warn!(path = %catalog_path.display(), %error, "failed to refresh managed Codex catalog");
    }
}
