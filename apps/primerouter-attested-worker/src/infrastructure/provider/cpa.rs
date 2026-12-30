//! CPA sidecar provider adapter for `KiroCpaOAuth`.
//!
//! Performs same-protocol pass-through for `/v1/chat/completions`, `/v1/responses`, and
//! `/v1/messages` over the active CPA sidecar UDS socket without WASM conversion, records raw
//! upstream facts via `GET /internal/requests/{request_id}/facts`, strips internal `X-CPA-*`
//! headers, extracts rate-limit headers, and routes `/probe` + `/refresh`.

use crate::application::upstream_signal::{UpstreamSignalFrames, UpstreamSignalObserver};
use crate::domain::account_status::AccountSuccessScope;
use crate::domain::compatibility::PinnedFingerprintBundle;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::cpa::{CpaProbeResponse, CpaRefreshResponse, CpaRequestFactsResponse};
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{
    CpaErrorKind, ErrorClassifier, HttpFailureContext, OAuthRefreshFailureContext,
    QuotaWindowSnapshot, extract_quota_windows_from_headers, extract_quota_windows_from_map,
    extract_structured_quota_windows, now_unix_millis_best_effort, sanitize_upstream_error_code,
};
use crate::domain::upstream_facts::UpstreamFactsRecorder;
use crate::infrastructure::cpa::{self, sidecar::ActiveSidecarHandle, uds_client};
use crate::infrastructure::provider::failure_funnel;
use crate::infrastructure::provider::shared::UpstreamAccountProbe;
use crate::ports::account_probe::{PartnerLlmAccountProbe, PartnerLlmAccountProfile};
use crate::ports::completion::{
    CompletionStreamDelivery, UpstreamCompletion, UpstreamCompletionStream,
};
use crate::ports::oauth_refresh::{OAuthRefreshOutcome, RefreshedOAuthTokens};
use bytes::Bytes;
use futures_util::StreamExt;
use hyper::header::CONTENT_TYPE;
use hyper::{HeaderMap, Method, StatusCode};
use primerouter_trust::{
    UsageReceiptLatencyMetrics, UsageReceiptOutcome, UsageReceiptTransport, UsageReceiptUpstream,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Instant;

fn cpa_endpoint_path(
    operation: AttestedWorkerProviderEndpoint,
) -> AttestedWorkerResult<&'static str> {
    match operation {
        AttestedWorkerProviderEndpoint::OpenAiChatCompletions => Ok("/v1/chat/completions"),
        AttestedWorkerProviderEndpoint::OpenAiResponses => Ok("/v1/responses"),
        AttestedWorkerProviderEndpoint::ClaudeMessages => Ok("/v1/messages"),
        _ => Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
            "select CPA completion endpoint",
            "CPA OAuth channels support chat_completions, responses, and messages endpoints only",
        )),
    }
}

fn cpa_public_body(
    request: &CompletionRequest,
    expected_stream: bool,
) -> AttestedWorkerResult<primerouter_compat_contract::source::SourceText> {
    let body = request
        .wire
        .body_json
        .clone()
        .or_else(|| {
            request
                .source()
                .body_json
                .as_ref()
                .map(|s| primerouter_compat_contract::source::SourceText::from(s.clone()))
        })
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionIngressJsonRequired,
                "prepare CPA completion body",
                "JSON completion body is required for CPA pass-through",
            )
        })?;
    super::standard_serving::egress_binding_guard(request, &body)?;
    let parsed = primerouter_public_api::RequestJson::parse_source(&body).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid,
            "verify CPA completion stream flag",
            error,
        )
    })?;
    let stream = parsed
        .get("stream")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    if stream != expected_stream {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionRouteCredentialIdentityMismatch,
            "verify CPA completion stream flag",
            "CPA pass-through stream mode does not match request stream flag",
        ));
    }
    Ok(body)
}

