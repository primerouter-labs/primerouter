use crate::domain::completion_request::CompletionRequest;
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use primerouter_compat_contract::{ServingMode, WireHeader};

fn serving_mode_for_api_key(
    provider: &str,
    operation: AttestedWorkerProviderEndpoint,
) -> ServingMode {
    use primerouter_compat_contract::ProviderId;
    match (super::endpoints::provider_id_for_code(provider).ok(), operation) {
        (
            Some(ProviderId::OpenAi),
            AttestedWorkerProviderEndpoint::OpenAiResponses
            | AttestedWorkerProviderEndpoint::OpenAiChatCompletions,
        ) => ServingMode::OpenAiApi,
        (Some(ProviderId::Anthropic), AttestedWorkerProviderEndpoint::ClaudeMessages) => {
            ServingMode::ClaudeApi
        }
        _ => ServingMode::Compatible,
    }
}

pub(crate) fn serving_mode_for_channel(provider: &str, channel: &str) -> ServingMode {
    use primerouter_compat_contract::{ChannelKind, ProviderId};
    match (
        super::endpoints::provider_id_for_code(provider).ok(),
        super::endpoints::channel_kind_for_code(channel).ok(),
    ) {
        (Some(ProviderId::OpenAi), Some(ChannelKind::ApiKey)) => ServingMode::OpenAiApi,
        (Some(ProviderId::OpenAi), Some(ChannelKind::Codex)) => ServingMode::CodexOauth,
        (Some(ProviderId::Anthropic), Some(ChannelKind::ApiKey)) => ServingMode::ClaudeApi,
        (Some(ProviderId::Anthropic), Some(ChannelKind::ClaudeOauth)) => ServingMode::ClaudeOauth,
        (Some(ProviderId::Antigravity | ProviderId::Google), Some(ChannelKind::AntigravityOauth)) => {
            ServingMode::AntigravityOauth
        }
        _ => ServingMode::Compatible,
    }
}

pub(crate) fn mode(request: &CompletionRequest) -> AttestedWorkerResult<ServingMode> {
    if let Some(execution) = super::api_key::config(request) {
        let operation = execution.select(request.inbound_operation())?.operation()?;
        return Ok(serving_mode_for_api_key(
            request.llm_provider_code(),
            operation,
        ));
    }
    Ok(serving_mode_for_channel(
        request.llm_provider_code(),
        request.channel_code().unwrap_or_default(),
    ))
}

/// TEE credential-header isolation fence: WASM may never emit credential headers directly.
pub(crate) fn verify_no_credential_headers(headers: &[WireHeader]) -> AttestedWorkerResult<()> {
    for field in headers {
        if crate::domain::fingerprint_bundle::headers::credential_header(&field.name) {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::UpstreamHeaderInvalid,
                "verify compiled outbound headers",
                "compatibility module attempted to write a credential Header",
            ));
        }
    }
    Ok(())
}

/// Single consolidated TEE egress anti-tamper billing guard executed right before
/// HTTP/WS send. Prevents untrusted WASM or projection bugs from altering the
/// billed `model`, `stream`, or native API-key `store` binding.
pub(crate) fn egress_binding_guard(
    request: &CompletionRequest,
    body_json: &primerouter_compat_contract::source::SourceText,
) -> AttestedWorkerResult<()> {
    use AttestedWorkerProviderEndpoint as Operation;
    let operation = request
        .upstream_operation()
        .unwrap_or(request.inbound_operation());
    let is_api_key = super::api_key::config(request).is_some();
    let is_cpa = request.cpa_passthrough();
    if !matches!(
        operation,
        Operation::OpenAiResponses
            | Operation::OpenAiChatCompletions
            | Operation::ClaudeMessages
            | Operation::OpenAiCompletions
            | Operation::OpenAiImagesGenerations
            | Operation::OpenAiImagesEdits
            | Operation::OpenAiAudioSpeech
            | Operation::GoogleInteractions
            | Operation::OpenAiAlphaSearch
            | Operation::ChatGptCodexResponses
            | Operation::AntigravityStreamGenerateContent
            | Operation::AntigravityGenerateContent
    ) {
        return Ok(());
    }
    let body = primerouter_public_api::RequestJson::parse_source(body_json).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::CompletionAdapterUpstreamBodySerializationFailed,
            "verify final egress binding",
            error,
        )
    })?;
    let invalid = |detail| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionRouteCredentialIdentityMismatch,
            "verify final egress binding",
            detail,
        )
    };
    let model = if operation == Operation::GoogleInteractions {
        body.get("model")
            .or_else(|| body.get("agent"))
            .and_then(|value| value.as_str())
    } else {
        body.get("model").and_then(|value| value.as_str())
    };
    if model.as_deref() != Some(request.model().as_str()) {
        return Err(invalid("final model differs from the bound execution"));
    }
    if is_api_key || is_cpa {
        let stream = if operation == Operation::OpenAiAudioSpeech {
            body.get("stream_format")
                .and_then(|value| value.as_str())
                .as_deref()
                == Some("sse")
        } else {
            body.get("stream")
                .and_then(|value| value.as_bool())
                .unwrap_or(false)
        };
        if stream != request.client_response_stream {
            return Err(invalid("final stream differs from the bound execution"));
        }
    }
    if is_api_key {
        if request
            .admitted_public_request
            .as_ref()
            .is_some_and(|original| original.model() != request.model().as_str())
        {
            return Err(invalid("final model differs from the bound execution"));
        }
        if operation == request.inbound_operation()
            && let Some(original) = request.admitted_public_request.as_ref()
        {
            let store = body.get("store").map(|value| value.to_value());
            let effective_stream = body
                .get("stream")
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
            let original_stream = original
                .stream_field()
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
            if store.as_ref() != original.store() || effective_stream != original_stream {
                return Err(invalid(
                    "native API Key store or stream selection changed during policy rendering",
                ));
            }
        }
    }
    Ok(())
}
