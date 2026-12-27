use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use primerouter_compat_contract::WireProtocol;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub(crate) const WORKER_PROTOCOL_SCHEMA_CAPABILITIES: &[&str] = &[
    "private-configuration-wasm-v1",
    primerouter_compat_contract::CAPABILITY,
];

#[derive(Clone, Debug)]
pub(crate) struct ActiveProtocolSchemaBundle {
    pub public_contract: Arc<primerouter_public_api::PublicProtocolContract>,
    pub revision: u64,
    pub payload_sha256: String,
    pub document: Arc<ProtocolSchemaDocument>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProtocolSchemaDocument {
    pub public_contract_json: String,
    pub bundle_set_id: String,
}

impl ActiveProtocolSchemaBundle {
    pub(crate) fn compile(
        _schema_version: u32,
        revision: u64,
        payload_json: &str,
        payload_sha256: &str,
        _required_capabilities: &[String],
    ) -> AttestedWorkerResult<Self> {
        let document: ProtocolSchemaDocument = serde_json::from_str(payload_json).map_err(|e| {
            schema_error(
                AttestedWorkerRuntimeStatus::ProtocolSchemaBundleJsonInvalid,
                e.to_string(),
            )
        })?;
        let public_contract = primerouter_public_api::PublicProtocolContract::load_published(
            &document.public_contract_json,
        )
        .map_err(|e| {
            schema_error(
                AttestedWorkerRuntimeStatus::ProtocolSchemaBundleJsonInvalid,
                e,
            )
        })?;
        Ok(Self {
            public_contract,
            revision,
            payload_sha256: payload_sha256.into(),
            document: Arc::new(document),
        })
    }
}

/// Public envelope policy over a source-backed body; selectors read actual bytes.
pub(crate) fn validate_public_wire_source(
    contract: &primerouter_public_api::PublicProtocolContract,
    operation: &str,
    source: &primerouter_compat_contract::source::SourceText,
) -> AttestedWorkerResult<()> {
    let body = primerouter_public_api::RequestJson::parse_source(source).map_err(|_| {
        schema_error(
            AttestedWorkerRuntimeStatus::ProtocolSchemaRequestJsonInvalid,
            "upstream request body is not valid JSON",
        )
    })?;
    contract
        .validate_envelope_projection(operation, &body)
        .map_err(public_wire_rejection)
}

fn public_wire_rejection(
    error: primerouter_public_api::PublicRequestValidationError,
) -> AttestedWorkerError {
    let status = AttestedWorkerRuntimeStatus::ProtocolSchemaRequestJsonInvalid;
    AttestedWorkerError::runtime_cause(
        status,
        "admit final public wire request",
        primerouter_error_contract::ErrorCause::typed(error.bind(status)),
    )
}

pub(crate) struct PublicWireErrorCatalog;
impl primerouter_error_contract::ErrorCatalog for PublicWireErrorCatalog {
    const DEFINITIONS: &'static [primerouter_error_contract::ErrorDefinition] = &[];
    const REFERENCES: &'static [primerouter_error_contract::ErrorDefinition] =
        &[primerouter_error_contract::ErrorDefinition {
            status: AttestedWorkerRuntimeStatus::ProtocolSchemaRequestJsonInvalid
                .descriptor_value(),
            params: primerouter_public_api::PUBLIC_REQUEST_DIAGNOSTIC_PARAMETERS,
            source: primerouter_error_contract::ErrorSource {
                path: file!(),
                line: line!(),
            },
        }];
}
const _: &[primerouter_error_contract::ErrorDefinition] =
    <PublicWireErrorCatalog as primerouter_error_contract::ErrorCatalog>::REFERENCES;

pub(crate) fn install_initial(bundle: ActiveProtocolSchemaBundle) -> AttestedWorkerResult<()> {
    crate::domain::upstream_bundle_set::install_initial_schema(bundle)
}

pub(crate) fn activate(bundle: ActiveProtocolSchemaBundle) -> AttestedWorkerResult<bool> {
    crate::domain::upstream_bundle_set::activate_schema(bundle)
}

pub(crate) fn current() -> AttestedWorkerResult<Arc<ActiveProtocolSchemaBundle>> {
    crate::domain::upstream_bundle_set::schema()
}

pub(crate) fn ensure_active_bundle_set_consistency() -> AttestedWorkerResult<()> {
    // Pair identity and stream ordering are managed by upstream_bundle_set.
    crate::domain::upstream_bundle_set::current_pair().map(|_| ())
}

fn schema_error(
    status: AttestedWorkerRuntimeStatus,
    message: impl Into<String>,
) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(status, "load protocol schema bundle", message.into())
}

