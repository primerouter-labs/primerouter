use crate::domain::api_key_execution::{
    ApiKeyEndpointAuth, ApiKeyExecutionConfig, ApiKeyProtocol, ApiKeyProtocolEndpoint,
};
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{
    QuotaWindowSnapshot, extract_quota_windows_from_headers, now_unix_millis_best_effort,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::infrastructure::http_transport::{UpstreamHttpClient, UpstreamHttpRequest};
use crate::infrastructure::message_context::SessionCredentialContext;
use crate::infrastructure::provider::{
    completion_adapter, endpoints, failure_funnel, fingerprint, shared, standard_serving,
};
use crate::ports::completion::{
    CompletionStreamDelivery, UpstreamCompletion, UpstreamCompletionStream,
};
use futures_util::StreamExt;
use primerouter_compat_contract::{
    ChannelKind, ProviderId, TargetTransportKind, WireProtocol,
    auxiliary::{AuxiliaryOperation, EndpointParams, ResolveEndpointInput},
    request::{RecoverRetry, RecoverRetryInput, RetryRecoveryTrigger},
    response::{BufferedProjection, ResponseTranslate, ResponseTranslateInput},
    source::SourceText,
};
use primerouter_trust::{PartnerCredentialAuthMode, UsageReceiptTransport};
use serde_json::{Value, json};

mod operations;

pub(crate) fn http_transport() -> UsageReceiptTransport {
    UsageReceiptTransport {
        family: "api_key_http".to_string(),
        policy_mode: "http_only".to_string(),
        attempted: "http".to_string(),
        final_transport: "http".to_string(),
        http_version: None,
        response_content_type: None,
        websocket_outcome: Some("skipped".to_string()),
        websocket_failure_reason: None,
    }
}

fn observe_http_error(error: AttestedWorkerError) -> AttestedWorkerError {
    error.with_observed_transport(http_transport())
}

pub(crate) fn config(request: &CompletionRequest) -> Option<&ApiKeyExecutionConfig> {
    request.request_fingerprint.as_ref()?.execution.as_ref()
}

pub(crate) fn validate_url_with_policy(
    url: &str,
    custom_endpoint: bool,
) -> AttestedWorkerResult<()> {
    validate_url_with_policy_opts(url, custom_endpoint, false)
}

pub(crate) fn validate_url_with_policy_opts(
    url: &str,
    custom_endpoint: bool,
    allow_sse_query: bool,
) -> AttestedWorkerResult<()> {
    let parsed = reqwest::Url::parse(url).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
            "parse API Key endpoint",
            error,
        )
    })?;
    if parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
        || url
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace())
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
            "validate API Key endpoint",
            "endpoint URL contains invalid host, credentials, fragment, or control characters",
        ));
    }
    if custom_endpoint {
        if !matches!(parsed.scheme(), "https" | "http") || parsed.port_or_known_default().is_none()
        {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
                "validate custom API Key endpoint",
                "custom endpoint requires an explicit http or https URL with a valid port",
            ));
        }
        return Ok(());
    }
    let query_allowed = parsed.query().is_none()
        || (allow_sse_query && parsed.query() == Some("alt=sse"));
    if parsed.scheme() != "https"
        || !query_allowed
        || parsed.port_or_known_default() != Some(443)
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
            "validate API Key endpoint",
            "endpoint requires HTTPS port 443 without credentials, query or fragment",
        ));
    }
    Ok(())
}

pub(crate) fn validate_websocket_url_with_policy(
    url: &str,
    custom_endpoint: bool,
) -> AttestedWorkerResult<()> {
    let mut parsed = reqwest::Url::parse(url).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
            "parse configured Responses WebSocket URL",
            error,
        )
    })?;
    let scheme_ok = if custom_endpoint {
        matches!(parsed.scheme(), "wss" | "ws")
    } else {
        parsed.scheme() == "wss"
    };
    if !scheme_ok
        || url
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace())
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
            "validate configured Responses WebSocket URL",
            if custom_endpoint {
                "custom Responses WebSocket requires an explicit WS or WSS URL"
            } else {
                "Responses WebSocket requires an explicit WSS URL"
            },
        ));
    }
    let replacement_scheme = if parsed.scheme() == "ws" {
        "http"
    } else {
        "https"
    };
    parsed.set_scheme(replacement_scheme).map_err(|_| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
            "validate configured Responses WebSocket URL",
            "invalid WebSocket origin",
        )
    })?;
    validate_url_with_policy(parsed.as_str(), custom_endpoint)
}

