use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use openssl::rand::rand_bytes;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn generate_protocol_challenge() -> PartnerClientResult<String> {
    let mut bytes = [0_u8; 32];
    rand_bytes(&mut bytes).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::TeeChallengeGenerationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub(crate) fn base64_url_to_standard(value: &str) -> PartnerClientResult<String> {
    let bytes = URL_SAFE_NO_PAD.decode(value.trim()).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::TeeProfileEncodingFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    Ok(STANDARD.encode(bytes))
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
