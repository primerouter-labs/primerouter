use super::*;
use crate::domain::error_classifier::{
    ErrorClassifier, StreamEventFailureContext, UpstreamProtocol, now_unix_millis_best_effort,
};
use primerouter_compat_contract::ws::{WsFeedbackKind, WsFrame, WsFrameInput, WsFrameOutput};

pub(super) struct OpenAiResponsesWsTurn {
    pub(super) body: String,
    pub(super) content_type: String,
    pub(super) response_id: Option<String>,
    pub(super) quota_windows: Vec<crate::domain::error_classifier::QuotaWindowSnapshot>,
}

pub(super) async fn record_turn_failure(
    lease: &mut OpenAiResponsesWsLease,
    completion_request: &CompletionRequest,
    error: &OpenAiResponsesWsError,
) {
    if let Some(source) = error.source_error.as_deref() {
        completion_request
            .observed_upstream
            .recorder()
            .record_upstream_failure(source);
        lease.network.failure(
            crate::infrastructure::network_route::NetworkAttemptPhase::Read,
            source,
        );
    } else if let Some(classified) = error.classified.as_ref() {
        // Propagate classified event failures (including prewarm failures that
        // ran with an isolated non-billing observer) with zero billed tokens.
        let outcome = primerouter_trust::UsageReceiptOutcome {
            status: primerouter_trust::UsageReceiptOutcomeStatus::Failed,
            error_code: Some(classified.api_status.error_code().into()),
            biz_code: Some(classified.api_status.biz_code()),
            http_code: Some(classified.api_status.http_code()),
            message: Some(classified.api_status.message().into()),
            diagnostic: None,
            upstream_error_code: classified.upstream_error_code.clone(),
            upstream_status_code: classified.upstream_status_code,
            error_event_emitted: false,
            terminal_event: Some(
                crate::domain::usage_receipt::ReceiptTerminalEvent::Error
                    .as_str()
                    .into(),
            ),
        };
        completion_request
            .observed_upstream
            .recorder()
            .record_classified_upstream_failure(
                outcome,
                classified.decision.clone(),
                classified.quota_windows.clone(),
            );
        lease.network.finish(
            primerouter_core::relay::NetworkTransportOutcome::Neutral,
            true,
            crate::infrastructure::network_route::NetworkAttemptPhase::Terminal,
            None,
        );
    } else {
        lease.network.finish(
            primerouter_core::relay::NetworkTransportOutcome::Neutral,
            true,
            crate::infrastructure::network_route::NetworkAttemptPhase::Terminal,
            None,
        );
    }
    lease.network.flush().await;
}

pub(super) fn observe_send(
    lease: &OpenAiResponsesWsLease,
    payload: &Value,
    completion_request: &CompletionRequest,
) -> Result<(), OpenAiResponsesWsError> {
    if let Some(conn) = lease.conn.as_ref() {
        let mut url = reqwest::Url::parse(&conn.url).map_err(|error| {
            OpenAiResponsesWsError::transport(
                "parse OpenAI responses websocket URL",
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
                    "parse OpenAI responses websocket URL",
                    error,
                ),
            )
        })?;
        url.set_query(None);
        url.set_fragment(None);
        let _ = url.set_username("");
        let _ = url.set_password(None);
        let upstream = primerouter_trust::UsageReceiptUpstream {
            url: url.to_string(),
            method: "GET".into(),
            sent_model: payload
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string),
            sent_service_tier: crate::infrastructure::http_transport::observed_service_tier(
                payload,
            ),
            sent_speed: None,
            sent_service_tier_observed: Some(true),
            thinking: Some(crate::infrastructure::http_transport::observed_thinking(
                payload,
            )),
            response_received: true,
            status: Some(101),
            execution_config_sha256: None,
            allowed_domains: conn.allowed_domains.clone(),
        };
        completion_request
            .observed_upstream
            .recorder()
            .record_upstream(|facts| {
                facts.upstream = Some(upstream.clone());
            });
        *completion_request
            .observed_upstream
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(upstream);
    }
    Ok(())
}

