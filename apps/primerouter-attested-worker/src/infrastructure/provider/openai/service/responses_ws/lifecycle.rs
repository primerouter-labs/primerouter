use super::*;
use primerouter_compat_contract::{
    ConfiguredTransport, HttpMethod, SessionAnchor,
    context::BindingContext,
    request::SealedWireRequest,
    ws::{
        OpaqueWsHandshakeState, ResponsesWsAction, ResponsesWsPhase, ResponsesWsStatus,
        WsConnectionFlags, WsConnectionSnapshot, WsFeedbackKind, WsHandshake, WsHandshakeInput,
        WsRequestUpdate, WsTurn, WsTurnAction, WsTurnInput, WsTurnOutput, WsTurnState,
    },
};

pub(super) fn credential_incarnation(credential: &StoredPartnerCredential) -> String {
    // Relay credential revisions identify actual auth rotation without exposing
    // tokens or producing a second host credential lifecycle.
    format!(
        "{}|{}|{}|{}",
        credential.credential_registration_id(),
        credential.binding_id(),
        credential.attested_worker_generation(),
        credential.token_revision()
    )
}

pub(super) fn configuration_identity(request: &CompletionRequest) -> AttestedWorkerResult<String> {
    let pinned = request.pinned_configuration()?;
    Ok(format!(
        "{}|{}|{}",
        pinned.0.payload_sha256,
        pinned.2.payload_sha256,
        pinned
            .0
            .compatibility_artifact
            .as_ref()
            .map(|artifact| artifact.manifest.wasm_sha256.as_str())
            .unwrap_or_default()
    ))
}

