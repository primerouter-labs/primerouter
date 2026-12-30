//! CPA-hosted OAuth domain contracts, config overlay, and egress host policy.

use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use primerouter_trust::{PartnerCredentialAuthMode, PartnerCredentialPayload};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use zeroize::Zeroize;

fn zeroize_json_value(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => text.zeroize(),
        serde_json::Value::Array(items) => {
            for item in items.iter_mut() {
                zeroize_json_value(item);
            }
            items.clear();
        }
        serde_json::Value::Object(map) => {
            for (_, entry) in map.iter_mut() {
                zeroize_json_value(entry);
            }
            map.clear();
        }
        _ => {}
    }
    *value = serde_json::Value::Null;
}

pub(crate) const CPA_CHANNEL_KIRO: &str = "kiro_cpa";
pub(crate) const CPA_UDS_URL_PREFIX: &str = "unix://cpa-sidecar/";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) enum CpaTerminalState {
    UpstreamStreamError,
    UpstreamError,
    TransportError,
    InternalError,
    Completed,
    StreamCompleted,
}

impl CpaTerminalState {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::UpstreamStreamError => "upstream_stream_error",
            Self::UpstreamError => "upstream_error",
            Self::TransportError => "transport_error",
            Self::InternalError => "internal_error",
            Self::Completed => "cpa_completed",
            Self::StreamCompleted => "cpa_stream_completed",
        }
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "upstream_stream_error" => Some(Self::UpstreamStreamError),
            "upstream_error" => Some(Self::UpstreamError),
            "transport_error" => Some(Self::TransportError),
            "internal_error" => Some(Self::InternalError),
            "cpa_completed" => Some(Self::Completed),
            "cpa_stream_completed" => Some(Self::StreamCompleted),
            _ => None,
        }
    }

    pub(crate) const fn is_failure(self) -> bool {
        matches!(
            self,
            Self::UpstreamStreamError
                | Self::UpstreamError
                | Self::TransportError
                | Self::InternalError
        )
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct CpaAttestationMetadata {
    pub(crate) release_id: String,
    pub(crate) version: String,
    pub(crate) git_commit: String,
    pub(crate) binary_sha256: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct CpaRuntimeSnapshot {
    pub(crate) active_release: Option<CpaAttestationMetadata>,
    pub(crate) config_revision: u64,
    pub(crate) config_sha256: String,
    pub(crate) loaded_credential_count: u32,
    pub(crate) up: bool,
    pub(crate) pid: Option<u32>,
    pub(crate) restarts: u64,
    pub(crate) hot_swaps: u64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) struct CpaCredentialPutRequest {
    pub(crate) account_key: String,
    pub(crate) channel_code: String,
    pub(crate) provider: String,
    pub(crate) token_revision: u64,
    pub(crate) refresh_owner: String,
    pub(crate) proxy_url: String,
    pub(crate) auth_json: serde_json::Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) discovered_models: Vec<String>,
}

impl fmt::Debug for CpaCredentialPutRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CpaCredentialPutRequest")
            .field("account_key", &self.account_key)
            .field("channel_code", &self.channel_code)
            .field("provider", &self.provider)
            .field("token_revision", &self.token_revision)
            .field("refresh_owner", &self.refresh_owner)
            .field("proxy_url", &"[REDACTED]")
            .field("auth_json", &"[REDACTED]")
            .field("discovered_models", &self.discovered_models)
            .finish()
    }
}