pub(crate) async fn complete(
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    signal_observer: Option<&UpstreamSignalObserver>,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let operation = request
        .upstream_operation()
        .unwrap_or(request.inbound_operation());
    let path = cpa_endpoint_path(operation)?;
    let body = cpa_public_body(request, false)?;
    let handle = cpa::sidecar()
        .ok_or_else(|| cpa_not_initialized_error("execute CPA completion"))?
        .active_handle()?;
    let _lease = handle.enter_request();

    let recorder = request.observed_upstream.recorder().clone();
    recorder.begin_upstream_call();
    recorder.record_upstream(|facts| {
        facts.cpa_binary_sha256 = Some(handle.binary_sha256().to_owned());
    });
    let started = Instant::now();
    let request_id = request.request_id().as_str();
    let auth_id = credential.binding_id();
    let response = uds_client::send_buffered(
        handle.uds_path(),
        handle.auth_secret(),
        Method::POST,
        path,
        &[
            ("content-type", "application/json"),
            ("x-pr-auth-id", auth_id),
            ("x-pr-request-id", request_id),
            ("x-pr-reasoning-effort", request.reasoning_effort.as_str()),
        ],
        Bytes::from(body.as_str().as_bytes().to_vec()),
    )
    .await?;

    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let sanitized_headers = sanitize_response_headers(&response.headers);
    let content_type = response
        .headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let facts =
        fetch_and_record_facts(&handle, request_id, request, credential, &recorder).await;
    let latency = UsageReceiptLatencyMetrics {
        attested_worker_upstream_headers_latency_millis: Some(elapsed_ms),
        attested_worker_upstream_first_chunk_latency_millis: facts
            .as_ref()
            .and_then(|f| f.upstream_ttfb_ms),
        ..Default::default()
    };
    if !response.status.is_success() {
        let body_text = String::from_utf8_lossy(&response.body).into_owned();
        if let Some(observer) = signal_observer {
            observer.observe_http(&response.body, true).await;
            if let Some(upstream_body) = facts
                .as_ref()
                .and_then(|f| f.upstream_error_body.as_deref())
                .filter(|b| !b.is_empty() && *b != body_text)
            {
                observer.observe_http(upstream_body.as_bytes(), true).await;
            }
        }
        let error = map_cpa_http_error(
            credential,
            Some(request),
            Some(operation),
            response.status.as_u16(),
            &body_text,
            &response.headers,
            facts.as_ref(),
        );
        recorder.record_upstream_failure(&error);
        return Err(error);
    }
    if let Some(observer) = signal_observer {
        observer.observe_json(&response.body).await;
    }
    recorder.record_upstream_outcome(UsageReceiptOutcome::completed(
        facts
            .as_ref()
            .and_then(|f| f.terminal_state.clone())
            .unwrap_or_else(|| {
                crate::domain::cpa::CpaTerminalState::Completed
                    .as_str()
                    .into()
            }),
    ));

    let text = String::from_utf8(response.body.to_vec()).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
            "decode CPA completion response UTF-8",
            error,
        )
    })?;
    let (quota_windows, _) = extract_cpa_quota_windows(
        &response.headers,
        facts.as_ref().and_then(|f| f.rate_limit_headers.as_ref()),
        facts.as_ref().and_then(|f| f.quota_snapshot.as_ref()),
        now_unix_millis_best_effort(),
    );
    let mut completion = UpstreamCompletion::text_with_content_type(
        text,
        content_type,
        request.observed_upstream.facts().clone(),
        quota_windows,
    )
    .with_response_headers(Some(sanitized_headers))
    .with_latency(latency);
    completion.executed_operation = Some(operation);
    Ok(completion)
}

