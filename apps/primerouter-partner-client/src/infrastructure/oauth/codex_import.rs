use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::Value;

use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::oauth::{
    LlmProviderOAuthCredential, OpenAiCodexCredentialImportFormat,
    OpenAiCodexCredentialImportRequest,
};
use crate::domain::partner_context::PartnerClientContext;
use crate::infrastructure::database::PartnerDatabase;

use super::util::now_unix;
use super::worker_import::import_oauth_credential_via_worker;
use super::{
    extract_token_expiry_unix, json_str, json_str_from, normalized_account_type,
    normalized_platform, unwrap_single_account_json,
};

const CODEX_PAT_WHOAMI_URL: &str =
    "https://auth.openai.com/api/accounts/v1/user-auth-credential/whoami";

#[derive(Debug, Default)]
struct CodexTokenSet {
    access_token: Option<String>,
    refresh_token: Option<String>,
    id_token: Option<String>,
    account_id: Option<String>,
    email: Option<String>,
    expires_at: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct CodexPatWhoAmI {
    email: String,
    chatgpt_user_id: String,
    chatgpt_account_id: String,
    chatgpt_account_is_fedramp: bool,
}

pub fn import_openai_codex_credential(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    mut request: OpenAiCodexCredentialImportRequest,
) -> PartnerClientResult<LlmProviderOAuthCredential> {
    let content = request.content.trim().to_string();
    if content.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CodexCredentialImportContentMissing,
            "Codex credential import content is required",
        ));
    }

    let tokens = match request.format {
        OpenAiCodexCredentialImportFormat::Token if content.starts_with("at-") => {
            return import_pat(config, &content, request);
        }
        OpenAiCodexCredentialImportFormat::RefreshToken => {
            return import_refresh_token(database, config, &content, request);
        }
        OpenAiCodexCredentialImportFormat::Token => CodexTokenSet {
            access_token: Some(content),
            ..CodexTokenSet::default()
        },
        OpenAiCodexCredentialImportFormat::AuthJson => {
            return import_auth_json(database, config, &content, &mut request);
        }
    };
    import_session(tokens, request)
}

