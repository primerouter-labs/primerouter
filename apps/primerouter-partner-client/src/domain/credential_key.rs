use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError};
use base64::Engine as _;
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use openssl::sha::sha256;
use primerouter_trust::PartnerCredentialAuthMode;

const CLAUDE_SETUP_TOKEN_ACCESS_TOKEN_TTL_SECONDS: u64 = 31_536_000;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum CredentialKind {
    ApiKey,
    OAuthTokens,
}

pub fn upstream_account_id_from_request(
    request: &ProvisionCredentialRequest,
) -> Result<String, PartnerClientError> {
    if credential_kind(request)? != CredentialKind::ApiKey {
        return request
            .account_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .ok_or_else(|| {
                PartnerClientError::new(
                    PartnerClientApiStatus::OAuthAccountIdRequired,
                    "OAuth account id is required",
                )
            });
    }
    Ok(request
        .upstream_account_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| secret_sha256_hex(&request.access_token)))
}

pub fn partner_llm_account_key(
    llm_provider_code: &str,
    request: &ProvisionCredentialRequest,
) -> Result<String, PartnerClientError> {
    if credential_kind(request)? == CredentialKind::ApiKey {
        return Ok(format!(
            "{}:api_key:{}",
            llm_provider_code.trim(),
            secret_fingerprint(&request.access_token)
        ));
    }
    let account_id = request
        .account_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::OAuthAccountIdRequired,
                format!(
                    "OAuth account id is required for {}",
                    llm_provider_code.trim()
                ),
            )
        })?;
    Ok(format!("{}:{}", llm_provider_code.trim(), account_id))
}

pub fn credential_identity(
    request: &ProvisionCredentialRequest,
) -> Result<(String, String), PartnerClientError> {
    if credential_kind(request)? == CredentialKind::ApiKey {
        return Ok((
            secret_sha256_hex(&request.access_token),
            "API_KEY_SHA256".to_string(),
        ));
    }
    let account_id = request
        .account_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::OAuthAccountIdRequired,
                "OAuth account id is required",
            )
        })?;
    Ok((account_id.to_string(), "OAUTH_ACCOUNT_ID".to_string()))
}

pub fn credential_secret_fingerprint(request: &ProvisionCredentialRequest) -> String {
    let mut bytes = Vec::new();
    append_secret_part(&mut bytes, &request.access_token);
    append_secret_part(&mut bytes, request.refresh_token.as_deref().unwrap_or(""));
    append_secret_part(&mut bytes, request.id_token.as_deref().unwrap_or(""));
    append_secret_part(&mut bytes, request.cpa_auth_json.as_deref().unwrap_or(""));
    append_secret_part(
        &mut bytes,
        request.web_session_cookie.as_deref().unwrap_or(""),
    );
    append_secret_part(&mut bytes, request.organization_id.as_deref().unwrap_or(""));
    append_secret_part(
        &mut bytes,
        request.organization_role.as_deref().unwrap_or(""),
    );
    if let Some(snapshot) = &request.local_installation {
        append_secret_part(&mut bytes, "local-installation-v1");
        for value in [
            snapshot.source_id.as_str(),
            snapshot.installation_id.as_str(),
            snapshot.client_surface.as_str(),
            snapshot.username.as_str(),
            snapshot.platform.as_str(),
            snapshot.architecture.as_str(),
            snapshot.os_name.as_str(),
            snapshot.os_version.as_str(),
            snapshot.kernel_version.as_str(),
            snapshot.os_edition.as_deref().unwrap_or(""),
        ] {
            append_secret_part(&mut bytes, value);
        }
        append_secret_part(
            &mut bytes,
            &request
                .access_token_expires_at_unix
                .unwrap_or(0)
                .to_string(),
        );
    }
    secret_sha256_hex_bytes(&bytes)
}

pub fn credential_display_hint(
    request: &ProvisionCredentialRequest,
) -> Result<Option<String>, PartnerClientError> {
    if credential_kind(request)? != CredentialKind::ApiKey {
        return Ok(None);
    }
    Ok(masked_secret_hint(&request.access_token))
}

