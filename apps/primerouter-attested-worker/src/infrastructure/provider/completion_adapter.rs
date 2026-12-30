use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::infrastructure::compatibility;
use crate::infrastructure::message_context::SessionCredentialContext;
use crate::ports::completion::{UpstreamCompletion, UpstreamCompletionStream};
use bytes::Bytes;
use futures_util::{StreamExt, stream};
use primerouter_compat_contract::{
    CanonicalUpstreamError, CredentialLedger, WireHeader, WireProtocol,
    response::{
        BufferedProjection, OpaqueStreamState, ResponseTranslate, ResponseTranslateInput,
        StreamFinish, StreamFinishInput, StreamOpen, StreamOpenInput, StreamOpenOutput, StreamPush,
        StreamPushInput,
    },
    source::SourceText,
};
use primerouter_error_contract::ErrorCause;
use serde_json::Value;
use std::collections::VecDeque;

mod outcome;

fn response_headers_to_wire(
    headers: Option<&std::collections::BTreeMap<String, String>>,
) -> Vec<WireHeader> {
    headers
        .into_iter()
        .flat_map(|map| map.iter())
        .filter(|(name, _)| !crate::domain::fingerprint_bundle::headers::credential_header(name))
        .map(|(name, value)| WireHeader::new(name.clone(), value.clone()))
        .collect()
}

fn content_looks_like_sse(content_type: Option<&str>, content: &str) -> bool {
    content_type
        .is_some_and(|value| value.to_ascii_lowercase().contains("text/event-stream"))
        || (serde_json::from_str::<Value>(content).is_err()
            && content.lines().any(|line| line.starts_with("data:")))
}

pub(crate) fn check_buffered_upstream_failure(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    upstream: WireProtocol,
    completion: &UpstreamCompletion,
) -> AttestedWorkerResult<()> {
    let snapshot = completion.facts.snapshot();
    if let Some(decision) = snapshot.terminal_failure() {
        let meta = outcome::StreamFailureMeta::new(
            request,
            credential,
            completion.response_headers.as_ref(),
        );
        let raw_frame = if !decision.audit_upstream_body.is_empty() {
            decision.audit_upstream_body.as_str()
        } else {
            completion.content.as_str()
        };
        let status_hint = (decision.upstream_status_code > 0).then_some(decision.upstream_status_code);
        return Err(outcome::classify_raw_upstream_error(
            &meta,
            upstream,
            raw_frame,
            status_hint,
        ));
    }
    Ok(())
}

pub(crate) fn classify_canonical_upstream_error_with_headers(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    response_headers: reqwest::header::HeaderMap,
    protocol: WireProtocol,
    err: &CanonicalUpstreamError,
) -> AttestedWorkerError {
    let meta = outcome::StreamFailureMeta::with_header_map(request, credential, response_headers);
    outcome::classify_canonical_upstream_error(&meta, protocol, err)
}

pub(crate) fn aggregate_native_search_response(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    upstream: WireProtocol,
    mut completion: UpstreamCompletion,
) -> AttestedWorkerResult<UpstreamCompletion> {
    check_buffered_upstream_failure(request, credential, upstream, &completion)?;
    if !content_looks_like_sse(completion.content_type.as_deref(), &completion.content) {
        return Ok(completion);
    }
    let response_headers = response_headers_to_wire(completion.response_headers.as_ref());
    let output = compatibility::invoke_typed_owned::<ResponseTranslate>(
        request,
        ResponseTranslateInput {
            response_plan: request.response_plan.clone(),
            upstream_protocol: upstream,
            downstream_protocol: upstream,
            content_is_sse: true,
            body: SourceText::from(std::mem::take(&mut completion.content)),
            response_headers,
            buffered_projection: Some(BufferedProjection::RawJson),
        },
    )?;
    if let Some(err) = output.upstream_error.as_ref() {
        let meta = outcome::StreamFailureMeta::new(
            request,
            credential,
            completion.response_headers.as_ref(),
        );
        return Err(outcome::classify_canonical_upstream_error(
            &meta, upstream, err,
        ));
    }
    completion.content = output.body.as_str().to_string();
    completion.content_type = Some("application/json".to_string());
    Ok(completion)
}