fn import_auth_json(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    content: &str,
    request: &mut OpenAiCodexCredentialImportRequest,
) -> PartnerClientResult<LlmProviderOAuthCredential> {
    let raw: Value = serde_json::from_str(content).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::CodexCredentialImportJsonInvalid,
            format!("decode Codex auth.json: {error}"),
        )
        .with_source(error)
    })?;
    let record = unwrap_single_account_json(raw, "Codex")?;

    let credentials_obj = record.get("credentials").and_then(Value::as_object);
    let tokens_nested_obj = record.get("tokens").and_then(Value::as_object);
    let extra_obj = record.get("extra").and_then(Value::as_object);
    let token_obj = credentials_obj
        .or(tokens_nested_obj)
        .or_else(|| record.get("oauth").and_then(Value::as_object))
        .unwrap_or(&record);
    let is_sub2api = credentials_obj.is_some();

    let account_type = normalized_account_type(&record, token_obj);
    if let Some(kind) = account_type.as_deref()
        && !matches!(kind, "oauth" | "codex")
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CodexCredentialImportJsonInvalid,
            format!("unsupported Codex auth JSON account type '{kind}'"),
        ));
    }
    if let Some(platform) = normalized_platform(&record, token_obj)
        && !matches!(platform.as_str(), "openai" | "chatgpt" | "codex")
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CodexCredentialImportJsonInvalid,
            format!("Codex auth JSON platform '{platform}' is not OpenAI"),
        ));
    }

    let auth_mode = json_str_from(
        &[Some(token_obj), Some(&record), extra_obj],
        &[
            "auth_mode",
            "authMode",
            "openai_auth_mode",
            "openaiAuthMode",
        ],
    );
    if auth_mode.as_deref().is_some_and(|mode| {
        mode.eq_ignore_ascii_case("apikey") || mode.eq_ignore_ascii_case("api_key")
    }) {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CodexCredentialImportJsonInvalid,
            "Codex auth JSON uses API key mode instead of OAuth/PAT",
        ));
    }

    let access_token = json_str_from(
        &[Some(token_obj), Some(&record)],
        &["access_token", "accessToken", "access", "token"],
    );
    let refresh_token = json_str_from(
        &[Some(token_obj), Some(&record)],
        &["refresh_token", "refreshToken"],
    );
    let id_token = json_str_from(&[Some(token_obj), Some(&record)], &["id_token", "idToken"]);
    let account_id = json_str_from(
        &[Some(token_obj), Some(&record), extra_obj],
        &[
            "account_id",
            "accountId",
            "chatgpt_account_id",
            "chatgptAccountId",
        ],
    );
    let email = json_str_from(
        &[Some(&record), Some(token_obj), extra_obj],
        &[
            "email",
            "email_address",
            "emailAddress",
            "user_email",
            "userEmail",
        ],
    );
    let expires_at = extract_token_expiry_unix(&record, token_obj, is_sub2api);
    let json_label = json_str(&record, &["label", "name", "accountName", "account_name"]);
    if request
        .label
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty)
    {
        request.label = json_label;
    }

    let is_pat = auth_mode.as_deref().is_some_and(|mode| {
        mode.eq_ignore_ascii_case("personal_access_token") || mode.eq_ignore_ascii_case("codexPat")
    }) || access_token
        .as_deref()
        .is_some_and(|token| token.starts_with("at-"));
    if is_pat {
        let token = access_token.ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::CodexCredentialImportAccessTokenMissing,
                "Codex PAT access token is missing",
            )
        })?;
        return import_pat(config, &token, request.clone());
    }

    match access_token.as_deref() {
        None => {
            if let Some(rt) = refresh_token.as_deref() {
                return import_refresh_token(database, config, rt, request.clone());
            }
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::CodexCredentialImportAccessTokenMissing,
                "Codex access token is missing",
            ));
        }
        Some(at) => match decode_jwt_claims(at) {
            Err(error) => {
                if let Some(rt) = refresh_token.as_deref() {
                    return import_refresh_token(database, config, rt, request.clone());
                }
                return Err(error);
            }
            Ok(access_claims) => {
                let id_claims = match id_token.as_deref() {
                    Some(token) => match decode_jwt_claims(token) {
                        Ok(claims) => Some(claims),
                        Err(error) => {
                            if let Some(rt) = refresh_token.as_deref() {
                                return import_refresh_token(database, config, rt, request.clone());
                            }
                            return Err(error);
                        }
                    },
                    None => None,
                };
                let token_account_id = openai_claim(&access_claims, "chatgpt_account_id")
                    .or_else(|| openai_claim_opt(id_claims.as_ref(), "chatgpt_account_id"));
                if let (Some(imported), Some(claimed)) =
                    (account_id.as_deref(), token_account_id.as_deref())
                    && imported != claimed
                {
                    return Err(PartnerClientError::new(
                        PartnerClientApiStatus::CodexCredentialImportAccountIdMismatch,
                        "Codex auth.json account id does not match the access token",
                    ));
                }
                let effective_account_id = account_id.as_deref().or(token_account_id.as_deref());
                let effective_exp = access_claims
                    .get("exp")
                    .and_then(Value::as_u64)
                    .filter(|value| *value > 0)
                    .or(expires_at);
                let is_expired = effective_exp.is_some_and(|exp| exp <= now_unix());
                if (effective_account_id.is_none() || is_expired)
                    && let Some(rt) = refresh_token.as_deref()
                {
                    return import_refresh_token(database, config, rt, request.clone());
                }
            }
        },
    }

    import_session(
        CodexTokenSet {
            access_token,
            refresh_token,
            id_token,
            account_id,
            email,
            expires_at,
        },
        request.clone(),
    )
}

fn import_refresh_token(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    refresh_token: &str,
    request: OpenAiCodexCredentialImportRequest,
) -> PartnerClientResult<LlmProviderOAuthCredential> {
    let tokens = import_oauth_credential_via_worker(
        database,
        config,
        primerouter_core::protocol::ProviderId::OpenAi.as_str(),
        None,
        Some(refresh_token),
    )?;
    let expires_in = tokens.expires_in.filter(|seconds| *seconds > 0);
    let mut credential = import_session(
        CodexTokenSet {
            access_token: Some(tokens.access_token),
            refresh_token: tokens
                .refresh_token
                .or_else(|| Some(refresh_token.to_string())),
            id_token: tokens.id_token,
            account_id: tokens.account_id,
            email: tokens.email,
            expires_at: None,
        },
        request,
    )?;
    credential.access_token_expires_in_seconds = expires_in;
    if let Some(seconds) = expires_in {
        credential.access_token_expires_at_unix = Some(now_unix().saturating_add(seconds));
    }
    Ok(credential)
}

