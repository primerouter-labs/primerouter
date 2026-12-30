//! Shared provider domain concepts.

use crate::error::DomainError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LlmProviderId(String);

impl LlmProviderId {
    pub fn new(value: impl Into<String>) -> Result<Self, DomainError> {
        let value = value.into();
        let value = value.trim();
        if value.is_empty() {
            return Err(DomainError::empty("llmProviderId"));
        }
        Ok(Self(value.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LlmProviderCode(String);

impl LlmProviderCode {
    pub fn new(value: impl Into<String>) -> Result<Self, DomainError> {
        let value = value.into();
        let value = value.trim();
        if value.is_empty() {
            return Err(DomainError::empty("llmProviderCode"));
        }
        Ok(Self(value.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_openai_family(&self) -> bool {
        matches!(self.0.as_str(), "openai" | "chatgpt")
    }

    pub fn is_anthropic_family(&self) -> bool {
        matches!(self.0.as_str(), "claude" | "anthropic")
    }

    pub fn is_google(&self) -> bool {
        matches!(self.0.as_str(), "google" | "antigravity")
    }

    pub fn is_antigravity(&self) -> bool {
        self.0 == "antigravity"
    }

    pub fn is_deepseek(&self) -> bool {
        self.0 == "deepseek"
    }

    pub fn is_kiro(&self) -> bool {
        matches!(self.0.as_str(), "kiro" | "kiro_cpa")
    }
}
