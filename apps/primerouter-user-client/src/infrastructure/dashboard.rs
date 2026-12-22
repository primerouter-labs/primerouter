use crate::domain::client_config::ClientServiceConfig;
use crate::domain::client_policy::{
    ClientApiKeyAccessibleCatalog, ClientApiKeyPrivateSpaceCoverage,
};
use crate::infrastructure::relay::{decode_api_response, get_json_from_relay, post_json_to_relay};
use crate::ports::dashboard::{ClientPolicySource, PortResult};

#[derive(Debug, Clone, Copy)]
pub(crate) struct HttpClientPolicyRelay;

impl ClientPolicySource for HttpClientPolicyRelay {
    fn current_catalog(
        &self,
        config: &ClientServiceConfig,
    ) -> PortResult<ClientApiKeyAccessibleCatalog> {
        let url = format!(
            "{}/client-api-key-policies/current/catalog",
            config.relay_service_url.trim_end_matches('/')
        );
        get_json_from_relay(config, &url).and_then(|body| {
            decode_api_response::<ClientApiKeyAccessibleCatalog>(
                &body,
                "current client API key catalog",
            )
        })
    }

    fn current_private_space_coverage(
        &self,
        config: &ClientServiceConfig,
    ) -> PortResult<ClientApiKeyPrivateSpaceCoverage> {
        let url = format!(
            "{}/private-spaces/current-api-key/coverage",
            config.relay_service_url.trim_end_matches('/')
        );
        get_json_from_relay(config, &url).and_then(|body| {
            decode_api_response::<ClientApiKeyPrivateSpaceCoverage>(
                &body,
                "current client API key private space coverage",
            )
        })
    }
}

impl HttpClientPolicyRelay {
    pub(crate) fn platform_routing(
        &self,
        config: &ClientServiceConfig,
    ) -> PortResult<serde_json::Value> {
        let base = config.relay_service_url.trim_end_matches('/');
        let policy: serde_json::Value = decode_api_response(
            &get_json_from_relay(config, &format!("{base}/client-api-key-policies/current"))?,
            "platform key routing policy",
        )?;
        // The three reads share the authenticated key but have no data dependencies.
        let get = |path: &str, operation: &str| {
            let body = get_json_from_relay(config, &format!("{base}{path}"))?;
            decode_api_response::<serde_json::Value>(&body, operation)
        };
        let (options, market, coverage, private_information) = std::thread::scope(|scope| {
            let options = scope.spawn(|| {
                get("/client-api-key-channel-options", "platform key channel options")
            });
            let market = scope.spawn(|| {
                get(
                    "/client-api-key-policies/channel-price-references",
                    "platform key market price references",
                )
            });
            let coverage = get(
                "/private-spaces/current-api-key/coverage",
                "current client API key private space coverage",
            )?;
            // Only private routes consume information from the key-specific catalog.
            let private_information = if coverage["spaces"].as_array().is_some_and(|spaces| {
                spaces.iter().any(|space| space["accessConfigured"] == true)
            }) {
                self.current_catalog(config)?
                    .route_information
                    .into_iter()
                    .filter(|info| info.private_space_id.is_some())
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            Ok::<_, crate::domain::error::UserClientError>((
                options.join().unwrap()?,
                market.join().unwrap()?,
                coverage,
                private_information,
            ))
        })?;
        Ok(serde_json::json!({
            "policy": policy,
            "options": options,
            "privateCoverage": coverage,
            "privateInformation": private_information,
            "market": market,
        }))
    }

    pub(crate) fn save_platform_routing(
        &self,
        config: &ClientServiceConfig,
        policy: &serde_json::Value,
    ) -> PortResult<serde_json::Value> {
        let base = config.relay_service_url.trim_end_matches('/');
        let url = format!("{base}/client-api-key-policies/current/routing");
        let body = post_json_to_relay(config, &url, policy.to_string().as_bytes())?;
        decode_api_response(&body, "save platform key routing policy")
    }
}
