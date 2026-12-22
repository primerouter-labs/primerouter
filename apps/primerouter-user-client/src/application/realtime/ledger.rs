use super::history::ResolvedBaseHistory;
use super::ingress::{HandshakeContext, UpstreamWsEvent, optional_string_field, take_normalized_input_items};
use crate::application::provider_api::unix_now;
use crate::domain::realtime::PrewarmMode;
use crate::domain::response_store::{
    StoredResponse, output_text_from_items,
};
use crate::ports::response_store::{ResponseHistoryReader, ResponseHistoryStore};
use primerouter_core::responses_websocket::{
    MessageRole, ResponsesItemKind, ResponsesItemStatus, ResponsesServerEventKind, RollbackReason,
    TerminalOutcome,
};
use serde_json::{Map, Number, Value};
use std::collections::VecDeque;
use std::sync::Arc;

#[derive(Debug, Clone, Default)]
pub(crate) struct ReplayTranscript {
    pub(crate) items: Vec<Arc<Value>>,
    pub(crate) has_input: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct CommittedTurnRecord {
    pub(crate) stored: Arc<StoredResponse>,
}

impl CommittedTurnRecord {
    pub(crate) fn response_id(&self) -> &str {
        &self.stored.id
    }

    pub(crate) fn cache_session_key(&self) -> Option<&str> {
        self.stored.cache_session_key.as_deref()
    }

    pub(crate) fn platform_request_id(&self) -> Option<&str> {
        self.stored.platform_request_id.as_deref()
    }

    pub(crate) fn stored_arc(&self) -> Arc<StoredResponse> {
        Arc::clone(&self.stored)
    }

    pub(crate) fn contains_output_item(&self, item_id: &str) -> bool {
        self.stored.contains_output_item(item_id)
    }