fn adapt_completion_response_from_upstream_unrecorded(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    mut completion: UpstreamCompletion,
) -> AttestedWorkerResult<(UpstreamCompletion, CredentialLedger)> {
    if completion.content_base64.is_some() {
        return Ok((completion, CredentialLedger::default()));
    }
    let Some(upstream) = request
        .upstream_operation()
        .and_then(|op| op.wire_protocol())
    else {
        return Ok((completion, CredentialLedger::default()));
    };
    let Some(downstream) = request.inbound_operation().wire_protocol() else {
        return Ok((completion, CredentialLedger::default()));
    };
    let content_is_sse =
        content_looks_like_sse(completion.content_type.as_deref(), &completion.content);
    let passthrough_eligible = request
        .compiled_request
        .as_ref()
        .is_some_and(|compiled| compiled.diagnostics.passthrough_response_eligible);
    let needs_credential_extraction = matches!(
        upstream,
        WireProtocol::GeminiCcpa | WireProtocol::AnthropicMessages | WireProtocol::OpenAiResponses
    ) && request
        .request_fingerprint
        .as_ref()
        .is_some_and(|ctx| ctx.message_context.is_some());
    if upstream == downstream
        && !content_is_sse
        && !needs_credential_extraction
        && (passthrough_eligible
            || !(request.response_plan.is_some() && is_subscription_oauth_channel(request)))
    {
        check_buffered_upstream_failure(request, credential, upstream, &completion)?;
        return Ok((completion, CredentialLedger::default()));
    }

    let response_headers = response_headers_to_wire(completion.response_headers.as_ref());
    let output = compatibility::invoke_typed_owned::<ResponseTranslate>(
        request,
        ResponseTranslateInput {
            response_plan: request.response_plan.clone(),
            upstream_protocol: upstream,
            downstream_protocol: downstream,
            content_is_sse,
            body: SourceText::from(std::mem::take(&mut completion.content)),
            response_headers,
            buffered_projection: None,
        },
    )?;

    if let Some(err) = output.upstream_error.as_ref() {
        let meta = outcome::StreamFailureMeta::new(
            request,
            credential,
            completion.response_headers.as_ref(),
        );
        return Err(outcome::classify_canonical_upstream_error(
            &meta, upstream, err,
        ));
    }
    check_buffered_upstream_failure(request, credential, upstream, &completion)?;

    if let Some(content_type) = output.content_type {
        if content_type != "application/json" {
            return Err(invalid_module_reply(ErrorCause::message(
                "invalid converted content type",
            )));
        }
        completion.content_type = Some(content_type);
    }
    completion.content = output.body.as_str().to_string();
    if !output.forward_headers.is_empty() {
        let map = completion.response_headers.get_or_insert_with(Default::default);
        for field in output.forward_headers {
            if !crate::domain::fingerprint_bundle::headers::credential_header(&field.name) {
                map.insert(field.name, field.value);
            }
        }
    }
    Ok((completion, output.extracted_credentials))
}

fn invalid_module_reply(detail: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(
        AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
        "validate private conversion reply",
        detail,
    )
}

