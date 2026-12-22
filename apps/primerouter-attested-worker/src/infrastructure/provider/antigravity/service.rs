use crate::application::config::AttestedWorkerConfig;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::{
    AttestedWorkerApiStatus, AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{
    ErrorClassifier, HttpFailureContext, QuotaWindowSnapshot, extract_quota_windows_from_headers,
    now_unix_millis_best_effort,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::infrastructure::http_transport::{
    UpstreamHttpClient, UpstreamHttpRequest, UpstreamHttpResponse, UpstreamHttpStreamingResponse,
    UpstreamTransportFingerprint,
};
use crate::infrastructure::provider::antigravity::account::{
    extract_project_id, load_code_assist_for_payload,
};
use crate::infrastructure::provider::antigravity::quota;
use crate::infrastructure::provider::endpoints;
use crate::infrastructure::provider::failure_funnel;
use crate::infrastructure::provider::fingerprint::{
    self, antigravity as antigravity_fingerprint,
};
use crate::infrastructure::provider::shared::{
    CapabilitySnapshotError, UpstreamAccountProbe, account_probe_from_response_with_capabilities,
    model_capability_snapshot_json,
};
use crate::ports::completion::{UpstreamCompletion, UpstreamCompletionStream};
use futures_util::StreamExt;
use primerouter_compat_contract::{
    ChannelKind, ProviderId, TargetTransportKind,
    auxiliary::AuxiliaryOperation,
    source::SourceText,
};
use primerouter_trust::{UsageReceiptLatencyMetrics, UsageReceiptTransport};
use reqwest::header::{CONTENT_TYPE, HeaderMap};
use serde_json::{Value, json};
use tonic::transport::Channel;

pub(crate) async fn complete_web_search(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    use_web_search_profile: bool,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let operation = if use_web_search_profile {
        AuxiliaryOperation::WebSearch
    } else {
        AuxiliaryOperation::GenerateContent
    };
    let model = (!use_web_search_profile).then_some(request.model().as_str());
    let policy =
        antigravity_fingerprint::AntigravityFingerprintPolicy::for_request(credential, request);
    let (resolved, headers, transport) = policy.resolve_endpoint(operation, model)?;
    let wire_body = request_body(request)?;
    if !request.skip_companion_session {
        let guard = crate::infrastructure::compat_session::on_standalone_http_turn_preparing(
            worker_config,
            relay_channel,
            credential,
            request,
            &wire_body,
            fingerprint::noncredential_wire_headers(&headers),
            None,
            TargetTransportKind::Http,
        )
        .await;
        request.attach_compat_turn_guard(guard);
    }
    let response = http_client
        .send(
            UpstreamHttpRequest::post(resolved.url)
                .headers(headers)
                .source_body(&wire_body)
                .transport_profile(transport)
                .fingerprint_pool_partition_for_credential(credential),
        )
        .await
        .map_err(observe_antigravity_http_error)?;
    completion_from_response("Antigravity", response, credential, request)
        .await
        .map_err(observe_antigravity_http_error)
}

pub(crate) async fn complete_generate(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let endpoint = endpoint_or_default(request);
    match endpoint {
        AttestedWorkerProviderEndpoint::AntigravityStreamGenerateContent => {
            let (headers, wire_body, transport, url) = compiled_generation_request(
                credential,
                request,
                AuxiliaryOperation::StreamGenerateContent,
            )?;
            let response = http_client
                .send_stream(
                    UpstreamHttpRequest::post(url)
                        .headers(headers)
                        .source_body(&wire_body)
                        .transport_profile(transport)
                        .fingerprint_pool_partition_for_credential(credential),
                )
                .await
                .map_err(observe_antigravity_http_error)?;
            buffered_completion_from_stream_response("Antigravity", response, credential, request)
                .await
                .map_err(observe_antigravity_http_error)
        }
        AttestedWorkerProviderEndpoint::AntigravityGenerateContent => {
            let (headers, wire_body, transport, url) = compiled_generation_request(
                credential,
                request,
                AuxiliaryOperation::GenerateContent,
            )?;
            let response = http_client
                .send(
                    UpstreamHttpRequest::post(url)
                        .headers(headers)
                        .source_body(&wire_body)
                        .transport_profile(transport)
                        .fingerprint_pool_partition_for_credential(credential),
                )
                .await
                .map_err(observe_antigravity_http_error)?;
            completion_from_response("Antigravity", response, credential, request)
                .await
                .map_err(observe_antigravity_http_error)
        }
        endpoint => {
            let Some(op) = antigravity_fingerprint::operation_selector(endpoint) else {
                return Err(AttestedWorkerError::UnsupportedLlmProvider {
                    llm_provider_code: request.llm_provider_code().clone(),
                    realtime: false,
                });
            };
            let policy = antigravity_fingerprint::AntigravityFingerprintPolicy::for_request(
                credential, request,
            );
            let (resolved, headers, transport) = policy.resolve_endpoint(op, None)?;
            let upstream_req = match endpoint {
                AttestedWorkerProviderEndpoint::AntigravityUserInfo => {
                    UpstreamHttpRequest::get(resolved.url)
                }
                _ => {
                    let wire_body = request_body_or_empty(request);
                    UpstreamHttpRequest::post(resolved.url).source_body(&wire_body)
                }
            }
            .headers(headers)
            .transport_profile(transport)
            .fingerprint_pool_partition_for_credential(credential);
            let response = http_client
                .send(upstream_req)
                .await
                .map_err(observe_antigravity_http_error)?;
            completion_from_response("Antigravity", response, credential, request)
                .await
                .map_err(observe_antigravity_http_error)
        }
    }
}

pub(crate) async fn complete_generate_stream(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    match endpoint_or_default(request) {
        AttestedWorkerProviderEndpoint::AntigravityStreamGenerateContent => {
            let (headers, wire_body, transport, url) = compiled_generation_request(
                credential,
                request,
                AuxiliaryOperation::StreamGenerateContent,
            )?;
            let response = http_client
                .send_stream(
                    UpstreamHttpRequest::post(url)
                        .headers(headers)
                        .source_body(&wire_body)
                        .transport_profile(transport)
                        .fingerprint_pool_partition_for_credential(credential),
                )
                .await
                .map_err(observe_antigravity_http_error)?;
            streaming_completion_from_response("Antigravity", response, credential, request)
                .await
                .map_err(observe_antigravity_http_error)
        }
        _ => Ok(UpstreamCompletionStream::from_completion(
            complete_generate(http_client, credential, request).await?,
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
    observe_account(http_client, credential, request_fingerprint, progress).await
}

async fn observe_account(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request_fingerprint: Option<&RequestFingerprintContext>,
    progress: Option<&dyn crate::ports::probe_progress::ProbeProgress>,
) -> UpstreamAccountProbe {
    use crate::ports::probe_progress::{ProbeStage, ProbeState, finish, report};
    if let Err(error) = antigravity_fingerprint::require_antigravity_fingerprint_context(
        credential,
        request_fingerprint,
    ) {
        return UpstreamAccountProbe::network_failure(error);
    }
    let context = request_fingerprint.expect("validated Antigravity fingerprint");
    report(progress, ProbeStage::Quota, ProbeState::Running).await;
    let (health, project_id) = probe_load_code_assist(http_client, credential, context).await;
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
    let mut windows =
        match probe_quota_summary(http_client, credential, context, project_id.as_deref()).await {
            Ok(windows) => windows,
            Err(failure) => return failure,
        };

    report(progress, ProbeStage::Capabilities, ProbeState::Running).await;
    let mut capabilities = probe_available_models(
        http_client,
        credential,
        context,
        project_id.as_deref(),
        &mut windows,
    )
    .await;
    if capabilities.successful {
        capabilities.quota_windows = windows;
        capabilities.quota_windows_authoritative = true;
    }
    capabilities.project_id = project_id;
    finish(
        progress,
        ProbeStage::Capabilities,
        capabilities.successful,
        capabilities.failure.as_ref(),
    )
    .await;
    capabilities
}

pub(crate) async fn probe_account_usage(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request_fingerprint: Option<&RequestFingerprintContext>,
) -> UpstreamAccountProbe {
    observe_account(http_client, credential, request_fingerprint, None).await
}

async fn probe_load_code_assist(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    context: &RequestFingerprintContext,
) -> (UpstreamAccountProbe, Option<String>) {
    match load_code_assist_for_payload(
        http_client,
        context,
        &credential.channel_id,
        &credential.llm_provider_code,
        &credential.channel_code,
        &credential.access_token,
        Some(credential),
    )
    .await
    {
        Ok(state) => {
            let pinned = context.pinned_compatibility().ok();
            let quota_windows = extract_quota_windows_from_headers(
                pinned.as_ref(),
                &state.headers,
                now_unix_millis_best_effort(),
            );
            let project_id = extract_project_id(&state.body);
            (
                UpstreamAccountProbe::successful(quota_windows, false),
                project_id,
            )
        }
        Err(probe) => {
            let decision = probe.failure.unwrap_or_else(|| {
                ErrorClassifier::classify_status(
                    AttestedWorkerApiStatus::Runtime(
                        AttestedWorkerRuntimeStatus::UpstreamResponseBodyTextDecodeFailed,
                    ),
                    "Antigravity loadCodeAssist probe failed",
                )
            });
            (
                UpstreamAccountProbe::from_failure_decision(decision, Vec::new(), false),
                None,
            )
        }
    }
}

async fn probe_available_models(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    context: &RequestFingerprintContext,
    project_id: Option<&str>,
    windows: &mut Vec<QuotaWindowSnapshot>,
) -> UpstreamAccountProbe {
    let pinned = match context.pinned_compatibility() {
        Ok(pinned) => pinned,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let response = match send_account_query(
        http_client,
        credential,
        context,
        AuxiliaryOperation::FetchAvailableModels,
        project_id,
    )
    .await
    {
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
            let normalized = normalize_available_models_manifest(body, windows)?;
            model_capability_snapshot_json(
                &pinned,
                &normalized,
                "google",
                "antigravity_models",
                &["stream_generate_content", "generate_content"],
            )
        },
    )
    .await
}

pub(super) fn normalize_available_models_manifest(
    body: &str,
    windows: &mut Vec<QuotaWindowSnapshot>,
) -> Result<String, CapabilitySnapshotError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| CapabilitySnapshotError::Execution(quota::decode_error(error)))?;
    let Some(models_map) = value.get("models").and_then(Value::as_object) else {
        return Ok(body.to_string());
    };
    windows.extend(quota::model_windows(models_map).map_err(CapabilitySnapshotError::Execution)?);
    let items: Vec<Value> = models_map
        .iter()
        .map(|(model_id, entry)| {
            let mut object = entry.as_object().cloned().unwrap_or_default();
            object.insert("id".to_string(), Value::String(model_id.clone()));
            Value::Object(object)
        })
        .collect();
    let mut manifest = json!({ "models": items });
    let web_search_model_ids: Vec<Value> = value
        .get("webSearchModelIds")
        .or_else(|| value.get("web_search_model_ids"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty() && models_map.contains_key(*id))
        .map(|id| Value::String(id.to_string()))
        .collect();
    if !web_search_model_ids.is_empty() {
        manifest["webSearchModelIds"] = Value::Array(web_search_model_ids);
    }
    serde_json::to_string(&manifest)
        .map_err(|error| CapabilitySnapshotError::Serialization(error.to_string()))
}

async fn send_account_query(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    context: &RequestFingerprintContext,
    operation: AuxiliaryOperation,
    project_id: Option<&str>,
) -> AttestedWorkerResult<UpstreamHttpResponse> {
    let policy = antigravity_fingerprint::AntigravityFingerprintPolicy::for_context(
        credential,
        Some(context),
    );
    let (resolved, headers, transport) = policy.resolve_endpoint(operation, None)?;
    let payload = match project_id {
        Some(project) => json!({ "project": project }),
        None => json!({}),
    };
    let request = UpstreamHttpRequest::post(resolved.url)
        .headers(headers)
        .json(&payload)?
        .transport_profile(transport)
        .fingerprint_pool_partition_for_credential(credential);
    http_client.send(request).await
}

async fn probe_quota_summary(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    context: &RequestFingerprintContext,
    project_id: Option<&str>,
) -> Result<Vec<QuotaWindowSnapshot>, UpstreamAccountProbe> {
    let response = send_account_query(
        http_client,
        credential,
        context,
        AuxiliaryOperation::RetrieveUserQuotaSummary,
        project_id,
    )
    .await
    .map_err(UpstreamAccountProbe::network_failure)?;
    let status = response.status();
    let headers = response.headers().clone();
    let body = response
        .text()
        .map_err(UpstreamAccountProbe::network_failure)?;
    if !response.is_success() {
        let pinned = context.pinned_compatibility().ok();
        let ctx = HttpFailureContext {
            status,
            body: &body,
            headers: &headers,
            auth_mode: credential.auth_mode,
            channel_id: &credential.channel_id,
            provider_code: &credential.llm_provider_code,
            channel_code: &credential.channel_code,
            model: None,
            operation: None,
            cpa_error_kind: None,
            extra_headers: None,
            extra_quota_snapshot: None,
            extra_retry_after_ms: None,
            secret_to_redact: Some(credential.access_token.as_str()),
            raw_observed_at_transport: false,
            now_millis: now_unix_millis_best_effort(),
            pinned: pinned.as_ref(),
        };
        return Err(failure_funnel::http_probe_failure(&ctx));
    }
    quota::group_windows(&body).map_err(UpstreamAccountProbe::network_failure)
}

fn endpoint_or_default(request: &CompletionRequest) -> AttestedWorkerProviderEndpoint {
    request
        .upstream_operation()
        .unwrap_or(AttestedWorkerProviderEndpoint::AntigravityStreamGenerateContent)
}

/// Extract sealed outbound URL, headers (binding host credential into declared slot),
/// body, and compiled transport directly from `CompiledRequestOutput`.
fn compiled_generation_request(
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    fallback_operation: AuxiliaryOperation,
) -> AttestedWorkerResult<(HeaderMap, SourceText, UpstreamTransportFingerprint, String)> {
    let context =
        antigravity_fingerprint::AntigravityFingerprintPolicy::for_request(credential, request)
            .require_context()?;
    let compiled = request.compiled_request.as_ref().ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionIngressJsonRequired,
            "read compiled Antigravity request",
            "compiled Antigravity request is missing",
        )
    })?;
    let mut headers = fingerprint::headers_from_wire(&compiled.outbound.headers)?;
    fingerprint::bind_runtime_headers(
        &compiled.transport,
        Some(credential.access_token.trim()),
        None,
        None,
        &mut headers,
    )?;
    let pinned = request.pinned_configuration()?;
    let provider =
        endpoints::provider_id_for_code(&context.provider).unwrap_or(ProviderId::Antigravity);
    let transport = fingerprint::compile_configured_transport(
        &pinned.0,
        provider,
        ChannelKind::AntigravityOauth,
        fallback_operation,
        Some(request.model()),
        context.platform,
        Some(context.client_surface()),
        &compiled.transport,
    )?;
    let url = if !compiled.outbound.url.trim().is_empty() {
        compiled.outbound.url.clone()
    } else {
        endpoints::request_url(request, fallback_operation)?
    };
    Ok((headers, compiled.outbound.body.clone(), transport, url))
}

fn request_body(request: &CompletionRequest) -> AttestedWorkerResult<SourceText> {
    request
        .wire
        .body_json
        .as_ref()
        .filter(|value| !value.as_str().trim().is_empty())
        .cloned()
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionIngressJsonRequired,
                "read compiled Antigravity request",
                "compiled JSON request body is required",
            )
        })
}

