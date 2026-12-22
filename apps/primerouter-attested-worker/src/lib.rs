#[cfg(all(target_os = "linux", feature = "attested-worker-runtime"))]
mod allocator;
mod application;
#[cfg(feature = "attested-worker-runtime")]
pub mod bootstrap;
#[cfg(feature = "attested-worker-runtime")]
mod domain;
#[cfg(feature = "attested-worker-runtime")]
mod infrastructure;
#[cfg(feature = "attested-worker-runtime")]
mod interface;
#[cfg(feature = "attested-worker-runtime")]
mod ports;

#[cfg(feature = "attested-worker-runtime")]
pub use domain::enclave_attested_worker::{
    AttestedWorkerCompletionRequest, AttestedWorkerProviderEndpoint, EnclaveAttestedWorker,
    EnclaveAttestedWorkerConfig, verify_usage_receipt,
};
#[cfg(feature = "attested-worker-runtime")]
pub use domain::error::{AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus};
