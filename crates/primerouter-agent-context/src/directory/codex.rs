use primerouter_compat_contract::agent::CodexThreadContext;
use serde_json::Value;
use std::collections::BTreeMap;

fn identity(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()
        && value.len() <= 200
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':')))
    .then_some(value)
}

fn consistent(values: impl IntoIterator<Item = Option<String>>) -> Option<Option<String>> {
    let mut found = None;
    for value in values.into_iter().flatten() {
        let value = identity(&value)?.to_string();
        if found.as_ref().is_some_and(|old| old != &value) {
            return None;
        }
        found = Some(value);
    }
    Some(found)
}

pub trait CodexThreadAlgorithms {
    fn from_request(headers: &BTreeMap<String, String>, body: &Value) -> Option<Self>
    where
        Self: Sized;
}

impl CodexThreadAlgorithms for CodexThreadContext {
    fn from_request(headers: &BTreeMap<String, String>, body: &Value) -> Option<Self> {
        let body = body
            .get("response")
            .filter(|body| body.is_object())
            .unwrap_or(body);
        let header = |name: &str| {
            headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let metadata = &body["client_metadata"];
        let field = |name: &str| metadata[name].as_str().map(str::to_string);
        let body_turn = field("x-codex-turn-metadata")
            .map(|raw| serde_json::from_str::<Value>(&raw))
            .transpose()
            .ok()?;
        let header_turn = header("x-codex-turn-metadata")
            .map(|raw| serde_json::from_str::<Value>(&raw))
            .transpose()
            .ok()?;
        let turns = [body_turn.as_ref(), header_turn.as_ref()];
        let turn_field = |name: &str| {
            turns
                .iter()
                .map(|turn| {
                    turn.and_then(|turn| turn[name].as_str())
                        .map(str::to_string)
                })
                .collect::<Vec<_>>()
        };
        let thread_id = consistent(
            [header("thread-id"), field("thread_id")]
                .into_iter()
                .chain(turn_field("thread_id")),
        )??;
        let subagent = consistent(
            [header("x-openai-subagent"), field("x-openai-subagent")]
                .into_iter()
                .chain(turn_field("subagent_kind")),
        )?;
        let reviewer = header("x-codex-guardian");
        let guardian = body["model"] == "codex-auto-review"
            && subagent.as_deref() == Some("guardian")
            && reviewer.as_deref().is_none_or(|value| value == "reviewer");
        let parent_thread_id = consistent(
            [
                header("x-codex-parent-thread-id"),
                field("x-codex-parent-thread-id"),
            ]
            .into_iter()
            .chain(turn_field("parent_thread_id")),
        )?;
        if guardian && (parent_thread_id.is_none() || parent_thread_id.as_ref() == Some(&thread_id))
        {
            return None;
        }
        if !guardian && (reviewer.is_some() || subagent.as_deref() == Some("guardian")) {
            return None;
        }
        // A persistent WebSocket's handshake can describe a previous turn.
        let body_turn_id = consistent([
            field("turn_id")
                .as_deref()
                .and_then(identity)
                .map(str::to_string),
            body_turn
                .as_ref()
                .and_then(|turn| turn["turn_id"].as_str())
                .and_then(identity)
                .map(str::to_string),
        ])?;
        let header_turn_id = header_turn
            .as_ref()
            .and_then(|turn| turn["turn_id"].as_str())
            .and_then(identity)
            .map(str::to_string);
        let current_turn_id = body_turn_id.clone().or_else(|| header_turn_id.clone());
        let clock = |turn: &Value| {
            turn["turn_started_at_unix_ms"]
                .as_u64()
                .filter(|clock| *clock <= i64::MAX as u64)
        };
        let current_clock = body_turn.as_ref().and_then(clock).or_else(|| {
            (body_turn_id.is_none() || body_turn_id == header_turn_id)
                .then(|| header_turn.as_ref().and_then(clock))
                .flatten()
        });
        Some(Self {
            thread_id,
            turn_id: current_turn_id,
            turn_started_at_unix_ms: current_clock,
            parent_thread_id: parent_thread_id.filter(|_| guardian),
            parent_turn_id: consistent(
                [field("parent_turn_id")]
                    .into_iter()
                    .chain(turn_field("parent_turn_id")),
            )?,
            root_turn_id: consistent(
                [field("root_turn_id")]
                    .into_iter()
                    .chain(turn_field("root_turn_id")),
            )?,
            guardian,
            warmup: guardian && body["generate"] == false,
            parent_request_id: None,
            parent_response_id: if guardian {
                consistent([field("parent_response_id")])?
            } else {
                None
            },
        })
    }
}
