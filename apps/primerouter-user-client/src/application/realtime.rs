use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::provider_api::InboundOperation;
use crate::domain::realtime::RealtimeTurnRequestId;
use crate::ports::realtime::{
    ClientRealtimeRelay, LocalRealtimeStartPayload, RelayInboundFrame, RelayOutboundFrame,
    RelayRealtimePayload, RelaySessionStart,
};
use crate::ports::trust::ClientRealtimeTrustVerifier;
use primerouter_compat_contract::history::RealtimeClientEnvelope;
use primerouter_error_contract::ApiStatus;
use primerouter_trust::{crypto::prepare_client_session, new_request_id};
use std::collections::BTreeMap;

mod content_transfer;
pub(crate) mod fsm;
pub(crate) mod history;
pub(crate) mod http_bridge;
pub(crate) mod ingress;
pub(crate) mod ledger;
pub(crate) mod relay_session;

use relay_session::{
    realtime_payload_encrypt_error, realtime_session_handshake_error,
    realtime_session_preparation_error, relay_error_identity_defect_error,
};
pub(crate) use relay_session::{ActiveRelaySession, EvidenceScope, SessionContext};

pub(crate) struct ClientRealtimeService<'a> {
    pub(crate) evidence_store: std::sync::Arc<dyn crate::ports::usage::ClientRequestEvidenceStore>,
    pub(crate) public_protocol: &'a dyn crate::ports::public_protocol::ClientPublicProtocolSource,
    pub(crate) trust_verifier: &'a dyn ClientRealtimeTrustVerifier,
    pub(crate) relay: &'a dyn ClientRealtimeRelay,
}

pub(crate) enum SessionStartOutcome {
    Started {
        session: ActiveRelaySession,
        initial_frames: Vec<RelayInboundFrame>,
    },
    HttpBridgeRequired,
    Closed {
        code: Option<u16>,
        reason: Option<String>,
    },
}

pub(crate) enum SendClientMessageOutcome {
    Sent {
        turn_request_id: String,
        immediate_frames: Vec<RelayInboundFrame>,
    },
    RemoteEnded {
        reason: String,
        remaining_frames: Vec<RelayInboundFrame>,
    },
}

enum RealtimeClientMessage<'a> {
    BillableResponsesTurn {
        message: &'a RealtimeClientEnvelope,
        request_id: RealtimeTurnRequestId,
    },
    ControlMessage {
        message: &'a RealtimeClientEnvelope,
    },
}

impl<'a> RealtimeClientMessage<'a> {
    fn billable_responses_turn(message: &'a RealtimeClientEnvelope) -> Self {
        Self::BillableResponsesTurn {
            message,
            request_id: RealtimeTurnRequestId::new(),
        }
    }

    fn control_message(message: &'a RealtimeClientEnvelope) -> Self {
        Self::ControlMessage { message }
    }

    fn parts(&self) -> (&RealtimeClientEnvelope, Option<&str>) {
        match self {
            Self::BillableResponsesTurn {
                message,
                request_id,
            } => (message, Some(request_id.as_str())),
            Self::ControlMessage { message } => (message, None),
        }
    }
}

impl<'a> ClientRealtimeService<'a> {
    pub(crate) fn start_responses_websocket_session(
        &self,
        config: &ClientServiceConfig,
        context: &SessionContext,
        handshake: &ingress::HandshakeContext,
        turn_state: Option<&str>,
    ) -> UserClientResult<SessionStartOutcome> {
        let mut source_headers = BTreeMap::new();
        if let Some(mode) = context.startup_sandbox_mode.as_deref() {
            source_headers.insert(
                "x-codex-turn-metadata".to_string(),
                serde_json::json!({ "sandbox_mode": mode }).to_string(),
            );
        }
        if let Some(session_id) = context
            .cache_session_key
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .or_else(|| handshake.header("session_id"))
        {
            source_headers.insert("session_id".to_string(), session_id.to_string());
        }
        if let Some(turn_state) = turn_state.map(str::trim).filter(|value| !value.is_empty()) {
            source_headers.insert("x-codex-turn-state".to_string(), turn_state.to_string());
        }
        for name in [
            "user-agent",
            "originator",
            "thread-id",
            "x-openai-subagent",
            "x-codex-parent-thread-id",
            "x-codex-guardian",
        ] {
            if let Some(value) = handshake.header(name) {
                source_headers.insert(name.to_string(), value.to_string());
            }
        }
        let source_headers = (!source_headers.is_empty()).then_some(source_headers);
        self.start_websocket_session(
            config,
            context,
            InboundOperation::OpenAiResponsesWebsocket,
            source_headers.as_ref(),
        )
    }