pub fn normalize_request_expiry(
    request: &mut ProvisionCredentialRequest,
    now_unix: u64,
) -> Result<(), PartnerClientError> {
    let auth_mode = credential_auth_mode(request)?;
    if request.access_token_expires_at_unix.is_none() {
        request.access_token_expires_at_unix = request
            .access_token_expires_in_seconds
            .map(|seconds| now_unix.saturating_add(seconds.max(1)))
            .or_else(|| jwt_expiry_unix(&request.access_token))
            .or_else(|| {
                (auth_mode == PartnerCredentialAuthMode::ClaudeSetupToken)
                    .then(|| now_unix.saturating_add(CLAUDE_SETUP_TOKEN_ACCESS_TOKEN_TTL_SECONDS))
            });
    }

    if credential_kind(request)? == CredentialKind::OAuthTokens
        && auth_mode != PartnerCredentialAuthMode::CodexPat
        && !request.has_refresh_token()
    {
        let expires_at = request.access_token_expires_at_unix.ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::OAuthTokenExpiryRequired,
                "OAuth access token expiry is required when refresh token is absent",
            )
        })?;
        if expires_at <= now_unix {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::OAuthRefreshTokenMissing,
                "OAuth access token is expired and no refresh token is available",
            ));
        }
    }

    Ok(())
}

pub fn credential_kind(
    request: &ProvisionCredentialRequest,
) -> Result<CredentialKind, PartnerClientError> {
    match credential_auth_mode(request)? {
        PartnerCredentialAuthMode::ApiKey => Ok(CredentialKind::ApiKey),
        PartnerCredentialAuthMode::Codex
        | PartnerCredentialAuthMode::CodexPat
        | PartnerCredentialAuthMode::ClaudeOAuth
        | PartnerCredentialAuthMode::ClaudeSetupToken
        | PartnerCredentialAuthMode::AntigravityOAuth
        | PartnerCredentialAuthMode::KiroCpaOAuth => Ok(CredentialKind::OAuthTokens),
    }
}

fn credential_auth_mode(
    request: &ProvisionCredentialRequest,
) -> Result<PartnerCredentialAuthMode, PartnerClientError> {
    match request.auth_mode.as_deref() {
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

fn jwt_expiry_unix(token: &str) -> Option<u64> {
    let payload = token.trim().split('.').nth(1)?;
    let decoded = URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| URL_SAFE.decode(payload))
        .ok()?;
    serde_json::from_slice::<serde_json::Value>(&decoded)
        .ok()?
        .get("exp")?
        .as_u64()
        .filter(|value| *value > 0)
}

fn secret_fingerprint(value: &str) -> String {
    hex_prefix(&sha256(value.trim().as_bytes()), 16)
}

fn secret_sha256_hex(value: &str) -> String {
    hex_prefix(&sha256(value.trim().as_bytes()), 64)
}

fn secret_sha256_hex_bytes(value: &[u8]) -> String {
    hex_prefix(&sha256(value), 64)
}

fn append_secret_part(output: &mut Vec<u8>, value: &str) {
    let value = value.trim().as_bytes();
    output.extend_from_slice(&(value.len() as u64).to_be_bytes());
    output.extend_from_slice(value);
}

fn masked_secret_hint(value: &str) -> Option<String> {
    let characters = value.trim().chars().collect::<Vec<_>>();
    if characters.is_empty() {
        return None;
    }
    let (prefix_length, suffix_length) = if characters.len() > 14 {
        (7, 4)
    } else if characters.len() > 7 {
        (3, 2)
    } else {
        return Some("***".to_string());
    };
    Some(format!(
        "{}...{}",
        characters[..prefix_length].iter().collect::<String>(),
        characters[characters.len() - suffix_length..]
            .iter()
            .collect::<String>()
    ))
}

fn hex_prefix(bytes: &[u8], chars: usize) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(chars);
    for byte in bytes {
        if output.len() >= chars {
            break;
        }
        output.push(HEX[(byte >> 4) as usize] as char);
        if output.len() >= chars {
            break;
        }
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}
