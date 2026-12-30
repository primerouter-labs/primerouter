use std::time::Duration;

use crate::domain::error::{PartnerClientApiStatus, PartnerClientError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const AGENT_RECONNECT_INITIAL_DELAY: Duration = Duration::from_secs(2);
pub const AGENT_RECONNECT_MAX_DELAY: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct PartnerUpstreamConnectTarget {
    pub pipe_id: String,
    pub target_host: String,
    pub target_port: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PartnerInstanceAccess {
    Checking,
    Available,
    Unavailable,
    Disabled,
    Rechecking,
    Unauthorized,
}

impl PartnerInstanceAccess {
    pub(crate) fn wire_name(self) -> &'static str {
        match self {
            Self::Checking => "checking",
            Self::Available => "available",
            Self::Unavailable => "unavailable",
            Self::Disabled => "disabled",
            Self::Rechecking => "rechecking",
            Self::Unauthorized => "unauthorized",
        }
    }

    pub(crate) fn suspends_account_commands(self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Disabled | Self::Rechecking | Self::Unauthorized
        )
    }
}

pub(crate) mod remote_error_codes {
    pub(crate) const PARTNER_CLIENT_INSTANCE_DISABLED: &str = "PARTNER_CLIENT_INSTANCE_DISABLED";
    pub(crate) const PARTNER_UPSTREAM_AGENT_DISCONNECTED: &str =
        primerouter_core::relay::PARTNER_UPSTREAM_AGENT_DISCONNECTED;
    pub(crate) const PARTNER_LLM_CREDENTIAL_INVENTORY_WORKER_GENERATION_CHANGED: &str =
        "PARTNER_LLM_CREDENTIAL_INVENTORY_WORKER_GENERATION_CHANGED";
    pub(crate) const TERMINAL_PARTNER_AUTH: &[&str] = &[
        "PARTNER_API_KEY_NOT_FOUND",
        "PARTNER_API_KEY_REVOKED",
        "API_KEY_NOT_FOUND",
        "API_KEY_INACTIVE",
        "API_KEY_EXPIRED",
        "USER_ACCOUNT_DISABLED",
    ];
}

pub(crate) fn is_terminal_partner_auth_error(error: &PartnerClientError) -> bool {
    if error.error_code() == remote_error_codes::PARTNER_CLIENT_INSTANCE_DISABLED {
        return false;
    }
    matches!(
        error.status(),
        PartnerClientApiStatus::PartnerApiKeyMissing
            | PartnerClientApiStatus::PartnerApiKeyUnauthorized
            | PartnerClientApiStatus::PartnerApiKeyNotFound
            | PartnerClientApiStatus::PartnerApiKeyDisabled
    ) || remote_error_codes::TERMINAL_PARTNER_AUTH.contains(&error.error_code())
}

pub fn should_start_partner_upstream_agent(partner_api_key: &str) -> bool {
    !partner_api_key.trim().is_empty()
}

pub fn partner_upstream_agent_key(
    relay_grpc_target: &str,
    user_id: &str,
    client_instance_id: &str,
    partner_api_key: &str,
) -> String {
    let api_key_fingerprint = Sha256::digest(partner_api_key.as_bytes());
    [
        relay_grpc_target.trim(),
        user_id.trim(),
        client_instance_id.trim(),
        &format!("{api_key_fingerprint:x}"),
    ]
    .join("\u{1f}")
}

pub fn validate_connect_target(
    target: &PartnerUpstreamConnectTarget,
) -> Result<(), PartnerClientError> {
    if target.pipe_id.trim().is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::UpstreamTargetPipeIdMissing,
            "partner upstream pipe id is required",
        ));
    }
    if target.target_host.trim().is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::UpstreamTargetHostMissing,
            "partner upstream target host is required",
        ));
    }
    if !(1..=65535).contains(&target.target_port) {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::UpstreamTargetPortInvalid,
            "partner upstream target port is invalid",
        ));
    }
    Ok(())
}

pub fn next_reconnect_delay(current: Duration) -> Duration {
    current.saturating_mul(2).min(AGENT_RECONNECT_MAX_DELAY)
}
