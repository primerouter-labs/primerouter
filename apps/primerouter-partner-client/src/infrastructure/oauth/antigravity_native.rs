use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::oauth::{
    LlmProviderOAuthAuthUrlRequest, LlmProviderOAuthAuthUrlView, LlmProviderOAuthCredential,
    LlmProviderOAuthExchangeCodeRequest, LlmProviderOAuthFlow,
};
use crate::domain::partner_context::PartnerClientContext;
use crate::infrastructure::database::PartnerDatabase;
use crate::infrastructure::partner_config::fetch_oauth_client;
use reqwest::blocking::Client;
use serde::Deserialize;
use std::time::Duration;

use super::antigravity::{bind_callback, start_callback};
use super::oauth_account_display_name;
use super::session::{delete_session, oauth_session, save_session};
use super::util::{
    code_challenge, constant_time_eq, encode_query, non_empty_string, now_unix, parse_code_input,
    random_hex, redact_token_body,
};

const DEFAULT_AUTHORIZE_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const DEFAULT_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const USERINFO_URL: &str = "https://www.googleapis.com/oauth2/v2/userinfo";
const DEFAULT_OAUTH_SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform https://www.googleapis.com/auth/userinfo.email https://www.googleapis.com/auth/userinfo.profile https://www.googleapis.com/auth/cclog https://www.googleapis.com/auth/experimentsandconfigs https://www.googleapis.com/auth/aicode";

struct AntigravityOAuthConfig {
    client_id: String,
    client_secret: String,
    authorize_url: String,
    token_url: String,
    scope: String,
}

fn load_antigravity_oauth_config(
    config: &PartnerClientContext,
) -> PartnerClientResult<AntigravityOAuthConfig> {
    let (oauth, _) = fetch_oauth_client(
        config,
        LlmProviderOAuthFlow::AntigravityNative.llm_provider_code(),
        &[LlmProviderOAuthFlow::AntigravityNative.channel_code()],
        true,
    )?;
    let client_id = oauth
        .trimmed_client_id()
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::RelayResponseDataMissing,
                "Relay partner config is missing oauthClients.antigravity.antigravity_oauth.clientId",
            )
        })?
        .to_string();
    let client_secret = oauth
        .trimmed_client_secret()
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::RelayResponseDataMissing,
                "Relay partner config is missing oauthClients.antigravity.antigravity_oauth.clientSecret",
            )
        })?
        .to_string();
    Ok(AntigravityOAuthConfig {
        client_id,
        client_secret,
        authorize_url: oauth
            .trimmed_authorize_url()
            .unwrap_or(DEFAULT_AUTHORIZE_URL)
            .to_string(),
        token_url: oauth
            .trimmed_token_url()
            .unwrap_or(DEFAULT_TOKEN_URL)
            .to_string(),
        scope: oauth
            .trimmed_scope()
            .unwrap_or(DEFAULT_OAUTH_SCOPE)
            .to_string(),
    })
}

pub fn generate_antigravity_native_auth_url(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    request: LlmProviderOAuthAuthUrlRequest,
) -> PartnerClientResult<LlmProviderOAuthAuthUrlView> {
    let user_id = config.user_id.as_str();
    let oauth = load_antigravity_oauth_config(config)?;
    let (listener, redirect_uri) = bind_callback(request.redirect_uri)?;
    let state = random_hex(32)?;
    let code_verifier = random_hex(64)?;
    let query = encode_query(&[
        ("response_type", "code"),
        ("client_id", &oauth.client_id),
        ("redirect_uri", &redirect_uri),
        ("scope", &oauth.scope),
        ("access_type", "offline"),
        ("prompt", "consent"),
        ("code_challenge", &code_challenge(&code_verifier)),
        ("code_challenge_method", "S256"),
        ("state", &state),
    ]);
    let auth_url = format!("{}?{query}", oauth.authorize_url);
    let view = save_session(
        database,
        user_id,
        LlmProviderOAuthFlow::AntigravityNative,
        state.clone(),
        code_verifier,
        redirect_uri,
        oauth.scope,
        auth_url,
    )?;
    start_callback(listener, user_id, state, &view)?;
    Ok(view)
}

