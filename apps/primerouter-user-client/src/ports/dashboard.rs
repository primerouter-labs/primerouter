use crate::domain::client_config::ClientServiceConfig;
use crate::domain::client_policy::{
    ClientApiKeyAccessibleCatalog, ClientApiKeyPrivateSpaceCoverage,
};
use crate::domain::error::UserClientResult;

pub(crate) type PortResult<T> = UserClientResult<T>;

pub(crate) trait ClientPolicySource {
    fn current_catalog(
        &self,
        config: &ClientServiceConfig,
    ) -> PortResult<ClientApiKeyAccessibleCatalog>;
    fn current_private_space_coverage(
        &self,
        config: &ClientServiceConfig,
    ) -> PortResult<ClientApiKeyPrivateSpaceCoverage>;
}

pub(crate) trait ClientPolicyRelay: ClientPolicySource {
    fn cached_account_scope(
        &self,
        config: &ClientServiceConfig,
    ) -> Option<crate::domain::user::ClientAccountScope>;
    fn routing_preview(&self, config: &ClientServiceConfig) -> Option<serde_json::Value>;
    fn platform_routing(&self, config: &ClientServiceConfig) -> PortResult<serde_json::Value>;
    fn save_platform_routing(
        &self,
        config: &ClientServiceConfig,
        policy: &serde_json::Value,
    ) -> PortResult<serde_json::Value>;
    fn refresh_policy(
        &self,
        config: &ClientServiceConfig,
    ) -> crate::domain::client_policy::ClientPolicySyncStatus;
    fn policy_sync_status(
        &self,
        config: &ClientServiceConfig,
    ) -> crate::domain::client_policy::ClientPolicySyncStatus;
}
