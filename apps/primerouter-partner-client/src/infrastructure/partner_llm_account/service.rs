use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::partner_llm_account::{
    LlmProviderChannelTreeResponse, PartnerLlmAccountConnectionTestOptions,
    PartnerLlmAccountConnectionTestRequest, PartnerLlmAccountConnectionTestResult,
    PartnerLlmAccountErrorEventPage, PartnerLlmAccountErrorEventQuery, PartnerLlmAccountResponse,
    PartnerPrivateSpaceResponse,
};
use crate::domain::partner_session::{PartnerModerationCapabilityResponse, PartnerSessionResponse};
use crate::infrastructure::relay::{
    decode_api_response, get_json_from_relay, path_encode, post_json_to_relay,
};
use crate::ports::web_session::PartnerAuthenticationGateway;
use async_trait::async_trait;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const MODERATION_CAPABILITY_TTL: Duration = Duration::from_secs(60);

#[derive(Clone, Copy)]
struct ModerationCapabilityCacheEntry {
    allowed: bool,
    observed_at: Instant,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdatePartnerLlmAccountRoutingRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    routing_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    public_route_enabled: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdatePartnerLlmAccountPrivateSpacesRequest {
    private_space_ids: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdatePartnerLlmAccountProfileRequest<'a> {
    account_display_name: &'a str,
}

pub fn check_partner_session(
    config: &PartnerClientContext,
) -> PartnerClientResult<PartnerSessionResponse> {
    let session_url = format!(
        "{}/partner/session",
        config.relay_service_url.trim_end_matches('/')
    );
    let body = get_json_from_relay(config, &session_url).map_err(|error| {
        if crate::domain::upstream_agent::is_terminal_partner_auth_error(&error) {
            let remote_error = error.remote_error().cloned();
            let wrapped = PartnerClientError::new(
                crate::domain::error::PartnerClientApiStatus::PartnerApiKeyUnauthorized,
                "Partner API key authentication was rejected",
            )
            .with_remote_error(remote_error.clone());
            if remote_error.is_some() {
                wrapped
            } else {
                wrapped.with_source(error)
            }
        } else {
            error
        }
    })?;
    let session: PartnerSessionResponse = decode_api_response(&body, "partner session")?;
    if !session.valid {
        return Err(PartnerClientError::new(
            crate::domain::error::PartnerClientApiStatus::PartnerApiKeyUnauthorized,
            "partner API key is not valid",
        ));
    }
    Ok(session)
}

pub fn check_moderation_account_provisioning(
    config: &PartnerClientContext,
) -> PartnerClientResult<bool> {
    let capability_url = format!(
        "{}/admin/moderation/partner-capability",
        config.relay_service_url.trim_end_matches('/')
    );
    let body = match get_json_from_relay(config, &capability_url) {
        Ok(body) => body,
        Err(error) if error.http_code() == 403 => {
            cache_moderation_capability(config, false);
            return Ok(false);
        }
        Err(error) => return Err(error),
    };
    let capability: PartnerModerationCapabilityResponse =
        decode_api_response(&body, "Partner moderation capability")?;
    cache_moderation_capability(config, capability.moderation_account_provisioning);
    Ok(capability.moderation_account_provisioning)
}

pub(crate) fn load_partner_account_inventory(
    config: &PartnerClientContext,
) -> PartnerClientResult<crate::domain::partner_llm_account::PartnerAccountInventory> {
    if config.org_id.is_some() {
        return Ok(
            crate::domain::partner_llm_account::PartnerAccountInventory {
                moderation_allowed: false,
                accounts: super::byok::list_partner_byok_accounts(config, &Default::default())?,
            },
        );
    }
    let moderation_allowed = moderation_inventory_access(config)?;
    let accounts = list_partner_llm_accounts(config, moderation_allowed)?;
    Ok(
        crate::domain::partner_llm_account::PartnerAccountInventory {
            moderation_allowed,
            accounts,
        },
    )
}

pub(crate) fn moderation_inventory_access(
    config: &PartnerClientContext,
) -> PartnerClientResult<bool> {
    let key = moderation_capability_cache_key(config);
    if let Some(entry) = moderation_capability_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied()
        .filter(|entry| entry.observed_at.elapsed() < MODERATION_CAPABILITY_TTL)
    {
        return Ok(entry.allowed);
    }
    check_moderation_account_provisioning(config)
}

fn cache_moderation_capability(config: &PartnerClientContext, allowed: bool) {
    moderation_capability_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            moderation_capability_cache_key(config),
            ModerationCapabilityCacheEntry {
                allowed,
                observed_at: Instant::now(),
            },
        );
}

