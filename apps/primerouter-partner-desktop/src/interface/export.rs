use primerouter_desktop_shell::error::DesktopShellError;
use primerouter_error_contract::ErrorCause;
use tauri::{State, WebviewWindow};

use crate::interface::mihomo::DesktopMihomo;

fn guard(window: &WebviewWindow, state: &DesktopMihomo) -> Result<(), DesktopShellError> {
    let current = window
        .url()
        .map_err(|error| DesktopShellError::Window(ErrorCause::source(error)))?;
    if window.label() != primerouter_desktop_shell::MAIN_WINDOW_LABEL
        || current.origin().ascii_serialization() != state.origin
    {
        return Err(DesktopShellError::ActionForbidden);
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn desktop_save_json_export(
    window: WebviewWindow,
    state: State<'_, DesktopMihomo>,
    file_name: String,
    content: String,
) -> Result<bool, DesktopShellError> {
    guard(&window, &state)?;
    let result = tauri::async_runtime::spawn_blocking(move || {
        // A parent sheet can leave macOS's window dimming active after it closes.
        // Run the native application-modal panel without attaching a sheet.
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(file_name)
            .add_filter("JSON", &["json"])
            .save_file()
        else {
            return Ok(false);
        };
        std::fs::write(path, content)
            .map_err(|error| DesktopShellError::FileSave(ErrorCause::source(error)))?;
        Ok(true)
    })
    .await
    .map_err(|error| DesktopShellError::FileSave(ErrorCause::source(error)))?;
    if let Err(error) = &result {
        tracing::warn!(%error, "Could not save JSON export");
    }
    result
}
