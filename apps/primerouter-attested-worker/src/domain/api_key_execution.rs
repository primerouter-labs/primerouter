use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint as Operation;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ApiKeyExecutionConfig {
    pub(crate) endpoints: Vec<ApiKeyProtocolEndpoint>,
    pub(crate) default_protocol: String,
    pub(crate) models_url: Option<String>,
    pub(crate) models_auth: Option<String>,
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
    pub(crate) protocol: String,
    pub(crate) url: String,
    pub(crate) auth: String,
}

impl ApiKeyProtocolEndpoint {
    pub(crate) fn is_cpa_sidecar(&self) -> bool {
        self.auth == crate::domain::cpa::CPA_EXECUTION_AUTH_SIDECAR
            && self.url.starts_with(crate::domain::cpa::CPA_UDS_URL_PREFIX)
    }

    pub(crate) fn operation(&self) -> AttestedWorkerResult<Operation> {
        match self.protocol.as_str() {
            "chat_completions" => Ok(Operation::OpenAiChatCompletions),
            "responses" | "responses_websocket" => Ok(Operation::OpenAiResponses),
            "messages" => Ok(Operation::ClaudeMessages),
            "completions" => Ok(Operation::OpenAiCompletions),
            "images_generations" => Ok(Operation::OpenAiImagesGenerations),
            "images_edits" => Ok(Operation::OpenAiImagesEdits),
            "openai_models" => Ok(Operation::OpenAiModels),
            "claude_models" => Ok(Operation::ClaudeModels),
            _ => Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
                "select API Key protocol",
                "unsupported channel protocol",
            )),
        }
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
            if !protocols.insert(endpoint.protocol.as_str())
                || endpoint.url.is_empty()
                || (!matches!(endpoint.auth.as_str(), "bearer" | "x-api-key" | "api-key")
                    && !endpoint.is_cpa_sidecar())
            {
                return Err(invalid(
                    "channel has duplicate protocols or invalid endpoint configuration",
                ));
            }
        }
        if !matches!(
            self.default_protocol.as_str(),
            "chat_completions" | "responses" | "messages"
        ) || !protocols.contains(self.default_protocol.as_str())
        {
            return Err(invalid(
                "channel default protocol must name a configured endpoint",
            ));
        }
        match (&self.models_url, &self.models_auth) {
            (Some(url), Some(auth))
                if !url.is_empty()
                    && matches!(auth.as_str(), "bearer" | "x-api-key" | "api-key" | "none") => {}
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
            .find(|endpoint| endpoint.protocol == "responses_websocket")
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
        protocol: &str,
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
                .find(|endpoint| endpoint.protocol == "messages")
                .or_else(|| {
                    self.endpoints
                        .iter()
                        .find(|endpoint| endpoint.protocol == "responses")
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
                endpoint.protocol != "responses_websocket"
                    && endpoint.operation().ok() == Some(requested)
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
