use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use primerouter_agent_context::directory::ContextAlgorithms;
mod admission;
mod completion;
mod model;
mod raw_body;
pub(crate) use raw_body::is_model_fallback_eligible_error;
mod routing;
mod service;
mod util;

use crate::domain::client_config::ClientServiceConfig;
use crate::domain::provider_api::{
    COMPLETION_REQUEST_BODY_CHUNK_SIZE, InboundOperation,
    LocalAttestedWorkerCompletionResponseHistoryItem, LocalAttestedWorkerCompletionStartPayload,
    RelayCompletionChunk, RelayCompletionFrame, RelayCompletionFrameKind, RelayCompletionPayload,
    RelayCompletionRequestMetadata, RelayCompletionResult, RelayRequestType, RequestCharacteristic,
};
use crate::ports::provider_api::ProviderApiRelay;
use crate::ports::trust::ClientCompletionTrustVerifier;
use primerouter_trust::{crypto::prepare_client_session, new_request_id};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::time::Duration;

pub(crate) const TEXT_STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(180);
pub(crate) const IMAGE_STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(900);
pub(crate) const SSE_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(10);

pub(crate) fn normalize_service_tier(raw: Option<&str>) -> Option<String> {
    use primerouter_core::protocol::ServiceTier;
    match ServiceTier::parse(raw?)? {
        ServiceTier::Fast | ServiceTier::Priority => Some(ServiceTier::Fast.as_str().to_string()),
        ServiceTier::Ultrafast => Some(ServiceTier::Ultrafast.as_str().to_string()),
        ServiceTier::Standard => None,
    }
}

pub(crate) fn is_codex_memory_request(
    body: Option<&serde_json::Value>,
    headers: Option<&BTreeMap<String, String>>,
) -> bool {
    let check_meta = |raw: &str| {
        serde_json::from_str::<serde_json::Value>(raw)
            .ok()
            .and_then(|v| {
                v.get("request_kind")?
                    .as_str()
                    .and_then(crate::domain::provider_api::ClientRequestKind::parse)
            })
            == Some(crate::domain::provider_api::ClientRequestKind::Memory)
    };
    if let Some(raw) = headers.and_then(|h| {
        h.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("x-codex-turn-metadata"))
            .map(|(_, v)| v.as_str())
    }) && check_meta(raw)
    {
        return true;
    }
    if let Some(raw) = body
        .and_then(|v| v.get("response").filter(|r| r.is_object()).or(Some(v)))
        .and_then(|v| v.pointer("/client_metadata/x-codex-turn-metadata"))
        .and_then(serde_json::Value::as_str)
        && check_meta(raw)
    {
        return true;
    }
    false
}

pub(crate) fn resolve_effective_service_tier(
    config: &ClientServiceConfig,
    operation_path: Option<&str>,
    body: Option<&serde_json::Value>,
    headers: Option<&BTreeMap<String, String>>,
    model: &str,
) -> Option<String> {
    if operation_path == Some("/compact") || is_codex_memory_request(body, headers) {
        return None;
    }
    let request = body.map(|v| v.get("response").filter(|r| r.is_object()).unwrap_or(v));
    let field = |name: &str| request?.get(name)?.as_str();
    let preferences = config.speed_modes();
    match config
        .model_authors
        .get(model)
        .and_then(|author| primerouter_core::protocol::ProviderId::parse(author))
    {
        Some(primerouter_core::protocol::ProviderId::Anthropic) => match preferences
            .anthropic
            .as_deref()
            .or_else(|| field("speed"))
            .and_then(primerouter_core::protocol::ServiceTier::parse)
        {
            Some(primerouter_core::protocol::ServiceTier::Fast) => {
                Some(primerouter_core::protocol::ServiceTier::Fast.as_str().to_owned())
            }
            _ => None,
        },
        Some(primerouter_core::protocol::ProviderId::OpenAi) => normalize_service_tier(
            preferences
                .openai
                .as_deref()
                .or_else(|| field("service_tier")),
        ),
        _ => normalize_service_tier(field("service_tier")),
    }
}

