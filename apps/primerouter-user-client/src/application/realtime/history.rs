use super::ingress::{
    HandshakeContext, InputShapeFlags, ParsedCreateTurn, ParsedInputShape,
    extract_normalized_input_items, optional_string_field,
};
use super::ledger::{
    CommittedHistory, CommittedTurnRecord, ConnectionDefaultsSnapshot, PendingTurn,
    ReplayTranscript, TurnLedger, filter_retained_replay_outputs, merge_transcript,
    merge_transcript_owned, non_input_comparable,
};
use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::provider_api::InboundOperation;
use crate::domain::realtime::{PrewarmMode, UpstreamErrorKind};
use crate::domain::response_store::StoredResponse;
use crate::ports::response_store::ResponseHistoryReader;
use primerouter_agent_context::directory::ContextAlgorithms;
use primerouter_agent_context::directory::codex::CodexThreadAlgorithms;
use primerouter_agent_context::rules::AgentRuleDocument;
use primerouter_compat_contract::agent::{AgentRequestContext, CodexThreadContext};
use primerouter_compat_contract::history::{CompletionHistory, RealtimeClientEnvelope};
use primerouter_core::relay::RequestReasoningIntent;
use primerouter_core::responses_websocket::ResponsesItemKind;
use primerouter_public_api::{PublicCompletionEndpoint, PublicProtocolContract};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;

pub(crate) struct HistoryResolver<'a> {
    committed: &'a CommittedHistory,
    store: &'a dyn ResponseHistoryReader,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ResolvedBaseHistory {
    /// True iff `previous_response_id` matched `committed.last_response_id` in L1.
    pub(crate) is_in_connection_latest: bool,
    /// Materialized conversation transcript BEFORE the current turn's `input`.
    pub(crate) transcript: ReplayTranscript,
    /// Topological parent-first `StoredResponse` chain for Worker `CompletionHistory`
    /// and `AgentRequestContext` recovery.
    pub(crate) store_chain: Vec<Arc<StoredResponse>>,
    /// Cached affinity key inherited from parent turn (L1 -> L2).
    pub(crate) parent_cache_session_key: Option<String>,
    /// Whether `previous_response_id` exists in L2 `ResponseStore` (allows fallback
    /// `preserve_previous_response_id = true` on HTTP bridge if L2 record was compacted).
    pub(crate) backed_by_persistent_store: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedTurn {
    pub(crate) pending: PendingTurn,
    pub(crate) next_defaults: ConnectionDefaultsSnapshot,
    pub(crate) relay_model: String,
    pub(crate) cache_session_key: Option<String>,
    pub(crate) agent_context: AgentRequestContext,
    pub(crate) reasoning_effort: Option<String>,
    pub(crate) reasoning_intent: Option<RequestReasoningIntent>,
    pub(crate) startup_sandbox_mode: Option<String>,
    pub(crate) service_tier: Option<String>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) enum BridgeExpansion {
    /// Ready HTTP `POST /v1/responses` JSON payload (`"type"` and `"generate"` stripped, `"stream": true`).
    Ready {
        body_json: Value,
        /// Present when input history was inlined and `previous_response_id` was dropped,
        /// so callers can keep `pending.wire_payload` aligned.
        inlined_wire_payload: Option<Value>,
    },
    /// `PrewarmMode::NonGeneratingUpstream` cannot run over HTTP bridge; intercept as `PrewarmLocal`.
    InterceptAsLocalPrewarm,
    /// Turn cannot be replayed over HTTP bridge.
    Unavailable,
}

impl<'a> HistoryResolver<'a> {
    pub(crate) fn new(
        committed: &'a CommittedHistory,
        store: &'a dyn ResponseHistoryReader,
    ) -> Self {
        Self { committed, store }
    }

