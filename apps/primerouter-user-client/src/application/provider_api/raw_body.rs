use super::*;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::ports::provider_api::{RelayCompletionFrameRead, RelayCompletionStream};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use primerouter_trust::AttestationDocument;
use primerouter_trust::UsageReceiptOutcomeStatus;
use std::collections::BTreeMap;
use std::time::Instant;

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AttestedWorkerCompletionStartChunkPayload<'a> {
    request_id: &'a str,
    chunk_index: u32,
    chunk_count: u32,
    final_chunk: bool,
    data_b64: String,
}

pub(crate) fn execute_raw_body_endpoint(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    endpoint: &str,
    request: &ProviderApiRequest<'_>,
) -> UserClientResult<RelayCompletionResult> {
    if request.body.is_empty() {
        return Err(UserClientError::new(
            UserClientApiStatus::RequestBodyRequired,
            "request body is required",
        ));
    }
    let content_type = request.header("content-type").ok_or_else(|| {
        UserClientError::new(
            UserClientApiStatus::RequestContentTypeRequired,
            "request content-type is required",
        )
    })?;
    let requested_model =
        multipart_text_field(content_type, request.body, "model").ok_or_else(|| {
            UserClientError::new(
                UserClientApiStatus::MultipartModelRequired,
                "multipart request body model is required",
            )
        })?;
    let request_id = request.request_id.clone();
    let inbound_operation = inbound_operation(endpoint)?;
    let mut agent_context = request.agent_context.clone();
    populate_local_home_if_missing(&mut agent_context, request.local_loopback);
    execute_relay_completion(
        service,
        RelayCompletionRequest {
            public_contract: &request.public_contract,
            agent_context: Some(&agent_context),
            config,
            request_id: &request_id,
            model: &requested_model,
            cache_session_key: None,
            inbound_operation,
            operation_path: None,
            http_method: None,
            request_characteristics: direct_request_characteristics(inbound_operation),
            body_json: None,
            body_bytes_base64: Some(request.body),
            body_content_type: Some(content_type),
            upstream_headers: None,
            completion_response_history: None,
            reasoning_content_by_id: None,
            retry_of_request_id: None,
            request_type: request.request_type,
            requested_reasoning_effort: None,
            precomputed_reasoning_intent: None,
            precomputed_service_tier: None,
            fallback_from_model: None,
            referenced_file_ids: &[],
            prepared_route_override: None,
        },
    )
}

pub(crate) fn execute_upstream_file_upload(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    request: &ProviderApiRequest<'_>,
) -> UserClientResult<RelayCompletionResult> {
    if request.body.is_empty() {
        return Err(UserClientError::new(
            UserClientApiStatus::RequestBodyRequired,
            "request body is required",
        ));
    }
    let content_type = request.header("content-type").ok_or_else(|| {
        UserClientError::new(
            UserClientApiStatus::RequestContentTypeRequired,
            "request content-type is required",
        )
    })?;
    let mut agent_context = request.agent_context.clone();
    populate_local_home_if_missing(&mut agent_context, request.local_loopback);
    let prepared_route = service.trust_verifier.prepare_upstream_file_upload(
        config,
        &request.request_id,
        Some(&agent_context),
    )?;
    execute_relay_completion(
        service,
        RelayCompletionRequest {
            public_contract: &request.public_contract,
            agent_context: Some(&agent_context),
            config,
            request_id: &request.request_id,
            model: prepared_route.model.as_str(),
            cache_session_key: None,
            inbound_operation: InboundOperation::OpenAiFiles,
            operation_path: None,
            http_method: Some(primerouter_core::protocol::HttpMethod::Post),
            request_characteristics: &[],
            body_json: None,
            body_bytes_base64: Some(request.body),
            body_content_type: Some(content_type),
            upstream_headers: None,
            completion_response_history: None,
            reasoning_content_by_id: None,
            retry_of_request_id: None,
            request_type: RelayRequestType::Sync,
            requested_reasoning_effort: None,
            precomputed_reasoning_intent: None,
            precomputed_service_tier: Some(None),
            fallback_from_model: None,
            referenced_file_ids: &[],
            prepared_route_override: Some(&prepared_route),
        },
    )
}

pub(crate) fn execute_upstream_file_access(
    service: &ClientProviderApiService<'_>,
    config: &ClientServiceConfig,
    request: &ProviderApiRequest<'_>,
    file_id: &str,
    http_method: primerouter_core::protocol::HttpMethod,
    content: bool,
) -> UserClientResult<RelayCompletionResult> {
    let mut agent_context = request.agent_context.clone();
    populate_local_home_if_missing(&mut agent_context, request.local_loopback);
    let prepared_route = service.trust_verifier.prepare_upstream_file_access(
        config,
        &request.request_id,
        file_id,
        http_method,
        content,
        Some(&agent_context),
    )?;
    let operation_path = if content {
        format!("/{file_id}/content")
    } else {
        format!("/{file_id}")
    };
    execute_relay_completion(
        service,
        RelayCompletionRequest {
            public_contract: &request.public_contract,
            agent_context: Some(&agent_context),
            config,
            request_id: &request.request_id,
            model: prepared_route.model.as_str(),
            cache_session_key: None,
            inbound_operation: InboundOperation::OpenAiFiles,
            operation_path: Some(&operation_path),
            http_method: Some(http_method),
            request_characteristics: &[],
            body_json: None,
            body_bytes_base64: None,
            body_content_type: None,
            upstream_headers: None,
            completion_response_history: None,
            reasoning_content_by_id: None,
            retry_of_request_id: None,
            request_type: RelayRequestType::Sync,
            requested_reasoning_effort: None,
            precomputed_reasoning_intent: None,
            precomputed_service_tier: Some(None),
            fallback_from_model: None,
            referenced_file_ids: &[],
            prepared_route_override: Some(&prepared_route),
        },
    )
}

