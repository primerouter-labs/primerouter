mod realtime_transport;
mod transport;

pub(crate) use realtime_transport::GrpcClientRealtimeRelay;
pub(crate) use transport::{
    decode_api_response, get_json_from_relay, grpc_transport_evidence, is_grpc_transport_status,
    post_json_to_relay, relay_grpc_status_error, relay_http_client_error,
};
