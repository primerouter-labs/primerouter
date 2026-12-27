//! Shared model catalog domain concepts.

use crate::error::DomainError;
pub use primerouter_compat_contract::protocol::{CanonicalReasoningEffort, ReasoningEffort};
use serde::{Deserialize, Serialize};

/// A supplier model ID. Validation must not change its spelling.
#[derive(Debug, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModelName(String);

impl ModelName {
    pub fn new(value: impl Into<String>) -> Result<Self, DomainError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(DomainError::empty("model"));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(
    Debug, Clone, Copy, Default, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ModelType {
    #[default]
    Text,
    ImageGeneration,
    Audio,
}

impl ModelType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "TEXT",
            Self::ImageGeneration => "IMAGE_GENERATION",
            Self::Audio => "AUDIO",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "TEXT" => Some(Self::Text),
            "IMAGE_GENERATION" => Some(Self::ImageGeneration),
            "AUDIO" => Some(Self::Audio),
            _ => None,
        }
    }
}