pub(crate) async fn stream(
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    signal_observer: Option<UpstreamSignalObserver>,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    let operation = request
        .upstream_operation()
        .unwrap_or(request.inbound_operation());
    let path = cpa_endpoint_path(operation)?;
    let body = cpa_public_body(request, true)?;
    let handle = cpa::sidecar()
        .ok_or_else(|| cpa_not_initialized_error("stream CPA completion"))?
        .active_handle()?;
    let lease = handle.enter_request();

    let recorder = request.observed_upstream.recorder().clone();
    recorder.begin_upstream_call();
    recorder.record_upstream(|facts| {
        facts.cpa_binary_sha256 = Some(handle.binary_sha256().to_owned());
    });
    let request_id = request.request_id().clone();
    let auth_id = credential.binding_id().to_string();
    let response = uds_client::send_streaming(
        handle.uds_path(),
        handle.auth_secret(),
        Method::POST,
        path,
        &[
            ("content-type", "application/json"),
            ("x-pr-auth-id", auth_id.as_str()),
            ("x-pr-request-id", request_id.as_str()),
            ("x-pr-reasoning-effort", request.reasoning_effort.as_str()),
        ],
        Bytes::from(body.as_str().as_bytes().to_vec()),
    )
    .await?;

    let response_headers = response.headers.clone();
    let sanitized_headers = sanitize_response_headers(&response_headers);
    let content_type = response_headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let pinned = request.pinned_configuration().ok();
    let quota_windows = extract_quota_windows_from_headers(
        pinned.as_ref(),
        &response_headers,
        now_unix_millis_best_effort(),
    );

    if !response.status.is_success() {
        let mut collected = Vec::new();
        let mut inner = response.chunks;
        while let Some(next) = inner.next().await {
            if let Ok(bytes) = next {
                collected.extend_from_slice(&bytes);
            }
        }
        let body_text = String::from_utf8_lossy(&collected).into_owned();
        let facts =
            fetch_and_record_facts(&handle, &request_id, request, credential, &recorder).await;
        if let Some(observer) = signal_observer.as_ref() {
            observer.observe_http(&collected, true).await;
            if let Some(upstream_body) = facts
                .as_ref()
                .and_then(|f| f.upstream_error_body.as_deref())
                .filter(|b| !b.is_empty() && *b != body_text)
            {
                observer.observe_http(upstream_body.as_bytes(), true).await;
            }
        }
        let error = map_cpa_http_error(
            credential,
            Some(request),
            Some(operation),
            response.status.as_u16(),
            &body_text,
            &response_headers,
            facts.as_ref(),
        );
        recorder.record_upstream_failure(&error);
        return Err(error);
    }

    let request_snapshot = request.clone();
    let credential_for_stream = credential.clone();
    let recorder_for_stream = recorder.clone();
    let handle_for_stream = handle.clone();
    let headers_for_stream = response_headers;
    let status_u16 = response.status.as_u16();
    let is_sse = content_type
        .as_deref()
        .is_none_or(|ct| ct.starts_with("text/event-stream"));
    let signal_frames = signal_observer
        .as_ref()
        .map(|observer| UpstreamSignalFrames::new(observer.clone(), is_sse, false));
    let upstream_chunks = futures_util::stream::unfold(
        Some((response.chunks, lease, signal_frames)),
        move |state| {
            let handle = handle_for_stream.clone();
            let recorder = recorder_for_stream.clone();
            let request_id = request_id.clone();
            let req = request_snapshot.clone();
            let credential = credential_for_stream.clone();
            let headers = headers_for_stream.clone();
            let signal_observer = signal_observer.clone();
            async move {
                let (mut inner, lease, mut signal_frames) = state?;
                match inner.next().await {
                    Some(Ok(bytes)) => {
                        if let Some(frames) = signal_frames.as_mut() {
                            frames.push(&bytes).await;
                        }
                        Some((Ok(bytes), Some((inner, lease, signal_frames))))
                    }
                    Some(Err(error)) => {
                        if let Some(frames) = signal_frames.as_mut() {
                            frames.finish().await;
                        }
                        let _ = fetch_and_record_facts(
                            &handle,
                            &request_id,
                            &req,
                            &credential,
                            &recorder,
                        )
                        .await;
                        recorder.record_upstream_failure(&error);
                        drop(lease);
                        Some((Err(error), None))
                    }
                    None => {
                        if let Some(frames) = signal_frames.as_mut() {
                            frames.finish().await;
                        }
                        let facts = fetch_and_record_facts(
                            &handle,
                            &request_id,
                            &req,
                            &credential,
                            &recorder,
                        )
                        .await;
                        let stream_failed = facts.as_ref().is_some_and(|f| {
                            f.error_kind
                                .as_deref()
                                .is_some_and(|kind| !kind.trim().is_empty())
                                || f.terminal_state
                                    .as_deref()
                                    .and_then(crate::domain::cpa::CpaTerminalState::parse)
                                    .is_some_and(crate::domain::cpa::CpaTerminalState::is_failure)
                        });
                        if stream_failed {
                            if let Some(observer) = signal_observer.as_ref()
                                && let Some(upstream_body) = facts
                                    .as_ref()
                                    .and_then(|f| f.upstream_error_body.as_deref())
                                    .filter(|b| !b.is_empty())
                            {
                                observer.observe_http(upstream_body.as_bytes(), true).await;
                            }
                            let error = map_cpa_http_error(
                                &credential,
                                Some(&req),
                                Some(operation),
                                non_zero_status(facts.as_ref().and_then(|f| f.upstream_status))
                                    .unwrap_or(status_u16),
                                facts
                                    .as_ref()
                                    .and_then(|f| f.upstream_error_body.as_deref())
                                    .unwrap_or_default(),
                                &headers,
                                facts.as_ref(),
                            );
                            recorder.record_upstream_failure(&error);
                            drop(lease);
                            return Some((Err(error), None));
                        }
                        recorder.record_upstream_outcome(UsageReceiptOutcome::completed(
                            facts
                                .and_then(|f| f.terminal_state)
                                .unwrap_or_else(|| {
                                    crate::domain::cpa::CpaTerminalState::StreamCompleted
                                        .as_str()
                                        .into()
                                }),
                        ));
                        drop(lease);
                        None
                    }
                }
            }
        });

    Ok(UpstreamCompletionStream {
        observe_raw_chunks: false,
        raw_observed_at_transport: true,
        executed_operation: Some(operation),
        content_type,
        quota_windows,
        response_headers: Some(sanitized_headers),
        facts: request.observed_upstream.facts().clone(),
        latency: UsageReceiptLatencyMetrics::default(),
        transport: None,
        proxy_display_name: None,
        delivery: CompletionStreamDelivery::new(recorder),
        chunks: Box::pin(upstream_chunks),
    })
}