fn adapt_completion_stream_from_upstream_unrecorded(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    mut completion: UpstreamCompletionStream,
    credential_context: Option<SessionCredentialContext>,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    let upstream = request
        .upstream_operation()
        .and_then(|op| op.wire_protocol());
    let downstream = request.inbound_operation().wire_protocol();
    let stream_meta = outcome::StreamFailureMeta::new(
        request,
        credential,
        completion.response_headers.as_ref(),
    );
    completion = outcome::track_completion_stream_outcome(
        request,
        credential,
        outcome::completion_outcome_protocol(request, upstream),
        completion,
    )?;
    let (Some(upstream), Some(downstream)) = (upstream, downstream) else {
        return Ok(completion);
    };
    let Some(response_plan) = request.response_plan.clone() else {
        if upstream == downstream {
            return Ok(completion);
        }
        return Err(invalid_module_reply(ErrorCause::message(
            "missing compiled response plan for cross-protocol stream",
        )));
    };
    let passthrough_eligible = request
        .compiled_request
        .as_ref()
        .is_some_and(|compiled| compiled.diagnostics.passthrough_response_eligible);
    if upstream == downstream && passthrough_eligible && credential_context.is_none() {
        return Ok(completion);
    }

    let content_is_sse = completion
        .content_type
        .as_deref()
        .is_some_and(|value| value.to_ascii_lowercase().contains("text/event-stream"));
    let mut session = compatibility::protocol_session(request)?;
    let open = session.call_reusable_typed::<StreamOpen>(&StreamOpenInput {
        response_plan,
        content_is_sse,
    })?;
    let state = match open {
        StreamOpenOutput::Passthrough => return Ok(completion),
        StreamOpenOutput::Active { state } => state,
    };

    let bridge = PrivateStreamBridge {
        session,
        state: Some(state),
        upstream,
        raw_facts: completion.facts.clone(),
        stream_meta,
        pending_failure: None,
        credential_context,
    };
    let chunks = completion.chunks;
    let converted = stream::unfold(
        StreamBridgeState {
            chunks,
            bridge,
            pending: VecDeque::new(),
            finished: false,
        },
        |mut state| async move {
            loop {
                if let Some(bytes) = state.pending.pop_front() {
                    return Some((Ok(bytes), state));
                }
                if state.finished {
                    return None;
                }
                if let Some(err) = state.bridge.pending_failure.take() {
                    state.finished = true;
                    return match state.bridge.finish().await {
                        Ok(_) => Some((
                            Err(outcome::classify_canonical_upstream_error(
                                &state.bridge.stream_meta,
                                state.bridge.upstream,
                                &err,
                            )),
                            state,
                        )),
                        Err(error) => Some((Err(error), state)),
                    };
                }
                match state.chunks.next().await {
                    Some(Ok(bytes)) => match state.bridge.convert_chunk(&bytes) {
                        Ok(outputs) => {
                            state.pending.extend(outputs.into_iter().map(Bytes::from));
                        }
                        Err(error) => {
                            state.finished = true;
                            return Some((Err(error), state));
                        }
                    },
                    Some(Err(error)) => {
                        state.finished = true;
                        return Some((Err(error), state));
                    }
                    None => {
                        state.finished = true;
                        match state.bridge.finish().await {
                            Ok(outputs) => {
                                state.pending.extend(outputs.into_iter().map(Bytes::from));
                            }
                            Err(error) => {
                                return Some((Err(error), state));
                            }
                        }
                    }
                }
            }
        },
    );
    completion.chunks = Box::pin(converted);
    Ok(completion)
}

struct StreamBridgeState {
    chunks: std::pin::Pin<
        Box<dyn futures_util::Stream<Item = AttestedWorkerResult<Bytes>> + Send + 'static>,
    >,
    bridge: PrivateStreamBridge,
    pending: VecDeque<Bytes>,
    finished: bool,
}

fn is_subscription_oauth_channel(request: &CompletionRequest) -> bool {
    matches!(
        request
            .channel_code()
            .and_then(primerouter_compat_contract::ChannelKind::parse),
        Some(
            primerouter_compat_contract::ChannelKind::ClaudeOauth
                | primerouter_compat_contract::ChannelKind::Codex
                | primerouter_compat_contract::ChannelKind::AntigravityOauth
        )
    )
}

