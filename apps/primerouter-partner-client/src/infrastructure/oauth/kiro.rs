use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::oauth::{
    KiroCredentialImportFormat, KiroCredentialImportRequest, KiroDeviceAuthPollRequest,
    KiroDeviceAuthStartRequest, KiroDeviceAuthStartView, LlmProviderOAuthCredential,
};

use super::util::{non_empty_string, now_unix, random_hex};
use super::{
    extract_expiry_unix, json_str, json_str_from, normalized_account_type,
    oauth_account_display_name, unwrap_single_account_json,
};

const DEFAULT_KIRO_REGION: &str = "us-east-1";
const DEFAULT_BUILDER_ID_START_URL: &str = "https://view.awsapps.com/start";
const KIRO_DESKTOP_SOCIAL_REFRESH_HOST: &str = "auth.desktop.kiro.dev";
const KIRO_BUILDER_ID_PROFILE_ARN: &str =
    "arn:aws:codewhisperer:us-east-1:638616132270:profile/AAAACCCCXXXX";
const KIRO_SOCIAL_PROFILE_ARN: &str =
    "arn:aws:codewhisperer:us-east-1:699475941385:profile/EHGA3GRVQMUK";

#[derive(Debug, Clone)]
struct KiroDeviceSession {
    user_id: String,
    region: String,
    api_region: String,
    start_url: String,
    client_id: String,
    client_secret: String,
    device_code: String,
    expires_at_unix: u64,
}

fn device_sessions() -> &'static Mutex<HashMap<String, KiroDeviceSession>> {
    static SESSIONS: OnceLock<Mutex<HashMap<String, KiroDeviceSession>>> = OnceLock::new();
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OidcRegisterClientResponse {
    client_id: String,
    client_secret: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OidcDeviceAuthResponse {
    device_code: String,
    user_code: String,
    verification_uri: String,
    verification_uri_complete: String,
    #[serde(default)]
    expires_in: u64,
    #[serde(default)]
    interval: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OidcTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct KiroSocialRefreshResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    profile_arn: Option<String>,
    #[serde(default)]
    expires_in: u64,
}

struct ResolvedKiroAuth {
    access_token: String,
    refresh_token: Option<String>,
    expires_at: Option<u64>,
    expires_in: Option<u64>,
    email: Option<String>,
    user_id: Option<String>,
    profile_arn: Option<String>,
}

impl ResolvedKiroAuth {
    fn account_id(&self) -> Option<String> {
        self.user_id
            .clone()
            .or_else(|| self.email.clone())
            .or_else(|| self.profile_arn.clone())
    }
}

pub fn start_kiro_device_auth(
    config: &crate::domain::partner_context::PartnerClientContext,
    request: KiroDeviceAuthStartRequest,
) -> PartnerClientResult<KiroDeviceAuthStartView> {
    let user_id = config.user_id.as_str();
    let region = normalized_region(request.region.as_deref());
    let start_url = request
        .start_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_BUILDER_ID_START_URL)
        .to_string();

    let http = http_client(config)?;
    let register_url = format!("https://oidc.{region}.amazonaws.com/client/register");
    let register_resp = http
        .post(&register_url)
        .json(&json!({
            "clientName": "Kiro",
            "clientType": "public",
            "scopes": [
                "codewhisperer:completions",
                "codewhisperer:analysis",
                "codewhisperer:conversations",
                "codewhisperer:transformations",
                "codewhisperer:taskassist"
            ]
        }))
        .send()
        .map_err(request_failed)?;
    if !register_resp.status().is_success() {
        let status = register_resp.status();
        let body = register_resp.text().unwrap_or_default();
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::UpstreamTargetConnectionFailed,
            format!("AWS OIDC registerClient failed ({status}): {body}"),
        ));
    }
    let client: OidcRegisterClientResponse = register_resp.json().map_err(response_invalid)?;

    let device_auth_url = format!("https://oidc.{region}.amazonaws.com/device_authorization");
    let device_resp = http
        .post(&device_auth_url)
        .json(&json!({
            "clientId": client.client_id,
            "clientSecret": client.client_secret,
            "startUrl": start_url,
        }))
        .send()
        .map_err(request_failed)?;
    if !device_resp.status().is_success() {
        let status = device_resp.status();
        let body = device_resp.text().unwrap_or_default();
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::UpstreamTargetConnectionFailed,
            format!("AWS OIDC device_authorization failed ({status}): {body}"),
        ));
    }
    let device: OidcDeviceAuthResponse = device_resp.json().map_err(response_invalid)?;
    let session_id = random_hex(16)?;
    let now = now_unix();
    let expires_at_unix = now.saturating_add(device.expires_in.max(600));
    let interval_seconds = device.interval.max(1);

    let mut sessions = device_sessions().lock().map_err(|_| {
        PartnerClientError::new(
            PartnerClientApiStatus::OAuthSessionStoreWriteFailed,
            "Kiro OAuth device session lock poisoned",
        )
    })?;
    sessions.retain(|_, entry| entry.expires_at_unix > now);
    sessions.insert(
        session_id.clone(),
        KiroDeviceSession {
            user_id: user_id.to_string(),
            region: region.clone(),
            api_region: DEFAULT_KIRO_REGION.to_string(),
            start_url: start_url.clone(),
            client_id: client.client_id,
            client_secret: client.client_secret,
            device_code: device.device_code,
            expires_at_unix,
        },
    );

    Ok(KiroDeviceAuthStartView {
        session_id,
        user_code: device.user_code,
        verification_uri: device.verification_uri,
        verification_uri_complete: device.verification_uri_complete,
        region,
        start_url,
        interval_seconds,
        expires_at_unix,
    })
}

