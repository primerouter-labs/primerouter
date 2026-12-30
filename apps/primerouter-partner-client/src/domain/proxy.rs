use primerouter_trust::{PartnerProxyConfig, PartnerProxyFallbackMode, PartnerProxyProtocol};
use serde::{Deserialize, Serialize};

use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyView {
    pub proxy_id: String,
    pub display_name: String,
    pub protocol: PartnerProxyProtocol,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password_configured: bool,
    pub account_count: u64,
    pub enabled: bool,
    pub probe_status: PartnerProxyProbeStatus,
    pub observed_exit_ip: Option<String>,
    pub country: Option<String>,
    pub country_code: Option<String>,
    pub region: Option<String>,
    pub city: Option<String>,
    pub latency_ms: Option<u64>,
    pub node_connect_sample: Option<PartnerProxyNodeConnectSample>,
    pub last_probe_message: Option<String>,
    pub last_probed_at_unix: Option<u64>,
    pub expires_at_unix: Option<u64>,
    pub expiry_warn_days: u16,
    pub fallback_mode: PartnerProxyFallbackMode,
    pub fallback_proxy_id: Option<String>,
    pub fallback_proxy_name: Option<String>,
    pub quality_status: Option<PartnerProxyQualityStatus>,
    pub quality_summary: Option<String>,
    pub quality_checked_at_unix: Option<u64>,
    pub quality_items: Vec<PartnerProxyQualityItem>,
    pub created_at_unix: u64,
    pub updated_at_unix: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyNodeConnectSample {
    pub node_id: String,
    pub node_revision: String,
    pub connect_millis: f64,
    pub measured_at_unix_millis: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyListQuery {
    #[serde(default = "default_page")]
    pub page: u32,
    #[serde(default = "default_page_size")]
    pub page_size: u32,
    pub search: Option<String>,
    pub protocol: Option<PartnerProxyProtocol>,
    pub status: Option<PartnerProxyListStatus>,
    #[serde(default)]
    pub sort_by: PartnerProxySort,
    #[serde(default)]
    pub sort_order: PartnerProxySortOrder,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum PartnerProxyListStatus {
    Active,
    Inactive,
    Expired,
}

impl PartnerProxyListStatus {
    pub const fn as_sql_str(self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Inactive => "INACTIVE",
            Self::Expired => "EXPIRED",
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub enum PartnerProxySort {
    #[default]
    Name,
    Latency,
    Created,
    Expires,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub enum PartnerProxySortOrder {
    #[default]
    Asc,
    Desc,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyPage {
    pub items: Vec<PartnerProxyView>,
    pub total: u64,
    pub page: u32,
    pub page_size: u32,
    pub pages: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum PartnerProxyQualityStatus {
    Healthy,
    Warning,
    Failed,
    Challenge,
}

impl PartnerProxyQualityStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Healthy => "HEALTHY",
            Self::Warning => "WARNING",
            Self::Failed => "FAILED",
            Self::Challenge => "CHALLENGE",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_uppercase().as_str() {
            "HEALTHY" => Some(Self::Healthy),
            "WARNING" => Some(Self::Warning),
            "FAILED" => Some(Self::Failed),
            "CHALLENGE" => Some(Self::Challenge),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum PartnerProxyQualityTargetStatus {
    Passed,
    Warning,
    Failed,
    Challenge,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyQualityItem {
    pub target: String,
    pub status: PartnerProxyQualityTargetStatus,
    pub http_status: Option<u16>,
    pub latency_ms: Option<u64>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyQualityReport {
    pub proxy_id: String,
    pub status: PartnerProxyQualityStatus,
    pub summary: String,
    pub observed_exit_ip: Option<String>,
    pub country: Option<String>,
    pub country_code: Option<String>,
    pub checked_at_unix: u64,
    pub items: Vec<PartnerProxyQualityItem>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum PartnerProxyProbeStatus {
    Untested,
    Success,
    Failed,
}

impl PartnerProxyProbeStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Untested => "UNTESTED",
            Self::Success => "SUCCESS",
            Self::Failed => "FAILED",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_uppercase().as_str() {
            "UNTESTED" => Some(Self::Untested),
            "SUCCESS" => Some(Self::Success),
            "FAILED" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyProbeResult {
    pub success: bool,
    pub message: String,
    pub observed_exit_ip: Option<String>,
    pub country: Option<String>,
    pub country_code: Option<String>,
    pub region: Option<String>,
    pub city: Option<String>,
    pub latency_ms: Option<u64>,
    pub probed_at_unix: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyAccountView {
    pub account_key: String,
    pub display_name: String,
    pub email: Option<String>,
    pub llm_provider_code: String,
    pub channel_code: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyUrlView {
    pub canonical: String,
    pub host_port: String,
    pub host_port_auth: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyDataFile {
    pub version: u32,
    pub exported_at_unix: u64,
    pub proxies: Vec<PartnerProxyDataItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyDataItem {
    pub proxy_id: String,
    pub display_name: String,
    pub protocol: PartnerProxyProtocol,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub enabled: bool,
    pub expires_at_unix: Option<u64>,
    pub expiry_warn_days: u16,
    pub fallback_mode: PartnerProxyFallbackMode,
    pub fallback_proxy_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyImportResult {
    pub imported: usize,
    pub updated: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyBatchImportRequest {
    pub lines: Vec<String>,
    #[serde(default = "default_true")]
    pub auto_probe: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyBatchImportResult {
    pub added: usize,
    pub updated: usize,
    pub duplicate: usize,
    pub invalid: usize,
    pub failed: usize,
    pub items: Vec<PartnerProxyBatchImportItemResult>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyBatchImportItemResult {
    pub line: usize,
    pub display: String,
    pub status: PartnerProxyBatchImportStatus,
    pub proxy_id: Option<String>,
    pub error_code: Option<String>,
    pub biz_code: Option<i32>,
    pub http_code: Option<u16>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum PartnerProxyBatchImportStatus {
    Added,
    Updated,
    Duplicate,
    Invalid,
    Failed,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyBatchUpdateRequest {
    pub proxy_ids: Vec<String>,
    pub enabled: Option<bool>,
    #[serde(default)]
    pub set_expires_at: bool,
    pub expires_at_unix: Option<u64>,
    pub expiry_warn_days: Option<u16>,
    pub fallback_mode: Option<PartnerProxyFallbackMode>,
    pub fallback_proxy_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyBatchUpdateResult {
    pub updated: usize,
    pub skipped: usize,
    pub items: Vec<PartnerProxyBatchUpdateItemResult>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyBatchUpdateItemResult {
    pub proxy_id: String,
    pub success: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyBatchProbeRequest {
    pub proxy_ids: Vec<String>,
    #[serde(default)]
    pub quality: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyBatchProbeResult {
    pub checked: usize,
    pub succeeded: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePartnerProxyStatusRequest {
    pub enabled: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavePartnerProxyRequest {
    pub proxy_id: Option<String>,
    pub display_name: String,
    pub protocol: PartnerProxyProtocol,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    #[serde(default)]
    pub clear_password: bool,
    pub expires_at_unix: Option<u64>,
    #[serde(default = "default_expiry_warn_days")]
    pub expiry_warn_days: u16,
    pub fallback_mode: PartnerProxyFallbackMode,
    pub fallback_proxy_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigureAccountEgressRequest {
    pub egress_source: primerouter_trust::PartnerAccountEgressSource,
    pub proxy_id: Option<String>,
}

impl PartnerProxyDataItem {
    pub(crate) fn save_request(self) -> SavePartnerProxyRequest {
        let clear_password = self.password.is_none();
        SavePartnerProxyRequest {
            proxy_id: Some(self.proxy_id),
            display_name: self.display_name,
            protocol: self.protocol,
            host: self.host,
            port: self.port,
            username: self.username,
            password: self.password,
            clear_password,
            expires_at_unix: self.expires_at_unix,
            expiry_warn_days: self.expiry_warn_days,
            fallback_mode: self.fallback_mode,
            fallback_proxy_id: self.fallback_proxy_id,
        }
    }
}

pub(crate) struct NormalizedPartnerProxy {
    pub config: PartnerProxyConfig,
    pub expiry_warn_days: u16,
    pub clear_password: bool,
}

pub(crate) fn normalize_proxy(
    request: SavePartnerProxyRequest,
) -> PartnerClientResult<NormalizedPartnerProxy> {
    let display_name = request.display_name.trim().to_string();
    let host = request.host.trim().to_string();
    if display_name.is_empty() || display_name.chars().count() > 128 {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::ProxyDisplayNameInvalid,
            "proxy display name is required and must not exceed 128 characters",
        ));
    }
    if host.is_empty()
        || host.chars().count() > 255
        || host.chars().any(char::is_whitespace)
        || host.contains("//")
        || host.contains(['/', '@', '?', '#'])
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::ProxyHostInvalid,
            "proxy host must be a hostname or IP address without a URL scheme",
        ));
    }
    if request.port == 0 {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::ProxyPortInvalid,
            "proxy port must be between 1 and 65535",
        ));
    }
    let username = non_empty(request.username);
    let password = non_empty(request.password);
    if password.is_some() && username.is_none() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::ProxyUsernameRequired,
            "proxy username is required when a password is configured",
        ));
    }
    if request.expires_at_unix.is_none() && request.fallback_mode != PartnerProxyFallbackMode::None
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::ProxyFallbackExpiryRequired,
            "proxy expiry is required when a fallback is configured",
        ));
    }
    if request.expiry_warn_days > 365 {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::ProxyExpiryWarningInvalid,
            "proxy expiry warning must be between 0 and 365 days",
        ));
    }
    let clear_password = request.clear_password || username.is_none();
    Ok(NormalizedPartnerProxy {
        config: PartnerProxyConfig {
            proxy_id: request
                .proxy_id
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| uuid::Uuid::now_v7().to_string()),
            display_name,
            protocol: request.protocol,
            host,
            port: request.port,
            username,
            password,
            expires_at_unix: request.expires_at_unix,
            fallback_mode: request.fallback_mode,
            fallback_proxy: (request.fallback_mode == PartnerProxyFallbackMode::Proxy)
                .then_some(request.fallback_proxy_id)
                .flatten()
                .and_then(|value| non_empty(Some(value)))
                .map(|proxy_id| {
                    Box::new(PartnerProxyConfig {
                        proxy_id,
                        display_name: String::new(),
                        protocol: PartnerProxyProtocol::Http,
                        host: String::new(),
                        port: 1,
                        username: None,
                        password: None,
                        expires_at_unix: None,
                        fallback_mode: PartnerProxyFallbackMode::None,
                        fallback_proxy: None,
                    })
                }),
        },
        expiry_warn_days: request.expiry_warn_days,
        clear_password,
    })
}

const fn default_expiry_warn_days() -> u16 {
    7
}

const fn default_page() -> u32 {
    1
}

const fn default_page_size() -> u32 {
    10
}

const fn default_true() -> bool {
    true
}

impl PartnerProxyListQuery {
    pub(crate) fn normalize(mut self) -> Self {
        self.page = self.page.max(1);
        self.page_size = self.page_size.clamp(1, 100);
        self.search = non_empty(self.search);
        self
    }
}

fn non_empty(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}