pub(crate) fn validate_config(config: &ApiKeyExecutionConfig) -> AttestedWorkerResult<()> {
    config.validate()?;
    for endpoint in &config.endpoints {
        if endpoint.protocol == ApiKeyProtocol::ResponsesWebsocket {
            validate_websocket_url_with_policy(&endpoint.url, config.custom_endpoint)?;
        } else {
            validate_url_with_policy_opts(
                &endpoint.url,
                config.custom_endpoint,
                endpoint.protocol == ApiKeyProtocol::GoogleStreamGenerateContent,
            )?;
        }
    }
    if let Some(url) = &config.models_url {
        validate_url_with_policy(url, config.custom_endpoint)?;
    }
    Ok(())
}

pub(crate) fn validate_config_against_allowed_domains(
    config: &ApiKeyExecutionConfig,
    allowed_domains: &[String],
    exact_hosts: bool,
) -> AttestedWorkerResult<()> {
    validate_config(config)?;
    let check_url = |url: &str| {
        primerouter_trust::domain_allowlist::allows_url(url, allowed_domains, exact_hosts)
            .map(|_| ())
            .map_err(|error| {
                let status = match error {
                    primerouter_trust::domain_allowlist::DomainAllowlistError::EmptyAllowlist => {
                        AttestedWorkerRuntimeStatus::AllowedUpstreamHostMissing
                    }
                    _ => AttestedWorkerRuntimeStatus::AllowedUpstreamHostRejected,
                };
                AttestedWorkerError::runtime_message(
                    status,
                    "validate API Key execution endpoint against allowed upstream domains",
                    error.to_string(),
                )
            })
    };
    for endpoint in &config.endpoints {
        check_url(&endpoint.url)?;
    }
    if let Some(url) = &config.models_url {
        check_url(url)?;
    }
    Ok(())
}

fn authenticated(
    request: UpstreamHttpRequest,
    auth: ApiKeyEndpointAuth,
    key: &str,
) -> AttestedWorkerResult<UpstreamHttpRequest> {
    match auth {
        ApiKeyEndpointAuth::Bearer => request.header("authorization", &format!("Bearer {key}")),
        ApiKeyEndpointAuth::XApiKey => request.header("x-api-key", key),
        ApiKeyEndpointAuth::XGoogApiKey => request.header("x-goog-api-key", key),
        ApiKeyEndpointAuth::ApiKey => request.header("api-key", key),
        ApiKeyEndpointAuth::None => Ok(request),
        ApiKeyEndpointAuth::CpaSidecar => Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::UpstreamHeaderInvalid,
            "authenticate API Key request",
            "unsupported authentication mode",
        )),
    }
}

fn endpoint(request: &CompletionRequest) -> AttestedWorkerResult<&ApiKeyProtocolEndpoint> {
    let config = config(request).ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
            "execute API Key request",
            "channel execution configuration missing",
        )
    })?;
    validate_config(config)?;
    config.select(request.inbound_operation())
}

fn endpoint_for_protocol<'a>(
    request: &'a CompletionRequest,
    protocol: ApiKeyProtocol,
) -> AttestedWorkerResult<&'a ApiKeyProtocolEndpoint> {
    let config = config(request).ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
            "execute API Key request",
            "channel execution configuration missing",
        )
    })?;
    validate_config(config)?;
    config.select_protocol(protocol)
}

