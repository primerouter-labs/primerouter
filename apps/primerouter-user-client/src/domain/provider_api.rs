pub(crate) use primerouter_core::relay::{
    RelayCompletionFrameKind, RelayCompletionPayloadPartKind, RelayRequestType,
    RequestCharacteristic,
};
use primerouter_error_contract::RemoteErrorIdentity;
use primerouter_trust::{AttestationDocument, TeeProfile, WireNoisePayload};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) const COMPLETION_REQUEST_BODY_CHUNK_SIZE: usize =
    primerouter_trust::crypto::MAX_NOISE_PLAINTEXT_BYTES;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum ClientRequestKind {
    Memory,
    Prewarm,
}

impl ClientRequestKind {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw {
            "memory" => Some(Self::Memory),
            "prewarm" => Some(Self::Prewarm),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct RelayCompletionResult {
    pub(crate) content: String,
    pub(crate) content_bytes: Vec<u8>,
    pub(crate) content_type: Option<String>,
    pub(crate) response_headers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RelayCompletionChunk {
    pub(crate) request_id: String,
    pub(crate) sequence: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) noise_handshake_b64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) payload: Option<WireNoisePayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) usage_receipt_json: Option<String>,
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
pub(crate) enum InboundOperation {
    #[serde(rename = "openai.chat_completions")]
    OpenAiChatCompletions,
    #[serde(rename = "openai.completions")]
    OpenAiCompletions,

    #[serde(rename = "openai.responses")]
    OpenAiResponses,
    #[serde(rename = "openai.alpha_search")]
    OpenAiAlphaSearch,
    #[serde(rename = "openai.responses_input_tokens")]
    OpenAiResponsesInputTokens,
    #[serde(rename = "openai.responses.websocket")]
    OpenAiResponsesWebsocket,
    #[serde(rename = "openai.images_generations")]
    OpenAiImagesGenerations,
    #[serde(rename = "openai.images_edits")]
    OpenAiImagesEdits,
    #[serde(rename = "openai.audio_speech")]
    OpenAiAudioSpeech,
    #[serde(rename = "openai.audio_transcriptions")]
    OpenAiAudioTranscriptions,
    #[serde(rename = "openai.audio_translations")]
    OpenAiAudioTranslations,
    #[serde(rename = "openai.files")]
    OpenAiFiles,

    #[serde(rename = "openai.models")]
    OpenAiModels,

    #[serde(rename = "claude.messages")]
    ClaudeMessages,
    #[serde(rename = "claude.count_tokens")]
    ClaudeCountTokens,
    #[serde(rename = "claude.models")]
    ClaudeModels,
    #[serde(rename = "claude.organizations")]
    ClaudeOrganizations,
    #[serde(rename = "claude.oauth_usage")]
    ClaudeOauthUsage,

    #[serde(rename = "google.generate_content")]
    GoogleGenerateContent,
    #[serde(rename = "google.stream_generate_content")]
    GoogleStreamGenerateContent,
    #[serde(rename = "google.interactions")]
    GoogleInteractions,
    #[serde(rename = "google.models")]
    GoogleModels,
}

#[derive(Debug, Clone)]
pub(crate) struct RelayCompletionRequestMetadata<'a> {
    pub(crate) inbound_operation: InboundOperation,
    pub(crate) operation_path: Option<&'a str>,
    pub(crate) request_type: RelayRequestType,
    pub(crate) client_request_source: String,
    pub(crate) client_request_source_version: String,
}

