use super::*;
use crate::domain::completion_request::CompletionRequest;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum ResponseShape {
    ChatText,
    ResponsesText,
    RawJson,
}

pub(super) fn response_shape_for_request(
    request: &CompletionRequest,
    default_shape: ResponseShape,
) -> ResponseShape {
    if request
        .wire
        .body_json
        .as_ref()
        .map(SourceText::skeleton)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .is_some()
        || request
            .source()
            .body_json
            .as_ref()
            .map(|s| s.trim())
            .filter(|value| !value.is_empty())
            .is_some()
    {
        ResponseShape::RawJson
    } else {
        default_shape
    }
}

pub(super) fn endpoint_or_default(
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerProviderEndpoint {
    dispatch_endpoint(
        credential.auth_mode,
        request.inbound_operation(),
        request.upstream_operation(),
    )
}

fn dispatch_endpoint(
    auth_mode: PartnerCredentialAuthMode,
    inbound_operation: AttestedWorkerProviderEndpoint,
    upstream_operation: Option<AttestedWorkerProviderEndpoint>,
) -> AttestedWorkerProviderEndpoint {
    if auth_mode.is_codex_subscription_token()
        && matches!(
            inbound_operation,
            AttestedWorkerProviderEndpoint::OpenAiImagesGenerations
                | AttestedWorkerProviderEndpoint::OpenAiImagesEdits
        )
    {
        // Independent image requests retain their native Images operation.
        return inbound_operation;
    }
    upstream_operation.unwrap_or_else(|| {
        if auth_mode.is_codex_subscription_token() {
            AttestedWorkerProviderEndpoint::ChatGptCodexResponses
        } else {
            AttestedWorkerProviderEndpoint::OpenAiChatCompletions
        }
    })
}

pub(super) fn chatgpt_codex_responses_route(
    endpoint: AttestedWorkerProviderEndpoint,
    request: &CompletionRequest,
) -> AttestedWorkerResult<Option<(&'static str, String)>> {
    match endpoint {
        AttestedWorkerProviderEndpoint::OpenAiResponses
        | AttestedWorkerProviderEndpoint::ChatGptCodexResponses => {
            let resolved = endpoints::resolve_pinned(
                &request.pinned_configuration()?,
                &ResolveEndpointInput {
                    provider: ProviderId::OpenAi,
                    channel: ChannelKind::Codex,
                    operation: AuxiliaryOperation::ResponsesHttp,
                    surface: request
                        .request_fingerprint
                        .as_ref()
                        .map(RequestFingerprintContext::client_surface),
                    platform: request
                        .request_fingerprint
                        .as_ref()
                        .and_then(|ctx| ctx.platform),
                    model: Some(request.model().clone()),
                    params: EndpointParams {
                        operation_path: request.operation_path().clone(),
                        session: request
                            .request_fingerprint
                            .as_ref()
                            .map(|ctx| ctx.to_session_anchor(None, None, None)),
                        ..Default::default()
                    },
                },
            )?;
            let url = format!(
                "{}{}",
                resolved.url,
                resolved.responses_path.as_deref().unwrap_or_default()
            );
            Ok(Some(("ChatGPT Codex responses", url)))
        }
        _ => Ok(None),
    }
}

pub(super) fn openai_responses_default_url(
    request: &CompletionRequest,
) -> AttestedWorkerResult<String> {
    let base = endpoints::request_url(request, AuxiliaryOperation::ResponsesHttp)?;
    let resolved = endpoints::resolve_pinned(
        &request.pinned_configuration()?,
        &ResolveEndpointInput {
            provider: ProviderId::OpenAi,
            channel: ChannelKind::ApiKey,
            operation: AuxiliaryOperation::ResponsesHttp,
            surface: None,
            platform: None,
            model: Some(request.model().clone()),
            params: EndpointParams {
                operation_path: request.operation_path().clone(),
                ..Default::default()
            },
        },
    )?;
    Ok(match resolved.responses_path {
        Some(path) if !base.ends_with(path.as_str()) => format!("{base}{path}"),
        _ => base,
    })
}

pub(super) fn openai_models_url(request: &CompletionRequest) -> AttestedWorkerResult<String> {
    let upstream_path = validated_single_segment_upstream_path(
        request.operation_path().as_deref(),
        "OpenAI models",
    )?;
    let base = endpoints::request_url(request, AuxiliaryOperation::Models)?;
    Ok(match upstream_path {
        Some(path) => format!("{base}{path}"),
        None => base,
    })
}
