use crate::application::dashboard::{ClientDashboardService, ClientDashboardStatus};
use crate::domain::client_config::ClientServiceConfig;
use crate::domain::client_policy::ClientLocalKeyRouteOptions;
use crate::domain::error::UserClientResult;

pub(crate) fn client_dashboard_status(
    service: &ClientDashboardService<'_>,
    config: &ClientServiceConfig,
) -> UserClientResult<ClientDashboardStatus> {
    service.status(config)
}

pub(crate) fn fetch_current_local_key_route_options(
    service: &ClientDashboardService<'_>,
    config: &ClientServiceConfig,
) -> UserClientResult<ClientLocalKeyRouteOptions> {
    service.current_local_key_route_options(config)
}