fn resolve_api_key_static_headers(
    pinned: &crate::domain::compatibility::PinnedFingerprintBundle,
    protocol: ApiKeyProtocol,
) -> AttestedWorkerResult<reqwest::header::HeaderMap> {
    let (provider, operation) = match protocol {
        ApiKeyProtocol::Messages => (ProviderId::Anthropic, AuxiliaryOperation::Messages),
        ApiKeyProtocol::ClaudeModels => (ProviderId::Anthropic, AuxiliaryOperation::Models),
        ApiKeyProtocol::Responses => (ProviderId::OpenAi, AuxiliaryOperation::ResponsesHttp),
        ApiKeyProtocol::OpenaiModels => (ProviderId::OpenAi, AuxiliaryOperation::Models),
        ApiKeyProtocol::ImagesGenerations => {
            (ProviderId::OpenAi, AuxiliaryOperation::ImagesGenerations)
        }
        ApiKeyProtocol::ImagesEdits => (ProviderId::OpenAi, AuxiliaryOperation::ImagesEdits),
        _ => return Ok(reqwest::header::HeaderMap::new()),
    };
    let Ok(resolved) = endpoints::resolve_pinned(
        pinned,
        &ResolveEndpointInput {
            provider,
            channel: ChannelKind::ApiKey,
            operation,
            surface: None,
            platform: None,
            model: None,
            params: EndpointParams::default(),
        },
    ) else {
        return Ok(reqwest::header::HeaderMap::new());
    };
    fingerprint::headers_from_wire(&resolved.static_headers)
}

fn generation_request(
    endpoint: &ApiKeyProtocolEndpoint,
    credential: &StoredPartnerCredential,
    completion: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamHttpRequest> {
    let url = operations::url(endpoint, completion)?;
    let (request, has_request_body) = if endpoint.protocol == ApiKeyProtocol::OpenaiFiles {
        match completion.http_method() {
            Some(primerouter_core::protocol::HttpMethod::Get) => {
                (UpstreamHttpRequest::get(url), false)
            }
            Some(primerouter_core::protocol::HttpMethod::Delete) => (
                UpstreamHttpRequest::method_request(hyper::Method::DELETE, url),
                false,
            ),
            Some(primerouter_core::protocol::HttpMethod::Post) | None => {
                (UpstreamHttpRequest::post(url), true)
            }
        }
    } else if endpoint.protocol.is_models() {
        (UpstreamHttpRequest::get(url), false)
    } else {
        (UpstreamHttpRequest::post(url), true)
    };
    let mut request = authenticated(request, endpoint.auth, &credential.access_token)?;
    if has_request_body && completion.wire.body_bytes.is_none() {
        request = request.header("content-type", "application/json")?;
    }
    let headers = if let Some(compiled) = completion.compiled_request.as_ref() {
        fingerprint::headers_from_wire(&compiled.outbound.headers)?
    } else {
        resolve_api_key_static_headers(&completion.pinned_configuration()?, endpoint.protocol)?
    };
    request = request.headers(headers);
    Ok(request)
}

fn compiled_body_source(request: &CompletionRequest) -> AttestedWorkerResult<SourceText> {
    if let Some(compiled) = request.compiled_request.as_ref() {
        return Ok(compiled.outbound.body.clone());
    }
    request
        .wire
        .body_json
        .clone()
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionIngressJsonRequired,
                "read API Key request body",
                "compiled body is missing",
            )
        })
}

fn api_key_is_claude_model(request: &CompletionRequest) -> bool {
    request.model().to_ascii_lowercase().contains("claude")
}

fn api_key_retry_body(
    request: &CompletionRequest,
    endpoint: &ApiKeyProtocolEndpoint,
    original_body: &SourceText,
    status: u16,
    response_body: &str,
    stage: usize,
) -> AttestedWorkerResult<Option<SourceText>> {
    let (protocol, trigger) = if endpoint.protocol == ApiKeyProtocol::Responses {
        if stage != 0 || (status != 400 && status != 404) {
            return Ok(None);
        }
        (
            WireProtocol::OpenAiResponses,
            RetryRecoveryTrigger::HttpErrorStatus,
        )
    } else if endpoint.protocol == ApiKeyProtocol::Messages && api_key_is_claude_model(request) {
        if status != 400 || stage > 1 {
            return Ok(None);
        }
        (
            WireProtocol::AnthropicMessages,
            if stage == 0 {
                RetryRecoveryTrigger::ClaudeThinkingSignatureInvalid
            } else {
                RetryRecoveryTrigger::ClaudeToolSignatureInvalid
            },
        )
    } else {
        return Ok(None);
    };
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<RecoverRetry>(
        request,
        RecoverRetryInput {
            channel: ChannelKind::ApiKey,
            protocol,
            transport: TargetTransportKind::Http,
            body: original_body.clone(),
            binding: request.binding_context(),
            trigger,
            status_code: Some(status),
            error_body: Some(response_body.to_string()),
        },
    )?;
    if output.recovered
        && let Some(recovered_body) = output.body
    {
        standard_serving::egress_binding_guard(request, &recovered_body)?;
        return Ok(Some(recovered_body));
    }
    Ok(None)
}

