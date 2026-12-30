use crate::domain::credential::ProvisionCredentialRequest;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum LocalLoginProvider {
    Codex,
    Claude,
    ClaudeDesktop,
    Antigravity,
    Kiro,
}

impl LocalLoginProvider {
    pub fn key(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::ClaudeDesktop => "claude-desktop",
            Self::Antigravity => "antigravity",
            Self::Kiro => "kiro",
        }
    }

    pub fn supports_cli_renewal(self) -> bool {
        matches!(self, Self::Codex | Self::Claude | Self::Antigravity)
    }

    pub const fn auth_mode(self) -> primerouter_trust::PartnerCredentialAuthMode {
        match self {
            Self::Codex => primerouter_trust::PartnerCredentialAuthMode::Codex,
            Self::Claude | Self::ClaudeDesktop => {
                primerouter_trust::PartnerCredentialAuthMode::ClaudeOAuth
            }
            Self::Antigravity => primerouter_trust::PartnerCredentialAuthMode::AntigravityOAuth,
            Self::Kiro => primerouter_trust::PartnerCredentialAuthMode::KiroCpaOAuth,
        }
    }

    pub fn llm_provider_code(self) -> &'static str {
        use crate::domain::oauth::LlmProviderOAuthFlow;
        match self {
            Self::Codex => LlmProviderOAuthFlow::OpenAiCodex.llm_provider_code(),
            Self::Claude | Self::ClaudeDesktop => {
                LlmProviderOAuthFlow::ClaudeCode.llm_provider_code()
            }
            Self::Antigravity => LlmProviderOAuthFlow::AntigravityNative.llm_provider_code(),
            Self::Kiro => LlmProviderOAuthFlow::KiroBuilderId.llm_provider_code(),
        }
    }

    pub fn channel_code(self) -> &'static str {
        use crate::domain::oauth::LlmProviderOAuthFlow;
        match self {
            Self::Codex => LlmProviderOAuthFlow::OpenAiCodex.channel_code(),
            Self::Claude | Self::ClaudeDesktop => LlmProviderOAuthFlow::ClaudeCode.channel_code(),
            Self::Antigravity => LlmProviderOAuthFlow::AntigravityNative.channel_code(),
            Self::Kiro => LlmProviderOAuthFlow::KiroBuilderId.channel_code(),
        }
    }
}

