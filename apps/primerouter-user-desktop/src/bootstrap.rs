use primerouter_desktop_shell::error::DesktopShellError;
use primerouter_desktop_shell::{MAIN_WINDOW_LABEL, TrayMenuItemId};
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use primerouter_user_client::bootstrap::{DesktopUserClientServer};
use tauri::ipc::CapabilityBuilder;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_opener::OpenerExt;

#[cfg(all(feature = "integration-test", debug_assertions))]
mod native_it;
mod tool_config;

pub(crate) fn context() -> tauri::Context<tauri::Wry> {
    let mut context = tauri::generate_context!();
    #[cfg(all(feature = "integration-test", debug_assertions))]
    let native_fixture = std::env::var_os("PRIMEROUTER_DESKTOP_TEST_HOME").is_some();
    #[cfg(not(all(feature = "integration-test", debug_assertions)))]
    let native_fixture = false;
    if !native_fixture {
        context.config_mut().identifier =
            primerouter_maintenance::Product::User.identifier().into();
    }
    context
}

pub(crate) fn run(start_server: crate::ServerStarter) {
    let lifecycle = Arc::new(DesktopLifecycle::default());
    let setup_lifecycle = Arc::clone(&lifecycle);
    let builder = primerouter_desktop_shell::updates::register(tauri::Builder::default())
        .plugin(tauri_plugin_single_instance::init(
            move |app, _arguments, _working_directory| show_main_window(app),
        ))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init());
    #[cfg(not(all(feature = "integration-test", debug_assertions)))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        crate::interface::tool_config::desktop_agent_launch,
        crate::interface::tool_config::desktop_tool_provider_catalog,
        crate::interface::tool_config::desktop_tool_config_editor,
        crate::interface::tool_config::desktop_tool_provider_preview,
        crate::interface::tool_config::desktop_tool_config_restore_preview,
        crate::interface::tool_config::desktop_tool_config_apply,
    ]);
    #[cfg(all(feature = "integration-test", debug_assertions))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        crate::interface::tool_config::desktop_agent_launch,
        crate::interface::tool_config::desktop_tool_provider_catalog,
        crate::interface::tool_config::desktop_tool_config_editor,
        crate::interface::tool_config::desktop_tool_provider_preview,
        crate::interface::tool_config::desktop_tool_config_restore_preview,
        crate::interface::tool_config::desktop_tool_config_apply,
        native_it::desktop_tool_config_it_checkpoint,
    ]);
    let app = builder
        .setup(move |app| {
            if let Err(error) = setup_desktop(app.handle(), Arc::clone(&setup_lifecycle), start_server) {
                show_startup_failure(app.handle(), &setup_lifecycle, &error);
            }
            Ok(())
        })
        .build(context())
        .expect("failed to build PrimeRouter desktop application");

    app.run(move |app, event| match event {
        RunEvent::ExitRequested { api, code, .. }
            if code != Some(tauri::RESTART_EXIT_CODE) && !lifecycle.shutdown.is_complete() =>
        {
            api.prevent_exit();
            if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                primerouter_desktop_shell::save_window(&window);
            }
            lifecycle.quitting.store(true, Ordering::Release);
            let cleanup_app = app.clone();
            lifecycle
                .shutdown
                .start(app.clone(), code.unwrap_or(0), move || {
                    if let Some(server) = cleanup_app.try_state::<Arc<DesktopUserClientServer>>() {
                        server.shutdown();
                    }
                    primerouter_desktop_shell::flush_window_state(&cleanup_app);
                });
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_main_window(app),
        _ => {}
    });
}

