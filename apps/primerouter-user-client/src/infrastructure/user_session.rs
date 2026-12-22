use crate::domain::client_config::ClientRuntimeConfig;
use crate::domain::error::UserClientResult;
use crate::domain::user::{ClientUser, RelayClientSession};
use crate::infrastructure::relay::{decode_api_response, get_json_from_relay};
use crate::ports::user_session::ClientAuthenticationGateway;

#[derive(Debug, Clone, Copy)]
pub(crate) struct RelayClientAuthenticationGateway;

impl ClientAuthenticationGateway for RelayClientAuthenticationGateway {
    fn authenticate(
        &self,
        runtime: &ClientRuntimeConfig,
        client_api_key: &str,
    ) -> UserClientResult<RelayClientSession> {
        let bootstrap = runtime.for_user(&ClientUser {
            user_id: "bootstrap".to_string(),
            api_key_id: String::new(),
            username: None,
            api_key_name: None,
            client_api_key: client_api_key.trim().to_string(),
            speed_modes: Default::default(),
        });
        let url = format!(
            "{}/client/session",
            runtime.relay_service_url.trim_end_matches('/')
        );
        let body = get_json_from_relay(&bootstrap, &url)?;
        decode_api_response(&body, "User Client session")
    }
}
