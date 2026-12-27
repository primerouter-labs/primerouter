mod model;
mod service;

use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::provider_api::{PrepareRelayCompletionRoute, PreparedRelayCompletionRoute};
use crate::domain::trust::{
    ClientTeeRegistry, ClientTrustReleaseHistoryPage, ClientTrustReleaseHistoryQuery,
    PrepareRelayRealtimeRoute, PreparedRelayRealtimeRoute,
};
use crate::infrastructure::relay::{
    decode_api_response, get_json_from_relay, grpc_transport_evidence, is_grpc_transport_status,
    post_json_to_relay, relay_grpc_status_error,
};
use crate::ports::trust::{
    ClientCompletionRoutePreparer, ClientRealtimeRoutePreparer, ClientTeeRegistryReader,
    ClientTrustReleaseHistoryReader,
};
use primerouter_proto::relay_user::{
    GetTrustReleaseHistoryPageRequest, PrepareRealtimeRouteRequest,
    user_realtime_service_client::UserRealtimeServiceClient,
};
use primerouter_transport::grpc::metadata::{
    RemoteGrpcBizError, insert_optional_ascii_metadata, w3c_traceparent_from_uuid_v7,
};
use tonic::Request;

use model::TeeRegistryResponse;

#[derive(Debug, Clone, Copy)]
pub(crate) struct HttpClientTeeRegistryReader;

impl ClientTeeRegistryReader for HttpClientTeeRegistryReader {
    fn load_tee_registry(
        &self,
        config: &ClientServiceConfig,
    ) -> UserClientResult<ClientTeeRegistry> {
        service::load_tee_registry(config)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct HttpClientCompletionRoutePreparer;

impl ClientCompletionRoutePreparer for HttpClientCompletionRoutePreparer {
    fn prepare_completion_route(
        &self,
        config: &ClientServiceConfig,
        request: &PrepareRelayCompletionRoute,
    ) -> UserClientResult<PreparedRelayCompletionRoute> {
        service::prepare_completion_route(config, request)
    }

    fn list_upstream_files(
        &self,
        config: &ClientServiceConfig,
        query: Option<&str>,
    ) -> UserClientResult<serde_json::Value> {
        service::list_upstream_files(config, query)
    }

    fn prepare_upstream_file_upload(
        &self,
        config: &ClientServiceConfig,
        request: &crate::domain::provider_api::PrepareUpstreamFileUploadRequest,
    ) -> UserClientResult<PreparedRelayCompletionRoute> {
        service::prepare_upstream_file_upload(config, request)
    }

    fn prepare_upstream_file_access(
        &self,
        config: &ClientServiceConfig,
        file_id: &str,
        request: &crate::domain::provider_api::PrepareUpstreamFileAccessRequest,
    ) -> UserClientResult<PreparedRelayCompletionRoute> {
        service::prepare_upstream_file_access(config, file_id, request)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GrpcClientRealtimeRoutePreparer;

impl ClientRealtimeRoutePreparer for GrpcClientRealtimeRoutePreparer {
    fn prepare_realtime_route(
        &self,
        config: &ClientServiceConfig,
        request: &PrepareRelayRealtimeRoute,
    ) -> UserClientResult<PreparedRelayRealtimeRoute> {
        service::prepare_realtime_route_grpc(config, request)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GrpcClientTrustReleaseHistoryReader;

impl ClientTrustReleaseHistoryReader for GrpcClientTrustReleaseHistoryReader {
    fn load_release_history_page(
        &self,
        config: &ClientServiceConfig,
        query: &ClientTrustReleaseHistoryQuery,
    ) -> UserClientResult<ClientTrustReleaseHistoryPage> {
        service::load_release_history_page_grpc(config, query)
    }
}
