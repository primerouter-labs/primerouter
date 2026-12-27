use crate::domain::completion_request::CompletionRequest;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::relay_protocol::{
    RelayCompletionChunk, RelayCompletionFrame, RelayCompletionFrameKind, RelayCompletionPayload,
    RelayCompletionPayloadPart,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use primerouter_trust::{
    ATTESTED_WORKER_USAGE_RECEIPT_SCHEMA, SealedAttestedWorkerPayload, SignedUsageReceipt, Usage,
    UsageReceiptLatencyMetrics, UsageReceiptObserved, UsageReceiptOutcome, UsageReceiptPayload,
    UsageReceiptTransport,
    crypto::{AttestedWorkerNoiseKeypair, NoiseSession},
    derive_usage_signing_public_key_b64, sign_usage_receipt_payload,
    verify_usage_receipt_signature,
};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use zeroize::Zeroize;

const COMPLETION_BODY_ENCODING_JSON: &str = "json";
const COMPLETION_BODY_ENCODING_BYTES_BASE64: &str = "bytesBase64";
const COMPLETION_BODY_ENCODING_EMPTY: &str = "empty";

#[derive(Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EnclaveAttestedWorkerConfig {
    pub attested_worker_id: String,
    pub attested_worker_noise_private_key_b64: String,
    pub attested_worker_public_key_b64: String,
    pub usage_signing_public_key_b64: String,
    pub usage_signing_key_b64: String,
}

impl fmt::Debug for EnclaveAttestedWorkerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnclaveAttestedWorkerConfig")
            .field("attested_worker_id", &self.attested_worker_id)
            .field(
                "attested_worker_noise_private_key_b64",
                &if self.attested_worker_noise_private_key_b64.is_empty() {
                    ""
                } else {
                    "[REDACTED]"
                },
            )
            .field(
                "attested_worker_public_key_b64",
                &self.attested_worker_public_key_b64,
            )
            .field(
                "usage_signing_public_key_b64",
                &self.usage_signing_public_key_b64,
            )
            .field(
                "usage_signing_key_b64",
                &if self.usage_signing_key_b64.is_empty() {
                    ""
                } else {
                    "[REDACTED]"
                },
            )
            .finish()
    }
}

impl Drop for EnclaveAttestedWorkerConfig {
    fn drop(&mut self) {
        self.attested_worker_noise_private_key_b64.zeroize();
        self.usage_signing_key_b64.zeroize();
    }
}