pub(super) fn ws_session_anchor(request: &CompletionRequest) -> SessionAnchor {
    request
        .request_fingerprint
        .as_ref()
        .map(|ctx| ctx.to_session_anchor(None, None, None))
        .unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn handshake_headers(
    route: ResponsesRoute,
    url: &str,
    payload: &SourceText,
    headers: HeaderMap,
    compiled_transport: &ConfiguredTransport,
    request: &CompletionRequest,
    credential: &StoredPartnerCredential,
    retry: bool,
) -> Result<(HeaderMap, OpaqueWsHandshakeState), OpenAiResponsesWsError> {
    let candidate = SealedWireRequest {
        method: HttpMethod::Get,
        url: url.into(),
        headers: noncredential_wire_headers(&headers),
        body: payload.clone(),
        body_encoding: None,
    };
    let reasoning_effort = crate::domain::reasoning_policy::BoundReasoningEffort::canonical_from_wire(
        &request.reasoning_effort,
    );
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<WsHandshake>(
        request,
        WsHandshakeInput {
            route,
            binding: request.binding_context(),
            session: ws_session_anchor(request),
            target_model: request.model().clone(),
            reasoning_effort,
            phase: if retry {
                ResponsesWsPhase::Retry
            } else {
                ResponsesWsPhase::Startup
            },
            request: Some(candidate),
            flags: WsConnectionFlags {
                websocket_enabled: true,
                http_fallback: false,
                shutting_down: false,
            },
        },
    )?;
    standard_serving::verify_no_credential_headers(&output.headers)?;
    let mut selected = headers_from_wire(&output.headers)?;
    for (name, value) in headers.iter().filter(|(name, _)| {
        crate::domain::fingerprint_bundle::headers::credential_header(name.as_str())
    }) {
        selected.append(name.clone(), value.clone());
    }
    if matches!(route, ResponsesRoute::ChatGptCodexBackend) {
        let account_id = chatgpt_subscription_account_id(credential, request);
        bind_runtime_headers(
            compiled_transport,
            Some(&credential.access_token),
            account_id.as_deref(),
            None,
            &mut selected,
        )?;
    }
    Ok((selected, output.handshake_state))
}

pub(super) struct LifecycleSession {
    pub(super) route: ResponsesRoute,
    pub(super) binding: BindingContext,
    pub(super) protocol: crate::infrastructure::compatibility::ProtocolExecution,
    pub(super) connection: WsConnectionSnapshot,
    pub(super) state: WsTurnState,
    pub(super) finished: bool,
}

impl Drop for LifecycleSession {
    fn drop(&mut self) {
        if !self.finished {
            // ABI calls are synchronous. Invalidating private state on dropped
            // futures does not send a vendor cancel or fabricate a terminal.
            let _ = feedback(
                self.route,
                &self.binding,
                &mut self.protocol,
                &self.connection,
                &mut self.state,
                WsFeedbackKind::Cancelled,
            );
        }
    }
}

fn connection_facts(
    lease: &OpenAiResponsesWsLease,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    retry: bool,
) -> AttestedWorkerResult<WsConnectionSnapshot> {
    let has_previous_request = lease
        .conn
        .as_ref()
        .is_some_and(|conn| conn.has_previous_request);
    Ok(WsConnectionSnapshot {
        connection_id: lease.conn_id().to_string(),
        credential_generation: credential_incarnation(credential),
        configuration_id: configuration_identity(request)?,
        has_previous_request,
        handshake_state: lease
            .conn
            .as_ref()
            .map(|conn| conn.handshake_state.clone())
            .filter(|state| !state.0.is_empty()),
        open: lease.conn.is_some(),
        flags: WsConnectionFlags {
            websocket_enabled: true,
            http_fallback: false,
            shutting_down: false,
        },
        // This request holds the exclusive socket lease. No other preparation
        // or active request can execute on it until the lease is released.
        preparation_in_flight: false,
        phase: if retry {
            ResponsesWsPhase::Retry
        } else if has_previous_request {
            ResponsesWsPhase::Idle
        } else {
            ResponsesWsPhase::Startup
        },
    })
}

pub(super) fn lifecycle_error(message: impl Into<String>) -> OpenAiResponsesWsError {
    OpenAiResponsesWsError::runtime(
        AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
        "execute Responses websocket preparation",
        ErrorCause::message(message),
        false,
    )
}

fn candidate_request(
    lease: &OpenAiResponsesWsLease,
    payload: &SourceText,
) -> Result<SealedWireRequest, OpenAiResponsesWsError> {
    let conn = lease
        .conn
        .as_ref()
        .ok_or_else(|| lifecycle_error("websocket lease is closed"))?;
    Ok(SealedWireRequest {
        method: HttpMethod::Get,
        url: conn.url.clone(),
        headers: noncredential_wire_headers(&conn.request_headers),
        body: payload.clone(),
        body_encoding: None,
    })
}

fn validate_wire_request(
    wire: &SealedWireRequest,
    candidate: &SealedWireRequest,
    request: &CompletionRequest,
) -> Result<Value, OpenAiResponsesWsError> {
    // A message plan cannot redirect the already authenticated lease or alter
    // transport encoding. Host model binding remains an authorization boundary.
    if wire.url != candidate.url
        || wire.method != candidate.method
        || wire.headers != candidate.headers
        || wire.body_encoding.is_some()
    {
        return Err(lifecycle_error(
            "message plan changed the authenticated websocket transport",
        ));
    }
    let selectors =
        primerouter_public_api::RequestJson::parse_source(&wire.body).map_err(|error| {
            OpenAiResponsesWsError::runtime(
                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketRequestSerializationFailed,
                "read actual Responses websocket execution facts",
                ErrorCause::source(error),
                false,
            )
        })?;
    let value = Value::Object(
        [
            "model",
            "service_tier",
            "speed",
            "thinking",
            "enable_thinking",
            "thinking_budget",
        ]
        .into_iter()
        .map(|name| {
            (
                name.to_string(),
                selectors
                    .get(name)
                    .map(|value| value.to_value())
                    .unwrap_or(Value::Null),
            )
        })
        .collect(),
    );
    validate_responses_model_binding(&value, request)?;
    // Parsing is read-only; callers always send the original body bytes.
    Ok(value)
}

pub(super) fn feedback(
    route: ResponsesRoute,
    binding: &BindingContext,
    protocol: &mut crate::infrastructure::compatibility::ProtocolExecution,
    connection: &WsConnectionSnapshot,
    state: &mut WsTurnState,
    feedback: WsFeedbackKind,
) -> AttestedWorkerResult<ResponsesWsStatus> {
    let output = protocol.call_typed_owned::<WsTurn>(WsTurnInput {
        route,
        binding: binding.clone(),
        connection: connection.clone(),
        action: WsTurnAction::Feedback {
            progress: std::mem::take(&mut state.progress),
            feedback,
        },
    })?;
    let WsTurnOutput::Feedback { status, progress } = output else {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
            "execute Responses websocket feedback",
            "unexpected ws.turn feedback output variant",
        ));
    };
    state.progress = progress;
    if status == ResponsesWsStatus::Failed {
        state.history = None;
    }
    Ok(status)
}