#[derive(Clone, Copy)]
pub(crate) struct RelayCompletionRequest<'a> {
    pub(crate) public_contract: &'a std::sync::Arc<primerouter_public_api::PublicProtocolContract>,
    pub(crate) agent_context: Option<&'a primerouter_compat_contract::agent::AgentRequestContext>,
    pub(crate) config: &'a ClientServiceConfig,
    pub(crate) request_id: &'a str,
    pub(crate) model: &'a str,
    pub(crate) cache_session_key: Option<&'a str>,
    pub(crate) inbound_operation: InboundOperation,
    pub(crate) operation_path: Option<&'a str>,
    pub(crate) http_method: Option<primerouter_core::protocol::HttpMethod>,
    pub(crate) request_characteristics: &'a [RequestCharacteristic],
    pub(crate) body_json: Option<&'a str>,
    pub(crate) body_bytes_base64: Option<&'a [u8]>,
    pub(crate) body_content_type: Option<&'a str>,
    pub(crate) upstream_headers: Option<&'a BTreeMap<String, String>>,
    pub(crate) completion_response_history: Option<
        &'a [crate::domain::provider_api::LocalAttestedWorkerCompletionResponseHistoryItem<'a>],
    >,
    pub(crate) reasoning_content_by_id: Option<&'a BTreeMap<String, String>>,
    pub(crate) retry_of_request_id: Option<&'a str>,
    pub(crate) request_type: crate::domain::provider_api::RelayRequestType,
    pub(crate) requested_reasoning_effort: Option<&'a str>,
    pub(crate) precomputed_reasoning_intent:
        Option<&'a primerouter_core::relay::RequestReasoningIntent>,
    pub(crate) precomputed_service_tier: Option<Option<&'a str>>,
    pub(crate) fallback_from_model: Option<&'a str>,
    pub(crate) referenced_file_ids: &'a [String],
    pub(crate) prepared_route_override:
        Option<&'a crate::domain::provider_api::PreparedRelayCompletionRoute>,
}

pub(crate) fn is_model_fallback_eligible_error(error: &UserClientError) -> bool {
    use crate::domain::error_codes as codes;
    // Supply errors must first exhaust same-model routes at Relay. A generic 503
    // or a single upstream account failure is not authority to change models.
    if error.is_downstream_disconnect() || error.is_response_write_failure() {
        return false;
    }
    error.has_remote_biz_code(codes::NO_ROUTABLE_PARTNER_LLM_ACCOUNT)
        || error.biz_code() == codes::NO_ROUTABLE_PARTNER_LLM_ACCOUNT
}

impl RelayCompletionRequest<'_> {
    pub(crate) fn stream_idle_timeout(&self) -> std::time::Duration {
        if self
            .request_characteristics
            .contains(&RequestCharacteristic::ImageGeneration)
        {
            IMAGE_STREAM_IDLE_TIMEOUT
        } else {
            TEXT_STREAM_IDLE_TIMEOUT
        }
    }
}

pub(crate) fn inbound_operation(value: &str) -> UserClientResult<InboundOperation> {
    InboundOperation::from_wire_name(value).ok_or_else(|| {
        UserClientError::new(
            UserClientApiStatus::InboundOperationUnsupported,
            format!("unsupported inbound operation: {value}"),
        )
    })
}

pub(crate) fn direct_request_characteristics(
    operation: InboundOperation,
) -> &'static [RequestCharacteristic] {
    match operation {
        InboundOperation::OpenAiImagesGenerations | InboundOperation::OpenAiImagesEdits => {
            &[RequestCharacteristic::ImageGeneration]
        }
        _ => &[],
    }
}

pub(crate) fn execute_relay_completion(
    service: &ClientProviderApiService<'_>,
    request: RelayCompletionRequest<'_>,
) -> UserClientResult<RelayCompletionResult> {
    execute_relay_completion_with_sse_observer(service, request, None)
}

pub(crate) enum CompletionSseEvent<'a> {
    Chunk(&'a [u8]),
    RetryReset,
}