pub(crate) fn clear_moderation_capability_cache(config: &PartnerClientContext) {
    moderation_capability_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&moderation_capability_cache_key(config));
}

fn moderation_capability_cache_key(config: &PartnerClientContext) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(config.relay_service_url.as_bytes());
    digest.update([0]);
    digest.update(config.partner_api_key.as_bytes());
    digest.finalize().into()
}

fn moderation_capability_cache() -> &'static Mutex<HashMap<[u8; 32], ModerationCapabilityCacheEntry>>
{
    static CACHE: OnceLock<Mutex<HashMap<[u8; 32], ModerationCapabilityCacheEntry>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct HttpPartnerAuthenticationGateway;

#[async_trait]
impl PartnerAuthenticationGateway for HttpPartnerAuthenticationGateway {
    async fn authenticate(
        &self,
        bootstrap_context: &PartnerClientContext,
    ) -> PartnerClientResult<PartnerSessionResponse> {
        let bootstrap_context = bootstrap_context.clone();
        tokio::task::spawn_blocking(move || check_partner_session(&bootstrap_context))
            .await
            .map_err(|error| {
                PartnerClientError::new(
                    crate::domain::error::PartnerClientApiStatus::PartnerAuthenticationTaskJoinFailed,
                    format!("partner authentication task failed: {error}"),
                ).with_source(error)
            })?
    }

    async fn moderation_account_provisioning(
        &self,
        context: &PartnerClientContext,
    ) -> PartnerClientResult<bool> {
        let context = context.clone();
        tokio::task::spawn_blocking(move || check_moderation_account_provisioning(&context))
            .await
            .map_err(|error| {
                PartnerClientError::new(
                    crate::domain::error::PartnerClientApiStatus::PartnerAuthenticationTaskJoinFailed,
                    format!("Partner capability task failed: {error}"),
                ).with_source(error)
            })?
    }
}

pub(crate) fn account_projection(
    config: &PartnerClientContext,
    registration_id: &str,
    purpose: primerouter_core::account::AccountPurpose,
) -> PartnerClientResult<PartnerLlmAccountResponse> {
    if purpose == primerouter_core::account::AccountPurpose::Byok {
        return super::byok::list_partner_byok_accounts(config, &Default::default())?
            .into_iter()
            .find(|account| account.credential_registration_id == registration_id)
            .ok_or_else(|| {
                PartnerClientError::new(
                    PartnerClientApiStatus::RemoteAccountNotFound,
                    "Relay did not return the requested organization account",
                )
            });
    }
    let path = if purpose == primerouter_core::account::AccountPurpose::Moderation {
        "/partner-moderation-accounts"
    } else {
        "/partner-llm-accounts"
    };
    let body = get_json_from_relay(
        config,
        &format!(
            "{}{}?credentialRegistrationId={}",
            config.relay_service_url.trim_end_matches('/'),
            path,
            path_encode(registration_id)
        ),
    )?;
    let mut accounts: Vec<PartnerLlmAccountResponse> =
        decode_api_response(&body, "account projection")?;
    accounts.pop().ok_or_else(|| {
        PartnerClientError::new(
            PartnerClientApiStatus::RemoteAccountNotFound,
            "Relay did not return the requested account",
        )
    })
}

pub fn refresh_partner_llm_account_token(
    config: &PartnerClientContext,
    registration_id: &str,
    purpose: primerouter_core::account::AccountPurpose,
) -> PartnerClientResult<()> {
    let path = purpose_scoped_account_path(config, registration_id, purpose, "token/refresh")?;
    let body = post_json_to_relay(
        config,
        &format!("{}{path}", config.relay_service_url.trim_end_matches('/')),
        b"{}",
    )?;
    let _: PartnerLlmAccountResponse = decode_api_response(&body, "OAuth token refresh")?;
    Ok(())
}

pub fn list_partner_llm_accounts(
    config: &PartnerClientContext,
    include_moderation: bool,
) -> PartnerClientResult<Vec<PartnerLlmAccountResponse>> {
    let mut accounts =
        list_partner_llm_accounts_from_path(config, "/partner-llm-accounts", "LLM accounts")?;
    if include_moderation {
        accounts.extend(list_partner_llm_accounts_from_path(
            config,
            "/partner-moderation-accounts",
            "moderation accounts",
        )?);
    }
    Ok(accounts)
}

fn list_partner_llm_accounts_from_path(
    config: &PartnerClientContext,
    path: &str,
    label: &str,
) -> PartnerClientResult<Vec<PartnerLlmAccountResponse>> {
    let mut page_no = 1_u64;
    let mut accounts = Vec::new();
    loop {
        let url = format!(
            "{}{}?pageNo={page_no}&pageSize={PAGE_SIZE}",
            config.relay_service_url.trim_end_matches('/'),
            path
        );
        let body = get_json_from_relay(config, &url)?;
        let page: Vec<PartnerLlmAccountResponse> = decode_api_response(&body, label)?;
        let page_len = page.len();
        accounts.extend(page);
        if page_len < PAGE_SIZE as usize {
            return Ok(accounts);
        }
        page_no = page_no.saturating_add(1);
        if page_no > MAX_PAGES {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::RelayPaginationLimitExceeded,
                "LLM account pagination exceeded the safety limit",
            ));
        }
    }
}