async fn fetch_and_record_facts(
    handle: &ActiveSidecarHandle,
    request_id: &str,
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    recorder: &UpstreamFactsRecorder,
) -> Option<CpaRequestFactsResponse> {
    if request_id.trim().is_empty() {
        return None;
    }
    let path = format!("/internal/requests/{request_id}/facts");
    let response = uds_client::send_buffered(
        handle.uds_path(),
        handle.auth_secret(),
        Method::GET,
        &path,
        &[],
        Bytes::new(),
    )
    .await
    .ok()?;
    if !response.status.is_success() {
        return None;
    }
    let facts: CpaRequestFactsResponse = serde_json::from_slice(&response.body).ok()?;
    if let Some(translate_ms) = facts.cpa_translate_ms {
        tracing::debug!(
            stage = "cpa.facts",
            request.id = request_id,
            cpa_translate_ms = translate_ms,
            upstream_ttfb_ms = facts.upstream_ttfb_ms,
            "Recorded CPA sidecar upstream facts"
        );
    }
    if let Some(exchange) = &facts.inference_http {
        let exchange_status = non_zero_status(exchange.status);
        *request
            .observed_upstream
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(UsageReceiptUpstream {
            url: exchange.url.clone(),
            method: exchange.method.clone(),
            sent_model: exchange
                .sent_model
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| Some(request.model().clone())),
            sent_service_tier: None,
            sent_speed: None,
            sent_service_tier_observed: None,
            thinking: exchange
                .thinking
                .as_ref()
                .map(|t| primerouter_trust::UsageReceiptThinking {
                    mode: t.mode.clone().filter(|s| !s.trim().is_empty()),
                    budget_tokens: t.budget_tokens,
                }),
            response_received: exchange_status.is_some(),
            status: exchange_status,
            execution_config_sha256: None,
            allowed_domains: credential.allowed_upstream_domains().to_vec(),
        });
    }
    recorder.record_upstream(|raw| {
        if let Some(exchange) = &facts.inference_http {
            let exchange_status = non_zero_status(exchange.status);
            raw.transport = Some(
                UsageReceiptTransport::new(
                    primerouter_trust::ReceiptTransportFamily::CpaHttp,
                    primerouter_trust::ReceiptTransportPolicyMode::HttpOnly,
                    primerouter_trust::ReceiptTransportKind::Http,
                    exchange_status.map(|_| primerouter_trust::ReceiptTransportKind::Http),
                    None,
                    None,
                )
                .with_http_metadata(
                    exchange.http_version.clone(),
                    exchange.response_content_type.clone(),
                ),
            );
        }
        if raw.response_model.is_none() {
            raw.response_model = facts.upstream_response_model.clone();
        }
        if raw.service_tier.is_none() {
            raw.service_tier = facts.service_tier.clone();
        }
        if facts.usage_observed {
            if let (Some(format), Some(raw_usage)) = (
                facts
                    .raw_usage_format
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty()),
                facts.raw_usage.as_ref().filter(|value| value.is_object()),
            ) {
                raw.usage = Some(raw_usage.clone());
                raw.format = Some(format.to_string());
            }
            if let Some(searches) = facts.usage.as_ref().and_then(|u| u.search_queries)
                && searches > 0
            {
                let calls: BTreeMap<String, bool> = (0..searches)
                    .map(|idx| (format!("cpa_search_{idx}"), true))
                    .collect();
                raw.searches.observe(&calls);
            }
        }
    });
    Some(facts)
}