pub(super) type CompletionSseObserver<'a> =
    dyn FnMut(CompletionSseEvent<'_>) -> UserClientResult<bool> + 'a;

pub(super) fn execute_relay_completion_with_sse_observer(
    service: &ClientProviderApiService<'_>,
    request: RelayCompletionRequest<'_>,
    mut observer: Option<&mut CompletionSseObserver<'_>>,
) -> UserClientResult<RelayCompletionResult> {
    let mut request_id = request.request_id.to_owned();
    let mut retry_of_request_id = request.retry_of_request_id.map(str::to_owned);
    loop {
        let attempt = RelayCompletionRequest {
            request_id: &request_id,
            retry_of_request_id: retry_of_request_id.as_deref(),
            ..request
        };
        let mut wrote_output = false;
        let result = {
            let mut observe_sse = |bytes: &[u8]| {
                if let Some(observer) = observer.as_deref_mut() {
                    wrote_output |= observer(CompletionSseEvent::Chunk(bytes))?;
                }
                Ok(())
            };
            execute_relay_completion_once(service, attempt, &mut observe_sse)
        };
        match result {
            Err(error)
                if !wrote_output
                    && error.has_remote_biz_code(
                        crate::domain::error_codes::FRESH_ROUTE_RETRY_REQUIRED,
                    )
                    && !request
                        .request_characteristics
                        .contains(&RequestCharacteristic::ImageGeneration) =>
            {
                if let Some(observer) = observer.as_deref_mut() {
                    let _ = observer(CompletionSseEvent::RetryReset)?;
                }
                retry_of_request_id = Some(request_id);
                request_id = new_request_id();
            }
            result => return result,
        }
    }
}

fn execute_relay_completion_once(
    service: &ClientProviderApiService<'_>,
    request: RelayCompletionRequest<'_>,
    observe_sse: &mut dyn FnMut(&[u8]) -> UserClientResult<()>,
) -> UserClientResult<RelayCompletionResult> {
    let idle_timeout = request.stream_idle_timeout();
    let mut opened = open_relay_completion(service, request)?;
    let result = (|| -> UserClientResult<RelayCompletionResult> {
        let mut accumulator = RelayCompletionPayloadAccumulator::buffered()
            .with_agent_context(&opened.agent_context)
            .with_request_id(&opened.request_id)
            .with_anthropic(request.inbound_operation == InboundOperation::ClaudeMessages);
        let mut saw_payload = false;
        {
            // Consume sideband frames as they arrive, including before a terminal
            // Relay error. A buffered model response must not delay or discard them.
            let mut observe = |mut chunk: RelayCompletionChunk| -> UserClientResult<()> {
                if let Some(payload) = chunk.payload.take() {
                    saw_payload = true;
                    let payload = opened
                        .session
                        .decrypt_attested_worker_json(&payload)
                        .map_err(|error| {
                            UserClientError::new(
                                UserClientApiStatus::BufferedCompletionPayloadDecryptFailed,
                                error.to_string(),
                            )
                            .with_source(error)
                        })?;
                    let bytes = accumulator.observe_payload(&payload)?;
                    if !bytes.is_empty() && accumulator.is_event_stream() {
                        observe_sse(&bytes)?;
                    }
                }
                if let Some(original) = chunk.usage_receipt_json.as_deref() {
                    let outcome = usage_receipt_from_json(
                        original,
                        &opened.attestation,
                        &opened.request_id,
                        &opened.expected_allowed_upstream_domains,
                    )?;
                    opened.evidence_store.save_receipt(
                        &opened.record_scope,
                        &opened.request_id,
                        original,
                    )?;
                    opened.verified_receipt = Some((original.to_string(), outcome));
                }
                Ok(())
            };
            for chunk in std::mem::take(&mut opened.initial_chunks) {
                observe(chunk)?;
            }
            loop {
                match opened.relay_stream.recv_frame_or_timeout(idle_timeout)? {
                    RelayCompletionFrameRead::Frame(frame) => {
                        for chunk in frames_to_chunks(vec![frame])? {
                            observe(chunk)?;
                        }
                    }
                    RelayCompletionFrameRead::Timeout => {
                        return Err(UserClientError::new(
                            UserClientApiStatus::CompletionStreamIdleTimedOut,
                            "Completion stream timed out while waiting for Relay frames",
                        ));
                    }
                    RelayCompletionFrameRead::Closed => break,
                }
            }
        }
        let Some((_, outcome)) = opened.verified_receipt.as_ref() else {
            if !saw_payload {
                return Err(UserClientError::new(
                    UserClientApiStatus::CompletionPayloadMissing,
                    "relay response did not include encrypted payload chunk",
                ));
            }
            return Err(UserClientError::new(
                UserClientApiStatus::UsageReceiptMissing,
                "Worker did not return a terminal receipt",
            ));
        };
        match outcome.status {
            UsageReceiptOutcomeStatus::Completed => {}
            UsageReceiptOutcomeStatus::Cancelled => {
                return Err(UserClientError::new(
                    UserClientApiStatus::SseResponseWriteFailed,
                    "Worker returned a cancelled completion receipt",
                )
                .with_response_write_failure(200, true));
            }
            UsageReceiptOutcomeStatus::Failed | UsageReceiptOutcomeStatus::Incomplete => {
                let identity = super::completion::usage_receipt_error_identity(outcome)?;
                return Err(UserClientError::from_relay_error(
                    Some(identity.clone()),
                    identity.message().to_string(),
                ));
            }
        }
        if !saw_payload {
            return Err(UserClientError::new(
                UserClientApiStatus::CompletionPayloadMissing,
                "relay response did not include encrypted payload chunk",
            ));
        }
        let completion = accumulator.finish()?;

        Ok(RelayCompletionResult {
            content: completion.content,
            content_bytes: completion.content_bytes,
            content_type: completion.content_type,
            response_headers: completion.response_headers,
        })
    })();
    if let Err(ref error) = result {
        opened.finalize_unreceipted_error(error);
    }
    result
}

pub(crate) struct RelayCompletionOpenedStream {
    pub(crate) evidence_store: std::sync::Arc<dyn crate::ports::usage::ClientRequestEvidenceStore>,
    pub(crate) record_scope: crate::domain::usage::UsageScope,
    verified_receipt: Option<(String, primerouter_trust::UsageReceiptOutcome)>,
    finalized: bool,
    pub(crate) agent_context: primerouter_compat_contract::agent::AgentRequestContext,
    pub(crate) relay_stream: crate::ports::provider_api::RelayCompletionStream,
    pub(crate) session: primerouter_trust::crypto::NoiseSession,
    pub(crate) attestation: AttestationDocument,
    pub(crate) expected_allowed_upstream_domains:
        crate::domain::allowed_domains::BuyerAllowedDomainsResolution,
    pub(crate) request_id: String,
    pub(crate) model: String,
    pub(crate) initial_chunks: Vec<RelayCompletionChunk>,
    pub(crate) prefetched_body_chunks: Vec<Vec<u8>>,
    pub(crate) prefetched_receipt_json: Option<String>,
    pub(crate) prefetched_error: Option<primerouter_error_contract::RemoteErrorIdentity>,
    pub(crate) prefetched_inline_semantic_error: Option<crate::domain::realtime::UpstreamErrorKind>,
    pub(crate) prefetched_payload_accumulator: Option<RelayCompletionPayloadAccumulator>,
}

pub(crate) enum RelayCompletionPrefetch {
    Ready,
    Cancelled,
    Failed(String),
    FreshRouteRetryRequired(String),
}

impl RelayCompletionOpenedStream {
    pub(crate) fn accept_receipt(
        &mut self,
        original: &str,
    ) -> UserClientResult<primerouter_trust::UsageReceiptOutcome> {
        if let Some((known, outcome)) = &self.verified_receipt
            && known == original
        {
            return Ok(outcome.clone());
        }
        let outcome = usage_receipt_from_json(
            original,
            &self.attestation,
            &self.request_id,
            &self.expected_allowed_upstream_domains,
        )?;
        self.evidence_store
            .save_receipt(&self.record_scope, &self.request_id, original)?;
        self.verified_receipt = Some((original.to_string(), outcome.clone()));
        Ok(outcome)
    }

    pub(crate) fn finalize_unreceipted_error(&mut self, error: &UserClientError) {
        if self.verified_receipt.is_some() || self.finalized {
            return;
        }
        self.finalized = true;
        let result = if error.is_downstream_disconnect() {
            self.evidence_store.cancel_local_record(
                &self.record_scope,
                &self.request_id,
                Some(error.safe_message()),
            )
        } else {
            self.evidence_store
                .fail_preparation(&self.record_scope, &self.request_id, error)
        };
        if let Err(persistence) = result {
            tracing::warn!(
                request_id = %self.request_id,
                error = %persistence,
                "failed to finalize unreceipted completion record"
            );
        }
    }

    pub(crate) fn finalize_unreceipted_cancel(&mut self, reason: &str) {
        if self.verified_receipt.is_some() || self.finalized {
            return;
        }
        self.finalized = true;
        if let Err(persistence) = self.evidence_store.cancel_local_record(
            &self.record_scope,
            &self.request_id,
            Some(reason),
        ) {
            tracing::warn!(
                request_id = %self.request_id,
                error = %persistence,
                "failed to cancel unreceipted completion record"
            );
        }
    }

    pub(crate) fn prefetch_first_result(
        &mut self,
        wait_timeout: std::time::Duration,
        inbound_operation_name: &str,
    ) -> UserClientResult<RelayCompletionPrefetch> {
        let deadline = Instant::now() + wait_timeout;
        let mut accumulator = RelayCompletionPayloadAccumulator::streaming()
            .with_agent_context(&self.agent_context)
            .with_request_id(&self.request_id)
            .with_anthropic(
                inbound_operation_name == primerouter_core::protocol::operation::CLAUDE_MESSAGES,
            );
        let mut inspector = CompletionPrefetchInspector::new(inbound_operation_name);
        let mut initial_chunks = std::mem::take(&mut self.initial_chunks).into_iter();
        while let Some(chunk) = initial_chunks.next() {
            if let Some(result) =
                self.observe_prefetched_chunk(chunk, &mut accumulator, &mut inspector)?
            {
                if !inspector.has_client_visible_output() {
                    self.prefetched_inline_semantic_error = accumulator.withheld_semantic_error();
                }
                self.initial_chunks = initial_chunks.collect();
                self.prefetched_payload_accumulator = Some(accumulator);
                return Ok(result);
            }
        }
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                if !inspector.has_client_visible_output() {
                    self.prefetched_inline_semantic_error = accumulator.withheld_semantic_error();
                }
                self.prefetched_payload_accumulator = Some(accumulator);
                return Ok(RelayCompletionPrefetch::Ready);
            }
            match self.relay_stream.recv_frame_or_timeout(remaining)? {
                RelayCompletionFrameRead::Frame(frame)
                    if frame.kind == RelayCompletionFrameKind::Error =>
                {
                    if !inspector.has_client_visible_output() {
                        self.prefetched_inline_semantic_error =
                            accumulator.withheld_semantic_error();
                    }
                    self.prefetched_payload_accumulator = Some(accumulator);
                    if let Some(validation_error) = frame.remote_error_validation_error {
                        return Err(UserClientError::new(
                            completion_identity_validation_status(&validation_error),
                            format!(
                                "{validation_error}; {}",
                                frame.transport_diagnostic.as_deref().unwrap_or_default()
                            ),
                        ));
                    }
                    let remote_error = frame.remote_error.ok_or_else(|| {
                        UserClientError::new(
                            UserClientApiStatus::CompletionErrorIdentityMissing,
                            format!("Relay completion error frame did not include an error identity; {}", frame.transport_diagnostic.as_deref().unwrap_or_default()),
                        )
                    })?;
                    let reason = remote_error.message().to_string();
                    self.prefetched_error = Some(remote_error.clone());
                    return Ok(
                        if remote_error.biz_code()
                            == crate::domain::error_codes::FRESH_ROUTE_RETRY_REQUIRED
                        {
                            RelayCompletionPrefetch::FreshRouteRetryRequired(reason)
                        } else {
                            RelayCompletionPrefetch::Failed(reason)
                        },
                    );
                }
                RelayCompletionFrameRead::Frame(frame) => {
                    for chunk in frames_to_chunks(vec![frame])? {
                        if let Some(result) =
                            self.observe_prefetched_chunk(chunk, &mut accumulator, &mut inspector)?
                        {
                            if !inspector.has_client_visible_output() {
                                self.prefetched_inline_semantic_error =
                                    accumulator.withheld_semantic_error();
                            }
                            self.prefetched_payload_accumulator = Some(accumulator);
                            return Ok(result);
                        }
                    }
                }
                RelayCompletionFrameRead::Timeout => {
                    if !inspector.has_client_visible_output() {
                        self.prefetched_inline_semantic_error =
                            accumulator.withheld_semantic_error();
                    }
                    self.prefetched_payload_accumulator = Some(accumulator);
                    return Ok(RelayCompletionPrefetch::Ready);
                }
                RelayCompletionFrameRead::Closed => {
                    if !inspector.has_client_visible_output() {
                        self.prefetched_inline_semantic_error =
                            accumulator.withheld_semantic_error();
                    }
                    self.prefetched_payload_accumulator = Some(accumulator);
                    return Ok(RelayCompletionPrefetch::Failed(
                        "relay completion stream closed before output".to_string(),
                    ));
                }
            }
        }
    }

    fn observe_prefetched_chunk(
        &mut self,
        chunk: RelayCompletionChunk,
        accumulator: &mut RelayCompletionPayloadAccumulator,
        inspector: &mut CompletionPrefetchInspector,
    ) -> UserClientResult<Option<RelayCompletionPrefetch>> {
        if let Some(payload) = chunk.payload.as_ref() {
            let payload = self
                .session
                .decrypt_attested_worker_json(payload)
                .map_err(|error| {
                    UserClientError::new(
                        UserClientApiStatus::PrefetchedCompletionPayloadDecryptFailed,
                        error.to_string(),
                    )
                    .with_source(error)
                })?;
            let bytes = accumulator.observe_payload(&payload)?;
            inspector.observe(&bytes);
            self.prefetched_body_chunks.push(bytes);
        }
        if let Some(receipt_json) = chunk.usage_receipt_json {
            let outcome = self.accept_receipt(&receipt_json)?;
            self.prefetched_receipt_json = Some(receipt_json);
            match outcome.status {
                UsageReceiptOutcomeStatus::Completed => {
                    accumulator.ensure_metadata_complete()?;
                    return Ok(Some(RelayCompletionPrefetch::Ready));
                }
                UsageReceiptOutcomeStatus::Cancelled => {
                    return Ok(Some(RelayCompletionPrefetch::Cancelled));
                }
                UsageReceiptOutcomeStatus::Failed | UsageReceiptOutcomeStatus::Incomplete => {
                    let error_identity = super::completion::usage_receipt_error_identity(&outcome)?;
                    self.prefetched_error = Some(error_identity.clone());
                    return Ok(Some(RelayCompletionPrefetch::Failed(
                        error_identity.message().to_string(),
                    )));
                }
            }
        }
        Ok(inspector
            .has_client_visible_output()
            .then_some(RelayCompletionPrefetch::Ready))
    }
}

