use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::UserClientResult;
use crate::domain::provider_api::{
    InboundOperation, PrepareRelayCompletionRoute, PrepareUpstreamFileAccessRequest,
    PrepareUpstreamFileUploadRequest, PreparedRelayCompletionRoute, RelayRequestType,
    RequestCharacteristic,
};
use crate::domain::trust::{
    ClientTeeRegistry, ClientTrustPolicyBundle, ClientTrustReleaseHistoryPage,
    ClientTrustReleaseHistoryQuery, PrepareRelayRealtimeRoute, PreparedRelayRealtimeRoute,
};

pub(crate) trait ClientTeeRegistryReader {
    fn load_tee_registry(
        &self,
        config: &ClientServiceConfig,
    ) -> UserClientResult<ClientTeeRegistry>;
}

pub(crate) trait ClientTrustReleaseHistoryReader {
    fn load_release_history_page(
        &self,
        config: &ClientServiceConfig,
        query: &ClientTrustReleaseHistoryQuery,
    ) -> UserClientResult<ClientTrustReleaseHistoryPage>;
}

pub(crate) trait ClientRouteTeeRegistryStore {
    fn load_route_registry(&self, scope: &str) -> UserClientResult<Option<String>>;
    fn save_route_registry(&self, scope: &str, registry_json: &str) -> UserClientResult<()>;
}

pub(crate) trait ClientTeeTrustPolicyStore {
    fn load_policy(&self, user_id: &str) -> UserClientResult<ClientTrustPolicyBundle>;
    fn save_policy(&self, user_id: &str, policy: &ClientTrustPolicyBundle) -> UserClientResult<()>;
}

pub(crate) trait ClientCompletionRoutePreparer {
    fn prepare_completion_route(
        &self,
        config: &ClientServiceConfig,
        request: &PrepareRelayCompletionRoute,
    ) -> UserClientResult<PreparedRelayCompletionRoute>;

    fn list_upstream_files(
        &self,
        config: &ClientServiceConfig,
        query: Option<&str>,
    ) -> UserClientResult<serde_json::Value>;

    fn prepare_upstream_file_upload(
        &self,
        config: &ClientServiceConfig,
        request: &PrepareUpstreamFileUploadRequest,
    ) -> UserClientResult<PreparedRelayCompletionRoute>;

    fn prepare_upstream_file_access(
        &self,
        config: &ClientServiceConfig,
        file_id: &str,
        request: &PrepareUpstreamFileAccessRequest,
    ) -> UserClientResult<PreparedRelayCompletionRoute>;
}

pub(crate) trait ClientRealtimeRoutePreparer {
    fn prepare_realtime_route(
        &self,
        config: &ClientServiceConfig,
        request: &PrepareRelayRealtimeRoute,
    ) -> UserClientResult<PreparedRelayRealtimeRoute>;
}

pub(crate) trait ClientCompletionTrustVerifier {
    fn prepare_completion_route(
        &self,
        config: &ClientServiceConfig,
        request_id: &str,
        provider: &str,
        candidate_provider_codes: &[String],
        model: &str,
        cache_session_key: Option<&str>,
        inbound_operation: InboundOperation,
        operation_path: Option<&str>,
        request_characteristics: &[RequestCharacteristic],
        request_type: RelayRequestType,
        retry_of_request_id: Option<&str>,
        reasoning_effort: Option<&str>,
        reasoning_intent: Option<&primerouter_core::relay::RequestReasoningIntent>,
        agent_context: Option<&primerouter_compat_contract::agent::AgentRequestContext>,
        service_tier: Option<&str>,
        fallback_from_model: Option<&str>,
        referenced_file_ids: &[String],
    ) -> UserClientResult<PreparedRelayCompletionRoute>;

    fn list_upstream_files(
        &self,
        config: &ClientServiceConfig,
        query: Option<&str>,
    ) -> UserClientResult<serde_json::Value>;

    fn prepare_upstream_file_upload(
        &self,
        config: &ClientServiceConfig,
        request_id: &str,
        agent_context: Option<&primerouter_compat_contract::agent::AgentRequestContext>,
    ) -> UserClientResult<PreparedRelayCompletionRoute>;

    fn prepare_upstream_file_access(
        &self,
        config: &ClientServiceConfig,
        request_id: &str,
        file_id: &str,
        http_method: primerouter_core::protocol::HttpMethod,
        content: bool,
        agent_context: Option<&primerouter_compat_contract::agent::AgentRequestContext>,
    ) -> UserClientResult<PreparedRelayCompletionRoute>;
}

pub(crate) struct VerifiedRelayRealtimeRoute {
    pub(crate) route: PreparedRelayRealtimeRoute,
    pub(crate) tee_proof: crate::domain::trust::HistoricalTeeProof,
    pub(crate) buyer_allowed_upstream_domains:
        crate::domain::allowed_domains::BuyerAllowedDomainsResolution,
}

pub(crate) trait ClientRealtimeTrustVerifier {
    fn prepare_realtime_route(
        &self,
        config: &ClientServiceConfig,
        request_id: &str,
        provider: &str,
        candidate_provider_codes: &[String],
        model: &str,
        inbound_operation: InboundOperation,
        cache_session_key: Option<&str>,
        reasoning_effort: Option<&str>,
        reasoning_intent: Option<&primerouter_core::relay::RequestReasoningIntent>,
        agent_context: &primerouter_compat_contract::agent::AgentRequestContext,
        service_tier: Option<&str>,
        fallback_from_model: Option<&str>,
    ) -> UserClientResult<VerifiedRelayRealtimeRoute>;
}
