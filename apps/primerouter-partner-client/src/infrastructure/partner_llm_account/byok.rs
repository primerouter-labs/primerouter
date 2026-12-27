use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::oauth_account::RuntimeConfigRevisionAction;
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::partner_llm_account::{
    OrgCustomChannelResponse, PartnerByokAccountProvisionRequest, PartnerByokAccountQuery,
    PartnerCredentialRegistrationPreparationResponse, PartnerLlmAccountConnectionTestRequest,
    PartnerLlmAccountConnectionTestResult, PartnerLlmAccountErrorEventPage,
    PartnerLlmAccountErrorEventQuery, PartnerLlmAccountResponse,
};
use crate::infrastructure::credential_sync::load_or_create_partner_credential_sync_key;
use crate::infrastructure::database::PartnerDatabase;
use crate::infrastructure::partner_llm_account::list_llm_provider_channel_tree;
use crate::infrastructure::relay::{
    decode_api_response, get_json_from_relay, path_encode, post_json_to_relay,
    post_json_to_relay_with_timeout,
};
use crate::infrastructure::trust::session::partner_e2ee_session_for_credential;
use crate::infrastructure::trust::util::unix_now;
use crate::infrastructure::trust::{
    PartnerCredentialUploadRequest, build_partner_credential_upload_envelope,
};
use primerouter_core::account::{AccountPurpose, PartnerAccountKeyType};
use primerouter_trust::{
    PartnerAccountEgressSource, PartnerCredentialAuthMode, PartnerCredentialRefreshOwner,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const BYOK_PAGE_SIZE: u64 = 500;
const BYOK_MAX_PAGES: u64 = 10_000;

pub(crate) fn list_org_custom_channels(
    config: &PartnerClientContext,
    org_id: Option<&str>,
) -> PartnerClientResult<Vec<OrgCustomChannelResponse>> {
    let effective_org_id = org_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            config
                .org_id
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
        });
    let base = config.relay_service_url.trim_end_matches('/');
    if let Some(org_id) = effective_org_id {
        let primary_url = format!("{base}/relay/org/{}/custom-channels", path_encode(org_id));
        match get_json_from_relay(config, &primary_url) {
            Ok(body) => return decode_custom_channel_list(&body),
            Err(error) if error.http_code() == 404 => {}
            Err(error) => return Err(error),
        }
    }
    let fallback_url = format!("{base}/partner-byok-accounts/custom-channels");
    let body = get_json_from_relay(config, &fallback_url)?;
    decode_custom_channel_list(&body)
}

fn decode_custom_channel_list(body: &[u8]) -> PartnerClientResult<Vec<OrgCustomChannelResponse>> {
    let value: serde_json::Value = decode_api_response(body, "organization custom channels")?;
    if value.is_array() {
        serde_json::from_value(value).map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::RelayAccountRequestSerializationFailed,
                error.to_string(),
            )
            .with_source(error)
        })
    } else if let Some(items) = value.get("items").cloned() {
        serde_json::from_value(items).map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::RelayAccountRequestSerializationFailed,
                error.to_string(),
            )
            .with_source(error)
        })
    } else {
        Ok(Vec::new())
    }
}