pub struct LocalLoginSnapshot {
    pub source_id: String,
    pub identity: String,
    pub credential: ProvisionCredentialRequest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalLoginReadMode {
    Silent,
    Interactive,
}

impl LocalLoginSnapshot {
    pub(crate) fn matches_source(&self, source_id: &str) -> bool {
        self.source_id == source_id
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum LocalLoginBindingStatus {
    Pending,
    Synced,
    UploadFailed,
    Paused,
    AccountChanged,
    TakenOver,
    Expired,
    Missing,
    ApiKey,
    TokenMissing,
    NonOfficialProvider,
    Unavailable,
    AuthorizationRequired,
    Unsupported,
    Invalid,
    FingerprintUnavailable,
}

impl LocalLoginBindingStatus {
    pub const fn is_reconcilable(self) -> bool {
        matches!(self, Self::Pending | Self::Synced | Self::UploadFailed)
    }

    pub const fn is_transient_recovery_eligible(self) -> bool {
        matches!(
            self,
            Self::Missing
                | Self::TokenMissing
                | Self::Invalid
                | Self::Unavailable
                | Self::Expired
                | Self::AuthorizationRequired
        )
    }

    pub const fn from_read_error(error: LocalLoginReadError) -> Self {
        match error {
            LocalLoginReadError::Missing => Self::Missing,
            LocalLoginReadError::ApiKey => Self::ApiKey,
            LocalLoginReadError::TokenMissing => Self::TokenMissing,
            LocalLoginReadError::NonOfficialProvider => Self::NonOfficialProvider,
            LocalLoginReadError::Unavailable => Self::Unavailable,
            LocalLoginReadError::AuthorizationRequired => Self::AuthorizationRequired,
            LocalLoginReadError::Unsupported => Self::Unsupported,
            LocalLoginReadError::Invalid => Self::Invalid,
            LocalLoginReadError::FingerprintUnavailable => Self::FingerprintUnavailable,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum LocalLoginViewStatus {
    Available,
    Expired,
    LoginDetected,
    Missing,
    ApiKey,
    TokenMissing,
    NonOfficialProvider,
    Unavailable,
    AuthorizationRequired,
    Unsupported,
    Invalid,
    FingerprintUnavailable,
}

impl LocalLoginViewStatus {
    pub const fn from_read_error(error: LocalLoginReadError) -> Self {
        match error {
            LocalLoginReadError::Missing => Self::Missing,
            LocalLoginReadError::ApiKey => Self::ApiKey,
            LocalLoginReadError::TokenMissing => Self::TokenMissing,
            LocalLoginReadError::NonOfficialProvider => Self::NonOfficialProvider,
            LocalLoginReadError::Unavailable => Self::Unavailable,
            LocalLoginReadError::AuthorizationRequired => Self::AuthorizationRequired,
            LocalLoginReadError::Unsupported => Self::Unsupported,
            LocalLoginReadError::Invalid => Self::Invalid,
            LocalLoginReadError::FingerprintUnavailable => Self::FingerprintUnavailable,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalLoginBinding {
    pub provider: LocalLoginProvider,
    pub source_id: String,
    pub identity: String,
    pub account_key: String,
    pub enabled: bool,
    pub status: LocalLoginBindingStatus,
    pub last_checked_at: u64,
    #[serde(default)]
    pub upload_pending: bool,
    #[serde(default)]
    pub pending_stops: Vec<LocalLoginSupplyStop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalLoginSupplyStop {
    pub account_key: String,
    pub credential_registration_id: String,
    pub runtime_config_revision: u64,
    pub token_revision: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalLoginAccountSource {
    pub provider: LocalLoginProvider,
    pub enabled: bool,
    pub status: LocalLoginBindingStatus,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalLoginView {
    pub provider: LocalLoginProvider,
    pub source_id: Option<String>,
    pub identity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub email: Option<String>,
    pub expires_at: Option<u64>,
    pub status: LocalLoginViewStatus,
    pub binding: Option<LocalLoginBinding>,
    pub renewal: LocalLoginRenewalView,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalLoginRenewalView {
    pub status: LocalLoginRenewalStatus,
    pub attempted_at: Option<u64>,
    pub next_attempt_at: Option<u64>,
    pub error_biz_code: Option<i32>,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LocalLoginRenewalStatus {
    #[default]
    Idle,
    Running,
    Renewed,
    Waiting,
    Failed,
}

pub struct LocalLoginRenewalTarget {
    pub provider: LocalLoginProvider,
    pub source_id: String,
    pub identity: String,
    pub expires_at: u64,
    pub access_token: String,
    pub rejected: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum LocalLoginReadError {
    Missing,
    ApiKey,
    TokenMissing,
    NonOfficialProvider,
    Unavailable,
    AuthorizationRequired,
    Unsupported,
    Invalid,
    FingerprintUnavailable,
}
impl LocalLoginReadError {
    pub(crate) fn into_client_error(self) -> crate::domain::error::PartnerClientError {
        use crate::domain::error::{PartnerClientApiStatus, PartnerClientError};
        let status = match self {
            Self::Missing => PartnerClientApiStatus::LocalLoginMissing,
            Self::ApiKey => PartnerClientApiStatus::LocalLoginApiKey,
            Self::TokenMissing => PartnerClientApiStatus::LocalLoginTokenMissing,
            Self::NonOfficialProvider => PartnerClientApiStatus::LocalLoginNonOfficialProvider,
            Self::Unavailable => PartnerClientApiStatus::LocalLoginUnavailable,
            Self::AuthorizationRequired => PartnerClientApiStatus::LocalLoginAuthorizationRequired,
            Self::Unsupported => PartnerClientApiStatus::LocalLoginUnsupported,
            Self::Invalid => PartnerClientApiStatus::LocalLoginInvalid,
            Self::FingerprintUnavailable => {
                PartnerClientApiStatus::LocalLoginFingerprintUnavailable
            }
        };
        PartnerClientError::new(
            status,
            format!("Official local login read failed: {}", self.status()),
        )
    }

    pub(crate) fn from_client_error(
        error: &crate::domain::error::PartnerClientError,
    ) -> Option<Self> {
        use crate::domain::error::PartnerClientApiStatus;
        Some(match error.status() {
            PartnerClientApiStatus::LocalLoginMissing => Self::Missing,
            PartnerClientApiStatus::LocalLoginApiKey => Self::ApiKey,
            PartnerClientApiStatus::LocalLoginTokenMissing => Self::TokenMissing,
            PartnerClientApiStatus::LocalLoginNonOfficialProvider => Self::NonOfficialProvider,
            PartnerClientApiStatus::LocalLoginUnavailable => Self::Unavailable,
            PartnerClientApiStatus::LocalLoginAuthorizationRequired => Self::AuthorizationRequired,
            PartnerClientApiStatus::LocalLoginUnsupported => Self::Unsupported,
            PartnerClientApiStatus::LocalLoginInvalid => Self::Invalid,
            PartnerClientApiStatus::LocalLoginFingerprintUnavailable => {
                Self::FingerprintUnavailable
            }
            _ => return None,
        })
    }

    pub fn status(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::ApiKey => "apiKey",
            Self::TokenMissing => "tokenMissing",
            Self::NonOfficialProvider => "nonOfficialProvider",
            Self::Unavailable => "unavailable",
            Self::AuthorizationRequired => "authorizationRequired",
            Self::Unsupported => "unsupported",
            Self::Invalid => "invalid",
            Self::FingerprintUnavailable => "fingerprintUnavailable",
        }
    }
}