impl Drop for RelayCompletionOpenedStream {
    fn drop(&mut self) {
        if self.verified_receipt.is_none() && !self.finalized {
            self.finalize_unreceipted_cancel(
                "Completion stream ended before terminal usage receipt",
            );
        }
    }
}

struct CompletionPrefetchInspector {
    inbound_operation_name: String,
    buffer: Vec<u8>,
    client_visible_output: bool,
}

impl CompletionPrefetchInspector {
    fn new(inbound_operation_name: &str) -> Self {
        Self {
            inbound_operation_name: inbound_operation_name.to_string(),
            buffer: Vec::new(),
            client_visible_output: false,
        }
    }

    fn observe(&mut self, bytes: &[u8]) {
        if bytes.is_empty() || self.client_visible_output {
            return;
        }
        self.buffer.extend_from_slice(bytes);
        while let Some((event, consumed)) = next_completion_sse_event(&self.buffer) {
            if prefetch_event_is_client_visible(&event, &self.inbound_operation_name) {
                self.client_visible_output = true;
                return;
            }
            self.buffer.drain(..consumed);
        }
    }

    fn has_client_visible_output(&self) -> bool {
        self.client_visible_output
    }
}

pub(crate) fn next_completion_sse_event(buffer: &[u8]) -> Option<(Vec<u8>, usize)> {
    let lf = buffer
        .windows(2)
        .position(|part| part == b"\n\n")
        .map(|index| (index, 2_usize));
    let crlf = buffer
        .windows(4)
        .position(|part| part == b"\r\n\r\n")
        .map(|index| (index, 4_usize));
    let (index, delimiter_len) = match (lf, crlf) {
        (Some(a), Some(b)) => {
            if a.0 <= b.0 {
                a
            } else {
                b
            }
        }
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return None,
    };
    Some((buffer[..index].to_vec(), index + delimiter_len))
}

