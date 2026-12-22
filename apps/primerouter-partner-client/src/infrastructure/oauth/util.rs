use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use openssl::rand::rand_bytes;
use openssl::sha::sha256;
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn code_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(sha256(verifier.as_bytes()))
}

pub(super) fn random_hex(byte_len: usize) -> PartnerClientResult<String> {
    let mut bytes = vec![0_u8; byte_len];
    rand_bytes(&mut bytes).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::OAuthStateGenerationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    Ok(hex_encode(&bytes))
}

pub(super) fn random_base64_url(byte_len: usize) -> PartnerClientResult<String> {
    let mut bytes = vec![0_u8; byte_len];
    rand_bytes(&mut bytes).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::OAuthStateGenerationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub(super) fn encode_query(params: &[(&str, &str)]) -> String {
    params
        .iter()
        .map(|(key, value)| format!("{}={}", query_escape(key), query_escape(value)))
        .collect::<Vec<_>>()
        .join("&")
}

pub(super) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Debug, Clone)]
pub(super) struct ParsedCodeInput {
    pub(super) code: String,
    pub(super) state: Option<String>,
}

pub(super) fn parse_code_input(
    raw_code: &str,
    explicit_state: Option<&str>,
) -> PartnerClientResult<ParsedCodeInput> {
    let raw_code = raw_code.trim();
    if raw_code.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::OAuthAuthorizationCodeMissing,
            "oauth authorization code is required",
        ));
    }
    let mut code = raw_code.to_string();
    let mut state = explicit_state
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);

    if (raw_code.starts_with("http://") || raw_code.starts_with("https://"))
        && let Some(query) = raw_code.split_once('?').map(|(_, query)| query)
    {
        let query = query
            .split_once('#')
            .map(|(query, _)| query)
            .unwrap_or(query);
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let key = query_unescape(key)?;
            let value = query_unescape(value)?;
            if key == "code" && !value.trim().is_empty() {
                code = value.trim().to_string();
            } else if key == "state" && !value.trim().is_empty() {
                set_or_validate_state(&mut state, value.trim())?;
            }
        }
    }

    if let Some(split_index) = code.find('#') {
        let auth_code = code[..split_index].trim().to_string();
        let code_state = code[split_index + 1..].trim().to_string();
        code = auth_code;
        if !code_state.is_empty() {
            set_or_validate_state(&mut state, &code_state)?;
        }
    }
    if code.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::OAuthAuthorizationCodeMissing,
            "oauth authorization code is required",
        ));
    }
    Ok(ParsedCodeInput { code, state })
}

pub(super) fn decode_jwt_payload(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let decoded = URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice(&decoded).ok()
}

pub(super) fn string_field(value: Option<&Value>, field: &str) -> Option<String> {
    value
        .and_then(|value| value.get(field))
        .and_then(Value::as_str)
        .and_then(|value| non_empty_string(Some(value.to_string())))
}

pub(super) fn non_empty_string(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub(super) fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (left, right) in left.iter().zip(right.iter()) {
        diff |= left ^ right;
    }
    diff == 0
}

pub(super) fn redact_token_body(body: &str) -> String {
    if body.len() <= 512 {
        return body.to_string();
    }
    let mut end = 512;
    while end > 0 && !body.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &body[..end])
}

fn set_or_validate_state(state: &mut Option<String>, candidate: &str) -> PartnerClientResult<()> {
    if let Some(existing) = state.as_deref() {
        if !constant_time_eq(existing.as_bytes(), candidate.as_bytes()) {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::OAuthStateMismatch,
                "oauth callback state does not match current session",
            ));
        }
        return Ok(());
    }
    *state = Some(candidate.to_string());
    Ok(())
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    encoded
}

fn query_escape(value: &str) -> String {
    let mut escaped = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                escaped.push(byte as char)
            }
            b' ' => escaped.push('+'),
            _ => escaped.push_str(&format!("%{byte:02X}")),
        }
    }
    escaped
}

pub(super) fn query_unescape(value: &str) -> PartnerClientResult<String> {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                output.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).map_err(|error| {
                    PartnerClientError::new(
                        PartnerClientApiStatus::OAuthCallbackPercentEncodingInvalid,
                        error.to_string(),
                    )
                    .with_source(error)
                })?;
                let byte = u8::from_str_radix(hex, 16).map_err(|error| {
                    PartnerClientError::new(
                        PartnerClientApiStatus::OAuthCallbackPercentEncodingInvalid,
                        error.to_string(),
                    )
                    .with_source(error)
                })?;
                output.push(byte);
                index += 3;
            }
            b'%' => {
                return Err(PartnerClientError::new(
                    PartnerClientApiStatus::OAuthCallbackPercentEncodingIncomplete,
                    "oauth callback percent encoding is incomplete",
                ));
            }
            byte => {
                output.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(output).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::OAuthCallbackDecodedUtf8Invalid,
            error.to_string(),
        )
        .with_source(error)
    })
}