impl Drop for CpaCredentialPutRequest {
    fn drop(&mut self) {
        self.proxy_url.zeroize();
        zeroize_json_value(&mut self.auth_json);
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) struct CpaProbeResponse {
    #[serde(default)]
    pub(crate) ok: bool,
    #[serde(default)]
    pub(crate) upstream_status: Option<u16>,
    #[serde(default)]
    pub(crate) upstream_error_code: Option<String>,
    #[serde(default)]
    pub(crate) upstream_body: Option<String>,
    #[serde(default)]
    pub(crate) error: Option<String>,
    #[serde(default)]
    pub(crate) error_kind: Option<String>,
    #[serde(default)]
    pub(crate) retry_after_ms: Option<u64>,
    #[serde(default)]
    pub(crate) models: Vec<String>,
    #[serde(default)]
    pub(crate) account_tier: Option<String>,
    #[serde(default)]
    pub(crate) email: Option<String>,
    #[serde(default)]
    pub(crate) quota_json: Option<serde_json::Value>,
    #[serde(default)]
    pub(crate) quota_snapshot: Option<serde_json::Value>,
    #[serde(default)]
    pub(crate) rate_limit_headers: Option<serde_json::Value>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) struct CpaRefreshResponse {
    #[serde(default)]
    pub(crate) ok: bool,
    #[serde(default)]
    pub(crate) access_token: Option<String>,
    #[serde(default)]
    pub(crate) refresh_token: Option<String>,
    #[serde(default)]
    pub(crate) id_token: Option<String>,
    #[serde(default)]
    pub(crate) expires_at_unix: Option<u64>,
    #[serde(default)]
    pub(crate) expires_in: Option<u64>,
    #[serde(default)]
    pub(crate) updated_auth_json: Option<serde_json::Value>,
    #[serde(default)]
    pub(crate) upstream_status: Option<u16>,
    #[serde(default)]
    pub(crate) upstream_error_code: Option<String>,
    #[serde(default)]
    pub(crate) upstream_body: Option<String>,
    #[serde(default)]
    pub(crate) error: Option<String>,
    #[serde(default)]
    pub(crate) error_kind: Option<String>,
    #[serde(default)]
    pub(crate) retry_after_ms: Option<u64>,
    #[serde(default)]
    pub(crate) quota_snapshot: Option<serde_json::Value>,
}

impl fmt::Debug for CpaRefreshResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CpaRefreshResponse")
            .field("ok", &self.ok)
            .field(
                "access_token",
                &self.access_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("id_token", &self.id_token.as_ref().map(|_| "[REDACTED]"))
            .field("expires_at_unix", &self.expires_at_unix)
            .field("expires_in", &self.expires_in)
            .field(
                "updated_auth_json",
                &self.updated_auth_json.as_ref().map(|_| "[REDACTED]"),
            )
            .field("upstream_status", &self.upstream_status)
            .field("upstream_error_code", &self.upstream_error_code)
            .field("error", &self.error)
            .field("error_kind", &self.error_kind)
            .field("retry_after_ms", &self.retry_after_ms)
            .finish()
    }
}

impl Drop for CpaRefreshResponse {
    fn drop(&mut self) {
        if let Some(token) = &mut self.access_token {
            token.zeroize();
        }
        if let Some(token) = &mut self.refresh_token {
            token.zeroize();
        }
        if let Some(token) = &mut self.id_token {
            token.zeroize();
        }
        if let Some(auth_json) = &mut self.updated_auth_json {
            zeroize_json_value(auth_json);
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) struct CpaUsageFacts {
    #[serde(default)]
    pub(crate) search_queries: Option<u64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) struct CpaRequestFactsResponse {
    pub(crate) inference_http: Option<CpaInferenceHttp>,
    #[serde(default)]
    pub(crate) upstream_status: Option<u16>,
    #[serde(default)]
    pub(crate) upstream_error_code: Option<String>,
    #[serde(default)]
    pub(crate) upstream_error_body: Option<String>,
    #[serde(default)]
    pub(crate) error_kind: Option<String>,
    #[serde(default)]
    pub(crate) retry_after_ms: Option<u64>,
    #[serde(default)]
    pub(crate) upstream_response_model: Option<String>,
    #[serde(default)]
    pub(crate) service_tier: Option<String>,
    #[serde(default)]
    pub(crate) terminal_state: Option<String>,
    #[serde(default)]
    pub(crate) usage_observed: bool,
    #[serde(default)]
    pub(crate) raw_usage_format: Option<String>,
    #[serde(default)]
    pub(crate) raw_usage: Option<serde_json::Value>,
    #[serde(default)]
    pub(crate) usage: Option<CpaUsageFacts>,
    #[serde(default)]
    pub(crate) quota_snapshot: Option<serde_json::Value>,
    #[serde(default)]
    pub(crate) rate_limit_headers: Option<serde_json::Value>,
    #[serde(default)]
    pub(crate) cpa_translate_ms: Option<u64>,
    #[serde(default)]
    pub(crate) upstream_ttfb_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) struct CpaObservedThinking {
    #[serde(default)]
    pub(crate) mode: Option<String>,
    #[serde(default)]
    pub(crate) budget_tokens: Option<u64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) struct CpaInferenceHttp {
    pub(crate) url: String,
    pub(crate) method: String,
    #[serde(default)]
    pub(crate) status: Option<u16>,
    #[serde(default)]
    pub(crate) http_version: Option<String>,
    #[serde(default)]
    pub(crate) response_content_type: Option<String>,
    #[serde(default)]
    pub(crate) sent_model: Option<String>,
    #[serde(default)]
    pub(crate) thinking: Option<CpaObservedThinking>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) struct CpaHealthResponse {
    #[serde(default)]
    pub(crate) ok: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) struct CpaLoadedAuthEntry {
    pub(crate) auth_id: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) struct CpaAuthListResponse {
    #[serde(default)]
    pub(crate) items: Vec<CpaLoadedAuthEntry>,
}

pub(crate) fn is_cpa_channel(channel_code: &str) -> bool {
    channel_code == CPA_CHANNEL_KIRO
}

pub(crate) fn cpa_provider_for_mode(mode: PartnerCredentialAuthMode) -> Option<&'static str> {
    match mode {
        PartnerCredentialAuthMode::KiroCpaOAuth => Some("kiro"),
        _ => None,
    }
}

pub(crate) fn extract_cpa_account_id(credential: &PartnerCredentialPayload) -> Option<String> {
    if let Some(id) = credential
        .account_id
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        return Some(id.to_string());
    }
    if !credential.upstream_account_id.trim().is_empty() {
        return Some(credential.upstream_account_id.trim().to_string());
    }
    if let Some(email) = credential
        .email
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        return Some(email.to_string());
    }
    let raw = credential.cpa_auth_json.as_deref()?;
    let value = serde_json::from_str::<serde_json::Value>(raw).ok()?;
    for pointer in [
        "/account_id",
        "/accountId",
        "/profile_arn",
        "/profileArn",
        "/user_id",
        "/userId",
        "/sub",
        "/email",
        "/project_id",
        "/machineId",
    ] {
        if let Some(found) = value
            .pointer(pointer)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            return Some(found.to_string());
        }
    }
    None
}