pub fn poll_kiro_device_auth(
    config: &crate::domain::partner_context::PartnerClientContext,
    request: &KiroDeviceAuthPollRequest,
) -> PartnerClientResult<Option<LlmProviderOAuthCredential>> {
    let user_id = config.user_id.as_str();
    let session = {
        let sessions = device_sessions().lock().map_err(|_| {
            PartnerClientError::new(
                PartnerClientApiStatus::OAuthSessionStoreReadFailed,
                "Kiro OAuth device session lock poisoned",
            )
        })?;
        let now = now_unix();
        let entry = sessions
            .get(request.session_id.trim())
            .filter(|entry| entry.user_id == user_id && entry.expires_at_unix > now)
            .cloned()
            .ok_or_else(|| {
                PartnerClientError::new(
                    PartnerClientApiStatus::OAuthSessionExpired,
                    "Kiro OAuth device session was not found or expired",
                )
            })?;
        entry
    };

    let http = http_client(config)?;
    let token_url = format!("https://oidc.{}.amazonaws.com/token", session.region);
    let response = http
        .post(&token_url)
        .json(&json!({
            "clientId": session.client_id,
            "clientSecret": session.client_secret,
            "grantType": "urn:ietf:params:oauth:grant-type:device_code",
            "deviceCode": session.device_code,
        }))
        .send()
        .map_err(request_failed)?;

    let status = response.status();
    let body_text = response.text().unwrap_or_default();
    if !status.is_success() {
        let error_code = serde_json::from_str::<Value>(&body_text)
            .ok()
            .and_then(|value| {
                value
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default();
        if error_code == "authorization_pending" || error_code == "slow_down" {
            return Ok(None);
        }
        if let Ok(mut sessions) = device_sessions().lock() {
            sessions.remove(request.session_id.trim());
        }
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::UpstreamTargetConnectionFailed,
            format!("AWS OIDC device token polling failed ({status}): {body_text}"),
        ));
    }

    let token: OidcTokenResponse = serde_json::from_str(&body_text).map_err(response_invalid)?;
    if let Ok(mut sessions) = device_sessions().lock() {
        sessions.remove(request.session_id.trim());
    }

    let refresh_token = non_empty_string(token.refresh_token).ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::OAuthRefreshTokenMissing,
            "AWS OIDC did not return a refresh token",
        )
    })?;
    let expires_in = token.expires_in.max(60);
    let expires_at = now_unix().saturating_add(expires_in);
    let expires_rfc3339 = rfc3339_from_unix(expires_at);
    let kiro_provider = crate::domain::oauth::KiroProviderKind::from_start_url(&session.start_url);
    let discovered_profile_arn =
        if kiro_provider == crate::domain::oauth::KiroProviderKind::Enterprise {
            discover_kiro_enterprise_profile_arn(&http, &token.access_token, &session.region)
        } else {
            None
        };
    let usage_identity = fetch_kiro_usage_identity(
        &http,
        &token.access_token,
        &session.api_region,
        discovered_profile_arn.as_deref(),
        (kiro_provider == crate::domain::oauth::KiroProviderKind::BuilderId)
            .then_some(KIRO_BUILDER_ID_PROFILE_ARN),
    );

    let auth_json_value = json!({
        "type": "kiro",
        "accessToken": token.access_token,
        "refreshToken": refresh_token,
        "profileArn": usage_identity.profile_arn,
        "expiresAt": expires_rfc3339,
        "authMethod": crate::domain::oauth::KiroAuthMethod::Idc.as_str(),
        "kiroProvider": kiro_provider.as_str(),
        "authRegion": session.region,
        "apiRegion": session.api_region,
        "clientId": session.client_id,
        "clientSecret": session.client_secret,
        "startUrl": session.start_url,
        "email": usage_identity.email,
        "userId": usage_identity.user_id,
    });

    Ok(Some(build_kiro_credential(
        token.access_token,
        Some(refresh_token),
        expires_at,
        expires_in,
        usage_identity.email,
        usage_identity.user_id,
        usage_identity.profile_arn,
        auth_json_value,
        request.label.as_deref(),
        request.replaces_account_key.clone(),
        request.replaces_registration_id.clone(),
        request.initial_public_route_enabled,
        request.moderation,
    )?))
}