fn import_session(
    tokens: CodexTokenSet,
    request: OpenAiCodexCredentialImportRequest,
) -> PartnerClientResult<LlmProviderOAuthCredential> {
    let access_token = required_secret(
        tokens.access_token,
        PartnerClientApiStatus::CodexCredentialImportAccessTokenMissing,
        "Codex access token is missing",
    )?;
    let access_claims = decode_jwt_claims(&access_token)?;
    let id_token = optional_secret(tokens.id_token);
    let id_claims = id_token.as_deref().map(decode_jwt_claims).transpose()?;

    let token_account_id = openai_claim(&access_claims, "chatgpt_account_id")
        .or_else(|| openai_claim_opt(id_claims.as_ref(), "chatgpt_account_id"));
    let imported_account_id = optional_secret(tokens.account_id);
    if let (Some(imported), Some(claimed)) =
        (imported_account_id.as_deref(), token_account_id.as_deref())
        && imported != claimed
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CodexCredentialImportAccountIdMismatch,
            "Codex auth.json account id does not match the access token",
        ));
    }
    let account_id = imported_account_id.or(token_account_id).ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::CodexCredentialImportAccountIdMissing,
            "Codex account identity is missing from auth.json and token claims",
        )
    })?;
    let email = string_claim(id_claims.as_ref(), "email")
        .or_else(|| string_claim(Some(&access_claims), "email"))
        .or_else(|| optional_secret(tokens.email));
    let expires_at = access_claims
        .get("exp")
        .and_then(Value::as_u64)
        .filter(|value| *value > 0)
        .or(tokens.expires_at);
    let label = account_display_name(request.label.as_deref(), email.as_deref(), &account_id);

    Ok(LlmProviderOAuthCredential {
        moderation: request.moderation,
        llm_provider_code: primerouter_core::protocol::ProviderId::OpenAi
            .as_str()
            .to_string(),
        channel_code: primerouter_core::protocol::channel::CODEX.to_string(),
        label,
        email,
        access_token,
        refresh_token: optional_secret(tokens.refresh_token),
        id_token,
        account_id: Some(account_id),
        auth_mode: primerouter_trust::PartnerCredentialAuthMode::Codex,
        cpa_provider: None,
        cpa_auth_json: None,
        organization_id: None,
        access_token_expires_at_unix: expires_at,
        access_token_expires_in_seconds: None,
        replaces_account_key: request.replaces_account_key,
        replaces_registration_id: request.replaces_registration_id,
        initial_public_route_enabled: request.initial_public_route_enabled,
    })
}

pub(crate) fn resolve_codex_provision_request(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    request: &mut ProvisionCredentialRequest,
    now: u64,
) -> PartnerClientResult<()> {
    request.normalize_secret_text();
    if request.access_token.is_empty() {
        let rt = request.refresh_token.clone().ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::CodexCredentialImportAccessTokenMissing,
                "Codex access token is missing",
            )
        })?;
        refresh_codex_provision_request(database, config, request, &rt)?;
        return Ok(());
    }

    let account_id_missing = request
        .account_id
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty);
    let email_missing = request
        .email
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty);
    let expiry_missing = request
        .access_token_expires_at_unix
        .is_none_or(|value| value == 0);
    let at_known_expired = request
        .access_token_expires_at_unix
        .is_some_and(|exp| exp > 0 && exp <= now);

    if !account_id_missing && !email_missing && !expiry_missing && !at_known_expired {
        return Ok(());
    }

    match decode_jwt_claims(&request.access_token) {
        Ok(access_claims) => {
            let id_claims = request
                .id_token
                .as_deref()
                .and_then(|token| decode_jwt_claims(token).ok());
            apply_codex_jwt_claims(request, &access_claims, id_claims.as_ref())?;
            let still_missing_account_id = request
                .account_id
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty);
            let still_expired = request
                .access_token_expires_at_unix
                .is_some_and(|exp| exp > 0 && exp <= now);
            if (still_missing_account_id || still_expired)
                && let Some(rt) = request.refresh_token.clone()
            {
                refresh_codex_provision_request(database, config, request, &rt)?;
            }
            Ok(())
        }
        Err(error) => {
            if let Some(rt) = request.refresh_token.clone() {
                refresh_codex_provision_request(database, config, request, &rt)?;
                return Ok(());
            }
            if let Some(id_claims) = request
                .id_token
                .as_deref()
                .and_then(|token| decode_jwt_claims(token).ok())
            {
                apply_codex_jwt_claims(request, &id_claims, Some(&id_claims))?;
            }
            if request
                .account_id
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty)
            {
                return Err(error);
            }
            Ok(())
        }
    }
}