fn setup_desktop(
    app: &AppHandle,
    lifecycle: Arc<DesktopLifecycle>,
    start_server: crate::ServerStarter,
) -> Result<(), DesktopShellError> {
    app.manage(primerouter_maintenance::acquire_runtime(
        primerouter_maintenance::Product::User,
    )?);
    let data_dir = primerouter_maintenance::data_root(primerouter_maintenance::Product::User)?;
    #[cfg(all(feature = "integration-test", debug_assertions))]
    let data_dir = if std::env::var_os("PRIMEROUTER_DESKTOP_TEST_HOME").is_some() {
        std::env::var_os("PRIMEROUTER_DESKTOP_TEST_DATA")
            .map(std::path::PathBuf::from)
            .ok_or_else(|| std::io::Error::other("Native fixture data directory is required"))?
    } else {
        data_dir
    };
    install_tray(app, lifecycle.clone())?;
    let app = app.clone();
    std::thread::Builder::new()
        .name("user-desktop-startup".into())
        .spawn(move || {
            let result = (|| {
                prepare_app_data_dir(&data_dir).map_err(DesktopShellError::from)?;
                start_server(&data_dir).map(Arc::new)
            })();
            let ui_app = app.clone();
            if let Err(error) = app.run_on_main_thread(move || {
                if lifecycle.quitting.load(Ordering::Acquire) {
                    if let Ok(server) = result {
                        std::thread::spawn(move || server.shutdown());
                    }
                    return;
                }
                let result = result.and_then(|server| {
                    finish_desktop(&ui_app, lifecycle.clone(), &data_dir, server)
                });
                if let Err(error) = result {
                    show_startup_failure(&ui_app, &lifecycle, &error);
                }
            }) {
                tracing::error!(%error, "PrimeRouter could not complete desktop startup");
            }
        })?;
    Ok(())
}

fn show_startup_failure(app: &AppHandle, lifecycle: &DesktopLifecycle, error: &DesktopShellError) {
    tracing::error!(%error, "PrimeRouter desktop startup failed");
    // Keep a partially-created window alive while the native recovery dialog owns the next action.
    lifecycle.quitting.store(true, Ordering::Release);
    if let Some(server) = app.try_state::<Arc<DesktopUserClientServer>>() {
        let server = server.inner().clone();
        std::thread::spawn(move || server.shutdown());
    }
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.hide();
    }
    primerouter_desktop_shell::recovery::startup_failure(
        app,
        primerouter_maintenance::Product::User,
        error.to_string(),
    );
}

fn finish_desktop(
    app: &AppHandle,
    lifecycle: Arc<DesktopLifecycle>,
    data_dir: &Path,
    server: Arc<DesktopUserClientServer>,
) -> Result<(), DesktopShellError> {
    let local_url = server.local_url().to_string();
    app.manage(server.clone());
    app.add_capability(
        CapabilityBuilder::new("desktop-external-links")
            .window(MAIN_WINDOW_LABEL)
            .local(false)
            .remote(format!("{}/*", local_url.trim_end_matches('/')))
            .permission("core:event:allow-listen")
            .permission("core:event:allow-unlisten")
            .permission("core:window:allow-is-focused")
            .permission("core:window:allow-is-visible")
            .permission("core:window:allow-is-minimized")
            .permission_scoped(
                "opener:allow-open-url",
                vec![
                    serde_json::json!({ "url": "https://*" }),
                    serde_json::json!({ "url": "http://*" }),
                ],
                Vec::<serde_json::Value>::new(),
            ),
    )?;
    tool_config::install(app, Arc::clone(&server), &data_dir)?;
    #[cfg(all(feature = "integration-test", debug_assertions))]
    native_it::install(app, &data_dir, &local_url)?;
    let window = build_main_window(app, &local_url, server.desktop_capability())?;
    if let Err(error) = primerouter_desktop_shell::restore_window(&window, &data_dir) {
        tracing::warn!(%error, "PrimeRouter could not restore window placement");
    }
    install_close_behavior(&window, Arc::clone(&lifecycle));
    window.show()?;
    window.set_focus()?;
    primerouter_update::mark_desktop_update_ready().map_err(DesktopShellError::startup_typed)?;
    spawn_update_downloads_prune(data_dir);
    Ok(())
}

#[derive(Default)]
struct DesktopLifecycle {
    quitting: AtomicBool,
    shutdown: primerouter_desktop_shell::DesktopShutdown,
}