pub fn import_kiro_credential(
    config: &crate::domain::partner_context::PartnerClientContext,
    request: KiroCredentialImportRequest,
) -> PartnerClientResult<LlmProviderOAuthCredential> {
    let content = request.content.trim().to_string();
    if content.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialTokenMissing,
            "Kiro credential content is required",
        ));
    }

    let http = http_client(config)?;
    match request.format {
        KiroCredentialImportFormat::RefreshToken => {
            let region = normalized_region(request.region.as_deref());
            let api_region = DEFAULT_KIRO_REGION.to_string();
            let method = request
                .auth_method
                .as_deref()
                .and_then(crate::domain::oauth::KiroAuthMethod::parse)
                .unwrap_or_else(|| {
                    if request.client_id.is_some() && request.client_secret.is_some() {
                        crate::domain::oauth::KiroAuthMethod::Idc
                    } else {
                        crate::domain::oauth::KiroAuthMethod::Social
                    }
                });
            if method.is_idc() {
                let client_id = request
                    .client_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| {
                        PartnerClientError::new(
                            PartnerClientApiStatus::LocalLoginInvalid,
                            "clientId is required for Kiro IDC refresh token import",
                        )
                    })?;
                let client_secret = request
                    .client_secret
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| {
                        PartnerClientError::new(
                            PartnerClientApiStatus::LocalLoginInvalid,
                            "clientSecret is required for Kiro IDC refresh token import",
                        )
                    })?;
                let token =
                    refresh_kiro_idc_token(&http, &region, client_id, client_secret, &content)?;
                let refresh_token = non_empty_string(token.refresh_token).unwrap_or(content);
                let expires_in = token.expires_in.max(60);
                let expires_at = now_unix().saturating_add(expires_in);
                let start_url = request
                    .start_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .unwrap_or(DEFAULT_BUILDER_ID_START_URL);
                let kiro_provider =
                    crate::domain::oauth::KiroProviderKind::from_start_url(start_url);
                let discovered_profile_arn =
                    if kiro_provider == crate::domain::oauth::KiroProviderKind::Enterprise {
                        discover_kiro_enterprise_profile_arn(&http, &token.access_token, &region)
                    } else {
                        None
                    };
                let usage_identity = fetch_kiro_usage_identity(
                    &http,
                    &token.access_token,
                    &api_region,
                    discovered_profile_arn.as_deref(),
                    (kiro_provider == crate::domain::oauth::KiroProviderKind::BuilderId)
                        .then_some(KIRO_BUILDER_ID_PROFILE_ARN),
                );
                let auth_json_value = json!({
                    "type": "kiro",
                    "accessToken": token.access_token,
                    "refreshToken": refresh_token,
                    "profileArn": usage_identity.profile_arn,
                    "expiresAt": rfc3339_from_unix(expires_at),
                    "authMethod": crate::domain::oauth::KiroAuthMethod::Idc.as_str(),
                    "kiroProvider": kiro_provider.as_str(),
                    "authRegion": region,
                    "apiRegion": api_region,
                    "clientId": client_id,
                    "clientSecret": client_secret,
                    "startUrl": start_url,
                    "email": usage_identity.email,
                    "userId": usage_identity.user_id,
                });
                build_kiro_credential(
                    token.access_token,
                    Some(refresh_token),
                    expires_at,
                    expires_in,
                    usage_identity.email,
                    usage_identity.user_id,
                    usage_identity.profile_arn,
                    auth_json_value,
                    request.label.as_deref(),
                    request.replaces_account_key,
                    request.replaces_registration_id,
                    request.initial_public_route_enabled,
                    request.moderation,
                )
            } else {
                let token = refresh_kiro_social_token(&http, &region, &content)?;
                let refresh_token = non_empty_string(token.refresh_token).unwrap_or(content);
                let expires_in = token.expires_in.max(60);
                let expires_at = now_unix().saturating_add(expires_in);
                let usage_identity = fetch_kiro_usage_identity(
                    &http,
                    &token.access_token,
                    &api_region,
                    token.profile_arn.as_deref(),
                    Some(KIRO_SOCIAL_PROFILE_ARN),
                );
                let profile_arn =
                    non_empty_string(token.profile_arn).or(usage_identity.profile_arn);
                let auth_json_value = json!({
                    "type": "kiro",
                    "accessToken": token.access_token,
                    "refreshToken": refresh_token,
                    "profileArn": profile_arn,
                    "expiresAt": rfc3339_from_unix(expires_at),
                    "authMethod": crate::domain::oauth::KiroAuthMethod::Social.as_str(),
                    "authRegion": region,
                    "apiRegion": api_region,
                    "email": usage_identity.email,
                    "userId": usage_identity.user_id,
                });
                build_kiro_credential(
                    token.access_token,
                    Some(refresh_token),
                    expires_at,
                    expires_in,
                    usage_identity.email,
                    usage_identity.user_id,
                    profile_arn,
                    auth_json_value,
                    request.label.as_deref(),
                    request.replaces_account_key,
                    request.replaces_registration_id,
                    request.initial_public_route_enabled,
                    request.moderation,
                )
            }
        }
        KiroCredentialImportFormat::AuthJson => {
            let raw: Value = serde_json::from_str(&content).map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::CodexCredentialImportJsonInvalid,
                    format!("decode Kiro auth JSON: {error}"),
                )
                .with_source(error)
            })?;
            let (mut object, json_label) = normalize_kiro_auth_object(raw)?;
            let now = now_unix();
            let resolved = resolve_kiro_auth_object(&http, &mut object, now)?;
            let effective_label = non_empty_string(request.label).or(json_label);
            let expires_at = resolved
                .expires_at
                .unwrap_or_else(|| now.saturating_add(3600));
            let expires_in = resolved
                .expires_in
                .unwrap_or_else(|| expires_at.saturating_sub(now).max(1));
            build_kiro_credential(
                resolved.access_token,
                resolved.refresh_token,
                expires_at,
                expires_in,
                resolved.email,
                resolved.user_id,
                resolved.profile_arn,
                Value::Object(object),
                effective_label.as_deref(),
                request.replaces_account_key,
                request.replaces_registration_id,
                request.initial_public_route_enabled,
                request.moderation,
            )
        }
    }
}

