//! Public data-only ABI v1 contract for the separately published compatibility module.
pub mod agent;
pub mod auxiliary;
pub mod context;
pub mod error;
pub mod history;
pub mod operation;
pub mod protocol;
pub mod request;
pub mod response;
pub mod rope;
pub mod session_step;
pub mod source;
pub mod transport;
pub mod ws;

pub use crate::auxiliary::{
    LimitTargetKind, QuotaWindowSnapshot, QuotaWindowStatus, RateLimitTargetObservation,
};
pub use crate::context::{
    BindingContext, BindingMode, ConnectionAnchor, CredentialLedger, InitialContentFacts,
    ObservationClock, OsEnvironment, PlanContext, PlanMode, RequestEvent, ReviewerContextFacts,
    SessionAnchor, SupplierIdentityFacts,
};
pub use crate::error::{CanonicalUpstreamError, RetryHints};
pub use crate::protocol::{
    AllowedToolsMode, AntigravitySearchApiProvider, BodyCompression, CanonicalReasoningEffort,
    ChannelKind, ClientSurface, HttpMethod, PlatformKey, ProviderId, ReasoningEffort, ServingMode,
    TargetTransportKind, ThinkingMode, ToolChoice, ToolChoiceKind, ToolChoiceReference,
    WireProtocol,
};
pub use crate::transport::{
    BtlsConfig, ConfiguredTransport, Http1Config, Http2Config, RuntimeHeader,
    RuntimeHeaderEncoding, RuntimeHeaderSlot, TlsConfig, WebSocketMandatoryHeaders,
    WebSocketTransportConfig, WireHeader, WireHeaderOrderEntry,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const ABI_VERSION: u32 = 1;
pub const CAPABILITY: &str = "private-compat-wasm-v1";

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostContext {
    pub now_unix_millis: u64,
    pub id_seed: String,
}

/// ABI v1 invocation envelope. Fields are deliberately ordered `abiVersion`, `operation`,
/// `context`, `payload` so single-pass MessagePack dispatch parses the 3 header fields and
/// hands the trailing `payload` slice directly to the typed operation decoder.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Invocation<Payload = Value> {
    pub abi_version: u32,
    pub operation: String,
    pub context: HostContext,
    pub payload: Payload,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GateViolation {
    pub gate: WireProtocol,
    pub rule_id: String,
    pub json_pointer: String,
    pub detail: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Failure {
    pub code: String,
    pub operation: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gate_violations: Vec<GateViolation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_error: Option<CanonicalUpstreamError>,
}

impl Failure {
    pub fn new(
        code: impl Into<String>,
        operation: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            operation: operation.into(),
            message: message.into(),
            gate_violations: Vec::new(),
            upstream_error: None,
        }
    }

    pub fn with_gate_violations(
        code: impl Into<String>,
        operation: impl Into<String>,
        message: impl Into<String>,
        gate_violations: Vec<GateViolation>,
    ) -> Self {
        Self {
            code: code.into(),
            operation: operation.into(),
            message: message.into(),
            gate_violations,
            upstream_error: None,
        }
    }

    pub fn with_upstream_error(
        code: impl Into<String>,
        operation: impl Into<String>,
        message: impl Into<String>,
        upstream_error: CanonicalUpstreamError,
    ) -> Self {
        Self {
            code: code.into(),
            operation: operation.into(),
            message: message.into(),
            gate_violations: Vec::new(),
            upstream_error: Some(upstream_error),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply<Output = Value> {
    Ok { value: Output },
    Error { error: Failure },
}

// Deserialize the envelope directly from the transport. Serde's internally
// tagged enum derive first buffers the entire value as Content, which duplicates
// large request/reply bodies before the actual output can be decoded.
impl<'de, Output: Deserialize<'de>> Deserialize<'de> for Reply<Output> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Visitor<T> {
            type Value = Reply<T>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a compatibility reply")
            }

            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut map: M,
            ) -> Result<Self::Value, M::Error> {
                use serde::de::Error;
                let mut status = None;
                let mut value = None;
                let mut error = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "status" => {
                            if status.is_some() {
                                return Err(M::Error::duplicate_field("status"));
                            }
                            status = Some(map.next_value::<String>()?);
                        }
                        "value" => {
                            if value.is_some() {
                                return Err(M::Error::duplicate_field("value"));
                            }
                            value = Some(map.next_value::<T>()?);
                        }
                        "error" => {
                            if error.is_some() {
                                return Err(M::Error::duplicate_field("error"));
                            }
                            error = Some(map.next_value::<Failure>()?);
                        }
                        _ => {
                            return Err(M::Error::unknown_field(
                                &key,
                                &["status", "value", "error"],
                            ));
                        }
                    }
                }
                match status
                    .as_deref()
                    .ok_or_else(|| M::Error::missing_field("status"))?
                {
                    "ok" if error.is_none() => Ok(Reply::Ok {
                        value: value.ok_or_else(|| M::Error::missing_field("value"))?,
                    }),
                    "error" if value.is_none() => Ok(Reply::Error {
                        error: error.ok_or_else(|| M::Error::missing_field("error"))?,
                    }),
                    "ok" => Err(M::Error::unknown_field("error", &["status", "value"])),
                    "error" => Err(M::Error::unknown_field("value", &["status", "error"])),
                    status => Err(M::Error::unknown_variant(status, &["ok", "error"])),
                }
            }
        }
        deserializer.deserialize_map(Visitor(std::marker::PhantomData))
    }
}
