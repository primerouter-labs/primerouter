use crate::application::config::{AttestedWorkerConfig, DEFAULT_SEV_SNP_VMPL};
use crate::domain::error::AttestedWorkerResult;

pub fn config_from_env() -> AttestedWorkerResult<AttestedWorkerConfig> {
    let mut config = AttestedWorkerConfig::default_config()?;
    config.relay_grpc_target = env_optional("PRIMEROUTER_RELAY_GRPC_TARGET").unwrap_or_default();
    config.attested_worker_api_key = super::api_key::load()?;
    config.bootstrap_timeout_millis = env_optional("PRIMEROUTER_WORKER_BOOTSTRAP_TIMEOUT_MS")
        .and_then(|value| value.parse().ok());
    config.sev_snp_vmpl = env_u32("PRIMEROUTER_SEV_SNP_VMPL", DEFAULT_SEV_SNP_VMPL);
    config.validate_startup()?;
    Ok(config)
}

fn env_optional(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn env_u32(name: &str, default_value: u32) -> u32 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .unwrap_or(default_value)
}
