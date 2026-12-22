//! Authoritative failure decision and quota-window domain models.

use primerouter_proto::attested_worker as pb;
use prost::Message as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub(crate) use primerouter_proto::attested_worker::{
    AccountFailureEffect, FailureDisposition, LimitTargetKind, QuotaWindowStatus,
};

pub(crate) const FAILURE_DECISION_TRAILER_BIN: &str = "awesome-failure-decision-bin";
pub(crate) const MAX_AUDIT_UPSTREAM_BODY_BYTES: usize = 4096;
pub(crate) const MAX_UPSTREAM_ERROR_CODE_CHARS: usize = 128;

mod serde_enum {
    use super::*;

    pub(super) fn serialize_limit_target_kind<S: Serializer>(
        value: &LimitTargetKind,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(value.as_str_name())
    }

    pub(super) fn deserialize_limit_target_kind<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<LimitTargetKind, D::Error> {
        let name = String::deserialize(deserializer)?;
        LimitTargetKind::from_str_name(&name)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown LimitTargetKind: {name}")))
    }

    pub(super) fn serialize_quota_window_status<S: Serializer>(
        value: &QuotaWindowStatus,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(value.as_str_name())
    }

    pub(super) fn deserialize_quota_window_status<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<QuotaWindowStatus, D::Error> {
        let name = String::deserialize(deserializer)?;
        QuotaWindowStatus::from_str_name(&name)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown QuotaWindowStatus: {name}")))
    }

    pub(super) fn serialize_failure_disposition<S: Serializer>(
        value: &FailureDisposition,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(value.as_str_name())
    }

    pub(super) fn deserialize_failure_disposition<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<FailureDisposition, D::Error> {
        let name = String::deserialize(deserializer)?;
        FailureDisposition::from_str_name(&name)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown FailureDisposition: {name}")))
    }

    pub(super) fn serialize_account_failure_effect<S: Serializer>(
        value: &AccountFailureEffect,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(value.as_str_name())
    }

    pub(super) fn deserialize_account_failure_effect<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<AccountFailureEffect, D::Error> {
        let name = String::deserialize(deserializer)?;
        AccountFailureEffect::from_str_name(&name).ok_or_else(|| {
            serde::de::Error::custom(format!("unknown AccountFailureEffect: {name}"))
        })
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RateLimitTarget {
    #[serde(
        serialize_with = "serde_enum::serialize_limit_target_kind",
        deserialize_with = "serde_enum::deserialize_limit_target_kind"
    )]
    pub(crate) kind: LimitTargetKind,
    pub(crate) key: String,
    pub(crate) retry_at_unix_millis: u64,
}

impl RateLimitTarget {
    pub(crate) fn to_proto(&self) -> pb::RateLimitTarget {
        pb::RateLimitTarget {
            kind: self.kind as i32,
            key: self.key.clone(),
            retry_at_unix_millis: self.retry_at_unix_millis,
        }
    }

    pub(crate) fn from_proto(value: pb::RateLimitTarget) -> Self {
        Self {
            kind: LimitTargetKind::try_from(value.kind).unwrap_or(LimitTargetKind::Account),
            key: value.key,
            retry_at_unix_millis: value.retry_at_unix_millis,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuotaWindowSnapshot {
    pub(crate) window_code: String,
    #[serde(
        serialize_with = "serde_enum::serialize_limit_target_kind",
        deserialize_with = "serde_enum::deserialize_limit_target_kind"
    )]
    pub(crate) target_kind: LimitTargetKind,
    pub(crate) target_key: String,
    #[serde(
        serialize_with = "serde_enum::serialize_quota_window_status",
        deserialize_with = "serde_enum::deserialize_quota_window_status"
    )]
    pub(crate) status: QuotaWindowStatus,
    pub(crate) used_percent: Option<f64>,
    pub(crate) remaining_percent: Option<f64>,
    pub(crate) threshold_exceeded: Option<bool>,
    pub(crate) reset_at_unix_millis: u64,
    pub(crate) authoritative: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) upstream_limit_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) quota_detail_json: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) duration_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scope_model_name: Option<String>,
}

impl QuotaWindowSnapshot {
    pub(crate) fn to_proto(&self) -> pb::QuotaWindowSnapshot {
        pb::QuotaWindowSnapshot {
            window_code: self.window_code.clone(),
            target_kind: self.target_kind as i32,
            target_key: self.target_key.clone(),
            status: self.status as i32,
            used_percent: self.used_percent,
            remaining_percent: self.remaining_percent,
            threshold_exceeded: self.threshold_exceeded,
            reset_at_unix_millis: self.reset_at_unix_millis,
            authoritative: self.authoritative,
            upstream_limit_group: self.upstream_limit_group.clone(),
            quota_detail_json: self.quota_detail_json.clone(),
            duration_minutes: self.duration_minutes,
            scope_model_name: self.scope_model_name.clone(),
        }
    }