pub(crate) use admission::public_request_error;
pub(crate) use completion::{
    RelayCompletionPayloadAccumulator, usage_receipt_error_identity, usage_receipt_from_json,
};
pub(crate) use raw_body::{
    CompletionSseEvent, RelayCompletionOpenedStream, RelayCompletionPrefetch,
    RelayCompletionRequest, direct_request_characteristics, execute_raw_body_endpoint,
    execute_relay_completion, execute_upstream_file_access, execute_upstream_file_upload,
    inbound_operation, multipart_text_field, next_completion_sse_event, open_relay_completion,
};
pub(crate) use routing::{
    admit_completion_request, completion_route_hints_with_history, expand_request_model_in_body,
    expand_request_model_in_body_tracking, expansion_reasoning_effort,
    extract_referenced_file_ids, is_background_title_request,
    prepare_alpha_search_model_and_effort_tracking, requested_reasoning_effort,
    resolve_completion_request_model_in_body, resolve_completion_request_model_in_body_tracking,
};
pub(crate) use service::{
    RelayCompletionResultWithHistory, agent_context_with_history, bind_codex_parent_request,
    borrow_response_history_items, cache_session_key_from_request_json,
    completion_response_history_items, conversation_prefix_cache_session_key_from_json,
    estimate_local_token_count, execute_chat_completions_endpoint, execute_completions_endpoint,
    execute_google_generate_content_endpoint, execute_messages_endpoint, execute_raw_json_endpoint,
    execute_responses_bridge_endpoint, execute_responses_endpoint_with_operation_path_and_history,
    recover_agent_context_from_history, responses_failed_stream_body, responses_subpath_suffix,
    semantic_error_kind_from_biz_code, semantic_error_kind_from_error, sse_data_payloads,
    stored_response_from_upstream_response_with_request,
};
pub(crate) use util::unix_now;

pub(crate) struct ClientProviderApiService<'a> {
    pub(crate) evidence_store: std::sync::Arc<dyn crate::ports::usage::ClientRequestEvidenceStore>,
    pub(crate) public_protocol: &'a dyn crate::ports::public_protocol::ClientPublicProtocolSource,
    pub(crate) agent_rules: &'a dyn crate::ports::agent_rules::ClientAgentRuleSource,
    pub(crate) trust_verifier: &'a dyn ClientCompletionTrustVerifier,
    pub(crate) relay: &'a dyn ProviderApiRelay,
    pub(crate) cancellation:
        Option<std::sync::Arc<dyn crate::ports::provider_api::CompletionCancellation>>,
    pub(crate) token_counter: &'a dyn crate::ports::token_count::ClientTokenCounter,
}

pub(crate) fn local_os_home() -> Option<String> {
    #[cfg(windows)]
    let raw = std::env::var_os("USERPROFILE");
    #[cfg(not(windows))]
    let raw = std::env::var_os("HOME");
    let raw = raw?;
    let path = raw.to_str()?;
    primerouter_agent_context::directory::home_root(path)
}

fn local_host_os() -> primerouter_compat_contract::agent::ClientOperatingSystem {
    use primerouter_compat_contract::agent::ClientOperatingSystem;
    #[cfg(target_os = "macos")]
    {
        ClientOperatingSystem::Macos
    }
    #[cfg(target_os = "windows")]
    {
        ClientOperatingSystem::Windows
    }
    #[cfg(target_os = "linux")]
    {
        ClientOperatingSystem::Linux
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        ClientOperatingSystem::Unknown
    }
}

fn cwd_matches_host_os(cwd: &str) -> bool {
    let bytes = cwd.as_bytes();
    let is_windows = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    #[cfg(target_os = "windows")]
    {
        is_windows
    }
    #[cfg(target_os = "macos")]
    {
        !is_windows && !cwd.starts_with("/home/")
    }
    #[cfg(target_os = "linux")]
    {
        !is_windows && !cwd.starts_with("/Users/")
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = is_windows;
        false
    }
}

