use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint as Operation;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
pub(crate) enum ModelCapabilityEndpoint {
    #[serde(rename = "chat.completions")]
    ChatCompletions,
    #[serde(rename = "completions")]
    Completions,
    #[serde(rename = "responses")]
    Responses,
    #[serde(rename = "responses.websocket")]
    ResponsesWebsocket,
    #[serde(rename = "messages")]
    Messages,
    #[serde(rename = "images.generations")]
    ImagesGenerations,
    #[serde(rename = "images.edits")]
    ImagesEdits,
    #[serde(rename = "images.variations")]
    ImagesVariations,
    #[serde(rename = "images.partial")]
    ImagesPartial,
    #[serde(rename = "embeddings")]
    Embeddings,
    #[serde(rename = "audio")]
    Audio,
    #[serde(rename = "audio.speech")]
    AudioSpeech,
    #[serde(rename = "audio.transcriptions")]
    AudioTranscriptions,
    #[serde(rename = "audio.translations")]
    AudioTranslations,
    #[serde(rename = "files")]
    Files,
    #[serde(rename = "models")]
    Models,
    #[serde(rename = "generateContent")]
    GenerateContent,
    #[serde(rename = "streamGenerateContent")]
    StreamGenerateContent,
    #[serde(rename = "generate_content")]
    AntigravityGenerateContent,
    #[serde(rename = "stream_generate_content")]
    AntigravityStreamGenerateContent,
    #[serde(rename = "interactions")]
    Interactions,
}

impl ModelCapabilityEndpoint {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ChatCompletions => "chat.completions",
            Self::Completions => "completions",
            Self::Responses => "responses",
            Self::ResponsesWebsocket => "responses.websocket",
            Self::Messages => "messages",
            Self::ImagesGenerations => "images.generations",
            Self::ImagesEdits => "images.edits",
            Self::ImagesVariations => "images.variations",
            Self::ImagesPartial => "images.partial",
            Self::Embeddings => "embeddings",
            Self::Audio => "audio",
            Self::AudioSpeech => "audio.speech",
            Self::AudioTranscriptions => "audio.transcriptions",
            Self::AudioTranslations => "audio.translations",
            Self::Files => "files",
            Self::Models => "models",
            Self::GenerateContent => "generateContent",
            Self::StreamGenerateContent => "streamGenerateContent",
            Self::AntigravityGenerateContent => "generate_content",
            Self::AntigravityStreamGenerateContent => "stream_generate_content",
            Self::Interactions => "interactions",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd, Hash)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ApiKeyProtocol {
    ChatCompletions,
    Responses,
    ResponsesWebsocket,
    Messages,
    Completions,
    ImagesGenerations,
    ImagesEdits,
    AudioSpeech,
    AudioTranscriptions,
    AudioTranslations,
    OpenaiFiles,
    OpenaiModels,
    ClaudeModels,
    GoogleGenerateContent,
    GoogleStreamGenerateContent,
    GoogleInteractions,
    GoogleModels,
}