    fn start_websocket_session(
        &self,
        config: &ClientServiceConfig,
        context: &SessionContext,
        inbound_operation: InboundOperation,
        upstream_headers: Option<&BTreeMap<String, String>>,
    ) -> UserClientResult<SessionStartOutcome> {
        let initial_model = context.relay_model.clone();
        let fallback_candidates = config.fallback_models_for(&initial_model);
        let mut active_context = context.clone();
        let mut fallback_from_model: Option<String> = None;
        let mut fallback_index = 0_usize;
        loop {
            match self.start_websocket_session_attempt(
                config,
                &active_context,
                inbound_operation,
                upstream_headers,
                fallback_from_model.as_deref(),
            ) {
                Ok(outcome) => return Ok(outcome),
                Err(error)
                    if crate::application::provider_api::is_model_fallback_eligible_error(&error) =>
                {
                    let mut next_model = None;
                    while fallback_index < fallback_candidates.len() {
                        let candidate = fallback_candidates[fallback_index].trim().to_string();
                        fallback_index += 1;
                        if !candidate.is_empty() && candidate != active_context.relay_model {
                            next_model = Some(candidate);
                            break;
                        }
                    }
                    let Some(candidate) = next_model else {
                        return Err(error);
                    };
                    active_context.relay_model = candidate;
                    fallback_from_model = Some(initial_model.clone());
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn start_websocket_session_attempt(
        &self,
        config: &ClientServiceConfig,
        context: &SessionContext,
        inbound_operation: InboundOperation,
        upstream_headers: Option<&BTreeMap<String, String>>,
        fallback_from_model: Option<&str>,
    ) -> UserClientResult<SessionStartOutcome> {
        let request_id = new_request_id();
        let result: UserClientResult<SessionStartOutcome> = (|| {
            let session_id = new_request_id();
            let model = context.relay_model.as_str();
            let cache_session_key = context.cache_session_key.as_deref();
            let reasoning_effort = context.reasoning_effort.as_deref();
            let reasoning_intent = context.reasoning_intent.as_ref();
            let agent_context = &context.agent_context;
            let service_tier = context.service_tier.as_deref();

            let (provider, candidate_provider_codes) = config.routing_target_for_model(model)?;
            let verified_route = self.trust_verifier.prepare_realtime_route(
                config,
                &request_id,
                &provider,
                &candidate_provider_codes,
                model,
                inbound_operation,
                cache_session_key,
                reasoning_effort,
                reasoning_intent,
                agent_context,
                service_tier,
                fallback_from_model,
            )?;
            let prepared_route = verified_route.route;
            let tee_proof = verified_route.tee_proof;
            let buyer_allowed_upstream_domains = verified_route.buyer_allowed_upstream_domains;
            let selected_provider = if prepared_route.provider_code.trim().is_empty() {
                provider.as_str()
            } else {
                prepared_route.provider_code.trim()
            };
            let attestation = &prepared_route.attestation_document;
            let public_contract = self.public_protocol.snapshot();
            let execution_route_policy = primerouter_core::relay::ExecutionRoutePolicy::default();
            let attested_worker_payload = LocalRealtimeStartPayload {
                execution_route_policy: &execution_route_policy,
                public_contract_hash: public_contract.hash(),
                agent_context,
                request_id: &request_id,
                llm_provider_code: selected_provider,
                model,
                upstream_headers,
                allowed_upstream_domains: buyer_allowed_upstream_domains.wire_domains(),
                allow_byok_exact_hosts: buyer_allowed_upstream_domains.allow_byok_exact_hosts(),
            };
            let (noise_handshake_b64, pending_session) =
                prepare_client_session(&attestation.attested_worker_public_key_b64, &request_id)
                    .map_err(realtime_session_preparation_error)?;
            let start = RelaySessionStart {
                session_id: session_id.clone(),
                request_id: request_id.clone(),
                provider_code: selected_provider.to_string(),
                model: model.to_string(),
                route_token: prepared_route.route_token,
                inbound_operation,
                noise_handshake_b64,
                cache_session_key: cache_session_key
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string),
                client_request_source: agent_context.source.as_str().to_string(),
                client_request_source_version: agent_context
                    .source_version
                    .clone()
                    .unwrap_or_default(),
                user_client_json: serde_json::to_string(&config.client_instance).map_err(
                    |error| {
                        UserClientError::new(
                            UserClientApiStatus::CompletionRouteRequestSerializationFailed,
                            error.to_string(),
                        )
                        .with_source(error)
                    },
                )?,
            };

            let (stream, frames) = self.relay.open_realtime_stream(config, start)?;
            if matches!(frames.first(), Some(RelayInboundFrame::HttpBridgeRequired)) {
                return Ok(SessionStartOutcome::HttpBridgeRequired);
            }
            let response_handshake_b64 = frames.iter().find_map(|frame| match frame {
                RelayInboundFrame::SessionReady {
                    noise_handshake_b64,
                } if !noise_handshake_b64.trim().is_empty() => Some(noise_handshake_b64.as_str()),
                _ => None,
            });
            let response_handshake_b64 = match response_handshake_b64 {
                Some(handshake) => handshake,
                None => {
                    if let Some(error) = frames.iter().find_map(|frame| match frame {
                        RelayInboundFrame::Error { identity, .. } => Some(match identity {
                            Ok(remote) => UserClientError::from_relay_error(
                                Some(remote.clone()),
                                remote.message(),
                            ),
                            Err(defect) => relay_error_identity_defect_error(defect),
                        }),
                        _ => None,
                    }) {
                        return Err(error);
                    }
                    if let Some((code, reason)) = frames.iter().find_map(|frame| match frame {
                        RelayInboundFrame::Close { code, reason, .. } => {
                            Some((*code, reason.clone()))
                        }
                        _ => None,
                    }) {
                        return Ok(SessionStartOutcome::Closed { code, reason });
                    }
                    return Err(UserClientError::new(
                        UserClientApiStatus::RealtimeHandshakeMissing,
                        "realtime session start did not include worker Noise response handshake",
                    ));
                }
            };
            let mut noise_session = pending_session
                .finish(response_handshake_b64)
                .map_err(realtime_session_handshake_error)?;
            let start_payload = noise_session
                .encrypt_attested_worker_json(&attested_worker_payload)
                .map_err(realtime_payload_encrypt_error)?;
            stream.send_frame(RelayOutboundFrame::ClientMessage {
                session_id: session_id.clone(),
                request_id: request_id.clone(),
                turn_request_id: String::new(),
                sequence: 1,
                payload: RelayRealtimePayload {
                    message: start_payload.message,
                },
            })?;

            let mut record_template = crate::application::usage::local_request_record(
                config,
                &request_id,
                selected_provider,
                model,
                crate::domain::provider_api::RelayRequestType::Websocket,
            );
            record_template["clientRequestSource"] = serde_json::json!(agent_context.source);
            record_template["clientRequestSourceVersion"] =
                serde_json::json!(agent_context.source_version);
            record_template["clientOperatingSystem"] =
                serde_json::json!(agent_context.client_operating_system);
            record_template["requestedReasoningEffort"] = serde_json::json!(reasoning_effort);

            let initial_frames = frames
                .into_iter()
                .filter(|frame| !matches!(frame, RelayInboundFrame::SessionReady { .. }))
                .collect();

            Ok(SessionStartOutcome::Started {
                session: ActiveRelaySession::new(
                    EvidenceScope {
                        evidence_store: self.evidence_store.clone(),
                        record_scope: crate::application::usage::scope(config),
                    },
                    record_template,
                    context.clone(),
                    session_id,
                    request_id.clone(),
                    attestation.clone(),
                    tee_proof,
                    buyer_allowed_upstream_domains,
                    noise_session,
                    stream,
                ),
                initial_frames,
            })
        })();
        result.map_err(|error| error.with_request_id(&request_id))
    }

    pub(crate) fn send_billable_turn(
        &self,
        session: &mut ActiveRelaySession,
        message: &RealtimeClientEnvelope,
    ) -> UserClientResult<SendClientMessageOutcome> {
        self.send_client_message(
            session,
            RealtimeClientMessage::billable_responses_turn(message),
        )
    }

    pub(crate) fn send_control_message(
        &self,
        session: &mut ActiveRelaySession,
        message: &RealtimeClientEnvelope,
    ) -> UserClientResult<SendClientMessageOutcome> {
        self.send_client_message(session, RealtimeClientMessage::control_message(message))
    }

    fn send_client_message(
        &self,
        session: &mut ActiveRelaySession,
        command: RealtimeClientMessage<'_>,
    ) -> UserClientResult<SendClientMessageOutcome> {
        let (message, turn_request_id) = command.parts();
        let wire_turn_id = turn_request_id.unwrap_or("");
        let error_request_id = turn_request_id
            .unwrap_or(session.request_id.as_str())
            .to_string();
        let result: UserClientResult<SendClientMessageOutcome> = (|| {
            if session.is_remote_ended() {
                let remaining_frames = session.drain_available_frames().unwrap_or_default();
                return Ok(SendClientMessageOutcome::RemoteEnded {
                    reason: "realtime session already received a terminal frame from Relay before turn upload"
                        .to_string(),
                    remaining_frames,
                });
            }

            if let Some(turn_id) = turn_request_id {
                let mut record = session.record_template.clone();
                record["requestId"] = serde_json::json!(turn_id);
                record["createdAt"] = serde_json::json!(
                    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                );
                record["updatedAt"] = record["createdAt"].clone();
                self.evidence_store.begin_record_with_proof(
                    &session.evidence_scope.record_scope,
                    &record,
                    &session.tee_proof,
                    true,
                )?;
                session.track_unreceipted_turn(turn_id);
            }

            let payload = match session.prepare_client_content(message, wire_turn_id) {
                Ok(payload) => payload,
                Err(error) => {
                    if let Some(turn_id) = turn_request_id {
                        session.fail_turn(turn_id, &error);
                    }
                    return Err(error);
                }
            };
            let frame = RelayOutboundFrame::ClientMessage {
                session_id: session.session_id.clone(),
                request_id: session.request_id.clone(),
                turn_request_id: wire_turn_id.to_string(),
                sequence: session.sequence,
                payload,
            };
            session.sequence += 1;

            if let Err(error) = session.stream.send_frame(frame) {
                if error.biz_code() == UserClientApiStatus::CompletionStreamClosed.biz_code() {
                    if let Some(turn_id) = turn_request_id {
                        session.discard_unsent_turn(turn_id);
                    } else {
                        session.pending_content.remove(wire_turn_id);
                    }
                    let remaining_frames = session.drain_available_frames().unwrap_or_default();
                    return Ok(SendClientMessageOutcome::RemoteEnded {
                        reason: error.safe_message().to_string(),
                        remaining_frames,
                    });
                }
                if let Some(turn_id) = turn_request_id {
                    session.fail_turn(turn_id, &error);
                }
                return Err(error);
            }

            match session.drain_available_frames() {
                Ok(immediate_frames) => Ok(SendClientMessageOutcome::Sent {
                    turn_request_id: wire_turn_id.to_string(),
                    immediate_frames,
                }),
                Err(error) => {
                    if let Some(turn_id) = turn_request_id {
                        session.fail_turn(turn_id, &error);
                    }
                    Err(error)
                }
            }
        })();
        result.map_err(|error| error.with_request_id(&error_request_id))
    }
}
