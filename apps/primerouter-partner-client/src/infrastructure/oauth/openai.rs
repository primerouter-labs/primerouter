use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::oauth::{
    LlmProviderOAuthAuthUrlRequest, LlmProviderOAuthAuthUrlView, LlmProviderOAuthCredential,
    LlmProviderOAuthExchangeCodeRequest, LlmProviderOAuthFlow,
};
use crate::domain::partner_context::PartnerClientContext;
use crate::infrastructure::database::PartnerDatabase;
use crate::infrastructure::partner_config::fetch_oauth_client;

use super::oauth_account_display_name;
use super::openai_token::exchange_openai_token;
use super::session::{delete_session, oauth_session, save_session};
use super::util::{
    code_challenge, constant_time_eq, decode_jwt_payload, encode_query, now_unix, parse_code_input,
    random_hex, string_field,
};

pub(super) const DEFAULT_TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
const DEFAULT_AUTHORIZE_URL: &str = "https://auth.openai.com/oauth/authorize";
const DEFAULT_REDIRECT_URI: &str = "http://localhost:1455/auth/callback";
pub(super) const DEFAULT_SCOPES: &str = "openid profile email offline_access";

pub fn generate_openai_codex_auth_url(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    request: LlmProviderOAuthAuthUrlRequest,
) -> PartnerClientResult<LlmProviderOAuthAuthUrlView> {
    let (oauth, _) = fetch_oauth_client(
        config,
        LlmProviderOAuthFlow::OpenAiCodex.llm_provider_code(),
        &[LlmProviderOAuthFlow::OpenAiCodex.channel_code(), "chatgpt_oauth"],
        false,
    )?;
    let client_id = oauth.trimmed_client_id().ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::RelayResponseDataMissing,
            "Relay partner config is missing oauthClients.openai.codex.clientId",
        )
    })?;
    let authorize_url = oauth
        .trimmed_authorize_url()
        .unwrap_or(DEFAULT_AUTHORIZE_URL);
    let redirect_uri = request
        .redirect_uri
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_REDIRECT_URI.to_string());
    let state = random_hex(32)?;
    let code_verifier = random_hex(64)?;
    let auth_url = build_auth_url(
        authorize_url,
        client_id,
        &state,
        &code_challenge(&code_verifier),
        &redirect_uri,
    );
    save_session(
        database,
        config.user_id.as_str(),
        LlmProviderOAuthFlow::OpenAiCodex,
        state,
        code_verifier,
        redirect_uri,
        DEFAULT_SCOPES.to_string(),
        auth_url,
    )
}

pub fn exchange_openai_codex_code(
    database: &PartnerDatabase,
    config: &crate::domain::partner_context::PartnerClientContext,
    request: LlmProviderOAuthExchangeCodeRequest,
) -> PartnerClientResult<LlmProviderOAuthCredential> {
    let user_id = config.user_id.as_str();
    let session = oauth_session(
        database,
        user_id,
        &request.session_id,
        LlmProviderOAuthFlow::OpenAiCodex,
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
    let token = exchange_openai_token(config, &parsed.code, &session.code_verifier, redirect_uri)?;
    delete_session(database, user_id, &request.session_id)?;
    let token_claims = token
        .id_token
        .as_deref()
        .and_then(decode_jwt_payload)
        .or_else(|| decode_jwt_payload(&token.access_token));
    let openai_auth_claims = token_claims
        .as_ref()
        .and_then(|claims| claims.get("https://api.openai.com/auth"));
    let account_id = string_field(openai_auth_claims, "chatgpt_account_id")
        .or_else(|| string_field(token_claims.as_ref(), "chatgpt_account_id"))
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::OAuthProviderAccountIdMissing,
                "OpenAI OAuth account id is required",
            )
        })?;
    let email = string_field(token_claims.as_ref(), "email");
    Ok(LlmProviderOAuthCredential {
        moderation: request.moderation,
        llm_provider_code: session.llm_provider_code,
        channel_code: session.channel_code,
        label: oauth_account_display_name(request.label.as_deref(), email.as_deref(), &account_id),
        email,
        access_token: token.access_token,
        refresh_token: token.refresh_token,
        id_token: token.id_token,
        account_id: Some(account_id),
        auth_mode: primerouter_trust::PartnerCredentialAuthMode::Codex,
        cpa_provider: None,
        cpa_auth_json: None,
        organization_id: None,
        access_token_expires_at_unix: token
            .expires_in
            .map(|value| now_unix().saturating_add(value.max(1))),
        access_token_expires_in_seconds: token.expires_in,
        replaces_account_key: request.replaces_account_key,
        replaces_registration_id: request.replaces_registration_id,
        initial_public_route_enabled: request.initial_public_route_enabled,
    })
}

fn build_auth_url(
    authorize_url: &str,
    client_id: &str,
    state: &str,
    challenge: &str,
    redirect_uri: &str,
) -> String {
    let params = [
        ("response_type", "code"),
        ("client_id", client_id),
        ("redirect_uri", redirect_uri),
        ("scope", DEFAULT_SCOPES),
        ("state", state),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("id_token_add_organizations", "true"),
        ("codex_cli_simplified_flow", "true"),
    ];
    format!("{authorize_url}?{}", encode_query(&params))
}
