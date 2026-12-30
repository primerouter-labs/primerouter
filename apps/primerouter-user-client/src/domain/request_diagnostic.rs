use primerouter_error_contract::RemoteErrorIdentity;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ClientRequestProtocol {
    #[serde(rename = "openai")]
    OpenAi,
    Anthropic,
    Google,
    #[serde(rename = "websocket")]
    WebSocket,
}

impl ClientRequestProtocol {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Google => "google",
            Self::WebSocket => "websocket",
        }
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "openai" => Some(Self::OpenAi),
            "anthropic" => Some(Self::Anthropic),
            "google" => Some(Self::Google),
            "websocket" => Some(Self::WebSocket),
            _ => None,
        }
    }

    pub(crate) const fn is_websocket(self) -> bool {
        matches!(self, Self::WebSocket)
    }

    /// Single source of truth for GET model-catalog paths excluded from usage journaling
    /// and pre-update policy blocking.
    pub(crate) fn is_model_catalog_path(route: &str) -> bool {
        route == "/v1/models"
            || route.starts_with("/v1/models/")
            || route == "/v1beta/openai/models"
            || route.starts_with("/v1beta/openai/models/")
            || route == "/v1beta/models"
            || (route.starts_with("/v1beta/models/")
                && !route.ends_with(":generateContent")
                && !route.ends_with(":streamGenerateContent"))
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ClientRequestStatus {
    InProgress,
    Succeeded,
    Canceled,
    Failed,
}

impl ClientRequestStatus {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::InProgress => "in_progress",
            Self::Succeeded => "succeeded",
            Self::Canceled => "canceled",
            Self::Failed => "failed",
        }
    }

    pub(crate) fn from_database(value: &str) -> Option<Self> {
        match value {
            "in_progress" => Some(Self::InProgress),
            "succeeded" => Some(Self::Succeeded),
            "canceled" => Some(Self::Canceled),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientRequestRecord {
    pub(crate) request_id: String,
    pub(crate) started_at_ms: u64,
    pub(crate) completed_at_ms: Option<u64>,
    pub(crate) duration_ms: Option<u64>,
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) protocol: String,
    pub(crate) provider: String,
    pub(crate) model: Option<String>,
    pub(crate) local_key_id: Option<String>,
    pub(crate) local_key_label: Option<String>,
    pub(crate) status: ClientRequestStatus,
    pub(crate) http_status: Option<u16>,
    pub(crate) public_http_status: Option<u16>,
    pub(crate) public_message: Option<String>,
    pub(crate) error_code: Option<String>,
    pub(crate) biz_code: Option<i32>,
    pub(crate) message: Option<String>,
    pub(crate) diagnostic: Option<String>,
    pub(crate) remote_error: Option<RemoteErrorIdentity>,
}

impl ClientRequestRecord {
    pub(crate) fn protocol_kind(&self) -> Option<ClientRequestProtocol> {
        ClientRequestProtocol::parse(&self.protocol)
    }

    pub(crate) fn started(
        request_id: String,
        started_at_ms: u64,
        method: String,
        path: String,
        protocol: ClientRequestProtocol,
        provider: String,
        model: Option<String>,
        local_key_id: Option<String>,
        local_key_label: Option<String>,
    ) -> Self {
        Self {
            request_id,
            started_at_ms,
            completed_at_ms: None,
            duration_ms: None,
            method,
            path,
            protocol: protocol.as_str().to_string(),
            provider,
            model,
            local_key_id,
            local_key_label,
            status: ClientRequestStatus::InProgress,
            http_status: None,
            public_http_status: None,
            public_message: None,
            error_code: None,
            biz_code: None,
            message: None,
            diagnostic: None,
            remote_error: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ClientDiagnosticQuery {
    pub page_no: u64,
    pub page_size: u64,
    pub keyword: Option<String>,
    pub status: Option<ClientRequestStatus>,
    pub endpoint: Option<String>,
    pub local_key_id: Option<String>,
    pub started_from: Option<u64>,
    pub started_to: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientDiagnosticSummary {
    pub total: u64,
    pub succeeded: u64,
    pub canceled: u64,
    pub failed: u64,
    pub in_progress: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientDiagnosticPage {
    pub items: Vec<ClientRequestRecord>,
    pub page_no: u64,
    pub page_size: u64,
    pub total: u64,
    pub total_pages: u64,
    pub summary: ClientDiagnosticSummary,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ClientDiagnosticOption {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientDiagnosticOptions {
    pub keys: Vec<ClientDiagnosticOption>,
    pub endpoints: Vec<String>,
}
