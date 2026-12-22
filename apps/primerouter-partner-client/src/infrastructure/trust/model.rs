use primerouter_trust::{
    PartnerE2eeAttestationDocument, PartnerE2eeTranscript, SealedAttestedWorkerPayload, TeeProfile,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeeRegistryResponse {
    pub(crate) available: bool,
    pub(crate) registry_json: Option<String>,
    pub(crate) published_at: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreatePartnerE2eeSessionRequest {
    pub(crate) target_worker_name: Option<String>,
    pub(crate) provision_id: Option<String>,
    pub(crate) protocol_version: u32,
    pub(crate) challenge: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerCredentialUploadEnvelope {
    pub(crate) provision_id: String,
    pub(crate) session_id: String,
    pub(crate) channel_id: String,
    pub(crate) credential_registration_id: String,
    pub(crate) binding_id: String,
    pub(crate) runtime_config_revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) attested_worker_generation: Option<u64>,
    pub(crate) token_revision: u64,
    pub(crate) sync_key_id: String,
    pub(crate) access_token_expires_at_unix: u64,
    pub(crate) sealed_payload: SealedAttestedWorkerPayload,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerE2eeSessionResponse {
    pub(crate) session_id: String,
    pub(crate) protocol_version: u32,
    pub(crate) noise_pattern: String,
    pub(crate) attested_noise_public_key: String,
    pub(crate) tee_profile: TeeProfile,
    #[serde(default)]
    pub(crate) attested_worker_version: Option<String>,
    pub(crate) tee_registry_json: String,
    pub(crate) attestation_proof: PartnerE2eeAttestationProof,
    #[serde(default)]
    pub(crate) worker_attestation_document_json: Option<String>,
    #[serde(default)]
    pub(crate) cpa_binary_sha256: Option<String>,
    #[serde(default)]
    pub(crate) cpa_version: Option<String>,
    #[serde(default)]
    pub(crate) cpa_git_commit: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResolvePartnerE2eeSessionRequest {
    pub(crate) session_id: String,
    pub(crate) provision_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerE2eeSessionResolveResponse {
    pub(crate) active: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerE2eeAttestationProof {
    pub(crate) document: PartnerE2eeAttestationDocument,
    pub(crate) transcript: PartnerE2eeTranscript,
}
