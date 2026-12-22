use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use primerouter_trust::PartnerCredentialAuthMode;

pub fn auth_mode_from_request(
    value: Option<&str>,
) -> PartnerClientResult<PartnerCredentialAuthMode> {
    match value {
        Some("apiKey") => Ok(PartnerCredentialAuthMode::ApiKey),
        Some("codex") => Ok(PartnerCredentialAuthMode::Codex),
        Some("codexPat") => Ok(PartnerCredentialAuthMode::CodexPat),
        Some("claudeOAuth") => Ok(PartnerCredentialAuthMode::ClaudeOAuth),
        Some("claudeSetupToken") => Ok(PartnerCredentialAuthMode::ClaudeSetupToken),
        Some("antigravity_oauth") => Ok(PartnerCredentialAuthMode::AntigravityOAuth),
        Some("kiroCpaOAuth") => Ok(PartnerCredentialAuthMode::KiroCpaOAuth),
        None | Some("") => Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialAuthModeRequired,
            "credential authMode is required",
        )),
        Some(value) => Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialAuthModeUnsupported,
            format!("unsupported credential authMode={value}"),
        )),
    }
}

pub fn channel_code_from_request(
    request: &ProvisionCredentialRequest,
) -> PartnerClientResult<String> {
    request
        .channel_code
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::CredentialChannelCodeRequired,
                "credential channelCode is required",
            )
        })
}

pub fn auth_mode_wire_name(auth_mode: PartnerCredentialAuthMode) -> &'static str {
    match auth_mode {
        PartnerCredentialAuthMode::ApiKey => "apiKey",
        PartnerCredentialAuthMode::Codex => "codex",
        PartnerCredentialAuthMode::CodexPat => "codexPat",
        PartnerCredentialAuthMode::ClaudeOAuth => "claudeOAuth",
        PartnerCredentialAuthMode::ClaudeSetupToken => "claudeSetupToken",
        PartnerCredentialAuthMode::AntigravityOAuth => "antigravity_oauth",
        PartnerCredentialAuthMode::KiroCpaOAuth => "kiroCpaOAuth",
    }
}
