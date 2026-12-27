use super::*;
use crate::domain::completion_request::CompletionRequest;

pub(super) fn separate_operation(endpoint: &ApiKeyProtocolEndpoint) -> bool {
    endpoint.protocol.is_separate_operation()
}

fn validate_google_model_segment(model: &str) -> AttestedWorkerResult<&str> {
    let model = model.trim();
    if model.is_empty()
        || model.contains('/')
        || model.contains('\\')
        || model.contains("..")
        || model.contains('?')
        || model.contains('#')
        || model
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
            "validate Google model path segment",
            "Google model name contains forbidden URL characters",
        ));
    }
    Ok(model)
}

fn validate_openai_file_id(file_id: &str) -> AttestedWorkerResult<&str> {
    if file_id.is_empty()
        || file_id.len() > 128
        || !file_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
            "validate OpenAI Files path",
            "OpenAI file_id must match [A-Za-z0-9_-]{1,128}",
        ));
    }
    Ok(file_id)
}

fn validated_openai_files_suffix(path: Option<&str>) -> AttestedWorkerResult<Option<String>> {
    let Some(path) = path else {
        return Ok(None);
    };
    let trimmed = path.strip_prefix('/').ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
            "validate OpenAI Files path",
            "OpenAI Files operation path must begin with /",
        )
    })?;
    if trimmed.is_empty() {
        return Ok(None);
    }
    if let Some(file_id) = trimmed.strip_suffix("/content") {
        let file_id = validate_openai_file_id(file_id)?;
        return Ok(Some(format!("/{file_id}/content")));
    }
    let file_id = validate_openai_file_id(trimmed)?;
    Ok(Some(format!("/{file_id}")))
}

fn google_generate_content_url(
    endpoint: &ApiKeyProtocolEndpoint,
    request: &CompletionRequest,
    path: Option<&str>,
) -> AttestedWorkerResult<String> {
    let model = validate_google_model_segment(request.model())?;
    let expected_action = if endpoint.protocol == ApiKeyProtocol::GoogleStreamGenerateContent {
        "streamGenerateContent"
    } else {
        "generateContent"
    };
    let mut url = if endpoint.url.contains("{model}") {
        endpoint.url.replace("{model}", model)
    } else if endpoint.url.contains("%7Bmodel%7D") {
        endpoint.url.replace("%7Bmodel%7D", model)
    } else if endpoint.url.contains("%7bmodel%7d") {
        endpoint.url.replace("%7bmodel%7d", model)
    } else if let Some(path) = path {
        let trimmed = path.strip_prefix('/').ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
                "validate Google operation path",
                "Google operation path must begin with /",
            )
        })?;
        let Some((path_model, action)) = trimmed.split_once(':') else {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
                "validate Google operation path",
                "Google operation path must be /{model}:generateContent or /{model}:streamGenerateContent",
            ));
        };
        let path_model = validate_google_model_segment(path_model)?;
        if path_model != model || action != expected_action {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
                "validate Google operation path",
                "Google operation path does not match the bound model and action",
            ));
        }
        format!("{}/{path_model}:{action}", endpoint.url.trim_end_matches('/'))
    } else {
        format!(
            "{}/{model}:{expected_action}",
            endpoint.url.trim_end_matches('/')
        )
    };
    if endpoint.protocol == ApiKeyProtocol::GoogleStreamGenerateContent && !url.contains("?alt=sse") {
        url.push_str("?alt=sse");
    }
    Ok(url)
}

pub(super) fn url(
    endpoint: &ApiKeyProtocolEndpoint,
    request: &CompletionRequest,
) -> AttestedWorkerResult<String> {
    let path = request
        .operation_path()
        .as_deref()
        .filter(|path| !path.is_empty());
    let custom_endpoint = config(request).is_some_and(|cfg| cfg.custom_endpoint);
    if matches!(
        endpoint.protocol,
        ApiKeyProtocol::GoogleGenerateContent | ApiKeyProtocol::GoogleStreamGenerateContent
    ) {
        let url = google_generate_content_url(endpoint, request, path)?;
        validate_url_with_policy_opts(
            &url,
            custom_endpoint,
            endpoint.protocol == ApiKeyProtocol::GoogleStreamGenerateContent,
        )?;
        return Ok(url);
    }
    let suffix: Option<String> = match endpoint.protocol {
        ApiKeyProtocol::Responses => match path {
            None => None,
            Some("/compact") => Some("/compact".to_string()),
            _ => {
                return Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::OpenAiResponsesPathInvalid,
                    "select API Key Responses endpoint",
                    "unsupported Responses operation path",
                ));
            }
        },
        ApiKeyProtocol::OpenaiModels
        | ApiKeyProtocol::ClaudeModels
        | ApiKeyProtocol::GoogleModels => {
            shared::validated_single_segment_upstream_path(path, "API Key models")?
                .map(str::to_string)
        }
        ApiKeyProtocol::OpenaiFiles => validated_openai_files_suffix(path)?,
        _ => None,
    };
    let url = match suffix {
        Some(path) => format!("{}{path}", endpoint.url.trim_end_matches('/')),
        None => endpoint.url.clone(),
    };
    validate_url_with_policy(&url, custom_endpoint)?;
    Ok(url)
}

fn build_separate_operation_request(
    endpoint: &ApiKeyProtocolEndpoint,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamHttpRequest> {
    let upstream = generation_request(endpoint, credential, request)?;
    let is_files_without_body = endpoint.protocol == ApiKeyProtocol::OpenaiFiles
        && matches!(
            request.http_method(),
            Some(
                primerouter_core::protocol::HttpMethod::Get
                    | primerouter_core::protocol::HttpMethod::Delete
            )
        );
    let upstream = if endpoint.protocol.is_models() || is_files_without_body {
        upstream
    } else if endpoint.protocol == ApiKeyProtocol::ImagesEdits && request.wire.body_bytes.is_some()
    {
        let (body, content_type) = super::super::openai::service::api_key_image_edit_body(request)?;
        upstream.header("content-type", &content_type)?.bytes_body(body)
    } else if matches!(
        endpoint.protocol,
        ApiKeyProtocol::AudioTranscriptions
            | ApiKeyProtocol::AudioTranslations
            | ApiKeyProtocol::OpenaiFiles
    ) && request.wire.body_bytes.is_some()
    {
        let (body, content_type) =
            super::super::openai::service::api_key_raw_multipart_body(request)?;
        upstream.header("content-type", &content_type)?.bytes_body(body)
    } else {
        let body = compiled_body_source(request)?;
        standard_serving::egress_binding_guard(request, &body)?;
        let upstream = upstream.source_body(&body);
        if matches!(
            endpoint.protocol,
            ApiKeyProtocol::GoogleGenerateContent | ApiKeyProtocol::GoogleStreamGenerateContent
        ) {
            upstream.with_sent_model(request.model().clone())
        } else {
            upstream
        }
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
