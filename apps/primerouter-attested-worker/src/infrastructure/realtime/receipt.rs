use super::*;
use crate::application::completion::receipt::sign_completion_snapshot;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::AttestedWorkerRuntimeStatus;

pub(super) struct RealtimeTurnReceiptDelivery {
    pub(super) usage_receipt_json: String,
    pub(super) terminal_failure: Option<UpstreamFailureDecision>,
    pub(super) quota_windows: Vec<QuotaWindowSnapshot>,
}

pub(super) fn realtime_usage_receipt_json(
    enclave_attested_worker: &EnclaveAttestedWorker,
    context: &RealtimeContext,
    turn_request_id: &str,
    upstream_text: &str,
    latency: Option<UsageReceiptLatencyMetrics>,
) -> RealtimeResult<Option<RealtimeTurnReceiptDelivery>> {
    crate::application::observation::observe_sync("receipt.realtime_sign", || {
        let latency = Some(
            latency.unwrap_or_default().with_connection_metrics(
                &context
                    .connection_metrics
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()),
            ),
        );
        // Raw upstream facts were recorded before projection and queue delivery.
        // The delivered payload is used only to decide when to consume this turn.
        // A raw batch may already include the terminal while this delivery is
        // only created/delta. Consume once at the currently delivered terminal.
        let delivered = serde_json::from_str::<serde_json::Value>(upstream_text).ok();
        let delivered_terminal = delivered.as_ref().is_some_and(|event| {
            event
                .get("type")
                .and_then(serde_json::Value::as_str)
                .and_then(primerouter_core::responses_websocket::ResponsesServerEventKind::parse)
                .is_some_and(
                    primerouter_core::responses_websocket::ResponsesServerEventKind::is_terminal_or_error,
                )
                || (event.get("type").is_none()
                    && event
                        .get("status")
                        .and_then(serde_json::Value::as_str)
                        .and_then(primerouter_trust::UsageReceiptOutcomeStatus::from_wire_name)
                        .is_some())
        });
        if !delivered_terminal {
            return Ok(None);
        }
        let request = realtime_receipt_request(context, turn_request_id);
        let facts = request.observed_upstream.facts().snapshot();
        if let Some(fp) = context.fingerprint_for_turn(turn_request_id) {
            crate::infrastructure::compat_session::on_realtime_turn_completed(
                &fp.binding.binding_id,
                &fp.identity.session_id,
                turn_request_id.to_owned(),
                context.start.model.clone(),
                &facts,
                latency.as_ref(),
            );
        }
        let Some(outcome) = facts.receipt_outcome() else {
            return Ok(None);
        };
        let succeeded = outcome.status == primerouter_trust::UsageReceiptOutcomeStatus::Completed;
        let receipt = sign_completion_snapshot(
            enclave_attested_worker,
            &request,
            &facts,
            &context.credential.account_tier,
            latency,
            Some(realtime_transport(
                context,
                succeeded,
                outcome.error_code.clone(),
            )),
        )?;
        Ok(Some(RealtimeTurnReceiptDelivery {
            usage_receipt_json: receipt,
            terminal_failure: (!succeeded).then(|| facts.terminal_failure()).flatten(),
            quota_windows: facts.quota_windows(),
        }))
    })
}

pub(super) fn realtime_failure_usage_receipt_json(
    enclave_attested_worker: &EnclaveAttestedWorker,
    context: &RealtimeContext,
    turn_request_id: &str,
    error: &AttestedWorkerError,
    latency: Option<UsageReceiptLatencyMetrics>,
) -> RealtimeResult<RealtimeTurnReceiptDelivery> {
    crate::application::observation::observe_sync("receipt.realtime_failure_sign", || {
        let latency = Some(
            latency.unwrap_or_default().with_connection_metrics(
                &context
                    .connection_metrics
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()),
            ),
        );
        let request = realtime_receipt_request(context, turn_request_id);
        request
            .observed_upstream
            .recorder()
            .record_delivery_failure(error, false, None);
        let facts = request.observed_upstream.facts().snapshot();
        if let Some(fp) = context.fingerprint_for_turn(turn_request_id) {
            crate::infrastructure::compat_session::on_realtime_turn_completed(
                &fp.binding.binding_id,
                &fp.identity.session_id,
                turn_request_id.to_owned(),
                context.start.model.clone(),
                &facts,
                latency.as_ref(),
            );
        }
        let receipt = sign_completion_snapshot(
            enclave_attested_worker,
            &request,
            &facts,
            &context.credential.account_tier,
            latency,
            Some(realtime_transport(
                context,
                false,
                Some(error.error_code().to_string()),
            )),
        )?;
        let terminal_failure = if error.failure_decision().is_some() {
            ErrorClassifier::classify_worker_error(error)
        } else {
            facts
                .terminal_failure()
                .unwrap_or_else(|| ErrorClassifier::classify_worker_error(error))
        };
        let mut quota_windows = ErrorClassifier::quota_windows_from_worker_error(error);
        if quota_windows.is_empty() {
            quota_windows = facts.quota_windows();
        }
        Ok(RealtimeTurnReceiptDelivery {
            usage_receipt_json: receipt,
            terminal_failure: Some(terminal_failure),
            quota_windows,
        })
    })
}