async fn read_api_key_error_stream(
    upstream_name: &str,
    response: crate::infrastructure::http_transport::UpstreamHttpStreamingResponse,
) -> AttestedWorkerResult<String> {
    let proxy_display_name = response.proxy_display_name().map(str::to_string);
    let mut bytes = Vec::new();
    let mut chunks = response.into_body();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk
            .map_err(|error| match proxy_display_name.as_ref() {
                Some(proxy) => AttestedWorkerError::proxy_unavailable(proxy.clone(), error),
                None => AttestedWorkerError::upstream_transport(upstream_name, error),
            })
            .map_err(observe_http_error)?;
        bytes.extend_from_slice(chunk.as_ref());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn api_key_max_retry_stages(request: &CompletionRequest, endpoint: &ApiKeyProtocolEndpoint) -> usize {
    if endpoint.protocol == ApiKeyProtocol::Responses {
        1
    } else if endpoint.protocol == ApiKeyProtocol::Messages && api_key_is_claude_model(request) {
        2
    } else {
        0
    }
}

fn next_api_key_retry_body(
    request: &CompletionRequest,
    endpoint: &ApiKeyProtocolEndpoint,
    original_body: &SourceText,
    current_body: Option<&SourceText>,
    status: u16,
    response_body: &str,
    stage: &mut usize,
) -> AttestedWorkerResult<Option<SourceText>> {
    let max_stages = api_key_max_retry_stages(request, endpoint);
    while *stage < max_stages {
        let current_stage = *stage;
        *stage += 1;
        let candidate = api_key_retry_body(
            request,
            endpoint,
            original_body,
            status,
            response_body,
            current_stage,
        )?;
        if let Some(retry_body) = candidate
            && !fingerprint::source_text_json_eq(&retry_body, original_body)
            && !current_body
                .is_some_and(|current| fingerprint::source_text_json_eq(&retry_body, current))
        {
            return Ok(Some(retry_body));
        }
    }
    Ok(None)
}

pub(crate) async fn complete(
    http: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    credential_context: Option<SessionCredentialContext>,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let endpoint = endpoint(request)?;
    if operations::separate_operation(endpoint) {
        return operations::complete(http, credential, request, endpoint).await;
    }
    let original_body = compiled_body_source(request)?;
    let mut response = http
        .send(generation_request(endpoint, credential, request)?.source_body(&original_body))
        .await
        .map_err(observe_http_error)?;
    let mut current_body: Option<SourceText> = None;
    let mut inline_retried = false;
    let (raw_observed_at_transport, status, latency, headers, text) = {
        let mut stage = 0usize;
        loop {
            let raw_observed_at_transport = response.raw_observed_at_transport();
            let status = response.status();
            let latency = response.latency().clone();
            let headers = response.headers().clone();
            let text = response.text().map_err(observe_http_error)?;
            if (200..300).contains(&status) {
                if !inline_retried
                    && endpoint.protocol == ApiKeyProtocol::Responses
                    && let Some(retry_body) =
                        super::openai::service::retry_openai_body_after_inline_continuation_error(
                            request,
                            ChannelKind::ApiKey,
                            text.as_bytes(),
                            &original_body,
                        )
                        .map_err(observe_http_error)?
                {
                    inline_retried = true;
                    current_body = Some(retry_body.clone());
                    response = http
                        .send(
                            generation_request(endpoint, credential, request)?
                                .source_body(&retry_body),
                        )
                        .await
                        .map_err(observe_http_error)?;
                    continue;
                }
                break (raw_observed_at_transport, status, latency, headers, text);
            }
            let retry_body = next_api_key_retry_body(
                request,
                endpoint,
                &original_body,
                current_body.as_ref(),
                status,
                &text,
                &mut stage,
            )
            .map_err(observe_http_error)?;
            let Some(retry_body) = retry_body else {
                return Err(observe_http_error(failure_funnel::http_error_for_request(
                    request,
                    credential,
                    &credential.llm_provider_code,
                    status,
                    &text,
                    &headers,
                    raw_observed_at_transport,
                )));
            };
            current_body = Some(retry_body.clone());
            response = http
                .send(generation_request(endpoint, credential, request)?.source_body(&retry_body))
                .await
                .map_err(observe_http_error)?;
        }
    };
    let _ = status;
    let content_type = headers
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let content_is_sse = content_type
        .as_deref()
        .is_some_and(|value| value.to_ascii_lowercase().contains("text/event-stream"))
        || text
            .split(['\r', '\n'])
            .any(|line| line == "data" || line.starts_with("data:"));
    if serde_json::from_str::<Value>(&text).is_err() && !content_is_sse {
        return Err(observe_http_error(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
            "decode API Key response",
            "upstream completion response is not valid JSON",
        )));
    }
    let pinned = request.pinned_configuration().ok();
    let (completion, credentials) = adapt_json_completion(
        request,
        credential,
        endpoint.operation()?,
        text,
        content_type,
        extract_quota_windows_from_headers(pinned.as_ref(), &headers, now_unix_millis_best_effort()),
        raw_observed_at_transport,
    )
    .map_err(observe_http_error)?;
    if let Some(context) = credential_context {
        context.record(credentials).await.map_err(observe_http_error)?;
    }
    Ok(completion.with_latency(latency))
}