    pub(crate) fn resolve_parent(
        &self,
        previous_response_id: Option<&str>,
        current_payload: &Value,
        headers: &BTreeMap<String, String>,
    ) -> ResolvedBaseHistory {
        let prev_id = previous_response_id
            .map(str::trim)
            .filter(|id| !id.is_empty());

        let mut visited = BTreeSet::new();
        let mut store_chain = Vec::new();

        // Collect guardian parent_response_id (when no previous_response_id) and item_references.
        if prev_id.is_none()
            && CodexThreadContext::from_request(headers, current_payload)
                .is_some_and(|thread| thread.guardian)
            && let Some(parent_id) = current_payload
                .pointer("/client_metadata/parent_response_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
            && let Some(record) = self.lookup_record(parent_id)
        {
            self.collect_record_chain(record, &mut visited, &mut store_chain);
        }
        self.collect_item_reference_chains(current_payload, &mut visited, &mut store_chain);

        let Some(id) = prev_id else {
            return ResolvedBaseHistory {
                is_in_connection_latest: false,
                transcript: ReplayTranscript::default(),
                store_chain,
                parent_cache_session_key: None,
                backed_by_persistent_store: false,
            };
        };

        // Level 1: in-connection committed history.
        if let Some(l1_record) = self.committed.find_turn(id) {
            let is_in_connection_latest = self.committed.last_response_id.as_deref() == Some(id);
            let parent_cache_session_key = l1_record
                .cache_session_key()
                .map(str::to_string)
                .or_else(|| self.store.cache_session_key_for_response(id));
            let backed_by_persistent_store = self.store.get_shared(id).is_some();
            let transcript = if is_in_connection_latest {
                self.committed.transcript.clone()
            } else {
                let mut linear_visited = BTreeSet::new();
                let mut linear_chain = Vec::new();
                self.collect_previous_response_chain(
                    l1_record.stored_arc(),
                    &mut linear_visited,
                    &mut linear_chain,
                );
                materialize_transcript_from_chain(&linear_chain)
            };
            self.collect_record_chain(l1_record.stored_arc(), &mut visited, &mut store_chain);
            return ResolvedBaseHistory {
                is_in_connection_latest,
                transcript,
                store_chain,
                parent_cache_session_key,
                backed_by_persistent_store,
            };
        }

        // Level 2: persistent ResponseHistoryStore.
        if let Some(l2_record) = self.store.get_shared(id) {
            let mut linear_visited = BTreeSet::new();
            let mut linear_chain = Vec::new();
            self.collect_previous_response_chain(
                Arc::clone(&l2_record),
                &mut linear_visited,
                &mut linear_chain,
            );
            let transcript = materialize_transcript_from_chain(&linear_chain);

            self.collect_record_chain(l2_record, &mut visited, &mut store_chain);
            let parent_cache_session_key = self.store.cache_session_key_for_response(id);
            return ResolvedBaseHistory {
                is_in_connection_latest: false,
                transcript,
                store_chain,
                parent_cache_session_key,
                backed_by_persistent_store: true,
            };
        }

        // Miss in both L1 and L2 (may still exist upstream).
        let parent_cache_session_key = self.store.cache_session_key_for_response(id);
        ResolvedBaseHistory {
            is_in_connection_latest: false,
            transcript: ReplayTranscript::default(),
            store_chain,
            parent_cache_session_key,
            backed_by_persistent_store: false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare_turn(
        &self,
        turn: ParsedCreateTurn,
        handshake: &HandshakeContext,
        ledger: &TurnLedger,
        has_warm_session: bool,
        config: &ClientServiceConfig,
        public_contract: &Arc<PublicProtocolContract>,
        agent_rules: &Arc<AgentRuleDocument>,
    ) -> UserClientResult<PreparedTurn> {
        let pre_turn_defaults = ledger.defaults_snapshot();
        let mut next_defaults = pre_turn_defaults.clone();
        let mut payload = turn.payload;

        // Step 1: Model & public contract admission.
        // If client explicitly supplied `"model"`, validate envelope BEFORE model variant expansion
        // so an invalid routing primitive is not normalized into a different model first.
        if payload.get("model").is_some() {
            public_contract
                .validate_envelope(
                    primerouter_core::protocol::operation::OPENAI_RESPONSES,
                    &payload,
                )
                .map_err(crate::application::provider_api::public_request_error)?;
        }

        if let Some(ref requested_model) = turn.requested_model {
            next_defaults.connection_model = Some(requested_model.clone());
        } else {
            let inherited = next_defaults
                .connection_model
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    UserClientError::new(
                        UserClientApiStatus::ResponsesWebSocketModelRequired,
                        "response.create model is required",
                    )
                })?
                .to_string();
            if let Some(object) = payload.as_object_mut() {
                object.insert("model".to_string(), Value::String(inherited));
            }
        }

        let relay_model =
            crate::application::provider_api::resolve_completion_request_model_in_body(
                config,
                InboundOperation::OpenAiResponsesWebsocket,
                &mut payload,
            )?;
        next_defaults.active_relay_model = Some(relay_model.clone());

        // Step 2: Tools inheritance.
        let effective_tools = match turn.tools {
            Some(tools) => {
                next_defaults.session_tools = Some(tools.clone());
                tools
            }
            None => {
                if let Some(tools) = next_defaults.session_tools.as_ref() {
                    if let Some(object) = payload.as_object_mut() {
                        object.insert("tools".to_string(), Value::Array(tools.clone()));
                    }
                    tools.clone()
                } else {
                    Vec::new()
                }
            }
        };

        // Step 3: `previous_response_id` validation & single implicit `store: false` inference.
        if let Some(ref prev_id) = turn.previous_response_id {
            let known = self.committed.find_turn(prev_id).is_some()
                || self.store.get_shared(prev_id).is_some();
            if !known && previous_response_id_is_message_id(prev_id) {
                return Err(UserClientError::new(
                    UserClientApiStatus::ResponsesWebSocketPreviousResponseIdInvalid,
                    "previous_response_id must identify a completed response, not an output item",
                ));
            }
        }

        let mut effective_prev_id = turn.previous_response_id.clone();
        if turn.store_disabled
            && effective_prev_id.is_none()
            && turn.input_shape.flags.has_unpaired_tool_output()
            && !turn.input_shape.flags.has_tool_output_missing_call_id
            && let Some(last_id) = self
                .committed
                .last_response_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
        {
            effective_prev_id = Some(last_id.to_string());
            if let Some(object) = payload.as_object_mut() {
                object.insert(
                    "previous_response_id".to_string(),
                    Value::String(last_id.to_string()),
                );
            }
        }

        // Step 4: 2-level history lookup, canonical snapshot capture, and `store: false` wire normalization.
        let base_history = self.resolve_parent(
            effective_prev_id.as_deref(),
            &payload,
            &handshake.forwarded_headers,
        );
        let canonical_request = payload.clone();
        let mut wire_payload = payload;

        if turn.store_disabled && effective_prev_id.is_some() {
            let merged = merge_transcript(
                &base_history.transcript,
                &turn.input_shape.items,
                turn.input_shape.input_present,
                true,
            );
            let merged_flags = InputShapeFlags::scan_shared_items(&merged.items);
            let has_tool_output =
                turn.input_shape.flags.has_tool_output() || merged_flags.has_tool_output();

            if has_tool_output {
                if base_history.transcript.has_input
                    && merged.has_input
                    && !turn.input_shape.flags.has_item_reference
                    && !merged_flags.has_unpaired_tool_output()
                {
                    drop_payload_field(&mut wire_payload, "previous_response_id");
                    set_payload_input_items(&mut wire_payload, &merged);
                }
            } else {
                let keep_previous_response_id = has_warm_session
                    && base_history.is_in_connection_latest
                    && self
                        .committed
                        .last_non_input_comparable
                        .as_ref()
                        .zip(non_input_comparable(&wire_payload).as_ref())
                        .is_some_and(|(previous, current)| previous == current);
                if !keep_previous_response_id
                    && base_history.transcript.has_input
                    && merged.has_input
                    && !turn.input_shape.flags.has_item_reference
                {
                    drop_payload_field(&mut wire_payload, "previous_response_id");
                    set_payload_input_items(&mut wire_payload, &merged);
                }
            }
        }

        // Final public contract admission ONCE on the prepared wire payload.
        primerouter_public_api::admit_public_request_with_contract(
            PublicCompletionEndpoint::Responses,
            &wire_payload,
            public_contract.clone(),
        )
        .map_err(crate::application::provider_api::public_request_error)?;

        // Step 5: Unified AgentRequestContext, affinity key, service tier, and reasoning metadata.
        let mut agent_context = AgentRequestContext::from_request_with_rules(
            &handshake.forwarded_headers,
            Some(&canonical_request),
            agent_rules,
        );
        crate::application::provider_api::bind_codex_parent_request(
            &mut agent_context,
            &canonical_request,
            Some(self.store),
        );
        if let Some(thread) = agent_context
            .codex_thread
            .as_mut()
            .filter(|thread| thread.guardian && thread.parent_request_id.is_none())
            && let Some(parent_id) = canonical_request
                .pointer("/client_metadata/parent_response_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
        {
            thread.parent_request_id = self
                .committed
                .find_turn(parent_id)
                .and_then(|record| record.platform_request_id().map(str::to_string));
        }
        crate::application::provider_api::recover_agent_context_from_history(
            &mut agent_context,
            &handshake.forwarded_headers,
            agent_rules,
            base_history
                .store_chain
                .iter()
                .map(|record| &record.request_body),
        );
        crate::application::provider_api::populate_local_home_if_missing(
            &mut agent_context,
            handshake.local_loopback,
        );
        let mut execution = AgentRequestContext::default();
        for record in &base_history.store_chain {
            execution.observe_execution(&record.request_body);
            execution.observe_execution(&serde_json::json!({ "output": record.output }));
        }
        execution.observe_execution(&canonical_request);
        agent_context.remote_tool_calls = execution.remote_tool_calls;
        agent_context.remote_tool_sessions = execution.remote_tool_sessions;

        let mut cache_session_key = handshake
            .header("session_id")
            .or_else(|| handshake.header("conversation_id"))
            .map(str::to_string)
            .or_else(|| turn.prompt_cache_key.clone())
            .or_else(|| base_history.parent_cache_session_key.clone())
            .or_else(|| {
                (turn.store_disabled && effective_prev_id.is_none() && !effective_tools.is_empty())
                    .then(|| derive_store_false_session_key(&relay_model, &effective_tools))
            })
            .or_else(|| {
                if effective_prev_id.is_none() {
                    crate::application::provider_api::conversation_prefix_cache_session_key_from_json(
                        &canonical_request,
                    )
                } else {
                    None
                }
            });

        if let Some(thread) = agent_context
            .codex_thread
            .as_ref()
            .filter(|thread| thread.guardian)
        {
            cache_session_key = Some(format!("codex-review:{}", thread.thread_id));
        }
        next_defaults.cache_session_key = cache_session_key.clone();

        let reasoning_effort = crate::application::provider_api::requested_reasoning_effort(
            InboundOperation::OpenAiResponses,
            &wire_payload,
        )?;
        let reasoning_intent = Some(RequestReasoningIntent::from_request(
            primerouter_core::protocol::operation::OPENAI_RESPONSES_WEBSOCKET,
            &wire_payload,
        ));
        let headers_opt =
            (!handshake.forwarded_headers.is_empty()).then_some(&handshake.forwarded_headers);
        let service_tier = crate::application::provider_api::resolve_effective_service_tier(
            config,
            None,
            Some(&canonical_request),
            headers_opt,
            &relay_model,
        );

        let requires_strict_affinity = turn.store_disabled
            && optional_string_field(&wire_payload, "previous_response_id").is_some();

        let pending = PendingTurn {
            canonical_request,
            wire_payload,
            base_history,
            pre_turn_defaults,
            prewarm_mode: turn.prewarm_mode,
            store_disabled: turn.store_disabled,
            requires_strict_affinity,
            staged_response_id: None,
            done_output_items: Vec::new(),
            terminal_response: None,
            streamed_output_text: String::new(),
        };

        Ok(PreparedTurn {
            pending,
            next_defaults,
            relay_model,
            cache_session_key,
            agent_context,
            reasoning_effort,
            reasoning_intent,
            startup_sandbox_mode: turn.startup_sandbox_mode,
            service_tier,
        })
    }

    /// Build the encrypted `RealtimeClientEnvelope` for Native WS submission or retry
    /// using the already-resolved L1/L2 `base_history.store_chain` and unified reasoning lookup.
    pub(crate) fn build_client_envelope(
        &self,
        pending: &PendingTurn,
        headers: &BTreeMap<String, String>,
    ) -> UserClientResult<RealtimeClientEnvelope> {
        let message = serde_json::to_string(&pending.wire_payload).map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::ResponsesWebSocketProtocolMessageSerializationFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;

        let wire_has_prev_id =
            optional_string_field(&pending.wire_payload, "previous_response_id").is_some();
        let wire_has_item_ref =
            InputShapeFlags::scan_value(pending.wire_payload.get("input")).has_item_reference;
        let is_guardian = CodexThreadContext::from_request(headers, &pending.wire_payload)
            .is_some_and(|thread| thread.guardian);

        let response_history = if wire_has_prev_id || wire_has_item_ref || is_guardian {
            crate::application::provider_api::borrow_response_history_items(
                &pending.base_history.store_chain,
            )
            .into_iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::CompletionRouteHintInvalid,
                    format!("Responses WebSocket history serialization failed: {error}"),
                )
                .with_source(error)
            })?
        } else {
            Vec::new()
        };

