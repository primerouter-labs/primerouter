use crate::application::provider_api::ProviderApiRequest;
use crate::domain::response_store::StoredResponse;
use crate::ports::response_store::ResponseHistoryReader;
use primerouter_core::responses_websocket::ResponsesItemKind;
use std::collections::BTreeMap;

#[derive(Debug, Default)]
pub(crate) struct ResponseHistorySnapshot {
    records: Vec<StoredResponse>,
    response_sessions: Vec<(String, String)>,
    session_turn_states: Vec<(String, String)>,
    reasoning_items: Vec<(String, String)>,
    response_requests: Vec<(String, String)>,
}

impl ResponseHistorySnapshot {
    pub(crate) fn request_references_history(request: &ProviderApiRequest<'_>) -> bool {
        let Some(body) = request.json_body.as_ref() else {
            return false;
        };
        if !request_previous_response_ids(request).is_empty() {
            return true;
        }
        if body
            .get("input")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .any(|item| {
                item.get("type")
                    .and_then(serde_json::Value::as_str)
                    .map(ResponsesItemKind::parse)
                    == Some(ResponsesItemKind::ItemReference)
                    && item
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .is_some_and(|id| !id.is_empty())
            })
        {
            return true;
        }
        !request_reasoning_item_ids(request).is_empty()
    }

    pub(crate) fn capture_for_request(
        request: &ProviderApiRequest<'_>,
        response_store: &dyn ResponseHistoryReader,
    ) -> Self {
        let mut snapshot = Self::default();
        if let Some(body) = request.json_body.as_ref() {
            for record in crate::application::provider_api::completion_response_history_items(
                body,
                Some(&request.headers),
                Some(response_store),
            ) {
                snapshot.push_record(record);
            }
        }
        for response_id in request_previous_response_ids(request) {
            if let Some(request_id) = response_store.platform_request_id_for_response(&response_id)
            {
                snapshot
                    .response_requests
                    .push((response_id.clone(), request_id));
            }
            if let Some(record) = response_store.get(&response_id) {
                snapshot.push_record(record);
            } else if let Some(cache_session_key) =
                response_store.cache_session_key_for_response(&response_id)
            {
                snapshot.push_response_session(response_id, cache_session_key);
            }
        }
        for session_key in request_session_keys(request) {
            if let Some(turn_state) = response_store.get_session_turn_state(&session_key) {
                snapshot.push_session_turn_state(session_key, turn_state);
            }
        }
        for item_id in request_reasoning_item_ids(request) {
            if let Some(content) = response_store.reasoning_content_for_item(&item_id) {
                snapshot.reasoning_items.push((item_id, content));
            }
        }
        snapshot
    }

    fn push_record(&mut self, record: StoredResponse) {
        if self.records.iter().any(|existing| existing.id == record.id) {
            return;
        }
        self.records.push(record);
    }

    fn push_response_session(&mut self, response_id: String, cache_session_key: String) {
        if self
            .response_sessions
            .iter()
            .any(|(existing, _)| existing == &response_id)
        {
            return;
        }
        self.response_sessions
            .push((response_id, cache_session_key));
    }

    fn push_session_turn_state(&mut self, key: String, turn_state: String) {
        if self
            .session_turn_states
            .iter()
            .any(|(existing, _)| existing == &key)
        {
            return;
        }
        self.session_turn_states.push((key, turn_state));
    }
}

impl ResponseHistoryReader for ResponseHistorySnapshot {
    fn platform_request_id_for_response(&self, id: &str) -> Option<String> {
        self.response_requests
            .iter()
            .find(|(response, _)| response == id)
            .map(|(_, request)| request.clone())
    }
    fn get(&self, id: &str) -> Option<StoredResponse> {
        let id = id.trim();
        self.records.iter().find(|record| record.id == id).cloned()
    }

    fn response_for_item(&self, item_id: &str) -> Option<StoredResponse> {
        let mut records = self
            .records
            .iter()
            .filter(|record| record.contains_output_item(item_id));
        let record = records.next()?;
        records.next().is_none().then(|| record.clone())
    }

    fn cache_session_key_for_response(&self, response_id: &str) -> Option<String> {
        let response_id = response_id.trim();
        self.records
            .iter()
            .find(|record| record.id == response_id)
            .map(StoredResponse::cache_session_key)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .or_else(|| {
                self.response_sessions
                    .iter()
                    .find(|(id, _)| id == response_id)
                    .map(|(_, cache_session_key)| cache_session_key.as_str())
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
            })
            .map(str::to_string)
    }

