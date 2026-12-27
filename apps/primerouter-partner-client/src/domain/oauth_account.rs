use crate::domain::credential::ProvisionCredentialRequest;
use crate::domain::credential_key::{CredentialKind, credential_kind};
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use primerouter_core::account::{AccountPurpose, PartnerAccountKeyType};
use primerouter_trust::PartnerCredentialAuthMode;
use serde::{Deserialize, Serialize};

pub(crate) const OAUTH_REFRESH_SAFETY_WINDOW_SECONDS: u64 = 5 * 60;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LocalAccountIntent {
    LocalOnly,
    Active,
    DeleteRequested,
}

impl LocalAccountIntent {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LocalOnly => "LOCAL_ONLY",
            Self::Active => "ACTIVE",
            Self::DeleteRequested => "DELETE_REQUESTED",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "LOCAL_ONLY" => Some(Self::LocalOnly),
            "ACTIVE" => Some(Self::Active),
            "DELETE_REQUESTED" => Some(Self::DeleteRequested),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeConfigRevisionAction {
    Register,
    Restore,
    Rotate,
    Takeover,
    EgressChange,
}

impl RuntimeConfigRevisionAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Register => "register",
            Self::Restore => "restore",
            Self::Rotate => "rotate",
            Self::Takeover => "takeover",
            Self::EgressChange => "egress_change",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "register" => Some(Self::Register),
            "restore" => Some(Self::Restore),
            "rotate" => Some(Self::Rotate),
            "takeover" => Some(Self::Takeover),
            "egress_change" => Some(Self::EgressChange),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountExportRequest {
    pub account_keys: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountDataFile {
    pub format: &'static str,
    pub version: u32,
    pub accounts: Vec<ProvisionCredentialRequest>,
}

#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub enum CredentialImportRecovery {
    #[default]
    Preserve,
    TakeoverRemote {
        credential_registration_id: String,
        current_runtime_config_revision: u64,
        current_token_revision: u64,
    },
    ReplaceRemoteCredential {
        credential_registration_id: String,
        current_runtime_config_revision: u64,
        current_token_revision: u64,
    },
    RotateRemote {
        credential_registration_id: String,
        current_runtime_config_revision: u64,
    },
    RecreateRegistration,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredOAuthAccount {
    pub local_account_id: String,
    pub account_key: String,
    pub desired_intent: LocalAccountIntent,
    pub llm_provider_code: String,
    pub account_purpose: AccountPurpose,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moderation_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_worker_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_code: Option<String>,
    pub upstream_account_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    pub credential: ProvisionCredentialRequest,
    pub access_token_expires_at_unix: u64,
    pub created_at_unix: u64,
    pub updated_at_unix: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_refresh_unix: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential_registration_id: Option<String>,
    pub runtime_config_revision: u64,
    pub token_revision: u64,
    pub runtime_config_revision_id: String,
    pub runtime_config_revision_action: RuntimeConfigRevisionAction,
    pub credential_identity: String,
    pub credential_identity_type: PartnerAccountKeyType,
    pub secret_fingerprint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_binding_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attested_worker_generation: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_upstream_domains: Vec<String>,
    #[serde(default)]
    pub allowed_upstream_domains_exact: bool,
    #[serde(skip)]
    pub deployment_accepted: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthAccountView {
    pub egress_source: Option<primerouter_trust::PartnerAccountEgressSource>,
    pub local_login: Option<crate::domain::local_login::LocalLoginAccountSource>,
    pub takeover_pending: bool,
    pub refresh_owner: primerouter_trust::PartnerCredentialRefreshOwner,
    pub local_account_id: String,
    pub account_key: String,
    pub desired_intent: LocalAccountIntent,
    pub llm_provider_code: String,
    pub account_purpose: AccountPurpose,
    pub moderation_model: Option<String>,
    pub target_worker_name: Option<String>,
    pub channel_code: Option<String>,
    pub upstream_account_id: String,
    pub label: String,
    pub email: Option<String>,
    pub account_id: Option<String>,
    pub credential_kind: CredentialKind,
    pub credential_hint: Option<String>,
    pub auth_mode: Option<String>,
    pub refresh_token_present: bool,
    pub id_token_present: bool,
    pub access_token_present: bool,
    pub access_token_expires_at_unix: u64,
    pub created_at_unix: u64,
    pub updated_at_unix: u64,
    pub last_refresh_unix: Option<u64>,
    pub credential_registration_id: Option<String>,
    pub runtime_config_revision: u64,
    pub runtime_config_revision_id: String,
    pub token_revision: u64,
    pub credential_identity: String,
    pub credential_identity_type: PartnerAccountKeyType,
    pub proxy: Option<primerouter_trust::PartnerProxyConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_upstream_domains: Vec<String>,
    #[serde(default)]
    pub allowed_upstream_domains_exact: bool,
}

impl StoredOAuthAccount {
    pub(crate) fn oauth_refresh_due(&self, now_unix: u64) -> PartnerClientResult<bool> {
        let auth_mode = self
            .credential
            .auth_mode
            .as_deref()
            .and_then(PartnerCredentialAuthMode::from_wire_name);
        Ok(
            credential_kind(&self.credential)? == CredentialKind::OAuthTokens
                && auth_mode != Some(PartnerCredentialAuthMode::CodexPat)
                && self.access_token_expires_at_unix
                    <= now_unix.saturating_add(OAUTH_REFRESH_SAFETY_WINDOW_SECONDS),
        )
    }

    pub(crate) fn ensure_credential_upload_allowed(
        &self,
        now_unix: u64,
    ) -> PartnerClientResult<()> {
        if self.credential.refresh_owner
            == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
        {
            if self.access_token_expires_at_unix <= now_unix {
                return Err(PartnerClientError::new(
                    PartnerClientApiStatus::LocalLoginExpired,
                    "Waiting for the official client to update its login",
                ));
            }
            return Ok(());
        }
        if self.oauth_refresh_due(now_unix)? && !self.credential.has_refresh_token() {
            let message = if self.access_token_expires_at_unix <= now_unix {
                "OAuth access token is expired and no refresh token is available"
            } else {
                "OAuth access token requires refresh but no refresh token is available"
            };
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::OAuthRefreshTokenMissing,
                message,
            ));
        }
        Ok(())
    }

    pub(crate) fn credential_for_upload(
        &self,
        now_unix: u64,
    ) -> PartnerClientResult<ProvisionCredentialRequest> {
        self.ensure_credential_upload_allowed(now_unix)?;
        let mut credential = self.credential.clone();
        let auth_mode = credential
            .auth_mode
            .as_deref()
            .and_then(PartnerCredentialAuthMode::from_wire_name);
        if self.oauth_refresh_due(now_unix)?
            && credential.has_refresh_token()
            && matches!(
                auth_mode,
                Some(
                    PartnerCredentialAuthMode::Codex
                        | PartnerCredentialAuthMode::ClaudeOAuth
                        | PartnerCredentialAuthMode::AntigravityOAuth
                        | PartnerCredentialAuthMode::KiroCpaOAuth
                )
            )
        {
            credential.clear_access_token_for_refresh();
        }
        Ok(credential)
    }
}

impl OAuthAccountView {
    pub(crate) fn oauth_refresh_due(&self, now_unix: u64) -> bool {
        if self.refresh_owner == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient {
            return self.access_token_expires_at_unix <= now_unix;
        }
        let auth_mode = self
            .auth_mode
            .as_deref()
            .and_then(PartnerCredentialAuthMode::from_wire_name);
        self.credential_kind == CredentialKind::OAuthTokens
            && auth_mode != Some(PartnerCredentialAuthMode::CodexPat)
            && self.access_token_expires_at_unix
                <= now_unix.saturating_add(OAUTH_REFRESH_SAFETY_WINDOW_SECONDS)
    }
}
