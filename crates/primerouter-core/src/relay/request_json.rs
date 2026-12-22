//! Original reasoning facts from JSON selectors, without owning opaque content.
use super::{REQUEST_REASONING_INTENT_SCHEMA_VERSION, RequestReasoningIntent};
use crate::protocol::operation;
use serde_json::{Value, value::RawValue};
use std::collections::BTreeMap;

pub(super) fn selector_paths(operation_name: &str) -> &'static [&'static str] {
    match operation_name {
        operation::OPENAI_RESPONSES | operation::OPENAI_ALPHA_SEARCH => &["/reasoning/effort"],
        operation::OPENAI_CHAT_COMPLETIONS => &[
            "/reasoning/effort",
            "/reasoning_effort",
            "/thinking/type",
            "/thinking/budget_tokens",
            "/enable_thinking",
            "/thinking_budget",
            "/max_completion_tokens",
            "/max_tokens",
        ],
        operation::CLAUDE_MESSAGES => &[
            "/output_config/effort",
            "/thinking/type",
            "/thinking/budget_tokens",
            "/thinking/display",
        ],
        _ => &[],
    }
}

/// Only manual Chat thinking binds an output limit. Ordinary requests continue
/// to carry only their reasoning selectors.
pub(super) fn retain_budget_limit(parameters: &mut BTreeMap<String, Value>) {
    let manual = parameters.get("/thinking/type").and_then(Value::as_str) == Some("enabled")
        && parameters.contains_key("/thinking/budget_tokens");
    for path in ["/max_completion_tokens", "/max_tokens"] {
        if !manual || parameters.get(path).and_then(Value::as_u64).is_none() {
            parameters.remove(path);
        }
    }
}

fn object(raw: &RawValue) -> Result<Option<BTreeMap<String, &RawValue>>, serde_json::Error> {
    if raw.get().starts_with('{') {
        serde_json::from_str(raw.get()).map(Some)
    } else {
        Ok(None)
    }
}

fn at<'a>(
    fields: &BTreeMap<String, &'a RawValue>,
    path: &str,
) -> Result<Option<&'a RawValue>, serde_json::Error> {
    let mut segments = path
        .strip_prefix('/')
        .expect("selector is a JSON pointer")
        .split('/');
    let Some(mut value) = fields
        .get(segments.next().expect("selector has a field"))
        .copied()
    else {
        return Ok(None);
    };
    for segment in segments {
        let Some(fields) = object(value)? else {
            return Ok(None);
        };
        let Some(next) = fields.get(segment).copied() else {
            return Ok(None);
        };
        value = next;
    }
    Ok(Some(value))
}

impl RequestReasoningIntent {
    /// Read the same selectors from a source-backed JSON view. Object/array values under
    /// `thinking` contribute their field names only, as in the ordinary JSON projection.
    pub fn from_json_projection(
        operation_name: &str,
        mut value_at: impl FnMut(&str) -> Option<Value>,
        thinking_fields: impl FnOnce() -> Vec<(String, Option<Value>)>,
    ) -> Self {
        let operation_name = Self::canonical_source_operation(operation_name);
        let mut parameters = BTreeMap::new();
        for path in selector_paths(operation_name) {
            if let Some(value) = value_at(path) {
                parameters.insert((*path).to_string(), value);
            }
        }
        let mut present_fields = Vec::new();
        if matches!(
            operation_name,
            operation::OPENAI_CHAT_COMPLETIONS | operation::CLAUDE_MESSAGES
        ) {
            for (key, value) in thinking_fields() {
                let path = format!("/thinking/{}", key.replace('~', "~0").replace('/', "~1"));
                present_fields.push(path.clone());
                if let Some(value) = value {
                    parameters.insert(path, value);
                }
            }
        }
        retain_budget_limit(&mut parameters);
        present_fields.sort();
        Self {
            schema_version: REQUEST_REASONING_INTENT_SCHEMA_VERSION,
            source_operation: operation_name.to_string(),
            parameters,
            present_fields,
        }
    }

    /// Field references come from standard Serde RawValue parsing. Duplicate
    /// object keys retain their last value, including escaped spellings.
    pub fn from_json_fields(
        operation_name: &str,
        fields: &BTreeMap<String, &RawValue>,
    ) -> Result<Self, serde_json::Error> {
        let operation_name = Self::canonical_source_operation(operation_name);
        let mut parameters = BTreeMap::new();
        for path in selector_paths(operation_name) {
            if let Some(value) = at(fields, path)? {
                parameters.insert((*path).to_string(), serde_json::from_str(value.get())?);
            }
        }
        let mut present_fields = Vec::new();
        if matches!(
            operation_name,
            operation::OPENAI_CHAT_COMPLETIONS | operation::CLAUDE_MESSAGES
        ) && let Some(thinking) = fields.get("thinking")
            && let Some(thinking) = object(thinking)?
        {
            for (key, value) in thinking {
                let path = format!("/thinking/{}", key.replace('~', "~0").replace('/', "~1"));
                present_fields.push(path.clone());
                if !matches!(value.get().as_bytes().first(), Some(b'{' | b'[')) {
                    parameters.insert(path, serde_json::from_str::<Value>(value.get())?);
                }
            }
        }
        retain_budget_limit(&mut parameters);
        present_fields.sort();
        Ok(Self {
            schema_version: REQUEST_REASONING_INTENT_SCHEMA_VERSION,
            source_operation: operation_name.to_string(),
            parameters,
            present_fields,
        })
    }
}
