use crate::domain::{
    completion_request::CompletionRequest,
    credential::StoredPartnerCredential,
    error::{AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus},
    request_fingerprint::RequestFingerprintContext,
};
use primerouter_compat_contract::{
    ChannelKind, ProviderId,
    auxiliary::{
        AuxiliaryOperation, EndpointParams, ResolveEndpoint, ResolveEndpointInput, ResolvedEndpoint,
    },
};

pub(crate) fn provider_id_for_code(provider: &str) -> AttestedWorkerResult<ProviderId> {
    match provider.trim().to_ascii_lowercase().as_str() {
        "openai" | "open_ai" => Ok(ProviderId::OpenAi),
        "anthropic" | "claude" => Ok(ProviderId::Anthropic),
        "google" => Ok(ProviderId::Google),
        "antigravity" => Ok(ProviderId::Antigravity),
        "compatible" | "custom" => Ok(ProviderId::Compatible),
        _ => Err(missing()),
    }
}

pub(crate) fn channel_kind_for_code(channel: &str) -> AttestedWorkerResult<ChannelKind> {
    match channel.trim().to_ascii_lowercase().as_str() {
        "codex" => Ok(ChannelKind::Codex),
        "claude_oauth" => Ok(ChannelKind::ClaudeOauth),
        "antigravity_oauth" => Ok(ChannelKind::AntigravityOauth),
        "api_key" | "openai_api_key" | "claude_api_key" | "protocol_api_key" | "byok_custom" => {
            Ok(ChannelKind::ApiKey)
        }
        _ => Err(missing()),
    }
}

pub(crate) fn resolve_pinned(
    pinned: &crate::domain::compatibility::PinnedFingerprintBundle,
    input: &ResolveEndpointInput,
) -> AttestedWorkerResult<ResolvedEndpoint> {
    crate::infrastructure::compatibility::invoke_pinned_typed::<ResolveEndpoint>(pinned, input)
}

pub(crate) fn resolve_context(
    context: &RequestFingerprintContext,
    channel: ChannelKind,
    operation: AuxiliaryOperation,
    model: Option<&str>,
    mut params: EndpointParams,
) -> AttestedWorkerResult<ResolvedEndpoint> {
    let provider = provider_id_for_code(&context.provider)?;
    if params.session.is_none() && channel != ChannelKind::ApiKey {
        params.session = Some(context.to_session_anchor(None, None, None));
    }
    if params.project_id.is_none() && channel == ChannelKind::AntigravityOauth {
        params.project_id = context.antigravity_project_id.clone();
    }
    let input = ResolveEndpointInput {
        provider,
        channel,
        operation,
        surface: Some(context.client_surface()),
        platform: context.platform,
        model: model.map(str::to_string),
        params,
    };
    resolve_pinned(&context.pinned_compatibility()?, &input)
}

pub(crate) fn request_url(
    request: &CompletionRequest,
    operation: AuxiliaryOperation,
) -> AttestedWorkerResult<String> {
    if let Some(config) = super::api_key::config(request) {
        return api_key_url(config, operation);
    }
    let channel = channel_kind_for_code(request.channel_code().ok_or_else(missing)?)?;
    let provider = provider_id_for_code(request.llm_provider_code())?;
    let params = EndpointParams {
        operation_path: request.operation_path().clone(),
        project_id: request
            .request_fingerprint
            .as_ref()
            .and_then(|ctx| ctx.antigravity_project_id.clone()),
        session: request
            .request_fingerprint
            .as_ref()
            .map(|ctx| ctx.to_session_anchor(None, None, None)),
        ..Default::default()
    };
    let resolved = resolve_pinned(
        &request.pinned_configuration()?,
        &ResolveEndpointInput {
            provider,
            channel,
            operation,
            surface: request
                .request_fingerprint
                .as_ref()
                .map(RequestFingerprintContext::client_surface),
            platform: request
                .request_fingerprint
                .as_ref()
                .and_then(|ctx| ctx.platform),
            model: Some(request.model().clone()),
            params,
        },
    )?;
    Ok(resolved.url)
}

pub(crate) fn credential_url(
    credential: &StoredPartnerCredential,
    context: Option<&RequestFingerprintContext>,
    operation: AuxiliaryOperation,
) -> AttestedWorkerResult<String> {
    let context = context.ok_or_else(missing)?;
    if let Some(config) = &context.execution {
        return api_key_url(config, operation);
    }
    let provider = provider_id_for_code(&credential.llm_provider_code)?;
    let channel = channel_kind_for_code(&credential.channel_code)?;
    let resolved = resolve_pinned(
        &context.pinned_compatibility()?,
        &ResolveEndpointInput {
            provider,
            channel,
            operation,
            surface: Some(context.client_surface()),
            platform: context.platform,
            model: None,
            params: EndpointParams {
                project_id: credential
                    .antigravity_project_id
                    .clone()
                    .or_else(|| context.antigravity_project_id.clone()),
                session: Some(context.to_session_anchor(None, None, None)),
                ..Default::default()
            },
        },
    )?;
    Ok(resolved.url)
}

fn api_key_url(
    config: &crate::domain::api_key_execution::ApiKeyExecutionConfig,
    operation: AuxiliaryOperation,
) -> AttestedWorkerResult<String> {
    if operation == AuxiliaryOperation::Models {
        return config.models_url.clone().ok_or_else(missing);
    }
    let protocol = match operation {
        AuxiliaryOperation::ResponsesHttp
        | AuxiliaryOperation::ResponsesWebSocket
        | AuxiliaryOperation::ResponsesCompact => {
            crate::domain::api_key_execution::ApiKeyProtocol::Responses
        }
        AuxiliaryOperation::Messages => crate::domain::api_key_execution::ApiKeyProtocol::Messages,
        AuxiliaryOperation::ImagesGenerations => {
            crate::domain::api_key_execution::ApiKeyProtocol::ImagesGenerations
        }
        AuxiliaryOperation::ImagesEdits => {
            crate::domain::api_key_execution::ApiKeyProtocol::ImagesEdits
        }
        _ => return Err(missing()),
    };
    config
        .endpoints
        .iter()
        .find(|endpoint| endpoint.protocol == protocol)
        .map(|endpoint| endpoint.url.clone())
        .ok_or_else(missing)
}

fn missing() -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
        "resolve upstream endpoint",
        "the fixed channel configuration has no endpoint for this operation",
    )
}