pub(crate) fn build_cpa_credential_put_body(
    credential: &crate::domain::credential::StoredPartnerCredential,
    proxy_url: String,
    discovered_models: Vec<String>,
) -> AttestedWorkerResult<CpaCredentialPutRequest> {
    let payload = credential.credential_payload();
    let provider = payload
        .cpa_provider
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .or_else(|| cpa_provider_for_mode(payload.auth_mode).map(str::to_string))
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
                "build CPA credential payload",
                "CPA provider is missing for CPA OAuth credential",
            )
        })?;
    let mut auth_json = if let Some(raw) = payload
        .cpa_auth_json
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        serde_json::from_str::<serde_json::Value>(raw).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing,
                "parse cpa_auth_json for CPA sidecar",
                error,
            )
        })?
    } else {
        serde_json::json!({})
    };
    if let Some(map) = auth_json.as_object_mut() {
        if !payload.access_token.trim().is_empty() {
            map.remove("access_token");
            map.insert(
                "accessToken".into(),
                serde_json::Value::String(payload.access_token.clone()),
            );
        } else {
            map.remove("accessToken");
            map.remove("access_token");
        }
        if let Some(rt) = payload
            .refresh_token
            .as_deref()
            .filter(|v| !v.trim().is_empty())
        {
            map.remove("refresh_token");
            map.insert(
                "refreshToken".into(),
                serde_json::Value::String(rt.to_string()),
            );
        }
        if let Some(exp) = payload.access_token_expires_at_unix.filter(|v| *v > 0) {
            map.remove("expires_at");
            map.insert(
                "expiresAt".into(),
                serde_json::Value::String(unix_secs_to_rfc3339(exp)),
            );
        }
        if let Some(email) = payload.email.as_deref().filter(|v| !v.trim().is_empty())
            && !map.contains_key("email")
        {
            map.insert("email".into(), serde_json::Value::String(email.to_string()));
        }
    }
    let refresh_owner = payload.refresh_owner.as_wire_name().to_string();
    Ok(CpaCredentialPutRequest {
        account_key: credential.partner_llm_account_key.clone(),
        channel_code: credential.channel_code.clone(),
        provider,
        token_revision: payload.token_revision,
        refresh_owner,
        proxy_url,
        auth_json,
        discovered_models,
    })
}

