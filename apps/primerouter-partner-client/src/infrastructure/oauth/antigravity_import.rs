use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::oauth::{
    AntigravityCredentialImportFormat, AntigravityCredentialImportRequest,
    LlmProviderOAuthCredential,
};
use crate::domain::partner_context::PartnerClientContext;
use crate::infrastructure::database::PartnerDatabase;

use primerouter_core::protocol::{ProviderId, channel};

use super::oauth_account_display_name;
use super::util::{non_empty_string, now_unix};
use super::worker_import::import_oauth_credential_via_worker;

pub fn import_antigravity_credential(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    request: AntigravityCredentialImportRequest,
) -> PartnerClientResult<LlmProviderOAuthCredential> {
    let content = request.content.trim().to_string();
    if content.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialTokenMissing,
            "Antigravity credential import content is required",
        ));
    }

    match request.format {
        AntigravityCredentialImportFormat::RefreshToken => {
            import_refresh_token(database, config, &content, request)
        }
    }
}

fn import_refresh_token(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    refresh_token: &str,
    request: AntigravityCredentialImportRequest,
) -> PartnerClientResult<LlmProviderOAuthCredential> {
    let resolved = import_oauth_credential_via_worker(
        database,
        config,
        ProviderId::Antigravity.as_str(),
        None,
        Some(refresh_token),
    )?;
    let access_token = non_empty_string(Some(resolved.access_token)).ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::OpenAiOAuthExchangeResponseInvalid,
            "Worker Antigravity OAuth import returned an empty access token",
        )
    })?;
    let account_id = non_empty_string(resolved.account_id).ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::OAuthProviderAccountIdMissing,
            "Google userinfo did not return account identity",
        )
    })?;
    let email = non_empty_string(resolved.email);
    let final_refresh_token =
        non_empty_string(resolved.refresh_token).or_else(|| Some(refresh_token.to_string()));
    let id_token = non_empty_string(resolved.id_token);
    let expires_in = resolved.expires_in.filter(|seconds| *seconds > 0);
    let expires_at = expires_in.map(|seconds| now_unix().saturating_add(seconds));

    Ok(LlmProviderOAuthCredential {
        moderation: request.moderation,
        llm_provider_code: ProviderId::Antigravity.as_str().to_string(),
        channel_code: channel::ANTIGRAVITY_OAUTH.to_string(),
        label: oauth_account_display_name(request.label.as_deref(), email.as_deref(), &account_id),
        email,
        access_token,
        refresh_token: final_refresh_token,
        id_token,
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

pub(crate) fn resolve_antigravity_provision_request(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    request: &mut ProvisionCredentialRequest,
    now: u64,
) -> PartnerClientResult<()> {
    request.normalize_secret_text();
    let at_empty = request.access_token.is_empty();
    let exp = request.access_token_expires_at_unix;
    let exp_is_zero = exp == Some(0);
    let at_expired = exp.is_some_and(|value| value <= now);
    let at_known_expired = exp.is_some_and(|value| value > 0 && value <= now);
    let account_id_missing = request
        .account_id
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty);

    if !at_empty && !at_expired && !account_id_missing {
        return Ok(());
    }

    let rt_opt = request.refresh_token.as_deref();
    let at_opt = if at_empty || (at_known_expired && rt_opt.is_some()) {
        None
    } else {
        Some(request.access_token.as_str())
    };
    let resolved = import_oauth_credential_via_worker(
        database,
        config,
        ProviderId::Antigravity.as_str(),
        at_opt,
        rt_opt,
    )?;
    let new_at = non_empty_string(Some(resolved.access_token)).ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::OpenAiOAuthExchangeResponseInvalid,
            "Worker Antigravity OAuth import returned an empty access token",
        )
    })?;
    let refreshed = request.access_token != new_at;
    request.access_token = new_at;
    if let Some(rt) = non_empty_string(resolved.refresh_token) {
        request.refresh_token = Some(rt);
    }
    if let Some(id_token) = non_empty_string(resolved.id_token) {
        request.id_token = Some(id_token);
    }
    if let Some(account_id) = non_empty_string(resolved.account_id) {
        request.account_id = Some(account_id);
    }
    if let Some(email) = non_empty_string(resolved.email) {
        request.email = Some(email);
    }
    if let Some(expires_in) = resolved.expires_in.filter(|seconds| *seconds > 0) {
        request.access_token_expires_in_seconds = Some(expires_in);
        request.access_token_expires_at_unix = Some(now_unix().saturating_add(expires_in));
    } else if refreshed || exp_is_zero || request.access_token_expires_at_unix.is_none() {
        request.access_token_expires_at_unix = None;
        request.access_token_expires_in_seconds = None;
    }
    Ok(())
}