pub fn list_partner_llm_account_errors(
    config: &PartnerClientContext,
    credential_registration_id: &str,
    account_purpose: primerouter_core::account::AccountPurpose,
    query: PartnerLlmAccountErrorEventQuery,
) -> PartnerClientResult<PartnerLlmAccountErrorEventPage> {
    let credential_registration_id = required_registration_id(credential_registration_id)?;
    list_partner_llm_account_error_events(
        config,
        Some((credential_registration_id, account_purpose)),
        query,
    )
}

pub fn list_partner_llm_account_error_history(
    config: &PartnerClientContext,
    query: PartnerLlmAccountErrorEventQuery,
) -> PartnerClientResult<PartnerLlmAccountErrorEventPage> {
    list_partner_llm_account_error_events(config, None, query)
}

fn list_partner_llm_account_error_events(
    config: &PartnerClientContext,
    credential_registration: Option<(&str, primerouter_core::account::AccountPurpose)>,
    query: PartnerLlmAccountErrorEventQuery,
) -> PartnerClientResult<PartnerLlmAccountErrorEventPage> {
    let query = query.normalize()?;
    let path = if let Some((account_id, purpose)) = credential_registration {
        purpose_scoped_account_path(config, account_id, purpose, "errors")?
    } else {
        "/partner-llm-account-errors".to_string()
    };
    let mut url = format!(
        "{}{}{}pageNo={}&pageSize={}",
        config.relay_service_url.trim_end_matches('/'),
        path,
        if path.contains('?') { "&" } else { "?" },
        query.page_no,
        query.page_size
    );
    if let Some(operation_type) = query.operation_type {
        url.push_str("&operationType=");
        url.push_str(&path_encode(&operation_type));
    }
    if let Some(error_code) = query.error_code {
        url.push_str("&errorCode=");
        url.push_str(&path_encode(&error_code));
    }
    if let Some(recovered) = query.recovered {
        url.push_str("&recovered=");
        url.push_str(if recovered { "true" } else { "false" });
    }
    let body = get_json_from_relay(config, &url)?;
    decode_api_response(&body, "Partner LLM account errors")
}

pub fn list_llm_provider_channel_tree(
    config: &PartnerClientContext,
) -> PartnerClientResult<Vec<LlmProviderChannelTreeResponse>> {
    let url = format!(
        "{}/llm-provider-channels/tree",
        config.relay_service_url.trim_end_matches('/')
    );
    let body = get_json_from_relay(config, &url)?;
    decode_api_response(&body, "LLM provider channel tree")
}

pub(crate) fn query_account_deletions(
    config: &PartnerClientContext,
    credential_registration_ids: &[String],
) -> PartnerClientResult<Vec<crate::domain::account_deletion::PartnerAccountDeletionFact>> {
    if credential_registration_ids.is_empty() {
        return Ok(Vec::new());
    }
    let url = format!(
        "{}/partner-llm-accounts/deletions/query",
        config.relay_service_url.trim_end_matches('/')
    );
    let body =
        serde_json::json!({ "credentialRegistrationIds": credential_registration_ids }).to_string();
    let response = post_json_to_relay(config, &url, body.as_bytes())?;
    decode_api_response(&response, "query account deletion facts")
}

