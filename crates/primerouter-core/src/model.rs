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
