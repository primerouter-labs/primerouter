use super::*;
use crate::domain::completion_request::CompletionRequest;

pub(super) fn separate_operation(endpoint: &ApiKeyProtocolEndpoint) -> bool {
    matches!(
        endpoint.protocol.as_str(),
        "images_generations" | "images_edits" | "openai_models" | "claude_models"
    )
}

pub(super) fn url(
    endpoint: &ApiKeyProtocolEndpoint,
    request: &CompletionRequest,
) -> AttestedWorkerResult<String> {
    let path = request
        .operation_path()
        .as_deref()
        .filter(|path| !path.is_empty());
    let suffix = match endpoint.protocol.as_str() {
        "responses" => match path {
            None => None,
            Some("/compact") => Some("/compact"),
            _ => {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::OpenAiResponsesPathInvalid,
                    "select API Key Responses endpoint",
                    "unsupported Responses operation path",
                ));
            }
        },
        "openai_models" | "claude_models" => {
            shared::validated_single_segment_upstream_path(path, "API Key models")?
        }
        _ => None,
    };
    let url = match suffix {
        Some(path) => format!("{}{path}", endpoint.url.trim_end_matches('/')),
        None => endpoint.url.clone(),
    };
    let custom_endpoint = config(request).is_some_and(|cfg| cfg.custom_endpoint);
    validate_url_with_policy(&url, custom_endpoint)?;
    Ok(url)
}

fn build_separate_operation_request(
    endpoint: &ApiKeyProtocolEndpoint,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamHttpRequest> {
    let upstream = generation_request(endpoint, credential, request)?;
    let upstream = if matches!(
        endpoint.protocol.as_str(),
        "openai_models" | "claude_models"
    ) {
        upstream
    } else if endpoint.protocol == "images_edits" && request.wire.body_bytes.is_some() {
        let (body, content_type) = super::super::openai::service::api_key_image_edit_body(request)?;
        upstream.header("content-type", &content_type)?.bytes_body(body)
    } else {
        let body = compiled_body_source(request)?;
        standard_serving::egress_binding_guard(request, &body)?;
        upstream.source_body(&body)
    };
    Ok(upstream)
}

pub(super) async fn complete(
    http: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    endpoint: &ApiKeyProtocolEndpoint,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let upstream = build_separate_operation_request(endpoint, credential, request)?;
    let response = http.send(upstream).await.map_err(observe_http_error)?;
    let completion =
        super::super::openai::service::api_key_operation_response(response, credential, request)
            .await
            .map_err(observe_http_error)?;
    completion_adapter::adapt_completion_response_from_upstream(request, credential, completion)
        .map(|completion| completion.with_transport(Some(http_transport())))
        .map_err(observe_http_error)
}

pub(super) async fn stream(
    http: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    endpoint: &ApiKeyProtocolEndpoint,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    let upstream = build_separate_operation_request(endpoint, credential, request)?;
    let response = http.send_stream(upstream).await.map_err(observe_http_error)?;
    let mut completion =
        super::super::openai::service::api_key_operation_stream(response, credential, request)
            .await
            .map_err(observe_http_error)?;
    completion.transport = Some(http_transport());
    completion_adapter::adapt_completion_stream_from_upstream(request, credential, completion, None)
        .map_err(observe_http_error)
}
