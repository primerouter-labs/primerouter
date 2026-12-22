use serde::{Deserialize, Serialize};

/// A missing preference leaves the speed choice to the incoming request.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct ModelSpeedModes {
    pub(crate) openai: Option<String>,
    pub(crate) anthropic: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ClientUser {
    pub(crate) user_id: String,
    pub(crate) api_key_id: String,
    pub(crate) username: Option<String>,
    pub(crate) api_key_name: Option<String>,
    pub(crate) client_api_key: String,
    pub(crate) speed_modes: ModelSpeedModes,
}

#[derive(Debug, Clone)]
pub(crate) struct ClientWebSession {
    pub(crate) session_token_hash: String,
    pub(crate) user_id: String,
    pub(crate) api_key_id: String,
    pub(crate) created_at: u64,
    pub(crate) last_seen_at: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientUserSessionView {
    pub(crate) valid: bool,
    pub(crate) user_id: String,
    pub(crate) api_key_id: String,
    pub(crate) username: Option<String>,
    pub(crate) api_key_name: Option<String>,
    pub(crate) api_key_preview: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientAccountScope {
    pub(crate) managed_by_org: bool,
    pub(crate) org_id: Option<String>,
    pub(crate) org_name: Option<String>,
    pub(crate) workspace_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientStoredUserView {
    pub(crate) scope: Option<ClientAccountScope>,
    pub(crate) user_id: String,
    pub(crate) api_key_id: String,
    pub(crate) username: Option<String>,
    pub(crate) api_key_name: Option<String>,
    pub(crate) api_key_preview: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RelayClientSession {
    pub(crate) valid: bool,
    pub(crate) user_id: String,
    pub(crate) api_key_id: String,
    pub(crate) username: Option<String>,
    #[serde(default)]
    pub(crate) api_key_name: Option<String>,
}
