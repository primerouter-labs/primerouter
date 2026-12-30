mod antigravity;
mod antigravity_import;
mod antigravity_native;
mod claude;
mod claude_import;
mod claude_token;
mod codex_import;
mod kiro;
mod openai;
mod openai_token;
mod session;
mod util;
mod worker_import;

use serde_json::{Map, Value};

use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::partner_context::PartnerClientContext;
use crate::infrastructure::database::PartnerDatabase;

pub use antigravity::antigravity_oauth_session_status;
pub use antigravity_import::import_antigravity_credential;
pub use antigravity_native::{
    exchange_antigravity_native_code, generate_antigravity_native_auth_url,
};
pub use claude::{
    exchange_claude_code, generate_claude_code_auth_url, generate_claude_setup_token_auth_url,
};
pub use claude_import::import_claude_credential;
pub use codex_import::import_openai_codex_credential;
pub use kiro::{import_kiro_credential, poll_kiro_device_auth, start_kiro_device_auth};
pub use openai::{exchange_openai_codex_code, generate_openai_codex_auth_url};

fn oauth_client_builder(
    config: &PartnerClientContext,
) -> PartnerClientResult<reqwest::blocking::ClientBuilder> {
    let proxy = config
        .account_egress
        .as_ref()
        .and_then(|(_, proxy)| proxy.as_ref());
    let effective = match proxy {
        Some(proxy) => proxy.effective_proxy(util::now_unix()).map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::ProxyAccountBindingFailed,
                format!("OAuth proxy unavailable: {error:?}"),
            )
        })?,
        None => None,
    };
    crate::infrastructure::proxy_probe::proxy_client_builder(effective)
}

pub fn resolve_imported_oauth_credential(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    request: &mut ProvisionCredentialRequest,
) -> PartnerClientResult<()> {
    let now = util::now_unix();
    match request
        .auth_mode
        .as_deref()
        .and_then(primerouter_trust::PartnerCredentialAuthMode::from_wire_name)
    {
        Some(primerouter_trust::PartnerCredentialAuthMode::Codex) => {
            codex_import::resolve_codex_provision_request(database, config, request, now)
        }
        Some(primerouter_trust::PartnerCredentialAuthMode::CodexPat) => {
            codex_import::resolve_codex_pat_provision_request(config, request)
        }
        Some(primerouter_trust::PartnerCredentialAuthMode::ClaudeOAuth) => {
            claude_import::resolve_claude_provision_request(database, config, request, now)
        }
        Some(primerouter_trust::PartnerCredentialAuthMode::AntigravityOAuth) => {
            antigravity_import::resolve_antigravity_provision_request(
                database, config, request, now,
            )
        }
        Some(primerouter_trust::PartnerCredentialAuthMode::KiroCpaOAuth) => {
            kiro::resolve_kiro_provision_request(config, request, now)
        }
        _ => Ok(()),
    }
}

pub(super) fn oauth_account_display_name(
    label: Option<&str>,
    email: Option<&str>,
    account_id: &str,
) -> String {
    label
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| email.map(str::trim).filter(|value| !value.is_empty()))
        .unwrap_or(account_id)
        .chars()
        .take(128)
        .collect()
}

pub(super) fn unwrap_single_account_json(
    value: Value,
    provider_label: &str,
) -> PartnerClientResult<Map<String, Value>> {
    match value {
        Value::Object(mut map) => {
            if let Some(Value::Array(mut accounts)) = map.remove("accounts") {
                if accounts.len() != 1 {
                    return Err(PartnerClientError::new(
                        PartnerClientApiStatus::CodexCredentialImportJsonInvalid,
                        format!(
                            "{provider_label} JSON must contain a single account object (use file import for multiple accounts)"
                        ),
                    ));
                }
                return match accounts.pop() {
                    Some(Value::Object(account)) => Ok(account),
                    _ => Err(PartnerClientError::new(
                        PartnerClientApiStatus::CodexCredentialImportJsonInvalid,
                        format!("{provider_label} account entry must be a JSON object"),
                    )),
                };
            }
            Ok(map)
        }
        Value::Array(mut items) => {
            if items.len() != 1 {
                return Err(PartnerClientError::new(
                    PartnerClientApiStatus::CodexCredentialImportJsonInvalid,
                    format!(
                        "{provider_label} JSON must contain a single account object (use file import for multiple accounts)"
                    ),
                ));
            }
            match items.pop() {
                Some(Value::Object(account)) => Ok(account),
                _ => Err(PartnerClientError::new(
                    PartnerClientApiStatus::CodexCredentialImportJsonInvalid,
                    format!("{provider_label} account entry must be a JSON object"),
                )),
            }
        }
        _ => Err(PartnerClientError::new(
            PartnerClientApiStatus::CodexCredentialImportJsonInvalid,
            format!("{provider_label} auth JSON must be a JSON object"),
        )),
    }
}