impl AttestedWorkerProviderEndpoint {
    pub(crate) fn wire_name(self) -> &'static str {
        use primerouter_core::protocol::operation;
        match self {
            Self::OpenAiChatCompletions => operation::OPENAI_CHAT_COMPLETIONS,
            Self::OpenAiCompletions => operation::OPENAI_COMPLETIONS,

            Self::OpenAiResponses => operation::OPENAI_RESPONSES,
            Self::OpenAiAlphaSearch => operation::OPENAI_ALPHA_SEARCH,
            Self::OpenAiImagesGenerations => operation::OPENAI_IMAGES_GENERATIONS,
            Self::OpenAiImagesEdits => operation::OPENAI_IMAGES_EDITS,
            Self::OpenAiAudioSpeech => operation::OPENAI_AUDIO_SPEECH,
            Self::OpenAiAudioTranscriptions => operation::OPENAI_AUDIO_TRANSCRIPTIONS,
            Self::OpenAiAudioTranslations => operation::OPENAI_AUDIO_TRANSLATIONS,
            Self::OpenAiFiles => operation::OPENAI_FILES,

            Self::OpenAiModels => operation::OPENAI_MODELS,

            Self::GoogleGenerateContent => operation::GOOGLE_GENERATE_CONTENT,
            Self::GoogleStreamGenerateContent => operation::GOOGLE_STREAM_GENERATE_CONTENT,
            Self::GoogleInteractions => operation::GOOGLE_INTERACTIONS,
            Self::GoogleModels => operation::GOOGLE_MODELS,

            Self::ChatGptCodexResponses => operation::CHATGPT_CODEX_RESPONSES,
            Self::ChatGptWhamUsage => operation::CHATGPT_WHAM_USAGE,
            Self::ClaudeMessages => operation::CLAUDE_MESSAGES,
            Self::ClaudeModels => operation::CLAUDE_MODELS,
            Self::ClaudeOrganizations => operation::CLAUDE_ORGANIZATIONS,
            Self::ClaudeOauthUsage => operation::CLAUDE_OAUTH_USAGE,
            Self::AntigravityStreamGenerateContent => {
                operation::ANTIGRAVITY_STREAM_GENERATE_CONTENT
            }
            Self::AntigravityGenerateContent => operation::ANTIGRAVITY_GENERATE_CONTENT,
            Self::AntigravityLoadCodeAssist => operation::ANTIGRAVITY_LOAD_CODE_ASSIST,
            Self::AntigravityFetchAvailableModels => operation::ANTIGRAVITY_FETCH_AVAILABLE_MODELS,
            Self::AntigravityRetrieveUserQuotaSummary => {
                operation::ANTIGRAVITY_RETRIEVE_USER_QUOTA_SUMMARY
            }
            Self::AntigravityFetchUserInfo => operation::ANTIGRAVITY_FETCH_USER_INFO,
            Self::AntigravityUserInfo => operation::ANTIGRAVITY_USERINFO,
        }
    }

    pub(crate) fn wire_protocol(self) -> Option<WireProtocol> {
        match self {
            Self::ClaudeMessages => Some(WireProtocol::AnthropicMessages),
            Self::OpenAiChatCompletions | Self::OpenAiCompletions => {
                Some(WireProtocol::OpenAiChatCompletions)
            }
            Self::OpenAiResponses | Self::ChatGptCodexResponses => {
                Some(WireProtocol::OpenAiResponses)
            }
            Self::AntigravityStreamGenerateContent | Self::AntigravityGenerateContent => {
                Some(WireProtocol::GeminiCcpa)
            }
            _ => None,
        }
    }
}
