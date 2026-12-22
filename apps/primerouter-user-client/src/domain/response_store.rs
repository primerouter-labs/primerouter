use primerouter_core::responses_websocket::ResponsesItemKind;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoredResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) platform_request_id: Option<String>,
    pub(crate) id: String,
    pub(crate) model: String,
    pub(crate) created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cache_session_key: Option<String>,
    pub(crate) request_body: serde_json::Value,
    pub(crate) output_text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) output: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoredSessionState {
    pub(crate) key: String,
    pub(crate) turn_state: String,
    pub(crate) updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoredResponseSessionBinding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) platform_request_id: Option<String>,
    pub(crate) response_id: String,
    pub(crate) cache_session_key: String,
    pub(crate) updated_at: u64,
}

impl StoredResponse {
    pub(crate) fn contains_output_item(&self, item_id: &str) -> bool {
        output_contains_item(&self.output, item_id)
    }

    pub(crate) fn cache_session_key(&self) -> &str {
        self.cache_session_key.as_deref().unwrap_or(&self.id)
    }

    pub(crate) fn reasoning_content_for_item(&self, item_id: &str) -> Option<String> {
        reasoning_content_for_output_item(&self.output, item_id)
    }
}

pub(crate) fn output_contains_item(output: &[serde_json::Value], item_id: &str) -> bool {
    output.iter().any(|item| {
        item.get("id").and_then(serde_json::Value::as_str) == Some(item_id)
            && item
                .get("type")
                .and_then(serde_json::Value::as_str)
                .map(ResponsesItemKind::parse)
                != Some(ResponsesItemKind::ItemReference)
    })
}

pub(crate) fn reasoning_content_for_output_item(
    output: &[serde_json::Value],
    item_id: &str,
) -> Option<String> {
    output
        .iter()
        .find_map(|item| reasoning_item_content(item, item_id))
}

pub(crate) fn output_text_from_items(items: &[serde_json::Value]) -> String {
    items
        .iter()
        .flat_map(|item| {
            item.get("content")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
        })
        .filter_map(|part| part.get("text").and_then(serde_json::Value::as_str))
        .collect::<Vec<_>>()
        .join("")
}

fn reasoning_item_content(value: &serde_json::Value, item_id: &str) -> Option<String> {
    let object = value.as_object()?;
    if object
        .get("type")
        .and_then(serde_json::Value::as_str)
        .map(ResponsesItemKind::parse)
        != Some(ResponsesItemKind::Reasoning)
        || object.get("id").and_then(serde_json::Value::as_str) != Some(item_id)
    {
        return None;
    }
    let text = object
        .get("summary")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .chain(
            object
                .get("content")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten(),
        )
        .filter_map(|part| part.get("text").and_then(serde_json::Value::as_str))
        .collect::<String>();
    (!text.trim().is_empty()).then_some(text)
}