pub fn exchange_antigravity_native_code(
    database: &PartnerDatabase,
    config: &crate::domain::partner_context::PartnerClientContext,
    request: LlmProviderOAuthExchangeCodeRequest,
) -> PartnerClientResult<LlmProviderOAuthCredential> {
    let user_id = config.user_id.as_str();
    let session = oauth_session(
        database,
        user_id,
        &request.session_id,
        LlmProviderOAuthFlow::AntigravityNative,
    )?;
    let parsed = parse_code_input(&request.code, request.state.as_deref())?;
    let state = parsed.state.as_deref().ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::OAuthStateMissing,
            "oauth state is required",
        )
    })?;
    if !constant_time_eq(state.as_bytes(), session.state.as_bytes()) {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::OAuthStateMismatch,
            "invalid oauth state",
        ));
    }
    let redirect_uri = request
        .redirect_uri
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(session.redirect_uri.as_str());
    let token = exchange_google_token(config, &parsed.code, &session.code_verifier, redirect_uri)?;
    let userinfo = fetch_google_userinfo(config, &token.access_token)?;
    delete_session(database, user_id, &request.session_id)?;

    let email = non_empty_string(userinfo.email);
    let account_id = non_empty_string(Some(userinfo.id))
        .or_else(|| email.as_deref().map(|value| value.to_ascii_lowercase()))
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::OAuthProviderAccountIdMissing,
                "Google userinfo did not return account identity or email",
            )
        })?;
    let now = now_unix();
    let expires_in = token.expires_in.filter(|seconds| *seconds > 0);
    let expires_at = expires_in.map(|seconds| now.saturating_add(seconds));
    Ok(LlmProviderOAuthCredential {
        moderation: request.moderation,
        llm_provider_code: session.llm_provider_code,
        channel_code: session.channel_code,
        label: oauth_account_display_name(request.label.as_deref(), email.as_deref(), &account_id),
        email,
        access_token: token.access_token,
        refresh_token: non_empty_string(token.refresh_token),
        id_token: non_empty_string(token.id_token),
        account_id: Some(account_id),
        auth_mode: primerouter_trust::PartnerCredentialAuthMode::AntigravityOAuth,
        cpa_provider: None,
        cpa_auth_json: None,
        organization_id: None,
        access_token_expires_at_unix: expires_at,
        access_token_expires_in_seconds: expires_in,
        replaces_account_key: non_empty_string(request.replaces_account_key),
        replaces_registration_id: non_empty_string(request.replaces_registration_id),
        initial_public_route_enabled: request.initial_public_route_enabled,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct GoogleTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct GoogleUserInfoResponse {
    id: String,
    #[serde(default)]
    email: Option<String>,
}

fn oauth_http_client(
    config: &crate::domain::partner_context::PartnerClientContext,
) -> PartnerClientResult<Client> {
    super::oauth_client_builder(config)?
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::OpenAiOAuthExchangeClientInitializationFailed,
                format!("create Antigravity OAuth HTTP client: {error}"),
            )
            .with_source(error)
        })
}

fn exchange_google_token(
    config: &PartnerClientContext,
    code: &str,
    code_verifier: &str,
    redirect_uri: &str,
) -> PartnerClientResult<GoogleTokenResponse> {
    let oauth = load_antigravity_oauth_config(config)?;
    let client = oauth_http_client(config)?;
    let response = client
        .post(&oauth.token_url)
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", oauth.client_id.as_str()),
            ("client_secret", oauth.client_secret.as_str()),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", code_verifier),
        ])
        .send()
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::OpenAiOAuthExchangeRequestFailed,
                format!("Antigravity OAuth token request failed: {error}"),
            )
            .with_source(error)
        })?;
    let status = response.status();
    let body = response.text().map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::OpenAiOAuthExchangeResponseReadFailed,
            format!("read Antigravity OAuth token response: {error}"),
        )
        .with_source(error)
    })?;
    if !status.is_success() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::OpenAiOAuthExchangeRejected,
            format!(
                "Antigravity OAuth token exchange failed: status {status}, body: {}",
                redact_token_body(&body)
            ),
        ));
    }
    serde_json::from_str(&body).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::OpenAiOAuthExchangeResponseInvalid,
            format!("decode Antigravity OAuth token response: {error}"),
        )
        .with_source(error)
    })
}

fn fetch_google_userinfo(
    config: &crate::domain::partner_context::PartnerClientContext,
    access_token: &str,
) -> PartnerClientResult<GoogleUserInfoResponse> {
    let client = oauth_http_client(config)?;
    let response = client
        .get(USERINFO_URL)
        .bearer_auth(access_token)
        .send()
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::OpenAiOAuthExchangeRequestFailed,
                format!("Antigravity OAuth userinfo request failed: {error}"),
            )
            .with_source(error)
        })?;
    let status = response.status();
    let body = response.text().map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::OpenAiOAuthExchangeResponseReadFailed,
            format!("read Antigravity OAuth userinfo response: {error}"),
        )
        .with_source(error)
    })?;
    if !status.is_success() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::OpenAiOAuthExchangeRejected,
            format!(
                "Antigravity OAuth userinfo failed: status {status}, body: {}",
                redact_token_body(&body)
            ),
        ));
    }
    serde_json::from_str(&body).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::OpenAiOAuthExchangeResponseInvalid,
            format!("decode Antigravity OAuth userinfo response: {error}"),
        )
        .with_source(error)
    })
}
