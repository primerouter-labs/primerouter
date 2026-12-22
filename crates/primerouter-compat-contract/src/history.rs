//! Internal request context. This envelope is encrypted with the request and
//! must never be inserted into the caller's protocol JSON.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[serde(bound(deserialize = "T: Deserialize<'de>, Reasoning: Deserialize<'de>"))]
pub struct CompletionHistory<T = Value, Reasoning = String> {
    #[serde(default)]
    pub response_history: Vec<T>,
    #[serde(default)]
    pub reasoning_content_by_id: BTreeMap<String, Reasoning>,
}

impl<T, Reasoning> Default for CompletionHistory<T, Reasoning> {
    fn default() -> Self {
        Self {
            response_history: Vec::new(),
            reasoning_content_by_id: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[serde(bound(deserialize = "T: Deserialize<'de>, Reasoning: Deserialize<'de>"))]
pub struct RealtimeClientEnvelope<T = Value, Reasoning = String> {
    /// The protocol message as received/prepared by the caller, kept verbatim.
    pub message: String,
    /// Always explicit, including on the first turn with empty history.
    pub history: CompletionHistory<T, Reasoning>,
}