pub(crate) async fn probe_new_credential(
    credential: &StoredPartnerCredential,
) -> PartnerLlmAccountProbe {
    probe_credential_inner(credential, true).await
}

pub(crate) async fn probe_credential(
    credential: &StoredPartnerCredential,
) -> PartnerLlmAccountProbe {
    probe_credential_inner(credential, false).await
}

async fn probe_credential_inner(
    credential: &StoredPartnerCredential,
    newly_submitted: bool,
) -> PartnerLlmAccountProbe {
    let provider_name = credential.llm_provider_code.clone();
    let Some(manager) = cpa::sidecar() else {
        return failed_cpa_probe(cpa_not_initialized_error("probe CPA account"));
    };
    let response = if newly_submitted {
        manager.probe_new_credential(credential).await
    } else {
        async {
            manager
                .upsert_credential_without_auto_probe(credential)
                .await?;
            let handle = manager.active_handle()?;
            let _lease = handle.enter_request();
            let path = format!("/internal/auth/{}/probe", credential.binding_id());
            uds_client::send_buffered(
                handle.uds_path(),
                handle.auth_secret(),
                Method::POST,
                &path,
                &[],
                Bytes::new(),
            )
            .await
        }
        .await
    };
    let response = match response {
        Ok(response) => response,
        Err(error) => return failed_cpa_probe(error),
    };

    if response.status == StatusCode::NOT_FOUND {
        return failed_cpa_probe(credential_unavailable_error(credential));
    }
    let now_millis = now_unix_millis_best_effort();
    if let Ok(parsed) = serde_json::from_slice::<CpaProbeResponse>(&response.body) {
        let snapshot = parsed
            .quota_snapshot
            .as_ref()
            .or(parsed.quota_json.as_ref());
        let (quota_windows, quota_windows_authoritative) = extract_cpa_quota_windows(
            &response.headers,
            parsed.rate_limit_headers.as_ref(),
            snapshot,
            now_millis,
        );
        if response.status.is_success() && parsed.ok {
            if !newly_submitted && !parsed.models.is_empty() {
                manager.record_discovered_models(credential.binding_id(), parsed.models.clone());
            }
            let tier = parsed
                .account_tier
                .map(|v| v.trim().to_string())
                .unwrap_or_default();
            let account_tier_verified = !tier.is_empty();
            let capabilities_json = (!parsed.models.is_empty()).then(|| {
                use crate::domain::api_key_execution::ModelCapabilityEndpoint;
                serde_json::json!({
                    "schemaVersion": 1,
                    "source": "upstream-model-discovery",
                    "provider": provider_name,
                    "models": parsed.models,
                    "endpoints": [
                        ModelCapabilityEndpoint::Models,
                        ModelCapabilityEndpoint::ChatCompletions,
                        ModelCapabilityEndpoint::Responses,
                        ModelCapabilityEndpoint::Messages,
                    ],
                })
                .to_string()
            });
            return PartnerLlmAccountProbe {
                profile: PartnerLlmAccountProfile {
                    account_tier: tier,
                    account_tier_verified,
                    email: parsed.email,
                    ..Default::default()
                },
                successful: true,
                failure: None,
                quota_windows,
                quota_windows_authoritative,
                success_scope: AccountSuccessScope::Full,
                capabilities_json,
                route_observation: None,
                route_latency_millis: None,
                connection_metrics: None,
            };
        }
        let status_code =
            non_zero_status(parsed.upstream_status).unwrap_or_else(|| response.status.as_u16());
        let body_str = parsed
            .upstream_body
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(parsed.error.as_deref())
            .unwrap_or_default();
        let extra_headers = json_object_to_headers(parsed.rate_limit_headers.as_ref());
        let cpa_kind = parsed.error_kind.as_deref().and_then(CpaErrorKind::parse);
        let pinned = PinnedFingerprintBundle::current().ok();
        let ctx = HttpFailureContext {
            status: status_code,
            body: body_str,
            headers: &response.headers,
            auth_mode: credential.auth_mode,
            channel_id: &credential.channel_id,
            provider_code: &credential.llm_provider_code,
            channel_code: &credential.channel_code,
            model: None,
            operation: None,
            cpa_error_kind: cpa_kind,
            extra_headers: (!extra_headers.is_empty()).then_some(&extra_headers),
            extra_quota_snapshot: snapshot,
            extra_retry_after_ms: parsed.retry_after_ms,
            secret_to_redact: Some(credential.access_token.as_str()),
            raw_observed_at_transport: false,
            now_millis,
            pinned: pinned.as_ref(),
        };
        let mut classified = ErrorClassifier::classify_http_failure(&ctx);
        if let Some(code) = non_empty_code(parsed.upstream_error_code.as_deref()) {
            let sanitized = sanitize_upstream_error_code(&code);
            if !sanitized.is_empty() {
                classified.decision.upstream_error_code = sanitized;
            }
        }
        if let Some(error_msg) = parsed.error.as_deref().filter(|s| !s.trim().is_empty()) {
            classified.decision.diagnostic = error_msg.to_string();
        }
        return PartnerLlmAccountProbe {
            profile: PartnerLlmAccountProfile {
                email: parsed.email,
                ..Default::default()
            },
            successful: false,
            failure: Some(classified.decision),
            quota_windows: if !classified.quota_windows.is_empty() {
                classified.quota_windows
            } else {
                quota_windows
            },
            quota_windows_authoritative: classified.quota_windows_authoritative
                || quota_windows_authoritative,
            success_scope: AccountSuccessScope::Full,
            capabilities_json: None,
            route_observation: None,
            route_latency_millis: None,
            connection_metrics: None,
        };
    }

    let body_text = String::from_utf8_lossy(&response.body).into_owned();
    let error = map_cpa_http_error(
        credential,
        None,
        None,
        response.status.as_u16(),
        &body_text,
        &response.headers,
        None,
    );
    failed_cpa_probe(error)
}