impl ApiKeyProtocol {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ChatCompletions => "chat_completions",
            Self::Responses => "responses",
            Self::ResponsesWebsocket => "responses_websocket",
            Self::Messages => "messages",
            Self::Completions => "completions",
            Self::ImagesGenerations => "images_generations",
            Self::ImagesEdits => "images_edits",
            Self::AudioSpeech => "audio_speech",
            Self::AudioTranscriptions => "audio_transcriptions",
            Self::AudioTranslations => "audio_translations",
            Self::OpenaiFiles => "openai_files",
            Self::OpenaiModels => "openai_models",
            Self::ClaudeModels => "claude_models",
            Self::GoogleGenerateContent => "google_generate_content",
            Self::GoogleStreamGenerateContent => "google_stream_generate_content",
            Self::GoogleInteractions => "google_interactions",
            Self::GoogleModels => "google_models",
        }
    }

    pub(crate) const fn is_default_candidate(self) -> bool {
        matches!(
            self,
            Self::ChatCompletions
                | Self::Responses
                | Self::Messages
                | Self::GoogleGenerateContent
                | Self::GoogleStreamGenerateContent
                | Self::GoogleInteractions
        )
    }

    pub(crate) const fn is_models(self) -> bool {
        matches!(
            self,
            Self::OpenaiModels | Self::ClaudeModels | Self::GoogleModels
        )
    }

    pub(crate) const fn is_separate_operation(self) -> bool {
        matches!(
            self,
            Self::ImagesGenerations
                | Self::ImagesEdits
                | Self::AudioSpeech
                | Self::AudioTranscriptions
                | Self::AudioTranslations
                | Self::OpenaiFiles
                | Self::OpenaiModels
                | Self::ClaudeModels
                | Self::GoogleGenerateContent
                | Self::GoogleStreamGenerateContent
                | Self::GoogleInteractions
                | Self::GoogleModels
        )
    }

    pub(crate) const fn capability_endpoint(self) -> ModelCapabilityEndpoint {
        match self {
            Self::ChatCompletions => ModelCapabilityEndpoint::ChatCompletions,
            Self::ResponsesWebsocket => ModelCapabilityEndpoint::ResponsesWebsocket,
            Self::OpenaiModels | Self::ClaudeModels | Self::GoogleModels => {
                ModelCapabilityEndpoint::Models
            }
            Self::ImagesGenerations => ModelCapabilityEndpoint::ImagesGenerations,
            Self::ImagesEdits => ModelCapabilityEndpoint::ImagesEdits,
            Self::AudioSpeech => ModelCapabilityEndpoint::AudioSpeech,
            Self::AudioTranscriptions => ModelCapabilityEndpoint::AudioTranscriptions,
            Self::AudioTranslations => ModelCapabilityEndpoint::AudioTranslations,
            Self::OpenaiFiles => ModelCapabilityEndpoint::Files,
            Self::GoogleGenerateContent => ModelCapabilityEndpoint::GenerateContent,
            Self::GoogleStreamGenerateContent => ModelCapabilityEndpoint::StreamGenerateContent,
            Self::GoogleInteractions => ModelCapabilityEndpoint::Interactions,
            Self::Responses => ModelCapabilityEndpoint::Responses,
            Self::Messages => ModelCapabilityEndpoint::Messages,
            Self::Completions => ModelCapabilityEndpoint::Completions,
        }
    }

    pub(crate) const fn operation(self) -> Operation {
        match self {
            Self::ChatCompletions => Operation::OpenAiChatCompletions,
            Self::Responses | Self::ResponsesWebsocket => Operation::OpenAiResponses,
            Self::Messages => Operation::ClaudeMessages,
            Self::Completions => Operation::OpenAiCompletions,
            Self::ImagesGenerations => Operation::OpenAiImagesGenerations,
            Self::ImagesEdits => Operation::OpenAiImagesEdits,
            Self::AudioSpeech => Operation::OpenAiAudioSpeech,
            Self::AudioTranscriptions => Operation::OpenAiAudioTranscriptions,
            Self::AudioTranslations => Operation::OpenAiAudioTranslations,
            Self::OpenaiFiles => Operation::OpenAiFiles,
            Self::OpenaiModels => Operation::OpenAiModels,
            Self::ClaudeModels => Operation::ClaudeModels,
            Self::GoogleGenerateContent => Operation::GoogleGenerateContent,
            Self::GoogleStreamGenerateContent => Operation::GoogleStreamGenerateContent,
            Self::GoogleInteractions => Operation::GoogleInteractions,
            Self::GoogleModels => Operation::GoogleModels,
        }
    }
}