impl InboundOperation {
    pub(crate) fn from_wire_name(value: &str) -> Option<Self> {
        use primerouter_core::protocol::operation;
        Some(match value.trim() {
            operation::OPENAI_CHAT_COMPLETIONS => Self::OpenAiChatCompletions,
            operation::OPENAI_COMPLETIONS => Self::OpenAiCompletions,
            operation::OPENAI_RESPONSES => Self::OpenAiResponses,
            operation::OPENAI_ALPHA_SEARCH => Self::OpenAiAlphaSearch,
            operation::OPENAI_RESPONSES_INPUT_TOKENS => Self::OpenAiResponsesInputTokens,
            operation::OPENAI_RESPONSES_WEBSOCKET => Self::OpenAiResponsesWebsocket,
            operation::OPENAI_IMAGES_GENERATIONS => Self::OpenAiImagesGenerations,
            operation::OPENAI_IMAGES_EDITS => Self::OpenAiImagesEdits,
            operation::OPENAI_AUDIO_SPEECH => Self::OpenAiAudioSpeech,
            operation::OPENAI_AUDIO_TRANSCRIPTIONS => Self::OpenAiAudioTranscriptions,
            operation::OPENAI_AUDIO_TRANSLATIONS => Self::OpenAiAudioTranslations,
            operation::OPENAI_FILES => Self::OpenAiFiles,
            operation::OPENAI_MODELS => Self::OpenAiModels,
            operation::CLAUDE_MESSAGES => Self::ClaudeMessages,
            operation::CLAUDE_COUNT_TOKENS => Self::ClaudeCountTokens,
            operation::CLAUDE_MODELS => Self::ClaudeModels,
            operation::CLAUDE_ORGANIZATIONS => Self::ClaudeOrganizations,
            operation::CLAUDE_OAUTH_USAGE => Self::ClaudeOauthUsage,
            operation::GOOGLE_GENERATE_CONTENT => Self::GoogleGenerateContent,
            operation::GOOGLE_STREAM_GENERATE_CONTENT => Self::GoogleStreamGenerateContent,
            operation::GOOGLE_INTERACTIONS => Self::GoogleInteractions,
            operation::GOOGLE_MODELS => Self::GoogleModels,
            _ => return None,
        })
    }

    pub(crate) fn as_wire_name(self) -> &'static str {
        use primerouter_core::protocol::operation;
        match self {
            Self::OpenAiChatCompletions => operation::OPENAI_CHAT_COMPLETIONS,
            Self::OpenAiCompletions => operation::OPENAI_COMPLETIONS,

            Self::OpenAiResponses => operation::OPENAI_RESPONSES,
            Self::OpenAiAlphaSearch => operation::OPENAI_ALPHA_SEARCH,
            Self::OpenAiResponsesInputTokens => operation::OPENAI_RESPONSES_INPUT_TOKENS,
            Self::OpenAiResponsesWebsocket => operation::OPENAI_RESPONSES_WEBSOCKET,
            Self::OpenAiImagesGenerations => operation::OPENAI_IMAGES_GENERATIONS,
            Self::OpenAiImagesEdits => operation::OPENAI_IMAGES_EDITS,
            Self::OpenAiAudioSpeech => operation::OPENAI_AUDIO_SPEECH,
            Self::OpenAiAudioTranscriptions => operation::OPENAI_AUDIO_TRANSCRIPTIONS,
            Self::OpenAiAudioTranslations => operation::OPENAI_AUDIO_TRANSLATIONS,
            Self::OpenAiFiles => operation::OPENAI_FILES,

            Self::OpenAiModels => operation::OPENAI_MODELS,

            Self::ClaudeMessages => operation::CLAUDE_MESSAGES,
            Self::ClaudeCountTokens => operation::CLAUDE_COUNT_TOKENS,
            Self::ClaudeModels => operation::CLAUDE_MODELS,
            Self::ClaudeOrganizations => operation::CLAUDE_ORGANIZATIONS,
            Self::ClaudeOauthUsage => operation::CLAUDE_OAUTH_USAGE,

            Self::GoogleGenerateContent => operation::GOOGLE_GENERATE_CONTENT,
            Self::GoogleStreamGenerateContent => operation::GOOGLE_STREAM_GENERATE_CONTENT,
            Self::GoogleInteractions => operation::GOOGLE_INTERACTIONS,
            Self::GoogleModels => operation::GOOGLE_MODELS,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LocalAttestedWorkerCompletionStartPayload<'a> {
    pub(crate) public_contract_hash: &'a str,
    pub(crate) request_id: &'a str,
    pub(crate) agent_context: &'a primerouter_compat_contract::agent::AgentRequestContext,
    pub(crate) llm_provider_code: &'a str,
    pub(crate) model: &'a str,
    pub(crate) execution_route_policy: &'a primerouter_core::relay::ExecutionRoutePolicy,
    pub(crate) inbound_operation: InboundOperation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) operation_path: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) http_method: Option<primerouter_core::protocol::HttpMethod>,
    #[serde(skip_serializing_if = "<[RequestCharacteristic]>::is_empty")]
    pub(crate) request_characteristics: &'a [RequestCharacteristic],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) body_content_type: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) body_encoding: Option<&'a str>,
    pub(crate) body_length: u64,
    pub(crate) body_sha256: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) upstream_headers: Option<&'a BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) completion_response_history:
        Option<&'a [LocalAttestedWorkerCompletionResponseHistoryItem<'a>]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reasoning_content_by_id: Option<&'a BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    pub(crate) allowed_upstream_domains: &'a [String],
    #[serde(skip_serializing_if = "is_false")]
    pub(crate) allow_byok_exact_hosts: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LocalAttestedWorkerCompletionResponseHistoryItem<'a> {
    pub(crate) id: &'a str,
    pub(crate) model: &'a str,
    pub(crate) created_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cache_session_key: Option<&'a str>,
    pub(crate) request_body: &'a serde_json::Value,
    pub(crate) output_text: &'a str,
    pub(crate) output: &'a [serde_json::Value],
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RelayCompletionFrame {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) user_client_json: String,
    pub(crate) request_id: String,
    pub(crate) sequence: u64,
    pub(crate) kind: RelayCompletionFrameKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) provider_code: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) route_token: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) noise_handshake_b64: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) inbound_operation: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) operation_path: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) request_characteristics: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) request_type: String,
    #[serde(default)]
    pub(crate) client_request_source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) client_request_source_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) payload: Option<WireNoisePayload>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) cache_session_key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) user_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) usage_receipt_json: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) remote_error: Option<RemoteErrorIdentity>,
    #[serde(skip)]
    pub(crate) remote_error_validation_error:
        Option<primerouter_error_contract::RemoteErrorIdentityError>,
    #[serde(skip)]
    pub(crate) transport_diagnostic: Option<String>,
}