pub(crate) async fn probe_for_upstream_adapter(
    credential: &StoredPartnerCredential,
) -> UpstreamAccountProbe {
    let report = probe_credential(credential).await;
    UpstreamAccountProbe {
        successful: report.successful,
        failure: report.failure,
        quota_windows: report.quota_windows,
        quota_windows_authoritative: report.quota_windows_authoritative,
        observed_account_tier: (!report.profile.account_tier.is_empty())
            .then_some(report.profile.account_tier),
        success_scope: report.success_scope,
        capabilities_json: report.capabilities_json,
        project_id: None,
    }
}

pub(crate) async fn refresh_credential(
    credential: &StoredPartnerCredential,
) -> AttestedWorkerResult<OAuthRefreshOutcome> {
    if credential.refresh_owner()
        == primerouter_trust::PartnerCredentialRefreshOwner::OfficialClient
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::OAuthRefreshModeUnsupported,
            "refresh CPA OAuth credential",
            "the official client owns credential refresh",
        ));
    }
    let manager =
        cpa::sidecar().ok_or_else(|| cpa_not_initialized_error("refresh CPA OAuth credential"))?;
    let response = if manager.has_accepted_binding(&credential.fence) {
        manager
            .upsert_credential_without_auto_probe(credential)
            .await?;
        let handle = manager.active_handle()?;
        let _lease = handle.enter_request();
        let path = format!("/internal/auth/{}/refresh", credential.binding_id());
        uds_client::send_buffered(
            handle.uds_path(),
            handle.auth_secret(),
            Method::POST,
            &path,
            &[],
            Bytes::new(),
        )
        .await?
    } else {
        manager.refresh_new_credential(credential).await?
    };

    if response.status == StatusCode::NOT_FOUND {
        return Err(credential_unavailable_error(credential));
    }

    let mut parsed: CpaRefreshResponse = serde_json::from_slice(&response.body).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::OAuthRefreshResponseInvalid,
            "parse CPA /internal/auth/{id}/refresh response",
            error,
        )
    })?;

    if response.status.is_success() && parsed.ok {
        let access_token = parsed
            .access_token
            .take()
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| {
                AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::OAuthRefreshResponseInvalid,
                    "read CPA refresh access token",
                    "CPA refresh response did not return an access token",
                )
            })?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::SystemTimeReadFailed,
                    "read system clock for CPA token expiry",
                    error,
                )
            })?
            .as_secs();
        let expires_in_seconds = parsed
            .expires_in
            .or_else(|| {
                parsed
                    .expires_at_unix
                    .map(|exp| exp.saturating_sub(now).max(1))
            })
            .unwrap_or(3600)
            .max(1);
        let updated_auth_json = parsed
            .updated_auth_json
            .take()
            .map(|v| serde_json::to_string(&v))
            .transpose()
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::OAuthRefreshResponseInvalid,
                    "serialize updated CPA auth JSON",
                    error,
                )
            })?;
        return Ok(OAuthRefreshOutcome::Refreshed(RefreshedOAuthTokens {
            access_token,
            refresh_token: parsed.refresh_token.take(),
            id_token: parsed.id_token.take(),
            cpa_auth_json: updated_auth_json,
            expires_in_seconds,
        }));
    }

    let status_code =
        non_zero_status(parsed.upstream_status).unwrap_or_else(|| response.status.as_u16());
    let upstream_body = parsed
        .upstream_body
        .take()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| String::from_utf8_lossy(&response.body).into_owned());
    let cpa_kind = parsed.error_kind.as_deref().and_then(CpaErrorKind::parse);
    let pinned = PinnedFingerprintBundle::current().ok();
    let ctx = OAuthRefreshFailureContext {
        status: status_code,
        body: &upstream_body,
        headers: &response.headers,
        auth_mode: credential.auth_mode,
        channel_id: &credential.channel_id,
        provider_code: &credential.llm_provider_code,
        channel_code: &credential.channel_code,
        cpa_error_kind: cpa_kind,
        extra_headers: None,
        extra_quota_snapshot: parsed.quota_snapshot.as_ref(),
        extra_retry_after_ms: parsed.retry_after_ms,
        secret_to_redact: Some(credential.access_token.as_str()),
        now_millis: now_unix_millis_best_effort(),
        pinned: pinned.as_ref(),
    };
    let mut rejection = failure_funnel::oauth_refresh_rejection(&ctx);
    if let Some(code) = non_empty_code(parsed.upstream_error_code.as_deref()) {
        let sanitized = sanitize_upstream_error_code(&code);
        if !sanitized.is_empty() {
            rejection.failure.upstream_error_code = sanitized;
        }
    }
    if let Some(error_desc) = parsed.error.take().filter(|s| !s.trim().is_empty()) {
        rejection.upstream_error_description = Some(error_desc);
    }
    Ok(OAuthRefreshOutcome::Rejected(rejection))
}

