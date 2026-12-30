use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub(crate) const USAGE_UNKNOWN: &str = "UNKNOWN";
pub(crate) const USAGE_DEFAULT_REASONING_EFFORT: &str = "DEFAULT";
pub(crate) const SERVICE_TIER_UNREPORTED: &str = "unreported";

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UsageSyncPhase {
    #[default]
    Idle,
    Syncing,
    Offline,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum UsageRecordSource {
    Local,
    Restored,
    Relay,
}

impl UsageRecordSource {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "LOCAL",
            Self::Restored => "RESTORED",
            Self::Relay => "RELAY",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum UsageRouteSourceType {
    PublicMarket,
    PrivateSpace,
    OrgByokPool,
    Enterprise,
    Unknown,
}

impl UsageRouteSourceType {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::PublicMarket => "PUBLIC_MARKET",
            Self::PrivateSpace => "PRIVATE_SPACE",
            Self::OrgByokPool => "ORG_BYOK_POOL",
            Self::Enterprise => "ENTERPRISE",
            Self::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum LocalEvidenceKind {
    TeeProof,
    UsageReceipt,
    ModerationReceipt,
}

impl LocalEvidenceKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::TeeProof => "TEE_PROOF",
            Self::UsageReceipt => "USAGE_RECEIPT",
            Self::ModerationReceipt => "MODERATION_RECEIPT",
        }
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "TEE_PROOF" => Some(Self::TeeProof),
            "USAGE_RECEIPT" => Some(Self::UsageReceipt),
            "MODERATION_RECEIPT" => Some(Self::ModerationReceipt),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModerationStatus {
    Pending,
    Completed,
    Allowed,
    Blocked,
    Error,
    Skipped,
}

impl ModerationStatus {
    pub(crate) const fn is_pending(self) -> bool {
        matches!(self, Self::Pending)
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "PENDING" => Some(Self::Pending),
            "COMPLETED" => Some(Self::Completed),
            "ALLOWED" => Some(Self::Allowed),
            "BLOCKED" => Some(Self::Blocked),
            "ERROR" => Some(Self::Error),
            "SKIPPED" => Some(Self::Skipped),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModerationFeeStatus {
    Invalid,
    AwaitingRequestOutcome,
    Pending,
    Confirmed,
    Waived,
    NotCharged,
}

impl ModerationFeeStatus {
    pub(crate) const fn is_pending(self) -> bool {
        matches!(self, Self::Pending | Self::AwaitingRequestOutcome)
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "INVALID" => Some(Self::Invalid),
            "AWAITING_REQUEST_OUTCOME" => Some(Self::AwaitingRequestOutcome),
            "PENDING" => Some(Self::Pending),
            "CONFIRMED" => Some(Self::Confirmed),
            "WAIVED" => Some(Self::Waived),
            "NOT_CHARGED" => Some(Self::NotCharged),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModerationVerificationStatus {
    Verified,
    Invalid,
    KeyUnconfirmed,
}

impl ModerationVerificationStatus {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "VERIFIED",
            Self::Invalid => "INVALID",
            Self::KeyUnconfirmed => "KEY_UNCONFIRMED",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ClientUsageQuery {
    pub page_no: u64,
    pub page_size: u64,
    pub filters: BTreeMap<String, String>,
    pub matching_model_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientUsagePagination {
    pub page_no: u64,
    pub page_size: u64,
    pub total: u64,
    pub total_pages: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientUsagePage {
    pub items: Vec<Value>,
    pub pagination: ClientUsagePagination,
    pub sync: ClientUsageSyncStatus,
}

#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub(crate) struct UsageScope {
    /// Identifies the signed-in credential. A synced row may describe a different key of the same tenant.
    pub login_key_id: String,
    pub user_id: String,
    pub instance_id: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ClientUsageSyncState {
    pub cursor: Option<String>,
    pub epoch: Option<String>,
    pub revision: u64,
    pub initial_complete: bool,
    pub synced_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientUsageSyncStatus {
    pub phase: UsageSyncPhase,
    pub initial_complete: bool,
    pub synced_at_ms: Option<u64>,
    pub record_count: u64,
    pub processed: u64,
    pub error_code: Option<String>,
    pub biz_code: Option<i32>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientUsageSyncItem {
    pub request_id: String,
    pub revision: u64,
    pub deleted: bool,
    pub record: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientUsageSyncBatch {
    pub items: Vec<ClientUsageSyncItem>,
    pub cursor: String,
    pub epoch: String,
    pub through_revision: u64,
    pub has_more: bool,
    pub reset: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct CachedUsageDetail {
    pub value: Value,
    pub revision: u64,
    pub fetched_at_ms: u64,
}

/// The platform owns settlement fields; locally observed facts are immutable inputs to this projection.
pub(crate) fn merge_record(local: Option<&Value>, relay: Option<&Value>) -> Value {
    match (local, relay) {
        (None, None) => serde_json::json!({}),
        (Some(local), None) => {
            let mut value = local.clone();
            if let Some(map) = value.as_object_mut()
                && map.remove("signedExecution").is_some()
            {
                map.insert("hasUsageReceipt".into(), Value::Bool(true));
            }
            if value["recordSource"].is_null() {
                value["recordSource"] = Value::String(UsageRecordSource::Local.as_str().into());
            }
            value
        }
        (None, Some(relay)) => {
            let mut value = relay.clone();
            value["recordSource"] = Value::String(UsageRecordSource::Relay.as_str().into());
            value
        }
        (Some(local), Some(relay)) => {
            let mut value = relay.clone();
            if let Some(map) = value.as_object_mut()
                && map.remove("signedExecution").is_some()
            {
                map.insert("hasUsageReceipt".into(), Value::Bool(true));
            }
            value["recordSource"] = Value::String(UsageRecordSource::Relay.as_str().into());
            value["platformStatus"] = relay["status"].clone();
            let relay_authoritative = |key: &str| {
                matches!(
                    key,
                    "recordSource"
                        | "status"
                        | "platformStatus"
                        | "inputTokens"
                        | "outputTokens"
                        | "totalTokens"
                        | "errorCode"
                        | "bizCode"
                        | "errorReason"
                        | "routeSource"
                        | "llmProvider"
                        | "model"
                        | "apiKeyId"
                        | "apiKeyName"
                        | "createdAt"
                        | "updatedAt"
                )
            };
            let local_always = |key: &str| {
                matches!(
                    key,
                    "localObservation" | "requestId" | "localKeyId" | "localKeyLabel"
                )
            };
            if let Some(fields) = local.as_object() {
                for (key, own) in fields {
                    if own.is_null() || key == "recordSource" {
                        continue;
                    }
                    if key == "signedExecution" {
                        if own.is_object() {
                            value["hasUsageReceipt"] = Value::Bool(true);
                        }
                        continue;
                    }
                    if key == "hasUsageReceipt" {
                        if own.as_bool() == Some(true) {
                            value["hasUsageReceipt"] = Value::Bool(true);
                        }
                        continue;
                    }
                    if local_always(key) {
                        value[key] = own.clone();
                        continue;
                    }
                    let existing = value.get(key);
                    let existing_missing = existing.is_none_or(|v| {
                        v.is_null()
                            || v.as_str()
                                .is_some_and(|s| s.is_empty() || s == USAGE_UNKNOWN)
                    });
                    if relay_authoritative(key) {
                        if existing_missing {
                            let own_placeholder = own
                                .as_str()
                                .is_some_and(|s| s.is_empty() || s == USAGE_UNKNOWN);
                            if !own_placeholder {
                                value[key] = own.clone();
                            }
                        }
                        continue;
                    }
                    let own_placeholder = own.as_str().is_some_and(|s| {
                        s.is_empty()
                            || s == USAGE_UNKNOWN
                            || s == USAGE_DEFAULT_REASONING_EFFORT
                    });
                    if !own_placeholder || existing_missing {
                        value[key] = own.clone();
                    }
                }
            }
            if (value["routeSource"].is_null()
                || value["routeSource"]["type"] == UsageRouteSourceType::Unknown.as_str())
                && local["routeSource"].is_object()
                && local["routeSource"]["type"] != UsageRouteSourceType::Unknown.as_str()
            {
                value["routeSource"] = local["routeSource"].clone();
            }
            for (group, identity) in [("llmProvider", "code"), ("model", "model")] {
                let remote = value[group][identity].as_str().unwrap_or_default();
                let own = local[group][identity].as_str().unwrap_or_default();
                if remote.is_empty() && !own.is_empty() {
                    value[group] = local[group].clone();
                }
            }
            value
        }
    }
}
