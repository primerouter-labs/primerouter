use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::{
    AttestedWorkerApiStatus, AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{
    ErrorClassifier, VendorQuotaSource, extract_quota_windows_from_headers,
    now_unix_millis_best_effort,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::infrastructure::http_transport::{
    UpstreamHttpClient, UpstreamHttpRequest, UpstreamHttpResponse, UpstreamHttpStreamingResponse,
    UpstreamTransportFingerprint,
};
use crate::infrastructure::provider::endpoints;
use crate::infrastructure::provider::error_identity::ObservationSource;
use crate::infrastructure::provider::failure_funnel;
use crate::infrastructure::provider::fingerprint::{self, claude as claude_fingerprint};
use crate::infrastructure::provider::shared::{
    UpstreamAccountProbe, account_probe_from_response_with_capabilities,
    account_probe_from_response_with_vendor_quota, model_capability_snapshot_json,
    validated_single_segment_upstream_path,
};
use crate::infrastructure::provider::standard_serving;
use crate::ports::completion::{UpstreamCompletion, UpstreamCompletionStream};
use futures_util::StreamExt;
use primerouter_compat_contract::{
    ChannelKind, ProviderId, TargetTransportKind, WireProtocol,
    auxiliary::{AuxiliaryOperation, EndpointParams, ResolveEndpointInput},
    request::{RecoverRetry, RecoverRetryInput, RetryRecoveryTrigger},
    source::SourceText,
};
use primerouter_trust::{
    PartnerCredentialAuthMode, UsageReceiptLatencyMetrics, UsageReceiptTransport,
};
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderValue};

pub(crate) async fn complete_provider_request(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    match endpoint_or_default(request) {
        AttestedWorkerProviderEndpoint::ClaudeMessages => {
            post_anthropic_json(http_client, credential, request).await
        }
        AttestedWorkerProviderEndpoint::ClaudeModels => {
            get_anthropic_models(http_client, credential, request).await
        }
        AttestedWorkerProviderEndpoint::ClaudeOauthUsage => {
            get_anthropic_oauth_usage(http_client, credential, request).await
        }
        AttestedWorkerProviderEndpoint::ClaudeOrganizations => {
            get_claude_organizations(http_client, credential, request).await
        }
        endpoint => Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ClaudeEndpointUnsupported,
            "dispatch Claude request",
            format!("unsupported Claude endpoint {endpoint:?}"),
        )),
    }
}

pub(crate) async fn complete_messages(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    complete_provider_request(http_client, credential, request).await
}

pub(crate) async fn complete_messages_stream(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    match endpoint_or_default(request) {
        AttestedWorkerProviderEndpoint::ClaudeMessages => {
            if !body_stream_requested(request)? {
                return Ok(UpstreamCompletionStream::from_completion(
                    complete_provider_request(http_client, credential, request).await?,
                    request.observed_upstream.recorder().clone(),
                ));
            }
            post_anthropic_json_stream(http_client, credential, request).await
        }
        _ => Ok(UpstreamCompletionStream::from_completion(
            complete_provider_request(http_client, credential, request).await?,
            request.observed_upstream.recorder().clone(),
        )),
    }
}

pub(crate) async fn probe_account(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request_fingerprint: Option<&RequestFingerprintContext>,
    progress: Option<&dyn crate::ports::probe_progress::ProbeProgress>,
) -> UpstreamAccountProbe {
    use crate::ports::probe_progress::{ProbeStage, ProbeState, finish, report};
    if credential.auth_mode != PartnerCredentialAuthMode::ApiKey
        && let Err(reason) = claude_fingerprint::require_claude_code_fingerprint_context(
            credential,
            request_fingerprint,
        )
    {
        return UpstreamAccountProbe::network_failure(reason);
    }
    if should_probe_claude_oauth_usage(credential.auth_mode) {
        report(progress, ProbeStage::Quota, ProbeState::Running).await;
        let health = probe_claude_oauth_usage(http_client, credential, request_fingerprint).await;
        finish(
            progress,
            ProbeStage::Quota,
            health.successful,
            health.failure.as_ref(),
        )
        .await;
        if !health.successful {
            return health;
        }
        report(progress, ProbeStage::Capabilities, ProbeState::Running).await;
        let mut capabilities =
            probe_claude_models(http_client, credential, request_fingerprint).await;
        finish(
            progress,
            ProbeStage::Capabilities,
            capabilities.successful,
            capabilities.failure.as_ref(),
        )
        .await;
        if capabilities.quota_windows.is_empty() {
            capabilities.quota_windows = health.quota_windows;
            capabilities.quota_windows_authoritative = health.quota_windows_authoritative;
        }
        return capabilities;
    }
    report(progress, ProbeStage::Quota, ProbeState::Skipped).await;
    report(progress, ProbeStage::Capabilities, ProbeState::Running).await;
    let result = probe_claude_models(http_client, credential, request_fingerprint).await;
    finish(
        progress,
        ProbeStage::Capabilities,
        result.successful,
        result.failure.as_ref(),
    )
    .await;
    result
}