fn prefetch_event_is_client_visible(event: &[u8], inbound_operation_name: &str) -> bool {
    let text = String::from_utf8_lossy(event);
    let data = text
        .lines()
        .filter_map(|line| line.strip_prefix("data:").map(str::trim_start))
        .collect::<Vec<_>>()
        .join("\n");
    if data.is_empty() {
        return false;
    }
    if data.trim() == "[DONE]" {
        return inbound_operation_name
            == primerouter_core::protocol::operation::OPENAI_CHAT_COMPLETIONS;
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&data) else {
        return true;
    };
    if value.get("error").is_some_and(|error| !error.is_null()) {
        return false;
    }
    match inbound_operation_name {
        primerouter_core::protocol::operation::OPENAI_RESPONSES => value
            .get("type")
            .and_then(serde_json::Value::as_str)
            .and_then(primerouter_core::responses_websocket::ResponsesServerEventKind::parse)
            .is_some_and(|kind| {
                use primerouter_core::responses_websocket::{
                    ResponsesServerEventKind, ResponsesTerminalEvent,
                };
                matches!(
                    kind,
                    ResponsesServerEventKind::OutputTextDelta
                        | ResponsesServerEventKind::ReasoningDelta
                        | ResponsesServerEventKind::OutputItemAdded
                        | ResponsesServerEventKind::OutputItemDone
                        | ResponsesServerEventKind::OutputDelta
                        | ResponsesServerEventKind::Terminal(ResponsesTerminalEvent::Completed)
                )
            }),
        primerouter_core::protocol::operation::CLAUDE_MESSAGES => matches!(
            value.get("type").and_then(serde_json::Value::as_str),
            Some("content_block_start" | "content_block_delta" | "message_stop")
        ),
        primerouter_core::protocol::operation::OPENAI_AUDIO_SPEECH => matches!(
            value.get("type").and_then(serde_json::Value::as_str),
            Some("speech.audio.delta" | "speech.audio.done")
        ),
        primerouter_core::protocol::operation::OPENAI_AUDIO_TRANSCRIPTIONS
        | primerouter_core::protocol::operation::OPENAI_AUDIO_TRANSLATIONS => matches!(
            value.get("type").and_then(serde_json::Value::as_str),
            Some("transcript.text.delta" | "transcript.text.done")
        ),
        primerouter_core::protocol::operation::GOOGLE_STREAM_GENERATE_CONTENT => value
            .get("candidates")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|candidates| {
                candidates.iter().any(|candidate| {
                    candidate
                        .pointer("/content/parts")
                        .and_then(serde_json::Value::as_array)
                        .is_some_and(|parts| !parts.is_empty())
                        || candidate
                            .get("finishReason")
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|reason| !reason.is_empty())
                })
            }),
        primerouter_core::protocol::operation::GOOGLE_INTERACTIONS => {
            let kind = value
                .get("event_type")
                .or_else(|| value.get("type"))
                .and_then(serde_json::Value::as_str);
            !matches!(
                kind,
                Some("interaction.start" | "interaction.in_progress" | "ping")
            )
        }
        _ => value
            .get("choices")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|choices| {
                choices.iter().any(|choice| {
                    choice
                        .get("delta")
                        .and_then(serde_json::Value::as_object)
                        .is_some_and(|delta| delta.keys().any(|key| key != "role"))
                        || choice
                            .get("finish_reason")
                            .is_some_and(|reason| !reason.is_null())
                })
            }),
    }
}