pub(crate) async fn complete_raw(
    http: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    target_protocol: ApiKeyProtocol,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let endpoint = endpoint_for_protocol(request, target_protocol)?;
    let operation = endpoint.operation()?;
    let body = compiled_body_source(request)?;
    let response = http
        .send(generation_request(endpoint, credential, request)?.source_body(&body))
        .await
        .map_err(observe_http_error)?;
    let raw_observed_at_transport = response.raw_observed_at_transport();
    let status = response.status();
    let latency = response.latency().clone();
    let headers = response.headers().clone();
    let text = response.text().map_err(observe_http_error)?;
    if !(200..300).contains(&status) {
        return Err(observe_http_error(failure_funnel::http_error_for_request(
            request,
            credential,
            &credential.llm_provider_code,
            status,
            &text,
            &headers,
            raw_observed_at_transport,
        )));
    }
    let protocol = match operation {
        AttestedWorkerProviderEndpoint::ClaudeMessages => "messages",
        AttestedWorkerProviderEndpoint::OpenAiResponses => "responses",
        _ => "chat",
    };
    if !raw_observed_at_transport {
        request.observed_upstream.set_response_headers(headers.clone());
        super::error_identity::observe_body(request, protocol, &text)?;
    }
    let content_is_sse = headers
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.to_ascii_lowercase().contains("text/event-stream"))
        || text
            .split(['\r', '\n'])
            .any(|line| line == "data" || line.starts_with("data:"));
    let content = if serde_json::from_str::<Value>(&text).is_ok() {
        text
    } else if content_is_sse {
        let wire_protocol = operation
            .wire_protocol()
            .unwrap_or(WireProtocol::OpenAiChatCompletions);
        let output = crate::infrastructure::compatibility::invoke_typed_owned::<ResponseTranslate>(
            request,
            ResponseTranslateInput {
                response_plan: None,
                upstream_protocol: wire_protocol,
                downstream_protocol: wire_protocol,
                content_is_sse: true,
                body: SourceText::from(text),
                response_headers: Vec::new(),
                buffered_projection: Some(BufferedProjection::RawJson),
            },
        )
        .map_err(observe_http_error)?;
        if let Some(err) = output.upstream_error.as_ref() {
            return Err(observe_http_error(
                completion_adapter::classify_canonical_upstream_error_with_headers(
                    request,
                    credential,
                    headers.clone(),
                    wire_protocol,
                    err,
                ),
            ));
        }
        output.body.as_str().to_string()
    } else {
        return Err(observe_http_error(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
            "decode API Key response",
            "upstream search response is not valid JSON",
        )));
    };
    let pinned = request.pinned_configuration().ok();
    Ok(UpstreamCompletion::text_with_content_type(
        content,
        Some("application/json".to_string()),
        request.observed_upstream.facts(),
        extract_quota_windows_from_headers(pinned.as_ref(), &headers, now_unix_millis_best_effort()),
    )
    .with_latency(latency)
    .with_transport(Some(http_transport())))
}

