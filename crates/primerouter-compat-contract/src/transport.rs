//! Single canonical wire transport, header, and runtime-header binding contract shared across
//! the compatibility module and `primerouter-attested-worker`.
use crate::protocol::BodyCompression;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WireHeader {
    pub name: String,
    pub value: String,
}

impl WireHeader {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }
}

/// One ordered host secret/runtime header binding carried directly on `ConfiguredTransport`.
/// WASM emits only fixed slot/encoding descriptors; host secrets never cross into WASM.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeHeader {
    pub wire_name: String,
    pub slot: RuntimeHeaderSlot,
    pub encoding: RuntimeHeaderEncoding,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub omit_empty: bool,
}

/// Controlled values supplied by the host executor, never read from caller headers or
/// inferred from supplier metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuntimeHeaderSlot {
    Credential,
    Account,
    ImageTurn,
    WebSession,
}

impl RuntimeHeaderSlot {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Credential => "credential",
            Self::Account => "account",
            Self::ImageTurn => "image-turn",
            Self::WebSession => "web-session",
        }
    }
}

/// Fixed generic host header encodings selected by WASM.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeHeaderEncoding {
    Raw,
    Bearer,
    SessionCookie,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfiguredTransport {
    pub protocol: String,
    pub tls: TlsConfig,
    pub primitive: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_body_encoding: Option<BodyCompression>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http1: Option<Http1Config>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http2: Option<Http2Config>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub websocket: Option<WebSocketTransportConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_headers: Vec<RuntimeHeader>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TlsConfig {
    pub backend: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alpn: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub btls: Option<BtlsConfig>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BtlsConfig {
    #[serde(default)]
    pub ech_grease: bool,
    #[serde(default)]
    pub application_settings_h2: bool,
    #[serde(default)]
    pub brotli_certificate_compression: bool,
    pub minimum_version: u16,
    pub maximum_version: u16,
    pub ocsp_stapling: bool,
    pub signed_cert_timestamps: bool,
    pub grease_enabled: bool,
    pub permute_extensions: bool,
    pub preserve_tls13_cipher_list: bool,
    #[serde(default)]
    pub send_renegotiation_scsv: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub tls13_ciphers_after_tls12: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub send_sigalgs_cert: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub omit_session_ticket: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub omit_psk_key_exchange_modes: bool,
    pub curves: String,
    pub signature_algorithms: String,
    pub cipher_list: String,
    pub extension_order: Vec<u16>,
    pub key_shares: Vec<u16>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Http1Config {
    pub header_order: Vec<WireHeaderOrderEntry>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WireHeaderOrderEntry {
    pub lookup: String,
    pub wire: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Http2Config {
    pub adaptive_window: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_stream_window_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_connection_window_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_frame_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_header_list_size: Option<u32>,
    pub pseudo_header_order: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub header_order: Vec<WireHeaderOrderEntry>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebSocketTransportConfig {
    pub header_order: Vec<WireHeaderOrderEntry>,
    pub mandatory_headers: WebSocketMandatoryHeaders,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebSocketMandatoryHeaders {
    pub host: String,
    pub connection: String,
    pub upgrade: String,
    pub version: String,
    pub key: String,
}

const fn is_false(value: &bool) -> bool {
    !*value
}