/// Observe original WS text once before moderation/delivery can suspend.
/// HTTP projections were already observed by their raw transport; parse them
/// without a recorder only for transport control, never for receipt facts.
pub(super) fn observe_realtime_usage(
    context: &RealtimeContext,
    turn_id: &str,
    text: &str,
) -> RealtimeResult<crate::infrastructure::provider::error_identity::EventObservation> {
    let request = realtime_receipt_request(context, turn_id);
    if context
        .http_fallback
        .load(std::sync::atomic::Ordering::Acquire)
    {
        return crate::infrastructure::provider::error_identity::observe_frame(
            &request.pinned_configuration()?,
            crate::domain::error_classifier::ObservationProtocol::Responses,
            text,
        );
    }
    let observed = crate::infrastructure::provider::error_identity::observe_frame(
        &request,
        crate::domain::error_classifier::ObservationProtocol::Responses,
        text,
    )?;
    super::preparation::observe(context, &request, text)?;
    Ok(observed)
}

pub(super) fn turn_recorder(
    context: &RealtimeContext,
    turn_id: &str,
) -> crate::domain::upstream_facts::UpstreamFactsRecorder {
    context
        .turn_facts
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .entry(turn_id.to_string())
        .or_default()
        .clone()
}

pub(super) fn realtime_receipt_request(
    context: &RealtimeContext,
    turn_request_id: &str,
) -> CompletionRequest {
    let active = context
        .current_responses_source_request
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .filter(|active| active.request_id == turn_request_id)
        .cloned();
    let inbound_operation = AttestedWorkerProviderEndpoint::OpenAiResponses;
    let upstream_operation = if context.credential.auth_mode.is_codex_subscription_token() {
        AttestedWorkerProviderEndpoint::ChatGptCodexResponses
    } else {
        inbound_operation
    };
    {
        let mut request = CompletionRequest::from_source(
            crate::domain::enclave_attested_worker::AttestedWorkerCompletionRequest {
                public_contract_hash: context.start.public_contract_hash.clone(),
                agent_context: context.start.agent_context.clone(),
                request_id: turn_request_id.to_string(),
                llm_provider_code: context.start.llm_provider_code.clone(),
                model: context.start.model.clone(),
                execution_route_policy: context.start.execution_route_policy.clone(),
                reasoning_effort: context.start.reasoning_effort.clone(),
                channel_code: Some(context.credential.channel_code.clone()),
                partner_llm_account_key: Some(context.credential.partner_llm_account_key.clone()),
                partner_llm_account_key_type: Some(
                    context.credential.partner_llm_account_key_type.clone(),
                ),
                inbound_operation,
                operation_path: None,
                http_method: None,
                request_characteristics: Vec::new(),
                body_json: active.as_ref().map(|active| {
                    active
                        .request
                        .public_body()
                        .map(|body| body.source().clone())
                        .unwrap_or_else(|| active.request.raw_message().clone())
                        .into_arc()
                }),
                body_bytes: None,
                body_content_type: None,
                upstream_headers: None,
                request_fingerprint: context.start.request_fingerprint.clone(),
                completion_response_history: active
                    .as_ref()
                    .map(|active| Arc::new(active.request.history().response_history.clone()))
                    .unwrap_or_default(),
                reasoning_content_by_id: active
                    .as_ref()
                    .map(|active| {
                        Arc::new(active.request.history().reasoning_content_by_id.clone())
                    })
                    .unwrap_or_default(),
                allowed_upstream_domains: context.start.allowed_upstream_domains.clone(),
                allow_byok_exact_hosts: context.start.allow_byok_exact_hosts,
            },
        );
        bind_original_realtime_source(&mut request, active.as_deref());
        request.compatibility_bundle = context.start.compatibility_bundle.clone();
        request.reasoning_policy_json = context.start.reasoning_policy_json.clone();
        request.selected_reasoning_source_key = context.start.selected_reasoning_source_key.clone();
        request.reasoning_policy_sha256 = Some({
            use sha2::Digest;
            sha2::Sha256::digest(context.start.reasoning_policy_json.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        });
        request.observed_upstream = context
            .observed_upstream
            .for_turn(turn_recorder(context, turn_request_id));
        request.observed_path_mapping = active
            .as_ref()
            .and_then(|active| active.mapping_status)
            .or_else(|| {
                context
                    .path_mapping_statuses
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .get(turn_request_id)
                    .copied()
            });
        request.bind_account(&context.credential, upstream_operation);
        request.public_contract = context.start.public_contract.clone();
        request.client_response_stream = false;
        request.server_completion_policy = None;
        request
    }
}

fn bind_original_realtime_source(
    request: &mut CompletionRequest,
    active: Option<&RealtimeActiveRequest>,
) {
    if let Some(active) = active {
        request.request_fingerprint = active.request_fingerprint.clone();
        request.completion_response_history =
            Arc::new(active.request.history().response_history.clone());
        request.reasoning_content_by_id =
            Arc::new(active.request.history().reasoning_content_by_id.clone());
        let body_source = active
            .request
            .public_body()
            .map(|body| body.source().clone())
            .unwrap_or_else(|| active.request.raw_message().clone());
        if let Ok(projection) = primerouter_public_api::RequestJson::parse_source(&body_source) {
            let wrapped = projection.get("response").filter(|value| value.is_object());
            let target = wrapped.as_ref().unwrap_or(&projection);
            if let Ok(admitted) =
                crate::domain::completion_admission::PublicRequestAdmission::from_projection(
                    AttestedWorkerProviderEndpoint::OpenAiResponses,
                    target,
                    body_source.clone(),
                )
                && admitted.intent().effort == active.request.original_effort()
            {
                request.admitted_public_request = Some(admitted);
            }
        }
    }
    request
        .observed_upstream
        .set_mapping(active.and_then(|active| active.directory_mapping.clone()));
    if let Some(context) = active.and_then(|active| active.mapping_context.as_ref()) {
        request.agent_context = context.clone();
    }
}

/// Bind a send to the active turn at queue admission, not to an eager metadata
/// template or a later mutable turn-ID read in the HTTP worker task.
pub(super) fn realtime_http_turn_request(
    template: &CompletionRequest,
    active: &RealtimeActiveRequest,
    turn_id: &str,
    recorder: crate::domain::upstream_facts::UpstreamFactsRecorder,
) -> RealtimeResult<CompletionRequest> {
    if active.request_id != turn_id {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeTurnQueueRestoreFailed,
            "bind HTTP fallback source turn",
            "active source and transport turn do not match",
        ));
    }
    let mut request = template.for_turn(turn_id.to_string());
    request.observed_upstream = template.observed_upstream.for_turn(recorder);
    request.observed_path_mapping = active.mapping_status;
    bind_original_realtime_source(&mut request, Some(active));
    Ok(request)
}