pub fn delete_partner_llm_account(
    config: &PartnerClientContext,
    credential_registration_id: &str,
) -> PartnerClientResult<()> {
    let credential_registration_id = required_registration_id(credential_registration_id)?;
    let path = format!(
        "/partner-llm-accounts/{}/delete",
        path_encode(credential_registration_id)
    );
    let url = format!("{}{path}", config.relay_service_url.trim_end_matches('/'));
    let body = post_json_to_relay(config, &url, b"{}")?;
    let _: serde_json::Value = decode_api_response(&body, "delete LLM account")?;
    Ok(())
}

pub fn list_partner_private_spaces(
    config: &PartnerClientContext,
) -> PartnerClientResult<Vec<PartnerPrivateSpaceResponse>> {
    let url = format!(
        "{}/partner-private-spaces",
        config.relay_service_url.trim_end_matches('/')
    );
    let body = get_json_from_relay(config, &url)?;
    decode_api_response(&body, "partner private spaces")
}

pub fn set_worker_deployment(
    config: &PartnerClientContext,
    registration_id: &str,
    enabled: bool,
) -> PartnerClientResult<()> {
    let url = format!(
        "{}/partner-llm-accounts/{}/worker-deployment",
        config.relay_service_url.trim_end_matches('/'),
        path_encode(registration_id)
    );
    let request = serialize_relay_request(&serde_json::json!({ "enabled": enabled }))?;
    let body = post_json_to_relay(config, &url, &request)?;
    decode_api_response::<bool>(&body, "set account Worker deployment").map(|_| ())
}

pub fn update_partner_llm_account_routing(
    config: &PartnerClientContext,
    credential_registration_id: &str,
    routing_enabled: Option<bool>,
    public_route_enabled: Option<bool>,
) -> PartnerClientResult<PartnerLlmAccountResponse> {
    let credential_registration_id = credential_registration_id.trim();
    if credential_registration_id.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialRegistrationIdRequired,
            "credential registration id is required",
        ));
    }
    if config.org_id.is_some() {
        if public_route_enabled == Some(true) {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::AccountPurposeForbidden,
                "organization BYOK accounts do not supply the public marketplace",
            ));
        }
        if let Some(enabled) = routing_enabled {
            let path = purpose_scoped_account_path(
                config,
                credential_registration_id,
                primerouter_core::account::AccountPurpose::Byok,
                if enabled { "enable" } else { "disable" },
            )?;
            let body = post_json_to_relay(
                config,
                &format!("{}{path}", config.relay_service_url.trim_end_matches('/')),
                b"{}",
            )?;
            return decode_api_response(&body, "update organization account routing");
        }
        return account_projection(
            config,
            credential_registration_id,
            primerouter_core::account::AccountPurpose::Byok,
        );
    }
    let url = format!(
        "{}/partner-llm-accounts/{}/routing",
        config.relay_service_url.trim_end_matches('/'),
        path_encode(credential_registration_id)
    );
    let request = serialize_relay_request(&UpdatePartnerLlmAccountRoutingRequest {
        routing_enabled,
        public_route_enabled,
    })?;
    let body = post_json_to_relay(config, &url, &request)?;
    decode_api_response(&body, "update LLM account routing")
}

pub fn update_partner_llm_account_private_spaces(
    config: &PartnerClientContext,
    credential_registration_id: &str,
    private_space_ids: &[String],
) -> PartnerClientResult<PartnerLlmAccountResponse> {
    let credential_registration_id = credential_registration_id.trim();
    if credential_registration_id.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialRegistrationIdRequired,
            "credential registration id is required",
        ));
    }
    let url = format!(
        "{}/partner-llm-accounts/{}/private-spaces",
        config.relay_service_url.trim_end_matches('/'),
        path_encode(credential_registration_id)
    );
    let request = serialize_relay_request(&UpdatePartnerLlmAccountPrivateSpacesRequest {
        private_space_ids: private_space_ids.to_vec(),
    })?;
    let body = post_json_to_relay(config, &url, &request)?;
    decode_api_response(&body, "update LLM account private spaces")
}

