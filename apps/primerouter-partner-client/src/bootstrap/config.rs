mod model;
mod service;
mod util;

use std::{net::SocketAddr, path::Path, sync::Arc};
use primerouter_trust::{AttestationVerifier, SevSnpAttestationVerifier, TEE_REGISTRY_PUBLIC_KEY_B64};

pub use crate::application::config::{
    PartnerRuntimeConfig, PartnerStorageConfig, PartnerStorageDriver,
};

const DEFAULT_PARTNER_WEB_BIND_ADDR: &str = "127.0.0.1:18090";
const DOCKER_COMPOSE_PARTNER_WEB_BIND_ADDR: &str = "0.0.0.0:18090";

#[derive(Debug, Clone)]
pub struct PartnerNetwork {
    pub bind_addr: SocketAddr,
    pub relay_service_url: String,
    pub relay_grpc_target: String,
    pub tee_registry_public_key_b64: String,
    pub attestation_verifier: Arc<dyn AttestationVerifier>,
    pub network_config_locked: bool,
}

impl PartnerNetwork {
    fn production(desktop: bool) -> std::io::Result<Self> {
        let container = !desktop
            && primerouter_update::DistributionKind::from_build_stamp()
                == primerouter_update::DistributionKind::DockerCompose;
        let bind_addr = if container {
            DOCKER_COMPOSE_PARTNER_WEB_BIND_ADDR
        } else {
            DEFAULT_PARTNER_WEB_BIND_ADDR
        }
        .parse()
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error))?;
        Ok(Self {
            bind_addr,
            relay_service_url: model::PRODUCTION_PARTNER_RELAY_SERVICE_URL.into(),
            relay_grpc_target: model::PRODUCTION_PARTNER_RELAY_GRPC_TARGET.into(),
            tee_registry_public_key_b64: TEE_REGISTRY_PUBLIC_KEY_B64.into(),
            attestation_verifier: Arc::new(SevSnpAttestationVerifier),
            network_config_locked: true,
        })
    }
}

#[derive(Debug, Clone)]
pub struct PartnerBootstrapConfig {
    pub web: PartnerWebServerConfig,
    pub runtime: PartnerRuntimeConfig,
}

#[derive(Debug, Clone)]
pub struct PartnerWebServerConfig {
    pub bind_addr: SocketAddr,
}

pub fn config_from_env() -> std::io::Result<PartnerBootstrapConfig> {
    config_with_network(PartnerNetwork::production(false)?)
}

pub fn config_with_network(network: PartnerNetwork) -> std::io::Result<PartnerBootstrapConfig> {
    configure(network, None)
}

pub fn desktop_config_from_data_dir(app_data_dir: &Path) -> std::io::Result<PartnerBootstrapConfig> {
    desktop_config_with_network(app_data_dir, PartnerNetwork::production(true)?)
}

pub fn desktop_config_with_network(
    app_data_dir: &Path,
    network: PartnerNetwork,
) -> std::io::Result<PartnerBootstrapConfig> {
    if !app_data_dir.is_absolute() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "desktop app data directory must be absolute",
        ));
    }
    configure(network, Some(app_data_dir))
}

fn configure(
    network: PartnerNetwork,
    app_data_dir: Option<&Path>,
) -> std::io::Result<PartnerBootstrapConfig> {
    Ok(PartnerBootstrapConfig {
        web: PartnerWebServerConfig {
            bind_addr: network.bind_addr,
        },
        runtime: service::partner_runtime_config(network, app_data_dir)?,
    })
}
