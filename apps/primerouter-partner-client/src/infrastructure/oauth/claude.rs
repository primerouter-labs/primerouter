use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::oauth::{
    LlmProviderOAuthAuthUrlView, LlmProviderOAuthCredential, LlmProviderOAuthExchangeCodeRequest,
    LlmProviderOAuthFlow,
};
use crate::domain::partner_context::PartnerClientContext;
use crate::infrastructure::database::PartnerDatabase;
use crate::infrastructure::partner_config::fetch_oauth_client;

use super::claude_token::exchange_claude_token;
use super::oauth_account_display_name;
use super::session::{delete_session, oauth_session_any_claude, save_session};
use super::util::{
    code_challenge, constant_time_eq, encode_query, non_empty_string, now_unix, parse_code_input,
    random_base64_url,
};

const AUTHORIZE_URL: &str = "https://claude.com/cai/oauth/authorize";
pub(super) const REDIRECT_URI: &str = "https://platform.claude.com/oauth/code/callback";
pub(super) const DEFAULT_TOKEN_URL: &str = "https://platform.claude.com/v1/oauth/token";
const OAUTH_SCOPE: &str = "org:create_api_key user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload";
const SETUP_TOKEN_SCOPE: &str = "user:inference";

pub fn generate_claude_code_auth_url(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
) -> PartnerClientResult<LlmProviderOAuthAuthUrlView> {
    generate_auth_url(
        database,
        config,
        LlmProviderOAuthFlow::ClaudeCode,
        OAUTH_SCOPE,
    )
}

pub fn generate_claude_setup_token_auth_url(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
) -> PartnerClientResult<LlmProviderOAuthAuthUrlView> {
    generate_auth_url(
        database,
        config,
        LlmProviderOAuthFlow::ClaudeSetupToken,
        SETUP_TOKEN_SCOPE,
    )
}

pub fn exchange_claude_code(
    database: &PartnerDatabase,
    config: &crate::domain::partner_context::PartnerClientContext,
    request: LlmProviderOAuthExchangeCodeRequest,
) -> PartnerClientResult<LlmProviderOAuthCredential> {
    let user_id = config.user_id.as_str();
    let session_id = request.session_id.clone();
    let session = oauth_session_any_claude(database, user_id, &session_id)?;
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
    let is_setup_token = session.flow == LlmProviderOAuthFlow::ClaudeSetupToken.flow();
    let token = exchange_claude_token(
        config,
        &parsed.code,
        Some(state),
        &session.code_verifier,
        is_setup_token,
    )?;
    delete_session(database, user_id, &session_id)?;
    let account_id = token
        .account
        .as_ref()
        .and_then(|account| non_empty_string(account.uuid.clone()))
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::OAuthProviderAccountIdMissing,
                "Claude OAuth account id is required",
            )
        })?;
    let email = token
        .account
        .as_ref()
        .and_then(|account| non_empty_string(account.email_address.clone()));
    let organization_id = token
        .organization
        .as_ref()
        .and_then(|organization| non_empty_string(organization.uuid.clone()));
    Ok(LlmProviderOAuthCredential {
        moderation: request.moderation,
        llm_provider_code: session.llm_provider_code,
        channel_code: session.channel_code,
        label: oauth_account_display_name(request.label.as_deref(), email.as_deref(), &account_id),
        email,
        access_token: token.access_token,
        refresh_token: token.refresh_token,
        id_token: None,
        account_id: Some(account_id),
        auth_mode: if is_setup_token {
            primerouter_trust::PartnerCredentialAuthMode::ClaudeSetupToken
        } else {
            primerouter_trust::PartnerCredentialAuthMode::ClaudeOAuth
        },
        cpa_provider: None,
        cpa_auth_json: None,
        organization_id,
        access_token_expires_at_unix: Some(now_unix().saturating_add(token.expires_in.max(1))),
        access_token_expires_in_seconds: Some(token.expires_in),
        replaces_account_key: request.replaces_account_key,
        replaces_registration_id: request.replaces_registration_id,
        initial_public_route_enabled: request.initial_public_route_enabled,
    })
}

fn generate_auth_url(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    flow: LlmProviderOAuthFlow,
    scope: &str,
) -> PartnerClientResult<LlmProviderOAuthAuthUrlView> {
    let (oauth, _) = fetch_oauth_client(
        config,
        flow.llm_provider_code(),
        &[flow.channel_code()],
        false,
    )?;
    let client_id = oauth.trimmed_client_id().ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::RelayResponseDataMissing,
            "Relay partner config is missing oauthClients.anthropic.claude_oauth.clientId",
        )
    })?;
    let state = random_base64_url(32)?;
    let code_verifier = random_base64_url(32)?;
    let challenge = code_challenge(&code_verifier);
    let auth_url = format!(
        "{AUTHORIZE_URL}?{}",
        encode_query(&[
            ("code", "true"),
            ("client_id", client_id),
            ("response_type", "code"),
            ("redirect_uri", REDIRECT_URI),
            ("scope", scope),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("state", &state),
        ])
    );
    save_session(
        database,
        config.user_id.as_str(),
        flow,
        state,
        code_verifier,
        REDIRECT_URI.to_string(),
        scope.to_string(),
        auth_url,
    )
}
