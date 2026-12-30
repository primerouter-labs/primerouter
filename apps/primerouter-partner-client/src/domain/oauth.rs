use primerouter_trust::PartnerCredentialAuthMode;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmProviderOAuthAuthUrlRequest {
    #[serde(default)]
    pub redirect_uri: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmProviderOAuthAuthUrlView {
    pub auth_url: String,
    pub session_id: String,
    pub state: String,
    pub llm_provider_code: String,
    pub channel_code: String,
    pub flow: String,
    pub redirect_uri: String,
    pub scope: String,
    pub expires_at_unix: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmProviderOAuthExchangeCodeRequest {
    pub session_id: String,
    pub code: String,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub redirect_uri: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub replaces_account_key: Option<String>,
    pub replaces_registration_id: Option<String>,
    #[serde(default)]
    pub initial_public_route_enabled: Option<bool>,
    #[serde(default)]
    pub moderation: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenAiCodexCredentialImportRequest {
    pub format: OpenAiCodexCredentialImportFormat,
    pub content: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub replaces_account_key: Option<String>,
    pub replaces_registration_id: Option<String>,
    #[serde(default)]
    pub initial_public_route_enabled: Option<bool>,
    #[serde(default)]
    pub moderation: bool,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OpenAiCodexCredentialImportFormat {
    Token,
    RefreshToken,
    AuthJson,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum ClaudeCredentialImportFormat {
    RefreshToken,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeCredentialImportRequest {
    pub format: ClaudeCredentialImportFormat,
    pub content: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub replaces_account_key: Option<String>,
    #[serde(default)]
    pub replaces_registration_id: Option<String>,
    #[serde(default)]
    pub initial_public_route_enabled: Option<bool>,
    #[serde(default)]
    pub moderation: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum AntigravityCredentialImportFormat {
    RefreshToken,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AntigravityCredentialImportRequest {
    pub format: AntigravityCredentialImportFormat,
    pub content: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub replaces_account_key: Option<String>,
    #[serde(default)]
    pub replaces_registration_id: Option<String>,
    #[serde(default)]
    pub initial_public_route_enabled: Option<bool>,
    #[serde(default)]
    pub moderation: bool,
}

#[derive(Debug, Clone)]
pub struct LlmProviderOAuthCredential {
    pub moderation: bool,
    pub llm_provider_code: String,
    pub channel_code: String,
    pub label: String,
    pub email: Option<String>,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub id_token: Option<String>,
    pub account_id: Option<String>,
    pub auth_mode: PartnerCredentialAuthMode,
    pub cpa_provider: Option<String>,
    pub cpa_auth_json: Option<String>,
    pub organization_id: Option<String>,
    pub access_token_expires_at_unix: Option<u64>,
    pub access_token_expires_in_seconds: Option<u64>,
    pub replaces_account_key: Option<String>,
    pub replaces_registration_id: Option<String>,
    pub initial_public_route_enabled: Option<bool>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum OAuthCallbackStatus {
    Pending,
    CallbackReceived,
    Failed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum OAuthPollStatus {
    Pending,
    Completed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
pub enum KiroProviderKind {
    BuilderId,
    Enterprise,
}

impl KiroProviderKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BuilderId => "BuilderId",
            Self::Enterprise => "Enterprise",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("BuilderId") {
            Some(Self::BuilderId)
        } else if trimmed.eq_ignore_ascii_case("Enterprise") {
            Some(Self::Enterprise)
        } else {
            None
        }
    }

    pub fn from_start_url(start_url: &str) -> Self {
        if start_url.contains("view.awsapps.com") {
            Self::BuilderId
        } else {
            Self::Enterprise
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AntigravityOAuthSessionStatusView {
    pub status: OAuthCallbackStatus,
    pub code: Option<String>,
    pub state: Option<String>,
    pub email: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KiroDeviceAuthStartRequest {
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub start_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KiroDeviceAuthStartView {
    pub session_id: String,
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub region: String,
    pub start_url: String,
    pub interval_seconds: u64,
    pub expires_at_unix: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KiroDeviceAuthPollRequest {
    pub session_id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub replaces_account_key: Option<String>,
    pub replaces_registration_id: Option<String>,
    #[serde(default)]
    pub initial_public_route_enabled: Option<bool>,
    #[serde(default)]
    pub moderation: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KiroDeviceAuthPollView {
    pub status: OAuthPollStatus,
    pub account: Option<crate::domain::oauth_account::OAuthAccountView>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KiroAuthMethod {
    Idc,
    Social,
    ExternalIdp,
    ApiKey,
}

impl KiroAuthMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idc => "idc",
            Self::Social => "social",
            Self::ExternalIdp => "external_idp",
            Self::ApiKey => "api_key",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "idc" | "builder-id" | "builderid" | "iam" => Some(Self::Idc),
            "social" => Some(Self::Social),
            "external_idp" | "externalidp" | "azuread" | "entra" => Some(Self::ExternalIdp),
            "api_key" | "apikey" => Some(Self::ApiKey),
            _ => None,
        }
    }

    pub const fn is_idc(self) -> bool {
        matches!(self, Self::Idc)
    }

    pub const fn is_api_key_or_external_idp(self) -> bool {
        matches!(self, Self::ApiKey | Self::ExternalIdp)
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum KiroCredentialImportFormat {
    RefreshToken,
    AuthJson,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KiroCredentialImportRequest {
    pub format: KiroCredentialImportFormat,
    pub content: String,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub start_url: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
    #[serde(default)]
    pub auth_method: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub replaces_account_key: Option<String>,
    pub replaces_registration_id: Option<String>,
    #[serde(default)]
    pub initial_public_route_enabled: Option<bool>,
    #[serde(default)]
    pub moderation: bool,
}

#[derive(Debug, Clone)]
pub struct LlmProviderOAuthSession {
    pub state: String,
    pub code_verifier: String,
    pub llm_provider_code: String,
    pub channel_code: String,
    pub flow: String,
    pub redirect_uri: String,
    pub expires_at_unix: u64,
}

#[derive(Debug, Clone, Copy)]
pub enum LlmProviderOAuthFlow {
    OpenAiCodex,
    ClaudeCode,
    ClaudeSetupToken,
    AntigravityNative,
    KiroBuilderId,
}

impl LlmProviderOAuthFlow {
    pub fn llm_provider_code(self) -> &'static str {
        use primerouter_core::protocol::ProviderId;
        match self {
            Self::OpenAiCodex => ProviderId::OpenAi.as_str(),
            Self::ClaudeCode | Self::ClaudeSetupToken => ProviderId::Anthropic.as_str(),
            Self::AntigravityNative => ProviderId::Antigravity.as_str(),
            Self::KiroBuilderId => "kiro",
        }
    }

    pub fn channel_code(self) -> &'static str {
        use primerouter_core::protocol::channel;
        match self {
            Self::OpenAiCodex => channel::CODEX,
            Self::ClaudeCode | Self::ClaudeSetupToken => channel::CLAUDE_OAUTH,
            Self::AntigravityNative => channel::ANTIGRAVITY_OAUTH,
            Self::KiroBuilderId => "kiro_cpa",
        }
    }

    pub fn flow(self) -> &'static str {
        match self {
            Self::OpenAiCodex => "openai_codex",
            Self::ClaudeCode => "claude_code",
            Self::ClaudeSetupToken => "claude_setup_token",
            Self::AntigravityNative => "antigravity_native",
            Self::KiroBuilderId => "kiro_builder_id",
        }
    }
}
