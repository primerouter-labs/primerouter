//! User client bootstrap and runtime composition.

pub(crate) mod cli;
pub(crate) mod config;
pub(crate) mod config_util;
pub(crate) mod runtime;

pub use crate::domain::desktop_tool_config::{
    DesktopToolConfigAccessError, DesktopToolConfigModel, DesktopToolConfigSource,
};
pub use cli::{run_from_args, run_from_args_with_network};
pub use config::ClientNetwork;
pub use runtime::{DesktopUserClientServer, start_desktop_server, start_desktop_server_with_network};
#[cfg(feature = "integration-test")]
pub use runtime::{IntegrationUserClientConfig, start_integration_server};