pub(crate) async fn probe_account_usage(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request_fingerprint: Option<&RequestFingerprintContext>,
) -> UpstreamAccountProbe {
    if credential.auth_mode != PartnerCredentialAuthMode::ApiKey
        && let Err(reason) = claude_fingerprint::require_claude_code_fingerprint_context(
            credential,
            request_fingerprint,
        )
    {
        return UpstreamAccountProbe::network_failure(reason);
    }
    if should_probe_claude_oauth_usage(credential.auth_mode) {
        return probe_claude_oauth_usage(http_client, credential, request_fingerprint).await;
    }
    UpstreamAccountProbe::from_failure_decision(
        ErrorClassifier::classify_status(
            AttestedWorkerApiStatus::Runtime(
                AttestedWorkerRuntimeStatus::AccountUsageProbeUnsupported,
            ),
            "The upstream account does not expose a queryable usage endpoint",
        ),
        Vec::new(),
        false,
    )
}

async fn probe_claude_models(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request_fingerprint: Option<&RequestFingerprintContext>,
) -> UpstreamAccountProbe {
    let pinned = match request_fingerprint.observation_configuration() {
        Ok(pinned) => pinned,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let upstream_request = if credential.auth_mode == PartnerCredentialAuthMode::ApiKey {
        let url = match endpoints::credential_url(
            credential,
            request_fingerprint,
            AuxiliaryOperation::Models,
        ) {
            Ok(url) => url,
            Err(error) => return UpstreamAccountProbe::network_failure(error),
        };
        public_anthropic_headers(credential, &pinned)
            .map(|headers| UpstreamHttpRequest::get(url).headers(headers))
    } else {
        match claude_fingerprint::ClaudeFingerprintPolicy::for_context(
            credential,
            request_fingerprint,
        )
        .resolve_endpoint(AuxiliaryOperation::Models, EndpointParams::default())
        {
            Ok((resolved, headers, transport)) => Ok(UpstreamHttpRequest::get(resolved.url)
                .headers(headers)
                .transport_profile(transport)
                .fingerprint_pool_partition_for_credential(credential)),
            Err(error) => Err(error),
        }
    };
    let upstream_request = match upstream_request {
        Ok(request) => request,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let response = match http_client.send(upstream_request).await {
        Ok(response) => response,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    account_probe_from_response_with_capabilities(
        Some(&pinned),
        &credential.channel_id,
        &credential.llm_provider_code,
        &credential.channel_code,
        credential.auth_mode,
        Some(credential.access_token.as_str()),
        response,
        |body| {
            use crate::domain::api_key_execution::ModelCapabilityEndpoint;
            model_capability_snapshot_json(
                &pinned,
                body,
                primerouter_compat_contract::ProviderId::Anthropic.as_str(),
                "anthropic_models",
                &[
                    ModelCapabilityEndpoint::Messages,
                    ModelCapabilityEndpoint::Models,
                ],
            )
        },
    )
    .await
}

fn should_probe_claude_oauth_usage(auth_mode: PartnerCredentialAuthMode) -> bool {
    auth_mode == PartnerCredentialAuthMode::ClaudeOAuth
}

async fn probe_claude_oauth_usage(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request_fingerprint: Option<&RequestFingerprintContext>,
) -> UpstreamAccountProbe {
    let pinned = match request_fingerprint.observation_configuration() {
        Ok(pinned) => pinned,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let (resolved, headers, transport) = match claude_fingerprint::ClaudeFingerprintPolicy::for_context(
        credential,
        request_fingerprint,
    )
    .resolve_endpoint(AuxiliaryOperation::OAuthUsage, EndpointParams::default())
    {
        Ok(parts) => parts,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let response = match http_client
        .send(
            UpstreamHttpRequest::get(resolved.url)
                .headers(headers)
                .transport_profile(transport)
                .fingerprint_pool_partition_for_credential(credential),
        )
        .await
    {
        Ok(response) => response,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    account_probe_from_response_with_vendor_quota(
        &pinned,
        &credential.channel_id,
        &credential.llm_provider_code,
        &credential.channel_code,
        credential.auth_mode,
        Some(credential.access_token.as_str()),
        VendorQuotaSource::ClaudeOAuth,
        response,
    )
    .await
}

fn endpoint_or_default(request: &CompletionRequest) -> AttestedWorkerProviderEndpoint {
    request
        .upstream_operation()
        .unwrap_or(AttestedWorkerProviderEndpoint::ClaudeMessages)
}

pub(crate) fn public_anthropic_headers(
    credential: &StoredPartnerCredential,
    pinned: &crate::domain::compatibility::PinnedFingerprintBundle,
) -> AttestedWorkerResult<HeaderMap> {
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-api-key",
        HeaderValue::from_str(&credential.access_token).map_err(|_| {
            AttestedWorkerError::claude_fingerprint_unsupported(
                "api-key-header",
                "invalid API Key header",
            )
        })?,
    );
    if let Ok(resolved) = endpoints::resolve_pinned(
        pinned,
        &ResolveEndpointInput {
            provider: ProviderId::Anthropic,
            channel: ChannelKind::ApiKey,
            operation: AuxiliaryOperation::Messages,
            surface: None,
            platform: None,
            model: None,
            params: EndpointParams::default(),
        },
    ) {
        headers.extend(fingerprint::headers_from_wire(&resolved.static_headers)?);
    }
    Ok(headers)
}

fn compiled_claude_request(
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<(String, HeaderMap, SourceText, Option<UpstreamTransportFingerprint>)> {
    let compiled = request.compiled_request.as_ref().ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionIngressJsonRequired,
            "read compiled Claude request",
            "compiled Claude request is missing",
        )
    })?;
    let mut headers = fingerprint::headers_from_wire(&compiled.outbound.headers)?;
    if credential.auth_mode == PartnerCredentialAuthMode::ApiKey {
        let public_headers = public_anthropic_headers(credential, &request.pinned_configuration()?)?;
        for (name, value) in public_headers {
            if let Some(name) = name {
                headers.entry(name).or_insert(value);
            }
        }
        let url = if !compiled.outbound.url.trim().is_empty() {
            compiled.outbound.url.trim_end_matches("?beta=true").to_string()
        } else {
            endpoints::request_url(request, AuxiliaryOperation::Messages)?
                .trim_end_matches("?beta=true")
                .to_string()
        };
        return Ok((url, headers, compiled.outbound.body.clone(), None));
    }
    let context = claude_fingerprint::ClaudeFingerprintPolicy::for_request(credential, request)
        .require_context()?;
    fingerprint::bind_runtime_headers(
        &compiled.transport,
        Some(credential.access_token.trim()),
        None,
        None,
        &mut headers,
    )?;
    let pinned = request.pinned_configuration()?;
    let transport = fingerprint::compile_configured_transport(
        &pinned.0,
        ProviderId::Anthropic,
        ChannelKind::ClaudeOauth,
        AuxiliaryOperation::Messages,
        Some(request.model()),
        context.platform,
        Some(context.client_surface()),
        &compiled.transport,
    )?;
    let url = if !compiled.outbound.url.trim().is_empty() {
        compiled.outbound.url.clone()
    } else {
        endpoints::request_url(request, AuxiliaryOperation::Messages)?
    };
    Ok((url, headers, compiled.outbound.body.clone(), Some(transport)))
}

fn build_claude_http_request(
    url: &str,
    headers: HeaderMap,
    body: &SourceText,
    transport: Option<UpstreamTransportFingerprint>,
    credential: &StoredPartnerCredential,
) -> AttestedWorkerResult<UpstreamHttpRequest> {
    let mut req = UpstreamHttpRequest::post(url.to_string())
        .headers(headers)
        .header("content-type", "application/json")?
        .source_body(body);
    if let Some(transport) = transport {
        req = req
            .transport_profile(transport)
            .fingerprint_pool_partition_for_credential(credential);
    }
    Ok(req)
}

async fn post_anthropic_json(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let (url, headers, original_body, transport) = compiled_claude_request(credential, request)?;
    let mut response = http_client
        .send(build_claude_http_request(
            &url,
            headers.clone(),
            &original_body,
            transport.clone(),
            credential,
        )?)
        .await
        .map_err(observe_claude_http_error)?;
    let mut current_body: Option<SourceText> = None;
    let triggers = [
        RetryRecoveryTrigger::ClaudeThinkingSignatureInvalid,
        RetryRecoveryTrigger::ClaudeToolSignatureInvalid,
    ];
    let mut trigger_idx = 0usize;
    loop {
        let status = response.status();
        let response_headers = response.headers().clone();
        let latency = response.latency().clone();
        let raw_observed_at_transport = response.raw_observed_at_transport();
        let response_body = response.text().map_err(observe_claude_http_error)?;
        let mut next_retry: Option<SourceText> = None;
        while trigger_idx < triggers.len() {
            let trigger = triggers[trigger_idx];
            trigger_idx += 1;
            let candidate = anthropic_retry_body(
                credential,
                request,
                &original_body,
                status,
                &response_body,
                trigger,
            )?;
            if let Some(retry_body) = candidate
                && !fingerprint::source_text_json_eq(&retry_body, &original_body)
                && !current_body
                    .as_ref()
                    .is_some_and(|current| fingerprint::source_text_json_eq(&retry_body, current))
            {
                next_retry = Some(retry_body);
                break;
            }
        }
        let Some(retry_body) = next_retry else {
            return completion_from_parts(
                "Claude messages",
                status,
                response_headers,
                response_body,
                credential,
                request,
                latency,
                raw_observed_at_transport,
            )
            .map_err(observe_claude_http_error);
        };
        current_body = Some(retry_body.clone());
        response = http_client
            .send(build_claude_http_request(
                &url,
                headers.clone(),
                &retry_body,
                transport.clone(),
                credential,
            )?)
            .await
            .map_err(observe_claude_http_error)?;
    }
}

async fn post_anthropic_json_stream(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    let (url, headers, original_body, transport) = compiled_claude_request(credential, request)?;
    let mut response = http_client
        .send_stream(build_claude_http_request(
            &url,
            headers.clone(),
            &original_body,
            transport.clone(),
            credential,
        )?)
        .await
        .map_err(observe_claude_http_error)?;
    let mut current_body: Option<SourceText> = None;
    let triggers = [
        RetryRecoveryTrigger::ClaudeThinkingSignatureInvalid,
        RetryRecoveryTrigger::ClaudeToolSignatureInvalid,
    ];
    let mut trigger_idx = 0usize;
    loop {
        if response.status() != 400 || trigger_idx >= triggers.len() {
            return streaming_completion_from_response(
                "Claude messages",
                response,
                credential,
                request,
            )
            .await
            .map_err(observe_claude_http_error);
        }
        let raw_observed_at_transport = response.raw_observed_at_transport();
        let status = response.status();
        let response_headers = response.headers().clone();
        let response_body = read_claude_error_stream("Claude messages", response).await?;
        let mut next_retry: Option<SourceText> = None;
        while trigger_idx < triggers.len() {
            let trigger = triggers[trigger_idx];
            trigger_idx += 1;
            let candidate = anthropic_retry_body(
                credential,
                request,
                &original_body,
                status,
                &response_body,
                trigger,
            )?;
            if let Some(retry_body) = candidate
                && !fingerprint::source_text_json_eq(&retry_body, &original_body)
                && !current_body
                    .as_ref()
                    .is_some_and(|current| fingerprint::source_text_json_eq(&retry_body, current))
            {
                next_retry = Some(retry_body);
                break;
            }
        }
        let Some(retry_body) = next_retry else {
            return Err(observe_claude_http_error(
                failure_funnel::http_error_for_request(
                    request,
                    credential,
                    "Claude messages",
                    status,
                    &response_body,
                    &response_headers,
                    raw_observed_at_transport,
                ),
            ));
        };
        current_body = Some(retry_body.clone());
        response = http_client
            .send_stream(build_claude_http_request(
                &url,
                headers.clone(),
                &retry_body,
                transport.clone(),
                credential,
            )?)
            .await
            .map_err(observe_claude_http_error)?;
    }
}

async fn read_claude_error_stream(
    upstream_name: &str,
    response: UpstreamHttpStreamingResponse,
) -> AttestedWorkerResult<String> {
    let proxy_display_name = response.proxy_display_name().map(str::to_string);
    let mut body = response.into_body();
    let mut bytes = Vec::new();
    while let Some(chunk) = body.next().await {
        let chunk = chunk
            .map_err(|error| match proxy_display_name.as_ref() {
                Some(proxy) => AttestedWorkerError::proxy_unavailable(proxy.clone(), error),
                None => AttestedWorkerError::upstream_transport(upstream_name, error),
            })
            .map_err(observe_claude_http_error)?;
        bytes.extend_from_slice(chunk.as_ref());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

async fn streaming_completion_from_response(
    upstream_name: &str,
    response: UpstreamHttpStreamingResponse,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    let raw_observed_at_transport = response.raw_observed_at_transport();
    let status = response.status();
    let headers = response.headers().clone();
    let latency = response.latency().clone();
    let pinned = request.pinned_configuration().ok();
    let quota_windows = extract_quota_windows_from_headers(
        pinned.as_ref(),
        &headers,
        now_unix_millis_best_effort(),
    );
    let proxy_display_name = response.proxy_display_name().map(str::to_string);
    let mut body = response.into_body();
    if !(200..300).contains(&status) {
        let mut bytes = Vec::new();
        while let Some(chunk) = body.next().await {
            let chunk = chunk
                .map_err(|error| match proxy_display_name.as_ref() {
                    Some(proxy) => AttestedWorkerError::proxy_unavailable(proxy.clone(), error),
                    None => AttestedWorkerError::upstream_transport(upstream_name, error),
                })
                .map_err(observe_claude_http_error)?;
            bytes.extend_from_slice(chunk.as_ref());
        }
        let body_text = String::from_utf8_lossy(&bytes);
        return Err(observe_claude_http_error(
            failure_funnel::http_error_for_request(
                request,
                credential,
                upstream_name,
                status,
                &body_text,
                &headers,
                raw_observed_at_transport,
            ),
        ));
    }
    let content_type = headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let upstream_name = upstream_name.to_string();
    let stream_proxy_display_name = proxy_display_name.clone();
    let chunks = body.map(move |chunk| {
        chunk.map_err(|error| match stream_proxy_display_name.as_ref() {
            Some(proxy) => AttestedWorkerError::proxy_unavailable(proxy.clone(), error),
            None => AttestedWorkerError::upstream_transport(upstream_name.clone(), error),
        })
    });
    Ok(UpstreamCompletionStream {
        observe_raw_chunks: true,
        raw_observed_at_transport,
        executed_operation: None,
        content_type,
        quota_windows,
        response_headers: None,
        facts: request.observed_upstream.facts(),
        latency,
        transport: Some(claude_http_transport()),
        proxy_display_name,
        delivery: crate::ports::completion::CompletionStreamDelivery::new(
            request.observed_upstream.recorder().clone(),
        ),
        chunks: Box::pin(chunks),
    })
}

async fn get_anthropic_models(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let upstream_path = validated_single_segment_upstream_path(
        request.operation_path().as_deref(),
        "Claude models",
    )?;
    if credential.auth_mode == PartnerCredentialAuthMode::ApiKey {
        let base = endpoints::request_url(request, AuxiliaryOperation::Models)?;
        let url = match upstream_path {
            Some(path) => format!("{base}{path}"),
            None => base,
        };
        let response = http_client
            .send(
                UpstreamHttpRequest::get(url).headers(public_anthropic_headers(
                    credential,
                    &request.pinned_configuration()?,
                )?),
            )
            .await
            .map_err(observe_claude_http_error)?;
        return completion_from_response("Claude models", response, credential, request).await;
    }
    let (resolved, headers, transport) =
        claude_fingerprint::ClaudeFingerprintPolicy::for_request(credential, request)
            .resolve_endpoint(AuxiliaryOperation::Models, EndpointParams::default())?;
    let url = match upstream_path {
        Some(path) => format!("{}{path}", resolved.url),
        None => resolved.url,
    };
    let response = http_client
        .send(
            UpstreamHttpRequest::get(url)
                .headers(headers)
                .transport_profile(transport)
                .fingerprint_pool_partition_for_credential(credential),
        )
        .await
        .map_err(observe_claude_http_error)?;
    completion_from_response("Claude models", response, credential, request).await
}

async fn get_anthropic_oauth_usage(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let (resolved, headers, transport) =
        claude_fingerprint::ClaudeFingerprintPolicy::for_request(credential, request)
            .resolve_endpoint(AuxiliaryOperation::OAuthUsage, EndpointParams::default())?;
    let response = http_client
        .send(
            UpstreamHttpRequest::get(resolved.url)
                .headers(headers)
                .transport_profile(transport)
                .fingerprint_pool_partition_for_credential(credential),
        )
        .await
        .map_err(observe_claude_http_error)?;
    completion_from_response("Claude OAuth usage", response, credential, request).await
}

async fn get_claude_organizations(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let (resolved, mut headers, transport) =
        claude_fingerprint::ClaudeFingerprintPolicy::for_request(credential, request)
            .resolve_endpoint(AuxiliaryOperation::Organizations, EndpointParams::default())?;
    headers.insert(
        "cookie",
        HeaderValue::from_str(&format!("sessionKey={}", credential.access_token))?,
    );
    let response = http_client
        .send(
            UpstreamHttpRequest::get(resolved.url)
                .headers(headers)
                .transport_profile(transport)
                .fingerprint_pool_partition_for_credential(credential),
        )
        .await
        .map_err(observe_claude_http_error)?;
    completion_from_response("Claude organizations", response, credential, request).await
}

async fn completion_from_response(
    upstream_name: &str,
    response: UpstreamHttpResponse,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let latency = response.latency().clone();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.text().map_err(observe_claude_http_error)?;
    completion_from_parts(
        upstream_name,
        status,
        headers,
        body,
        credential,
        request,
        latency,
        response.raw_observed_at_transport(),
    )
    .map_err(observe_claude_http_error)
}

#[allow(clippy::too_many_arguments)]
fn completion_from_parts(
    upstream_name: &str,
    status: u16,
    headers: HeaderMap,
    body: String,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    latency: UsageReceiptLatencyMetrics,
    raw_observed_at_transport: bool,
) -> AttestedWorkerResult<UpstreamCompletion> {
    if !(200..300).contains(&status) {
        return Err(failure_funnel::http_error_for_request(
            request,
            credential,
            upstream_name,
            status,
            &body,
            &headers,
            raw_observed_at_transport,
        ));
    }
    if !raw_observed_at_transport {
        request.observed_upstream.set_response_headers(headers.clone());
        crate::infrastructure::provider::error_identity::observe_body(
            request,
            crate::domain::error_classifier::ObservationProtocol::Messages,
            &body,
        )?;
    }
    // Single-pass ABI v1 response translation: preserve raw SSE content & content-type so
    // `dispatch.rs` runs ONE `response.translate` (`content_is_sse: true`) without double conversion.
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let pinned = request.pinned_configuration().ok();
    Ok(UpstreamCompletion::text_with_content_type(
        body,
        content_type,
        request.observed_upstream.facts(),
        extract_quota_windows_from_headers(pinned.as_ref(), &headers, now_unix_millis_best_effort()),
    )
    .with_latency(latency)
    .with_transport(Some(claude_http_transport())))
}

fn claude_http_transport() -> UsageReceiptTransport {
    UsageReceiptTransport::http_only(primerouter_trust::ReceiptTransportFamily::ClaudeHttp)
}

fn observe_claude_http_error(error: AttestedWorkerError) -> AttestedWorkerError {
    error.with_observed_transport(claude_http_transport())
}

fn body_stream_requested(request: &CompletionRequest) -> AttestedWorkerResult<bool> {
    let body = request
        .compiled_request
        .as_ref()
        .map(|c| &c.outbound.body)
        .or(request.wire.body_json.as_ref())
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionIngressJsonRequired,
                "read compiled Claude request",
                "compiled JSON request body is required",
            )
        })?;
    let parsed = primerouter_public_api::RequestJson::parse_source(body).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::ClaudeRequestJsonInvalid,
            "parse compiled Claude request JSON",
            error,
        )
    })?;
    Ok(parsed
        .get("stream")
        .and_then(|value| value.as_bool())
        .unwrap_or(false))
}

fn anthropic_retry_body(
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    body: &SourceText,
    status: u16,
    response_body: &str,
    trigger: RetryRecoveryTrigger,
) -> AttestedWorkerResult<Option<SourceText>> {
    if status != 400 {
        return Ok(None);
    }
    let channel = if credential.auth_mode == PartnerCredentialAuthMode::ApiKey {
        ChannelKind::ApiKey
    } else {
        ChannelKind::ClaudeOauth
    };
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<RecoverRetry>(
        request,
        RecoverRetryInput {
            channel,
            protocol: WireProtocol::AnthropicMessages,
            transport: TargetTransportKind::Http,
            body: body.clone(),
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