pub(crate) fn open_relay_completion(
    service: &ClientProviderApiService<'_>,
    request: RelayCompletionRequest<'_>,
) -> UserClientResult<RelayCompletionOpenedStream> {
    ensure_request_active(service)?;
    let config = request.config;
    let needs_body_parse = request.precomputed_reasoning_intent.is_none()
        || request.precomputed_service_tier.is_none();
    let reasoning_body = if needs_body_parse {
        request
            .body_json
            .map(|body| {
                serde_json::from_str::<serde_json::Value>(body).map_err(|error| {
                    UserClientError::new(
                        UserClientApiStatus::CompletionRouteHintInvalid,
                        error.to_string(),
                    )
                    .with_source(error)
                })
            })
            .transpose()?
    } else {
        None
    };
    let computed_reasoning_intent = if request.precomputed_reasoning_intent.is_none() {
        Some(
            primerouter_core::relay::RequestReasoningIntent::from_request(
                request.inbound_operation.as_wire_name(),
                reasoning_body.as_ref().unwrap_or(&serde_json::Value::Null),
            ),
        )
    } else {
        None
    };
    let reasoning_intent = request
        .precomputed_reasoning_intent
        .or(computed_reasoning_intent.as_ref())
        .expect("reasoning intent is either precomputed or computed");
    let (relay_provider_code, prepared_route) =
        if let Some(override_route) = request.prepared_route_override {
            let provider = if override_route.provider_code.trim().is_empty() {
                primerouter_core::protocol::ProviderId::OpenAi
                    .as_str()
                    .to_string()
            } else {
                override_route.provider_code.trim().to_string()
            };
            (provider, override_route.clone())
        } else {
            let (relay_provider_code, candidate_provider_codes) =
                super::model::relay_route_target(config, request.model)?;
            let computed_service_tier = if request.precomputed_service_tier.is_none() {
                super::resolve_effective_service_tier(
                    config,
                    request.operation_path,
                    reasoning_body.as_ref(),
                    request.upstream_headers,
                    request.model,
                )
            } else {
                None
            };
            let requested_service_tier = match request.precomputed_service_tier {
                Some(tier) => tier,
                None => computed_service_tier.as_deref(),
            };
            let prepared_route = service.trust_verifier.prepare_completion_route(
                config,
                request.request_id,
                &relay_provider_code,
                &candidate_provider_codes,
                request.model,
                request.cache_session_key,
                request.inbound_operation,
                request.operation_path,
                request.request_characteristics,
                request.request_type,
                request.retry_of_request_id,
                request.requested_reasoning_effort,
                Some(reasoning_intent),
                request.agent_context,
                requested_service_tier,
                request.fallback_from_model,
                request.referenced_file_ids,
            )?;
            (relay_provider_code, prepared_route)
        };
    let record_scope = crate::application::usage::scope(config);
    let result = (|| -> UserClientResult<RelayCompletionOpenedStream> {
        let selected_provider_code = if prepared_route.provider_code.trim().is_empty() {
            relay_provider_code.as_str()
        } else {
            prepared_route.provider_code.trim()
        };
        let attestation = prepared_route.attestation_document.clone();
        let model = request.model;
        let body = completion_request_body(&request)?;
        let body_sha256 = hex_sha256(&body.bytes);
        let agent_context = request.agent_context.cloned().unwrap_or_default();
        let execution_route_policy = primerouter_core::relay::ExecutionRoutePolicy::default();
        let attested_worker_payload = LocalAttestedWorkerCompletionStartPayload {
            execution_route_policy: &execution_route_policy,
            public_contract_hash: request.public_contract.hash(),
            agent_context: &agent_context,
            request_id: request.request_id,
            llm_provider_code: selected_provider_code,
            model,
            inbound_operation: request.inbound_operation,
            operation_path: request.operation_path,
            http_method: request.http_method,
            request_characteristics: request.request_characteristics,
            body_content_type: request.body_content_type,
            body_encoding: Some(body.encoding),
            body_length: body.bytes.len() as u64,
            body_sha256: &body_sha256,
            upstream_headers: request.upstream_headers,
            completion_response_history: request.completion_response_history,
            reasoning_content_by_id: request.reasoning_content_by_id,
            allowed_upstream_domains: prepared_route
                .buyer_allowed_upstream_domains
                .wire_domains(),
            allow_byok_exact_hosts: prepared_route
                .buyer_allowed_upstream_domains
                .allow_byok_exact_hosts(),
        };
        let (noise_handshake_b64, pending_session) = prepare_client_session(
            &attestation.attested_worker_public_key_b64,
            request.request_id,
        )
        .map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::CompletionSessionPreparationFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
        let mut start_frame = RelayCompletionFrame::session_start(
            request.request_id,
            selected_provider_code,
            model,
            &prepared_route.route_token,
            noise_handshake_b64,
            RelayCompletionRequestMetadata {
                inbound_operation: request.inbound_operation,
                operation_path: request.operation_path,
                request_type: request.request_type,
                client_request_source: request
                    .agent_context
                    .map(|context| context.source.clone())
                    .unwrap_or_else(|| primerouter_compat_contract::agent::UNKNOWN_AGENT.to_owned()),
                client_request_source_version: request
                    .agent_context
                    .and_then(|context| context.source_version.clone())
                    .unwrap_or_default(),
            },
            request.request_characteristics,
        );
        start_frame.user_client_json =
            serde_json::to_string(&config.client_instance).map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::CompletionRouteRequestSerializationFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?;
        if let Some(cache_session_key) = request
            .cache_session_key
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            start_frame.cache_session_key = cache_session_key.to_string();
        }
        ensure_request_active(service)?;
        let (relay_stream, start_frames) = service.relay.open_completion_stream(
            config,
            start_frame,
            service.cancellation.clone(),
        )?;
        let response_handshake_b64 = start_frames
            .iter()
            .find_map(|frame| {
                if frame.kind == RelayCompletionFrameKind::ResponseHandshake
                    && !frame.noise_handshake_b64.is_empty()
                {
                    Some(frame.noise_handshake_b64.as_str())
                } else {
                    None
                }
            })
            .ok_or_else(|| {
                UserClientError::new(
                    UserClientApiStatus::CompletionHandshakeMissing,
                    "relay response did not include worker Noise response handshake",
                )
            })?;
        let mut session = pending_session
            .finish(response_handshake_b64)
            .map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::CompletionSessionHandshakeFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?;
        let initial_chunks = frames_to_chunks(start_frames)?;
        let mut sequence = send_completion_start_metadata(
            &relay_stream,
            &mut session,
            request.request_id,
            &attested_worker_payload,
        )?;
        for chunk in body.bytes.chunks(COMPLETION_REQUEST_BODY_CHUNK_SIZE) {
            let payload = session
                .encrypt_attested_worker_bytes(chunk)
                .map_err(|error| {
                    UserClientError::new(
                        UserClientApiStatus::CompletionPayloadEncryptFailed,
                        error.to_string(),
                    )
                    .with_source(error)
                })?;
            relay_stream.send_frame(RelayCompletionFrame::request_body_chunk(
                request.request_id,
                sequence,
                payload,
            ))?;
            sequence += 1;
        }
        relay_stream.send_frame(RelayCompletionFrame::request_body_end(
            request.request_id,
            sequence,
        ))?;
        relay_stream.close()?;
        Ok(RelayCompletionOpenedStream {
            evidence_store: service.evidence_store.clone(),
            record_scope: record_scope.clone(),
            verified_receipt: None,
            finalized: false,
            agent_context,
            relay_stream,
            session,
            attestation,
            expected_allowed_upstream_domains: prepared_route.buyer_allowed_upstream_domains,
            request_id: request.request_id.to_string(),
            model: model.to_string(),
            initial_chunks,
            prefetched_body_chunks: Vec::new(),
            prefetched_receipt_json: None,
            prefetched_error: None,
            prefetched_inline_semantic_error: None,
            prefetched_payload_accumulator: None,
        })
    })();
    if let Err(ref error) = result {
        let persistence = if error.is_downstream_disconnect() {
            service.evidence_store.cancel_local_record(
                &record_scope,
                request.request_id,
                Some(error.safe_message()),
            )
        } else {
            service
                .evidence_store
                .fail_preparation(&record_scope, request.request_id, error)
        };
        if let Err(persistence) = persistence {
            tracing::warn!(
                request_id = %request.request_id,
                error = %persistence,
                "failed to persist completion stream setup failure"
            );
        }
    }
    result
}