pub(crate) fn resolve_kiro_provision_request(
    config: &crate::domain::partner_context::PartnerClientContext,
    request: &mut ProvisionCredentialRequest,
    now: u64,
) -> PartnerClientResult<()> {
    request.normalize_secret_text();
    let at_empty = request.access_token.is_empty();
    let at_expired = request
        .access_token_expires_at_unix
        .is_some_and(|exp| exp > 0 && exp <= now);
    let account_id_missing = request
        .account_id
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty);

    let parsed_cpa = request
        .cpa_auth_json
        .as_deref()
        .map(|raw| {
            serde_json::from_str::<Value>(raw).map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::CodexCredentialImportJsonInvalid,
                    format!("decode Kiro cpaAuthJson: {error}"),
                )
                .with_source(error)
            })
        })
        .transpose()?;
    let needs_canonicalize = match parsed_cpa.as_ref().and_then(Value::as_object) {
        Some(obj) => kiro_object_needs_canonicalization(obj),
        None => true,
    };

    let needs_resolve =
        at_empty || (at_expired && request.has_refresh_token()) || account_id_missing;
    if !needs_resolve && !needs_canonicalize {
        return Ok(());
    }

    let raw = parsed_cpa.unwrap_or_else(|| {
        let mut map = Map::new();
        map.insert("type".to_string(), json!("kiro"));
        if !request.access_token.is_empty() {
            map.insert("accessToken".to_string(), json!(request.access_token));
        }
        if let Some(rt) = request.refresh_token.as_ref() {
            map.insert("refreshToken".to_string(), json!(rt));
        }
        if let Some(email) = request.email.as_ref() {
            map.insert("email".to_string(), json!(email));
        }
        if let Some(account_id) = request.account_id.as_ref() {
            map.insert("userId".to_string(), json!(account_id));
        }
        if let Some(exp) = request.access_token_expires_at_unix.filter(|v| *v > 0) {
            map.insert("expiresAt".to_string(), json!(rfc3339_from_unix(exp)));
        }
        Value::Object(map)
    });

    let (mut object, _) = normalize_kiro_auth_object(raw)?;
    if !request.access_token.is_empty()
        && json_str(&object, &["accessToken", "access_token"]).is_none()
    {
        object.insert("accessToken".to_string(), json!(request.access_token));
    }
    if let Some(rt) = request.refresh_token.as_ref()
        && json_str(&object, &["refreshToken", "refresh_token"]).is_none()
    {
        object.insert("refreshToken".to_string(), json!(rt));
    }
    if let Some(email) = request.email.as_ref()
        && json_str(&object, &["email"]).is_none()
    {
        object.insert("email".to_string(), json!(email));
    }
    if let Some(exp) = request.access_token_expires_at_unix.filter(|v| *v > 0)
        && extract_expiry_unix(&object).is_none()
    {
        object.insert("expiresAt".to_string(), json!(rfc3339_from_unix(exp)));
    }

    if needs_resolve {
        let http = http_client(config)?;
        let resolved = resolve_kiro_auth_object(&http, &mut object, now)?;
        let resolved_account_id = resolved.account_id();
        request.access_token = resolved.access_token;
        if let Some(rt) = resolved.refresh_token {
            request.refresh_token = Some(rt);
        }
        if let Some(email) = resolved.email {
            request.email = Some(email);
        }
        if let Some(account_id) = resolved_account_id {
            request.account_id = Some(account_id.clone());
            request.upstream_account_id = Some(account_id);
        }
        if let Some(expires_at) = resolved.expires_at {
            request.access_token_expires_at_unix = Some(expires_at);
        }
        if let Some(expires_in) = resolved.expires_in {
            request.access_token_expires_in_seconds = Some(expires_in);
        }
    }

    request.cpa_provider = Some(
        crate::domain::oauth::LlmProviderOAuthFlow::KiroBuilderId
            .llm_provider_code()
            .to_string(),
    );
    request.cpa_auth_json = Some(serde_json::to_string(&Value::Object(object)).map_err(
        |error| {
            PartnerClientError::new(
                PartnerClientApiStatus::CredentialEnvelopeSerializationFailed,
                error.to_string(),
            )
            .with_source(error)
        },
    )?);
    Ok(())
}