pub(crate) fn list_partner_byok_accounts(
    config: &PartnerClientContext,
    query: &PartnerByokAccountQuery,
) -> PartnerClientResult<Vec<PartnerLlmAccountResponse>> {
    let effective_org_id = query
        .org_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            config
                .org_id
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
        });
    let base = config.relay_service_url.trim_end_matches('/');
    let mut page_no = 1_u64;
    let mut accounts = Vec::new();
    loop {
        let mut qs = url::form_urlencoded::Serializer::new(String::new());
        qs.append_pair("pageNo", &page_no.to_string());
        qs.append_pair("pageSize", &BYOK_PAGE_SIZE.to_string());
        if let Some(org_id) = effective_org_id {
            qs.append_pair("orgId", org_id);
        }
        if let Some(keyword) = query
            .keyword
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            qs.append_pair("keyword", keyword);
        }
        if let Some(custom_channel_id) = query
            .custom_channel_id
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            qs.append_pair("customChannelId", custom_channel_id);
        }
        let url = format!("{base}/partner-byok-accounts?{}", qs.finish());
        let body = get_json_from_relay(config, &url)?;
        let value: serde_json::Value = decode_api_response(&body, "Partner BYOK accounts")?;
        let page: Vec<PartnerLlmAccountResponse> = if value.is_array() {
            serde_json::from_value(value).map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::RelayAccountRequestSerializationFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?
        } else if let Some(items) = value.get("items").cloned() {
            serde_json::from_value(items).map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::RelayAccountRequestSerializationFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?
        } else {
            Vec::new()
        };
        let page_len = page.len();
        accounts.extend(page);
        if page_len < BYOK_PAGE_SIZE as usize {
            return Ok(accounts);
        }
        page_no = page_no.saturating_add(1);
        if page_no > BYOK_MAX_PAGES {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::RelayPaginationLimitExceeded,
                "BYOK account pagination exceeded the safety limit",
            ));
        }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PrepareByokCredentialRequest {
    org_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    custom_channel_id: Option<String>,
    account_purpose: AccountPurpose,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_worker_name: Option<String>,
    partner_instance_id: String,
    channel_id: String,
    partner_llm_account_key: String,
    partner_llm_account_key_type: PartnerAccountKeyType,
    credential_auth_mode: PartnerCredentialAuthMode,
    refresh_owner: PartnerCredentialRefreshOwner,
    configured_egress_source: PartnerAccountEgressSource,
    account_display_name: String,
    runtime_config_revision_action: RuntimeConfigRevisionAction,
    #[serde(skip_serializing_if = "Option::is_none")]
    credential_registration_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expected_runtime_config_revision: Option<u64>,
    runtime_config_revision: u64,
    token_revision: u64,
    runtime_config_revision_id: String,
    upstream_account_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    credential_hint: Option<String>,
    bootstrap_refresh_requested: bool,
}

#[derive(serde::Deserialize)]
struct PreparedByokPlacement {
    #[serde(flatten)]
    registration: PartnerCredentialRegistrationPreparationResponse,
    #[serde(rename = "workerName")]
    worker_name: String,
}

