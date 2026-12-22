#[cfg(target_os = "linux")]
mod amd_kds;
pub(crate) mod sev_snp;

use crate::domain::{enclave_attested_worker::EnclaveAttestedWorker, error::AttestedWorkerResult};
use primerouter_trust::SignedCpaAttestation;

pub fn active_cpa_attestation(
    worker: &EnclaveAttestedWorker,
    nonce_b64: &str,
    issued_at_unix: u64,
) -> AttestedWorkerResult<Option<SignedCpaAttestation>> {
    crate::infrastructure::cpa::active_release()
        .map(|release| worker.sign_cpa_attestation(
            nonce_b64, release.binary_sha256, release.git_commit, release.version, issued_at_unix,
        ))
        .transpose()
}
