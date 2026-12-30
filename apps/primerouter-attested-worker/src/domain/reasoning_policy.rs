use crate::domain::completion_request::CompletionRequest;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use primerouter_compat_contract::ThinkingMode;
use primerouter_core::{CanonicalReasoningEffort, protocol::operation};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum BoundReasoningEffort {
    Unspecified,
    Passthrough,
    Canonical(CanonicalReasoningEffort),
}

impl BoundReasoningEffort {
    pub(crate) const DEFAULT_WIRE: &'static str = "DEFAULT";
    pub(crate) const PASSTHROUGH_WIRE: &'static str = "PASSTHROUGH";
    pub(crate) const UNSPECIFIED_WIRE: &'static str = "UNSPECIFIED";

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case(Self::UNSPECIFIED_WIRE) {
            Some(Self::Unspecified)
        } else if trimmed.eq_ignore_ascii_case(Self::PASSTHROUGH_WIRE) {
            Some(Self::Passthrough)
        } else {
            CanonicalReasoningEffort::parse(trimmed).map(Self::Canonical)
        }
    }

    pub(crate) const fn as_lower_str(self) -> &'static str {
        match self {
            Self::Unspecified => "unspecified",
            Self::Passthrough => "passthrough",
            Self::Canonical(effort) => effort.as_str(),
        }
    }

    pub(crate) const fn canonical(self) -> Option<CanonicalReasoningEffort> {
        match self {
            Self::Canonical(effort) => Some(effort),
            Self::Unspecified | Self::Passthrough => None,
        }
    }

    pub(crate) fn canonical_from_wire(raw: &str) -> Option<CanonicalReasoningEffort> {
        Self::parse(raw).and_then(Self::canonical)
    }

    pub(crate) fn is_passthrough_wire(raw: &str) -> bool {
        raw.trim().eq_ignore_ascii_case(Self::PASSTHROUGH_WIRE)
    }

    pub(crate) fn is_passthrough_frame_effort(raw: &str) -> bool {
        let trimmed = raw.trim();
        trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case(Self::PASSTHROUGH_WIRE)
            || trimmed.eq_ignore_ascii_case(Self::DEFAULT_WIRE)
    }
}

pub(crate) fn parse_bound_thinking_mode(
    value: &serde_json::Value,
) -> AttestedWorkerResult<ThinkingMode> {
    let kind = value
        .get("type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let display = value
        .get("display")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let budget_tokens = value
        .get("budget_tokens")
        .and_then(serde_json::Value::as_u64);
    match kind.as_str() {
        "disabled" => Ok(ThinkingMode::Disabled),
        "adaptive" => Ok(ThinkingMode::Adaptive { display }),
        "enabled" => Ok(ThinkingMode::Enabled {
            budget_tokens,
            display,
        }),
        "between_tools" => Ok(ThinkingMode::BetweenTools { display }),
        _ => Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionReasoningEffortMismatch,
            "parse bound thinking mode",
            format!("unsupported bound thinking mode {kind:?}"),
        )),
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub(crate) enum ReasoningPolicyProtocol {
    #[serde(rename = "OPENAI")]
    OpenAi,
    #[serde(rename = "CLAUDE")]
    Claude,
    #[serde(rename = "GOOGLE")]
    Google,
    #[serde(rename = "ANTIGRAVITY")]
    Antigravity,
    #[serde(rename = "PASSTHROUGH", alias = "passthrough")]
    Passthrough,
    #[serde(rename = "CUSTOM", alias = "custom")]
    Custom,
}

#[derive(Debug, Clone, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReasoningPolicy {
    schema_version: u32,
    pub source_protocol: ReasoningPolicyProtocol,
    pub target_protocol: ReasoningPolicyProtocol,
    target_operation: Option<String>,
    pub provider_code: String,
    pub model: String,
    request_intent: Option<primerouter_core::relay::RequestReasoningIntent>,
    pub api_key_route: bool,
    pub preserve_native_request: bool,
    bound_effort: Option<String>,
    pub bound_adjustment: Option<String>,
    pub bound_reasoning_disabled: Option<bool>,
    pub bound_thinking: Option<serde_json::Value>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub reasoning_mode: Option<String>,
    #[serde(default)]
    target_policies_by_channel: BTreeMap<String, ReasoningPolicy>,
}