fn unix_secs_to_rfc3339(secs: u64) -> String {
    let days_since_epoch = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let hour = sod / 3_600;
    let min = (sod % 3_600) / 60;
    let sec = sod % 60;

    // Civil calendar conversion (Howard Hinnant algorithm) for UTC timestamps.
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

/// Overlay Worker security-locked directives over Relay business YAML config.
/// Returns (merged_yaml, merged_sha256_hex).
pub(crate) fn overlay_security_locked_config(
    business_yaml: &str,
) -> AttestedWorkerResult<(String, String)> {
    let mut root = if business_yaml.trim().is_empty() {
        serde_yaml::Mapping::new()
    } else {
        match serde_yaml::from_str::<serde_yaml::Value>(business_yaml).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::WorkerRuntimePolicyJsonInvalid,
                "parse Relay CPA business YAML config",
                error,
            )
        })? {
            serde_yaml::Value::Null => serde_yaml::Mapping::new(),
            serde_yaml::Value::Mapping(mapping) => mapping,
            _ => {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::WorkerRuntimePolicyJsonInvalid,
                    "parse Relay CPA business YAML config",
                    "CPA YAML configuration root must be a mapping",
                ));
            }
        }
    };

    // Strip any global proxy override or local persistence that Relay business YAML cannot control.
    root.remove(serde_yaml::Value::String("proxy-url".into()));

    root.insert(
        serde_yaml::Value::String("host".into()),
        serde_yaml::Value::String("127.0.0.1".into()),
    );
    root.insert(
        serde_yaml::Value::String("port".into()),
        serde_yaml::Value::Number(0.into()),
    );

    let mut tls = serde_yaml::Mapping::new();
    tls.insert(
        serde_yaml::Value::String("enable".into()),
        serde_yaml::Value::Bool(false),
    );
    root.insert(
        serde_yaml::Value::String("tls".into()),
        serde_yaml::Value::Mapping(tls),
    );

    let mut remote_mgmt = serde_yaml::Mapping::new();
    remote_mgmt.insert(
        serde_yaml::Value::String("allow-remote".into()),
        serde_yaml::Value::Bool(false),
    );
    remote_mgmt.insert(
        serde_yaml::Value::String("secret-key".into()),
        serde_yaml::Value::String(String::new()),
    );
    remote_mgmt.insert(
        serde_yaml::Value::String("disable-control-panel".into()),
        serde_yaml::Value::Bool(true),
    );
    root.insert(
        serde_yaml::Value::String("remote-management".into()),
        serde_yaml::Value::Mapping(remote_mgmt),
    );

    root.insert(
        serde_yaml::Value::String("api-keys".into()),
        serde_yaml::Value::Sequence(Vec::new()),
    );
    root.insert(
        serde_yaml::Value::String("ws-auth".into()),
        serde_yaml::Value::Bool(false),
    );
    root.insert(
        serde_yaml::Value::String("auth-dir".into()),
        serde_yaml::Value::String(String::new()),
    );
    root.insert(
        serde_yaml::Value::String("logging-to-file".into()),
        serde_yaml::Value::Bool(false),
    );

    let rendered = serde_yaml::to_string(&serde_yaml::Value::Mapping(root)).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::WorkerRuntimePolicyJsonInvalid,
            "serialize merged CPA YAML config",
            error,
        )
    })?;
    let sha256 = sha256_hex_bytes(rendered.as_bytes());
    Ok((rendered, sha256))
}

pub(crate) fn sha256_hex_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Allowlist for outbound HTTP CONNECT targets from the isolated CPA sidecar,
/// enforced strictly against the active route's sealed `allowed_upstream_domains`.
pub(crate) fn is_allowed_cpa_upstream_host(
    host: &str,
    port: u16,
    allowed_domains: &[String],
    exact_hosts: bool,
) -> bool {
    if port != 443 {
        return false;
    }
    primerouter_trust::domain_allowlist::allows_host(host, allowed_domains, exact_hosts).is_ok()
}

/// Extract genuine prompt/message text from a public JSON body for input token estimation
/// without synthesizing prompts or counting JSON structure/binary URIs.
pub(crate) fn extract_public_input_texts(raw_json: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw_json) else {
        return Vec::new();
    };
    let mut texts = Vec::new();
    for key in ["instructions", "system", "prompt"] {
        if let Some(v) = value.get(key) {
            collect_text_leaves(v, &mut texts);
        }
    }
    for key in ["messages", "input"] {
        if let Some(v) = value.get(key) {
            collect_text_leaves(v, &mut texts);
        }
    }
    texts
}

fn collect_text_leaves(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(s) => {
            if !s.starts_with("data:") {
                out.push(s.clone());
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_text_leaves(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            for key in [
                "text",
                "content",
                "input_text",
                "thinking",
                "arguments",
                "output",
            ] {
                if let Some(child) = map.get(key) {
                    collect_text_leaves(child, out);
                }
            }
        }
        _ => {}
    }
}
