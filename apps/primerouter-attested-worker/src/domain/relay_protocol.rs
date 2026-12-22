use crate::domain::error_classifier::{QuotaWindowSnapshot, UpstreamFailureDecision};
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use primerouter_trust::WireNoisePayload;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, Hash, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum RelayCompletionFrameKind {
    SessionStart,
    RequestStart,
    RequestStartChunk,
    RequestBodyChunk,
    RequestBodyEnd,
    AccountRetry,
    Error,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, Hash, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModerationExecutionMode {
    Disabled,
    SyncModel,
    AsyncModel,
}

impl Default for ModerationExecutionMode {
    fn default() -> Self {
        Self::Disabled
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RelayCompletionFrame {
    pub(crate) request_id: String,
    pub(crate) sequence: u64,
    pub(crate) kind: RelayCompletionFrameKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) llm_provider_code: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) reasoning_effort: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) requested_reasoning_effort: String,
    pub(crate) reasoning_policy_json: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) noise_handshake_b64: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) request_fingerprint_context_json: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) selected_llm_provider_channel_code: String,
    pub(crate) selected_reasoning_source_key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) selected_partner_llm_account_key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) selected_credential_registration_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) selected_credential_binding_id: String,
    #[serde(default)]
    pub(crate) selected_runtime_config_revision: u64,
    #[serde(default)]
    pub(crate) selected_attested_worker_generation: u64,
    #[serde(default)]
    pub(crate) selected_max_input_tokens: Option<u64>,
    #[serde(default)]
    pub(crate) selected_moderation_execution_mode: ModerationExecutionMode,
    #[serde(default)]
    pub(crate) selected_moderation_policy_version: u64,
    pub(crate) selected_moderation_decision_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) selected_moderation_threshold_scheme_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) moderation_session_key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) selected_partner_owner_user_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) error_code: String,
    #[serde(default)]
    pub(crate) biz_code: i32,
    #[serde(default)]
    pub(crate) http_code: u16,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) payload: Option<WireNoisePayload>,
    #[serde(skip)]
    pub(crate) upstream_route: AttestedWorkerUpstreamRoute,
}

impl RelayCompletionFrame {
    pub(crate) fn with_upstream_route(
        mut self,
        upstream_route: AttestedWorkerUpstreamRoute,
    ) -> Self {
        self.upstream_route = upstream_route;
        self
    }
}

impl Default for RelayCompletionFrame {
    fn default() -> Self {
        Self {
            request_id: String::new(),
            sequence: 0,
            kind: RelayCompletionFrameKind::Error,
            llm_provider_code: String::new(),
            model: String::new(),
            reasoning_effort: String::new(),
            requested_reasoning_effort: String::new(),
            reasoning_policy_json: String::new(),
            noise_handshake_b64: String::new(),
            request_fingerprint_context_json: String::new(),
            selected_llm_provider_channel_code: String::new(),
            selected_reasoning_source_key: String::new(),
            selected_partner_llm_account_key: String::new(),
            selected_credential_registration_id: String::new(),
            selected_credential_binding_id: String::new(),
            selected_runtime_config_revision: 0,
            selected_attested_worker_generation: 0,
            selected_max_input_tokens: None,
            selected_moderation_execution_mode: ModerationExecutionMode::Disabled,
            selected_moderation_policy_version: 0,
            selected_moderation_decision_id: String::new(),
            selected_moderation_threshold_scheme_id: String::new(),
            moderation_session_key: String::new(),
            selected_partner_owner_user_id: String::new(),
            error_code: String::new(),
            biz_code: 0,
            http_code: 0,
            message: String::new(),
            payload: None,
            upstream_route: AttestedWorkerUpstreamRoute::attested_worker(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RelayCompletionChunk {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) terminal_failure: Option<UpstreamFailureDecision>,
    pub(crate) request_id: String,
    pub(crate) sequence: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) noise_handshake_b64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) payload: Option<WireNoisePayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) usage_receipt_json: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) account_failure: Option<CompletionAccountFailure>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompletionAccountFailure {
    pub(crate) partner_llm_account_key: String,
    pub(crate) credential_registration_id: String,
    pub(crate) binding_id: String,
    pub(crate) runtime_config_revision: u64,
    pub(crate) attested_worker_generation: u64,
    pub(crate) failure: UpstreamFailureDecision,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) quota_windows: Vec<QuotaWindowSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RelayCompletionPayload {
    pub(crate) directory_mapping_version: u32,
    pub(crate) parts: Vec<RelayCompletionPayloadPart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) directory_mapping:
        Option<primerouter_compat_contract::agent::DirectoryMappingDescriptor>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RelayCompletionPayloadPart {
    pub(crate) kind: RelayCompletionPayloadPartKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) header_index: Option<u32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) data_b64: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum RelayCompletionPayloadPartKind {
    ContentType,
    HeaderName,
    HeaderValue,
    MetadataEnd,
    Body,
}
