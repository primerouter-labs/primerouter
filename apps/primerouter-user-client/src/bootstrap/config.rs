use crate::bootstrap::config_util::{env_optional, production_bind_addr};
use crate::domain::client_config::{
    ClientRuntimeConfig, ClientStorageConfig, ClientStorageDriver, DOCKER_COMPOSE_CLIENT_BIND_ADDR,
    OrgGatewayConfig, PRODUCTION_CLIENT_BIND_ADDR, PRODUCTION_PORTAL_BASE_URL,
    PRODUCTION_RELAY_GRPC_TARGET, PRODUCTION_RELAY_SERVICE_URL,
};
use crate::infrastructure::data_paths::{default_client_database_path, sqlite_database_url};
use primerouter_trust::{
    AttestationVerifier, SevSnpAttestationVerifier, TEE_REGISTRY_PUBLIC_KEY_B64,
};
use std::path::Path;
use std::sync::Arc;

pub struct ClientNetwork {
    pub bind_addr: String,
    pub relay_service_url: String,
    pub relay_grpc_target: String,
    pub portal_base_url: String,
    pub tee_registry_public_key_b64: String,
    pub attestation_verifier: Arc<dyn AttestationVerifier>,
    pub network_config_locked: bool,
}

impl ClientNetwork {
    pub(super) fn production() -> Self {
        Self {
            bind_addr: production_bind_addr(
                PRODUCTION_CLIENT_BIND_ADDR,
                DOCKER_COMPOSE_CLIENT_BIND_ADDR,
            )
            .into(),
            relay_service_url: PRODUCTION_RELAY_SERVICE_URL.into(),
            relay_grpc_target: PRODUCTION_RELAY_GRPC_TARGET.into(),
            portal_base_url: PRODUCTION_PORTAL_BASE_URL.into(),
            tee_registry_public_key_b64: TEE_REGISTRY_PUBLIC_KEY_B64.into(),
            attestation_verifier: Arc::new(SevSnpAttestationVerifier),
            network_config_locked: true,
        }
    }
}

pub(super) fn client_runtime_config(
    network: ClientNetwork,
    app_data_dir: Option<&Path>,
) -> Result<ClientRuntimeConfig, std::io::Error> {
    let storage = if let Some(app_data_dir) = app_data_dir {
        ClientStorageConfig {
            driver: ClientStorageDriver::Sqlite,
            database_url: sqlite_database_url(&app_data_dir.join("user-client.sqlite3"))?,
        }
    } else {
        storage_config()?
    };
    let desktop_mode = app_data_dir.is_some();
    let org_gateway = if desktop_mode {
        None
    } else {
        org_gateway_config_from_env()?
    };
    let bind_addr = if org_gateway.is_some() {
        env_optional("PRIMEROUTER_USER_BIND_ADDR").unwrap_or(network.bind_addr)
    } else {
        network.bind_addr
    };
    let client_instance = crate::infrastructure::client_instance::load(
        &storage,
        app_data_dir,
        desktop_mode,
        &bind_addr,
    )?;
    let responses_state_path =
        crate::infrastructure::data_paths::responses_state_path(&storage, app_data_dir)?;
    Ok(ClientRuntimeConfig {
        client_instance,
        bind_addr,
        relay_service_url: network.relay_service_url,
        relay_grpc_target: network.relay_grpc_target,
        portal_base_url: network.portal_base_url,
        tee_registry_public_key_b64: network.tee_registry_public_key_b64,
        attestation_verifier: network.attestation_verifier,
        network_config_locked: network.network_config_locked,
        attestation_max_age_seconds: 300,
        responses_state_path: Some(responses_state_path.to_string_lossy().into_owned()),
        responses_state_capacity: 128,
        storage,
        desktop_mode,
        org_gateway,
        desktop_capability_hash: None,
        speed_modes: std::sync::Arc::new(std::sync::RwLock::new(std::collections::BTreeMap::new())),
        last_conversation_models: std::sync::Arc::new(std::sync::RwLock::new(
            std::collections::BTreeMap::new(),
        )),
    })
}

fn org_gateway_config_from_env() -> Result<Option<OrgGatewayConfig>, std::io::Error> {
    let key = env_optional("PRIMEROUTER_ORG_GATEWAY_KEY");
    let org_id = env_optional("PRIMEROUTER_ORG_ID");
    match (key, org_id) {
        (Some(org_gateway_key), Some(org_id)) => Ok(Some(OrgGatewayConfig {
            org_gateway_key,
            org_id,
        })),
        (None, None) => Ok(None),
        _ => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "PRIMEROUTER_ORG_GATEWAY_KEY and PRIMEROUTER_ORG_ID must both be set to enable Org Gateway Mode",
        )),
    }
}

fn storage_config() -> Result<ClientStorageConfig, std::io::Error> {
    let database_url = match env_optional("PRIMEROUTER_USER_DATABASE_URL") {
        Some(value) => value,
        None => default_sqlite_database_url()?,
    };
    let driver = if database_url.starts_with("sqlite:") {
        ClientStorageDriver::Sqlite
    } else if database_url.starts_with("mysql://") {
        ClientStorageDriver::Mysql
    } else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "PRIMEROUTER_USER_DATABASE_URL must use sqlite: or mysql://",
        ));
    };
    Ok(ClientStorageConfig {
        driver,
        database_url,
    })
}

fn default_sqlite_database_url() -> Result<String, std::io::Error> {
    sqlite_database_url(&default_client_database_path()?)
}