    pub(crate) fn from_proto(value: pb::QuotaWindowSnapshot) -> Self {
        Self {
            window_code: value.window_code,
            target_kind: LimitTargetKind::try_from(value.target_kind)
                .unwrap_or(LimitTargetKind::Account),
            target_key: value.target_key,
            status: QuotaWindowStatus::try_from(value.status)
                .unwrap_or(QuotaWindowStatus::Unspecified),
            used_percent: value.used_percent,
            remaining_percent: value.remaining_percent,
            threshold_exceeded: value.threshold_exceeded,
            reset_at_unix_millis: value.reset_at_unix_millis,
            authoritative: value.authoritative,
            upstream_limit_group: value.upstream_limit_group,
            quota_detail_json: value.quota_detail_json,
            duration_minutes: value.duration_minutes,
            scope_model_name: value.scope_model_name,
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpstreamFailureDecision {
    #[serde(
        serialize_with = "serde_enum::serialize_failure_disposition",
        deserialize_with = "serde_enum::deserialize_failure_disposition"
    )]
    pub(crate) disposition: FailureDisposition,
    #[serde(
        serialize_with = "serde_enum::serialize_account_failure_effect",
        deserialize_with = "serde_enum::deserialize_account_failure_effect"
    )]
    pub(crate) account_effect: AccountFailureEffect,
    pub(crate) canonical_error_code: String,
    pub(crate) canonical_biz_code: i32,
    pub(crate) canonical_http_code: u16,
    pub(crate) safe_message: String,
    pub(crate) retry_at_unix_millis: u64,
    pub(crate) affects_account_health: bool,
    pub(crate) transient_rate_limit: bool,
    pub(crate) record_account_error_event: bool,
    pub(crate) limit_targets: Vec<RateLimitTarget>,
    pub(crate) upstream_status_code: u16,
    pub(crate) upstream_error_code: String,
    pub(crate) audit_upstream_body: String,
    pub(crate) diagnostic: String,
}

impl UpstreamFailureDecision {
    pub(crate) fn to_proto(&self) -> pb::UpstreamFailureDecision {
        pb::UpstreamFailureDecision {
            disposition: self.disposition as i32,
            account_effect: self.account_effect as i32,
            canonical_error_code: self.canonical_error_code.clone(),
            canonical_biz_code: self.canonical_biz_code,
            canonical_http_code: u32::from(self.canonical_http_code),
            safe_message: self.safe_message.clone(),
            retry_at_unix_millis: self.retry_at_unix_millis,
            affects_account_health: self.affects_account_health,
            transient_rate_limit: self.transient_rate_limit,
            record_account_error_event: self.record_account_error_event,
            limit_targets: self
                .limit_targets
                .iter()
                .map(RateLimitTarget::to_proto)
                .collect(),
            upstream_status_code: u32::from(self.upstream_status_code),
            upstream_error_code: self.upstream_error_code.clone(),
            audit_upstream_body: self.audit_upstream_body.clone(),
            diagnostic: self.diagnostic.clone(),
        }
    }

    pub(crate) fn from_proto(value: pb::UpstreamFailureDecision) -> Self {
        Self {
            disposition: FailureDisposition::try_from(value.disposition)
                .unwrap_or(FailureDisposition::Fatal),
            account_effect: AccountFailureEffect::try_from(value.account_effect)
                .unwrap_or(AccountFailureEffect::None),
            canonical_error_code: value.canonical_error_code,
            canonical_biz_code: value.canonical_biz_code,
            canonical_http_code: u16::try_from(value.canonical_http_code).unwrap_or(500),
            safe_message: value.safe_message,
            retry_at_unix_millis: value.retry_at_unix_millis,
            affects_account_health: value.affects_account_health,
            transient_rate_limit: value.transient_rate_limit,
            record_account_error_event: value.record_account_error_event,
            limit_targets: value
                .limit_targets
                .into_iter()
                .map(RateLimitTarget::from_proto)
                .collect(),
            upstream_status_code: u16::try_from(value.upstream_status_code).unwrap_or_default(),
            upstream_error_code: value.upstream_error_code,
            audit_upstream_body: value.audit_upstream_body,
            diagnostic: value.diagnostic,
        }
    }

    pub(crate) fn allows_account_retry(&self) -> bool {
        matches!(
            self.disposition,
            FailureDisposition::RetrySameAccount
                | FailureDisposition::SwitchAccountTransient
                | FailureDisposition::CooldownAccount
                | FailureDisposition::BlockQuota
                | FailureDisposition::DisableAccount
        )
    }

    pub(crate) fn encode_trailer_bytes(&self) -> Vec<u8> {
        self.to_proto().encode_to_vec()
    }
}

pub(crate) fn redact_secret(body: &str, secret_to_redact: Option<&str>) -> String {
    let Some(secret) = secret_to_redact.filter(|value| !value.is_empty()) else {
        return body.to_string();
    };
    let mut redacted = body.replace(secret, "[redacted]");
    let trimmed = secret.trim();
    if !trimmed.is_empty() && trimmed != secret {
        redacted = redacted.replace(trimmed, "[redacted]");
    }
    redacted
}

pub(crate) fn truncate_utf8_bytes(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_string()
}

pub(crate) fn is_valid_upstream_error_code(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_UPSTREAM_ERROR_CODE_CHARS
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

pub(crate) fn sanitize_upstream_error_code(code: &str) -> String {
    let trimmed = code.trim();
    if is_valid_upstream_error_code(trimmed) {
        trimmed.to_string()
    } else {
        String::new()
    }
}
