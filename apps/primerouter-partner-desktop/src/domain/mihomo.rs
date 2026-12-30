use serde::{Deserialize, Serialize};

pub(crate) type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, primerouter_error_contract::ApiStatus)]
pub(crate) enum MihomoStatus {
    #[api_status(
        http = 500,
        biz = 322001,
        code = "PARTNER_DESKTOP_MIHOMO_UNAVAILABLE",
        message = "Local proxy unavailable"
    )]
    Unavailable,
    #[api_status(
        http = 500,
        biz = 322002,
        code = "PARTNER_DESKTOP_MIHOMO_INVALID_CONFIG",
        message = "Local proxy invalid config"
    )]
    InvalidConfig,
    #[api_status(
        http = 500,
        biz = 322003,
        code = "PARTNER_DESKTOP_MIHOMO_CONTROLLER",
        message = "Local proxy controller"
    )]
    Controller,
    #[api_status(
        http = 500,
        biz = 322004,
        code = "PARTNER_DESKTOP_MIHOMO_CHANGED",
        message = "Local proxy changed"
    )]
    Changed,
    #[api_status(
        http = 500,
        biz = 322005,
        code = "PARTNER_DESKTOP_MIHOMO_PORT",
        message = "Local proxy port"
    )]
    Port,
    #[api_status(
        http = 500,
        biz = 322006,
        code = "PARTNER_DESKTOP_MIHOMO_IO",
        message = "Local proxy io"
    )]
    Io,
    #[api_status(
        http = 500,
        biz = 322007,
        code = "PARTNER_DESKTOP_MIHOMO_RELOAD",
        message = "Local proxy reload"
    )]
    Reload,
    #[api_status(
        http = 500,
        biz = 322008,
        code = "PARTNER_DESKTOP_MIHOMO_VERIFICATION",
        message = "Local proxy verification"
    )]
    Verification,
    #[api_status(
        http = 500,
        biz = 322009,
        code = "PARTNER_DESKTOP_MIHOMO_KERNEL",
        message = "Local proxy kernel"
    )]
    Kernel,
}
#[derive(Debug, Clone)]
pub(crate) struct Error {
    status: MihomoStatus,
    source: Option<primerouter_error_contract::ErrorCause>,
    causes: Vec<primerouter_error_contract::FailureRecord>,
}
impl Error {
    pub(crate) fn new(status: MihomoStatus) -> Self {
        Self {
            status,
            source: None,
            causes: Vec::new(),
        }
    }
    pub(crate) fn with_source(
        mut self,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        use primerouter_error_contract::ErrorContract;
        let known = &source as &(dyn std::error::Error + 'static);
        if let Some(cause) = known.downcast_ref::<Self>() {
            self.causes.push(cause.failure_record());
        }
        self.source = Some(primerouter_error_contract::ErrorCause::source(source));
        self
    }
    pub(crate) fn message(&self) -> &'static str {
        self.status.descriptor_value().message
    }
}
impl primerouter_error_contract::ErrorContract for Error {
    fn identity(&self) -> primerouter_error_contract::RemoteErrorIdentity {
        self.status.descriptor_value().identity()
    }
    fn failure_record(&self) -> primerouter_error_contract::FailureRecord {
        let mut record = primerouter_error_contract::FailureRecord::new(self.identity());
        record.causes = self.causes.clone();
        record
    }
}
impl serde::Serialize for Error {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        primerouter_error_contract::ErrorContract::failure_record(self).serialize(serializer)
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_ref()
            .map(|source| source as &(dyn std::error::Error + 'static))
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Node {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub provider: Option<String>,
    pub source_name: Option<String>,
    pub server_address: Option<String>,
    pub probe_revision: Option<String>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum NodeProbeStatus {
    Success,
    Timeout,
    Failed,
    DnsFailed,
    Unavailable,
    Unsupported,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NodeProbeResult {
    pub node_id: String,
    pub status: NodeProbeStatus,
    pub elapsed_millis: Option<f64>,
    pub connected_ip: Option<std::net::IpAddr>,
    pub checked_at_unix: u64,
    pub revision: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NodeDelayResult {
    pub node_id: String,
    pub status: NodeProbeStatus,
    pub elapsed_millis: Option<f64>,
    pub checked_at_unix: u64,
    pub revision: Option<String>,
    pub test_url: &'static str,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Entry {
    pub node_id: String,
    pub node_name: String,
    pub port: u16,
    pub username: String,
    pub active: bool,
    pub available: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    pub config_path: String,
    pub controller_url: String,
    pub secret_configured: bool,
    pub version: String,
    pub nodes: Vec<Node>,
    pub entries: Vec<Entry>,
    pub engine_running: bool,
    pub operation_history: primerouter_operations::OperationHistory,
    pub node_probes: Vec<NodeProbeResult>,
    pub node_delays: Vec<NodeDelayResult>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Apply {
    pub nodes: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Proxy {
    pub display_name: String,
    pub protocol: &'static str,
    pub host: &'static str,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub expires_at_unix: Option<u64>,
    pub expiry_warn_days: u8,
    pub fallback_mode: &'static str,
    pub fallback_proxy_id: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Registration {
    pub node_id: String,
    pub node_name: String,
    pub source: String,
    pub provider: Option<String>,
    pub port: u16,
    pub username: String,
    pub password: String,
}

impl Registration {
    pub fn proxy(&self) -> Proxy {
        let name = match &self.provider {
            Some(provider) => format!("{} · {provider}", self.node_name),
            None => self.node_name.clone(),
        };
        Proxy {
            display_name: format!("Clash · {name}"),
            protocol: primerouter_trust::PartnerProxyProtocol::Socks5h.as_wire_name(),
            host: "127.0.0.1",
            port: self.port,
            username: self.username.clone(),
            password: self.password.clone(),
            expires_at_unix: None,
            expiry_warn_days: 7,
            fallback_mode: primerouter_trust::PartnerProxyFallbackMode::None.as_wire_name(),
            fallback_proxy_id: None,
        }
    }
}
