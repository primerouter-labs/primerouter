use crate::domain::client_config::ClientRuntimeConfig;
use crate::domain::error::UserClientResult;
use crate::domain::user::{ClientUser, ClientWebSession, RelayClientSession};

pub(crate) trait ClientUserRepository {
    fn upsert_user(
        &self,
        user: &ClientUser,
        api_key_fingerprint: &str,
        now: u64,
    ) -> UserClientResult<()>;
    fn ensure_org_gateway_user(
        &self,
        user_id: &str,
        username: Option<&str>,
        now: u64,
    ) -> UserClientResult<()>;
    fn insert_session(&self, session: &ClientWebSession) -> UserClientResult<()>;
    fn user_for_session(&self, session_token_hash: &str) -> UserClientResult<Option<ClientUser>>;
    fn touch_session(&self, session_token_hash: &str, now: u64) -> UserClientResult<bool>;
    fn delete_session(&self, session_token_hash: &str) -> UserClientResult<()>;
    fn clear_user_data(&self, user_id: &str) -> UserClientResult<bool>;
    fn resolve_credential(&self, credential: &str) -> UserClientResult<Option<ClientUser>>;
    fn gateway_credential(
        &self,
        user_id: &str,
        api_key_id: &str,
        generated: &str,
    ) -> UserClientResult<String>;
    fn set_speed_modes(
        &self,
        user_id: &str,
        api_key_id: &str,
        modes: &crate::domain::user::ModelSpeedModes,
    ) -> UserClientResult<()>;
    fn browser_keys(&self, session_hash: &str) -> UserClientResult<Vec<ClientUser>>;
    fn rotate_session(&self, previous: &str, next: &str, desktop: bool) -> UserClientResult<()>;
    fn forget_key(&self, session: &str, user_id: &str, key_id: &str, desktop: bool) -> UserClientResult<bool>;
    fn stored_users(&self) -> UserClientResult<Vec<ClientUser>>;
    fn user_by_id(&self, user_id: &str, api_key_id: &str) -> UserClientResult<Option<ClientUser>>;
}

pub(crate) trait ClientAuthenticationGateway {
    fn authenticate(
        &self,
        runtime: &ClientRuntimeConfig,
        client_api_key: &str,
    ) -> UserClientResult<RelayClientSession>;
}
