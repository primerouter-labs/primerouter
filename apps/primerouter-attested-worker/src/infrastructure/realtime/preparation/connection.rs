use super::*;
use primerouter_compat_contract::{
    BindingMode, HttpMethod, ReasoningEffort, WireHeader,
    auxiliary::AuxiliaryOperation,
    ws::{WsHandshake, WsHandshakeInput},
};

pub(in crate::infrastructure::realtime) struct HandshakePlan {
    connection: WsConnectionSnapshot,
    wire: SealedWireRequest,
    session: SessionAnchor,
}

pub(super) fn session_anchor(request: &CompletionRequest) -> RealtimeResult<SessionAnchor> {
    let fingerprint = request
        .request_fingerprint
        .as_ref()
        .ok_or_else(|| invalid("Codex fingerprint is missing"))?;
    Ok(fingerprint.to_session_anchor(None, None, None))
}

pub(in crate::infrastructure::realtime) fn handshake(
    context: &RealtimeContext,
    url: &str,
    headers: hyper::HeaderMap,
    stored_continuation_token: Option<String>,
    retry: bool,
) -> RealtimeResult<(hyper::HeaderMap, Option<HandshakePlan>)> {
    if !context.credential.auth_mode.is_codex_subscription_token() {
        return Ok((headers, None));
    }
    let request = realtime_receipt_request(context, &context.start.request_id);
    let fingerprint = context
        .start
        .request_fingerprint
        .as_ref()
        .ok_or_else(|| invalid("Codex fingerprint is missing"))?;
    let phase = if retry {
        ResponsesWsPhase::Retry
    } else {
        context
            .native_preparation
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|data| {
                if data.connection.phase == ResponsesWsPhase::Active {
                    ResponsesWsPhase::Retry
                } else {
                    ResponsesWsPhase::Idle
                }
            })
            .unwrap_or(ResponsesWsPhase::Startup)
    };
    let mut binding = fingerprint.binding.clone();
    if binding.mode == BindingMode::Rebuild {
        binding.continuation_token = None;
    } else if let Some(token) = stored_continuation_token
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        binding.continuation_token = Some(token.to_string());
    } else if binding.continuation_token.is_none()
        && let Some(upstream) = context.start.upstream_headers.as_ref()
    {
        let wire_headers = upstream
            .iter()
            .filter(|(name, _)| !crate::domain::fingerprint_bundle::headers::credential_header(name))
            .map(|(name, value)| WireHeader::new(name.clone(), value.clone()))
            .collect();
        let filtered =
            crate::infrastructure::provider::fingerprint::configured_wire_response_headers(
                &request,
                primerouter_compat_contract::ProviderId::OpenAi,
                primerouter_compat_contract::ChannelKind::Codex,
                wire_headers,
            )?;
        binding.continuation_token = filtered
            .into_values()
            .map(|value| value.trim().to_string())
            .find(|value| !value.is_empty());
    }
    let session = fingerprint.to_session_anchor(None, None, None);
    let mut forwarded_headers =
        crate::infrastructure::provider::fingerprint::noncredential_wire_headers(&headers);
    if let Some(upstream_headers) = context.start.upstream_headers.as_ref() {
        for (name, value) in upstream_headers {
            if !crate::domain::fingerprint_bundle::headers::credential_header(name)
                && !forwarded_headers
                    .iter()
                    .any(|existing| existing.name.eq_ignore_ascii_case(name))
            {
                forwarded_headers.push(WireHeader::new(name.clone(), value.clone()));
            }
        }
    }
    let candidate = SealedWireRequest {
        method: HttpMethod::Get,
        url: url.into(),
        headers: forwarded_headers,
        body: SourceText::default(),
        body_encoding: None,
    };
    let reasoning_effort = (!request.reasoning_effort.eq_ignore_ascii_case("UNSPECIFIED"))
        .then(|| ReasoningEffort::parse(&request.reasoning_effort))
        .flatten();
    let flags = WsConnectionFlags {
        websocket_enabled: true,
        http_fallback: false,
        shutting_down: false,
    };
    let pinned = request.pinned_configuration()?;
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<WsHandshake>(
        &request,
        WsHandshakeInput {
            route: ResponsesRoute::ChatGptCodexBackend,
            binding,
            session: session.clone(),
            target_model: request.model().clone(),
            reasoning_effort,
            phase,
            request: Some(candidate.clone()),
            flags,
        },
    )?;
    let mut selected =
        crate::infrastructure::provider::fingerprint::headers_from_wire(&output.headers)?;
    for (name, value) in headers.iter().filter(|(name, _)| {
        crate::domain::fingerprint_bundle::headers::credential_header(name.as_str())
    }) {
        selected.append(name.clone(), value.clone());
    }
    let (resolved_endpoint, _) =
        crate::infrastructure::provider::fingerprint::codex::codex_resolved_endpoint(
            fingerprint,
            AuxiliaryOperation::ResponsesWebSocket,
            Some(&context.start.model),
            Default::default(),
        )?;
    let configured_transport = resolved_endpoint
        .transport
        .as_ref()
        .ok_or_else(|| invalid("Codex WebSocket endpoint has no configured transport"))?;
    selected.extend(
        crate::infrastructure::provider::fingerprint::codex::codex_websocket_runtime_headers(
            &context.credential,
            configured_transport,
        )?,
    );
    let wire = SealedWireRequest {
        headers: crate::infrastructure::provider::fingerprint::noncredential_wire_headers(
            &selected,
        ),
        ..candidate
    };
    let credential = &context.credential;
    let plan = HandshakePlan {
        connection: WsConnectionSnapshot {
            connection_id: uuid::Uuid::now_v7().to_string(),
            credential_generation: format!(
                "{}|{}|{}|{}",
                credential.credential_registration_id(),
                credential.binding_id(),
                credential.attested_worker_generation(),
                credential.token_revision()
            ),
            configuration_id: format!(
                "{}|{}|{}",
                pinned.0.payload_sha256,
                pinned.2.payload_sha256,
                pinned
                    .0
                    .compatibility_artifact
                    .as_ref()
                    .map(|artifact| artifact.manifest.wasm_sha256.as_str())
                    .unwrap_or_default()
            ),
            has_previous_request: false,
            handshake_state: Some(output.handshake_state),
            open: true,
            flags,
            preparation_in_flight: false,
            phase,
        },
        wire,
        session,
    };
    Ok((selected, Some(plan)))
}

pub(in crate::infrastructure::realtime) fn connected(
    context: &RealtimeContext,
    plan: Option<HandshakePlan>,
    process_instance: &str,
) {
    *context
        .native_preparation
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = plan.map(|plan| {
        let turn_id = context
            .transport_turn_id
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        crate::ports::execution_tap::Tap::for_session(
            &context.start.request_id,
            &context.noise_session,
        )
        .event(
            "realtime-upstream-connection",
            "connected",
            (!turn_id.is_empty()).then_some(turn_id.as_str()),
            process_instance,
            || {
                serde_json::json!({
                    "transportKind": "websocket",
                    "connectionId": plan.connection.connection_id,
                    "noiseHandle": format!("{:p}", Arc::as_ptr(&context.noise_session)),
                    "turnFactsHandle": format!("{:p}", Arc::as_ptr(&context.turn_facts)),
                    "observation": "successful-websocket-handshake",
                })
            },
        );
        ConnectionState {
            connection: plan.connection,
            wire: plan.wire,
            session: plan.session,
            state: Default::default(),
        }
    });
}