pub(crate) fn adapt_json_completion(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    operation: AttestedWorkerProviderEndpoint,
    text: String,
    content_type: Option<String>,
    quota_windows: Vec<QuotaWindowSnapshot>,
    raw_observed_at_transport: bool,
) -> AttestedWorkerResult<(UpstreamCompletion, primerouter_compat_contract::CredentialLedger)> {
    let protocol = match operation {
        AttestedWorkerProviderEndpoint::ClaudeMessages => "messages",
        AttestedWorkerProviderEndpoint::OpenAiResponses => "responses",
        _ => "chat",
    };
    if !raw_observed_at_transport {
        super::error_identity::observe_body(request, protocol, &text)?;
    }
    super::openai::service::record_image_request_context(request)?;
    completion_adapter::adapt_completion_response_with_credentials(
        request,
        credential,
        UpstreamCompletion::text_with_content_type(
            text,
            content_type.or_else(|| Some("application/json".to_string())),
            request.observed_upstream.facts(),
            quota_windows,
        )
        .with_transport(Some(http_transport())),
    )
}

fn wrap_api_key_stream(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    response: crate::infrastructure::http_transport::UpstreamHttpStreamingResponse,
) -> UpstreamCompletionStream {
    let raw_observed_at_transport = response.raw_observed_at_transport();
    let latency = response.latency().clone();
    let headers = response.headers().clone();
    let proxy_display_name = response.proxy_display_name().map(str::to_string);
    let stream_proxy_display_name = proxy_display_name.clone();
    let upstream_name = credential.llm_provider_code.clone();
    let pinned = request.pinned_configuration().ok();
    UpstreamCompletionStream {
        observe_raw_chunks: true,
        raw_observed_at_transport,
        executed_operation: request.upstream_operation(),
        content_type: headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string),
        quota_windows: extract_quota_windows_from_headers(
            pinned.as_ref(),
            &headers,
            now_unix_millis_best_effort(),
        ),
        response_headers: None,
        facts: request.observed_upstream.facts(),
        latency,
        transport: Some(http_transport()),
        proxy_display_name,
        delivery: CompletionStreamDelivery::new(request.observed_upstream.recorder().clone()),
        chunks: Box::pin(response.into_body().map(move |chunk| {
            chunk
                .map_err(|error| match stream_proxy_display_name.as_ref() {
                    Some(proxy) => AttestedWorkerError::proxy_unavailable(proxy.clone(), error),
                    None => AttestedWorkerError::upstream_transport(upstream_name.clone(), error),
                })
                .map_err(observe_http_error)
        })),
    }
}