impl ReasoningPolicy {
    pub fn is_passthrough(&self) -> bool {
        self.mode
            .as_deref()
            .is_some_and(BoundReasoningEffort::is_passthrough_wire)
            || self
                .reasoning_mode
                .as_deref()
                .is_some_and(BoundReasoningEffort::is_passthrough_wire)
            || self
                .bound_effort
                .as_deref()
                .is_some_and(BoundReasoningEffort::is_passthrough_wire)
            || self
                .bound_adjustment
                .as_deref()
                .is_some_and(BoundReasoningEffort::is_passthrough_wire)
            || self.target_protocol == ReasoningPolicyProtocol::Passthrough
    }

    pub fn parse(input: &str) -> Result<Self, String> {
        let policy: Self = serde_json::from_str(input).map_err(|e| e.to_string())?;
        policy.validate_snapshot()?;
        for (channel, target) in &policy.target_policies_by_channel {
            if channel.is_empty()
                || !target.target_policies_by_channel.is_empty()
                || target.schema_version != policy.schema_version
                || target.provider_code != policy.provider_code
                || target.model != policy.model
                || target.source_protocol != policy.source_protocol
                || target.request_intent != policy.request_intent
            {
                return Err("invalid frozen channel reasoning target".to_string());
            }
            target.validate_snapshot()?;
        }
        Ok(policy)
    }

    fn validate_snapshot(&self) -> Result<(), String> {
        let passthrough = self.is_passthrough();
        let target_protocol_ok = matches!(
            self.target_protocol,
            ReasoningPolicyProtocol::OpenAi
                | ReasoningPolicyProtocol::Claude
                | ReasoningPolicyProtocol::Google
                | ReasoningPolicyProtocol::Antigravity
        ) || (passthrough
            && matches!(
                self.target_protocol,
                ReasoningPolicyProtocol::Passthrough | ReasoningPolicyProtocol::Custom
            ));
        let bound_effort_ok = if passthrough {
            self.bound_effort
                .as_ref()
                .is_none_or(|value| value.len() <= 32)
        } else {
            self.bound_effort
                .as_ref()
                .is_some_and(|value| !value.is_empty() && value.len() <= 32)
        };
        let preserve_native_ok = passthrough
            || self.preserve_native_request
                == (self.api_key_route && self.request_intent.as_ref().is_some_and(|intent| {
                    self.target_operation.as_deref().map(
                        primerouter_core::relay::RequestReasoningIntent::canonical_source_operation,
                    ) == Some(intent.source_operation.as_str())
                }));
        if self.schema_version != 1
            || !matches!(
                self.source_protocol,
                ReasoningPolicyProtocol::OpenAi | ReasoningPolicyProtocol::Claude
            )
            || !target_protocol_ok
            || self.provider_code.is_empty()
            || self.model.is_empty()
            || !bound_effort_ok
            || self
                .bound_thinking
                .as_ref()
                .is_some_and(|value| !value.is_object())
            || (!passthrough && self.api_key_route && self.request_intent.is_none())
            || self
                .request_intent
                .as_ref()
                .is_some_and(|intent| intent.schema_version != 1)
            || !preserve_native_ok
        {
            return Err("invalid reasoning execution binding".to_string());
        }
        Ok(())
    }

    pub fn for_source(&self, source_key: &str, channel_code: &str) -> Result<&Self, String> {
        if self.target_policies_by_channel.is_empty() && self.is_passthrough() {
            return Ok(self);
        }
        if source_key.split_once('/').map(|(channel, _)| channel) != Some(channel_code) {
            return Err(
                "selected reasoning source differs from the credential channel".to_string(),
            );
        }
        self.target_policies_by_channel
            .get(source_key)
            .ok_or_else(|| "Relay-selected source has no frozen reasoning target".to_string())
    }

    pub fn validate_credential(
        &self,
        credential: &crate::domain::credential::StoredPartnerCredential,
        operation: crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint,
    ) -> Result<(), String> {
        self.validate_authentication(credential)?;
        self.validate_target(operation)
    }

    pub fn validate_websocket_credential(
        &self,
        credential: &crate::domain::credential::StoredPartnerCredential,
    ) -> Result<(), String> {
        self.validate_authentication(credential)?;
        self.validate_websocket_target()
    }

    fn validate_authentication(
        &self,
        credential: &crate::domain::credential::StoredPartnerCredential,
    ) -> Result<(), String> {
        if self.provider_code != credential.llm_provider_code
            || self.api_key_route
                != (credential.auth_mode == primerouter_trust::PartnerCredentialAuthMode::ApiKey)
        {
            return Err("frozen reasoning target differs from the actual credential".to_string());
        }
        Ok(())
    }

