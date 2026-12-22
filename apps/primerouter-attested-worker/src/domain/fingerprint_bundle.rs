use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

pub(crate) mod headers;

// Advisory host ABI identity; private feature lists are interpreted by WASM.
pub(crate) const WORKER_FINGERPRINT_CAPABILITIES: &[&str] = &[
    "private-configuration-wasm-v1",
    primerouter_compat_contract::CAPABILITY,
];

#[derive(Clone, Debug)]
pub(crate) struct ActiveFingerprintBundle {
    pub revision: u64,
    pub payload_sha256: String,
    pub document: Arc<FingerprintBundleDocument>,
    pub compatibility_artifact: Option<Arc<CompatibilityArtifact>>,
}

#[derive(Clone)]
pub(crate) struct CompatibilityArtifact {
    pub manifest: CompatibilityModuleReference,
    pub bytes: Arc<[u8]>,
}

impl std::fmt::Debug for CompatibilityArtifact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompatibilityArtifact")
            .field("sha256", &self.manifest.wasm_sha256)
            .field("size", &self.bytes.len())
            .finish()
    }
}

// The loader only consumes the transport lookup key; release metadata remains opaque.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompatibilityModuleReference {
    pub wasm_sha256: String,
    #[serde(flatten)]
    pub metadata: serde_json::Map<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Public loading descriptor. Private configuration exists only in the module.
pub(crate) struct FingerprintBundleDocument {
    #[serde(default)]
    pub compatibility_module: Option<CompatibilityModuleReference>,
    pub bundle_set_id: String,
}

impl ActiveFingerprintBundle {
    pub(crate) fn compile(
        _schema_version: u32,
        revision: u64,
        payload_json: &str,
        payload_sha256: &str,
        _required_capabilities: &[String],
    ) -> AttestedWorkerResult<Self> {
        let document = serde_json::from_str(payload_json).map_err(|error| {
            runtime_error(
                AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
                error.to_string(),
            )
        })?;
        Ok(Self {
            revision,
            payload_sha256: payload_sha256.into(),
            document: Arc::new(document),
            compatibility_artifact: None,
        })
    }
}

pub(crate) fn install_initial(
    bundle: ActiveFingerprintBundle,
) -> AttestedWorkerResult<Arc<ActiveFingerprintBundle>> {
    crate::domain::upstream_bundle_set::install_initial_fingerprint(bundle)
}

pub(crate) fn activate(bundle: ActiveFingerprintBundle) -> AttestedWorkerResult<bool> {
    crate::domain::upstream_bundle_set::activate_fingerprint(bundle)
}

pub(crate) fn current() -> AttestedWorkerResult<Arc<ActiveFingerprintBundle>> {
    crate::domain::upstream_bundle_set::fingerprint()
}

#[track_caller]
fn runtime_error(
    status: AttestedWorkerRuntimeStatus,
    reason: impl Into<String>,
) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(status, "execute fingerprint configuration", reason.into())
}
