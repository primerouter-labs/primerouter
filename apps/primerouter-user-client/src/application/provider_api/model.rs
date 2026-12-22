use crate::domain::client_config::ClientServiceConfig;

pub(crate) fn relay_route_target(
    config: &ClientServiceConfig,
    model: &str,
) -> crate::domain::error::UserClientResult<(String, Vec<String>)> {
    config.routing_target_for_model(model)
}