        let mut reasoning_ids = Vec::new();
        crate::application::response_store::collect_reasoning_item_ids(
            &pending.wire_payload,
            &mut reasoning_ids,
        );
        let reasoning_content_by_id = reasoning_ids
            .into_iter()
            .filter_map(|id| {
                self.store
                    .reasoning_content_for_item(&id)
                    .or_else(|| {
                        self.committed
                            .turns_by_id
                            .iter()
                            .rev()
                            .find_map(|record| record.reasoning_content_for_item(&id))
                    })
                    .map(|content| (id, content))
            })
            .collect();

        Ok(RealtimeClientEnvelope {
            message,
            history: CompletionHistory {
                response_history,
                reasoning_content_by_id,
            },
        })
    }

    /// Unified HTTP Bridge expansion supporting both L1 same-connection and L2 cross-connection
    /// history (including `store: false` turns persisted with canonical `"type": "response.create"`).
    pub(crate) fn expand_for_http_bridge(pending: &PendingTurn) -> BridgeExpansion {
        if pending.prewarm_mode == PrewarmMode::NonGeneratingUpstream {
            return BridgeExpansion::InterceptAsLocalPrewarm;
        }

        let has_prev_id =
            optional_string_field(&pending.wire_payload, "previous_response_id").is_some();
        let current_shape = ParsedInputShape::from_value(pending.wire_payload.get("input"));
        let has_item_ref = current_shape.flags.has_item_reference;
        let has_tool_output = current_shape.flags.has_tool_output();

        // Rule 1: Standalone turn without `previous_response_id` or tool outputs.
        if !has_prev_id && !has_tool_output {
            if has_item_ref {
                return BridgeExpansion::Unavailable;
            }
            let body_json = prepare_http_bridge_json(pending.wire_payload.clone(), false);
            return BridgeExpansion::Ready {
                body_json,
                inlined_wire_payload: None,
            };
        }

        let merged = merge_transcript(
            &pending.base_history.transcript,
            &current_shape.items,
            current_shape.input_present,
            has_prev_id,
        );
        let merged_flags = InputShapeFlags::scan_shared_items(&merged.items);

        // Rule 2: Inline materialized L1/L2 transcript and strip `previous_response_id`.
        // Never strip `previous_response_id` when L1/L2 base history is absent, as doing
        // so would wipe the conversation down to only the current delta.
        let can_inline_base = !has_prev_id || pending.base_history.transcript.has_input;
        let tool_outputs_satisfied = (!has_tool_output || !merged.items.is_empty())
            && !merged_flags.has_unpaired_tool_output();

        if !has_item_ref && merged.has_input && can_inline_base && tool_outputs_satisfied {
            let mut inlined_wire = pending.wire_payload.clone();
            drop_payload_field(&mut inlined_wire, "previous_response_id");
            set_payload_input_items(&mut inlined_wire, &merged);
            let body_json = prepare_http_bridge_json(inlined_wire.clone(), false);
            return BridgeExpansion::Ready {
                body_json,
                inlined_wire_payload: Some(inlined_wire),
            };
        }

        // Rule 3: Preserve `previous_response_id` when backed by persistent store (e.g. compacted
        // stateless HTTP record) so `execute_responses_bridge_endpoint` attaches Worker history.
        if has_prev_id && pending.base_history.backed_by_persistent_store && !has_item_ref {
            let body_json = prepare_http_bridge_json(pending.wire_payload.clone(), true);
            return BridgeExpansion::Ready {
                body_json,
                inlined_wire_payload: None,
            };
        }

        // Rule 4: Unbridgeable.
        BridgeExpansion::Unavailable
    }

    /// Unified pre-output semantic recovery shared by both Native WS and HTTP Bridge.
    /// Mutates `pending.wire_payload`, refreshes `requires_strict_affinity`, clears staged
    /// observations, and returns the updated wire payload if recovery is possible.
    pub(crate) fn try_semantic_recovery(
        pending: &mut PendingTurn,
        error_kind: UpstreamErrorKind,
    ) -> Option<Value> {
        match error_kind {
            UpstreamErrorKind::PreviousResponseNotFound => {
                if optional_string_field(&pending.wire_payload, "previous_response_id").is_none() {
                    return None;
                }
                let current_shape = ParsedInputShape::from_value(pending.wire_payload.get("input"));
                if current_shape.flags.has_item_reference {
                    return None;
                }
                let merged = merge_transcript(
                    &pending.base_history.transcript,
                    &current_shape.items,
                    current_shape.input_present,
                    true,
                );
                if !pending.base_history.transcript.has_input || !merged.has_input {
                    return None;
                }
                let merged_flags = InputShapeFlags::scan_shared_items(&merged.items);
                let has_tool_output =
                    current_shape.flags.has_tool_output() || merged_flags.has_tool_output();
                if has_tool_output
                    && (merged.items.is_empty() || merged_flags.has_unpaired_tool_output())
                {
                    return None;
                }

                let mut payload = pending.wire_payload.clone();
                drop_payload_field(&mut payload, "previous_response_id");
                set_payload_input_items(&mut payload, &merged);
                pending.wire_payload = payload.clone();
                pending.requires_strict_affinity = false;
                pending.clear_staged_observations();
                Some(payload)
            }
            UpstreamErrorKind::InvalidEncryptedContent => {
                let has_prev_id =
                    optional_string_field(&pending.wire_payload, "previous_response_id").is_some();
                let current_shape = ParsedInputShape::from_value(pending.wire_payload.get("input"));
                let merged = merge_transcript(
                    &pending.base_history.transcript,
                    &current_shape.items,
                    current_shape.input_present,
                    has_prev_id,
                );
                let merged_flags = InputShapeFlags::scan_shared_items(&merged.items);
                let has_tool_output =
                    current_shape.flags.has_tool_output() || merged_flags.has_tool_output();
                let reconstructable = !current_shape.flags.has_item_reference
                    && pending.base_history.transcript.has_input
                    && merged.has_input
                    && (!has_tool_output
                        || (!merged.items.is_empty() && !merged_flags.has_unpaired_tool_output()));

                let mut payload = pending.wire_payload.clone();
                let mut changed = false;
                if has_prev_id && reconstructable {
                    changed |= drop_payload_field(&mut payload, "previous_response_id");
                    changed |= set_payload_input_items(&mut payload, &merged);
                }
                changed |= remove_encrypted_content_from_value(&mut payload);
                changed |= remove_empty_encrypted_only_items_from_value(&mut payload);
                // Stripping `include` alone does not repair invalid encrypted input items.
                let _ = remove_encrypted_content_includes(&mut payload);
                if !changed {
                    return None;
                }
                pending.wire_payload = payload.clone();
                pending.requires_strict_affinity = pending.store_disabled
                    && optional_string_field(&pending.wire_payload, "previous_response_id")
                        .is_some();
                pending.clear_staged_observations();
                Some(payload)
            }
            UpstreamErrorKind::RateLimited
            | UpstreamErrorKind::Transient
            | UpstreamErrorKind::Fatal => None,
        }
    }

    fn lookup_record(&self, id: &str) -> Option<Arc<StoredResponse>> {
        self.committed
            .find_turn(id)
            .map(CommittedTurnRecord::stored_arc)
            .or_else(|| self.store.get_shared(id))
    }

    fn lookup_record_for_item(&self, item_id: &str) -> Option<Arc<StoredResponse>> {
        let mut l1_matches = self
            .committed
            .turns_by_id
            .iter()
            .filter(|record| record.contains_output_item(item_id));
        if let Some(first) = l1_matches.next() {
            return l1_matches.next().is_none().then(|| first.stored_arc());
        }
        self.store.response_for_item_shared(item_id)
    }

    fn collect_record_chain(
        &self,
        record: Arc<StoredResponse>,
        visited: &mut BTreeSet<String>,
        records: &mut Vec<Arc<StoredResponse>>,
    ) {
        if !visited.insert(record.id.clone()) {
            return;
        }
        if let Some(parent_id) = optional_string_field(&record.request_body, "previous_response_id")
            .or_else(|| {
                let empty_headers = BTreeMap::new();
                CodexThreadContext::from_request(&empty_headers, &record.request_body)
                    .filter(|thread| thread.guardian)
                    .and_then(|_| {
                        record
                            .request_body
                            .pointer("/client_metadata/parent_response_id")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|id| !id.is_empty())
                    })
            })
            && let Some(parent) = self.lookup_record(parent_id)
        {
            self.collect_record_chain(parent, visited, records);
        }
        self.collect_item_reference_chains(&record.request_body, visited, records);
        records.push(record);
    }

    fn collect_item_reference_chains(
        &self,
        body: &Value,
        visited: &mut BTreeSet<String>,
        records: &mut Vec<Arc<StoredResponse>>,
    ) {
        for item in body
            .get("input")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if item
                .get("type")
                .and_then(Value::as_str)
                .map(ResponsesItemKind::parse)
                == Some(ResponsesItemKind::ItemReference)
                && let Some(item_id) = optional_string_field(item, "id")
                && let Some(record) = self.lookup_record_for_item(item_id)
            {
                self.collect_record_chain(record, visited, records);
            }
        }
    }

    fn collect_previous_response_chain(
        &self,
        record: Arc<StoredResponse>,
        visited: &mut BTreeSet<String>,
        chain: &mut Vec<Arc<StoredResponse>>,
    ) {
        if !visited.insert(record.id.clone()) {
            return;
        }
        if let Some(parent_id) = optional_string_field(&record.request_body, "previous_response_id")
            && let Some(parent) = self.lookup_record(parent_id)
        {
            self.collect_previous_response_chain(parent, visited, chain);
        }
        chain.push(record);
    }
}

