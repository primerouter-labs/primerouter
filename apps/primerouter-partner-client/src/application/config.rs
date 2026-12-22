use crate::domain::partner_context::PartnerClientContext;
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum PartnerStorageDriver {
    Sqlite,
    Mysql,
}

#[derive(Debug, Clone)]
pub struct PartnerStorageConfig {
    pub driver: PartnerStorageDriver,
    pub database_url: String,
}

#[derive(Debug, Clone)]
pub struct PartnerRuntimeConfig {
    pub relay_service_url: String,
    pub relay_grpc_target: String,
    pub tee_registry_public_key_b64: String,
    pub attestation_verifier: std::sync::Arc<dyn primerouter_trust::AttestationVerifier>,
    pub network_config_locked: bool,
    pub attestation_max_age_seconds: u64,
    pub client_instance_id: String,
    pub client_operating_system: String,
    pub client_architecture: String,
    pub client_version: String,
    pub storage: PartnerStorageConfig,
}

impl PartnerRuntimeConfig {
    pub fn for_user(
        &self,
        user: &crate::domain::partner_user::PartnerUserContext,
    ) -> PartnerClientContext {
        PartnerClientContext {
            account_egress: None,
            user_id: user.user_id.clone(),
            username: user.username.clone(),
            org_id: user.org_id.clone(),
            org_slug: user.org_slug.clone(),
            org_name: user.org_name.clone(),
            relay_service_url: self.relay_service_url.clone(),
            relay_grpc_target: self.relay_grpc_target.clone(),
            partner_api_key: user.partner_api_key.clone(),
            tee_registry_public_key_b64: self.tee_registry_public_key_b64.clone(),
            attestation_verifier: self.attestation_verifier.clone(),
            attestation_max_age_seconds: self.attestation_max_age_seconds,
            // One physical Client can serve personal and organization scopes concurrently.
            // Keep each organization's control lease stable across Key rotation and separate
            // from the creator's personal control lease.
            client_instance_id: match user.org_id.as_deref() {
                Some(org_id) => uuid::Uuid::new_v5(
                    &uuid::Uuid::NAMESPACE_URL,
                    format!("primerouter:partner-instance:{}:org:{org_id}", self.client_instance_id).as_bytes(),
                ).to_string(),
                None => self.client_instance_id.clone(),
            },
            client_operating_system: self.client_operating_system.clone(),
            client_architecture: self.client_architecture.clone(),
            client_version: self.client_version.clone(),
        }
    }
}