    pub fn bound_effort(&self) -> &str {
        if let Some(effort) = self.bound_effort.as_deref().filter(|v| !v.is_empty()) {
            return effort;
        }
        if self.is_passthrough() {
            return BoundReasoningEffort::Passthrough.as_lower_str();
        }
        self.bound_effort
            .as_deref()
            .expect("validated bound effort")
    }

    pub fn validate_original_intent(
        &self,
        actual: &primerouter_core::relay::RequestReasoningIntent,
    ) -> Result<(), String> {
        if let Some(expected) = self.request_intent.as_ref() {
            let mut projected = actual.clone();
            // A route created without a bound output limit has no new selector
            // to compare. A supplied limit still requires an exact match.
            if !expected.parameters.contains_key("/max_completion_tokens")
                && !expected.parameters.contains_key("/max_tokens")
            {
                projected.parameters.remove("/max_completion_tokens");
                projected.parameters.remove("/max_tokens");
            }
            if *expected != projected {
                return Err(
                    "decrypted original reasoning parameters differ from the route binding".into(),
                );
            }
        }
        Ok(())
    }

    /// Relay already chose the execution value. Compare only the original
    /// selector; model capabilities and combination rules remain in Relay.
    pub fn resolve(&self, requested: Option<CanonicalReasoningEffort>) -> Result<String, String> {
        if !self.target_policies_by_channel.is_empty() {
            return Err("a selected channel target is required for execution".to_string());
        }
        if self.is_passthrough() {
            return Ok(self.bound_effort().to_string());
        }
        if let Some(intent) = self.request_intent.as_ref() {
            let value = match intent.source_operation.as_str() {
                operation::CLAUDE_MESSAGES => intent.parameters.get("/output_config/effort"),
                operation::OPENAI_CHAT_COMPLETIONS => intent
                    .parameters
                    .get("/reasoning_effort")
                    .or_else(|| intent.parameters.get("/reasoning/effort")),
                _ => intent.parameters.get("/reasoning/effort"),
            };
            let expected = value
                .filter(|value| !value.is_null())
                .and_then(serde_json::Value::as_str)
                .and_then(CanonicalReasoningEffort::parse);
            if expected != requested {
                return Err("original effort differs from the Relay execution binding".to_string());
            }
        }
        Ok(self.bound_effort().to_string())
    }

    pub fn validate_websocket_target(&self) -> Result<(), String> {
        if self.target_protocol != ReasoningPolicyProtocol::OpenAi
            || self.target_operation.as_deref() != Some(operation::OPENAI_RESPONSES_WEBSOCKET)
        {
            return Err("WebSocket operation differs from the frozen reasoning target".to_string());
        }
        Ok(())
    }

    pub fn validate_target(
        &self,
        operation: crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint,
    ) -> Result<(), String> {
        if self.is_passthrough()
            && matches!(
                self.target_protocol,
                ReasoningPolicyProtocol::Passthrough | ReasoningPolicyProtocol::Custom
            )
        {
            return Ok(());
        }
        use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
        let protocol_matches = match operation {
            AttestedWorkerProviderEndpoint::ClaudeMessages => {
                self.target_protocol == ReasoningPolicyProtocol::Claude
            }
            AttestedWorkerProviderEndpoint::AntigravityStreamGenerateContent
            | AttestedWorkerProviderEndpoint::AntigravityGenerateContent
            | AttestedWorkerProviderEndpoint::GoogleGenerateContent
            | AttestedWorkerProviderEndpoint::GoogleStreamGenerateContent
            | AttestedWorkerProviderEndpoint::GoogleInteractions
            | AttestedWorkerProviderEndpoint::GoogleModels => matches!(
                self.target_protocol,
                ReasoningPolicyProtocol::Antigravity
                    | ReasoningPolicyProtocol::Google
                    | ReasoningPolicyProtocol::OpenAi
            ),
            _ => self.target_protocol == ReasoningPolicyProtocol::OpenAi,
        };
        let public_operation = if operation == AttestedWorkerProviderEndpoint::ChatGptCodexResponses
        {
            AttestedWorkerProviderEndpoint::OpenAiResponses
        } else {
            operation
        };
        if !protocol_matches
            || self.target_operation.as_deref().is_some_and(|target| {
                let payload_operation = match target {
                    operation::CHATGPT_CODEX_RESPONSES => operation::OPENAI_RESPONSES,
                    target => target,
                };
                payload_operation != public_operation.wire_name()
            })
        {
            return Err(
                "upstream protocol or operation differs from the frozen reasoning policy"
                    .to_string(),
            );
        }
        Ok(())
    }
}