pub(super) struct RealtimeTurnLatencyState {
    processing_started_at: Instant,
    upstream_started_at: Option<Instant>,
    first_upstream_event_seen: bool,
    first_emit_seen: bool,
    metrics: UsageReceiptLatencyMetrics,
}

impl RealtimeTurnLatencyState {
    pub(super) fn new() -> Self {
        Self {
            processing_started_at: Instant::now(),
            upstream_started_at: None,
            first_upstream_event_seen: false,
            first_emit_seen: false,
            metrics: UsageReceiptLatencyMetrics::default(),
        }
    }

    pub(super) fn mark_upstream_started(&mut self) {
        self.metrics.attested_worker_pre_upstream_latency_millis =
            Some(realtime_elapsed_millis(self.processing_started_at));
        self.upstream_started_at = Some(Instant::now());
    }

    pub(super) fn mark_upstream_first_event(&mut self) {
        if self.first_upstream_event_seen {
            return;
        }
        let Some(upstream_started_at) = self.upstream_started_at else {
            return;
        };
        self.first_upstream_event_seen = true;
        self.metrics
            .attested_worker_upstream_first_chunk_latency_millis =
            Some(realtime_elapsed_millis(upstream_started_at));
    }

    pub(super) fn mark_first_emit(&mut self) {
        if self.first_emit_seen {
            return;
        }
        self.first_emit_seen = true;
        self.metrics.attested_worker_first_emit_chunk_latency_millis =
            Some(realtime_elapsed_millis(self.processing_started_at));
    }