fn non_zero_status(status: Option<u16>) -> Option<u16> {
    status.filter(|code| *code != 0)
}

fn non_empty_code(code: Option<&str>) -> Option<String> {
    code.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn json_object_to_headers(value: Option<&Value>) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Some(Value::Object(obj)) = value {
        for (k, v) in obj {
            let text = match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => continue,
            };
            if !text.trim().is_empty() {
                map.insert(k.to_ascii_lowercase(), text);
            }
        }
    }
    map
}

fn extract_cpa_quota_windows(
    headers: &HeaderMap,
    extra_headers: Option<&Value>,
    quota_snapshot: Option<&Value>,
    now_millis: u64,
) -> (Vec<QuotaWindowSnapshot>, bool) {
    let mut windows = Vec::new();
    let mut authoritative = false;
    if let Some(snapshot) = quota_snapshot {
        let (snap_windows, snap_auth) = extract_structured_quota_windows(snapshot, now_millis);
        windows.extend(snap_windows);
        authoritative |= snap_auth;
    }
    let mut header_map = BTreeMap::new();
    for (name, value) in headers {
        let lower = name.as_str().to_ascii_lowercase();
        if !lower.starts_with("x-cpa-")
            && let Ok(text) = value.to_str()
        {
            header_map.insert(lower, text.to_string());
        }
    }
    header_map.extend(json_object_to_headers(extra_headers));
    let pinned = PinnedFingerprintBundle::current().ok();
    let header_windows = extract_quota_windows_from_map(pinned.as_ref(), &header_map, now_millis);
    if !header_windows.is_empty() {
        windows.extend(header_windows);
    }
    (windows, authoritative)
}