pub(super) struct PreparedTurn {
    pub(super) lifecycle: LifecycleSession,
    pub(super) wire: SealedWireRequest,
    pub(super) sent_facts: Value,
    pub(super) start_new_call: bool,
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn prepare_turn(
    lease: &mut OpenAiResponsesWsLease,
    http_client: &UpstreamHttpClient,
    route: ResponsesRoute,
    credential: &StoredPartnerCredential,
    payload: SourceText,
    retry: bool,
    signal_observer: Option<&crate::application::upstream_signal::UpstreamSignalObserver>,
    request: &CompletionRequest,
) -> Result<PreparedTurn, OpenAiResponsesWsError> {
    let mut lifecycle = LifecycleSession {
        route,
        binding: request.binding_context(),
        protocol: crate::infrastructure::compatibility::protocol_session(request)?,
        connection: connection_facts(lease, credential, request, retry)?,
        // HTTP bridge request state ends with this request. Reused sockets
        // retain transport/affinity facts, never a previous caller's full body.
        state: WsTurnState::default(),
        finished: false,
    };
    match run_prepared_turn_inner(
        lease,
        http_client,
        route,
        credential,
        payload,
        signal_observer,
        request,
        &mut lifecycle,
    )
    .await
    {
        Ok((wire, sent_facts, start_new_call)) => Ok(PreparedTurn {
            lifecycle,
            wire,
            sent_facts,
            start_new_call,
        }),
        Err(error) => {
            finish_turn_lifecycle(lease, &mut lifecycle, request, Some(&error)).await;
            Err(error)
        }
    }
}

pub(super) async fn finish_turn_lifecycle(
    lease: &mut OpenAiResponsesWsLease,
    lifecycle: &mut LifecycleSession,
    request: &CompletionRequest,
    error: Option<&OpenAiResponsesWsError>,
) {
    lifecycle.finished = true;
    if let Some(conn) = lease.conn.as_mut() {
        conn.has_previous_request = true;
    }
    if let Some(error) = error {
        let _ = feedback(
            lifecycle.route,
            &lifecycle.binding,
            &mut lifecycle.protocol,
            &lifecycle.connection,
            &mut lifecycle.state,
            WsFeedbackKind::TransportFailure,
        );
        record_turn_failure(lease, request, error).await;
    }
    lifecycle.state = WsTurnState::default();
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn openai_responses_ws_run_prepared_turn(
    lease: &mut OpenAiResponsesWsLease,
    http_client: &UpstreamHttpClient,
    route: ResponsesRoute,
    credential: &StoredPartnerCredential,
    payload: SourceText,
    retry: bool,
    stream_requested: bool,
    signal_observer: Option<&crate::application::upstream_signal::UpstreamSignalObserver>,
    request: &CompletionRequest,
) -> Result<OpenAiResponsesWsTurn, OpenAiResponsesWsError> {
    let mut prepared = prepare_turn(
        lease,
        http_client,
        route,
        credential,
        payload,
        retry,
        signal_observer,
        request,
    )
    .await?;
    let result = openai_responses_ws_run_turn(
        lease,
        credential,
        std::mem::take(&mut prepared.wire.body),
        &prepared.sent_facts,
        prepared.start_new_call,
        stream_requested,
        signal_observer,
        request,
        &mut prepared.lifecycle,
    )
    .await;
    finish_turn_lifecycle(
        lease,
        &mut prepared.lifecycle,
        request,
        result.as_ref().err(),
    )
    .await;
    result
}

#[allow(clippy::too_many_arguments)]
async fn run_prepared_turn_inner(
    lease: &mut OpenAiResponsesWsLease,
    http_client: &UpstreamHttpClient,
    route: ResponsesRoute,
    credential: &StoredPartnerCredential,
    payload: SourceText,
    signal_observer: Option<&crate::application::upstream_signal::UpstreamSignalObserver>,
    request: &CompletionRequest,
    lifecycle: &mut LifecycleSession,
) -> Result<(SealedWireRequest, Value, bool), OpenAiResponsesWsError> {
    let candidate = candidate_request(lease, &payload)?;
    drop(payload);
    // Preparation consumes only metadata; the previous immutable body stays in the host.
    let previous_history = lifecycle.state.history.take();
    let prepared = lifecycle.protocol.call_typed_owned::<WsTurn>(WsTurnInput {
        route,
        binding: lifecycle.binding.clone(),
        connection: lifecycle.connection.clone(),
        action: WsTurnAction::Prepare {
            session: ws_session_anchor(request),
            request: candidate.clone(),
            state: std::mem::take(&mut lifecycle.state),
        },
    })?;
    let WsTurnOutput::Prepare {
        ws_action,
        request: prepared_request,
        state,
        reason: _,
        history_update,
    } = prepared
    else {
        return Err(lifecycle_error("unexpected ws.turn prepare output variant"));
    };
    let preparation_sent = ws_action == ResponsesWsAction::Send;
    lifecycle.state = state;
    crate::domain::compatibility::apply_responses_history_update(
        &mut lifecycle.state,
        previous_history,
        candidate.body.clone(),
        history_update,
    );
    if ws_action == ResponsesWsAction::Send {
        let tap = crate::ports::execution_tap::Tap::for_request(request)
            .attempt("websocket-preparation");
        let mut capture = tap.lifecycle("upstream-websocket-preparation");
        tap.input(request);
        let wire =
            prepared_request.ok_or_else(|| lifecycle_error("preparation send omitted its request"))?;
        let _ = validate_wire_request(&wire, &candidate, request)?;
        if tap.is_enabled() {
            tap.bytes(
                "upstream-websocket-preparation-request",
                wire.body.as_str().as_bytes(),
            );
        }
        lifecycle.connection.preparation_in_flight = true;
        let deadline = lease.policy.read_timeout;
        let preparation = tokio::time::timeout(deadline, async {
            lease
                .send_preparation_text(wire.body, request, &tap)
                .await
                .map_err(|error| {
                    tap.error("upstream-websocket-preparation-write", &error);
                    OpenAiResponsesWsError::transport(
                        "write Responses websocket preparation",
                        error,
                    )
                })?;
            loop {
                let (raw, observation) = receive_event(lease, signal_observer, &tap).await?;
                let status = feedback(
                    lifecycle.route,
                    &lifecycle.binding,
                    &mut lifecycle.protocol,
                    &lifecycle.connection,
                    &mut lifecycle.state,
                    WsFeedbackKind::Message {
                        body_text: raw.clone(),
                    },
                )?;
                let pinned = request.pinned_configuration().ok();
                if let Some(error) = event_error(
                    &observation,
                    &raw,
                    credential.auth_mode,
                    &credential.channel_id,
                    &credential.llm_provider_code,
                    &credential.channel_code,
                    Some(request.model().as_str()),
                    Some(credential.access_token.as_str()),
                    lease.response_headers().ok(),
                    pinned.as_ref(),
                ) {
                    return Err(error);
                }
                if status == ResponsesWsStatus::Failed {
                    return Err(lifecycle_error(
                        "upstream preparation did not establish a usable baseline",
                    ));
                }
                if observation.response_terminal {
                    // Never accept WASM's Ready without a real successful public
                    // terminal, or treat failed/incomplete terminals as ready.
                    if observation
                        .terminal
                        .as_ref()
                        .is_some_and(|terminal| {
                            terminal.status == primerouter_trust::UsageReceiptOutcomeStatus::Completed
                        })
                        && status == ResponsesWsStatus::Ready
                    {
                        return Ok(());
                    }
                    return Err(lifecycle_error(
                        "preparation ended without a completed baseline",
                    ));
                }
            }
        })
        .await;
        let result = preparation.unwrap_or_else(|_| {
            Err(OpenAiResponsesWsError::runtime(
                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketReadTimedOut,
                "wait for Responses websocket preparation completion",
                ErrorCause::message("preparation completion timed out"),
                true,
            ))
        });
        lifecycle.connection.preparation_in_flight = false;
        lifecycle.connection.has_previous_request = lease
            .conn
            .as_ref()
            .is_some_and(|conn| conn.has_previous_request);
        result?;
        capture.finish("completed");
    }
    // Keep only authenticated transport facts while the candidate and preparation history
    // go to the module. The immutable admitted source remains available for an actual
    // transport/continuation retry.
    let mut transport = candidate.clone();
    transport.body = Default::default();
    let finalized = lifecycle.protocol.call_typed_owned::<WsTurn>(WsTurnInput {
        route,
        binding: lifecycle.binding.clone(),
        connection: lifecycle.connection.clone(),
        action: WsTurnAction::Finalize {
            request: candidate.clone(),
            state: std::mem::take(&mut lifecycle.state),
            retain_history: false,
            allow_input_reuse: true,
        },
    })?;
    let WsTurnOutput::Finalize {
        request_update,
        state,
        continued: _,
        history_update: _,
    } = finalized
    else {
        return Err(lifecycle_error("unexpected ws.turn finalize output variant"));
    };
    let wire = match request_update {
        WsRequestUpdate::Input => candidate,
        WsRequestUpdate::Replace { request } => request,
    };
    let value = validate_wire_request(&wire, &transport, request)?;
    lifecycle.state = state;
    lifecycle.connection.phase = ResponsesWsPhase::Active;
    if preparation_sent {
        // Preparation already completed its actual network attempt. Obtain the
        // existing Relay admission for the formal send rather than letting the
        // preparation terminal hide a later formal transport failure.
        lease.network.flush().await;
        let url = lease
            .conn
            .as_ref()
            .ok_or_else(|| lifecycle_error("prepared connection was lost"))?
            .url
            .clone();
        lease.network = http_client
            .network_attempt(&url, primerouter_core::relay::NetworkTransportKind::Ws)
            .await?;
        lease.network.register(&request.observed_upstream);
    }
    Ok((wire, value, false))
}
