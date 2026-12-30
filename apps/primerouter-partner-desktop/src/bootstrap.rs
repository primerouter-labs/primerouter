use primerouter_desktop_shell::error::DesktopShellError;
use primerouter_desktop_shell::{MAIN_WINDOW_LABEL, TrayMenuItemId};
use primerouter_error_contract::ErrorContract;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use primerouter_partner_client::bootstrap::{PartnerRuntime};
use tauri::ipc::CapabilityBuilder;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::oneshot;

const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) fn background_mode() -> Option<i32> {
    crate::infrastructure::mihomo::supervisor::run_if_requested()
}

pub(crate) fn context() -> tauri::Context<tauri::Wry> {
    let mut context = tauri::generate_context!();
    context.config_mut().identifier = primerouter_maintenance::Product::Partner
        .identifier()
        .into();
    context
}

pub(crate) fn run(load_config: crate::ConfigLoader) {
    let lifecycle = Arc::new(DesktopLifecycle::default());
    let setup_lifecycle = lifecycle.clone();

    let app = primerouter_desktop_shell::updates::register(tauri::Builder::default())
        .plugin(tauri_plugin_single_instance::init(
            move |app, _arguments, _working_directory| {
                show_main_window(app);
            },
        ))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            crate::interface::export::desktop_save_json_export,
            crate::interface::mihomo::desktop_mihomo_load,
            crate::interface::mihomo::desktop_mihomo_import,
            crate::interface::mihomo::desktop_mihomo_probe_node,
            crate::interface::mihomo::desktop_mihomo_probe_delay,
            crate::interface::mihomo::desktop_mihomo_pick_config,
        ])
        .setup(move |app| {
            if let Err(error) = setup_desktop(app.handle(), setup_lifecycle.clone(), load_config) {
                tracing::error!(%error, "PrimeRouter Partner startup failed");
                primerouter_desktop_shell::recovery::startup_failure(
                    app.handle(),
                    primerouter_maintenance::Product::Partner,
                    crate::interface::error_messages::failure_message(
                        &sys_locale::get_locale().unwrap_or_else(|| "en".to_string()),
                        &error.failure_record(),
                    ),
                );
            }
            Ok(())
        })
        .build(context())
        .expect("failed to build PrimeRouter Partner desktop application");

    app.run(move |app, event| match event {
        RunEvent::ExitRequested { api, code, .. }
            if code != Some(tauri::RESTART_EXIT_CODE) && !lifecycle.shutdown.is_complete() =>
        {
            api.prevent_exit();
            if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                primerouter_desktop_shell::save_window(&window);
            }
            #[cfg(target_os = "macos")]
            crate::infrastructure::wake::uninstall();
            lifecycle.quitting.store(true, Ordering::Release);
            let cleanup_app = app.clone();
            lifecycle
                .shutdown
                .start(app.clone(), code.unwrap_or(0), move || {
                    if let Some(server) = cleanup_app.try_state::<EmbeddedPartnerServer>() {
                        server.shutdown();
                    }
                    primerouter_desktop_shell::flush_window_state(&cleanup_app);
                    if let Some(mihomo) =
                        cleanup_app.try_state::<Arc<crate::infrastructure::mihomo::LocalMihomo>>()
                    {
                        mihomo.shutdown();
                    }
                });
        }
        RunEvent::Resumed => {
            if let Some(server) = app.try_state::<EmbeddedPartnerServer>() {
                server.check_local_logins_on_wake();
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_main_window(app),
        _ => {}
    });
}