fn map_cpa_http_error(
    credential: &StoredPartnerCredential,
    request: Option<&CompletionRequest>,
    operation: Option<AttestedWorkerProviderEndpoint>,
    status: u16,
    body: &str,
    headers: &HeaderMap,
    facts: Option<&CpaRequestFactsResponse>,
) -> AttestedWorkerError {
    if status == 404 && body.contains("credential") {
        return credential_unavailable_error(credential);
    }
    let actual_status = non_zero_status(facts.and_then(|f| f.upstream_status)).unwrap_or(status);
    let actual_body = facts
        .and_then(|f| f.upstream_error_body.as_deref())
        .filter(|s| !s.is_empty())
        .unwrap_or(body);
    let extra_headers = json_object_to_headers(facts.and_then(|f| f.rate_limit_headers.as_ref()));
    let cpa_kind = facts
        .and_then(|f| f.error_kind.as_deref())
        .and_then(CpaErrorKind::parse);
    let pinned = request
        .and_then(|r| r.pinned_configuration().ok())
        .or_else(|| PinnedFingerprintBundle::current().ok());
    failure_funnel::cpa_http_error(
        request.map(|r| &r.observed_upstream),
        &credential.channel_id,
        &credential.llm_provider_code,
        &credential.channel_code,
        credential.auth_mode,
        request.map(|r| r.model().as_str()),
        operation,
        actual_status,
        actual_body,
        headers,
        cpa_kind,
        facts.and_then(|f| f.upstream_error_code.as_deref()),
        (!extra_headers.is_empty()).then_some(&extra_headers),
        facts.and_then(|f| f.quota_snapshot.as_ref()),
        facts.and_then(|f| f.retry_after_ms),
        Some(credential.access_token.as_str()),
        true,
        pinned.as_ref(),
    )
}

fn sanitize_response_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut sanitized = BTreeMap::new();
    for (name, value) in headers {
        let lower = name.as_str().to_ascii_lowercase();
        if lower.starts_with("x-cpa-")
            || lower.starts_with("x-pr-")
            || matches!(
                lower.as_str(),
                "connection"
                    | "transfer-encoding"
                    | "content-length"
                    | "keep-alive"
                    | "proxy-authenticate"
                    | "proxy-authorization"
            )
        {
            continue;
        }
        if let Ok(text) = value.to_str() {
            sanitized.insert(name.as_str().to_string(), text.to_string());
        }
    }
    sanitized
}

fn failed_cpa_probe(error: AttestedWorkerError) -> PartnerLlmAccountProbe {
    let quota_windows = ErrorClassifier::quota_windows_from_worker_error(&error);
    let decision = ErrorClassifier::classify_worker_error(&error);
    PartnerLlmAccountProbe {
        profile: PartnerLlmAccountProfile::default(),
        successful: false,
        failure: Some(decision),
        quota_windows,
        quota_windows_authoritative: false,
        success_scope: AccountSuccessScope::Full,
        capabilities_json: None,
        route_observation: None,
        route_latency_millis: None,
        connection_metrics: None,
    }
}

fn credential_unavailable_error(credential: &StoredPartnerCredential) -> AttestedWorkerError {
    AttestedWorkerError::SelectedPartnerCredentialUnavailable {
        llm_provider_code: credential.llm_provider_code.clone(),
        model: String::new(),
        partner_llm_account_key: credential.partner_llm_account_key.clone(),
        realtime: false,
    }
}

fn cpa_not_initialized_error(operation: &'static str) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::WorkerRuntimePolicyNotLoaded,
        operation,
        "CPA sidecar manager has not been initialized",
    )
}