impl RelayCompletionFrame {
    pub(crate) fn session_start(
        request_id: impl Into<String>,
        provider_code: impl Into<String>,
        model: impl Into<String>,
        route_token: impl Into<String>,
        noise_handshake_b64: impl Into<String>,
        metadata: RelayCompletionRequestMetadata<'_>,
        request_characteristics: &[RequestCharacteristic],
    ) -> Self {
        Self {
            request_id: request_id.into(),
            sequence: 0,
            kind: RelayCompletionFrameKind::SessionStart,
            provider_code: provider_code.into(),
            model: model.into(),
            route_token: route_token.into(),
            noise_handshake_b64: noise_handshake_b64.into(),
            inbound_operation: metadata.inbound_operation.as_wire_name().to_string(),
            operation_path: metadata.operation_path.unwrap_or_default().to_string(),
            request_characteristics: request_characteristics
                .iter()
                .map(|value| value.as_str().to_string())
                .collect(),
            request_type: metadata.request_type.as_wire_name().to_string(),
            client_request_source: metadata.client_request_source.as_str().to_string(),
            client_request_source_version: metadata.client_request_source_version,
            user_client_json: String::new(),
            payload: None,
            cache_session_key: String::new(),
            user_id: String::new(),
            usage_receipt_json: None,
            remote_error: None,
            remote_error_validation_error: None,
            transport_diagnostic: None,
        }
    }

    pub(crate) fn request_body_chunk(
        request_id: impl Into<String>,
        sequence: u64,
        payload: WireNoisePayload,
    ) -> Self {
        Self {
            request_id: request_id.into(),
            sequence,
            kind: RelayCompletionFrameKind::RequestBodyChunk,
            provider_code: String::new(),
            model: String::new(),
            route_token: String::new(),
            noise_handshake_b64: String::new(),
            inbound_operation: String::new(),
            operation_path: String::new(),
            request_characteristics: Vec::new(),
            request_type: String::new(),
            client_request_source: String::new(),
            client_request_source_version: String::new(),
            user_client_json: String::new(),
            payload: Some(payload),
            cache_session_key: String::new(),
            user_id: String::new(),
            usage_receipt_json: None,
            remote_error: None,
            remote_error_validation_error: None,
            transport_diagnostic: None,
        }
    }