    fn get_session_turn_state(&self, key: &str) -> Option<String> {
        let key = key.trim();
        self.session_turn_states
            .iter()
            .find(|(existing, _)| existing == key)
            .map(|(_, state)| state.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    }

    fn reasoning_content_for_item(&self, item_id: &str) -> Option<String> {
        let item_id = item_id.trim();
        self.reasoning_items
            .iter()
            .find(|(existing, _)| existing == item_id)
            .map(|(_, content)| content.clone())
    }
}

fn request_reasoning_item_ids(request: &ProviderApiRequest<'_>) -> Vec<String> {
    let mut ids = Vec::new();
    if let Some(value) = request.json_body.as_ref() {
        collect_reasoning_item_ids(value, &mut ids);
    }
    ids
}

pub(crate) fn reasoning_content_by_id(
    value: &serde_json::Value,
    response_reader: Option<&dyn ResponseHistoryReader>,
) -> BTreeMap<String, String> {
    let Some(response_reader) = response_reader else {
        return BTreeMap::new();
    };
    let mut ids = Vec::new();
    collect_reasoning_item_ids(value, &mut ids);
    ids.into_iter()
        .filter_map(|id| {
            response_reader
                .reasoning_content_for_item(&id)
                .map(|content| (id, content))
        })
        .collect()
}

pub(crate) fn collect_reasoning_item_ids(value: &serde_json::Value, ids: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(object) => {
            if object
                .get("type")
                .and_then(serde_json::Value::as_str)
                .map(ResponsesItemKind::parse)
                == Some(ResponsesItemKind::Reasoning)
                && object
                    .get("encrypted_content")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|content| !content.trim().is_empty())
                && object
                    .get("summary")
                    .and_then(serde_json::Value::as_array)
                    .is_none_or(|parts| {
                        parts.iter().all(|part| {
                            part.get("text")
                                .and_then(serde_json::Value::as_str)
                                .is_none_or(|text| text.trim().is_empty())
                        })
                    })
                && let Some(id) = object
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                && !ids.iter().any(|existing| existing == id)
            {
                ids.push(id.to_string());
            }
            for child in object.values() {
                collect_reasoning_item_ids(child, ids);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_reasoning_item_ids(item, ids);
            }
        }
        _ => {}
    }
}

fn request_previous_response_ids(request: &ProviderApiRequest<'_>) -> Vec<String> {
    let mut ids = Vec::new();
    if let Some(value) = request.json_body.as_ref() {
        collect_string_field_values(value, "previous_response_id", &mut ids);
        if request
            .agent_context
            .codex_thread
            .as_ref()
            .is_some_and(|thread| thread.guardian)
        {
            if let Some(id) = value
                .pointer("/client_metadata/parent_response_id")
                .and_then(serde_json::Value::as_str)
            {
                push_unique_trimmed(&mut ids, id);
            }
        }
    }
    ids
}

fn request_session_keys(request: &ProviderApiRequest<'_>) -> Vec<String> {
    let mut keys = Vec::new();
    for header in [
        "session_id",
        "conversation_id",
        "x-session-id",
        "prompt_cache_key",
    ] {
        if let Some(value) = request.header(header) {
            push_unique_trimmed(&mut keys, value);
        }
    }
    if let Some(value) = request.json_body.as_ref() {
        collect_string_field_values(value, "session_id", &mut keys);
        collect_string_field_values(value, "conversation_id", &mut keys);
        collect_string_field_values(value, "prompt_cache_key", &mut keys);
    }
    keys
}

fn collect_string_field_values(
    value: &serde_json::Value,
    field_name: &str,
    values: &mut Vec<String>,
) {
    match value {
        serde_json::Value::Object(object) => {
            if let Some(value) = object.get(field_name).and_then(serde_json::Value::as_str) {
                push_unique_trimmed(values, value);
            }
            for value in object.values() {
                collect_string_field_values(value, field_name, values);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_string_field_values(item, field_name, values);
            }
        }
        _ => {}
    }
}

fn push_unique_trimmed(values: &mut Vec<String>, value: &str) {
    let value = value.trim();
    if !value.is_empty() && !values.iter().any(|existing| existing == value) {
        values.push(value.to_string());
    }
}