struct PrivateStreamBridge {
    session: compatibility::ProtocolExecution,
    state: Option<OpaqueStreamState>,
    upstream: WireProtocol,
    raw_facts: crate::domain::upstream_facts::UpstreamFactsHandle,
    stream_meta: outcome::StreamFailureMeta,
    pending_failure: Option<CanonicalUpstreamError>,
    credential_context: Option<SessionCredentialContext>,
}

impl PrivateStreamBridge {
    fn convert_chunk(&mut self, bytes: &[u8]) -> AttestedWorkerResult<Vec<Vec<u8>>> {
        let state = self
            .state
            .take()
            .ok_or_else(|| invalid_module_reply(ErrorCause::message("stream is closed")))?;
        let reply = self
            .session
            .call_reusable_typed_owned::<StreamPush>(StreamPushInput {
                state,
                bytes: bytes.to_vec(),
            })
            .map_err(|error| self.raw_failure(error))?;
        self.state = Some(reply.state);
        if reply.pending_failure.is_some() {
            self.pending_failure = reply.pending_failure;
        }
        Ok(reply.chunks)
    }

    async fn finish(&mut self) -> AttestedWorkerResult<Vec<Vec<u8>>> {
        let state = self
            .state
            .take()
            .ok_or_else(|| invalid_module_reply(ErrorCause::message("stream is closed")))?;
        let reply = self
            .session
            .finish_reusable_typed_owned::<StreamFinish>(StreamFinishInput { state })
            .map_err(|error| self.raw_failure(error))?;
        if let Some(context) = &self.credential_context {
            context.record(reply.extracted_credentials).await?;
        }
        if let Some(err) = reply.terminal_error.as_ref() {
            return Err(outcome::classify_canonical_upstream_error(
                &self.stream_meta,
                self.upstream,
                err,
            ));
        }
        Ok(reply.chunks)
    }

    fn raw_failure(&self, error: AttestedWorkerError) -> AttestedWorkerError {
        if self.upstream == WireProtocol::OpenAiChatCompletions
            && let Some(decision) = self.raw_facts.snapshot().terminal_failure()
        {
            for data in
                primerouter_transport::http::sse::sse_data_payloads(&decision.audit_upstream_body)
            {
                if let Ok(value) = serde_json::from_str::<Value>(&data)
                    && value.get("error").is_some()
                {
                    return outcome::chat_stream_error_event(&self.stream_meta, &value);
                }
            }
        }
        error
    }
}

pub(crate) fn adapt_completion_response_from_upstream(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    completion: UpstreamCompletion,
) -> AttestedWorkerResult<UpstreamCompletion> {
    adapt_completion_response_with_credentials(request, credential, completion)
        .map(|(completion, _)| completion)
}

pub(crate) fn adapt_completion_response_with_credentials(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    completion: UpstreamCompletion,
) -> AttestedWorkerResult<(UpstreamCompletion, CredentialLedger)> {
    let tap = crate::ports::execution_tap::Tap::for_request(request);
    tap.bytes("upstream-before-conversion", completion.content.as_bytes());
    let result = adapt_completion_response_from_upstream_unrecorded(request, credential, completion);
    match &result {
        Ok((completion, _)) => tap.bytes("client-response", completion.content.as_bytes()),
        Err(error) => tap.json("conversion-error", || {
            serde_json::json!({ "code": error.error_code(), "message": error.safe_message() })
        }),
    }
    result
}

pub(crate) fn adapt_completion_stream_from_upstream(
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    mut completion: UpstreamCompletionStream,
    credential_context: Option<SessionCredentialContext>,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    let tap = crate::ports::execution_tap::Tap::for_request(request);
    completion.chunks = tap.stream("upstream-before-conversion", completion.chunks);
    let mut completion = adapt_completion_stream_from_upstream_unrecorded(
        request,
        credential,
        completion,
        credential_context,
    )?;
    completion.chunks = tap.stream("client-response", completion.chunks);
    Ok(completion)
}