    pub(crate) fn request_start(
        request_id: impl Into<String>,
        sequence: u64,
        payload: WireNoisePayload,
    ) -> Self {
        Self {
            request_id: request_id.into(),
            sequence,
            kind: RelayCompletionFrameKind::RequestStart,
            provider_code: String::new(),
            model: String::new(),
            route_token: String::new(),
            noise_handshake_b64: String::new(),
            inbound_operation: String::new(),
            operation_path: String::new(),
            request_characteristics: Vec::new(),
            request_type: String::new(),
            client_request_source: String::new(),
            client_request_source_version: String::new(),
            user_client_json: String::new(),
            payload: Some(payload),
            cache_session_key: String::new(),
            user_id: String::new(),
            usage_receipt_json: None,
            remote_error: None,
            remote_error_validation_error: None,
            transport_diagnostic: None,
        }
    }

    pub(crate) fn request_start_chunk(
        request_id: impl Into<String>,
        sequence: u64,
        payload: WireNoisePayload,
    ) -> Self {
        Self {
            request_id: request_id.into(),
            sequence,
            kind: RelayCompletionFrameKind::RequestStartChunk,
            provider_code: String::new(),
            model: String::new(),
            route_token: String::new(),
            noise_handshake_b64: String::new(),
            inbound_operation: String::new(),
            operation_path: String::new(),
            request_characteristics: Vec::new(),
            request_type: String::new(),
            client_request_source: String::new(),
            client_request_source_version: String::new(),
            user_client_json: String::new(),
            payload: Some(payload),
            cache_session_key: String::new(),
            user_id: String::new(),
            usage_receipt_json: None,
            remote_error: None,
            remote_error_validation_error: None,
            transport_diagnostic: None,
        }
    }

    pub(crate) fn request_body_end(request_id: impl Into<String>, sequence: u64) -> Self {
        Self {
            request_id: request_id.into(),
            sequence,
            kind: RelayCompletionFrameKind::RequestBodyEnd,
            provider_code: String::new(),
            model: String::new(),
            route_token: String::new(),
            noise_handshake_b64: String::new(),
            inbound_operation: String::new(),
            operation_path: String::new(),
            request_characteristics: Vec::new(),
            request_type: String::new(),
            client_request_source: String::new(),
            client_request_source_version: String::new(),
            user_client_json: String::new(),
            payload: None,
            cache_session_key: String::new(),
            user_id: String::new(),
            usage_receipt_json: None,
            remote_error: None,
            remote_error_validation_error: None,
            transport_diagnostic: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PrepareRelayCompletionRoute {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) codex_thread: Option<primerouter_compat_contract::agent::CodexThreadContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) user_client: Option<crate::domain::client_instance::UserClientInstance>,
    pub(crate) request_id: String,
    pub(crate) provider_code: String,
    #[serde(default)]
    pub(crate) provider_pinned: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) candidate_provider_codes: Vec<String>,
    pub(crate) model: String,
    pub(crate) cached_tee_registry_sha256: String,
    pub(crate) nonce_b64: String,
    pub(crate) inbound_operation: InboundOperation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) operation_path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) request_characteristics: Vec<RequestCharacteristic>,
    pub(crate) request_type: RelayRequestType,
    #[serde(default)]
    pub(crate) client_request_source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) client_request_source_version: String,
    #[serde(default)]
    pub(crate) client_operating_system: primerouter_compat_contract::agent::ClientOperatingSystem,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cache_session_key: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) route_scopes: Vec<primerouter_core::relay::RelayRouteScope>,
    #[serde(default)]
    pub(crate) route_selection_mode: primerouter_core::relay::RouteSelectionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) retry_of_request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reasoning_intent: Option<primerouter_core::relay::RequestReasoningIntent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) service_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) fallback_from_model: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) referenced_file_ids: Vec<String>,
}