fn normalize_kiro_auth_object(
    raw: Value,
) -> PartnerClientResult<(Map<String, Value>, Option<String>)> {
    let record = unwrap_single_account_json(raw, "Kiro")?;
    let credentials_obj = record.get("credentials").and_then(Value::as_object);
    let extra_obj = record.get("extra").and_then(Value::as_object);
    let token_obj = credentials_obj.unwrap_or(&record);

    let account_type = normalized_account_type(&record, token_obj);
    if let Some(kind) = account_type.as_deref()
        && !matches!(kind, "oauth" | "kiro")
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CodexCredentialImportJsonInvalid,
            format!("unsupported Kiro auth JSON account type '{kind}'"),
        ));
    }
    // Kiro auth JSON uses `provider` for identity providers (e.g. BuilderId, Enterprise, Google, Github),
    // so only check explicit platform/llmProviderCode fields here.
    if let Some(platform) = json_str_from(
        &[Some(&record), Some(token_obj)],
        &["platform", "llmProviderCode", "llm_provider_code"],
    )
    .map(|raw| raw.trim().to_ascii_lowercase())
        && platform != "kiro"
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CodexCredentialImportJsonInvalid,
            format!("Kiro auth JSON platform '{platform}' is not Kiro"),
        ));
    }

    let json_label = json_str(&record, &["label", "name", "accountName", "account_name"]);
    let mut flat = if let Some(credentials) = credentials_obj {
        let mut flattened = Map::new();
        if let Some(extra) = extra_obj {
            for (key, value) in extra {
                flattened.insert(key.clone(), value.clone());
            }
        }
        for (key, value) in credentials {
            flattened.insert(key.clone(), value.clone());
        }
        if json_str(&flattened, &["email"]).is_none()
            && let Some(email) = json_str(
                &record,
                &[
                    "email",
                    "email_address",
                    "emailAddress",
                    "user_email",
                    "userEmail",
                ],
            )
        {
            flattened.insert("email".to_string(), json!(email));
        }
        flattened
    } else {
        record
    };

    canonicalize_kiro_fields(&mut flat);
    flat.insert("type".to_string(), json!("kiro"));
    Ok((flat, json_label))
}

const KIRO_ALIAS_MAP: &[(&str, &[&str])] = &[
    ("accessToken", &["access_token", "access", "token"]),
    ("refreshToken", &["refresh_token"]),
    ("profileArn", &["profile_arn"]),
    ("authMethod", &["auth_method"]),
    ("clientId", &["client_id"]),
    ("clientSecret", &["client_secret"]),
    ("authRegion", &["auth_region", "idc_region", "idcRegion"]),
    ("apiRegion", &["api_region"]),
    ("startUrl", &["start_url"]),
    ("userId", &["user_id", "account_id", "accountId"]),
    ("kiroProvider", &["kiro_provider"]),
    (
        "email",
        &[
            "email_address",
            "emailAddress",
            "user_email",
            "userEmail",
            "login_email",
            "loginEmail",
        ],
    ),
];

fn kiro_object_needs_canonicalization(object: &Map<String, Value>) -> bool {
    if object
        .get("credentials")
        .and_then(Value::as_object)
        .is_some()
        || object
            .get("type")
            .and_then(Value::as_str)
            .is_none_or(|kind| !kind.eq_ignore_ascii_case("kiro"))
        || json_str(object, &["accessToken"]).is_none()
    {
        return true;
    }
    for (canonical, aliases) in KIRO_ALIAS_MAP {
        if json_str(object, &[canonical]).is_none() && json_str(object, aliases).is_some() {
            return true;
        }
    }
    json_str(object, &["expiresAt"]).is_none() && extract_expiry_unix(object).is_some()
}

fn canonicalize_kiro_fields(object: &mut Map<String, Value>) {
    for (canonical, aliases) in KIRO_ALIAS_MAP {
        if json_str(object, &[canonical]).is_none()
            && let Some(value) = json_str(object, aliases)
        {
            object.insert((*canonical).to_string(), json!(value));
        }
    }

    if json_str(object, &["expiresAt"]).is_none()
        && let Some(exp) = extract_expiry_unix(object)
    {
        object.insert("expiresAt".to_string(), json!(rfc3339_from_unix(exp)));
    }
}

