use serde::Serialize;

pub struct DesktopToolConfigSource {
    pub local_key_id: String,
    pub label: String,
    pub credential: String,
    pub can_import: bool,
    pub models: Vec<DesktopToolConfigModel>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopToolConfigModel {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub max_input_tokens: u64,
    pub supports_image_input: bool,
    pub sort_order: i32,
    pub reasoning: Option<bool>,
    pub supported_reasoning_efforts: Vec<String>,
    pub reasoning_capabilities:
        std::collections::BTreeMap<String, super::client_policy::ClientReasoningCapability>,
}

#[derive(Debug)]
pub enum DesktopToolConfigAccessError {
    Forbidden,
    UnknownKey,
    Unavailable,
}
