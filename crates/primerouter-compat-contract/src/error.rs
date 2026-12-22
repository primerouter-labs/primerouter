//! Lossless parsed upstream wire errors emitted by WASM Star decoders for Worker's
//! single-point `ErrorClassifier` (zero classification logic duplicated inside WASM).
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetryHints {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_at_unix_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_hint: Option<String>,
}

/// Lossless parsed upstream wire error emitted by WASM Star decoders for Worker's pure-Rust
/// single-point `ErrorClassifier`.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CanonicalUpstreamError {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpc_status: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rpc_reasons: Vec<String>,
    pub message: String,
    #[serde(default)]
    pub retry_hints: RetryHints,
}