fn refresh_codex_provision_request(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    request: &mut ProvisionCredentialRequest,
    refresh_token: &str,
) -> PartnerClientResult<()> {
    let resolved = import_oauth_credential_via_worker(
        database,
        config,
        primerouter_core::protocol::ProviderId::OpenAi.as_str(),
        None,
        Some(refresh_token),
    )?;
    let new_at = non_empty(resolved.access_token).ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::OpenAiOAuthExchangeResponseInvalid,
            "Worker Codex OAuth import returned an empty access token",
        )
    })?;
    request.access_token = new_at;
    request.refresh_token =
        optional_secret(resolved.refresh_token).or_else(|| Some(refresh_token.to_string()));
    if let Some(id_token) = optional_secret(resolved.id_token) {
        request.id_token = Some(id_token);
    }
    if let Some(expires_in) = resolved.expires_in.filter(|seconds| *seconds > 0) {
        request.access_token_expires_in_seconds = Some(expires_in);
        request.access_token_expires_at_unix = Some(now_unix().saturating_add(expires_in));
    } else {
        request.access_token_expires_at_unix = None;
        request.access_token_expires_in_seconds = None;
    }
    let access_claims = decode_jwt_claims(&request.access_token)?;
    let id_claims = request
        .id_token
        .as_deref()
        .and_then(|token| decode_jwt_claims(token).ok());
    apply_codex_jwt_claims(request, &access_claims, id_claims.as_ref())
}

fn apply_codex_jwt_claims(
    request: &mut ProvisionCredentialRequest,
    access_claims: &Value,
    id_claims: Option<&Value>,
) -> PartnerClientResult<()> {
    let claimed_account_id = openai_claim(access_claims, "chatgpt_account_id")
        .or_else(|| openai_claim_opt(id_claims, "chatgpt_account_id"));
    let existing_account_id = request
        .account_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if let (Some(existing), Some(claimed)) = (existing_account_id, claimed_account_id.as_deref())
        && existing != claimed
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CodexCredentialImportAccountIdMismatch,
            "Codex auth.json account id does not match the access token",
        ));
    }
    if existing_account_id.is_none()
        && let Some(claimed) = claimed_account_id
    {
        request.account_id = Some(claimed);
    }
    if request
        .email
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty)
        && let Some(email) =
            string_claim(id_claims, "email").or_else(|| string_claim(Some(access_claims), "email"))
    {
        request.email = Some(email);
    }
    if request
        .access_token_expires_at_unix
        .is_none_or(|value| value == 0)
        && let Some(exp) = access_claims
            .get("exp")
            .and_then(Value::as_u64)
            .filter(|value| *value > 0)
    {
        request.access_token_expires_at_unix = Some(exp);
    }
    Ok(())
}

pub(crate) fn resolve_codex_pat_provision_request(
    config: &PartnerClientContext,
    request: &mut ProvisionCredentialRequest,
) -> PartnerClientResult<()> {
    request.normalize_secret_text();
    if request.access_token.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialTokenMissing,
            "Codex PAT access token is missing",
        ));
    }
    if request
        .account_id
        .as_deref()
        .map(str::trim)
        .is_some_and(|value| !value.is_empty())
    {
        return Ok(());
    }
    let whoami = validate_pat(config, &request.access_token)?;
    let account_id = non_empty(whoami.chatgpt_account_id).ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::CodexPatValidationResponseInvalid,
            "Codex PAT validation response is missing chatgpt_account_id",
        )
    })?;
    let email = non_empty(whoami.email).ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::CodexPatValidationResponseInvalid,
            "Codex PAT validation response is missing email",
        )
    })?;
    if non_empty(whoami.chatgpt_user_id).is_none() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CodexPatValidationResponseInvalid,
            "Codex PAT validation response is missing chatgpt_user_id",
        ));
    }
    let _fedramp = whoami.chatgpt_account_is_fedramp;
    request.account_id = Some(account_id);
    if request
        .email
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty)
    {
        request.email = Some(email);
    }
    Ok(())
}

fn import_pat(
    config: &PartnerClientContext,
    access_token: &str,
    request: OpenAiCodexCredentialImportRequest,
) -> PartnerClientResult<LlmProviderOAuthCredential> {
    let whoami = validate_pat(config, access_token)?;
    let account_id = non_empty(whoami.chatgpt_account_id).ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::CodexPatValidationResponseInvalid,
            "Codex PAT validation response is missing chatgpt_account_id",
        )
    })?;
    let email = non_empty(whoami.email).ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::CodexPatValidationResponseInvalid,
            "Codex PAT validation response is missing email",
        )
    })?;
    if non_empty(whoami.chatgpt_user_id).is_none() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CodexPatValidationResponseInvalid,
            "Codex PAT validation response is missing chatgpt_user_id",
        ));
    }
    let _fedramp = whoami.chatgpt_account_is_fedramp;
    let label = account_display_name(request.label.as_deref(), Some(&email), &account_id);

    Ok(LlmProviderOAuthCredential {
        moderation: request.moderation,
        llm_provider_code: primerouter_core::protocol::ProviderId::OpenAi
            .as_str()
            .to_string(),
        channel_code: primerouter_core::protocol::channel::CODEX.to_string(),
        label,
        email: Some(email),
        access_token: access_token.to_string(),
        refresh_token: None,
        id_token: None,
        account_id: Some(account_id),
        auth_mode: primerouter_trust::PartnerCredentialAuthMode::CodexPat,
        cpa_provider: None,
        cpa_auth_json: None,
        organization_id: None,
        access_token_expires_at_unix: None,
        access_token_expires_in_seconds: None,
        replaces_account_key: request.replaces_account_key,
        replaces_registration_id: request.replaces_registration_id,
        initial_public_route_enabled: request.initial_public_route_enabled,
    })
}

