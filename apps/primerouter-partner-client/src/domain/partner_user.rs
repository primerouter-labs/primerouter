use serde::Serialize;

#[derive(Clone)]
pub struct PartnerUserContext {
    pub user_id: String,
    pub username: Option<String>,
    pub partner_api_key: String,
    pub org_id: Option<String>,
    pub org_slug: Option<String>,
    pub org_name: Option<String>,
}

impl std::fmt::Debug for PartnerUserContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PartnerUserContext")
            .field("user_id", &self.user_id)
            .field("username", &self.username)
            .field("org_id", &self.org_id)
            .field("org_slug", &self.org_slug)
            .field("org_name", &self.org_name)
            .field("partner_api_key", &"[redacted]")
            .finish()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct StoredPartnerUser {
    pub context: PartnerUserContext,
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedPartnerWebSession {
    pub user: StoredPartnerUser,
    pub last_seen_at: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct PartnerWebSession {
    pub session_token_hash: String,
    pub user_id: String,
    pub created_at: u64,
    pub last_seen_at: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerUserCapabilitiesView {
    pub available: bool,
    pub moderation_account_provisioning: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerUserSessionView {
    pub valid: bool,
    pub user_id: String,
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub org_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub org_slug: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub org_name: Option<String>,
    pub is_org_partner_key: bool,
    pub capabilities: PartnerUserCapabilitiesView,
}