fn setup_desktop(
    app: &AppHandle,
    lifecycle: Arc<DesktopLifecycle>,
    load_config: crate::ConfigLoader,
) -> Result<(), DesktopShellError> {
    app.manage(primerouter_maintenance::acquire_runtime(
        primerouter_maintenance::Product::Partner,
    )?);
    let data_dir = primerouter_maintenance::data_root(primerouter_maintenance::Product::Partner)?;
    install_tray(app, lifecycle.clone())?;
    let app = app.clone();
    thread::Builder::new()
        .name("partner-desktop-startup".into())
        .spawn(move || {
            let result = prepare_desktop(&data_dir, load_config);
            let ui_app = app.clone();
            if let Err(error) = app.run_on_main_thread(move || {
                if lifecycle.quitting.load(Ordering::Acquire) {
                    thread::spawn(move || drop(result));
                    return;
                }
                let result = result.and_then(|(server, local_url, capability, mihomo)| {
                    finish_desktop(
                        &ui_app,
                        lifecycle.clone(),
                        &data_dir,
                        server,
                        &local_url,
                        &capability,
                        mihomo,
                    )
                });
                if let Err(error) = result {
                    tracing::error!(%error, "PrimeRouter Partner startup failed");
                    lifecycle.quitting.store(true, Ordering::Release);
                    if let Some(window) = ui_app.get_webview_window(MAIN_WINDOW_LABEL) {
                        let _ = window.hide();
                    }
                    let cleanup_app = ui_app.clone();
                    thread::spawn(move || {
                        if let Some(server) = cleanup_app.try_state::<EmbeddedPartnerServer>() {
                            server.shutdown();
                        }
                        if let Some(mihomo) = cleanup_app
                            .try_state::<Arc<crate::infrastructure::mihomo::LocalMihomo>>()
                        {
                            mihomo.shutdown();
                        }
                    });
                    primerouter_desktop_shell::recovery::startup_failure(
                        &ui_app,
                        primerouter_maintenance::Product::Partner,
                        crate::interface::error_messages::failure_message(
                            &sys_locale::get_locale().unwrap_or_else(|| "en".to_string()),
                            &error.failure_record(),
                        ),
                    );
                }
            }) {
                tracing::error!(%error, "PrimeRouter Partner could not complete desktop startup");
            }
        })?;
    Ok(())
}

fn prepare_desktop(
    data_dir: &Path,
    load_config: crate::ConfigLoader,
) -> Result<
    (
        EmbeddedPartnerServer,
        String,
        String,
        Arc<crate::infrastructure::mihomo::LocalMihomo>,
    ),
    DesktopShellError,
> {
    prepare_app_data_dir(&data_dir)?;
    let config = load_config(data_dir).map_err(DesktopShellError::from)?;
    let desktop_capability: String = rand::random::<[u8; 32]>()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let mihomo = Arc::new(
        crate::infrastructure::mihomo::LocalMihomo::new(data_dir.join("mihomo"))
            .map_err(DesktopShellError::startup_typed)?,
    );
    let (server, local_url) =
        EmbeddedPartnerServer::start(config, desktop_capability.clone(), mihomo.clone())
            .map_err(DesktopShellError::from)?;
    Ok((server, local_url, desktop_capability, mihomo))
}

