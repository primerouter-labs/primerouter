//! Partner client configuration loading and runtime startup.

pub(crate) mod config;
mod desktop_proxy_monitor;
pub(crate) mod local_login_monitor;
pub(crate) mod runtime;
pub use local_login_monitor::LocalLoginMonitorHandle;

pub use crate::domain::partner_context::PartnerClientContext;
pub use crate::domain::proxy::PartnerProxyNodeConnectSample;
pub use crate::infrastructure::update_cleanup::prune_update_downloads;
pub use crate::ports::proxy::DesktopProxyRuntime;
pub use config::{
    PartnerBootstrapConfig, PartnerNetwork, PartnerRuntimeConfig, PartnerStorageConfig, PartnerStorageDriver,
    PartnerWebServerConfig, config_with_network, desktop_config_from_data_dir, desktop_config_with_network,
};
pub use runtime::{BoundPartnerServer, PartnerRuntime, run_from_env};
