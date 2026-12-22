use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerWebStatus {
    pub client_version: String,
    pub relay_service_url: String,
    pub user_id: String,
    pub authenticated: bool,
    pub storage_driver: String,
    pub debug_mode: bool,
    pub network_config_locked: bool,
}
