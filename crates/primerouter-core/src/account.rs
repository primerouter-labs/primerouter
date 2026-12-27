//! Shared account domain concepts.

use crate::error::DomainError;
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PartnerAccountKey(String);

impl PartnerAccountKey {
    pub fn new(value: impl Into<String>) -> Result<Self, DomainError> {
        let value = value.into();
        let value = value.trim();
        if value.is_empty() {
            return Err(DomainError::empty("partnerLlmAccountKey"));
        }
        Ok(Self(value.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, Default, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountPurpose {
    #[default]
    Standard,
    Moderation,
    Byok,
}

impl AccountPurpose {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "STANDARD",
            Self::Moderation => "MODERATION",
            Self::Byok => "BYOK",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "STANDARD" => Some(Self::Standard),
            "MODERATION" => Some(Self::Moderation),
            "BYOK" => Some(Self::Byok),
            _ => None,
        }
    }

    pub const fn is_standard(self) -> bool {
        matches!(self, Self::Standard)
    }

    pub const fn is_moderation(self) -> bool {
        matches!(self, Self::Moderation)
    }

    pub const fn is_byok(self) -> bool {
        matches!(self, Self::Byok)
    }
}

impl fmt::Display for AccountPurpose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub enum PartnerAccountKeyType {
    #[serde(rename = "API_KEY_SHA256")]
    ApiKeySha256,
    #[serde(rename = "OAUTH_ACCOUNT_ID", alias = "OPENAI_ACCOUNT_ID")]
    OAuthAccountId,
}

impl PartnerAccountKeyType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ApiKeySha256 => "API_KEY_SHA256",
            Self::OAuthAccountId => "OAUTH_ACCOUNT_ID",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "API_KEY_SHA256" => Some(Self::ApiKeySha256),
            "OAUTH_ACCOUNT_ID" | "OPENAI_ACCOUNT_ID" => Some(Self::OAuthAccountId),
            _ => None,
        }
    }
}

impl fmt::Display for PartnerAccountKeyType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelTypeCode {
    ApiKey,
    Subscription,
}

impl ChannelTypeCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ApiKey => "API_KEY",
            Self::Subscription => "SUBSCRIPTION",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "API_KEY" => Some(Self::ApiKey),
            "SUBSCRIPTION" => Some(Self::Subscription),
            _ => None,
        }
    }
}

impl fmt::Display for ChannelTypeCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountSuccessScope {
    Auth,
    Connectivity,
    Full,
}

impl AccountSuccessScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auth => "AUTH",
            Self::Connectivity => "CONNECTIVITY",
            Self::Full => "FULL",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "AUTH" => Some(Self::Auth),
            "CONNECTIVITY" => Some(Self::Connectivity),
            "FULL" => Some(Self::Full),
            _ => None,
        }
    }
}

impl fmt::Display for AccountSuccessScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub enum AccountOperationType {
    #[serde(rename = "PARTNER_LLM_ACCOUNT_PROBE")]
    PartnerLlmAccountProbe,
    #[serde(rename = "PARTNER_LLM_ACCOUNT_USAGE_REFRESH")]
    PartnerLlmAccountUsageRefresh,
    #[serde(rename = "PARTNER_LLM_ACCOUNT_PROFILE_REFRESH")]
    PartnerLlmAccountProfileRefresh,
}

impl AccountOperationType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PartnerLlmAccountProbe => "PARTNER_LLM_ACCOUNT_PROBE",
            Self::PartnerLlmAccountUsageRefresh => "PARTNER_LLM_ACCOUNT_USAGE_REFRESH",
            Self::PartnerLlmAccountProfileRefresh => "PARTNER_LLM_ACCOUNT_PROFILE_REFRESH",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "PARTNER_LLM_ACCOUNT_PROBE" => Some(Self::PartnerLlmAccountProbe),
            "PARTNER_LLM_ACCOUNT_USAGE_REFRESH" => Some(Self::PartnerLlmAccountUsageRefresh),
            "PARTNER_LLM_ACCOUNT_PROFILE_REFRESH" => Some(Self::PartnerLlmAccountProfileRefresh),
            _ => None,
        }
    }
}

impl fmt::Display for AccountOperationType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountConnectionTestMode {
    Responses,
    Messages,
    ChatCompletions,
    Compact,
}

impl AccountConnectionTestMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Responses => "responses",
            Self::Messages => "messages",
            Self::ChatCompletions => "chat_completions",
            Self::Compact => "compact",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "responses" => Some(Self::Responses),
            "messages" => Some(Self::Messages),
            "chat_completions" => Some(Self::ChatCompletions),
            "compact" => Some(Self::Compact),
            _ => None,
        }
    }
}

impl fmt::Display for AccountConnectionTestMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountConnectionTestStatus {
    Operational,
    Degraded,
    Failed,
    Error,
}

impl AccountConnectionTestStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Operational => "operational",
            Self::Degraded => "degraded",
            Self::Failed => "failed",
            Self::Error => "error",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "operational" => Some(Self::Operational),
            "degraded" => Some(Self::Degraded),
            "failed" => Some(Self::Failed),
            "error" => Some(Self::Error),
            _ => None,
        }
    }

    pub const fn is_successful(self) -> bool {
        matches!(self, Self::Operational | Self::Degraded)
    }
}

impl fmt::Display for AccountConnectionTestStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ClientProduct {
    UserClient,
    PartnerClient,
}

impl ClientProduct {
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::UserClient => "USER_CLIENT",
            Self::PartnerClient => "PARTNER_CLIENT",
        }
    }

    pub const fn directory_name(self) -> &'static str {
        match self {
            Self::UserClient => "user-client",
            Self::PartnerClient => "partner-client",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "USER_CLIENT" => Some(Self::UserClient),
            "PARTNER_CLIENT" => Some(Self::PartnerClient),
            _ => None,
        }
    }
}

impl fmt::Display for ClientProduct {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.wire_name())
    }
}