fn ensure_request_active(service: &ClientProviderApiService<'_>) -> UserClientResult<()> {
    match service
        .cancellation
        .as_ref()
        .and_then(|signal| signal.cancellation_error())
    {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn send_completion_start_metadata(
    relay_stream: &RelayCompletionStream,
    session: &mut primerouter_trust::crypto::NoiseSession,
    request_id: &str,
    attested_worker_payload: &LocalAttestedWorkerCompletionStartPayload<'_>,
) -> UserClientResult<u64> {
    let start_json = serde_json::to_vec(attested_worker_payload).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::CompletionStartMetadataJsonSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    if start_json.len() <= primerouter_trust::crypto::MAX_NOISE_PLAINTEXT_BYTES {
        let start_payload =
            session
                .encrypt_attested_worker_bytes(&start_json)
                .map_err(|error| {
                    UserClientError::new(
                        UserClientApiStatus::CompletionStartMetadataEncryptFailed,
                        error.to_string(),
                    )
                    .with_source(error)
                })?;
        relay_stream.send_frame(RelayCompletionFrame::request_start(
            request_id,
            1,
            start_payload,
        ))?;
        return Ok(2);
    }

    let chunk_ranges = completion_start_chunk_ranges(request_id, start_json.len())?;
    let chunk_count = u32::try_from(chunk_ranges.len()).map_err(|_| {
        UserClientError::new(
            UserClientApiStatus::CompletionStartMetadataChunkCountOverflow,
            "completion start metadata chunk count overflow",
        )
    })?;
    let mut sequence = 1_u64;
    for (index, range) in chunk_ranges.into_iter().enumerate() {
        let chunk_index = u32::try_from(index).map_err(|_| {
            UserClientError::new(
                UserClientApiStatus::CompletionStartMetadataChunkIndexOverflow,
                "completion start metadata chunk index overflow",
            )
        })?;
        let chunk = &start_json[range];
        let chunk_payload = AttestedWorkerCompletionStartChunkPayload {
            request_id,
            chunk_index,
            chunk_count,
            final_chunk: chunk_index + 1 == chunk_count,
            data_b64: STANDARD.encode(chunk),
        };
        let chunk_json = primerouter_trust::crypto::noise_json_plaintext_bytes(&chunk_payload)
            .map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::CompletionStartMetadataChunkSerializationFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?;
        let payload = session
            .encrypt_attested_worker_bytes(&chunk_json)
            .map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::CompletionStartMetadataChunkEncryptFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?;
        relay_stream.send_frame(RelayCompletionFrame::request_start_chunk(
            request_id, sequence, payload,
        ))?;
        sequence = sequence.saturating_add(1);
    }
    Ok(sequence)
}

fn completion_start_chunk_ranges(
    request_id: &str,
    metadata_len: usize,
) -> UserClientResult<Vec<std::ops::Range<usize>>> {
    let mut ranges = Vec::new();
    let mut offset = 0_usize;
    while offset < metadata_len {
        let part_len = completion_start_chunk_part_len(request_id, metadata_len - offset)?;
        ranges.push(offset..offset + part_len);
        offset += part_len;
    }
    Ok(ranges)
}

fn completion_start_chunk_part_len(
    request_id: &str,
    remaining_len: usize,
) -> UserClientResult<usize> {
    let mut low = 1_usize;
    let mut high = remaining_len;
    let mut best = None;
    while low <= high {
        let mid = low + ((high - low) / 2);
        let len = completion_start_chunk_payload_plaintext_len(request_id, mid)?;
        if len <= primerouter_trust::crypto::MAX_NOISE_PLAINTEXT_BYTES {
            best = Some(mid);
            low = mid.saturating_add(1);
        } else {
            high = mid.saturating_sub(1);
        }
    }

    best.ok_or_else(|| {
        UserClientError::new(
            UserClientApiStatus::CompletionStartMetadataChunkEnvelopeTooLarge,
            format!(
                "completion start metadata chunk envelope exceeds Noise plaintext limit of {} bytes",
                primerouter_trust::crypto::MAX_NOISE_PLAINTEXT_BYTES
            ),
        )
    })
}

fn completion_start_chunk_payload_plaintext_len(
    request_id: &str,
    raw_part_len: usize,
) -> UserClientResult<usize> {
    let data_b64_len = raw_part_len
        .checked_add(2)
        .map(|len| (len / 3) * 4)
        .ok_or_else(|| {
            UserClientError::new(
                UserClientApiStatus::CompletionStartMetadataChunkSizeOverflow,
                "completion start metadata chunk size overflow",
            )
        })?;
    let chunk_payload = AttestedWorkerCompletionStartChunkPayload {
        request_id,
        chunk_index: u32::MAX,
        chunk_count: u32::MAX,
        final_chunk: false,
        data_b64: "A".repeat(data_b64_len),
    };
    primerouter_trust::crypto::json_plaintext_len(&chunk_payload).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::CompletionStartMetadataChunkMeasurementFailed,
            error.to_string(),
        )
        .with_source(error)
    })
}