fn finish_desktop(
    app: &AppHandle,
    lifecycle: Arc<DesktopLifecycle>,
    data_dir: &Path,
    server: EmbeddedPartnerServer,
    local_url: &str,
    desktop_capability: &str,
    mihomo: Arc<crate::infrastructure::mihomo::LocalMihomo>,
) -> Result<(), DesktopShellError> {
    #[cfg(target_os = "macos")]
    if let Some(handle) = server.login_monitor.as_ref() {
        crate::infrastructure::wake::install(handle.clone());
    }
    app.manage(server);
    app.manage(mihomo.clone());
    app.add_capability(
        CapabilityBuilder::new("desktop-external-links")
            .window(MAIN_WINDOW_LABEL)
            .local(false)
            .remote(format!("{}/*", local_url.trim_end_matches('/')))
            .permission("allow-desktop-save-json-export")
            .permission("allow-desktop-mihomo-load")
            .permission("allow-desktop-mihomo-import")
            .permission("allow-desktop-mihomo-probe-node")
            .permission("allow-desktop-mihomo-probe-delay")
            .permission("allow-desktop-mihomo-pick-config")
            .permission_scoped(
                "opener:allow-open-url",
                vec![
                    serde_json::json!({ "url": "https://*" }),
                    serde_json::json!({ "url": "http://*" }),
                ],
                Vec::<serde_json::Value>::new(),
            ),
    )?;
    app.manage(crate::interface::mihomo::DesktopMihomo {
        origin: tauri::Url::parse(&local_url)
            .map_err(|error| {
                DesktopShellError::Window(primerouter_error_contract::ErrorCause::source(error))
            })?
            .origin()
            .ascii_serialization(),
        service: crate::application::mihomo::MihomoService::new(mihomo.clone()),
    });

    let window = build_main_window(app, &local_url, &desktop_capability)?;
    if let Err(error) = primerouter_desktop_shell::restore_window(&window, &data_dir) {
        tracing::warn!(%error, "PrimeRouter could not restore window placement");
    }
    install_close_behavior(&window, lifecycle.clone());
    window.show()?;
    window.set_focus()?;
    primerouter_update::mark_desktop_update_ready().map_err(DesktopShellError::startup_typed)?;
    let updates_dir = data_dir.join("updates");
    thread::spawn(move || {
        primerouter_partner_client::bootstrap::prune_update_downloads(
            &updates_dir,
            env!("CARGO_PKG_VERSION"),
            None,
        );
    });
    Ok(())
}

#[derive(Default)]
struct DesktopLifecycle {
    quitting: AtomicBool,
    shutdown: primerouter_desktop_shell::DesktopShutdown,
}

struct EmbeddedPartnerServer {
    login_monitor: Option<primerouter_partner_client::bootstrap::LocalLoginMonitorHandle>,
    shutdown: Mutex<Option<oneshot::Sender<()>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl EmbeddedPartnerServer {
    fn start(
        config: primerouter_partner_client::bootstrap::PartnerBootstrapConfig,
        desktop_capability: String,
        desktop_proxies: Arc<crate::infrastructure::mihomo::LocalMihomo>,
    ) -> io::Result<(Self, String)> {
        let (startup_tx, startup_rx) = mpsc::sync_channel(1);
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let thread = thread::Builder::new()
            .name("partner-client-runtime".to_string())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .thread_name("partner-client-worker")
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = startup_tx.send(Err(format!(
                            "failed to create Partner Client runtime: {error}"
                        )));
                        return;
                    }
                };
                runtime.block_on(async move {
                    let server = match PartnerRuntime::new(config)
                        .with_local_login_sync(desktop_capability)
                        .with_desktop_proxies(desktop_proxies)
                        .bind()
                        .await
                    {
                        Ok(server) => server,
                        Err(error) => {
                            let _ = startup_tx
                                .send(Err(format!("failed to start Partner Client: {error}")));
                            return;
                        }
                    };
                    let local_url = server.local_url().to_string();
                    if startup_tx
                        .send(Ok((local_url, server.local_login_monitor())))
                        .is_err()
                    {
                        return;
                    }
                    if let Err(error) = server
                        .serve_with_shutdown(async move {
                            let _ = shutdown_rx.await;
                        })
                        .await
                    {
                        tracing::warn!(%error, "PrimeRouter Partner desktop server stopped");
                    }
                });
                // OS credential prompts may outlive cancellation of their Tokio
                // callers. Do not let blocking-pool teardown prevent desktop exit.
                runtime.shutdown_timeout(Duration::from_secs(2));
            })?;

        let (local_url, login_monitor) = startup_rx
            .recv_timeout(STARTUP_TIMEOUT)
            .map_err(|error| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("Partner Client startup did not complete: {error}"),
                )
            })?
            .map_err(io::Error::other)?;
        Ok((
            Self {
                login_monitor,
                shutdown: Mutex::new(Some(shutdown_tx)),
                thread: Mutex::new(Some(thread)),
            },
            local_url,
        ))
    }

    fn shutdown(&self) {
        if let Ok(mut sender) = self.shutdown.lock()
            && let Some(sender) = sender.take()
        {
            let _ = sender.send(());
        }
        let thread = self
            .thread
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
    fn check_local_logins(&self) {
        if let Some(monitor) = self.login_monitor.as_ref() {
            monitor.request_check();
        }
    }

    fn check_local_logins_on_wake(&self) {
        if let Some(monitor) = self.login_monitor.as_ref() {
            monitor.request_wake_check();
        }
    }
}