impl PrepareRelayCompletionRoute {
    pub(crate) fn new(
        request_id: impl Into<String>,
        provider_code: impl Into<String>,
        model: impl Into<String>,
        nonce_b64: impl Into<String>,
        inbound_operation: InboundOperation,
        request_type: RelayRequestType,
    ) -> Self {
        Self {
            codex_thread: None,
            request_id: request_id.into(),
            provider_code: provider_code.into(),
            provider_pinned: false,
            candidate_provider_codes: Vec::new(),
            model: model.into(),
            cached_tee_registry_sha256: String::new(),
            nonce_b64: nonce_b64.into(),
            user_client: None,
            inbound_operation,
            operation_path: None,
            request_characteristics: Vec::new(),
            request_type,
            client_request_source: Default::default(),
            client_request_source_version: String::new(),
            client_operating_system: Default::default(),
            cache_session_key: None,
            route_scopes: Vec::new(),
            route_selection_mode: primerouter_core::relay::RouteSelectionMode::Smart,
            retry_of_request_id: None,
            reasoning_effort: None,
            reasoning_intent: None,
            service_tier: None,
            fallback_from_model: None,
            referenced_file_ids: Vec::new(),
        }
    }

    pub(crate) fn with_referenced_file_ids(mut self, referenced_file_ids: Vec<String>) -> Self {
        self.referenced_file_ids = referenced_file_ids;
        self
    }

    pub(crate) fn with_fallback_from_model(
        mut self,
        fallback_from_model: impl Into<String>,
    ) -> Self {
        self.fallback_from_model = Some(fallback_from_model.into());
        self
    }

    pub(crate) fn with_request_characteristics(
        mut self,
        request_characteristics: Vec<RequestCharacteristic>,
    ) -> Self {
        self.request_characteristics = request_characteristics;
        self
    }

    pub(crate) fn with_operation_path(mut self, operation_path: impl Into<String>) -> Self {
        self.operation_path = Some(operation_path.into());
        self
    }

    pub(crate) fn with_cache_session_key(mut self, cache_session_key: impl Into<String>) -> Self {
        self.cache_session_key = Some(cache_session_key.into());
        self
    }

    pub(crate) fn with_retry_of_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.retry_of_request_id = Some(request_id.into());
        self
    }

    pub(crate) fn with_reasoning_effort(mut self, reasoning_effort: impl Into<String>) -> Self {
        self.reasoning_effort = Some(reasoning_effort.into());
        self
    }

    pub(crate) fn with_service_tier(mut self, service_tier: impl Into<String>) -> Self {
        self.service_tier = Some(service_tier.into());
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PreparedRelayCompletionRoute {
    pub(crate) request_id: String,
    pub(crate) provider_code: String,
    pub(crate) model: String,
    pub(crate) route_token: String,
    #[serde(rename = "teeProfile")]
    pub(crate) attested_worker_tee_profile: TeeProfile,
    #[serde(default)]
    pub(crate) attested_worker_version: Option<String>,
    #[serde(default)]
    pub(crate) worker_git_commit: Option<String>,
    #[serde(default)]
    pub(crate) cpa_version: Option<String>,
    #[serde(default)]
    pub(crate) cpa_git_commit: Option<String>,
    #[serde(default)]
    pub(crate) cpa_binary_sha256: Option<String>,
    pub(crate) tee_registry_sha256: String,
    pub(crate) tee_registry_json: Option<String>,
    pub(crate) attestation_document: AttestationDocument,
    #[serde(skip)]
    pub(crate) buyer_allowed_upstream_domains:
        crate::domain::allowed_domains::BuyerAllowedDomainsResolution,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PrepareUpstreamFileUploadRequest {
    pub(crate) request_id: String,
    pub(crate) nonce_b64: String,
    pub(crate) cached_tee_registry_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) user_client: Option<crate::domain::client_instance::UserClientInstance>,
    #[serde(default)]
    pub(crate) client_request_source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) client_request_source_version: String,
    #[serde(default)]
    pub(crate) client_operating_system: primerouter_compat_contract::agent::ClientOperatingSystem,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PrepareUpstreamFileAccessRequest {
    pub(crate) request_id: String,
    pub(crate) nonce_b64: String,
    pub(crate) cached_tee_registry_sha256: String,
    pub(crate) http_method: String,
    pub(crate) content: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) user_client: Option<crate::domain::client_instance::UserClientInstance>,
    #[serde(default)]
    pub(crate) client_request_source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) client_request_source_version: String,
    #[serde(default)]
    pub(crate) client_operating_system: primerouter_compat_contract::agent::ClientOperatingSystem,
}
