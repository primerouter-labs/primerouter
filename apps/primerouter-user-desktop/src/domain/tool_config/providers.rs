use super::{Document, Tool};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum EndpointKind {
    OfficialDefault,
    Official,
    Local,
    Custom,
    Unconfirmed,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Provider {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub saved: bool,
    pub addresses: Vec<String>,
    pub protocol: Option<String>,
    pub endpoint_kind: EndpointKind,
    pub configuration: Option<SettingsFile>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Setting {
    pub label: String,
    pub field: String,
    pub value: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SettingsFile {
    pub path: String,
    pub revision: String,
    pub backup_at: Option<u64>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CodexSettings {
    pub standalone_web_search: Option<bool>,
    pub unified_history: bool,
    pub context_window: Option<String>,
    pub compact_threshold: Option<String>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Catalog {
    pub tool: Tool,
    pub connection_name: String,
    pub path: String,
    pub revision: String,
    pub providers: Vec<Provider>,
    pub backup_at: Option<u64>,
    pub write_model_catalog: Option<bool>,
    pub codex_settings: Option<CodexSettings>,
    pub settings: Vec<Setting>,
}
#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "SCREAMING_SNAKE_CASE",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Action {
    Connect {
        preserve_official_login: bool,
        #[serde(default)]
        standalone_web_search: Option<bool>,
        #[serde(default)]
        write_model_catalog: Option<bool>,
    },
    Switch {
        id: String,
        preserve_official_login: bool,
        #[serde(default)]
        standalone_web_search: Option<bool>,
        #[serde(default)]
        write_model_catalog: Option<bool>,
    },
    StandaloneWebSearch {
        enabled: bool,
    },
    WriteModelCatalog {
        enabled: bool,
    },
    UnifiedHistory {
        enabled: bool,
        migrate_existing: bool,
    },
    OfficialLogin {
        enabled: bool,
    },
    Official,
    Edit {
        text: String,
    },
    Delete {
        id: String,
    },
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Request {
    pub credential: String,
    pub tool: Tool,
    pub document: Document,
    pub expected_revision: String,
    pub action: Action,
}