    pub(crate) fn reasoning_content_for_item(&self, item_id: &str) -> Option<String> {
        self.stored.reasoning_content_for_item(item_id)
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CommittedHistory {
    /// Response ID of the most recently committed turn. NEVER mutated mid-turn.
    pub(crate) last_response_id: Option<String>,
    /// Canonical non-input comparable payload of the last committed turn (transport metadata
    /// stripped + float-normalized for `store: false` incremental compatibility checks).
    pub(crate) last_non_input_comparable: Option<Value>,
    /// Cumulative transcript through `last_response_id`, stored once with `Arc<Value>` items
    /// and extended in-place O(delta) per turn.
    pub(crate) transcript: ReplayTranscript,
    /// In-connection committed turn index keyed by `response_id` (L1 lookup, shared with L2).
    pub(crate) turns_by_id: VecDeque<CommittedTurnRecord>,
}

impl CommittedHistory {
    pub(crate) fn find_turn(&self, response_id: &str) -> Option<&CommittedTurnRecord> {
        let id = response_id.trim();
        if id.is_empty() {
            return None;
        }
        self.turns_by_id
            .iter()
            .rev()
            .find(|record| record.response_id() == id)
    }

    fn insert_turn(&mut self, record: CommittedTurnRecord) {
        self.turns_by_id
            .retain(|existing| existing.response_id() != record.response_id());
        self.turns_by_id.push_back(record);
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ConnectionDefaultsSnapshot {
    pub(crate) connection_model: Option<String>,
    pub(crate) active_relay_model: Option<String>,
    pub(crate) session_tools: Option<Vec<Value>>,
    pub(crate) cache_session_key: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingTurn {
    /// Immutable canonical `response.create` payload for persistence (`"type": "response.create"`).
    pub(crate) canonical_request: Value,
    /// Current wire payload (mutable ONLY by pre-output recovery rewrites).
    pub(crate) wire_payload: Value,
    /// Pre-turn base history resolved once by `HistoryResolver`.
    pub(crate) base_history: ResolvedBaseHistory,
    /// Exact pre-turn connection defaults snapshot for lossless `rollback()`.
    pub(crate) pre_turn_defaults: ConnectionDefaultsSnapshot,
    pub(crate) prewarm_mode: PrewarmMode,
    pub(crate) store_disabled: bool,
    pub(crate) requires_strict_affinity: bool,
    // --- Staged streaming observations (discarded on rollback) ---
    pub(crate) staged_response_id: Option<String>,
    pub(crate) done_output_items: Vec<Value>,
    pub(crate) terminal_response: Option<Value>,
    pub(crate) streamed_output_text: String,
}

impl PendingTurn {
    pub(crate) fn clear_staged_observations(&mut self) {
        self.staged_response_id = None;
        self.done_output_items.clear();
        self.terminal_response = None;
        self.streamed_output_text.clear();
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TurnLedger {
    committed: CommittedHistory,
    pending: Option<PendingTurn>,
    connection_model: Option<String>,
    active_relay_model: Option<String>,
    session_tools: Option<Vec<Value>>,
    cache_session_key: Option<String>,
    /// Connection/session routing token (`x-codex-turn-state`), updated separately from turn commit.
    turn_state_session_key: Option<String>,
    turn_state: Option<String>,
}

impl TurnLedger {
    pub(crate) fn new(handshake: &HandshakeContext) -> Self {
        Self {
            committed: CommittedHistory::default(),
            pending: None,
            connection_model: handshake
                .query_model
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string),
            active_relay_model: None,
            session_tools: None,
            cache_session_key: None,
            turn_state_session_key: None,
            turn_state: handshake
                .initial_turn_state
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string),
        }
    }

    pub(crate) fn committed(&self) -> &CommittedHistory {
        &self.committed
    }

    pub(crate) fn pending(&self) -> Option<&PendingTurn> {
        self.pending.as_ref()
    }

    pub(crate) fn pending_mut(&mut self) -> Option<&mut PendingTurn> {
        self.pending.as_mut()
    }

    pub(crate) fn defaults_snapshot(&self) -> ConnectionDefaultsSnapshot {
        ConnectionDefaultsSnapshot {
            connection_model: self.connection_model.clone(),
            active_relay_model: self.active_relay_model.clone(),
            session_tools: self.session_tools.clone(),
            cache_session_key: self.cache_session_key.clone(),
        }
    }

    pub(crate) fn connection_model(&self) -> Option<&str> {
        self.connection_model.as_deref()
    }

    pub(crate) fn begin_turn(
        &mut self,
        staged: PendingTurn,
        next_defaults: ConnectionDefaultsSnapshot,
    ) {
        debug_assert!(
            self.pending.is_none(),
            "TurnLedger::begin_turn called while another turn is already pending"
        );
        self.pending = Some(staged);
        self.connection_model = next_defaults.connection_model;
        self.active_relay_model = next_defaults.active_relay_model;
        self.session_tools = next_defaults.session_tools;
        self.cache_session_key = next_defaults.cache_session_key;
    }

    pub(crate) fn observe_event(&mut self, event: &UpstreamWsEvent) {
        let Some(pending) = self.pending.as_mut() else {
            return;
        };
        if let Some(response_id) = event
            .response_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            pending.staged_response_id = Some(response_id.to_string());
        }
        match event.kind {
            ResponsesServerEventKind::OutputItemDone => {
                if let Some(item) = event.done_item.as_ref() {
                    upsert_done_output_item(&mut pending.done_output_items, item.clone());
                }
            }
            ResponsesServerEventKind::OutputTextDelta => {
                if let Some(delta) = event.text_delta.as_deref() {
                    pending.streamed_output_text.push_str(delta);
                }
            }
            ResponsesServerEventKind::Terminal(terminal) => {
                if matches!(terminal.outcome(), TerminalOutcome::Completed(_))
                    && let Some(snapshot) = event.response_snapshot.as_ref()
                {
                    pending.terminal_response = Some(snapshot.clone());
                }
            }
            // Explicitly ignore OutputItemAdded and all non-authoritative events.
            _ => {}
        }
    }

    /// Commit staged observations into `CommittedHistory` and persist once to `response_store`.
    /// Must ONLY be called on `TerminalOutcome::Completed(_)` (or clean HTTP SSE `[DONE]` with
    /// typed events > 0).
    pub(crate) fn commit(
        &mut self,
        platform_request_id: Option<&str>,
        response_store: &mut dyn ResponseHistoryStore,
    ) -> Option<String> {
        let mut pending = self.pending.take()?;

        let response_id = pending
            .terminal_response
            .as_ref()
            .and_then(|resp| optional_string_field(resp, "id"))
            .or(pending.staged_response_id.as_deref())
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string);

        let raw_output = pending
            .terminal_response
            .as_ref()
            .and_then(|resp| resp.get("output"))
            .and_then(Value::as_array)
            .filter(|items| !items.is_empty())
            .cloned()
            .unwrap_or(pending.done_output_items);

        let retained_outputs = filter_retained_replay_outputs(&raw_output);

        let wire_has_prev_id =
            optional_string_field(&pending.wire_payload, "previous_response_id").is_some();
        let last_non_input_comparable = non_input_comparable(&pending.wire_payload);
        let (wire_items, wire_input_present) =
            take_normalized_input_items(&mut pending.wire_payload);

        if wire_has_prev_id && !pending.base_history.transcript.has_input {
            self.committed.transcript = ReplayTranscript::default();
        } else if pending.base_history.is_in_connection_latest
            && wire_has_prev_id
            && self.committed.transcript.has_input
        {
            // Extend the single latest transcript in-place O(delta) without cloning prior items.
            drop(pending.base_history.transcript);
            extend_transcript_in_place(
                &mut self.committed.transcript,
                wire_items,
                wire_input_present,
            );
            if !retained_outputs.is_empty() {
                self.committed.transcript.has_input = true;
                self.committed
                    .transcript
                    .items
                    .extend(retained_outputs.into_iter().map(Arc::new));
            }
        } else {
            let mut merged = merge_transcript_owned(
                pending.base_history.transcript,
                wire_items,
                wire_input_present,
                wire_has_prev_id,
            );
            if !retained_outputs.is_empty() {
                merged.has_input = true;
                merged
                    .items
                    .extend(retained_outputs.into_iter().map(Arc::new));
            }
            self.committed.transcript = merged;
        }

        let model = pending
            .terminal_response
            .as_ref()
            .and_then(|resp| optional_string_field(resp, "model"))
            .or(self.active_relay_model.as_deref())
            .or(self.connection_model.as_deref())
            .unwrap_or("")
            .to_string();

        let created_at = pending
            .terminal_response
            .as_ref()
            .and_then(|resp| {
                resp.get("created_at")
                    .or_else(|| resp.get("created"))
                    .and_then(Value::as_u64)
            })
            .unwrap_or_else(unix_now);

        let output_text = pending
            .terminal_response
            .as_ref()
            .and_then(|resp| resp.get("output_text"))
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
            .or_else(|| {
                (!pending.streamed_output_text.is_empty()).then_some(pending.streamed_output_text)
            })
            .unwrap_or_else(|| output_text_from_items(&raw_output));

        let platform_request_id = platform_request_id
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);

        self.committed.last_response_id = response_id.clone();
        self.committed.last_non_input_comparable = last_non_input_comparable;

        if let Some(ref id) = response_id {
            let stored = Arc::new(StoredResponse {
                platform_request_id: platform_request_id.clone(),
                id: id.clone(),
                model,
                created_at,
                cache_session_key: self.cache_session_key.clone(),
                request_body: pending.canonical_request,
                output_text,
                output: raw_output,
            });
            self.committed.insert_turn(CommittedTurnRecord {
                stored: Arc::clone(&stored),
            });

            response_store.insert_shared(stored);
            if let Some(cache_session_key) = self
                .cache_session_key
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                response_store.bind_response_session(
                    id,
                    cache_session_key,
                    platform_request_id.as_deref(),
                    unix_now(),
                );
            }
        }

        response_id
    }

    /// Discard staged observations and restore exact pre-turn connection defaults.
    /// Leaves `self.committed` and `response_store` completely untouched.
    pub(crate) fn rollback(&mut self, reason: RollbackReason) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        tracing::debug!(?reason, "rolling back pending responses websocket turn");
        self.connection_model = pending.pre_turn_defaults.connection_model;
        self.active_relay_model = pending.pre_turn_defaults.active_relay_model;
        self.session_tools = pending.pre_turn_defaults.session_tools;
        self.cache_session_key = pending.pre_turn_defaults.cache_session_key;
    }

