use crate::error::{TrustError, TrustErrorCode, TrustResult};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};

pub fn standard_b64_to_url_no_pad(value: &str) -> TrustResult<String> {
    Ok(
        URL_SAFE_NO_PAD.encode(STANDARD.decode(value.trim()).map_err(|error| {
            TrustError::new(
                TrustErrorCode::StandardBase64DecodeFailed,
                format!("decode standard base64 value: {error}"),
            )
            .with_source(error)
        })?),
    )
}

pub fn base64_url_no_pad_to_standard(value: &str) -> TrustResult<String> {
    Ok(
        STANDARD.encode(URL_SAFE_NO_PAD.decode(value.trim()).map_err(|error| {
            TrustError::new(
                TrustErrorCode::Base64UrlDecodeFailed,
                format!("decode base64url value: {error}"),
            )
            .with_source(error)
        })?),
    )
}

pub(crate) fn decode_base64_present(value: &str, field_name: &str) -> TrustResult<Vec<u8>> {
    let bytes = STANDARD.decode(value.trim()).map_err(|error| {
        TrustError::new(
            TrustErrorCode::RequiredBase64DecodeFailed,
            format!("decode {field_name}: {error}"),
        )
        .with_source(error)
    })?;
    if bytes.is_empty() {
        return Err(TrustError::new(
            TrustErrorCode::RequiredBase64ValueEmpty,
            format!("{field_name} is empty"),
        ));
    }
    Ok(bytes)
}

pub(crate) fn validate_base64_len(
    value: &str,
    field_name: &str,
    expected_len: usize,
) -> TrustResult<()> {
    let bytes = STANDARD.decode(value.trim()).map_err(|error| {
        TrustError::new(
            TrustErrorCode::FixedBase64DecodeFailed,
            format!("decode {field_name}: {error}"),
        )
        .with_source(error)
    })?;
    if bytes.len() != expected_len {
        return Err(TrustError::new(
            TrustErrorCode::FixedBase64LengthInvalid,
            format!("{field_name} must be {expected_len} raw bytes"),
        ));
    }
    Ok(())
}

pub(crate) fn decode_base64_url_no_pad_len(
    value: &str,
    field_name: &str,
    expected_len: usize,
) -> TrustResult<Vec<u8>> {
    let bytes = URL_SAFE_NO_PAD.decode(value.trim()).map_err(|error| {
        TrustError::new(
            TrustErrorCode::FixedBase64UrlDecodeFailed,
            format!("decode {field_name}: {error}"),
        )
        .with_source(error)
    })?;
    if bytes.len() != expected_len {
        return Err(TrustError::new(
            TrustErrorCode::FixedBase64UrlLengthInvalid,
            format!("{field_name} must be {expected_len} raw bytes"),
        ));
    }
    Ok(bytes)
}

pub(crate) fn bytes_to_lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}