pub(crate) fn populate_local_home_if_missing(
    context: &mut primerouter_compat_contract::agent::AgentRequestContext,
    local_loopback: bool,
) {
    if !local_loopback || context.real_home.is_some() {
        return;
    }
    let host_os = local_host_os();
    if !context.client_operating_system.is_unknown() && context.client_operating_system != host_os {
        return;
    }
    if context
        .real_cwd
        .as_deref()
        .is_some_and(|cwd| !cwd_matches_host_os(cwd))
    {
        return;
    }
    context.real_home = local_os_home();
}

#[derive(Debug)]
pub(crate) struct ProviderApiRequest<'a> {
    pub(crate) public_contract: std::sync::Arc<primerouter_public_api::PublicProtocolContract>,
    pub(crate) request_id: String,
    pub(crate) headers: BTreeMap<String, String>,
    pub(crate) body: &'a [u8],
    pub(crate) json_body: Option<serde_json::Value>,
    pub(crate) body_is_json: bool,
    pub(crate) body_mutated: bool,
    pub(crate) request_type: RelayRequestType,
    pub(crate) agent_context: primerouter_compat_contract::agent::AgentRequestContext,
    pub(crate) agent_rules: std::sync::Arc<primerouter_agent_context::rules::AgentRuleDocument>,
    pub(crate) local_loopback: bool,
    pub(crate) query: Option<String>,
}

impl<'a> ProviderApiRequest<'a> {
    pub(crate) fn new(
        request_id: &str,
        headers: impl IntoIterator<Item = (String, String)>,
        body: &'a [u8],
        json_body: Option<serde_json::Value>,
        body_is_json: bool,
    ) -> Self {
        Self::new_with_rules(
            request_id,
            headers,
            body,
            json_body,
            body_is_json,
            std::sync::Arc::new(primerouter_agent_context::rules::AgentRuleDocument::baseline()),
        )
    }

    pub(crate) fn new_with_rules(
        request_id: &str,
        headers: impl IntoIterator<Item = (String, String)>,
        body: &'a [u8],
        json_body: Option<serde_json::Value>,
        body_is_json: bool,
        agent_rules: std::sync::Arc<primerouter_agent_context::rules::AgentRuleDocument>,
    ) -> Self {
        let headers: BTreeMap<String, String> = headers
            .into_iter()
            .map(|(name, value)| (name.trim().to_ascii_lowercase(), value))
            .collect();
        let agent_context =
            primerouter_compat_contract::agent::AgentRequestContext::from_request_with_rules(
                &headers,
                json_body.as_ref(),
                &agent_rules,
            );
        Self {
            public_contract: primerouter_public_api::baseline_public_contract(),
            request_id: request_id.to_string(),
            headers,
            body,
            json_body,
            body_is_json,
            body_mutated: false,
            request_type: RelayRequestType::Sync,
            agent_context,
            agent_rules,
            local_loopback: false,
            query: None,
        }
    }

    pub(crate) fn with_query(mut self, query: Option<String>) -> Self {
        self.query = query;
        self
    }