/// Apply the branch chosen by Relay to the actual credential, without selecting
/// another account or changing the immutable source intent / snapshot bytes.
pub(crate) fn bind_completion_attempt(
    request: &mut CompletionRequest,
    credential: &crate::domain::credential::StoredPartnerCredential,
    operation: crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint,
) -> crate::domain::error::AttestedWorkerResult<()> {
    if request.parsed_reasoning_policy.is_none() && request.reasoning_policy_json.is_empty() {
        return Ok(());
    }
    let invalid = |message| {
        crate::domain::error::AttestedWorkerError::runtime_message(
            crate::domain::error::AttestedWorkerRuntimeStatus::CompletionReasoningEffortMismatch,
            "bind selected channel reasoning target",
            message,
        )
    };
    if request.parsed_reasoning_policy.is_none() {
        request.parsed_reasoning_policy =
            Some(ReasoningPolicy::parse(&request.reasoning_policy_json).map_err(invalid)?);
    }
    let original = crate::domain::completion_ingress::original_completion_intent(request)?;
    let resolved_effort = {
        let snapshot = request
            .parsed_reasoning_policy
            .as_ref()
            .expect("parsed reasoning policy");
        let target = snapshot
            .for_source(
                &request.selected_reasoning_source_key,
                &credential.channel_code,
            )
            .map_err(invalid)?;
        target
            .validate_credential(credential, operation)
            .map_err(invalid)?;
        if target.model != request.model().as_str() {
            return Err(invalid(
                "selected reasoning target model differs from the request".to_string(),
            ));
        }
        target
            .validate_original_intent(&original.reasoning)
            .map_err(invalid)?;
        target
            .resolve(original.effort)
            .map_err(invalid)?
            .to_ascii_lowercase()
    };
    request.reasoning_effort = resolved_effort;
    Ok(())
}

impl CompletionRequest {
    pub(crate) fn reasoning_policy_snapshot(
        &self,
    ) -> Result<Option<Cow<'_, ReasoningPolicy>>, String> {
        if let Some(policy) = self.parsed_reasoning_policy.as_ref() {
            return Ok(Some(Cow::Borrowed(policy)));
        }
        if self.reasoning_policy_json.is_empty() {
            return Ok(None);
        }
        ReasoningPolicy::parse(&self.reasoning_policy_json)
            .map(Cow::Owned)
            .map(Some)
    }

    pub(crate) fn bound_thinking(
        &self,
    ) -> crate::domain::error::AttestedWorkerResult<Option<serde_json::Value>> {
        let invalid = |message| {
            crate::domain::error::AttestedWorkerError::runtime_message(
                crate::domain::error::AttestedWorkerRuntimeStatus::CompletionReasoningEffortMismatch,
                "read selected reasoning parameters",
                message,
            )
        };
        let Some(policy) = self.reasoning_policy_snapshot().map_err(invalid)? else {
            return Ok(None);
        };
        let channel = self
            .channel_code()
            .ok_or_else(|| invalid("actual attempt channel is missing".to_string()))?;
        Ok(policy
            .for_source(&self.selected_reasoning_source_key, channel)
            .map_err(invalid)?
            .bound_thinking
            .clone())
    }

    pub(crate) fn bound_reasoning_disabled(
        &self,
    ) -> crate::domain::error::AttestedWorkerResult<Option<bool>> {
        let invalid = |message| {
            crate::domain::error::AttestedWorkerError::runtime_message(
                crate::domain::error::AttestedWorkerRuntimeStatus::CompletionReasoningEffortMismatch,
                "read selected reasoning disable control",
                message,
            )
        };
        let Some(snapshot) = self.reasoning_policy_snapshot().map_err(invalid)? else {
            return Ok(None);
        };
        let channel = self
            .channel_code()
            .ok_or_else(|| invalid("actual attempt channel is missing".to_string()))?;
        Ok(snapshot
            .for_source(&self.selected_reasoning_source_key, channel)
            .map_err(invalid)?
            .bound_reasoning_disabled)
    }
}