pub(super) async fn receive_event(
    lease: &mut OpenAiResponsesWsLease,
    signal_observer: Option<&crate::application::upstream_signal::UpstreamSignalObserver>,
    tap: &crate::ports::execution_tap::Tap,
) -> Result<
    (
        String,
        crate::infrastructure::provider::error_identity::EventObservation,
    ),
    OpenAiResponsesWsError,
> {
    let (raw, observation) = lease.read_text().await.map_err(|error| {
        tap.error("upstream-websocket-read", &error);
        OpenAiResponsesWsError::transport("read OpenAI responses websocket", error)
    })?;
    let value: Value = serde_json::from_str(&raw).map_err(|error| {
        OpenAiResponsesWsError::runtime(
            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketEventJsonInvalid,
            "decode OpenAI responses websocket event",
            ErrorCause::source(error),
            true,
        )
    })?;
    // The socket reader has already recorded these original facts before
    // queueing the message. Reuse that observation; never count it twice.
    if let Some(observer) = signal_observer {
        observer.observe_json(raw.as_bytes()).await;
    }
    lease.network.json_event(&value)?;
    Ok((raw, observation))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn event_error(
    observation: &crate::infrastructure::provider::error_identity::EventObservation,
    raw: &str,
    auth_mode: PartnerCredentialAuthMode,
    channel_id: &str,
    provider_code: &str,
    channel_code: &str,
    model: Option<&str>,
    secret_to_redact: Option<&str>,
    response_headers: Option<&HeaderMap>,
    pinned: Option<&crate::domain::compatibility::PinnedFingerprintBundle>,
) -> Option<OpenAiResponsesWsError> {
    if !observation.is_failure_event() {
        return None;
    }
    let ctx = StreamEventFailureContext {
        protocol: UpstreamProtocol::Responses,
        raw_frame: raw,
        canonical: None,
        response_headers,
        auth_mode,
        channel_id,
        provider_code,
        channel_code,
        model,
        http_status_hint: observation.error.as_ref().and_then(|e| e.status),
        secret_to_redact,
        now_millis: now_unix_millis_best_effort(),
        pinned,
    };
    let classified = ErrorClassifier::classify_stream_event_failure(&ctx);
    let classification = classify_openai_responses_ws_error_event(observation, &classified);
    let message = observation
        .error
        .as_ref()
        .and_then(|error| error.message.clone())
        .unwrap_or_else(|| "upstream websocket response did not complete".to_string());
    let reason = format!(
        "OpenAI responses websocket error event: {}: {}",
        classification.reason, message
    );
    let mut error = if let Some(continuation_error) = classification.continuation_error {
        OpenAiResponsesWsError::continuation(
            reason,
            continuation_error,
            classification.can_http_fallback,
        )
    } else {
        OpenAiResponsesWsError {
            http_status: classified.upstream_status_code,
            reason,
            can_http_fallback: classification.can_http_fallback,
            continuation_error: None,
            failure: Some(classified.api_status),
            upstream_code: classified.upstream_error_code.clone(),
            upstream_body: classified.audit_upstream_body.clone(),
            classified: Some(classified),
            proxy_display_name: None,
            source_error: None,
        }
    };
    if error.upstream_code.is_none() {
        error.upstream_code = observation
            .error
            .as_ref()
            .and_then(|error| error.code.clone());
    }
    Some(error)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn openai_responses_ws_run_turn(
    lease: &mut OpenAiResponsesWsLease,
    credential: &StoredPartnerCredential,
    body_text: SourceText,
    payload: &Value,
    start_new_call: bool,
    stream_requested: bool,
    signal_observer: Option<&crate::application::upstream_signal::UpstreamSignalObserver>,
    completion_request: &CompletionRequest,
    lifecycle: &mut LifecycleSession,
) -> Result<OpenAiResponsesWsTurn, OpenAiResponsesWsError> {
    let tap =
        crate::ports::execution_tap::Tap::for_request(completion_request).attempt("websocket-turn");
    let mut capture = tap.lifecycle("upstream-websocket-turn");
    tap.input(completion_request);
    if let Ok(headers) = lease.response_headers() {
        tap.json("upstream-websocket-connection", || {
            json!({
                "connectionId": lease.conn_id(),
                "responseHeaders": tap.headers(headers),
                "captureLayer": "leased-connection",
            })
        });
    }
    if tap.is_enabled() {
        tap.bytes("upstream-websocket-request", body_text.as_str().as_bytes());
    }

    let mut events = Vec::new();
    send_turn(
        lease,
        body_text,
        payload,
        start_new_call,
        completion_request,
        &tap,
    )
    .await?;
    lifecycle.state.history = None;
    let mut response_id = None;
    let mut quota_windows = Vec::new();
    loop {
        let (raw, observation) = receive_event(lease, signal_observer, &tap).await?;
        if observation.rate_limit_event
            && let Ok(pinned) = completion_request.pinned_configuration()
            && let Ok(obs) = crate::domain::error_classifier::extract_vendor_quota_snapshot(
                &pinned,
                crate::domain::error_classifier::VendorQuotaSource::CodexWham,
                &raw,
                &reqwest::header::HeaderMap::new(),
                now_unix_millis_best_effort(),
            )
            && !obs.windows.is_empty()
        {
            quota_windows = obs.windows;
        }
        feedback(
            lifecycle.route,
            &lifecycle.binding,
            &mut lifecycle.protocol,
            &lifecycle.connection,
            &mut lifecycle.state,
            WsFeedbackKind::Message {
                body_text: raw.clone(),
            },
        )?;
        if observation.is_failure_event() {
            let pinned = completion_request.pinned_configuration().ok();
            if let Some(error) = event_error(
                &observation,
                &raw,
                credential.auth_mode,
                &credential.channel_id,
                &credential.llm_provider_code,
                &credential.channel_code,
                Some(completion_request.model().as_str()),
                Some(credential.access_token.as_str()),
                lease.response_headers().ok(),
                pinned.as_ref(),
            ) {
                return Err(error);
            }
        }
        if observation.response_snapshot
            && let Some(id) = observation.response_id.as_deref()
        {
            response_id = Some(id.to_string());
        }
        events.push(raw);
        if observation.response_terminal {
            break;
        }
    }
    capture.finish("terminal_event");
    let output =
        lifecycle
            .protocol
            .call_typed_owned::<WsFrame>(WsFrameInput::AggregateResponse {
                events,
                stream_requested,
            })?;
    let WsFrameOutput::AggregatedResponse { body, content_type } = output else {
        return Err(lifecycle_error(
            "unexpected ws.frame aggregate output variant",
        ));
    };
    Ok(OpenAiResponsesWsTurn {
        body,
        content_type,
        response_id,
        quota_windows,
    })
}

pub(super) async fn send_turn(
    lease: &mut OpenAiResponsesWsLease,
    body_text: SourceText,
    payload: &Value,
    start_new_call: bool,
    completion_request: &CompletionRequest,
    tap: &crate::ports::execution_tap::Tap,
) -> Result<(), OpenAiResponsesWsError> {
    if start_new_call {
        // Archive real preparation facts only at the next actual send boundary.
        completion_request
            .observed_upstream
            .recorder()
            .begin_upstream_call();
    }
    observe_send(lease, payload, completion_request)?;
    lease
        .send_text(body_text, completion_request, tap)
        .await
        .map_err(|error| {
            OpenAiResponsesWsError::transport("write OpenAI responses websocket", error)
        })?;
    Ok(())
}
