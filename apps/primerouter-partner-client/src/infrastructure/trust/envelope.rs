use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::partner_llm_account::PartnerCredentialRegistrationPreparationResponse;
use crate::infrastructure::trust::model::PartnerCredentialUploadEnvelope;
use crate::infrastructure::trust::model::PartnerE2eeSessionResponse;
use crate::infrastructure::trust::util::base64_url_to_standard;
use primerouter_trust::crypto::{PartnerClientSyncKeypair, seal_json_to_attested_worker};
use primerouter_trust::{PartnerCredentialAuthMode, PartnerCredentialPayload, PartnerProxyConfig};

pub(crate) struct PartnerCredentialUploadRequest {
    pub(crate) standby: bool,
    pub(crate) local_installation: Option<primerouter_trust::LocalInstallationFingerprint>,
    pub(crate) egress_source: primerouter_trust::PartnerAccountEgressSource,
    pub(crate) refresh_owner: primerouter_trust::PartnerCredentialRefreshOwner,
    pub(crate) channel_id: String,
    pub(crate) upstream_account_id: String,
    pub(crate) access_token: String,
    pub(crate) refresh_token: Option<String>,
    pub(crate) id_token: Option<String>,
    pub(crate) email: Option<String>,
    pub(crate) account_id: Option<String>,
    pub(crate) access_token_expires_at_unix: Option<u64>,
    pub(crate) auth_mode: PartnerCredentialAuthMode,
    pub(crate) cpa_provider: Option<String>,
    pub(crate) cpa_auth_json: Option<String>,
    pub(crate) web_session_cookie: Option<String>,
    pub(crate) organization_id: Option<String>,
    pub(crate) organization_role: Option<String>,
    pub(crate) proxy: Option<PartnerProxyConfig>,
    pub(crate) allowed_upstream_domains: Vec<String>,
    pub(crate) allowed_upstream_domains_exact: bool,
}

pub(crate) fn build_partner_credential_upload_envelope(
    e2ee_session: &PartnerE2eeSessionResponse,
    preparation: &PartnerCredentialRegistrationPreparationResponse,
    sync_key_id: &str,
    sync_keypair: &PartnerClientSyncKeypair,
    token_revision: u64,
    request: PartnerCredentialUploadRequest,
) -> PartnerClientResult<PartnerCredentialUploadEnvelope> {
    let payload = PartnerCredentialPayload {
        local_installation: request.local_installation,
        egress_source: request.egress_source,
        refresh_owner: request.refresh_owner,
        credential_registration_id: preparation.credential_registration_id.clone(),
        binding_id: preparation.binding_id.clone(),
        runtime_config_revision: preparation.runtime_config_revision,
        attested_worker_generation: (!request.standby)
            .then_some(preparation.attested_worker_generation),
        token_revision,
        sync_key_id: sync_key_id.to_string(),
        sync_public_key_b64: sync_keypair.public_key_b64(),
        upstream_account_id: request.upstream_account_id,
        access_token: request.access_token,
        refresh_token: request.refresh_token,
        id_token: request.id_token,
        email: request.email,
        account_id: request.account_id,
        access_token_expires_at_unix: request.access_token_expires_at_unix,
        auth_mode: request.auth_mode,
        cpa_provider: request.cpa_provider,
        cpa_auth_json: request.cpa_auth_json,
        web_session_cookie: request.web_session_cookie,
        organization_id: request.organization_id,
        organization_role: request.organization_role,
        proxy: request.proxy,
        allowed_upstream_domains: request.allowed_upstream_domains,
        allowed_upstream_domains_exact: request.allowed_upstream_domains_exact,
    };
    let sealed_payload = seal_json_to_attested_worker(
        &base64_url_to_standard(&e2ee_session.attested_noise_public_key)?,
        &e2ee_session.session_id,
        &payload,
    )
    .map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::CredentialEnvelopeEncryptionFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let envelope = PartnerCredentialUploadEnvelope {
        provision_id: preparation.provision_id.clone(),
        session_id: e2ee_session.session_id.clone(),
        channel_id: request.channel_id,
        credential_registration_id: preparation.credential_registration_id.clone(),
        binding_id: preparation.binding_id.clone(),
        runtime_config_revision: preparation.runtime_config_revision,
        attested_worker_generation: (preparation.attested_worker_generation > 0)
            .then_some(preparation.attested_worker_generation),
        token_revision,
        sync_key_id: sync_key_id.to_string(),
        access_token_expires_at_unix: request.access_token_expires_at_unix.unwrap_or(0),
        sealed_payload,
    };
    Ok(envelope)
}
