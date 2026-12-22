use std::io;
use std::path::Path;

use super::PartnerNetwork;
use crate::application::config::{
    PartnerRuntimeConfig, PartnerStorageConfig, PartnerStorageDriver,
};
use crate::bootstrap::config::util::env_optional;
use crate::infrastructure::client_instance;
use crate::infrastructure::credential::{default_partner_data_dir, default_partner_database_path};
use crate::infrastructure::database::sqlite_database_url;

const PARTNER_ATTESTATION_MAX_AGE_SECONDS: u64 = 300;

pub(super) fn partner_runtime_config(
    network: PartnerNetwork,
    app_data_dir: Option<&Path>,
) -> io::Result<PartnerRuntimeConfig> {
    let storage = if let Some(app_data_dir) = app_data_dir {
        PartnerStorageConfig {
            driver: PartnerStorageDriver::Sqlite,
            database_url: sqlite_database_url(&app_data_dir.join("partner-client.sqlite3"))?,
        }
    } else {
        storage_config()?
    };
    let client_instance_id = installation_identity(app_data_dir)?;
    Ok(PartnerRuntimeConfig {
        relay_service_url: network.relay_service_url,
        relay_grpc_target: network.relay_grpc_target,
        tee_registry_public_key_b64: network.tee_registry_public_key_b64,
        attestation_verifier: network.attestation_verifier,
        network_config_locked: network.network_config_locked,
        attestation_max_age_seconds: PARTNER_ATTESTATION_MAX_AGE_SECONDS,
        client_instance_id,
        client_operating_system: std::env::consts::OS.to_string(),
        client_architecture: std::env::consts::ARCH.to_string(),
        client_version: env!("CARGO_PKG_VERSION").to_string(),
        storage,
    })
}

fn storage_config() -> io::Result<PartnerStorageConfig> {
    let database_url = match env_optional("PRIMEROUTER_PARTNER_DATABASE_URL") {
        Some(value) => value,
        None => sqlite_database_url(&default_partner_database_path()?)?,
    };
    let driver = if database_url.starts_with("sqlite:") {
        PartnerStorageDriver::Sqlite
    } else if database_url.starts_with("mysql://") {
        PartnerStorageDriver::Mysql
    } else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "PRIMEROUTER_PARTNER_DATABASE_URL must use sqlite: or mysql://",
        ));
    };
    Ok(PartnerStorageConfig {
        driver,
        database_url,
    })
}

fn installation_identity(desktop_data_dir: Option<&Path>) -> io::Result<String> {
    let directory = match desktop_data_dir {
        Some(directory) => directory.to_path_buf(),
        None => default_partner_data_dir()?,
    };
    client_instance::load(&directory.join("partner-client-instance.json"))
}
