use crate::domain::error::PartnerClientApiStatus;

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct PartnerAccountDeletionCommand {
    pub operation_id: String,
    pub credential_registration_id: String,
    pub runtime_config_revision: u64,
    pub runtime_config_revision_id: String,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) enum PartnerAccountDeletionResult {
    Completed,
    Rejected { status: PartnerClientApiStatus },
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerAccountDeletionFact {
    pub operation_id: String,
    pub credential_registration_id: String,
    pub runtime_config_revision: u64,
    pub runtime_config_revision_id: String,
    pub token_revision: u64,
}
