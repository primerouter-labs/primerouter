use primerouter_error_contract::ErrorCause;
use std::fmt;
use std::net::SocketAddr;
use zeroize::Zeroize;

use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};

pub const DEFAULT_ATTESTED_WORKER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_WORKER_GRPC_ADDR: &str = "0.0.0.0:50052";
pub const DEFAULT_SEV_SNP_VMPL: u32 = 0;

#[derive(Clone)]
pub struct AttestedWorkerConfig {
    pub attested_worker_id: String,
    pub worker_incarnation_id: String,
    pub attested_worker_version: String,
    pub attested_worker_api_key: Option<String>,
    pub sev_snp_vmpl: u32,
    pub grpc_addr: SocketAddr,
    pub relay_grpc_target: String,
    pub bootstrap_timeout_millis: Option<u64>,
    pub openai_account_tier: OpenAiAccountTierConfig,
    pub upstream: UpstreamConfig,
}

impl fmt::Debug for AttestedWorkerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AttestedWorkerConfig")
            .field("attested_worker_id", &self.attested_worker_id)
            .field("worker_incarnation_id", &self.worker_incarnation_id)
            .field("attested_worker_version", &self.attested_worker_version)
            .field(
                "attested_worker_api_key",
                &self.attested_worker_api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field("sev_snp_vmpl", &self.sev_snp_vmpl)
            .field("grpc_addr", &self.grpc_addr)
            .field("relay_grpc_target", &self.relay_grpc_target)
            .field("bootstrap_timeout_millis", &self.bootstrap_timeout_millis)
            .field("openai_account_tier", &self.openai_account_tier)
            .field("upstream", &self.upstream)
            .finish()
    }
}

impl Drop for AttestedWorkerConfig {
    fn drop(&mut self) {
        if let Some(key) = &mut self.attested_worker_api_key {
            key.zeroize();
        }
    }
}

#[derive(Debug, Clone)]
pub struct OpenAiAccountTierConfig {
    pub enabled: bool,
}

#[derive(Debug, Clone, Default)]
pub struct UpstreamConfig {
    /// Allows connecting to private/loopback upstream or proxy addresses in isolated local dev/test
    /// stacks. Ignored when running inside a SEV-SNP confidential enclave (`/dev/sev-guest`).
    pub allow_private_addresses: bool,
}

impl UpstreamConfig {
    fn from_env() -> Self {
        let allow_private_addresses = !std::path::Path::new("/dev/sev-guest").exists()
            && std::env::var("PRIMEROUTER_ALLOW_PRIVATE_UPSTREAM")
                .ok()
                .is_some_and(|value| {
                    matches!(
                        value.trim().to_ascii_lowercase().as_str(),
                        "1" | "true" | "yes" | "on"
                    )
                });
        Self {
            allow_private_addresses,
        }
    }
}

impl AttestedWorkerConfig {
    pub fn default_config() -> AttestedWorkerResult<Self> {
        Ok(Self {
            attested_worker_id: String::new(),
            worker_incarnation_id: uuid::Uuid::now_v7().to_string(),
            attested_worker_version: DEFAULT_ATTESTED_WORKER_VERSION.to_string(),
            attested_worker_api_key: None,
            sev_snp_vmpl: DEFAULT_SEV_SNP_VMPL,
            grpc_addr: DEFAULT_WORKER_GRPC_ADDR
                .parse::<SocketAddr>()
                .map_err(|error| {
                    config_error(
                        AttestedWorkerRuntimeStatus::ConfigInternalGrpcAddressInvalid,
                        ErrorCause::source(error),
                    )
                })?,
            relay_grpc_target: String::new(),
            bootstrap_timeout_millis: None,
            openai_account_tier: OpenAiAccountTierConfig { enabled: true },
            upstream: UpstreamConfig::from_env(),
        })
    }

    pub fn bootstrap_timeout(&self) -> AttestedWorkerResult<std::time::Duration> {
        self.bootstrap_timeout_millis
            .filter(|value| *value > 0)
            .map(std::time::Duration::from_millis)
            .ok_or_else(|| config_error(
                AttestedWorkerRuntimeStatus::WorkerRuntimePolicyInitialUnavailable,ErrorCause::message("PRIMEROUTER_WORKER_BOOTSTRAP_TIMEOUT_MS is required and must be a positive integer"),
            ))
    }

    pub fn registry_enabled(&self) -> bool {
        self.attested_worker_api_key
            .as_deref()
            .map(str::trim)
            .is_some_and(|value| !value.is_empty())
    }

    pub fn validate_startup(&self) -> AttestedWorkerResult<()> {
        self.bootstrap_timeout()?;
        if uuid::Uuid::parse_str(self.worker_incarnation_id.trim())
            .ok()
            .is_none_or(|value| value.get_version_num() != 7)
        {
            return Err(config_error(
                AttestedWorkerRuntimeStatus::ConfigWorkerIncarnationIdInvalid,
                ErrorCause::message(
                    "worker incarnation id must be a UUIDv7 generated at process startup",
                ),
            ));
        }
        if self.attested_worker_version.trim().is_empty() {
            return Err(config_error(
                AttestedWorkerRuntimeStatus::ConfigWorkerVersionMissing,
                ErrorCause::message("Worker package version must not be blank"),
            ));
        }
        if self.sev_snp_vmpl > 3 {
            return Err(config_error(
                AttestedWorkerRuntimeStatus::ConfigSevSnpVmplInvalid,
                ErrorCause::message("PRIMEROUTER_SEV_SNP_VMPL must be between 0 and 3"),
            ));
        }
        if self.grpc_addr.port() == 0 {
            return Err(config_error(
                AttestedWorkerRuntimeStatus::ConfigInternalGrpcBindAddressInvalid,
                ErrorCause::message("Worker gRPC listener must use a nonzero port"),
            ));
        }
        if self.relay_grpc_target.trim().is_empty() {
            return Err(config_error(
                AttestedWorkerRuntimeStatus::ConfigRelayGrpcTargetMissing,
                ErrorCause::message("Worker Relay gRPC target must not be blank"),
            ));
        }
        if self
            .attested_worker_api_key
            .as_deref()
            .unwrap_or_default()
            .trim()
            .is_empty()
        {
            return Err(config_error(
                AttestedWorkerRuntimeStatus::ConfigWorkerApiKeyMissing,
                ErrorCause::message("PRIMEROUTER_ATTESTED_WORKER_API_KEY must not be blank"),
            ));
        }
        Ok(())
    }
}

fn config_error(status: AttestedWorkerRuntimeStatus, message: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(status, "validate worker config", message)
}