impl fmt::Display for ApiKeyProtocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq, Hash)]
pub(crate) enum ApiKeyEndpointAuth {
    #[serde(rename = "bearer")]
    Bearer,
    #[serde(rename = "x-api-key")]
    XApiKey,
    #[serde(rename = "x-goog-api-key")]
    XGoogApiKey,
    #[serde(rename = "api-key")]
    ApiKey,
    #[serde(rename = "none")]
    None,
    #[serde(rename = "cpa_sidecar")]
    CpaSidecar,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ApiKeyExecutionConfig {
    pub(crate) endpoints: Vec<ApiKeyProtocolEndpoint>,
    pub(crate) default_protocol: ApiKeyProtocol,
    pub(crate) models_url: Option<String>,
    pub(crate) models_auth: Option<ApiKeyEndpointAuth>,
    pub(crate) configured_models: Vec<String>,
    #[serde(default)]
    pub(crate) allow_insecure_http: bool,
    #[serde(default)]
    pub(crate) custom_endpoint: bool,
    #[serde(default)]
    pub(crate) auto_discover_models: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ApiKeyProtocolEndpoint {
    pub(crate) protocol: ApiKeyProtocol,
    pub(crate) url: String,
    pub(crate) auth: ApiKeyEndpointAuth,
}

impl ApiKeyProtocolEndpoint {
    pub(crate) fn is_cpa_sidecar(&self) -> bool {
        self.auth == ApiKeyEndpointAuth::CpaSidecar
            && self.url.starts_with(crate::domain::cpa::CPA_UDS_URL_PREFIX)
    }

    pub(crate) fn operation(&self) -> AttestedWorkerResult<Operation> {
        Ok(self.protocol.operation())
    }
}

impl ApiKeyExecutionConfig {
    pub(crate) fn validate(&self) -> AttestedWorkerResult<()> {
        let invalid = |message| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                "validate API Key execution configuration",
                message,
            )
        };
        if self.endpoints.is_empty() {
            return Err(invalid("channel requires protocol endpoints"));
        }
        let mut protocols = std::collections::BTreeSet::new();
        for endpoint in &self.endpoints {
            endpoint.operation()?;
            let valid_auth = matches!(
                endpoint.auth,
                ApiKeyEndpointAuth::Bearer
                    | ApiKeyEndpointAuth::XApiKey
                    | ApiKeyEndpointAuth::XGoogApiKey
                    | ApiKeyEndpointAuth::ApiKey
            ) || endpoint.is_cpa_sidecar();
            if !protocols.insert(endpoint.protocol) || endpoint.url.is_empty() || !valid_auth {
                return Err(invalid(
                    "channel has duplicate protocols or invalid endpoint configuration",
                ));
            }
        }
        if !self.default_protocol.is_default_candidate()
            || !protocols.contains(&self.default_protocol)
        {
            return Err(invalid(
                "channel default protocol must name a configured endpoint",
            ));
        }
        match (&self.models_url, self.models_auth) {
            (Some(url), Some(auth))
                if !url.is_empty()
                    && matches!(
                        auth,
                        ApiKeyEndpointAuth::Bearer
                            | ApiKeyEndpointAuth::XApiKey
                            | ApiKeyEndpointAuth::XGoogApiKey
                            | ApiKeyEndpointAuth::ApiKey
                            | ApiKeyEndpointAuth::None
                    ) => {}
            (None, None) => {}
            _ => {
                return Err(invalid(
                    "model discovery requires an explicit URL and authentication mode",
                ));
            }
        }
        if self
            .configured_models
            .iter()
            .any(|model| model.is_empty() || model.trim() != model)
        {
            return Err(invalid("channel contains an invalid configured model"));
        }
        Ok(())
    }

    pub(crate) fn default_endpoint(&self) -> AttestedWorkerResult<&ApiKeyProtocolEndpoint> {
        self.validate()?;
        self.endpoints
            .iter()
            .find(|endpoint| endpoint.protocol == self.default_protocol)
            .ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                    "select API Key default protocol",
                    "channel default protocol is not configured",
                )
            })
    }

    // This declaration means RFC 6455 HTTP Upgrade at an explicit WSS URL.
    // HTTP Responses support alone never implies WebSocket support.
    pub(crate) fn responses_websocket_endpoint(
        &self,
    ) -> AttestedWorkerResult<&ApiKeyProtocolEndpoint> {
        self.validate()?;
        self.endpoints
            .iter()
            .find(|endpoint| endpoint.protocol == ApiKeyProtocol::ResponsesWebsocket)
            .ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                    "select API Key Responses WebSocket endpoint",
                    "channel has no configured Responses WebSocket endpoint",
                )
            })
    }

    pub(crate) fn select_protocol(
        &self,
        protocol: ApiKeyProtocol,
    ) -> AttestedWorkerResult<&ApiKeyProtocolEndpoint> {
        self.validate()?;
        self.endpoints
            .iter()
            .find(|endpoint| endpoint.protocol == protocol)
            .ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                    "select API Key protocol",
                    format!("channel has no configured {protocol} endpoint"),
                )
            })
    }

    pub(crate) fn select(
        &self,
        inbound: Operation,
    ) -> AttestedWorkerResult<&ApiKeyProtocolEndpoint> {
        self.validate()?;
        let requested = inbound;
        if requested == Operation::OpenAiAlphaSearch {
            return self
                .endpoints
                .iter()
                .find(|endpoint| endpoint.protocol == ApiKeyProtocol::Messages)
                .or_else(|| {
                    self.endpoints
                        .iter()
                        .find(|endpoint| endpoint.protocol == ApiKeyProtocol::Responses)
                })
                .ok_or_else(|| {
                    AttestedWorkerError::runtime_message(
                        AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                        "select API Key protocol",
                        "channel has no search-capable endpoint for this operation",
                    )
                });
        }
        let text_request = matches!(
            requested,
            Operation::OpenAiChatCompletions
                | Operation::OpenAiResponses
                | Operation::ClaudeMessages
        );
        self.endpoints
            .iter()
            .find(|endpoint| {
                endpoint.protocol != ApiKeyProtocol::ResponsesWebsocket
                    && endpoint.protocol.operation() == requested
            })
            .or_else(|| {
                if text_request {
                    self.endpoints
                        .iter()
                        .find(|endpoint| endpoint.protocol == self.default_protocol)
                } else {
                    None
                }
            })
            .ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                    "select API Key protocol",
                    "channel has no endpoint for this operation",
                )
            })
    }
}