    /// Resolve `x-codex-turn-state` for the given `session_key` without leaking across sessions.
    pub(crate) fn resolve_session_turn_state(
        &mut self,
        session_key: Option<&str>,
        response_store: &dyn ResponseHistoryReader,
    ) -> Option<String> {
        let Some(session_key) = session_key.map(str::trim).filter(|value| !value.is_empty()) else {
            if self.turn_state_session_key.is_some() {
                self.turn_state_session_key = None;
                self.turn_state = None;
            }
            return self.turn_state.clone();
        };

        if self.turn_state_session_key.as_deref() == Some(session_key) {
            return self.turn_state.clone();
        }

        let stored = response_store.get_session_turn_state(session_key);
        if self.turn_state_session_key.is_none() && stored.is_none() {
            // Preserve handshake `x-codex-turn-state` for the initial session when not yet stored.
            self.turn_state_session_key = Some(session_key.to_string());
        } else {
            self.turn_state_session_key = Some(session_key.to_string());
            self.turn_state = stored;
        }
        self.turn_state.clone()
    }

    /// Update independent session-level routing metadata (`x-codex-turn-state`) and persist.
    pub(crate) fn record_session_turn_state(
        &mut self,
        session_key: Option<&str>,
        turn_state: &str,
        response_store: &mut dyn ResponseHistoryStore,
    ) {
        let turn_state = turn_state.trim();
        if turn_state.is_empty() {
            return;
        }
        let effective_key = session_key
            .or(self.cache_session_key.as_deref())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        self.turn_state_session_key = effective_key.clone();
        self.turn_state = Some(turn_state.to_string());
        if let Some(key) = effective_key.as_deref() {
            response_store.bind_session_turn_state(key, turn_state, unix_now());
        }
    }
}

pub(crate) fn filter_retained_replay_outputs(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .filter(|item| {
            let Some(item_kind) = item
                .get("type")
                .and_then(Value::as_str)
                .map(ResponsesItemKind::parse)
            else {
                return false;
            };
            let encrypted_content = item.get("encrypted_content").and_then(Value::as_str);
            let role = item
                .get("role")
                .and_then(Value::as_str)
                .map(MessageRole::parse);
            let status = item
                .get("status")
                .and_then(Value::as_str)
                .map(ResponsesItemStatus::parse);
            let has_content = item
                .get("content")
                .is_some_and(message_content_is_non_empty);
            item_kind.should_retain_in_replay(encrypted_content, role, status, has_content, true)
        })
        .cloned()
        .collect()
}

pub(crate) fn extend_transcript_in_place(
    base: &mut ReplayTranscript,
    current_items: Vec<Value>,
    current_present: bool,
) {
    if !current_present || current_items.is_empty() {
        return;
    }
    if items_have_prefix(&current_items, &base.items) {
        let prefix_len = base.items.len();
        base.items
            .extend(current_items.into_iter().skip(prefix_len).map(Arc::new));
        base.has_input = true;
        return;
    }
    base.items.extend(current_items.into_iter().map(Arc::new));
    base.has_input = true;
}

pub(crate) fn merge_transcript_owned(
    mut base: ReplayTranscript,
    current_items: Vec<Value>,
    current_present: bool,
    has_previous_response_id: bool,
) -> ReplayTranscript {
    if !has_previous_response_id || !base.has_input {
        return ReplayTranscript {
            items: current_items.into_iter().map(Arc::new).collect(),
            has_input: current_present,
        };
    }
    extend_transcript_in_place(&mut base, current_items, current_present);
    base
}

pub(crate) fn merge_transcript(
    base: &ReplayTranscript,
    current_items: &[Value],
    current_present: bool,
    has_previous_response_id: bool,
) -> ReplayTranscript {
    if !has_previous_response_id || !base.has_input {
        return ReplayTranscript {
            items: current_items.iter().cloned().map(Arc::new).collect(),
            has_input: current_present,
        };
    }
    if !current_present || current_items.is_empty() {
        return base.clone();
    }
    if items_have_prefix(current_items, &base.items) {
        let mut items = base.items.clone();
        items.extend(
            current_items[base.items.len()..]
                .iter()
                .cloned()
                .map(Arc::new),
        );
        return ReplayTranscript {
            items,
            has_input: true,
        };
    }
    let mut items = base.items.clone();
    items.extend(current_items.iter().cloned().map(Arc::new));
    ReplayTranscript {
        items,
        has_input: true,
    }
}

pub(crate) fn non_input_comparable(payload: &Value) -> Option<Value> {
    let mut value = payload.clone();
    let object = value.as_object_mut()?;
    object.remove("input");
    object.remove("previous_response_id");
    strip_transport_only_compare_fields(object);
    Some(json_value_for_compare(&value))
}

fn strip_transport_only_compare_fields(object: &mut Map<String, Value>) {
    // Per-turn transport metadata and mode flags change even when the conversation
    // prefix and session configuration are unchanged.
    object.remove("client_metadata");
    object.remove("generate");
    object.remove("stream_options");
}

fn items_have_prefix(items: &[Value], prefix: &[Arc<Value>]) -> bool {
    if prefix.is_empty() {
        return true;
    }
    items.len() >= prefix.len()
        && prefix
            .iter()
            .zip(items.iter())
            .all(|(left, right)| json_values_equal_normalized(left.as_ref(), right))
}

fn json_values_equal_normalized(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Number(a), Value::Number(b)) => {
            match (
                a.as_f64().and_then(Number::from_f64),
                b.as_f64().and_then(Number::from_f64),
            ) {
                (Some(na), Some(nb)) => na == nb,
                _ => a == b,
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|(x, y)| json_values_equal_normalized(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, v)| b.get(k).is_some_and(|rv| json_values_equal_normalized(v, rv)))
        }
        _ => false,
    }
}

