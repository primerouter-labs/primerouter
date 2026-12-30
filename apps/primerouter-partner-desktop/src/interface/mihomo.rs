use tauri::{State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::application::mihomo::MihomoService;
use crate::domain::mihomo::{
    Apply, Error, NodeDelayResult, NodeProbeResult, Proxy, Result, Snapshot,
};

pub(crate) struct DesktopMihomo {
    pub origin: String,
    pub service: MihomoService,
}

fn guard(window: &WebviewWindow, state: &DesktopMihomo) -> Result<()> {
    let current = window.url().map_err(|error| {
        Error::new(crate::domain::mihomo::MihomoStatus::Unavailable).with_source(error)
    })?;
    if window.label() != primerouter_desktop_shell::MAIN_WINDOW_LABEL
        || current.origin().ascii_serialization() != state.origin
    {
        return Err(Error::new(crate::domain::mihomo::MihomoStatus::Unavailable));
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn desktop_mihomo_load(
    window: WebviewWindow,
    state: State<'_, DesktopMihomo>,
    config_path: Option<String>,
) -> Result<Snapshot> {
    guard(&window, &state)?;
    state.service.load(config_path.as_deref()).await
}

#[tauri::command]
pub(crate) async fn desktop_mihomo_import(
    window: WebviewWindow,
    state: State<'_, DesktopMihomo>,
    request: Apply,
) -> Result<Vec<Proxy>> {
    guard(&window, &state)?;
    state.service.import(request).await
}

#[tauri::command]
pub(crate) async fn desktop_mihomo_probe_node(
    window: WebviewWindow,
    state: State<'_, DesktopMihomo>,
    node_id: String,
) -> Result<NodeProbeResult> {
    guard(&window, &state)?;
    state.service.probe_node(&node_id).await
}

#[tauri::command]
pub(crate) async fn desktop_mihomo_probe_delay(
    window: WebviewWindow,
    state: State<'_, DesktopMihomo>,
    node_id: String,
) -> Result<NodeDelayResult> {
    guard(&window, &state)?;
    state.service.probe_delay(&node_id).await
}

#[tauri::command]
pub(crate) async fn desktop_mihomo_pick_config(
    window: WebviewWindow,
    state: State<'_, DesktopMihomo>,
) -> Result<Option<String>> {
    guard(&window, &state)?;
    tauri::async_runtime::spawn_blocking(move || {
        window
            .dialog()
            .file()
            .add_filter("YAML", &["yaml", "yml"])
            .blocking_pick_file()
            .map(|file| {
                file.into_path()
                    .map(|path| path.to_string_lossy().into_owned())
                    .map_err(|error| {
                        Error::new(crate::domain::mihomo::MihomoStatus::InvalidConfig)
                            .with_source(error)
                    })
            })
            .transpose()
    })
    .await
    .map_err(|error| Error::new(crate::domain::mihomo::MihomoStatus::Io).with_source(error))?
}
