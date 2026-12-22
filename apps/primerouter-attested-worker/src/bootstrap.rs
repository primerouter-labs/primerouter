//! AttestedWorker configuration, dependency wiring, and runtime startup.

mod api_key;
pub(crate) mod config;
pub(crate) mod runtime;

pub use crate::application::config::AttestedWorkerConfig;
pub use crate::infrastructure::attestation::active_cpa_attestation;
pub use crate::ports::attestation::{AttestedWorkerAttestationProvider, PartnerE2eeAttestation};
pub use crate::ports::execution_tap::{
    ExecutionTap, TapHandle, TapStreamSink, TapWebSocketFrame,
};
pub use api_key::load as load_worker_api_key;
pub use runtime::{run_configured, run_configured_with_tap, run_from_env, run_process};