fn resolve_kiro_auth_object(
    http: &Client,
    object: &mut Map<String, Value>,
    now: u64,
) -> PartnerClientResult<ResolvedKiroAuth> {
    let mut access_token = json_str(object, &["accessToken", "access_token"]).unwrap_or_default();
    let mut refresh_token = json_str(object, &["refreshToken", "refresh_token"]);
    if access_token.is_empty() && refresh_token.is_none() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialTokenMissing,
            "Kiro auth JSON requires accessToken or refreshToken",
        ));
    }

    let region = json_str(object, &["authRegion", "idcRegion", "region"])
        .unwrap_or_else(|| DEFAULT_KIRO_REGION.to_string());
    let api_region = json_str(object, &["apiRegion"]).unwrap_or_else(|| region.clone());
    let mut profile_arn = json_str(object, &["profileArn", "profile_arn"]);
    let email = json_str(object, &["email"]);
    let user_id = json_str(object, &["userId", "user_id"]);
    let parsed_expires_at = extract_expiry_unix(object);
    let at_known_expired = parsed_expires_at.is_some_and(|exp| exp <= now);

    let mut expires_at = parsed_expires_at;
    let mut expires_in = parsed_expires_at.map(|exp| exp.saturating_sub(now).max(1));
    let mut refreshed = false;

    if (access_token.is_empty() || at_known_expired)
        && let Some(rt) = refresh_token.clone()
    {
        let client_id = json_str(object, &["clientId", "client_id"]);
        let client_secret = json_str(object, &["clientSecret", "client_secret"]);
        let auth_method = json_str(object, &["authMethod", "auth_method"]);
        let use_idc = match auth_method.as_deref() {
            Some(method) => crate::domain::oauth::KiroAuthMethod::parse(method)
                .is_some_and(crate::domain::oauth::KiroAuthMethod::is_idc),
            None => client_id.is_some() && client_secret.is_some(),
        };
        if use_idc {
            let cid = client_id.ok_or_else(|| {
                PartnerClientError::new(
                    PartnerClientApiStatus::LocalLoginInvalid,
                    "clientId is required for Kiro IDC refresh token import",
                )
            })?;
            let csec = client_secret.ok_or_else(|| {
                PartnerClientError::new(
                    PartnerClientApiStatus::LocalLoginInvalid,
                    "clientSecret is required for Kiro IDC refresh token import",
                )
            })?;
            let token = refresh_kiro_idc_token(http, &region, &cid, &csec, &rt)?;
            access_token = token.access_token;
            refresh_token = Some(non_empty_string(token.refresh_token).unwrap_or(rt));
            let ttl = token.expires_in.max(60);
            expires_in = Some(ttl);
            expires_at = Some(now_unix().saturating_add(ttl));
            object.insert(
                "authMethod".to_string(),
                json!(crate::domain::oauth::KiroAuthMethod::Idc.as_str()),
            );
            object.insert("authRegion".to_string(), json!(region));
            object.insert("apiRegion".to_string(), json!(api_region));
            refreshed = true;
        } else {
            let token = refresh_kiro_social_token(http, &region, &rt)?;
            access_token = token.access_token;
            refresh_token = Some(non_empty_string(token.refresh_token).unwrap_or(rt));
            let ttl = token.expires_in.max(60);
            expires_in = Some(ttl);
            expires_at = Some(now_unix().saturating_add(ttl));
            if let Some(arn) = non_empty_string(token.profile_arn) {
                profile_arn = Some(arn);
            }
            object.insert(
                "authMethod".to_string(),
                json!(crate::domain::oauth::KiroAuthMethod::Social.as_str()),
            );
            object.insert("authRegion".to_string(), json!(region));
            object.insert("apiRegion".to_string(), json!(api_region));
            refreshed = true;
        }
    }

    let (is_idc, is_enterprise_idc, is_api_key_or_external_idp) = {
        let auth_method = json_str(object, &["authMethod", "auth_method"]);
        let parsed_method = auth_method
            .as_deref()
            .and_then(crate::domain::oauth::KiroAuthMethod::parse);
        let kiro_provider = json_str(object, &["kiroProvider", "provider"]);
        let start_url = json_str(object, &["startUrl", "start_url"]);
        let api_key_or_external = parsed_method
            .is_some_and(crate::domain::oauth::KiroAuthMethod::is_api_key_or_external_idp)
            || json_str(object, &["kiroApiKey", "kiro_api_key"]).is_some();
        let idc = parsed_method.is_some_and(crate::domain::oauth::KiroAuthMethod::is_idc)
            || (!api_key_or_external
                && json_str(object, &["clientId", "client_id"]).is_some()
                && json_str(object, &["clientSecret", "client_secret"]).is_some());
        let enterprise = idc
            && (kiro_provider
                .as_deref()
                .and_then(crate::domain::oauth::KiroProviderKind::parse)
                == Some(crate::domain::oauth::KiroProviderKind::Enterprise)
                || start_url.as_deref().is_some_and(|u| {
                    crate::domain::oauth::KiroProviderKind::from_start_url(u)
                        == crate::domain::oauth::KiroProviderKind::Enterprise
                }));
        (idc, enterprise, api_key_or_external)
    };
    if !access_token.is_empty() && profile_arn.is_none() && is_enterprise_idc {
        profile_arn = discover_kiro_enterprise_profile_arn(http, &access_token, &region);
    }

    let query_fallback_profile_arn = if is_enterprise_idc || is_api_key_or_external_idp {
        None
    } else if is_idc {
        Some(KIRO_BUILDER_ID_PROFILE_ARN)
    } else {
        Some(KIRO_SOCIAL_PROFILE_ARN)
    };
    let usage_identity = if !access_token.is_empty() && (email.is_none() || user_id.is_none()) {
        fetch_kiro_usage_identity(
            http,
            &access_token,
            &api_region,
            profile_arn.as_deref(),
            query_fallback_profile_arn,
        )
    } else {
        KiroUsageIdentity::default()
    };

    let final_email = email.or(usage_identity.email);
    let final_user_id = user_id.or(usage_identity.user_id);
    let final_profile_arn = profile_arn.or(usage_identity.profile_arn);

    object.insert("type".to_string(), json!("kiro"));
    if !access_token.is_empty() {
        object.insert("accessToken".to_string(), json!(access_token));
    }
    if let Some(rt) = refresh_token.as_ref() {
        object.insert("refreshToken".to_string(), json!(rt));
    }
    if let Some(exp) = expires_at
        && (refreshed || json_str(object, &["expiresAt"]).is_none())
    {
        object.insert("expiresAt".to_string(), json!(rfc3339_from_unix(exp)));
    }
    if let Some(arn) = final_profile_arn.as_ref() {
        object.insert("profileArn".to_string(), json!(arn));
    }
    if let Some(em) = final_email.as_ref() {
        object.insert("email".to_string(), json!(em));
    }
    if let Some(uid) = final_user_id.as_ref() {
        object.insert("userId".to_string(), json!(uid));
    }

    Ok(ResolvedKiroAuth {
        access_token,
        refresh_token,
        expires_at,
        expires_in,
        email: final_email,
        user_id: final_user_id,
        profile_arn: final_profile_arn,
    })
}

