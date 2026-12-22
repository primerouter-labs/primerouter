use serde_json::{Value, json};
use std::collections::BTreeMap;
#[derive(Clone, Debug, Default, serde::Serialize)]
pub(crate) struct WebSearchUsage {
    calls: BTreeMap<String, bool>,
}
impl WebSearchUsage {
    pub(crate) fn observe(&mut self, calls: &BTreeMap<String, bool>) {
        self.calls.extend(calls.clone());
    }
    pub(crate) fn enrich(&self, usage: &mut Value) {
        if !self.calls.is_empty()
            && let Some(usage) = usage.as_object_mut()
        {
            usage.insert(
                "primerouter_search".into(),
                json!({"requests":self.calls.values().filter(|billable|**billable).count()}),
            );
        }
    }
}
