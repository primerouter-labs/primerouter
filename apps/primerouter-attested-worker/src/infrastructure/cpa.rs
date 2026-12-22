//! CPA sidecar process manager, UDS client, and isolated local CONNECT egress bridge.

pub(crate) mod proxy_bridge;
pub(crate) mod sidecar;
pub(crate) mod uds_client;

use crate::application::config::AttestedWorkerConfig;
use crate::domain::cpa::{CpaAttestationMetadata, CpaRuntimeSnapshot};
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::AttestedWorkerResult;
use crate::ports::credential::SharedPartnerCredentialRepository;
use std::sync::{Arc, OnceLock};
use tonic::transport::Channel;

pub(crate) use sidecar::CpaSidecarManager;

static GLOBAL_CPA_MANAGER: OnceLock<Arc<CpaSidecarManager>> = OnceLock::new();

pub(crate) async fn initialize_global(
    config: AttestedWorkerConfig,
    relay_channel: Channel,
    credentials: SharedPartnerCredentialRepository,
) -> AttestedWorkerResult<Arc<CpaSidecarManager>> {
    if let Some(existing) = GLOBAL_CPA_MANAGER.get() {
        return Ok(existing.clone());
    }
    let manager = Arc::new(CpaSidecarManager::start(config, relay_channel, credentials).await?);
    let _ = GLOBAL_CPA_MANAGER.set(manager.clone());
    Ok(GLOBAL_CPA_MANAGER.get().expect("initialized CPA manager").clone())
}

pub(crate) fn sidecar() -> Option<&'static Arc<CpaSidecarManager>> {
    GLOBAL_CPA_MANAGER.get()
}

pub(crate) fn runtime_snapshot() -> CpaRuntimeSnapshot {
    sidecar()
        .map(|manager| manager.runtime_snapshot())
        .unwrap_or_default()
}

pub(crate) fn active_release() -> Option<CpaAttestationMetadata> {
    sidecar().and_then(|manager| manager.active_release())
}

pub(crate) async fn sync_credential(credential: &StoredPartnerCredential) -> AttestedWorkerResult<()> {
    if !credential.is_cpa_oauth() {
        return Ok(());
    }
    let Some(manager) = sidecar() else {
        return Err(crate::domain::error::AttestedWorkerError::runtime_message(
            crate::domain::error::AttestedWorkerRuntimeStatus::WorkerRuntimePolicyNotLoaded,
            "sync CPA OAuth credential",
            "CPA sidecar manager has not been initialized",
        ));
    };
    manager.upsert_credential(credential).await
}

pub(crate) async fn sync_credential_without_auto_probe(
    credential: &StoredPartnerCredential,
) -> AttestedWorkerResult<()> {
    if !credential.is_cpa_oauth() {
        return Ok(());
    }
    let Some(manager) = sidecar() else {
        return Err(crate::domain::error::AttestedWorkerError::runtime_message(
            crate::domain::error::AttestedWorkerRuntimeStatus::WorkerRuntimePolicyNotLoaded,
            "sync CPA OAuth credential",
            "CPA sidecar manager has not been initialized",
        ));
    };
    manager.upsert_credential_without_auto_probe(credential).await
}

pub(crate) async fn remove_credential(binding_id: &str) -> AttestedWorkerResult<()> {
    if let Some(manager) = sidecar() {
        manager.remove_credential(binding_id).await?;
    }
    Ok(())
}