pub(crate) fn provision_partner_byok_account(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    request: PartnerByokAccountProvisionRequest,
) -> PartnerClientResult<serde_json::Value> {
    let org_id = request
        .org_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            config
                .org_id
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
        })
        .map(str::to_string)
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::AccountPurposeForbidden,
                "organization ID is required to provision a BYOK account",
            )
        })?;
    let api_key = request.api_key.trim().to_string();
    if api_key.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialAuthModeUnsupported,
            "BYOK accounts require a non-empty API key",
        ));
    }
    let account_display_name = request
        .account_display_name
        .trim()
        .chars()
        .take(128)
        .collect::<String>()
        .trim()
        .to_string();
    if account_display_name.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::AccountDisplayNameRequired,
            "account display name is required",
        ));
    }
    let custom_channel_id = request
        .custom_channel_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    let channel = resolve_byok_channel(config, &org_id, &request, custom_channel_id.as_deref())?;
    let proxy_id = request
        .proxy_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let proxy = match proxy_id.as_deref() {
        Some(proxy_id) => database
            .partner_proxy_config(&config.user_id, proxy_id)
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::ProxyStoreReadFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?,
        None => None,
    };
    if matches!(
        request.egress_source,
        PartnerAccountEgressSource::Proxy | PartnerAccountEgressSource::PartnerProxy
    ) != proxy.is_some()
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::AccountEgressProxyRequired,
            "account proxy and egress mode disagree",
        ));
    }

    let now = unix_now();
    let key_hash = format!("{:x}", Sha256::digest(api_key.as_bytes()));
    let existing = list_partner_byok_accounts(
        config,
        &PartnerByokAccountQuery {
            org_id: Some(org_id.clone()),
            ..Default::default()
        },
    )?
    .into_iter()
    .find(|account| {
        account.channel_id == channel.channel_id
            && account.custom_channel_id == custom_channel_id
            && account.partner_llm_account_key == key_hash
    });
    let egress_changed = existing
        .as_ref()
        .is_some_and(|account| account.configured_egress_source != Some(request.egress_source));
    let revision_id = match existing.as_ref() {
        Some(account) if !egress_changed => account.runtime_config_revision_id.clone(),
        _ => Uuid::now_v7().to_string(),
    };
    let credential_hint = mask_api_key_hint(&api_key);
    let prepare_request = PrepareByokCredentialRequest {
        org_id: org_id.clone(),
        custom_channel_id: custom_channel_id.clone(),
        account_purpose: AccountPurpose::Byok,
        target_worker_name: request
            .target_worker_name
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string),
        partner_instance_id: config.client_instance_id.clone(),
        channel_id: channel.channel_id.clone(),
        partner_llm_account_key: key_hash.clone(),
        partner_llm_account_key_type: PartnerAccountKeyType::ApiKeySha256,
        credential_auth_mode: PartnerCredentialAuthMode::ApiKey,
        refresh_owner: PartnerCredentialRefreshOwner::Worker,
        configured_egress_source: request.egress_source,
        account_display_name: account_display_name.clone(),
        runtime_config_revision_action: match existing.as_ref() {
            None => RuntimeConfigRevisionAction::Register,
            Some(_) if egress_changed => RuntimeConfigRevisionAction::EgressChange,
            Some(_) => RuntimeConfigRevisionAction::Restore,
        },
        credential_registration_id: existing
            .as_ref()
            .map(|a| a.credential_registration_id.clone()),
        expected_runtime_config_revision: existing.as_ref().map(|a| a.runtime_config_revision),
        runtime_config_revision: existing
            .as_ref()
            .map_or(1, |a| a.runtime_config_revision + u64::from(egress_changed)),
        token_revision: existing.as_ref().map_or(1, |a| a.token_revision),
        runtime_config_revision_id: revision_id,
        upstream_account_id: key_hash,
        credential_hint,
        bootstrap_refresh_requested: false,
    };
    let base = config.relay_service_url.trim_end_matches('/');
    let prepare_body = serde_json::to_vec(&prepare_request).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::CredentialPreparationRequestSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let prepare_response = post_json_to_relay(
        config,
        &format!("{base}/partner-byok-accounts/prepare"),
        &prepare_body,
    )?;
    let PreparedByokPlacement {
        registration: preparation,
        worker_name,
    } = decode_api_response(&prepare_response, "prepare BYOK credential registration")?;

    let e2ee_session = partner_e2ee_session_for_credential(
        config,
        database,
        None,
        Some((&preparation, &worker_name)),
        false,
    )?;
    let sync_key =
        load_or_create_partner_credential_sync_key(database, config, now).map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::CredentialSyncKeyStoreFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
    let _binding = matches!(
        request.egress_source,
        PartnerAccountEgressSource::PartnerClient | PartnerAccountEgressSource::PartnerProxy
    )
    .then(|| {
        database.pending_egress.bind(
            &config.user_id,
            &preparation.credential_registration_id,
            preparation.runtime_config_revision,
            proxy.as_ref(),
            channel.allowed_exact_hosts.clone(),
            true,
        )
    });
    let envelope = build_partner_credential_upload_envelope(
        &e2ee_session,
        &preparation,
        &sync_key.sync_key_id,
        &sync_key.keypair,
        1,
        PartnerCredentialUploadRequest {
            standby: false,
            local_installation: None,
            egress_source: request.egress_source,
            refresh_owner: PartnerCredentialRefreshOwner::Worker,
            channel_id: channel.channel_id.clone(),
            upstream_account_id: prepare_request.upstream_account_id,
            access_token: api_key,
            refresh_token: None,
            id_token: None,
            email: None,
            account_id: None,
            organization_id: None,
            organization_role: None,
            web_session_cookie: None,
            access_token_expires_at_unix: None,
            auth_mode: PartnerCredentialAuthMode::ApiKey,
            cpa_provider: None,
            cpa_auth_json: None,
            proxy,
            allowed_upstream_domains: channel.allowed_exact_hosts.clone(),
            allowed_upstream_domains_exact: true,
        },
    )?;
    let mut envelope_value = serde_json::to_value(&envelope).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::CredentialEnvelopeSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    if let Some(obj) = envelope_value.as_object_mut() {
        obj.insert(
            "orgId".to_string(),
            serde_json::Value::String(org_id.clone()),
        );
        obj.insert(
            "accountPurpose".to_string(),
            serde_json::Value::String(AccountPurpose::Byok.as_str().to_string()),
        );
        if let Some(custom_id) = custom_channel_id.as_ref() {
            obj.insert(
                "customChannelId".to_string(),
                serde_json::Value::String(custom_id.clone()),
            );
        }
    }
    let envelope_json = serde_json::to_vec(&envelope_value).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::CredentialEnvelopeSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let provision_response = post_json_to_relay(
        config,
        &format!("{base}/partner-byok-accounts/provision"),
        &envelope_json,
    )
    .map_err(|error| error.with_provision_request(preparation.provision_id.clone()))?;

    let egress_wire = request.egress_source.as_wire_name();
    database
        .record_local_byok_account_blocking(
            &config.user_id,
            &org_id,
            &channel.llm_provider_code,
            &channel.channel_id,
            &channel.channel_code,
            custom_channel_id.as_deref(),
            &account_display_name,
            &preparation.credential_registration_id,
            preparation.runtime_config_revision,
            egress_wire,
            proxy_id.as_deref(),
            &channel.allowed_exact_hosts,
            now,
        )
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::ProxyAccountBindingFailed,
                "save BYOK account egress",
            )
            .with_source(error)
        })?;

    if let Ok(decoded) =
        decode_api_response::<serde_json::Value>(&provision_response, "provision BYOK credential")
    {
        Ok(decoded)
    } else {
        serde_json::from_slice(&provision_response).map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::CredentialUploadResponseJsonInvalid,
                error.to_string(),
            )
            .with_source(error)
        })
    }
}