    pub(super) fn metrics(&self) -> UsageReceiptLatencyMetrics {
        self.metrics.clone()
    }
}

fn realtime_elapsed_millis(started_at: Instant) -> u64 {
    u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn realtime_transport(
    context: &RealtimeContext,
    succeeded: bool,
    error: Option<String>,
) -> UsageReceiptTransport {
    let http = context
        .http_fallback
        .load(std::sync::atomic::Ordering::Acquire);
    let kind = if http {
        primerouter_trust::ReceiptTransportKind::Http
    } else {
        primerouter_trust::ReceiptTransportKind::Websocket
    };
    let outcome = if http {
        primerouter_trust::ReceiptWebSocketOutcome::Skipped
    } else if succeeded {
        primerouter_trust::ReceiptWebSocketOutcome::Success
    } else {
        primerouter_trust::ReceiptWebSocketOutcome::Failure
    };
    UsageReceiptTransport::new(
        primerouter_trust::ReceiptTransportFamily::CodexResponses,
        primerouter_trust::ReceiptTransportPolicyMode::AutoSessionRoute,
        kind,
        Some(kind),
        Some(outcome),
        if http {
            Some("route_health_http".into())
        } else {
            error
        },
    )
}

pub(super) async fn send_inflight_transport_receipt(
    sender: &RealtimeSender,
    start_frame: &EncryptedRealtimeFrame,
    sequence: u64,
    worker: &EnclaveAttestedWorker,
    context: &RealtimeContext,
    queue: &RealtimeTurnQueue,
    error: &AttestedWorkerError,
    latency: Option<&RealtimeTurnLatencyState>,
) -> RealtimeResult<bool> {
    if !queue.in_flight() {
        return Ok(false);
    }
    let Some(turn_id) = queue.current_request_id() else {
        return Ok(false);
    };
    send_realtime_failure_receipt(
        sender,
        start_frame,
        sequence,
        worker,
        context,
        turn_id.as_str(),
        error,
        latency,
    )
    .await?;
    Ok(true)
}

/// Called once per real WS model send. HTTP fallback observes at its HTTP transport.
pub(super) fn begin_realtime_upstream_call(context: &RealtimeContext) {
    if !context
        .http_fallback
        .load(std::sync::atomic::Ordering::Acquire)
    {
        let turn_id = context
            .transport_turn_id
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        turn_recorder(context, &turn_id).begin_upstream_call();
    }
}

/// Explicit caller cancellation is a local delivery fact, never a fabricated upstream terminal.
pub(super) async fn send_realtime_cancellation_receipt(
    sender: &RealtimeSender,
    start_frame: &EncryptedRealtimeFrame,
    sequence: u64,
    worker: &EnclaveAttestedWorker,
    context: &RealtimeContext,
    turn_id: &str,
    latency: Option<&RealtimeTurnLatencyState>,
) -> RealtimeResult<()> {
    let request = realtime_receipt_request(context, turn_id);
    request
        .observed_upstream
        .recorder()
        .record_delivery_cancellation();
    let facts = request.observed_upstream.facts().snapshot();
    let latency = latency
        .map(RealtimeTurnLatencyState::metrics)
        .unwrap_or_default()
        .with_connection_metrics(
            &context
                .connection_metrics
                .lock()
                .unwrap_or_else(|p| p.into_inner()),
        );
    if let Some(fp) = context.fingerprint_for_turn(turn_id) {
        crate::infrastructure::compat_session::on_realtime_turn_completed(
            &fp.binding.binding_id,
            &fp.identity.session_id,
            turn_id.to_owned(),
            context.start.model.clone(),
            &facts,
            Some(&latency),
        );
    }
    let receipt = sign_completion_snapshot(
        worker,
        &request,
        &facts,
        &context.credential.account_tier,
        Some(latency),
        Some(realtime_transport(context, false, None)),
    )?;
    let mut frame = realtime_frame(
        start_frame,
        sequence,
        RealtimeFrameKind::AttestedWorkerMessage,
        String::new(),
        None,
        None,
        Some(receipt),
        None,
        false,
    );
    frame.turn_request_id = turn_id.to_string();
    frame.failure = facts.terminal_failure();
    let mut quota_windows = facts.quota_windows();
    if quota_windows.is_empty() {
        quota_windows = context.upstream_quota_windows.lock().await.clone();
    }
    frame.quota_windows = quota_windows;
    sender.send(Ok(frame)).await
}
