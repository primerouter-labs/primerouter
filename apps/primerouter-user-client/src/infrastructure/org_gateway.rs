use crate::domain::client_config::{ClientRuntimeConfig, OrgGatewayConfig};
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::user::ClientUser;
use crate::infrastructure::relay::{decode_api_response, relay_http_client_error};
use primerouter_transport::http::relay_client;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tonic::codegen::http::{HeaderMap, HeaderValue, header::HeaderName};

const ORG_GATEWAY_KEY_TTL: Duration = Duration::from_secs(15);

#[derive(Debug, Clone)]
pub(crate) struct ResolvedOrgGatewayIdentity {
    pub(crate) user: ClientUser,
    pub(crate) model_fallbacks: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone)]
struct CachedOrgGatewayEntry {
    identity: ResolvedOrgGatewayIdentity,
    cached_at: Instant,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrgGatewayResolveResponse {
    valid: bool,
    #[serde(default)]
    org_id: Option<String>,
    #[serde(default)]
    user_id: String,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    api_key_id: String,
    #[serde(default)]
    api_key_name: Option<String>,
    #[serde(default)]
    member_active: Option<bool>,
    #[serde(
        default,
        deserialize_with = "crate::domain::client_policy::deserialize_model_fallbacks"
    )]
    model_fallbacks: BTreeMap<String, Vec<String>>,
}

pub(crate) fn resolve_employee_key(
    runtime: &ClientRuntimeConfig,
    employee_api_key: &str,
) -> UserClientResult<Option<ResolvedOrgGatewayIdentity>> {
    let Some(org_gateway) = runtime.org_gateway.as_ref() else {
        return Ok(None);
    };
    let employee_api_key = employee_api_key.trim();
    if employee_api_key.is_empty() {
        return Ok(None);
    }
    let cache_key = cache_key(
        &runtime.relay_service_url,
        &org_gateway.org_id,
        employee_api_key,
    );
    let now = Instant::now();
    {
        let mut cache = key_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        prune_expired_entries(&mut cache, now);
        if let Some(entry) = cache.get(&cache_key) {
            return Ok(Some(entry.identity.clone()));
        }
    }

    let resolved = fetch_employee_identity(runtime, org_gateway, employee_api_key);
    match resolved {
        Ok(identity) => {
            let now = Instant::now();
            let mut cache = key_cache()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            prune_expired_entries(&mut cache, now);
            cache.insert(
                cache_key,
                CachedOrgGatewayEntry {
                    identity: identity.clone(),
                    cached_at: now,
                },
            );
            Ok(Some(identity))
        }
        Err(error) => {
            if error.http_code() == 401 || error.http_code() == 403 {
                let mut cache = key_cache()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                prune_expired_entries(&mut cache, Instant::now());
                cache.remove(&cache_key);
            }
            Err(error)
        }
    }
}

pub(crate) fn evict_employee_key(relay_service_url: &str, org_id: &str, employee_api_key: &str) {
    let cache_key = cache_key(relay_service_url, org_id, employee_api_key.trim());
    let mut cache = key_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    prune_expired_entries(&mut cache, Instant::now());
    cache.remove(&cache_key);
}

fn prune_expired_entries(cache: &mut HashMap<[u8; 32], CachedOrgGatewayEntry>, now: Instant) {
    cache.retain(|_, entry| now.saturating_duration_since(entry.cached_at) < ORG_GATEWAY_KEY_TTL);
}

fn fetch_employee_identity(
    runtime: &ClientRuntimeConfig,
    org_gateway: &OrgGatewayConfig,
    employee_api_key: &str,
) -> UserClientResult<ResolvedOrgGatewayIdentity> {
    let url = format!(
        "{}/relay/org-gateway/resolve-key",
        runtime.relay_service_url.trim_end_matches('/')
    );
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-primerouter-tee-profile",
        HeaderValue::from_str(runtime.attestation_verifier.tee_profile().as_wire_name())
            .expect("valid TEE profile header"),
    );
    if let Ok(value) = HeaderValue::from_str(org_gateway.org_gateway_key.trim()) {
        headers.insert("x-org-gateway-key", value);
    }
    let body = serde_json::json!({
        "employeeApiKey": employee_api_key,
        "rawApiKey": employee_api_key,
        "orgId": org_gateway.org_id,
    })
    .to_string();
    let response = relay_client::post_json_with_key_header_and_headers(
        HeaderName::from_static("org-gateway-key"),
        org_gateway.org_gateway_key.trim(),
        &url,
        body.as_bytes(),
        headers,
    )
    .map_err(relay_http_client_error)?;
    let decoded: OrgGatewayResolveResponse =
        decode_api_response(&response, "resolve organization gateway employee key")?;
    let api_key_id = decoded.api_key_id.trim();
    if !decoded.valid
        || decoded.member_active == Some(false)
        || decoded.user_id.trim().is_empty()
        || !crate::application::user_session::is_safe_path_segment(api_key_id)
    {
        return Err(UserClientError::new(
            UserClientApiStatus::LocalKeyNotFound,
            "Employee API key is invalid, revoked, or inactive in this organization",
        ));
    }
    if let Some(returned_org_id) = decoded
        .org_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && returned_org_id != org_gateway.org_id.trim()
    {
        return Err(UserClientError::new(
            UserClientApiStatus::LocalKeyNotFound,
            "Employee API key does not belong to this organization gateway",
        ));
    }
    Ok(ResolvedOrgGatewayIdentity {
        user: ClientUser {
            user_id: decoded.user_id.trim().to_string(),
            api_key_id: decoded.api_key_id.trim().to_string(),
            username: decoded
                .username
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            api_key_name: decoded
                .api_key_name
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            client_api_key: employee_api_key.to_string(),
            speed_modes: Default::default(),
        },
        model_fallbacks: decoded.model_fallbacks,
    })
}

fn cache_key(relay_service_url: &str, org_id: &str, employee_api_key: &str) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(relay_service_url.trim().as_bytes());
    digest.update([0]);
    digest.update(org_id.trim().as_bytes());
    digest.update([0]);
    digest.update(employee_api_key.as_bytes());
    digest.finalize().into()
}

fn key_cache() -> &'static Mutex<HashMap<[u8; 32], CachedOrgGatewayEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<[u8; 32], CachedOrgGatewayEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}