    pub(crate) fn with_request_type(mut self, request_type: RelayRequestType) -> Self {
        self.request_type = request_type;
        self
    }
    pub(crate) fn with_local_loopback(mut self, local_loopback: bool) -> Self {
        self.local_loopback = local_loopback;
        self
    }
    pub(crate) fn with_public_contract(
        mut self,
        contract: std::sync::Arc<primerouter_public_api::PublicProtocolContract>,
    ) -> Self {
        self.public_contract = contract;
        self
    }

    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.trim().to_ascii_lowercase())
            .map(String::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    pub(crate) fn bound_json_text_for_operation(
        &self,
        operation: InboundOperation,
        value: &serde_json::Value,
        bound_model: &str,
        mutated: bool,
    ) -> UserClientResult<std::borrow::Cow<'_, str>> {
        if matches!(
            operation,
            InboundOperation::GoogleGenerateContent | InboundOperation::GoogleStreamGenerateContent
        ) {
            let was_mutated = self.body_mutated || mutated;
            if !was_mutated && let Ok(text) = std::str::from_utf8(self.body) {
                return Ok(std::borrow::Cow::Borrowed(text));
            }
            let text = serde_json::to_string(value).map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::CompletionRequestBodySerializationFailed,
                    "serialize constructed request body",
                )
                .with_source(error)
            })?;
            return Ok(std::borrow::Cow::Owned(text));
        }
        if operation == InboundOperation::GoogleInteractions
            && value.get("model").is_none()
            && value.get("agent").and_then(serde_json::Value::as_str) == Some(bound_model)
        {
            let was_mutated = self.body_mutated || mutated;
            if !was_mutated && let Ok(text) = std::str::from_utf8(self.body) {
                return Ok(std::borrow::Cow::Borrowed(text));
            }
            let text = serde_json::to_string(value).map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::CompletionRequestBodySerializationFailed,
                    "serialize constructed request body",
                )
                .with_source(error)
            })?;
            return Ok(std::borrow::Cow::Owned(text));
        }
        self.bound_json_text(value, bound_model, mutated)
    }

    /// Retain raw UTF-8 when the parsed JSON value has not been mutated;
    /// serialize from `value` only when routing rewrote fields (e.g., model expansion or title fallback).
    pub(crate) fn bound_json_text(
        &self,
        value: &serde_json::Value,
        bound_model: &str,
        mutated: bool,
    ) -> UserClientResult<std::borrow::Cow<'_, str>> {
        let was_mutated = self.body_mutated || mutated;
        if !was_mutated && let Ok(text) = std::str::from_utf8(self.body) {
            primerouter_public_api::validate_raw_json_model_binding(text, bound_model).map_err(
                |error| {
                    UserClientError::new(
                        UserClientApiStatus::CompletionRouteHintInvalid,
                        "raw request model does not match the selected model",
                    )
                    .with_source(error)
                },
            )?;
            return Ok(std::borrow::Cow::Borrowed(text));
        }
        if bound_model.trim().is_empty()
            || value.get("model").and_then(serde_json::Value::as_str) != Some(bound_model)
        {
            return Err(UserClientError::new(
                UserClientApiStatus::CompletionRouteHintInvalid,
                "raw request model does not match the selected model",
            ));
        }
        let text = serde_json::to_string(value).map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::CompletionRequestBodySerializationFailed,
                "serialize constructed request body",
            )
            .with_source(error)
        })?;
        Ok(std::borrow::Cow::Owned(text))
    }

    pub(crate) fn native_upstream_headers(&self) -> Option<BTreeMap<String, String>> {
        if !primerouter_agent_context::directory::is_claude_native_source(
            &self.agent_context.source,
        ) {
            return None;
        }
        let headers = [
            "x-claude-code-prev-tool-durations",
            "x-claude-code-request-class",
            "anthropic-beta",
            "x-cc-compaction-request",
            "x-claude-code-compaction",
            "x-cc-context-compacted",
            "x-claude-code-context-compacted",
        ]
        .into_iter()
        .filter_map(|name| Some((name.to_string(), self.header(name)?.to_string())))
        .collect::<BTreeMap<_, _>>();
        (!headers.is_empty()).then_some(headers)
    }

    pub(crate) fn take_json_body(&mut self) -> UserClientResult<serde_json::Value> {
        if self.body.is_empty() {
            return Err(UserClientError::new(
                UserClientApiStatus::RequestBodyRequired,
                "request body is required",
            ));
        }
        self.json_body.take().ok_or_else(|| {
            UserClientError::new(
                UserClientApiStatus::ProviderRequestBodyJsonInvalid,
                "request body must be valid JSON",
            )
        })
    }

    pub(crate) fn body_is_json(&self) -> bool {
        self.body_is_json
    }
}
