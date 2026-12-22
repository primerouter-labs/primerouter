use crate::domain::client_config::{ClientServiceConfig, api_key_preview};
use crate::domain::client_policy::{
    ClientLocalKeyRouteOptions, local_key_route_options, private_space_route_options,
};
use crate::ports::dashboard::{ClientPolicyRelay, PortResult};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientDashboardStatus {
    pub(crate) client_instance: crate::domain::client_instance::UserClientInstance,
    pub(crate) status: &'static str,
    pub(crate) service: &'static str,
    pub(crate) api_key_present: bool,
    pub(crate) api_key_preview: Option<String>,
    pub(crate) bind_addr: String,
    pub(crate) portal_base_url: String,
    pub(crate) portal_links: Vec<ClientDashboardPortalLink>,
    pub(crate) network_config_locked: bool,
    pub(crate) desktop_mode: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientDashboardPortalLink {
    pub(crate) label: &'static str,
    pub(crate) url: String,
}

pub(crate) struct ClientDashboardService<'a> {
    pub(crate) policy_relay: &'a dyn ClientPolicyRelay,
    pub(crate) network_config_locked: bool,
}

impl<'a> ClientDashboardService<'a> {
    pub(crate) fn status(&self, config: &ClientServiceConfig) -> PortResult<ClientDashboardStatus> {
        dashboard_status(
            config,
            self.network_config_locked,
        )
    }

    pub(crate) fn platform_routing(&self, config: &ClientServiceConfig) -> PortResult<serde_json::Value> {
        self.policy_relay.platform_routing(config)
    }

    pub(crate) fn save_platform_routing(
        &self,
        config: &ClientServiceConfig,
        policy: &serde_json::Value,
    ) -> PortResult<serde_json::Value> {
        self.policy_relay.save_platform_routing(config, policy)
    }

    pub(crate) fn refresh_policy(
        &self,
        config: &ClientServiceConfig,
    ) -> crate::domain::client_policy::ClientPolicySyncStatus {
        self.policy_relay.refresh_policy(config)
    }

    pub(crate) fn policy_sync_status(
        &self,
        config: &ClientServiceConfig,
    ) -> crate::domain::client_policy::ClientPolicySyncStatus {
        self.policy_relay.policy_sync_status(config)
    }

    pub(crate) fn current_local_key_route_options(
        &self,
        config: &ClientServiceConfig,
    ) -> PortResult<ClientLocalKeyRouteOptions> {
        load_local_key_route_options(self.policy_relay, config)
    }

}

fn dashboard_status(
    config: &ClientServiceConfig,
    network_config_locked: bool,
) -> PortResult<ClientDashboardStatus> {
    Ok(ClientDashboardStatus {
        client_instance: config.client_instance.clone(),
        status: if config.client_api_key.is_empty() {
            "needs_api_key"
        } else {
            "ready"
        },
        service: "primerouter-user-client",
        api_key_present: !config.client_api_key.is_empty(),
        api_key_preview: api_key_preview(&config.client_api_key),
        bind_addr: config.bind_addr.clone(),
        portal_base_url: portal_url(config, "/").unwrap_or_else(|| {
            config
                .portal_base_url
                .trim()
                .trim_end_matches('/')
                .to_string()
        }),
        portal_links: portal_links(config),
        network_config_locked,
        desktop_mode: config.desktop_mode,
    })
}

pub(crate) fn load_local_key_route_options(
    relay: &dyn ClientPolicyRelay,
    config: &ClientServiceConfig,
) -> PortResult<ClientLocalKeyRouteOptions> {
    let catalog = relay.current_catalog(config)?;
    let coverage = relay.current_private_space_coverage(config)?;
    let mut routes = local_key_route_options(&catalog);
    routes.extend(private_space_route_options(&catalog, &coverage));
    if relay.policy_sync_status(config).failed {
        for route in &mut routes {
            route.information = None;
        }
    }
    let private_spaces = coverage
        .spaces
        .into_iter()
        .map(
            |space| crate::domain::client_policy::ClientPrivateSpaceIdentity {
                private_space_id: space.private_space_id,
                space_code: space.space_code,
                space_name: space.space_name,
                member_status: space.member_status,
                space_status: space.space_status,
                access_configured: space.access_configured,
                route_status: space.route_status,
                reasons: space.reasons,
            },
        )
        .collect();
    let enterprise = catalog.enterprise_summary();
    Ok(ClientLocalKeyRouteOptions {
        routes,
        private_spaces,
        image_specs: crate::domain::client_policy::public_image_spec_options(
            catalog.image_model_prices.iter(),
        ),
        enterprise,
    })
}

fn portal_links(config: &ClientServiceConfig) -> Vec<ClientDashboardPortalLink> {
    [
        ("API Keys", "/dashboard/api-keys"),
        ("Wallet", "/dashboard/wallet"),
        ("Orders", "/dashboard/orders"),
        ("Usage", "/dashboard/usage-records"),
        ("Pricing", "/dashboard/pricing"),
    ]
    .into_iter()
    .filter_map(|(label, path)| {
        portal_url(config, path).map(|url| ClientDashboardPortalLink { label, url })
    })
    .collect()
}

fn portal_url(config: &ClientServiceConfig, path: &str) -> Option<String> {
    let base_url = config.portal_base_url.trim().trim_end_matches('/');
    if base_url.is_empty() {
        return None;
    }
    let path = path.strip_prefix('/').unwrap_or(path);
    Some(format!("{base_url}/{path}"))
}
