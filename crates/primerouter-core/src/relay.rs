//! Shared relay domain concepts.

use crate::error::DomainError;
use crate::protocol::operation;
use serde::{Deserialize, Serialize};

mod request_json;

/// Complete current reasoning-selector projection for the owned v1 baseline.
pub const REQUEST_REASONING_INTENT_SCHEMA_VERSION: u32 = 1;

/// Canonical Relay remote error code when a Partner Upstream Agent stream disconnects.
pub const PARTNER_UPSTREAM_AGENT_DISCONNECTED: &str = "PARTNER_UPSTREAM_AGENT_DISCONNECTED";

/// The caller's reasoning selectors, before any protocol mapping. Missing paths
/// stay missing; explicit nulls, effort strings and thinking budgets stay distinct.
/// A manual thinking budget can also bind the caller's total output limit.
/// This projection contains no prompts, history, signatures or reasoning content.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestReasoningIntent {
    pub schema_version: u32,
    pub source_operation: String,
    pub parameters: std::collections::BTreeMap<String, serde_json::Value>,
    pub present_fields: Vec<String>,
}

impl RequestReasoningIntent {
    /// Responses HTTP and WebSocket use one selector contract. The route binds
    /// their distinct transport operations separately.
    pub fn canonical_source_operation(source_operation: &str) -> &str {
        match source_operation {
            operation::OPENAI_RESPONSES_WEBSOCKET => operation::OPENAI_RESPONSES,
            other => other,
        }
    }