pub(crate) fn test_partner_byok_account_connection(
    config: &PartnerClientContext,
    account_id: &str,
    request: &PartnerLlmAccountConnectionTestRequest,
) -> PartnerClientResult<PartnerLlmAccountConnectionTestResult> {
    let account_id = require_byok_account_id(account_id)?;
    let url = format!(
        "{}/partner-byok-accounts/{}/connection-test",
        config.relay_service_url.trim_end_matches('/'),
        path_encode(account_id)
    );
    let body = serde_json::to_vec(request).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::RelayAccountRequestSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let response = post_json_to_relay_with_timeout(config, &url, &body, None)?;
    decode_api_response(&response, "test BYOK account connection")
}

pub(crate) fn refresh_partner_byok_account_models(
    config: &PartnerClientContext,
    account_id: &str,
) -> PartnerClientResult<serde_json::Value> {
    let account_id = require_byok_account_id(account_id)?;
    let url = format!(
        "{}/partner-byok-accounts/{}/refresh-models",
        config.relay_service_url.trim_end_matches('/'),
        path_encode(account_id)
    );
    let response = post_json_to_relay_with_timeout(config, &url, b"{}", None)?;
    decode_api_response(&response, "refresh BYOK account models")
}

pub(crate) fn set_partner_byok_account_enabled(
    config: &PartnerClientContext,
    account_id: &str,
    enabled: bool,
) -> PartnerClientResult<serde_json::Value> {
    let account_id = require_byok_account_id(account_id)?;
    let action = if enabled { "enable" } else { "disable" };
    let url = format!(
        "{}/partner-byok-accounts/{}/{}",
        config.relay_service_url.trim_end_matches('/'),
        path_encode(account_id),
        action
    );
    let response = post_json_to_relay(config, &url, b"{}")?;
    decode_api_response(&response, "toggle BYOK account status")
}

pub(crate) fn delete_partner_byok_account(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    account_id: &str,
) -> PartnerClientResult<()> {
    let account_id = require_byok_account_id(account_id)?;
    let url = format!(
        "{}/partner-byok-accounts/{}/delete",
        config.relay_service_url.trim_end_matches('/'),
        path_encode(account_id)
    );
    let response = post_json_to_relay(config, &url, b"{}")?;
    let _: serde_json::Value = decode_api_response(&response, "delete BYOK account")?;
    let _ = database.delete_local_byok_account_blocking(&config.user_id, account_id);
    Ok(())
}