pub(crate) async fn stream(
    http: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    credential_context: Option<SessionCredentialContext>,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    let endpoint = endpoint(request)?;
    super::openai::service::record_image_request_context(request)?;
    if operations::separate_operation(endpoint) {
        let streams_live = matches!(
            endpoint.protocol,
            ApiKeyProtocol::ImagesGenerations
                | ApiKeyProtocol::ImagesEdits
                | ApiKeyProtocol::GoogleStreamGenerateContent
        ) || (request.client_response_stream
            && matches!(
                endpoint.protocol,
                ApiKeyProtocol::AudioSpeech
                    | ApiKeyProtocol::AudioTranscriptions
                    | ApiKeyProtocol::AudioTranslations
                    | ApiKeyProtocol::GoogleInteractions
            ));
        if streams_live {
            return operations::stream(http, credential, request, endpoint).await;
        }
        return operations::complete(http, credential, request, endpoint)
            .await
            .map(|completion| {
                UpstreamCompletionStream::from_completion(
                    completion,
                    request.observed_upstream.recorder().clone(),
                )
            });
    }
    let original_body = compiled_body_source(request)?;
    let mut response = http
        .send_stream(generation_request(endpoint, credential, request)?.source_body(&original_body))
        .await
        .map_err(observe_http_error)?;
    let mut current_body: Option<SourceText> = None;
    let mut stage = 0usize;
    let response = loop {
        let status = response.status();
        if (200..300).contains(&status) {
            break response;
        }
        let raw_observed_at_transport = response.raw_observed_at_transport();
        let headers = response.headers().clone();
        let error_text =
            read_api_key_error_stream(&credential.llm_provider_code, response).await?;
        let retry_body = next_api_key_retry_body(
            request,
            endpoint,
            &original_body,
            current_body.as_ref(),
            status,
            &error_text,
            &mut stage,
        )
        .map_err(observe_http_error)?;
        let Some(retry_body) = retry_body else {
            return Err(observe_http_error(failure_funnel::http_error_for_request(
                request,
                credential,
                &credential.llm_provider_code,
                status,
                &error_text,
                &headers,
                raw_observed_at_transport,
            )));
        };
        current_body = Some(retry_body.clone());
        response = http
            .send_stream(generation_request(endpoint, credential, request)?.source_body(&retry_body))
            .await
            .map_err(observe_http_error)?;
    };
    let mut upstream_stream = wrap_api_key_stream(request, credential, response);
    if endpoint.protocol == ApiKeyProtocol::Responses {
        match super::openai::service::peek_responses_stream_continuation_retry(
            request,
            ChannelKind::ApiKey,
            &original_body,
            upstream_stream,
        )
        .await
        .map_err(observe_http_error)?
        {
            super::openai::service::ResponsesPreOutputPeek::Stream(stream) => {
                upstream_stream = stream;
            }
            super::openai::service::ResponsesPreOutputPeek::Retry(retry_body) => {
                let retry_response = http
                    .send_stream(
                        generation_request(endpoint, credential, request)?.source_body(&retry_body),
                    )
                    .await
                    .map_err(observe_http_error)?;
                let retry_status = retry_response.status();
                if !(200..300).contains(&retry_status) {
                    let raw_observed_at_transport = retry_response.raw_observed_at_transport();
                    let headers = retry_response.headers().clone();
                    let error_text =
                        read_api_key_error_stream(&credential.llm_provider_code, retry_response)
                            .await?;
                    return Err(observe_http_error(failure_funnel::http_error_for_request(
                        request,
                        credential,
                        &credential.llm_provider_code,
                        retry_status,
                        &error_text,
                        &headers,
                        raw_observed_at_transport,
                    )));
                }
                upstream_stream = wrap_api_key_stream(request, credential, retry_response);
            }
        }
    }
    completion_adapter::adapt_completion_stream_from_upstream(
        request,
        credential,
        upstream_stream,
        credential_context,
    )
    .map_err(observe_http_error)
}

pub(crate) async fn probe(
    http: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    context: &RequestFingerprintContext,
) -> shared::UpstreamAccountProbe {
    probe_key(
        http,
        &credential.channel_id,
        &credential.llm_provider_code,
        &credential.channel_code,
        &credential.access_token,
        context,
    )
    .await
}

