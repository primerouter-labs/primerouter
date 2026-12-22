use crate::application::config::AttestedWorkerConfig;
use crate::domain::fingerprint_bundle::CompatibilityModuleReference;
use crate::domain::{
    error::{AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus},
    fingerprint_bundle::{ActiveFingerprintBundle, CompatibilityArtifact},
};
use primerouter_error_contract::ErrorCause;
use primerouter_proto::attested_worker_coordinator::CompatibilityModuleRequest;
use primerouter_transport::grpc::metadata::RemoteGrpcBizError;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, Weak},
    time::Duration,
};
use tonic::transport::Channel;

fn cache() -> &'static Mutex<HashMap<String, Weak<CompatibilityArtifact>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Weak<CompatibilityArtifact>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn invalid(error: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(
        AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
        "resolve compatibility artifact",
        error,
    )
}

fn download_error(error: tonic::Status) -> AttestedWorkerError {
    let reconnectable_transport = matches!(
        error.code(),
        tonic::Code::Unavailable | tonic::Code::DeadlineExceeded | tonic::Code::Cancelled
    ) || (RemoteGrpcBizError::from_status(&error).is_none()
        && (matches!(error.code(), tonic::Code::Unknown | tonic::Code::Internal)
            || has_io_error(&error)));
    if reconnectable_transport {
        return AttestedWorkerError::runtime_cause(
            AttestedWorkerRuntimeStatus::FingerprintControlStreamOpenFailed,
            "download compatibility artifact; reconnect control session",
            ErrorCause::source(error),
        );
    }
    invalid(ErrorCause::source(error))
}

fn has_io_error(status: &tonic::Status) -> bool {
    let mut cause = std::error::Error::source(status);
    while let Some(error) = cause {
        if error.is::<std::io::Error>() {
            return true;
        }
        cause = error.source();
    }
    false
}

pub(crate) fn register(
    manifest: CompatibilityModuleReference,
    bytes: Vec<u8>,
) -> AttestedWorkerResult<Arc<CompatibilityArtifact>> {
    let expected_sha256 = manifest.wasm_sha256.trim().to_ascii_lowercase();
    let actual_sha256 = primerouter_compat_runtime::RuntimeModule::execution_digest(&bytes);
    if expected_sha256.is_empty() || actual_sha256 != expected_sha256 {
        return Err(invalid(ErrorCause::message(format!(
            "compatibility module sha256 mismatch: expected {expected_sha256}, got {actual_sha256}"
        ))));
    }
    let mut cache = cache()
        .lock()
        .map_err(|_| invalid(ErrorCause::message("synchronization lock is poisoned")))?;
    cache.retain(|_, owner| owner.strong_count() != 0);
    let key = manifest.wasm_sha256.clone();
    let artifact = Arc::new(CompatibilityArtifact {
        manifest,
        bytes: bytes.into(),
    });
    cache.insert(key, Arc::downgrade(&artifact));
    Ok(artifact)
}

pub(crate) fn bind_cached(bundle: &mut ActiveFingerprintBundle) -> AttestedWorkerResult<bool> {
    let manifest = bundle
        .document
        .compatibility_module
        .as_ref()
        .ok_or_else(|| {
            invalid(ErrorCause::message(
                "Bundle is missing its module reference",
            ))
        })?;
    let cache = cache()
        .lock()
        .map_err(|_| invalid(ErrorCause::message("synchronization lock is poisoned")))?;
    let Some(artifact) = cache.get(&manifest.wasm_sha256).and_then(Weak::upgrade) else {
        return Ok(false);
    };
    bundle.compatibility_artifact = Some(artifact);
    Ok(true)
}

pub(crate) async fn obtain(
    bundle: &mut ActiveFingerprintBundle,
    config: &AttestedWorkerConfig,
    channel: &Channel,
) -> AttestedWorkerResult<()> {
    if bind_cached(bundle)? {
        return Ok(());
    }
    let manifest = bundle
        .document
        .compatibility_module
        .as_ref()
        .expect("reference validated")
        .clone();
    let mut request = super::coordinator::coordinator_request(
        config,
        CompatibilityModuleRequest {
            worker_incarnation_id: config.worker_incarnation_id.clone(),
            wasm_sha256: manifest.wasm_sha256.clone(),
        },
    )
    .map_err(|error| invalid(ErrorCause::source(error)))?;
    request.set_timeout(Duration::from_millis(
        crate::domain::worker_runtime_policy::current()?
            .document
            .rpc
            .compatibility_artifact_timeout_ms,
    ));
    let artifact = super::coordinator::coordinator_client(channel)
        .get_compatibility_module(request)
        .await
        .map_err(download_error)?
        .into_inner();
    bundle.compatibility_artifact = Some(register(manifest, artifact.wasm_bytes)?);
    Ok(())
}