fn refresh_kiro_idc_token(
    http: &Client,
    region: &str,
    client_id: &str,
    client_secret: &str,
    refresh_token: &str,
) -> PartnerClientResult<OidcTokenResponse> {
    let url = format!("https://oidc.{region}.amazonaws.com/token");
    let response = http
        .post(&url)
        .json(&json!({
            "clientId": client_id,
            "clientSecret": client_secret,
            "grantType": "refresh_token",
            "refreshToken": refresh_token,
        }))
        .send()
        .map_err(request_failed)?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().unwrap_or_default();
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::UpstreamTargetConnectionFailed,
            format!("Kiro OIDC refresh token import failed ({status}): {body}"),
        ));
    }
    response.json().map_err(response_invalid)
}

fn refresh_kiro_social_token(
    http: &Client,
    region: &str,
    refresh_token: &str,
) -> PartnerClientResult<KiroSocialRefreshResponse> {
    let url = format!("https://prod.{region}.{KIRO_DESKTOP_SOCIAL_REFRESH_HOST}/refreshToken");
    let response = http
        .post(&url)
        .json(&json!({ "refreshToken": refresh_token }))
        .send()
        .map_err(request_failed)?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().unwrap_or_default();
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::UpstreamTargetConnectionFailed,
            format!("Kiro social refresh token import failed ({status}): {body}"),
        ));
    }
    response.json().map_err(response_invalid)
}

#[derive(Default)]
struct KiroUsageIdentity {
    email: Option<String>,
    user_id: Option<String>,
    profile_arn: Option<String>,
}

fn kiro_management_regions(preferred_region: &str) -> [&'static str; 2] {
    if preferred_region.trim().starts_with("eu-") {
        ["eu-central-1", "us-east-1"]
    } else {
        ["us-east-1", "eu-central-1"]
    }
}

fn kiro_arn_region(arn: &str) -> Option<&str> {
    let region = arn.split(':').nth(3)?.trim();
    if matches!(region, "us-east-1" | "eu-central-1") {
        Some(region)
    } else {
        None
    }
}

fn discover_kiro_enterprise_profile_arn(
    http: &Client,
    access_token: &str,
    auth_region: &str,
) -> Option<String> {
    let mut selected: Option<String> = None;
    for region in kiro_management_regions(auth_region) {
        let mut aws_json = false;
        let mut next_token = String::new();
        for _ in 0..10 {
            let (url, content_type, amz_target, payload) = if aws_json {
                let mut body = json!({ "maxResults": 10 });
                if !next_token.is_empty() {
                    body["nextToken"] = json!(next_token);
                }
                (
                    format!("https://management.{region}.kiro.dev/"),
                    "application/x-amz-json-1.0",
                    Some("AmazonCodeWhispererService.ListAvailableProfiles"),
                    body,
                )
            } else {
                let body = if next_token.is_empty() {
                    json!({})
                } else {
                    json!({ "nextToken": next_token })
                };
                (
                    format!("https://management.{region}.kiro.dev/listAvailableProfiles"),
                    "application/json",
                    None,
                    body,
                )
            };
            let mut req = http
                .post(&url)
                .bearer_auth(access_token)
                .header("Content-Type", content_type)
                .json(&payload);
            if let Some(target) = amz_target {
                req = req.header("x-amz-target", target);
            }
            let Ok(resp) = req.send() else {
                break;
            };
            if !aws_json
                && next_token.is_empty()
                && matches!(resp.status().as_u16(), 404 | 405)
            {
                aws_json = true;
                continue;
            }
            if !resp.status().is_success() {
                break;
            }
            let Ok(body) = resp.json::<Value>() else {
                break;
            };
            if let Some(profiles) = body.get("profiles").and_then(Value::as_array) {
                for profile in profiles {
                    let Some(arn) = profile
                        .get("arn")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                    else {
                        continue;
                    };
                    if kiro_arn_region(arn) != Some(region) {
                        continue;
                    }
                    if let Some(existing) = selected.as_deref()
                        && existing != arn
                    {
                        return None;
                    }
                    selected = Some(arn.to_string());
                }
            }
            match body
                .get("nextToken")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                Some(next) if next != next_token => next_token = next.to_string(),
                _ => break,
            }
        }
    }
    selected
}