pub fn update_partner_llm_account_profile(
    config: &PartnerClientContext,
    credential_registration_id: &str,
    account_purpose: primerouter_core::account::AccountPurpose,
    account_display_name: &str,
) -> PartnerClientResult<()> {
    let credential_registration_id = credential_registration_id.trim();
    if credential_registration_id.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialRegistrationIdRequired,
            "credential registration id is required",
        ));
    }
    let account_display_name = account_display_name.trim();
    if account_display_name.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::AccountDisplayNameRequired,
            "account display name is required",
        ));
    }
    let path = match account_purpose {
        primerouter_core::account::AccountPurpose::Standard => format!(
            "/partner-llm-accounts/{}/profile",
            path_encode(credential_registration_id)
        ),
        primerouter_core::account::AccountPurpose::Moderation => format!(
            "/partner-moderation-accounts/{}/profile",
            path_encode(credential_registration_id)
        ),
        primerouter_core::account::AccountPurpose::Byok => purpose_scoped_account_path(
            config,
            credential_registration_id,
            primerouter_core::account::AccountPurpose::Byok,
            "profile",
        )?,
    };
    let url = format!("{}{path}", config.relay_service_url.trim_end_matches('/'));
    let request = serialize_relay_request(&UpdatePartnerLlmAccountProfileRequest {
        account_display_name,
    })?;
    let body = post_json_to_relay(config, &url, &request)?;
    let _: serde_json::Value = decode_api_response(&body, "update LLM account profile")?;
    Ok(())
}

pub fn recheck_partner_llm_account(
    config: &PartnerClientContext,
    credential_registration_id: &str,
    account_purpose: primerouter_core::account::AccountPurpose,
    request_id: Option<&str>,
) -> PartnerClientResult<PartnerLlmAccountResponse> {
    post_partner_llm_account_lifecycle_action(
        config,
        credential_registration_id,
        account_purpose,
        &request_id
            .map(|id| {
                format!(
                    "{}?{}",
                    if account_purpose == primerouter_core::account::AccountPurpose::Byok {
                        "refresh-models"
                    } else {
                        "recheck"
                    },
                    url::form_urlencoded::Serializer::new(String::new())
                        .append_pair("requestId", id)
                        .finish()
                )
            })
            .unwrap_or_else(|| {
                if account_purpose == primerouter_core::account::AccountPurpose::Byok {
                    "refresh-models".into()
                } else {
                    "recheck".into()
                }
            }),
        "recheck Partner LLM account",
    )
}

pub fn partner_llm_account_connection_test_options(
    config: &PartnerClientContext,
    credential_registration_id: &str,
    account_purpose: primerouter_core::account::AccountPurpose,
) -> PartnerClientResult<PartnerLlmAccountConnectionTestOptions> {
    let credential_registration_id = required_registration_id(credential_registration_id)?;
    let path = purpose_scoped_account_path(
        config,
        credential_registration_id,
        account_purpose,
        "connection-test/options",
    )?;
    let url = format!("{}{path}", config.relay_service_url.trim_end_matches('/'));
    let body = get_json_from_relay(config, &url)?;
    decode_api_response(&body, "read Partner LLM account connection test options")
}

pub fn test_partner_llm_account_connection(
    config: &PartnerClientContext,
    credential_registration_id: &str,
    account_purpose: primerouter_core::account::AccountPurpose,
    request: &PartnerLlmAccountConnectionTestRequest,
) -> PartnerClientResult<PartnerLlmAccountConnectionTestResult> {
    let credential_registration_id = required_registration_id(credential_registration_id)?;
    let path = purpose_scoped_account_path(
        config,
        credential_registration_id,
        account_purpose,
        "connection-test",
    )?;
    let url = format!("{}{path}", config.relay_service_url.trim_end_matches('/'));
    let request = serialize_relay_request(request)?;
    // Relay/Worker owns the execution deadline; a short control-request timeout
    // must not report a model failure while that execution is still active.
    let body = crate::infrastructure::relay::post_json_to_relay_with_timeout(
        config, &url, &request, None,
    )?;
    decode_api_response(&body, "test Partner LLM account connection")
}