fn materialize_transcript_from_chain(chain: &[Arc<StoredResponse>]) -> ReplayTranscript {
    let mut transcript = ReplayTranscript::default();
    for record in chain {
        let has_prev_id =
            optional_string_field(&record.request_body, "previous_response_id").is_some();
        let (input_items, input_present) = extract_normalized_input_items(&record.request_body);
        if !input_present || (has_prev_id && !transcript.has_input) {
            transcript = ReplayTranscript::default();
            continue;
        }
        transcript = merge_transcript_owned(transcript, input_items, true, has_prev_id);
        let retained = filter_retained_replay_outputs(&record.output);
        if !retained.is_empty() {
            transcript.has_input = true;
            transcript.items.extend(retained.into_iter().map(Arc::new));
        }
    }
    transcript
}

fn prepare_http_bridge_json(mut payload: Value, preserve_previous_response_id: bool) -> Value {
    if let Some(object) = payload.as_object_mut() {
        object.remove("type");
        object.remove("generate");
        if !preserve_previous_response_id {
            object.remove("previous_response_id");
        }
        object.insert("stream".to_string(), Value::Bool(true));
    }
    payload
}

fn previous_response_id_is_message_id(previous_response_id: &str) -> bool {
    let lower = previous_response_id.trim().to_ascii_lowercase();
    matches!(
        lower.split_once('_').map(|(prefix, _)| prefix),
        Some("msg" | "message" | "item" | "chatcmpl")
    )
}

