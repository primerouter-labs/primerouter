use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayStatusResponse {
    pub provision_id: String,
    pub status: String,
    pub message: String,
    #[serde(default)]
    pub bootstrap_refresh: Option<PartnerCredentialBootstrapRefreshResponse>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerCredentialBootstrapRefreshResponse {
    pub operation_id: String,
    pub credential_registration_id: String,
    pub binding_id: String,
    pub runtime_config_revision: u64,
    pub attested_worker_generation: u64,
    pub previous_token_revision: u64,
    pub token_revision: u64,
    pub sync_key_id: String,
    pub access_token_expires_at_unix: u64,
    pub sealed_payload: primerouter_trust::SealedPartnerClientPayload,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerOAuthRefreshResultResponse {
    pub(crate) operation_id: String,
    pub(crate) credential_registration_id: String,
    pub(crate) binding_id: String,
    pub(crate) runtime_config_revision: u64,
    pub(crate) attested_worker_generation: u64,
    pub(crate) previous_token_revision: u64,
    pub(crate) token_revision: u64,
    pub(crate) sync_key_id: String,
    pub(crate) access_token_expires_at_unix: u64,
    pub(crate) sealed_payload: primerouter_trust::SealedPartnerClientPayload,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerOAuthRefreshAckRequest {
    pub(crate) partner_instance_id: String,
    pub(crate) operation_id: String,
    pub(crate) token_revision: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerOAuthRefreshAckResponse {
    pub(crate) operation_id: String,
    pub(crate) token_revision: u64,
    pub(crate) status: String,
}