fn fetch_kiro_usage_identity(
    http: &Client,
    access_token: &str,
    api_region: &str,
    explicit_profile_arn: Option<&str>,
    query_fallback_profile_arn: Option<&str>,
) -> KiroUsageIdentity {
    let explicit_arn = explicit_profile_arn
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let wire_arn = explicit_arn.or_else(|| {
        query_fallback_profile_arn
            .map(str::trim)
            .filter(|v| !v.is_empty())
    });
    let regions: Vec<&str> = match explicit_arn.and_then(kiro_arn_region) {
        Some(pinned) => vec![pinned],
        None => kiro_management_regions(api_region).to_vec(),
    };
    let mut query =
        String::from("origin=AI_EDITOR&resourceType=AGENTIC_REQUEST&isEmailRequired=true");
    if let Some(arn) = wire_arn {
        query.push_str("&profileArn=");
        query.push_str(super::util::encode_query(&[("", arn)]).trim_start_matches('='));
    }
    for region in regions {
        let url = format!("https://management.{region}.kiro.dev/getUsageLimits?{query}");
        let Ok(resp) = http.get(&url).bearer_auth(access_token).send() else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(body) = resp.json::<Value>() else {
            continue;
        };
        let user_info = body.get("userInfo");
        return KiroUsageIdentity {
            email: user_info
                .and_then(|v| v.get("email"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string),
            user_id: user_info
                .and_then(|v| v.get("userId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string),
            profile_arn: body
                .get("profileArn")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
                .or_else(|| explicit_arn.map(str::to_string)),
        };
    }
    KiroUsageIdentity {
        profile_arn: explicit_arn.map(str::to_string),
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn build_kiro_credential(
    access_token: String,
    refresh_token: Option<String>,
    expires_at: u64,
    expires_in: u64,
    email: Option<String>,
    user_id: Option<String>,
    profile_arn: Option<String>,
    auth_json_value: Value,
    label: Option<&str>,
    replaces_account_key: Option<String>,
    replaces_registration_id: Option<String>,
    initial_public_route_enabled: Option<bool>,
    moderation: bool,
) -> PartnerClientResult<LlmProviderOAuthCredential> {
    let account_id = user_id
        .or_else(|| email.clone())
        .or(profile_arn)
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::OAuthProviderAccountIdMissing,
                "Kiro account id, email, or profileArn is required",
            )
        })?;
    let auth_json = serde_json::to_string(&auth_json_value).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::CredentialEnvelopeSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    Ok(LlmProviderOAuthCredential {
        moderation,
        llm_provider_code: crate::domain::oauth::LlmProviderOAuthFlow::KiroBuilderId
            .llm_provider_code()
            .to_string(),
        channel_code: crate::domain::oauth::LlmProviderOAuthFlow::KiroBuilderId
            .channel_code()
            .to_string(),
        label: oauth_account_display_name(label, email.as_deref(), &account_id),
        email,
        access_token,
        refresh_token,
        id_token: None,
        account_id: Some(account_id),
        auth_mode: primerouter_trust::PartnerCredentialAuthMode::KiroCpaOAuth,
        cpa_provider: Some(
            crate::domain::oauth::LlmProviderOAuthFlow::KiroBuilderId
                .llm_provider_code()
                .to_string(),
        ),
        cpa_auth_json: Some(auth_json),
        organization_id: None,
        access_token_expires_at_unix: Some(expires_at),
        access_token_expires_in_seconds: Some(expires_in),
        replaces_account_key,
        replaces_registration_id,
        initial_public_route_enabled,
    })
}

fn normalized_region(value: Option<&str>) -> String {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_KIRO_REGION)
        .to_string()
}

fn rfc3339_from_unix(unix: u64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(unix as i64, 0)
        .map(|dt| dt.to_rfc3339())
        .unwrap_or_default()
}

fn http_client(
    config: &crate::domain::partner_context::PartnerClientContext,
) -> PartnerClientResult<Client> {
    super::oauth_client_builder(config)?
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::UpstreamTargetConnectionFailed,
                error.to_string(),
            )
            .with_source(error)
        })
}

fn request_failed(error: reqwest::Error) -> PartnerClientError {
    PartnerClientError::new(
        PartnerClientApiStatus::UpstreamTargetConnectionFailed,
        error.to_string(),
    )
    .with_source(error)
}

fn response_invalid(error: impl std::error::Error + Send + Sync + 'static) -> PartnerClientError {
    PartnerClientError::new(
        PartnerClientApiStatus::UpstreamPipeReadFailed,
        error.to_string(),
    )
    .with_source(error)
}