fn request_body_or_empty(request: &CompletionRequest) -> SourceText {
    request
        .wire
        .body_json
        .as_ref()
        .filter(|value| !value.as_str().trim().is_empty())
        .cloned()
        .unwrap_or_else(|| SourceText::from("{}".to_string()))
}

async fn buffered_completion_from_stream_response(
    upstream_name: &str,
    response: UpstreamHttpStreamingResponse,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let raw_observed_at_transport = response.raw_observed_at_transport();
    let status = response.status();
    let headers = response.headers().clone();
    let latency = response.latency().clone();
    let proxy_display_name = response.proxy_display_name().map(str::to_string);
    let mut stream = response.into_body();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| match proxy_display_name.as_ref() {
            Some(proxy) => AttestedWorkerError::proxy_unavailable(proxy.clone(), error),
            None => AttestedWorkerError::upstream_transport(upstream_name, error),
        })?;
        bytes.extend_from_slice(chunk.as_ref());
    }
    let body = String::from_utf8(bytes).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::UpstreamResponseBodyTextDecodeFailed,
            "decode buffered Antigravity response",
            error,
        )
    })?;
    completion_from_parts(
        upstream_name,
        status,
        headers,
        body,
        credential,
        request,
        latency,
        raw_observed_at_transport,
    )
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
    let raw_observed_at_transport = response.raw_observed_at_transport();
    let body = response.text()?;
    completion_from_parts(
        upstream_name,
        status,
        headers,
        body,
        credential,
        request,
        latency,
        raw_observed_at_transport,
    )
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
            "antigravity",
            &body,
        )?;
    }
    // Single-pass ABI v1 response translation: preserve raw SSE content & content-type so
    // `dispatch.rs` translates directly via ONE `response.translate` (`content_is_sse: true`).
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
    .with_transport(Some(antigravity_http_transport())))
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
            let chunk = chunk.map_err(|error| match proxy_display_name.as_ref() {
                Some(proxy) => AttestedWorkerError::proxy_unavailable(proxy.clone(), error),
                None => AttestedWorkerError::upstream_transport(upstream_name, error),
            })?;
            bytes.extend_from_slice(chunk.as_ref());
        }
        let body_text = String::from_utf8_lossy(&bytes);
        return Err(failure_funnel::http_error_for_request(
            request,
            credential,
            upstream_name,
            status,
            &body_text,
            &headers,
            raw_observed_at_transport,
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
        transport: Some(antigravity_http_transport()),
        proxy_display_name,
        delivery: crate::ports::completion::CompletionStreamDelivery::new(
            request.observed_upstream.recorder().clone(),
        ),
        chunks: Box::pin(chunks),
    })
}

fn antigravity_http_transport() -> UsageReceiptTransport {
    UsageReceiptTransport {
        family: "antigravity_http".to_string(),
        policy_mode: "http_only".to_string(),
        attempted: "http".to_string(),
        final_transport: "http".to_string(),
        http_version: None,
        response_content_type: None,
        websocket_outcome: Some("skipped".to_string()),
        websocket_failure_reason: None,
    }
}

fn observe_antigravity_http_error(error: AttestedWorkerError) -> AttestedWorkerError {
    error.with_observed_transport(antigravity_http_transport())
}