struct CompletionRequestBody {
    encoding: &'static str,
    bytes: Vec<u8>,
}

fn completion_request_body(
    request: &RelayCompletionRequest<'_>,
) -> UserClientResult<CompletionRequestBody> {
    match (request.body_json, request.body_bytes_base64) {
        (Some(body_json), None) => Ok(CompletionRequestBody {
            encoding: "json",
            bytes: body_json.as_bytes().to_vec(),
        }),
        (None, Some(body_bytes)) => Ok(CompletionRequestBody {
            encoding: "bytesBase64",
            bytes: body_bytes.to_vec(),
        }),
        (None, None) => Ok(CompletionRequestBody {
            encoding: "empty",
            bytes: Vec::new(),
        }),
        _ => Err(UserClientError::new(
            UserClientApiStatus::CompletionRequestBodyConflict,
            "completion request must contain exactly one JSON or byte body",
        )),
    }
}

fn frames_to_chunks(
    frames: Vec<RelayCompletionFrame>,
) -> UserClientResult<Vec<RelayCompletionChunk>> {
    let mut chunks = Vec::new();
    for frame in frames {
        match frame.kind {
            RelayCompletionFrameKind::ResponseHandshake
            | RelayCompletionFrameKind::ResponseChunk => {
                chunks.push(RelayCompletionChunk {
                    request_id: frame.request_id,
                    sequence: frame.sequence,
                    noise_handshake_b64: frame.noise_handshake_b64,
                    payload: frame.payload,
                    usage_receipt_json: frame.usage_receipt_json,
                });
            }
            RelayCompletionFrameKind::Error => {
                if let Some(validation_error) = frame.remote_error_validation_error {
                    return Err(UserClientError::new(
                        completion_identity_validation_status(&validation_error),
                        format!(
                            "{validation_error}; {}",
                            frame.transport_diagnostic.as_deref().unwrap_or_default()
                        ),
                    ));
                }
                let remote_error = frame.remote_error.ok_or_else(|| {
                    UserClientError::new(
                        UserClientApiStatus::CompletionErrorIdentityMissing,
                        format!(
                            "Relay completion error frame did not include an error identity; {}",
                            frame.transport_diagnostic.as_deref().unwrap_or_default()
                        ),
                    )
                })?;
                let public_message = remote_error.message().to_string();
                return Err(crate::domain::error::UserClientError::from_relay_error(
                    Some(remote_error),
                    public_message,
                ));
            }
            _ => {}
        }
    }
    Ok(chunks)
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub(crate) fn multipart_text_field(
    content_type: &str,
    body: &[u8],
    field_name: &str,
) -> Option<String> {
    let boundary = multipart_boundary(content_type)?;
    let delimiter = format!("--{boundary}");
    let body_text = String::from_utf8_lossy(body);
    body_text.split(delimiter.as_str()).find_map(|part| {
        let (headers, value) = part.split_once("\r\n\r\n")?;
        if !multipart_disposition_has_name(headers, field_name) {
            return None;
        }
        // Only remove the MIME delimiter's CRLF; field whitespace belongs to
        // the supplied value, including the model used for Relay binding.
        value
            .strip_suffix("\r\n")
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
    })
}

pub(crate) fn multipart_boundary(content_type: &str) -> Option<String> {
    content_type.split(';').find_map(|part| {
        let (name, value) = part.trim().split_once('=')?;
        if name.trim().eq_ignore_ascii_case("boundary") {
            Some(value.trim().trim_matches('"').to_string())
        } else {
            None
        }
    })
}

pub(crate) fn multipart_disposition_has_name(headers: &str, field_name: &str) -> bool {
    headers.lines().any(|line| {
        line.to_ascii_lowercase()
            .starts_with("content-disposition:")
            && line
                .split(';')
                .skip(1)
                .filter_map(|part| part.trim().split_once('='))
                .any(|(name, value)| {
                    name.trim().eq_ignore_ascii_case("name")
                        && value.trim().trim_matches('"') == field_name
                })
    })
}

fn completion_identity_validation_status(
    error: &primerouter_error_contract::RemoteErrorIdentityError,
) -> UserClientApiStatus {
    if error.is_missing() {
        UserClientApiStatus::CompletionErrorIdentityIncomplete
    } else {
        UserClientApiStatus::CompletionErrorIdentityInvalid
    }
}