pub(crate) fn list_partner_byok_account_errors(
    config: &PartnerClientContext,
    account_id: &str,
    query: PartnerLlmAccountErrorEventQuery,
) -> PartnerClientResult<PartnerLlmAccountErrorEventPage> {
    let account_id = require_byok_account_id(account_id)?;
    let query = query.normalize()?;
    let mut url = format!(
        "{}/partner-byok-accounts/{}/errors?pageNo={}&pageSize={}",
        config.relay_service_url.trim_end_matches('/'),
        path_encode(account_id),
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
    let response = get_json_from_relay(config, &url)?;
    decode_api_response(&response, "BYOK account errors")
}

struct ByokChannelIdentity {
    channel_id: String,
    channel_code: String,
    llm_provider_code: String,
    allowed_exact_hosts: Vec<String>,
}

fn resolve_byok_channel(
    config: &PartnerClientContext,
    org_id: &str,
    request: &PartnerByokAccountProvisionRequest,
    custom_channel_id: Option<&str>,
) -> PartnerClientResult<ByokChannelIdentity> {
    if let Some(custom_id) = custom_channel_id {
        let custom_channels = list_org_custom_channels(config, Some(org_id))?;
        let custom = custom_channels
            .into_iter()
            .find(|channel| channel.id == custom_id)
            .ok_or_else(|| {
                PartnerClientError::new(
                    PartnerClientApiStatus::LlmProviderChannelUnavailable,
                    format!("organization custom channel was not found: {custom_id}"),
                )
            })?;
        let allowed_exact_hosts = if let Some(execution_config) = custom.execution_config.as_ref() {
            crate::domain::allowed_domains::extract_exact_hosts_from_execution_config(
                execution_config,
            )?
        } else {
            primerouter_trust::domain_allowlist::normalize_allowed_domains(
                &custom.allowed_upstream_domains,
                true,
            )
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::TeeTrustPolicyDenied,
                    format!("custom BYOK channel allowed hosts are invalid: {error}"),
                )
            })?
        };
        return Ok(ByokChannelIdentity {
            channel_id: custom.id,
            channel_code: custom.code,
            llm_provider_code: custom.llm_provider_code,
            allowed_exact_hosts,
        });
    }

    let all_channels: Vec<crate::domain::partner_llm_account::LlmProviderChannelResponse> =
        list_llm_provider_channel_tree(config)?
            .into_iter()
            .flat_map(|provider| provider.channels.into_iter())
            .filter(|channel| {
                channel
                    .credential_auth_modes
                    .iter()
                    .any(|mode| mode == PartnerCredentialAuthMode::ApiKey.as_wire_name())
            })
            .collect();

    let requested_channel_id = request
        .channel_id
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let requested_channel_code = request
        .channel_code
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let requested_provider = request
        .llm_provider_code
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());

    let channel = all_channels
        .into_iter()
        .find(|channel| {
            requested_channel_id.is_none_or(|id| channel.channel_id == id)
                && requested_channel_code.is_none_or(|code| channel.channel_code == code)
                && requested_provider.is_none_or(|provider| channel.llm_provider_code == provider)
        })
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::LlmProviderChannelUnavailable,
                "selected BYOK channel is unavailable or does not support API Key authentication",
            )
        })?;
    let exact_hosts: Vec<String> = crate::domain::allowed_domains::official_api_key_exact_hosts(
        &channel.llm_provider_code,
    )
    .iter()
    .map(|host| (*host).to_string())
    .collect();
    let allowed_exact_hosts = if !exact_hosts.is_empty() {
        if !channel.allowed_upstream_domains.is_empty()
            && !primerouter_trust::domain_allowlist::is_subset_of(
                &exact_hosts,
                true,
                &channel.allowed_upstream_domains,
            )
        {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::TeeTrustPolicyDenied,
                format!(
                    "official BYOK channel '{}/{}' allowed domains do not cover expected API host(s)",
                    channel.llm_provider_code, channel.channel_code
                ),
            ));
        }
        exact_hosts
    } else {
        primerouter_trust::domain_allowlist::normalize_allowed_domains(
            &channel.allowed_upstream_domains,
            true,
        )
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::TeeTrustPolicyDenied,
                format!("BYOK channel allowed hosts are invalid: {error}"),
            )
        })?
    };
    Ok(ByokChannelIdentity {
        channel_id: channel.channel_id,
        channel_code: channel.channel_code,
        llm_provider_code: channel.llm_provider_code,
        allowed_exact_hosts,
    })
}

fn require_byok_account_id(value: &str) -> PartnerClientResult<&str> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::CredentialRegistrationIdRequired,
            "BYOK account id is required",
        ));
    }
    Ok(trimmed)
}

fn mask_api_key_hint(api_key: &str) -> Option<String> {
    let chars: Vec<char> = api_key.chars().collect();
    if chars.len() <= 8 {
        return Some("***".to_string());
    }
    let prefix: String = chars.iter().take(4).collect();
    let suffix: String = chars.iter().skip(chars.len() - 4).collect();
    Some(format!("{prefix}...{suffix}"))
}