impl Default for EnclaveAttestedWorkerConfig {
    fn default() -> Self {
        let attested_worker_noise_keypair = AttestedWorkerNoiseKeypair::generate().ok();
        let mut usage_signing_key = [0_u8; 32];
        OsRng.fill_bytes(&mut usage_signing_key);
        let usage_signing_key_b64 = STANDARD.encode(usage_signing_key);
        usage_signing_key.zeroize();
        let usage_signing_public_key_b64 =
            match derive_usage_signing_public_key_b64(&usage_signing_key_b64) {
                Ok(public_key) => public_key,
                Err(_) => String::new(),
            };
        Self {
            attested_worker_id: "primerouter-attested-worker-1".to_string(),
            attested_worker_noise_private_key_b64: attested_worker_noise_keypair
                .as_ref()
                .map(AttestedWorkerNoiseKeypair::private_key_b64)
                .unwrap_or_default(),
            attested_worker_public_key_b64: attested_worker_noise_keypair
                .as_ref()
                .map(AttestedWorkerNoiseKeypair::public_key_b64)
                .unwrap_or_default(),
            usage_signing_public_key_b64,
            usage_signing_key_b64,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
pub enum AttestedWorkerProviderEndpoint {
    #[serde(rename = "openai.chat_completions")]
    OpenAiChatCompletions,
    #[serde(rename = "openai.completions")]
    OpenAiCompletions,

    #[serde(rename = "openai.responses")]
    OpenAiResponses,
    #[serde(rename = "openai.alpha_search")]
    OpenAiAlphaSearch,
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

    #[serde(rename = "google.generate_content")]
    GoogleGenerateContent,
    #[serde(rename = "google.stream_generate_content")]
    GoogleStreamGenerateContent,
    #[serde(rename = "google.interactions")]
    GoogleInteractions,
    #[serde(rename = "google.models")]
    GoogleModels,

    #[serde(rename = "chatgpt.codex_responses")]
    ChatGptCodexResponses,
    #[serde(rename = "chatgpt.wham_usage")]
    ChatGptWhamUsage,
    #[serde(rename = "claude.messages")]
    ClaudeMessages,
    #[serde(rename = "claude.models")]
    ClaudeModels,
    #[serde(rename = "claude.organizations")]
    ClaudeOrganizations,
    #[serde(rename = "claude.oauth_usage")]
    ClaudeOauthUsage,
    #[serde(rename = "antigravity.stream_generate_content")]
    AntigravityStreamGenerateContent,
    #[serde(rename = "antigravity.generate_content")]
    AntigravityGenerateContent,
    #[serde(rename = "antigravity.load_code_assist")]
    AntigravityLoadCodeAssist,
    #[serde(rename = "antigravity.fetch_available_models")]
    AntigravityFetchAvailableModels,
    #[serde(rename = "antigravity.retrieve_user_quota_summary")]
    AntigravityRetrieveUserQuotaSummary,
    #[serde(rename = "antigravity.fetch_user_info")]
    AntigravityFetchUserInfo,
    #[serde(rename = "antigravity.userinfo")]
    AntigravityUserInfo,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AttestedWorkerRequestCharacteristic {
    Compaction,
    ImageGeneration,
}

#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub struct ServerCompletionPolicy {
    pub instructions: Option<String>,
    pub max_output_tokens: Option<u64>,
    pub forced_tool_name: Option<String>,
    pub response_format: Option<serde_json::Value>,
    pub structured_output: Option<StructuredOutputRequirement>,
}

impl ServerCompletionPolicy {
    pub(crate) fn to_contract(
        &self,
    ) -> primerouter_compat_contract::request::ServerCompletionPolicy {
        primerouter_compat_contract::request::ServerCompletionPolicy {
            instructions: self.instructions.clone(),
            max_output_tokens: self.max_output_tokens,
            forced_tool_name: self.forced_tool_name.clone(),
            response_format: self.response_format.clone(),
            structured_output: self.structured_output.as_ref().map(|req| {
                primerouter_compat_contract::request::StructuredOutputRequirement {
                    name: req.name.clone(),
                    schema: req.schema.clone(),
                }
            }),
        }
    }
}

/// Business output requirement; supplier-specific schema/tool encoding belongs to WASM.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructuredOutputRequirement {
    pub name: String,
    pub schema: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AttestedWorkerCompletionRequest {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub public_contract_hash: String,
    #[serde(
        default,
        skip_serializing_if = "primerouter_compat_contract::agent::AgentRequestContext::is_empty"
    )]
    pub agent_context: primerouter_compat_contract::agent::AgentRequestContext,
    pub request_id: String,
    pub llm_provider_code: String,
    pub model: String,
    pub execution_route_policy: primerouter_core::relay::ExecutionRoutePolicy,
    pub reasoning_effort: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partner_llm_account_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partner_llm_account_key_type: Option<String>,
    pub inbound_operation: AttestedWorkerProviderEndpoint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_method: Option<primerouter_core::protocol::HttpMethod>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub request_characteristics: Vec<AttestedWorkerRequestCharacteristic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_json: Option<std::sync::Arc<String>>,
    /// The raw bytes of a body that is not JSON (multipart). They are held as they came, not as
    /// base64 text, so nothing decodes or copies them to look at them.
    #[serde(skip)]
    pub body_bytes: Option<bytes::Bytes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_headers: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_fingerprint: Option<RequestFingerprintContext>,
    #[serde(default, skip_serializing_if = "shared_response_history_empty")]
    pub completion_response_history:
        std::sync::Arc<Vec<AttestedWorkerCompletionResponseHistoryItem>>,
    #[serde(default, skip_serializing_if = "shared_reasoning_history_empty")]
    pub reasoning_content_by_id: std::sync::Arc<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_upstream_domains: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_byok_exact_hosts: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn shared_response_history_empty(
    value: &std::sync::Arc<Vec<AttestedWorkerCompletionResponseHistoryItem>>,
) -> bool {
    value.is_empty()
}
fn shared_reasoning_history_empty(value: &std::sync::Arc<BTreeMap<String, String>>) -> bool {
    value.is_empty()
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AttestedWorkerCompletionStartRequest {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub public_contract_hash: String,
    #[serde(
        default,
        skip_serializing_if = "primerouter_compat_contract::agent::AgentRequestContext::is_empty"
    )]
    pub agent_context: primerouter_compat_contract::agent::AgentRequestContext,
    pub request_id: String,
    pub llm_provider_code: String,
    pub model: String,
    pub execution_route_policy: primerouter_core::relay::ExecutionRoutePolicy,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reasoning_effort: String,
    pub inbound_operation: AttestedWorkerProviderEndpoint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_method: Option<primerouter_core::protocol::HttpMethod>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub request_characteristics: Vec<AttestedWorkerRequestCharacteristic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_encoding: Option<String>,
    #[serde(default)]
    pub body_length: u64,
    pub body_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_headers: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_fingerprint: Option<RequestFingerprintContext>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub completion_response_history: Vec<AttestedWorkerCompletionResponseHistoryItem>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reasoning_content_by_id: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_upstream_domains: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_byok_exact_hosts: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AttestedWorkerCompletionResponseHistoryItem {
    pub id: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_session_key: Option<String>,
    pub request_body: serde_json::Value,
    #[serde(default)]
    pub output_text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AttestedWorkerCompletionStartChunkPayload {
    pub request_id: String,
    pub chunk_index: u32,
    pub chunk_count: u32,
    pub final_chunk: bool,
    pub data_b64: String,
}

#[derive(Debug, Clone)]
pub struct EnclaveAttestedWorker {
    config: EnclaveAttestedWorkerConfig,
    attested_worker_noise_keypair: AttestedWorkerNoiseKeypair,
}

impl EnclaveAttestedWorker {
    pub fn new(config: EnclaveAttestedWorkerConfig) -> AttestedWorkerResult<Self> {
        Self::try_new(config)
    }

    pub fn try_new(config: EnclaveAttestedWorkerConfig) -> AttestedWorkerResult<Self> {
        let attested_worker_noise_keypair = AttestedWorkerNoiseKeypair::from_base64_parts(
            &config.attested_worker_noise_private_key_b64,
            &config.attested_worker_public_key_b64,
        )
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::WorkerNoiseKeypairInitializationFailed,
                "initialize worker Noise keypair",
                error,
            )
        })?;
        let derived_usage_public_key_b64 = derive_usage_signing_public_key_b64(
            &config.usage_signing_key_b64,
        )
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::UsageSigningPublicKeyDerivationFailed,
                "derive usage signing public key",
                error,
            )
        })?;
        if config.usage_signing_public_key_b64 != derived_usage_public_key_b64 {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::UsageSigningPublicKeyMismatch,
                "initialize enclave worker",
                "usage signing public key does not match usage signing key",
            ));
        }

        Ok(Self {
            config,
            attested_worker_noise_keypair,
        })
    }

    pub fn attested_worker_id(&self) -> &str {
        &self.config.attested_worker_id
    }

    pub fn attested_worker_public_key_b64(&self) -> &str {
        &self.config.attested_worker_public_key_b64
    }

    pub(crate) fn sign_cpa_attestation(
        &self,
        nonce_b64: &str,
        cpa_binary_sha256: String,
        cpa_git_commit: String,
        cpa_version: String,
        issued_at_unix: u64,
    ) -> AttestedWorkerResult<primerouter_trust::SignedCpaAttestation> {
        let payload = primerouter_trust::CpaAttestationPayload {
            schema: primerouter_trust::CPA_ATTESTATION_SCHEMA.to_string(),
            nonce_b64: nonce_b64.to_string(),
            usage_signing_public_key_b64: self.config.usage_signing_public_key_b64.clone(),
            cpa_binary_sha256,
            cpa_git_commit,
            cpa_version,
            issued_at_unix,
        };
        primerouter_trust::sign_cpa_attestation(payload, &self.config.usage_signing_key_b64)
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::WorkerAttestationSerializationFailed,
                    "sign CPA sidecar attestation",
                    error,
                )
            })
    }

    pub(crate) fn sign_moderation_receipt(
        &self,
        payload: &serde_json::Value,
    ) -> AttestedWorkerResult<primerouter_trust::SignedModerationReceipt> {
        primerouter_trust::sign_moderation_receipt(payload, &self.config.usage_signing_key_b64)
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::UsageReceiptSigningFailed,
                    "sign moderation receipt",
                    error,
                )
            })
    }

    pub fn usage_signing_public_key_b64(&self) -> &str {
        &self.config.usage_signing_public_key_b64
    }

    pub(crate) fn open_completion_start(
        &self,
        frame: &RelayCompletionFrame,
    ) -> AttestedWorkerResult<(String, NoiseSession)> {
        self.attested_worker_noise_keypair
            .open_session(&frame.request_id, &frame.noise_handshake_b64)
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::CompletionNoiseSessionHandshakeFailed,
                    "open completion Noise session",
                    error,
                )
            })
    }

    pub(crate) fn open_realtime_start(
        &self,
        request_id: &str,
        noise_handshake_b64: &str,
    ) -> AttestedWorkerResult<(String, NoiseSession)> {
        self.attested_worker_noise_keypair
            .open_session(request_id, noise_handshake_b64)
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::RealtimeNoiseSessionHandshakeFailed,
                    "open realtime Noise session",
                    error,
                )
            })
    }

    pub(crate) fn decrypt_completion_start_frame(
        &self,
        session: &mut NoiseSession,
        start_frame: &RelayCompletionFrame,
        metadata_frame: RelayCompletionFrame,
    ) -> AttestedWorkerResult<AttestedWorkerCompletionStartRequest> {
        if metadata_frame.kind != RelayCompletionFrameKind::RequestStart {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataFrameKindInvalid,
                "decrypt completion start frame",
                "completion metadata frame must be request start",
            ));
        }
        if metadata_frame.request_id != start_frame.request_id {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataFrameRequestIdMismatch,
                "decrypt completion start frame",
                "completion metadata frame requestId does not match start frame",
            ));
        }
        if metadata_frame.sequence != 1 {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataFrameSequenceInvalid,
                "decrypt completion start frame",
                "completion metadata frame sequence must be 1",
            ));
        }
        let payload = metadata_frame.payload.ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataFramePayloadMissing,
                "decrypt completion start frame",
                "completion metadata frame missing payload",
            )
        })?;
        let metadata = session
            .decrypt_attested_worker_bytes(&payload)
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::CompletionStartMetadataDecryptionFailed,
                    "decrypt completion start metadata",
                    error,
                )
            })?;
        self.parse_completion_start_metadata(start_frame, &metadata)
    }

    pub(crate) fn decrypt_completion_start_chunk_frame(
        &self,
        session: &mut NoiseSession,
        start_frame: &RelayCompletionFrame,
        metadata_frame: RelayCompletionFrame,
    ) -> AttestedWorkerResult<AttestedWorkerCompletionStartChunkPayload> {
        if metadata_frame.kind != RelayCompletionFrameKind::RequestStartChunk {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataChunkFrameKindInvalid,
                "decrypt completion start chunk frame",
                "completion metadata chunk frame must be request start chunk",
            ));
        }
        if metadata_frame.request_id != start_frame.request_id {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataChunkFrameRequestIdMismatch,
                "decrypt completion start chunk frame",
                "completion metadata chunk requestId does not match start frame",
            ));
        }
        let payload = metadata_frame.payload.ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataChunkFramePayloadMissing,
                "decrypt completion start chunk frame",
                "completion metadata chunk frame missing payload",
            )
        })?;
        let chunk: AttestedWorkerCompletionStartChunkPayload = session
            .decrypt_attested_worker_json(&payload)
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::CompletionStartChunkDecryptionFailed,
                    "decrypt completion start chunk",
                    error,
                )
            })?;
        if chunk.request_id != start_frame.request_id {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataChunkPayloadRequestIdMismatch,
                "decrypt completion start chunk frame",
                "completion metadata chunk payload requestId does not match start frame",
            ));
        }
        Ok(chunk)
    }

    pub(crate) fn parse_completion_start_metadata(
        &self,
        start_frame: &RelayCompletionFrame,
        metadata: &[u8],
    ) -> AttestedWorkerResult<AttestedWorkerCompletionStartRequest> {
        let mut start: AttestedWorkerCompletionStartRequest = serde_json::from_slice(metadata)
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::CompletionStartMetadataJsonInvalid,
                    "parse completion start metadata JSON",
                    error,
                )
            })?;
        if start.request_id != start_frame.request_id {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataRequestIdMismatch,
                "parse completion start metadata",
                "completion metadata requestId does not match start frame",
            ));
        }
        if start.model != start_frame.model {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionMetadataModelMismatch,
                "parse completion start metadata",
                "completion metadata model does not match start frame",
            ));
        }
        let reasoning_effort = start_frame.reasoning_effort.trim();
        if reasoning_effort.is_empty()
            && start.inbound_operation != AttestedWorkerProviderEndpoint::OpenAiFiles
        {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionReasoningEffortMissing,
                "parse completion start metadata",
                "Relay completion start frame did not contain a resolved reasoning effort",
            ));
        }
        start.request_fingerprint =
            RequestFingerprintContext::parse(&start_frame.request_fingerprint_context_json);
        Ok(start)
    }

    pub(crate) fn completion_start_into_request(
        &self,
        start: AttestedWorkerCompletionStartRequest,
        body: Vec<u8>,
    ) -> AttestedWorkerResult<CompletionRequest> {
        if body.len() as u64 != start.body_length {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionBodyLengthMismatch,
                "assemble completion request",
                "completion body length does not match metadata",
            ));
        }
        if sha256_hex(&body) != start.body_sha256 {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionBodyDigestMismatch,
                "assemble completion request",
                "completion body sha256 does not match metadata",
            ));
        }
        let body_encoding = start
            .body_encoding
            .as_deref()
            .unwrap_or(COMPLETION_BODY_ENCODING_EMPTY);
        let ordinary_completion = matches!(
            start.inbound_operation,
            AttestedWorkerProviderEndpoint::OpenAiChatCompletions
                | AttestedWorkerProviderEndpoint::OpenAiResponses
                | AttestedWorkerProviderEndpoint::ClaudeMessages
        );
        if ordinary_completion && body_encoding != COMPLETION_BODY_ENCODING_JSON {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionIngressJsonRequired,
                "assemble completion request",
                "ordinary completion body encoding must be json",
            ));
        }
        let (body_json, body_bytes) = match body_encoding {
            COMPLETION_BODY_ENCODING_JSON => (
                Some(String::from_utf8(body).map_err(|error| {
                    AttestedWorkerError::runtime(
                        AttestedWorkerRuntimeStatus::CompletionRequestBodyUtf8Invalid,
                        "decode completion JSON request body",
                        error,
                    )
                })?),
                None,
            ),
            COMPLETION_BODY_ENCODING_BYTES_BASE64 => (None, Some(bytes::Bytes::from(body))),
            COMPLETION_BODY_ENCODING_EMPTY => (None, None),
            value => {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::CompletionBodyEncodingUnsupported,
                    "assemble completion request",
                    format!("unsupported completion body encoding {value}"),
                ));
            }
        };
        Ok({
            let mut request = CompletionRequest::from_source(
                crate::domain::enclave_attested_worker::AttestedWorkerCompletionRequest {
                    public_contract_hash: start.public_contract_hash,
                    agent_context: start.agent_context,
                    request_id: start.request_id,
                    llm_provider_code: start.llm_provider_code,
                    model: start.model,
                    execution_route_policy: start.execution_route_policy,
                    reasoning_effort: start.reasoning_effort,
                    channel_code: None,
                    partner_llm_account_key: None,
                    partner_llm_account_key_type: None,
                    inbound_operation: start.inbound_operation,
                    operation_path: start.operation_path,
                    http_method: start.http_method,
                    request_characteristics: start.request_characteristics,
                    body_json: body_json.map(Into::into),
                    body_bytes,
                    body_content_type: start.body_content_type,
                    upstream_headers: start.upstream_headers,
                    request_fingerprint: start.request_fingerprint,
                    completion_response_history: start.completion_response_history.into(),
                    reasoning_content_by_id: start.reasoning_content_by_id.into(),
                    allowed_upstream_domains: start.allowed_upstream_domains,
                    allow_byok_exact_hosts: start.allow_byok_exact_hosts,
                },
            );
            request.compatibility_bundle = Default::default();
            request.observed_path_mapping = None;
            request.reasoning_policy_sha256 = None;
            request.reasoning_policy_json = String::new();
            request.public_contract = primerouter_public_api::baseline_public_contract();
            request.admitted_public_request = None;
            request.client_response_stream = false;
            request.server_completion_policy = None;
            request.observed_upstream = Default::default();
            request
        })
    }

    pub fn open_sealed_attested_worker_json<T>(
        &self,
        context_id: &str,
        sealed_payload: &SealedAttestedWorkerPayload,
    ) -> AttestedWorkerResult<T>
    where
        T: DeserializeOwned,
    {
        self.attested_worker_noise_keypair
            .open_sealed_attested_worker_json(context_id, sealed_payload)
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::SealedWorkerPayloadOpenFailed,
                    "open sealed worker payload",
                    error,
                )
            })
    }

    pub(crate) fn encrypt_completion_parts(
        &self,
        request_id: impl Into<String>,
        sequence: u64,
        parts: Vec<RelayCompletionPayloadPart>,
        usage_receipt_json: Option<String>,
        directory_mapping: Option<primerouter_compat_contract::agent::DirectoryMappingDescriptor>,
        session: &mut NoiseSession,
    ) -> AttestedWorkerResult<RelayCompletionChunk> {
        let encrypted_content = session
            .encrypt_attested_worker_json(&RelayCompletionPayload {
                parts,
                directory_mapping,
                directory_mapping_version:
                    primerouter_compat_contract::agent::AGENT_DIRECTORY_MAPPING_VERSION,
            })
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::CompletionPartsEncryptionFailed,
                    "encrypt completion response parts",
                    error,
                )
            })?;
        Ok(RelayCompletionChunk {
            request_id: request_id.into(),
            sequence,
            noise_handshake_b64: String::new(),
            payload: Some(encrypted_content),
            usage_receipt_json,
            account_failure: None,
            terminal_failure: None,
        })
    }

    pub(crate) fn sign_connection_test_receipt_json(
        &self,
        mut payload: serde_json::Value,
    ) -> AttestedWorkerResult<String> {
        payload["schema"] = serde_json::json!("primerouter.connection_test_receipt.v1");
        payload["attestedWorkerId"] = serde_json::json!(self.config.attested_worker_id);
        payload["usageSigningPublicKeyB64"] =
            serde_json::json!(self.config.usage_signing_public_key_b64);
        let signature = primerouter_trust::sign_connection_test_payload(
            &payload,
            &self.config.usage_signing_key_b64,
        )
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::UsageReceiptSigningFailed,
                "sign connection test receipt",
                error,
            )
        })?;
        Ok(serde_json::json!({"payload": payload, "signatureB64": signature}).to_string())
    }

    pub(crate) fn sign_completion_usage_receipt_json(
        &self,
        request: &CompletionRequest,
        usage: Usage,
        issued_at_unix: u64,
        latency: Option<UsageReceiptLatencyMetrics>,
        transport: Option<UsageReceiptTransport>,
        verified_tier: Option<String>,
        service_tier: Option<String>,
        speed: Option<String>,
        outcome: UsageReceiptOutcome,
        upstream_response_model: Option<String>,
        cpa_binary_sha256: Option<String>,
    ) -> AttestedWorkerResult<String> {
        serde_json::to_string(&self.sign_usage_receipt(
            request,
            usage,
            issued_at_unix,
            latency,
            transport,
            verified_tier,
            service_tier,
            speed,
            outcome,
            upstream_response_model,
            cpa_binary_sha256,
        )?)
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::UsageReceiptJsonSerializationFailed,
                "serialize signed usage receipt JSON",
                error,
            )
        })
    }

    fn sign_usage_receipt(
        &self,
        request: &CompletionRequest,
        usage: Usage,
        issued_at_unix: u64,
        latency: Option<UsageReceiptLatencyMetrics>,
        transport: Option<UsageReceiptTransport>,
        verified_tier: Option<String>,
        service_tier: Option<String>,
        speed: Option<String>,
        outcome: UsageReceiptOutcome,
        upstream_response_model: Option<String>,
        cpa_binary_sha256: Option<String>,
    ) -> AttestedWorkerResult<SignedUsageReceipt> {
        let verified_tier = verified_tier
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::UsageReceiptSigningFailed,
                    "sign usage receipt",
                    "verified account tier is required for a usage receipt",
                )
            })?;
        let usage = crate::domain::usage_receipt::receipt_usage(usage);
        let usage_format = usage.usage_format().to_string();
        let executed_operation = request.upstream_operation().ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::UsageExecutedOperationMissing,
                "sign usage receipt",
                "Worker did not resolve an upstream operation",
            )
        })?;
        let executed_operation = serde_json::to_value(executed_operation)
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    crate::domain::error::AttestedWorkerRuntimeStatus::ExecutedOperationSerializationFailed,
                    "serialize executed operation",
                    error,
                )
            })?
            .as_str()
            .ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    crate::domain::error::AttestedWorkerRuntimeStatus::ExecutedOperationSerializationFailed,
                    "serialize executed operation",
                    "operation is not a string",
                )
            })?
            .to_string();
        let runtime_policy = crate::domain::worker_runtime_policy::current()?;
        let payload = UsageReceiptPayload {
            compatibility: request
                .compatibility_bundle
                .get()
                .and_then(|bundle| bundle.1.get())
                .cloned()
                .or_else(|| {
                    request
                        .request_fingerprint
                        .as_ref()
                        .and_then(|context| context.pinned_compatibility().ok())
                        .and_then(|bundle| bundle.1.get().cloned())
                }),
            upstream: request
                .observed_upstream
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone(),
            schema: ATTESTED_WORKER_USAGE_RECEIPT_SCHEMA.to_string(),
            request_id: request.request_id().clone(),
            observed: UsageReceiptObserved {
                reasoning_policy_sha256: request.reasoning_policy_sha256.clone(),
                provider_code: request.llm_provider_code().clone(),
                model: request.model().clone(),
                upstream_response_model,
                channel_code: request
                    .channel_code()
                    .map(str::to_owned)
                    .unwrap_or_default(),
                requested_reasoning_effort: request
                    .requested_effort()
                    .map(|effort| effort.as_str().to_string()),
                effective_reasoning_effort: Some(request.reasoning_effort.clone()),
                reasoning_effort_adjustment:
                    crate::domain::completion_ingress::reasoning_effort_adjustment(request),
                verified_tier: Some(verified_tier),
                service_tier,
                speed,
                path_mapping_status: Some(request.path_mapping_status().as_str().to_string()),
                client_operating_system: Some(
                    request
                        .agent_context
                        .client_operating_system
                        .as_str()
                        .to_string(),
                ),
                worker_fingerprint_platform: Some(
                    request.observed_fingerprint_platform(transport.as_ref()),
                ),
                cwd_extraction_status: Some(
                    request
                        .agent_context
                        .cwd_extraction_status
                        .unwrap_or(primerouter_compat_contract::agent::CwdExtractionStatus::Unknown)
                        .as_str()
                        .to_string(),
                ),
            },
            usage_format,
            executed_operation,
            raw_usage_json: usage,
            outcome,
            runtime_policy_revision: runtime_policy.revision,
            runtime_policy_sha256: runtime_policy.payload_sha256.clone(),
            latency,
            transport,
            cpa_binary_sha256,
            usage_signing_public_key_b64: self.config.usage_signing_public_key_b64.clone(),
            issued_at_unix,
        };
        let signature_b64 =
            sign_usage_receipt_payload(&payload, &self.config.usage_signing_key_b64).map_err(
                |error| {
                    AttestedWorkerError::runtime(
                        AttestedWorkerRuntimeStatus::UsageReceiptSigningFailed,
                        "sign usage receipt",
                        error,
                    )
                },
            )?;
        Ok(SignedUsageReceipt {
            payload,
            signature_b64,
        })
    }
}

pub(crate) fn decrypt_completion_body_frame(
    session: &mut NoiseSession,
    frame: RelayCompletionFrame,
) -> AttestedWorkerResult<Option<Vec<u8>>> {
    match frame.kind {
        RelayCompletionFrameKind::RequestBodyChunk => {
            let payload = frame.payload.ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::CompletionBodyChunkPayloadMissing,
                    "decrypt completion body frame",
                    "completion body chunk missing payload",
                )
            })?;
            Ok(Some(
                session
                    .decrypt_attested_worker_bytes(&payload)
                    .map_err(|error| {
                        AttestedWorkerError::runtime(
                            AttestedWorkerRuntimeStatus::CompletionBodyChunkDecryptionFailed,
                            "decrypt completion request body chunk",
                            error,
                        )
                    })?,
            ))
        }
        RelayCompletionFrameKind::RequestBodyEnd => Ok(None),
        _ => Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionBodyFrameKindInvalid,
            "decrypt completion body frame",
            "unexpected completion frame kind while reading body",
        )),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn verify_usage_receipt(receipt: &SignedUsageReceipt) -> bool {
    verify_usage_receipt_signature(receipt).is_ok()
}