    pub fn from_request(source_operation: &str, body: &serde_json::Value) -> Self {
        let source_operation = Self::canonical_source_operation(source_operation);
        let paths = request_json::selector_paths(source_operation);
        let mut parameters: std::collections::BTreeMap<_, _> = paths
            .iter()
            .filter_map(|path| {
                body.pointer(path)
                    .map(|value| ((*path).to_string(), value.clone()))
            })
            .collect();
        let mut present_fields = Vec::new();
        if matches!(
            source_operation,
            operation::OPENAI_CHAT_COMPLETIONS | operation::CLAUDE_MESSAGES
        ) && let Some(thinking) = body.get("thinking").and_then(serde_json::Value::as_object)
        {
            for (key, value) in thinking {
                let path = format!("/thinking/{}", key.replace('~', "~0").replace('/', "~1"));
                present_fields.push(path.clone());
                if !value.is_object() && !value.is_array() {
                    parameters.insert(path, value.clone());
                }
            }
        }
        request_json::retain_budget_limit(&mut parameters);
        present_fields.sort();
        Self {
            schema_version: REQUEST_REASONING_INTENT_SCHEMA_VERSION,
            source_operation: source_operation.to_string(),
            parameters,
            present_fields,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RelayRouteScope {
    pub scope_type: RelayRouteScopeType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_space_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_space_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_byok_pool_id: Option<String>,
    pub all_models_allowed: bool,
    #[serde(default)]
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RelayRouteScopeType {
    Platform,
    LlmProvider,
    Channel,
    Plan,
    PrivateSpace,
    OrgByokPool,
}

impl RelayRouteScopeType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Platform => "PLATFORM",
            Self::LlmProvider => "LLM_PROVIDER",
            Self::Channel => "CHANNEL",
            Self::Plan => "PLAN",
            Self::PrivateSpace => "PRIVATE_SPACE",
            Self::OrgByokPool => "ORG_BYOK_POOL",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "PLATFORM" => Some(Self::Platform),
            "LLM_PROVIDER" => Some(Self::LlmProvider),
            "CHANNEL" => Some(Self::Channel),
            "PLAN" => Some(Self::Plan),
            "PRIVATE_SPACE" => Some(Self::PrivateSpace),
            "ORG_BYOK_POOL" => Some(Self::OrgByokPool),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RouteSelectionMode {
    #[default]
    Smart,
    Ordered,
}

impl RouteSelectionMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Smart => "SMART",
            Self::Ordered => "ORDERED",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "SMART" => Some(Self::Smart),
            "ORDERED" => Some(Self::Ordered),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, Hash, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum RelayCompletionFrameKind {
    SessionStart,
    RequestStart,
    RequestStartChunk,
    RequestBodyChunk,
    RequestBodyEnd,
    AccountRetry,
    ResponseHandshake,
    ResponseChunk,
    Error,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, Hash, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum RelayCompletionPayloadPartKind {
    ContentType,
    HeaderName,
    HeaderValue,
    MetadataEnd,
    Body,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, Ord, PartialEq, PartialOrd, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestCharacteristic {
    Compaction,
    ImageGeneration,
}

impl RequestCharacteristic {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Compaction => "COMPACTION",
            Self::ImageGeneration => "IMAGE_GENERATION",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "COMPACTION" => Some(Self::Compaction),
            "IMAGE_GENERATION" => Some(Self::ImageGeneration),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RelayRequestStatus {
    Received,
    ChargePending,
    AttestedWorkerForwarding,
    WaitingUsageReceipt,
    RouteStale,
    Completed,
    Cancelled,
    NotCharged,
    ChargeFailed,
    Failed,
}

impl RelayRequestStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Received => "RECEIVED",
            Self::ChargePending => "CHARGE_PENDING",
            Self::AttestedWorkerForwarding => "ATTESTED_WORKER_FORWARDING",
            Self::WaitingUsageReceipt => "WAITING_USAGE_RECEIPT",
            Self::RouteStale => "ROUTE_STALE",
            Self::Completed => "COMPLETED",
            Self::Cancelled => "CANCELLED",
            Self::NotCharged => "NOT_CHARGED",
            Self::ChargeFailed => "CHARGE_FAILED",
            Self::Failed => "FAILED",
        }
    }

    pub const fn is_pending(self) -> bool {
        matches!(
            self,
            Self::Received
                | Self::ChargePending
                | Self::AttestedWorkerForwarding
                | Self::WaitingUsageReceipt
        )
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "RECEIVED" => Some(Self::Received),
            "CHARGE_PENDING" => Some(Self::ChargePending),
            "ATTESTED_WORKER_FORWARDING" => Some(Self::AttestedWorkerForwarding),
            "WAITING_USAGE_RECEIPT" => Some(Self::WaitingUsageReceipt),
            "ROUTE_STALE" => Some(Self::RouteStale),
            "COMPLETED" => Some(Self::Completed),
            "CANCELLED" => Some(Self::Cancelled),
            "NOT_CHARGED" => Some(Self::NotCharged),
            "CHARGE_FAILED" => Some(Self::ChargeFailed),
            "FAILED" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RelayRequestType {
    Sync,
    Stream,
    Websocket,
}

impl RelayRequestType {
    pub const fn as_wire_name(self) -> &'static str {
        match self {
            Self::Sync => "SYNC",
            Self::Stream => "STREAM",
            Self::Websocket => "WEBSOCKET",
        }
    }

    pub const fn as_str(self) -> &'static str {
        self.as_wire_name()
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "SYNC" => Some(Self::Sync),
            "STREAM" => Some(Self::Stream),
            "WEBSOCKET" => Some(Self::Websocket),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, Eq, Hash, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ModerationExecutionMode {
    #[default]
    Disabled,
    SyncModel,
    AsyncModel,
}

impl ModerationExecutionMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "DISABLED",
            Self::SyncModel => "SYNC_MODEL",
            Self::AsyncModel => "ASYNC_MODEL",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "DISABLED" => Some(Self::Disabled),
            "SYNC_MODEL" => Some(Self::SyncModel),
            "ASYNC_MODEL" => Some(Self::AsyncModel),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PrivateSpaceRouteStatus {
    Routable,
    Partial,
    Unroutable,
}

impl PrivateSpaceRouteStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Routable => "ROUTABLE",
            Self::Partial => "PARTIAL",
            Self::Unroutable => "UNROUTABLE",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "ROUTABLE" => Some(Self::Routable),
            "PARTIAL" => Some(Self::Partial),
            "UNROUTABLE" => Some(Self::Unroutable),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CircuitState {
    Closed,
    Open,
    HalfOpen,
}

impl CircuitState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Closed => "CLOSED",
            Self::Open => "OPEN",
            Self::HalfOpen => "HALF_OPEN",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "CLOSED" => Some(Self::Closed),
            "OPEN" => Some(Self::Open),
            "HALF_OPEN" => Some(Self::HalfOpen),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NetworkTransportKind {
    Http,
    Ws,
    Bind,
}

impl NetworkTransportKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Http => "HTTP",
            Self::Ws => "WS",
            Self::Bind => "BIND",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "HTTP" => Some(Self::Http),
            "WS" => Some(Self::Ws),
            "BIND" => Some(Self::Bind),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NetworkTransportOutcome {
    Success,
    NetworkFailure,
    Neutral,
    InProgress,
}

impl NetworkTransportOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Success => "SUCCESS",
            Self::NetworkFailure => "NETWORK_FAILURE",
            Self::Neutral => "NEUTRAL",
            Self::InProgress => "IN_PROGRESS",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "SUCCESS" => Some(Self::Success),
            "NETWORK_FAILURE" => Some(Self::NetworkFailure),
            "NEUTRAL" => Some(Self::Neutral),
            "IN_PROGRESS" => Some(Self::InProgress),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProbeStage {
    Credential,
    Egress,
    Authorization,
    Quota,
    Capabilities,
    Persist,
    Routing,
}

impl ProbeStage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Credential => "CREDENTIAL",
            Self::Egress => "EGRESS",
            Self::Authorization => "AUTHORIZATION",
            Self::Quota => "QUOTA",
            Self::Capabilities => "CAPABILITIES",
            Self::Persist => "PERSIST",
            Self::Routing => "ROUTING",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "CREDENTIAL" => Some(Self::Credential),
            "EGRESS" => Some(Self::Egress),
            "AUTHORIZATION" => Some(Self::Authorization),
            "QUOTA" => Some(Self::Quota),
            "CAPABILITIES" => Some(Self::Capabilities),
            "PERSIST" => Some(Self::Persist),
            "ROUTING" => Some(Self::Routing),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProbeStepState {
    Waiting,
    Running,
    Succeeded,
    Failed,
    Skipped,
}

impl ProbeStepState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "WAITING",
            Self::Running => "RUNNING",
            Self::Succeeded => "SUCCEEDED",
            Self::Failed => "FAILED",
            Self::Skipped => "SKIPPED",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "WAITING" => Some(Self::Waiting),
            "RUNNING" => Some(Self::Running),
            "SUCCEEDED" => Some(Self::Succeeded),
            "FAILED" => Some(Self::Failed),
            "SKIPPED" => Some(Self::Skipped),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExecutionRoutePolicy {
    pub scopes: Vec<RelayRouteScope>,
    pub selection_mode: RouteSelectionMode,
}

impl ExecutionRoutePolicy {
    /// Scheduling order and private-space membership remain Relay responsibilities.
    /// Worker enforces the authorized provider/channel/plan/model union.
    pub fn allows(&self, provider: &str, channel: &str, plan: &str, model: &str) -> bool {
        self.scopes.is_empty()
            || self.scopes.iter().any(|scope| {
                scope
                    .provider_code
                    .as_deref()
                    .is_none_or(|value| value == provider)
                    && scope
                        .channel_code
                        .as_deref()
                        .is_none_or(|value| value == channel)
                    && scope.plan_code.as_deref().is_none_or(|value| value == plan)
                    && (scope.all_models_allowed || scope.models.iter().any(|value| value == model))
            })
    }
}

impl RelayRouteScope {
    pub fn normalized(self) -> Result<Self, DomainError> {
        let normalized = Self {
            scope_type: self.scope_type,
            provider_code: self
                .provider_code
                .and_then(normalized_non_empty)
                .map(|value| value.to_ascii_lowercase()),
            channel_code: self
                .channel_code
                .and_then(normalized_non_empty)
                .map(|value| value.to_ascii_lowercase()),
            plan_code: self
                .plan_code
                .and_then(normalized_non_empty)
                .map(|value| value.to_ascii_lowercase()),
            private_space_id: self.private_space_id.and_then(normalized_non_empty),
            private_space_code: self.private_space_code.and_then(normalized_non_empty),
            org_byok_pool_id: self.org_byok_pool_id.and_then(normalized_non_empty),
            all_models_allowed: self.all_models_allowed,
            models: unique_non_empty(self.models),
        };
        match normalized.scope_type {
            RelayRouteScopeType::Platform => Ok(Self {
                provider_code: None,
                channel_code: None,
                plan_code: None,
                private_space_id: None,
                private_space_code: None,
                org_byok_pool_id: None,
                all_models_allowed: true,
                models: Vec::new(),
                ..normalized
            }),
            RelayRouteScopeType::LlmProvider => {
                if normalized.provider_code.is_none() {
                    return Err(DomainError::empty("providerCode"));
                }
                Ok(Self {
                    channel_code: None,
                    plan_code: None,
                    private_space_id: None,
                    private_space_code: None,
                    org_byok_pool_id: None,
                    ..normalized
                })
            }
            RelayRouteScopeType::Channel => {
                if normalized.provider_code.is_none() {
                    return Err(DomainError::empty("providerCode"));
                }
                if normalized.channel_code.is_none() {
                    return Err(DomainError::empty("channelCode"));
                }
                Ok(Self {
                    plan_code: None,
                    private_space_id: None,
                    private_space_code: None,
                    org_byok_pool_id: None,
                    ..normalized
                })
            }
            RelayRouteScopeType::Plan => {
                if normalized.provider_code.is_none() {
                    return Err(DomainError::empty("providerCode"));
                }
                if normalized.channel_code.is_none() {
                    return Err(DomainError::empty("channelCode"));
                }
                if normalized.plan_code.is_none() {
                    return Err(DomainError::empty("planCode"));
                }
                Ok(Self {
                    private_space_id: None,
                    private_space_code: None,
                    org_byok_pool_id: None,
                    ..normalized
                })
            }
            RelayRouteScopeType::PrivateSpace => {
                if normalized.private_space_id.is_none() && normalized.private_space_code.is_none()
                {
                    return Err(DomainError::empty("privateSpaceId"));
                }
                Ok(Self {
                    org_byok_pool_id: None,
                    ..normalized
                })
            }
            RelayRouteScopeType::OrgByokPool => {
                if normalized.org_byok_pool_id.is_none() {
                    return Err(DomainError::empty("orgByokPoolId"));
                }
                Ok(Self {
                    private_space_id: None,
                    private_space_code: None,
                    ..normalized
                })
            }
        }
    }

    pub fn same_route(&self, other: &Self) -> bool {
        self.scope_type == other.scope_type
            && self.provider_code == other.provider_code
            && self.channel_code == other.channel_code
            && self.plan_code == other.plan_code
            && self.private_space_id == other.private_space_id
            && self.private_space_code == other.private_space_code
            && self.org_byok_pool_id == other.org_byok_pool_id
    }
}

fn normalized_non_empty(value: String) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

// Model IDs are exact public binding values, including their spelling.
fn unique_non_empty(values: Vec<String>) -> Vec<String> {
    let mut output = Vec::new();
    for value in values {
        if value.trim().is_empty() {
            continue;
        }
        if !output.iter().any(|existing| existing == &value) {
            output.push(value);
        }
    }
    output
}