pub fn stream_partner_llm_account_connection_test<FOpen, FEvent>(
    config: &PartnerClientContext,
    credential_registration_id: &str,
    account_purpose: primerouter_core::account::AccountPurpose,
    request: &PartnerLlmAccountConnectionTestRequest,
    on_open: FOpen,
    mut on_event: FEvent,
) -> PartnerClientResult<()>
where
    FOpen: FnOnce(),
    FEvent: FnMut(&str, &str) -> bool,
{
    use std::io::{BufRead, BufReader};

    let credential_registration_id = required_registration_id(credential_registration_id)?;
    let path = purpose_scoped_account_path(
        config,
        credential_registration_id,
        account_purpose,
        "connection-test?stream=true",
    )?;
    let url = format!("{}{path}", config.relay_service_url.trim_end_matches('/'));
    let body = serialize_relay_request(request)?;
    let mut headers = crate::infrastructure::relay::relay_profile_headers(config);
    headers.insert(
        reqwest::header::ACCEPT,
        reqwest::header::HeaderValue::from_static("text/event-stream, application/json"),
    );
    headers.insert(
        reqwest::header::CONTENT_TYPE,
        reqwest::header::HeaderValue::from_static("application/json"),
    );
    headers.insert(
        reqwest::header::HeaderName::from_static("partner-api-key"),
        reqwest::header::HeaderValue::from_str(config.partner_api_key.trim()).map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::RelayAccountRequestSerializationFailed,
                error.to_string(),
            )
        })?,
    );
    let client = reqwest::blocking::Client::builder()
        .dns_resolver(primerouter_transport::dns::client_resolver())
        .timeout(None)
        .build()
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::RelayHttpRequestFailed,
                error.without_url().to_string(),
            )
        })?;
    let response = client
        .post(&url)
        .headers(headers)
        .body(body)
        .send()
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::RelayHttpRequestFailed,
                error.without_url().to_string(),
            )
        })?;
    if !response.status().is_success() {
        let status = response.status();
        let err_body = response.bytes().map(|b| b.to_vec()).unwrap_or_default();
        let _: serde_json::Value =
            decode_api_response(&err_body, "test Partner LLM account connection")?;
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::RelayHttpRequestFailed,
            format!("Relay returned HTTP {}", status.as_u16()),
        ));
    }
    on_open();
    let reader = BufReader::new(response);
    let mut event_name = String::new();
    let mut data_lines: Vec<String> = Vec::new();
    for line in reader.lines() {
        let line = match line {
            Ok(value) => value,
            Err(_) => break,
        };
        if let Some(rest) = line.strip_prefix("event:") {
            event_name = rest.trim().to_string();
            continue;
        }
        if let Some(rest) = line.strip_prefix("data:") {
            data_lines.push(rest.trim_start().to_string());
            continue;
        }
        if line.is_empty() {
            if !data_lines.is_empty() {
                let name = if event_name.is_empty() {
                    "message"
                } else {
                    event_name.as_str()
                };
                let payload = data_lines.join("\n");
                let keep_going = on_event(name, &payload);
                event_name.clear();
                data_lines.clear();
                if !keep_going {
                    return Ok(());
                }
            } else {
                event_name.clear();
            }
        }
    }
    if !data_lines.is_empty() {
        let name = if event_name.is_empty() {
            "message"
        } else {
            event_name.as_str()
        };
        let payload = data_lines.join("\n");
        let _ = on_event(name, &payload);
    }
    Ok(())
}

pub fn refresh_partner_llm_account_usage(
    config: &PartnerClientContext,
    credential_registration_id: &str,
    account_purpose: primerouter_core::account::AccountPurpose,
) -> PartnerClientResult<PartnerLlmAccountResponse> {
    post_partner_llm_account_lifecycle_action(
        config,
        credential_registration_id,
        account_purpose,
        "usage/refresh",
        "refresh Partner LLM account usage",
    )
}

pub fn account_reset_result(
    config: &PartnerClientContext,
    account_id: &str,
    operation_id: &str,
) -> PartnerClientResult<primerouter_core::account_benefits::AccountResetLookup> {
    let url = format!(
        "{}/partner-llm-accounts/{}/benefits/resets/{}",
        config.relay_service_url.trim_end_matches('/'),
        path_encode(account_id),
        path_encode(operation_id)
    );
    decode_api_response(
        &get_json_from_relay(config, &url)?,
        "query account reset outcome",
    )
}

