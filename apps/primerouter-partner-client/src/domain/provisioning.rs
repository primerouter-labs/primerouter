use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use primerouter_trust::PartnerCredentialAuthMode;

pub fn auth_mode_from_request(
    value: Option<&str>,
) -> PartnerClientResult<PartnerCredentialAuthMode> {
    match value {
        None | Some("") => Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialAuthModeRequired,
            "credential authMode is required",
        )),
        Some(value) => PartnerCredentialAuthMode::from_wire_name(value).ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::CredentialAuthModeUnsupported,
                format!("unsupported credential authMode={value}"),
            )
        }),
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
    auth_mode.as_wire_name()
}
