//! Native desktop boundary failures. Diagnostics remain local; IPC serializes the safe contract.
use primerouter_error_contract::{ErrorCause, ErrorContract};

#[derive(Debug, ErrorContract)]
pub enum DesktopShellError {
    #[error_contract(
        http = 403,
        biz = 380001,
        code = "DESKTOP_STARTUP_ACTION_FORBIDDEN",
        message = "Startup actions are only available in the startup window"
    )]
    ActionForbidden,
    #[error_contract(
        http = 500,
        biz = 380002,
        code = "DESKTOP_WINDOW_OPERATION_FAILED",
        message = "Desktop window operation failed"
    )]
    Window(#[error_source] ErrorCause),
    #[error_contract(
        http = 500,
        biz = 380003,
        code = "DESKTOP_STARTUP_FAILED",
        message = "The desktop client could not start"
    )]
    Startup(#[error_source] ErrorCause),
    #[error_contract(
        http = 500,
        biz = 380004,
        code = "DESKTOP_RESTART_FAILED",
        message = "The desktop client could not restart"
    )]
    Restart(#[error_source] ErrorCause),
    #[error_contract(
        http = 500,
        biz = 380005,
        code = "DESKTOP_FILE_SAVE_FAILED",
        message = "The export file could not be saved"
    )]
    FileSave(#[error_source] ErrorCause),
}

impl DesktopShellError {
    pub fn startup_typed(
        error: impl std::error::Error + ErrorContract + Send + Sync + 'static,
    ) -> Self {
        Self::Startup(ErrorCause::typed(error))
    }
}
impl From<std::io::Error> for DesktopShellError {
    fn from(error: std::io::Error) -> Self {
        Self::Startup(ErrorCause::source(error))
    }
}
impl From<tauri::Error> for DesktopShellError {
    fn from(error: tauri::Error) -> Self {
        Self::Window(ErrorCause::source(error))
    }
}
impl std::fmt::Display for DesktopShellError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let identity = self.identity();
        write!(f, "{}: {}", identity.error_code(), identity.message())?;
        if let Some(source) = std::error::Error::source(self) {
            write!(f, ": {source}")?;
        }
        Ok(())
    }
}
impl std::error::Error for DesktopShellError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::ActionForbidden => None,
            Self::Window(cause)
            | Self::Startup(cause)
            | Self::Restart(cause)
            | Self::FileSave(cause) => Some(cause),
        }
    }
}
impl serde::Serialize for DesktopShellError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.failure_record().serialize(serializer)
    }
}
