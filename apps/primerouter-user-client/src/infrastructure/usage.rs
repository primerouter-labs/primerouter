use crate::domain::{
    client_config::ClientServiceConfig,
    error::{UserClientApiStatus, UserClientError, UserClientResult},
    usage::ClientUsageSyncBatch,
};
use crate::infrastructure::relay::{decode_api_response, get_json_from_relay, post_json_to_relay};
use crate::ports::usage::ClientUsageRelay;
use serde_json::Value;

pub(crate) struct HttpClientUsageRelay;

fn endpoint(config: &ClientServiceConfig, path: &str) -> UserClientResult<url::Url> {
    url::Url::parse(&format!(
        "{}{}",
        config.relay_service_url.trim_end_matches('/'),
        path
    ))
    .map_err(|error| {
        UserClientError::new(UserClientApiStatus::RelayUrlInvalid, error.to_string())
            .with_source(error)
    })
}

impl ClientUsageRelay for HttpClientUsageRelay {
    fn sync(
        &self,
        config: &ClientServiceConfig,
        cursor: Option<&str>,
    ) -> UserClientResult<ClientUsageSyncBatch> {
        let url = endpoint(config, "/client/usage/sync")?;
        let body = serde_json::to_vec(
            &serde_json::json!({"client":config.client_instance,"cursor":cursor,"limit":100}),
        )
        .map_err(|error| {
            UserClientError::new(UserClientApiStatus::UsageSyncInvalid, error.to_string())
                .with_source(error)
        })?;
        let response = post_json_to_relay(config, url.as_str(), &body)?;
        decode_api_response(&response, "Incremental usage synchronization")
    }
    fn detail(&self, config: &ClientServiceConfig, id: &str) -> UserClientResult<Value> {
        let mut url = endpoint(config, "/client/usage/detail/")?;
        url.path_segments_mut()
            .map_err(|_| {
                UserClientError::new(
                    UserClientApiStatus::RelayUrlInvalid,
                    "Invalid usage detail URL",
                )
            })?
            .pop_if_empty()
            .push(id);
        url.query_pairs_mut()
            .append_pair("clientInstanceId", &config.client_instance.id);
        let bytes = get_json_from_relay(config, url.as_str())?;
        decode_api_response(&bytes, "Relay usage detail")
    }
    fn clients(&self, config: &ClientServiceConfig) -> UserClientResult<Vec<Value>> {
        let url = endpoint(config, "/client/instances")?;
        let data = serde_json::to_vec(&config.client_instance).map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::RelayResponsePayloadInvalid,
                error.to_string(),
            )
            .with_source(error)
        })?;
        let response = post_json_to_relay(config, url.as_str(), &data)?;
        let _: Value = decode_api_response(&response, "Register User Client instance")?;
        let bytes = get_json_from_relay(config, url.as_str())?;
        decode_api_response(&bytes, "User Client instances")
    }
}
