use serde::Deserialize;
use std::time::Duration;

use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::partner_context::PartnerClientContext;
use crate::infrastructure::partner_config::fetch_oauth_client;

use super::openai::DEFAULT_TOKEN_URL;
use super::util::redact_token_body;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) struct OpenAiTokenResponse {
    pub(super) access_token: String,
    #[serde(default)]
    pub(super) refresh_token: Option<String>,
    #[serde(default)]
    pub(super) id_token: Option<String>,
    #[serde(default)]
    pub(super) expires_in: Option<u64>,
}

pub(super) fn exchange_openai_token(
    config: &PartnerClientContext,
    code: &str,
    code_verifier: &str,
    redirect_uri: &str,
) -> PartnerClientResult<OpenAiTokenResponse> {
    let (oauth, partner_config) = fetch_oauth_client(
        config,
        primerouter_core::protocol::ProviderId::OpenAi.as_str(),
        &[primerouter_core::protocol::channel::CODEX, "chatgpt_oauth"],
        false,
    )?;
    let client_id = oauth.trimmed_client_id().ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::RelayResponseDataMissing,
            "Relay partner config is missing oauthClients.openai.codex.clientId",
        )
    })?;
    let token_url = oauth.trimmed_token_url().unwrap_or(DEFAULT_TOKEN_URL);
    let client = super::oauth_client_builder(config)?
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::OpenAiOAuthExchangeClientInitializationFailed,
                format!("create OpenAI OAuth HTTP client: {error}"),
            )
            .with_source(error)
        })?;
    let mut request = client.post(token_url);
    if let Some(codex_version) = partner_config.client_version(primerouter_core::protocol::channel::CODEX) {
        request = request.header("User-Agent", format!("codex-cli/{codex_version}"));
    }
    let response = request
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", code_verifier),
        ])
        .send()
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::OpenAiOAuthExchangeRequestFailed,
                format!("OpenAI OAuth token request failed: {error}"),
            )
            .with_source(error)
        })?;
    let status = response.status();
    let body = response.text().map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::OpenAiOAuthExchangeResponseReadFailed,
            format!("read OpenAI OAuth response: {error}"),
        )
        .with_source(error)
    })?;
    if !status.is_success() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::OpenAiOAuthExchangeRejected,
            format!(
                "OpenAI OAuth token exchange failed: status {status}, body: {}",
                redact_token_body(&body)
            ),
        ));
    }
    serde_json::from_str(&body).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::OpenAiOAuthExchangeResponseInvalid,
            format!("decode OpenAI OAuth token response: {error}"),
        )
        .with_source(error)
    })
}