fn json_value_for_compare(value: &Value) -> Value {
    // Normalize JSON numbers before comparing replay payloads so integral and floating-point
    // representations match consistently during `previous_response_id` checks.
    match value {
        Value::Array(items) => Value::Array(items.iter().map(json_value_for_compare).collect()),
        Value::Object(object) => Value::Object(
            object
                .iter()
                .map(|(key, val)| (key.clone(), json_value_for_compare(val)))
                .collect(),
        ),
        Value::Number(number) => number
            .as_f64()
            .and_then(Number::from_f64)
            .map(Value::Number)
            .unwrap_or_else(|| Value::Number(number.clone())),
        _ => value.clone(),
    }
}

fn done_item_dedup_key(value: &Value) -> Option<&str> {
    optional_string_field(value, "id").or_else(|| optional_string_field(value, "call_id"))
}

fn upsert_done_output_item(items: &mut Vec<Value>, item: Value) {
    if let Some(key) = done_item_dedup_key(&item)
        && let Some(existing) = items
            .iter_mut()
            .find(|existing| done_item_dedup_key(existing) == Some(key))
    {
        *existing = item;
        return;
    }
    items.push(item);
}

fn message_content_is_non_empty(content: &Value) -> bool {
    match content {
        Value::String(text) => !text.trim().is_empty(),
        Value::Array(parts) => parts.iter().any(|part| match part {
            Value::String(text) => !text.trim().is_empty(),
            Value::Object(object) => {
                object
                    .get("text")
                    .and_then(Value::as_str)
                    .is_some_and(|text| !text.trim().is_empty())
                    || object
                        .get("refusal")
                        .and_then(Value::as_str)
                        .is_some_and(|text| !text.trim().is_empty())
                    || object.keys().any(|key| {
                        !matches!(
                            key.as_str(),
                            "type" | "text" | "refusal" | "annotations" | "logprobs"
                        )
                    })
            }
            _ => false,
        }),
        _ => false,
    }
}