pub fn credential_provision_evidence(
    config: &PartnerClientContext,
    provision_id: &str,
) -> PartnerClientResult<crate::domain::partner_llm_account::CredentialProvisionEvidence> {
    let url = format!(
        "{}/partner-credentials/provisions/{}",
        config.relay_service_url.trim_end_matches('/'),
        path_encode(provision_id)
    );
    decode_api_response(
        &get_json_from_relay(config, &url)?,
        "read credential provision evidence",
    )
}

pub fn account_benefits(
    config: &PartnerClientContext,
    account_id: &str,
) -> PartnerClientResult<primerouter_core::account_benefits::AccountBenefits> {
    let url = format!(
        "{}/partner-llm-accounts/{}/benefits",
        config.relay_service_url.trim_end_matches('/'),
        path_encode(account_id)
    );
    decode_api_response(
        &get_json_from_relay(config, &url)?,
        "query account reset cards and points",
    )
}

pub fn reset_account_benefits(
    config: &PartnerClientContext,
    account_id: &str,
    operation_id: &str,
) -> PartnerClientResult<primerouter_core::account_benefits::AccountResetResult> {
    let url = format!(
        "{}/partner-llm-accounts/{}/benefits/reset",
        config.relay_service_url.trim_end_matches('/'),
        path_encode(account_id)
    );
    let mut headers = crate::infrastructure::relay::relay_profile_headers(config);
    headers.insert(
        "idempotency-key",
        operation_id.parse().map_err(|_| {
            PartnerClientError::new(
                PartnerClientApiStatus::RelayAccountRequestSerializationFailed,
                "invalid reset confirmation ID",
            )
        })?,
    );
    let body = primerouter_transport::http::relay_client::post_json_with_key_header_and_headers(
        reqwest::header::HeaderName::from_static("partner-api-key"),
        &config.partner_api_key,
        &url,
        b"{}",
        headers,
    )?;
    decode_api_response(&body, "reset account quota")
}

fn post_partner_llm_account_lifecycle_action(
    config: &PartnerClientContext,
    credential_registration_id: &str,
    account_purpose: primerouter_core::account::AccountPurpose,
    action: &str,
    operation: &str,
) -> PartnerClientResult<PartnerLlmAccountResponse> {
    let credential_registration_id = credential_registration_id.trim();
    if credential_registration_id.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialRegistrationIdRequired,
            "credential registration id is required",
        ));
    }
    let path =
        purpose_scoped_account_path(config, credential_registration_id, account_purpose, action)?;
    let url = format!("{}{path}", config.relay_service_url.trim_end_matches('/'));
    // Recheck and usage/refresh invoke Relay/Worker upstream probes that own their execution deadline.
    let body =
        crate::infrastructure::relay::post_json_to_relay_with_timeout(config, &url, b"{}", None)?;
    decode_api_response(&body, operation)
}

fn purpose_scoped_account_path(
    config: &PartnerClientContext,
    credential_registration_id: &str,
    account_purpose: primerouter_core::account::AccountPurpose,
    action: &str,
) -> PartnerClientResult<String> {
    let prefix = match account_purpose {
        primerouter_core::account::AccountPurpose::Standard => "/partner-llm-accounts",
        primerouter_core::account::AccountPurpose::Moderation => "/admin/moderation/accounts",
        primerouter_core::account::AccountPurpose::Byok => "/partner-byok-accounts",
    };
    let mut path = format!(
        "{prefix}/{}/{}",
        path_encode(credential_registration_id),
        action
    );
    if account_purpose == primerouter_core::account::AccountPurpose::Byok {
        let org_id = config.org_id.as_deref().ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::AccountPurposeForbidden,
                "organization account access requires an organization session",
            )
        })?;
        let separator = if path.contains('?') { '&' } else { '?' };
        path.push(separator);
        path.push_str("orgId=");
        path.push_str(&path_encode(org_id));
    }
    Ok(path)
}

fn required_registration_id(value: &str) -> PartnerClientResult<&str> {
    let value = value.trim();
    if value.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialRegistrationIdRequired,
            "credential registration id is required",
        ));
    }
    Ok(value)
}

const PAGE_SIZE: u64 = 500;
const MAX_PAGES: u64 = 10_000;

fn serialize_relay_request<T: Serialize>(request: &T) -> PartnerClientResult<Vec<u8>> {
    serde_json::to_vec(request).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::RelayAccountRequestSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })
}
