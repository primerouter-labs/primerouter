use crate::application::config::AttestedWorkerConfig;

use primerouter_proto::attested_worker_coordinator::attested_worker_coordinator_service_client::AttestedWorkerCoordinatorServiceClient;
use primerouter_transport::grpc::metadata::insert_required_ascii_metadata;
use tonic::Request;
use tonic::transport::{Channel, Endpoint};

use super::coordinator_error::AttestedWorkerCoordinatorError;

pub(crate) async fn connect_relay_channel(
    config: &AttestedWorkerConfig,
) -> Result<Channel, AttestedWorkerCoordinatorError> {
    relay_endpoint(config)?.connect().await.map_err(|source| {
        AttestedWorkerCoordinatorError::Connect {
            target: config.relay_grpc_target.clone(),
            source,
        }
    })
}

fn relay_endpoint(
    config: &AttestedWorkerConfig,
) -> Result<Endpoint, AttestedWorkerCoordinatorError> {
    let timeout = config.bootstrap_timeout().map_err(|error| {
        AttestedWorkerCoordinatorError::BootstrapConfig {
            reason: error.to_string(),
        }
    })?;
    Endpoint::new(config.relay_grpc_target.clone())
        .map(|endpoint| endpoint.connect_timeout(timeout))
        .map_err(|source| AttestedWorkerCoordinatorError::Connect {
            target: config.relay_grpc_target.clone(),
            source,
        })
}

pub(super) fn coordinator_client(
    channel: &Channel,
) -> AttestedWorkerCoordinatorServiceClient<Channel> {
    AttestedWorkerCoordinatorServiceClient::new(channel.clone())
        .max_decoding_message_size(usize::MAX)
}

pub(super) fn coordinator_request<T>(
    config: &AttestedWorkerConfig,
    message: T,
) -> Result<Request<T>, AttestedWorkerCoordinatorError> {
    let attested_worker_api_key = config
        .attested_worker_api_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(AttestedWorkerCoordinatorError::MissingAttestedWorkerApiKey)?;

    let mut request = Request::new(message);
    insert_required_ascii_metadata(
        &mut request,
        "attested-worker-api-key",
        attested_worker_api_key,
        attested_worker_metadata_error,
    )?;
    Ok(request)
}

fn attested_worker_metadata_error(
    name: &'static str,
    reason: String,
) -> AttestedWorkerCoordinatorError {
    AttestedWorkerCoordinatorError::InvalidMetadata { name, reason }
}
