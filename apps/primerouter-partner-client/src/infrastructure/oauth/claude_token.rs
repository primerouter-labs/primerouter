use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;

use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::partner_context::PartnerClientContext;
use crate::infrastructure::partner_config::fetch_oauth_client;

use super::claude::{DEFAULT_TOKEN_URL, REDIRECT_URI};
use super::util::redact_token_body;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) struct ClaudeTokenResponse {
    pub(super) access_token: String,
    #[serde(default)]
    pub(super) refresh_token: Option<String>,
    #[serde(default)]
    pub(super) expires_in: u64,
    #[serde(default)]
    pub(super) account: Option<ClaudeAccountInfo>,
    #[serde(default)]
    pub(super) organization: Option<ClaudeOrganizationInfo>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) struct ClaudeOrganizationInfo {
    #[serde(default)]
    pub(super) uuid: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) struct ClaudeAccountInfo {
    #[serde(default)]
    pub(super) uuid: Option<String>,
    #[serde(default)]
    pub(super) email_address: Option<String>,
}

pub(super) fn exchange_claude_token(
    config: &PartnerClientContext,
    code: &str,
    state: Option<&str>,
    code_verifier: &str,
    is_setup_token: bool,
) -> PartnerClientResult<ClaudeTokenResponse> {
    let (oauth, _) = fetch_oauth_client(
        config,
        primerouter_core::protocol::ProviderId::Anthropic.as_str(),
        &[primerouter_core::protocol::channel::CLAUDE_OAUTH],
        false,
    )?;
    let client_id = oauth.trimmed_client_id().ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::RelayResponseDataMissing,
            "Relay partner config is missing oauthClients.anthropic.claude_oauth.clientId",
        )
    })?;
    let token_url = oauth.trimmed_token_url().unwrap_or(DEFAULT_TOKEN_URL);
    let mut body = serde_json::json!({
        "code": code,
        "grant_type": "authorization_code",
        "client_id": client_id,
        "redirect_uri": REDIRECT_URI,
        "code_verifier": code_verifier,
    });
    if let Some(state) = state.map(str::trim).filter(|value| !value.is_empty()) {
        body["state"] = Value::String(state.to_string());
    }
    if is_setup_token {
        body["expires_in"] = Value::from(31_536_000_u64);
    }
    let client = super::oauth_client_builder(config)?
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::ClaudeOAuthExchangeClientInitializationFailed,
                format!("create Claude OAuth HTTP client: {error}"),
            )
            .with_source(error)
        })?;
    let body_bytes = serde_json::to_vec(&body).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::ClaudeOAuthExchangeRequestSerializationFailed,
            format!("encode Claude OAuth request: {error}"),
        )
        .with_source(error)
    })?;
    let response = client
        .post(token_url)
        .header("Accept", "application/json, text/plain, */*")
        .header("Content-Type", "application/json")
        .header("User-Agent", "axios/1.13.6")
        .body(body_bytes)
        .send()
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::ClaudeOAuthExchangeRequestFailed,
                format!("Claude OAuth token request failed: {error}"),
            )
            .with_source(error)
        })?;
    let status = response.status();
    let response_body = response.text().map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::ClaudeOAuthExchangeResponseReadFailed,
            format!("read Claude OAuth response: {error}"),
        )
        .with_source(error)
    })?;
    if !status.is_success() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::ClaudeOAuthExchangeRejected,
            format!(
                "Claude OAuth token exchange failed: status {status}, body: {}",
                redact_token_body(&response_body)
            ),
        ));
    }
    serde_json::from_str(&response_body).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::ClaudeOAuthExchangeResponseInvalid,
            format!("decode Claude OAuth token response: {error}"),
        )
        .with_source(error)
    })
}