fn build_main_window(app: &AppHandle, local_url: &str, desktop_capability: &str) -> tauri::Result<WebviewWindow> {
    let local_url = local_url.parse().map_err(tauri::Error::InvalidUrl)?;
    let local_origin = url_origin(&local_url);
    let navigation_opener = app.clone();
    let new_window_opener = app.clone();
    let builder =
        WebviewWindowBuilder::new(app, MAIN_WINDOW_LABEL, WebviewUrl::External(local_url.clone()));
    #[cfg(not(target_os = "macos"))]
    let builder = builder.data_directory(
        primerouter_maintenance::data_root(primerouter_maintenance::Product::User)
            .map_err(|error| tauri::Error::Io(error))?
            .join("webview"),
    );
    let builder = if let Some(icon) = app.default_window_icon() {
        builder.icon(icon.clone())?
    } else {
        builder
    };
    #[cfg(all(feature = "integration-test", debug_assertions))]
    let builder = if let Some(script) = app.try_state::<native_it::FixtureScript>() {
        builder.initialization_script(&script.0)
    } else {
        builder
    };
    builder
        .initialization_script(format!(
            "Object.defineProperty(window, '__PRIMEROUTER_SYSTEM_LOCALE__', {{ value: {} }});",
            serde_json::to_string(&sys_locale::get_locale()).expect("system locale is JSON serializable"),
        ))
        .initialization_script(format!(
            "if (window.top === window && window.location.origin === {origin}) Object.defineProperty(window, '__PRIMEROUTER_DESKTOP_CAPABILITY__', {{ value: '{desktop_capability}' }});",
            origin = serde_json::to_string(&url_origin(&local_url)).expect("local origin is JSON serializable"),
        ))
        .initialization_script("window.addEventListener('contextmenu', event => event.preventDefault(), { capture: true });")
        .title("PrimeRouter")
        .inner_size(1200.0, 800.0)
        .center()
        .min_inner_size(1024.0, 680.0)
        .resizable(true)
        .visible(false)
        .on_navigation(move |url| {
            if local_origin.as_deref() == url_origin(url).as_deref() {
                true
            } else {
                open_external_url(&navigation_opener, url);
                false
            }
        })
        .on_new_window(move |url, _features| {
            open_external_url(&new_window_opener, &url);
            tauri::webview::NewWindowResponse::Deny
        })
        .build()
}

fn url_origin(url: &tauri::Url) -> Option<String> {
    Some(format!(
        "{}://{}:{}",
        url.scheme(),
        url.host_str()?,
        url.port_or_known_default()?,
    ))
}

fn open_external_url(app: &AppHandle, url: &tauri::Url) {
    let cc_switch_import =
        url.scheme() == "ccswitch" && url.host_str() == Some("v1") && url.path() == "/import";
    if matches!(url.scheme(), "http" | "https") || cc_switch_import {
        if let Err(error) = app.opener().open_url(url.as_str(), None::<&str>) {
            if cc_switch_import {
                // The import URL contains the local API key; never log it.
                tracing::warn!("PrimeRouter could not open CC Switch");
            } else {
                tracing::warn!(%error, "PrimeRouter could not open the external link");
            }
        }
    }
}

fn install_close_behavior(window: &WebviewWindow, lifecycle: Arc<DesktopLifecycle>) {
    let window_for_close = window.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event
            && !lifecycle.quitting.load(Ordering::Acquire)
        {
            api.prevent_close();
            let _ = window_for_close.hide();
        }
    });
}