pub(crate) async fn probe_key(
    http: &UpstreamHttpClient,
    channel_id: &str,
    provider: &str,
    channel_code: &str,
    key: &str,
    context: &RequestFingerprintContext,
) -> shared::UpstreamAccountProbe {
    let failure = |message| {
        shared::UpstreamAccountProbe::network_failure(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
            "probe API Key channel",
            message,
        ))
    };
    let Some(config) = context.execution.as_ref() else {
        return failure("execution configuration missing");
    };
    let result = async {
        validate_config(config)?;
        let endpoints_list = config
            .endpoints
            .iter()
            .map(|endpoint| endpoint.protocol.capability_endpoint_name())
            .collect::<Vec<_>>();
        let Some(url) = config.models_url.as_deref() else {
            http.probe_connection(&config.default_endpoint()?.url, Default::default())
                .await?;
            let mut probe = shared::UpstreamAccountProbe::successful_with_scope(
                Vec::new(),
                false,
                crate::domain::account_status::AccountSuccessScope::Connectivity,
            );
            probe.capabilities_json = Some(
                json!({
                    "schemaVersion": 1, "provider": provider,
                    "models": config.configured_models, "endpoints": endpoints_list,
                    "source": "platform-configured", "credentialVerified": false,
                    "generationVerified": false, "probeEvidence": "tls-only",
                    "features": {"responsesWebSocket": config.endpoints.iter().any(|endpoint| endpoint.protocol == ApiKeyProtocol::ResponsesWebsocket)}
                })
                .to_string(),
            );
            return Ok(probe);
        };
        let auth = config
            .models_auth
            .expect("validated models authentication");
        let mut discovery = authenticated(UpstreamHttpRequest::get(url), auth, key)?;
        if config
            .endpoints
            .iter()
            .any(|endpoint| endpoint.protocol == ApiKeyProtocol::ClaudeModels && endpoint.url == url)
        {
            let headers = resolve_api_key_static_headers(
                &context.pinned_compatibility()?,
                ApiKeyProtocol::ClaudeModels,
            )?;
            discovery = discovery.headers(headers);
        }
        let response = http.send_probe(discovery).await?;
        let pinned = context.pinned_compatibility().ok();
        let is_google_models = config
            .endpoints
            .iter()
            .any(|endpoint| endpoint.protocol == ApiKeyProtocol::GoogleModels);
        let mut probe = shared::account_probe_from_response_with_capabilities(
            pinned.as_ref(),
            channel_id,
            provider,
            channel_code,
            PartnerCredentialAuthMode::ApiKey,
            Some(key),
            response,
            |body| {
                if is_google_models
                    && let Some(models) = extract_google_models_list(body)
                {
                    if models.is_empty() {
                        return Err(shared::CapabilitySnapshotError::EmptyModelList);
                    }
                    return Ok(json!({
                        "schemaVersion": 1,
                        "provider": provider,
                        "models": models,
                        "endpoints": endpoints_list,
                        "source": "upstream-model-discovery",
                        "credentialVerified": auth != ApiKeyEndpointAuth::None,
                        "generationVerified": false,
                    })
                    .to_string());
                }
                let snapshot = shared::model_capability_snapshot_json(
                    context,
                    body,
                    provider,
                    "upstream-model-discovery",
                    &endpoints_list,
                )?;
                let mut snapshot: Value = serde_json::from_str(&snapshot).map_err(|error| {
                    shared::CapabilitySnapshotError::Serialization(error.to_string())
                })?;
                snapshot["credentialVerified"] = json!(auth != ApiKeyEndpointAuth::None);
                snapshot["generationVerified"] = json!(false);
                Ok(snapshot.to_string())
            },
        )
        .await;
        probe.success_scope = if auth == ApiKeyEndpointAuth::None {
            crate::domain::account_status::AccountSuccessScope::Connectivity
        } else {
            crate::domain::account_status::AccountSuccessScope::Auth
        };
        Ok::<_, AttestedWorkerError>(probe)
    }
    .await;
    result.unwrap_or_else(shared::UpstreamAccountProbe::network_failure)
}

fn extract_google_models_list(body: &str) -> Option<Vec<String>> {
    let parsed: Value = serde_json::from_str(body).ok()?;
    let models = parsed.get("models")?.as_array()?;
    let mut ids = Vec::new();
    for item in models {
        let Some(name) = item.get("name").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        let model_id = name.strip_prefix("models/").unwrap_or(name).trim();
        if !model_id.is_empty() && !ids.iter().any(|existing| existing == model_id) {
            ids.push(model_id.to_string());
        }
    }
    Some(ids)
}