fn derive_store_false_session_key(model: &str, tools: &[Value]) -> String {
    let seed = format!(
        "model={model}|request_tools={}",
        canonical_json(&Value::Array(tools.to_vec()))
    );
    format!("zr-ws-{}", short_sha256_hex(seed.as_bytes(), 12))
}

fn canonical_json(value: &Value) -> String {
    match value {
        Value::Object(object) => {
            let mut keys = object.keys().collect::<Vec<_>>();
            keys.sort_unstable();
            let body = keys
                .into_iter()
                .filter_map(|key| {
                    object.get(key).map(|val| {
                        format!(
                            "{}:{}",
                            serde_json::to_string(key).unwrap_or_default(),
                            canonical_json(val)
                        )
                    })
                })
                .collect::<Vec<_>>()
                .join(",");
            format!("{{{body}}}")
        }
        Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(canonical_json)
                .collect::<Vec<_>>()
                .join(",")
        ),
        _ => serde_json::to_string(value).unwrap_or_default(),
    }
}

fn short_sha256_hex(bytes: &[u8], byte_len: usize) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(byte_len.saturating_mul(2));
    for byte in digest.iter().take(byte_len) {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn drop_payload_field(payload: &mut Value, key: &str) -> bool {
    payload
        .as_object_mut()
        .and_then(|object| object.remove(key))
        .is_some()
}

fn set_payload_input_items(payload: &mut Value, transcript: &ReplayTranscript) -> bool {
    if !transcript.has_input {
        return false;
    }
    if let Some(object) = payload.as_object_mut() {
        object.insert(
            "input".to_string(),
            Value::Array(
                transcript
                    .items
                    .iter()
                    .map(|item| (**item).clone())
                    .collect(),
            ),
        );
        true
    } else {
        false
    }
}

pub(crate) fn expand_previous_response_for_token_count(
    body: &mut Value,
    response_reader: &dyn ResponseHistoryReader,
) {
    let Some(prev_id) = optional_string_field(body, "previous_response_id").map(str::to_string)
    else {
        return;
    };
    let base_transcript = materialize_l2_transcript(response_reader, &prev_id);
    if !base_transcript.has_input {
        return;
    }
    let current_shape = ParsedInputShape::from_value(body.get("input"));
    let merged = merge_transcript(
        &base_transcript,
        &current_shape.items,
        current_shape.input_present,
        true,
    );
    if merged.has_input {
        drop_payload_field(body, "previous_response_id");
        set_payload_input_items(body, &merged);
    }
}

pub(crate) fn try_http_responses_semantic_recovery(
    body: &mut Value,
    error_kind: UpstreamErrorKind,
    response_reader: Option<&dyn ResponseHistoryReader>,
) -> bool {
    match error_kind {
        UpstreamErrorKind::PreviousResponseNotFound => {
            let Some(prev_id) =
                optional_string_field(body, "previous_response_id").map(str::to_string)
            else {
                return false;
            };
            let Some(reader) = response_reader else {
                return false;
            };
            let current_shape = ParsedInputShape::from_value(body.get("input"));
            if current_shape.flags.has_item_reference {
                return false;
            }
            let base_transcript = materialize_l2_transcript(reader, &prev_id);
            if !base_transcript.has_input {
                return false;
            }
            let merged = merge_transcript(
                &base_transcript,
                &current_shape.items,
                current_shape.input_present,
                true,
            );
            if !merged.has_input {
                return false;
            }
            let merged_flags = InputShapeFlags::scan_shared_items(&merged.items);
            let has_tool_output =
                current_shape.flags.has_tool_output() || merged_flags.has_tool_output();
            if has_tool_output
                && (merged.items.is_empty() || merged_flags.has_unpaired_tool_output())
            {
                return false;
            }
            drop_payload_field(body, "previous_response_id");
            set_payload_input_items(body, &merged);
            true
        }
        UpstreamErrorKind::InvalidEncryptedContent => {
            let prev_id = optional_string_field(body, "previous_response_id").map(str::to_string);
            let mut candidate = body.clone();
            let mut changed = false;
            if let Some(prev_id) = prev_id.as_deref()
                && let Some(reader) = response_reader
            {
                let current_shape = ParsedInputShape::from_value(candidate.get("input"));
                let base_transcript = materialize_l2_transcript(reader, prev_id);
                let merged = merge_transcript(
                    &base_transcript,
                    &current_shape.items,
                    current_shape.input_present,
                    true,
                );
                let merged_flags = InputShapeFlags::scan_shared_items(&merged.items);
                let has_tool_output =
                    current_shape.flags.has_tool_output() || merged_flags.has_tool_output();
                let reconstructable = !current_shape.flags.has_item_reference
                    && base_transcript.has_input
                    && merged.has_input
                    && (!has_tool_output
                        || (!merged.items.is_empty() && !merged_flags.has_unpaired_tool_output()));
                if reconstructable {
                    changed |= drop_payload_field(&mut candidate, "previous_response_id");
                    changed |= set_payload_input_items(&mut candidate, &merged);
                }
            }
            changed |= remove_encrypted_content_from_value(&mut candidate);
            changed |= remove_empty_encrypted_only_items_from_value(&mut candidate);
            let _ = remove_encrypted_content_includes(&mut candidate);
            if !changed {
                return false;
            }
            *body = candidate;
            true
        }
        UpstreamErrorKind::RateLimited
        | UpstreamErrorKind::Transient
        | UpstreamErrorKind::Fatal => false,
    }
}

fn materialize_l2_transcript(
    response_reader: &dyn ResponseHistoryReader,
    previous_response_id: &str,
) -> ReplayTranscript {
    let Some(record) = response_reader.get_shared(previous_response_id) else {
        return ReplayTranscript::default();
    };
    let mut visited = BTreeSet::new();
    let mut chain = Vec::new();
    collect_l2_previous_response_chain(response_reader, record, &mut visited, &mut chain);
    materialize_transcript_from_chain(&chain)
}

fn collect_l2_previous_response_chain(
    response_reader: &dyn ResponseHistoryReader,
    record: Arc<StoredResponse>,
    visited: &mut BTreeSet<String>,
    chain: &mut Vec<Arc<StoredResponse>>,
) {
    if !visited.insert(record.id.clone()) {
        return;
    }
    if let Some(parent_id) = optional_string_field(&record.request_body, "previous_response_id")
        && let Some(parent) = response_reader.get_shared(parent_id)
    {
        collect_l2_previous_response_chain(response_reader, parent, visited, chain);
    }
    chain.push(record);
}

fn remove_encrypted_content_from_value(value: &mut Value) -> bool {
    let mut changed = false;
    match value {
        Value::Object(object) => {
            if let Some(item_type) = object.get("type").and_then(Value::as_str).map(str::trim) {
                use primerouter_core::responses_websocket::ToolCallKind;
                match ResponsesItemKind::parse(item_type) {
                    ResponsesItemKind::Reasoning => {
                        if object.remove("encrypted_content").is_some() {
                            object.remove("id");
                            changed = true;
                        }
                    }
                    ResponsesItemKind::ToolCall(ToolCallKind::FunctionCall) => {
                        if object.remove("encrypted_content").is_some() {
                            changed = true;
                        }
                        if object.remove("encrypted_function_args").is_some() {
                            changed = true;
                        }
                    }
                    ResponsesItemKind::Message
                    | ResponsesItemKind::ToolCall(
                        ToolCallKind::CustomToolCall | ToolCallKind::ToolSearchCall,
                    ) => {
                        if object.remove("encrypted_content").is_some() {
                            changed = true;
                        }
                    }
                    _ => match item_type {
                        "compaction" | "context_compaction" => {
                            let is_capsule = object
                                .get("encrypted_content")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .is_some_and(|enc| {
                                    enc.starts_with("prc_") || enc.starts_with("prc1:")
                                });
                            if !is_capsule && object.remove("encrypted_content").is_some() {
                                object.remove("id");
                                changed = true;
                            }
                        }
                        "web_search_call" | "image_generation_call" => {
                            if object.remove("encrypted_content").is_some() {
                                changed = true;
                            }
                        }
                        _ => {}
                    },
                }
            }
            for child in object.values_mut() {
                changed |= remove_encrypted_content_from_value(child);
            }
        }
        Value::Array(items) => {
            for item in items {
                changed |= remove_encrypted_content_from_value(item);
            }
        }
        _ => {}
    }
    changed
}

fn remove_empty_encrypted_only_items_from_value(value: &mut Value) -> bool {
    let mut changed = false;
    match value {
        Value::Object(object) => {
            for child in object.values_mut() {
                changed |= remove_empty_encrypted_only_items_from_value(child);
            }
        }
        Value::Array(items) => {
            let before = items.len();
            items.retain(|item| !is_empty_encrypted_only_item(item));
            changed |= before != items.len();
            for item in items {
                changed |= remove_empty_encrypted_only_items_from_value(item);
            }
        }
        _ => {}
    }
    changed
}

fn is_empty_encrypted_only_item(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let Some(item_type) = object.get("type").and_then(Value::as_str).map(str::trim) else {
        return false;
    };
    if ResponsesItemKind::parse(item_type) != ResponsesItemKind::Reasoning
        && !matches!(item_type, "compaction" | "context_compaction")
    {
        return false;
    }
    object.iter().all(|(key, val)| {
        matches!(key.as_str(), "type" | "id" | "status")
            || val.as_str().map(str::trim).is_some_and(str::is_empty)
            || val.as_array().is_some_and(Vec::is_empty)
            || val.as_object().is_some_and(serde_json::Map::is_empty)
            || val.is_null()
    })
}

fn remove_encrypted_content_includes(payload: &mut Value) -> bool {
    let Some(include) = payload.get_mut("include").and_then(Value::as_array_mut) else {
        return false;
    };
    let before = include.len();
    include.retain(|item| {
        item.as_str().is_none_or(|val| {
            !matches!(
                val.trim(),
                "reasoning.encrypted_content" | "output.encrypted_content"
            )
        })
    });
    before != include.len()
}