pub(super) fn json_str(obj: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(value) = obj.get(*key).and_then(Value::as_str) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

pub(super) fn json_str_from(objs: &[Option<&Map<String, Value>>], keys: &[&str]) -> Option<String> {
    objs.iter().flatten().find_map(|obj| json_str(obj, keys))
}

fn json_u64(obj: &Map<String, Value>, keys: &[&str]) -> Option<u64> {
    for key in keys {
        match obj.get(*key) {
            Some(Value::Number(value)) => {
                if let Some(v) = value.as_u64() {
                    return Some(v);
                }
                if let Some(v) = value.as_i64().and_then(|v| u64::try_from(v).ok()) {
                    return Some(v);
                }
                if let Some(v) = value.as_f64().filter(|v| v.is_finite() && *v >= 0.0) {
                    return Some(v as u64);
                }
            }
            Some(Value::String(raw)) => {
                let trimmed = raw.trim();
                if let Ok(v) = trimmed.parse::<u64>() {
                    return Some(v);
                }
                if let Ok(v) = trimmed.parse::<f64>()
                    && v.is_finite()
                    && v >= 0.0
                {
                    return Some(v as u64);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_timestamp_unix(value: &Value) -> Option<u64> {
    let normalize = |raw: u64| -> Option<u64> {
        let secs = if raw > 10_000_000_000 {
            raw / 1000
        } else {
            raw
        };
        (secs > 0).then_some(secs)
    };
    match value {
        Value::Number(num) => {
            if let Some(v) = num.as_u64() {
                return normalize(v);
            }
            if let Some(v) = num.as_i64().and_then(|v| u64::try_from(v).ok()) {
                return normalize(v);
            }
            if let Some(v) = num.as_f64().filter(|v| v.is_finite() && *v > 0.0) {
                return normalize(v as u64);
            }
            None
        }
        Value::String(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return None;
            }
            if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
                return u64::try_from(dt.timestamp()).ok().filter(|v| *v > 0);
            }
            if let Ok(v) = trimmed.parse::<u64>() {
                return normalize(v);
            }
            if let Ok(v) = trimmed.parse::<f64>()
                && v.is_finite()
                && v > 0.0
            {
                return normalize(v as u64);
            }
            None
        }
        _ => None,
    }
}

pub(super) fn extract_expiry_unix(obj: &Map<String, Value>) -> Option<u64> {
    for key in [
        "expiresAtUnix",
        "expires_at_unix",
        "expiresAt",
        "expires_at",
        "expired",
        "expiry",
        "expires",
    ] {
        if let Some(unix) = obj.get(key).and_then(parse_timestamp_unix) {
            return Some(unix);
        }
    }
    let timestamp = obj.get("timestamp").and_then(parse_timestamp_unix)?;
    let expires_in = json_u64(obj, &["expires_in", "expiresIn"]).filter(|v| *v > 0)?;
    Some(timestamp.saturating_add(expires_in))
}

pub(super) fn extract_token_expiry_unix(
    record: &Map<String, Value>,
    token_obj: &Map<String, Value>,
    is_sub2api: bool,
) -> Option<u64> {
    extract_expiry_unix(token_obj).or_else(|| {
        if is_sub2api {
            None
        } else {
            extract_expiry_unix(record)
        }
    })
}

pub(super) fn normalized_account_type(
    record: &Map<String, Value>,
    token_obj: &Map<String, Value>,
) -> Option<String> {
    json_str_from(
        &[Some(record), Some(token_obj)],
        &["type", "accountType", "account_type"],
    )
    .map(|raw| raw.trim().to_ascii_lowercase().replace('_', "-"))
}

pub(super) fn normalized_platform(
    record: &Map<String, Value>,
    token_obj: &Map<String, Value>,
) -> Option<String> {
    json_str_from(
        &[Some(record), Some(token_obj)],
        &[
            "platform",
            "provider",
            "llmProviderCode",
            "llm_provider_code",
        ],
    )
    .map(|raw| raw.trim().to_ascii_lowercase())
}
