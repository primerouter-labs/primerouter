#[derive(Clone)]
pub struct PartnerClientContext {
    pub user_id: String,
    pub(crate) account_egress: Option<(
        primerouter_trust::PartnerAccountEgressSource,
        Option<primerouter_trust::PartnerProxyConfig>,
    )>,
    pub username: Option<String>,
    pub org_id: Option<String>,
    pub org_slug: Option<String>,
    pub org_name: Option<String>,
    pub relay_service_url: String,
    pub relay_grpc_target: String,
    pub partner_api_key: String,
    pub tee_registry_public_key_b64: String,
    pub attestation_verifier: std::sync::Arc<dyn primerouter_trust::AttestationVerifier>,
    pub attestation_max_age_seconds: u64,
    pub client_instance_id: String,
    pub client_operating_system: String,
    pub client_architecture: String,
    pub client_version: String,
}

impl PartnerClientContext {
    pub fn is_org_partner_key(&self) -> bool {
        self.org_id.is_some()
    }
}

impl std::fmt::Debug for PartnerClientContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PartnerClientContext")
            .field("user_id", &self.user_id)
            .field("username", &self.username)
            .field("org_id", &self.org_id)
            .field("org_slug", &self.org_slug)
            .field("org_name", &self.org_name)
            .field("relay_service_url", &self.relay_service_url)
            .field("relay_grpc_target", &self.relay_grpc_target)
            .field("partner_api_key", &"[redacted]")
            .field("client_instance_id", &self.client_instance_id)
            .field("client_operating_system", &self.client_operating_system)
            .field("client_architecture", &self.client_architecture)
            .field("client_version", &self.client_version)
            .finish_non_exhaustive()
    }
}