fn install_tray(app: &AppHandle, lifecycle: Arc<DesktopLifecycle>) -> tauri::Result<()> {
    let show = MenuItem::with_id(
        app,
        TrayMenuItemId::Show.as_str(),
        "Open PrimeRouter",
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(
        app,
        TrayMenuItemId::Quit.as_str(),
        "Quit",
        true,
        None::<&str>,
    )?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    let mut tray = TrayIconBuilder::new()
        .tooltip("PrimeRouter")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match TrayMenuItemId::parse(event.id.as_ref()) {
            Some(TrayMenuItemId::Show) => show_main_window(app),
            Some(TrayMenuItemId::Quit) => {
                lifecycle.quitting.store(true, Ordering::Release);
                app.exit(0);
            }
            None => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn prepare_app_data_dir(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    restrict_owner_access(path)
}

#[cfg(unix)]
fn restrict_owner_access(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(path, permissions)
}

#[cfg(not(unix))]
fn restrict_owner_access(_path: &Path) -> io::Result<()> {
    Ok(())
}

fn spawn_update_downloads_prune(data_dir: &Path) {
    let updates_dir = data_dir.join("updates");
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    if let Err(error) = std::thread::Builder::new()
        .name("user-desktop-update-prune".into())
        .spawn(move || {
            prune_old_update_downloads(&updates_dir, &current_version);
        })
    {
        tracing::warn!(%error, "PrimeRouter could not start update download cleanup");
    }
}

fn prune_old_update_downloads(updates_dir: &Path, current_version: &str) {
    const RETAINED_PREVIOUS_VERSIONS: usize = 1;

    let downloads_dir = updates_dir.join("downloads");
    if !downloads_dir.is_dir() {
        return;
    }
    if has_pending_install_request(updates_dir) {
        return;
    }
    let (active_operation, protected_latest) = inspect_update_state(updates_dir);
    if active_operation {
        return;
    }

    let entries = match fs::read_dir(&downloads_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => {
            tracing::warn!(
                path = %downloads_dir.display(),
                %error,
                "PrimeRouter could not list downloaded updates"
            );
            return;
        }
    };

    let current_version = current_version.trim();
    let mut prunable = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == current_version
            || protected_latest.as_deref().is_some_and(|latest| latest == name)
        {
            continue;
        }
        let path = entry.path();
        let modified = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        let version_key = parse_semver_key(&name);
        prunable.push((version_key, modified, name, path));
    }

    // Sort newest first so we retain the single most recent previous version alongside current.
    prunable.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| right.1.cmp(&left.1))
            .then_with(|| right.2.cmp(&left.2))
    });

    for (_, _, _, path) in prunable.into_iter().skip(RETAINED_PREVIOUS_VERSIONS) {
        let remove_result = match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => fs::remove_dir_all(&path),
            Ok(_) => fs::remove_file(&path),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
        if let Err(error) = remove_result
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(
                path = %path.display(),
                %error,
                "PrimeRouter could not prune stale update download"
            );
        }
    }
}

fn has_pending_install_request(updates_dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(updates_dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        name.starts_with("install-") && name.ends_with(".json")
    })
}

fn inspect_update_state(updates_dir: &Path) -> (bool, Option<String>) {
    let state_path = updates_dir.join("state.json");
    let Ok(bytes) = fs::read(state_path) else {
        return (false, None);
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return (false, None);
    };
    let phase = value
        .get("phase")
        .cloned()
        .and_then(|raw| serde_json::from_value::<primerouter_update::UpdatePhase>(raw).ok());
    let active_operation = matches!(
        phase,
        Some(
            primerouter_update::UpdatePhase::Downloading
                | primerouter_update::UpdatePhase::Verifying
                | primerouter_update::UpdatePhase::ReadyToInstall
                | primerouter_update::UpdatePhase::Installing
                | primerouter_update::UpdatePhase::PendingConfirmation
        )
    );
    let latest_version = value
        .pointer("/resolution/latestVersion")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|version| !version.is_empty())
        .map(str::to_string);
    (active_operation, latest_version)
}

fn parse_semver_key(value: &str) -> Option<(u64, u64, u64, bool, String)> {
    let without_build = value.split('+').next()?;
    let (core, prerelease) = match without_build.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((
        major,
        minor,
        patch,
        prerelease.is_none(),
        prerelease.unwrap_or_default().to_string(),
    ))
}