fn validate_pat(
    config: &PartnerClientContext,
    access_token: &str,
) -> PartnerClientResult<CodexPatWhoAmI> {
    validate_pat_at(config, access_token, CODEX_PAT_WHOAMI_URL)
}

fn validate_pat_at(
    config: &PartnerClientContext,
    access_token: &str,
    url: &str,
) -> PartnerClientResult<CodexPatWhoAmI> {
    let client = super::oauth_client_builder(config)?
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::CodexPatClientInitializationFailed,
                format!("create Codex PAT validation client: {error}"),
            )
            .with_source(error)
        })?;
    let response = client
        .get(url)
        .bearer_auth(access_token)
        .header("Accept", "application/json")
        .header("Originator", "codex_cli_rs")
        .header("User-Agent", "codex-cli/0.149.0")
        .send()
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::CodexPatValidationRequestFailed,
                format!("Codex PAT validation request failed: {error}"),
            )
            .with_source(error)
        })?;
    let status = response.status();
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CodexPatInvalid,
            "Codex PAT is invalid or expired",
        ));
    }
    if !status.is_success() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CodexPatValidationRejected,
            format!("Codex PAT validation returned HTTP {}", status.as_u16()),
        ));
    }
    response.json::<CodexPatWhoAmI>().map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::CodexPatValidationResponseInvalid,
            format!("decode Codex PAT validation response: {error}"),
        )
        .with_source(error)
    })
}

fn decode_jwt_claims(token: &str) -> PartnerClientResult<Value> {
    let mut parts = token.trim().split('.');
    let _header = parts.next();
    let payload = parts.next();
    let signature = parts.next();
    if payload.is_none() || signature.is_none() || parts.next().is_some() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CodexCredentialImportAccessTokenInvalid,
            "Codex session token is not a JWT",
        ));
    }
    let payload = payload.unwrap_or_default();
    let decoded = URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| URL_SAFE.decode(payload))
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::CodexCredentialImportAccessTokenInvalid,
                format!("decode Codex session token payload: {error}"),
            )
            .with_source(error)
        })?;
    serde_json::from_slice(&decoded).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::CodexCredentialImportAccessTokenInvalid,
            format!("decode Codex session token claims: {error}"),
        )
        .with_source(error)
    })
}

fn openai_claim(claims: &Value, field: &str) -> Option<String> {
    claims
        .get("https://api.openai.com/auth")
        .and_then(|auth| auth.get(field))
        .and_then(Value::as_str)
        .and_then(|value| non_empty(value.to_string()))
        .or_else(|| {
            claims
                .get(field)
                .and_then(Value::as_str)
                .and_then(|value| non_empty(value.to_string()))
        })
}

fn openai_claim_opt(claims: Option<&Value>, field: &str) -> Option<String> {
    claims.and_then(|claims| openai_claim(claims, field))
}

fn string_claim(claims: Option<&Value>, field: &str) -> Option<String> {
    claims?
        .get(field)
        .and_then(Value::as_str)
        .and_then(|value| non_empty(value.to_string()))
}

fn required_secret(
    value: Option<String>,
    status: PartnerClientApiStatus,
    message: &'static str,
) -> PartnerClientResult<String> {
    optional_secret(value).ok_or_else(|| PartnerClientError::new(status, message))
}

fn optional_secret(value: Option<String>) -> Option<String> {
    value.and_then(non_empty)
}

fn non_empty(value: String) -> Option<String> {
    let value = value.trim().to_string();
    (!value.is_empty()).then_some(value)
}

fn account_display_name(label: Option<&str>, email: Option<&str>, account_id: &str) -> String {
    label
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| email.map(str::trim).filter(|value| !value.is_empty()))
        .unwrap_or(account_id)
        .chars()
        .take(128)
        .collect()
}