impl Drop for EmbeddedPartnerServer {
    fn drop(&mut self) {
        // Drop may run on the UI thread after the cleanup deadline. Signal
        // cancellation and detach; the explicit cleanup path owns joining.
        if let Some(sender) = self
            .shutdown
            .get_mut()
            .unwrap_or_else(|error| error.into_inner())
            .take()
        {
            let _ = sender.send(());
        }
    }
}

fn build_main_window(
    app: &AppHandle,
    local_url: &str,
    desktop_capability: &str,
) -> tauri::Result<WebviewWindow> {
    let local_url: tauri::Url = local_url.parse().map_err(tauri::Error::InvalidUrl)?;
    let local_origin = url_origin(&local_url);
    let capability_origin = serde_json::to_string(&local_url.origin().ascii_serialization())
        .expect("local origin is JSON serializable");
    let capability_value =
        serde_json::to_string(desktop_capability).expect("desktop capability is JSON serializable");
    let navigation_opener = app.clone();
    let new_window_opener = app.clone();
    let builder =
        WebviewWindowBuilder::new(app, MAIN_WINDOW_LABEL, WebviewUrl::External(local_url));
    #[cfg(not(target_os = "macos"))]
    let builder = builder.data_directory(
        primerouter_maintenance::data_root(primerouter_maintenance::Product::Partner)
            .map_err(|error| tauri::Error::Io(error))?
            .join("webview"),
    );
    let builder = if let Some(icon) = app.default_window_icon() {
        builder.icon(icon.clone())?
    } else {
        builder
    };
    builder
        .initialization_script(format!(
            "Object.defineProperty(window, '__PRIMEROUTER_SYSTEM_LOCALE__', {{ value: {} }});",
            serde_json::to_string(&sys_locale::get_locale()).expect("system locale is JSON serializable"),
        ))
        .initialization_script("window.addEventListener('contextmenu', event => event.preventDefault(), { capture: true });")
        .initialization_script(format!(
            "if (window.top === window && window.location.origin === {capability_origin}) Object.defineProperty(window, '__PRIMEROUTER_DESKTOP_CAPABILITY__', {{ value: {capability_value} }});"
        ))
        .title("PrimeRouter Partner")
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
    let host = url.host_str()?;
    Some(format!(
        "{}://{}:{}",
        url.scheme(),
        host,
        url.port_or_known_default()?
    ))
}

fn open_external_url(app: &AppHandle, url: &tauri::Url) {
    if !matches!(url.scheme(), "http" | "https") {
        return;
    }
    if let Err(error) = app.opener().open_url(url.as_str(), None::<&str>) {
        tracing::warn!(%error, "PrimeRouter Partner could not open external URL");
    }
}

fn install_close_behavior(window: &WebviewWindow, lifecycle: Arc<DesktopLifecycle>) {
    let window_for_close = window.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Focused(true))
            && let Some(server) = window_for_close
                .app_handle()
                .try_state::<EmbeddedPartnerServer>()
        {
            server.check_local_logins();
        }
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
        "Open PrimeRouter Partner",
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
        .tooltip("PrimeRouter Partner")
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
    if let Some(server) = app.try_state::<EmbeddedPartnerServer>() {
        server.check_local_logins();
    }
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
