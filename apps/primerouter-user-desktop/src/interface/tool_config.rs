use crate::application::agent_launch::AgentLaunchService;
use crate::application::tool_config::ToolConfigService;
use crate::domain::agent_launch;
use crate::domain::tool_config::{
    Applied, Document, Error, ErrorCode, Preview, Result, Tool, config_editor, providers,
};
use primerouter_user_client::bootstrap::DesktopUserClientServer;
use std::sync::Arc;
use tauri::{State, WebviewWindow};

fn guard(window: &WebviewWindow, server: &DesktopUserClientServer) -> Result<()> {
    let origin =
        url::Url::parse(server.local_url()).map_err(|_| Error::new(ErrorCode::Forbidden))?;
    let current = window.url().map_err(|_| Error::new(ErrorCode::Forbidden))?;
    if window.label() != primerouter_desktop_shell::MAIN_WINDOW_LABEL
        || current.origin() != origin.origin()
    {
        return Err(Error::new(ErrorCode::Forbidden));
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn desktop_agent_launch(
    window: WebviewWindow,
    server: State<'_, Arc<DesktopUserClientServer>>,
    service: State<'_, Arc<AgentLaunchService>>,
    request: agent_launch::Request,
) -> Result<Option<agent_launch::Launched>> {
    guard(&window, &server)?;
    let service = Arc::clone(&service);
    tauri::async_runtime::spawn_blocking(move || service.launch(request))
        .await
        .map_err(|error| Error::new(ErrorCode::Io).with_source(error))?
}
#[tauri::command]
pub(crate) async fn desktop_tool_provider_catalog(
    window: WebviewWindow,
    server: State<'_, Arc<DesktopUserClientServer>>,
    service: State<'_, Arc<ToolConfigService>>,
    credential: String,
    tool: Tool,
) -> Result<providers::Catalog> {
    guard(&window, &server)?;
    let service = Arc::clone(&service);
    tauri::async_runtime::spawn_blocking(move || service.providers(&credential, tool))
        .await
        .map_err(|_| Error::new(ErrorCode::Io))?
}
#[tauri::command]
pub(crate) async fn desktop_tool_config_editor(
    window: WebviewWindow,
    server: State<'_, Arc<DesktopUserClientServer>>,
    service: State<'_, Arc<ToolConfigService>>,
    request: config_editor::Request,
) -> Result<config_editor::Response> {
    guard(&window, &server)?;
    let service = Arc::clone(&service);
    tauri::async_runtime::spawn_blocking(move || service.edit_config(request))
        .await
        .map_err(|_| Error::new(ErrorCode::Io))?
}
#[tauri::command]
pub(crate) async fn desktop_tool_provider_preview(
    window: WebviewWindow,
    server: State<'_, Arc<DesktopUserClientServer>>,
    service: State<'_, Arc<ToolConfigService>>,
    request: providers::Request,
) -> Result<Preview> {
    guard(&window, &server)?;
    let service = Arc::clone(&service);
    tauri::async_runtime::spawn_blocking(move || service.preview_provider(request))
        .await
        .map_err(|_| Error::new(ErrorCode::Io))?
}
#[tauri::command]
pub(crate) async fn desktop_tool_config_restore_preview(
    window: WebviewWindow,
    server: State<'_, Arc<DesktopUserClientServer>>,
    service: State<'_, Arc<ToolConfigService>>,
    credential: String,
    tool: Tool,
    document: Document,
) -> Result<Preview> {
    guard(&window, &server)?;
    let service = Arc::clone(&service);
    tauri::async_runtime::spawn_blocking(move || {
        service.preview_restore(tool, document, &credential)
    })
    .await
    .map_err(|_| Error::new(ErrorCode::Io))?
}
#[tauri::command]
pub(crate) async fn desktop_tool_config_apply(
    window: WebviewWindow,
    server: State<'_, Arc<DesktopUserClientServer>>,
    service: State<'_, Arc<ToolConfigService>>,
    credential: String,
    token: String,
) -> Result<Applied> {
    guard(&window, &server)?;
    let service = Arc::clone(&service);
    tauri::async_runtime::spawn_blocking(move || service.apply(&token, &credential))
        .await
        .map_err(|_| Error::new(ErrorCode::Io))?
}
