use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::HeaderValue;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::middleware::Next;
use axum::response::Response;
use cookie::Cookie;
use primerouter_update::{RoutingBlockReason, UpdateManager};
use sha2::{Digest, Sha256};

use crate::application::account::PartnerAccountUseCases;
use crate::application::oauth::PartnerOAuthUseCases;
use crate::application::status::PartnerWebStatus;
use crate::application::tee_trust::PartnerTeeTrustUseCases;
use crate::application::web_session::PartnerWebSessionUseCases;
use crate::domain::error::PartnerClientApiStatus;
use crate::domain::partner_context::PartnerClientContext;

use super::response::ApiError;

pub(crate) const PARTNER_SESSION_COOKIE: &str = "primerouter_partner_session";

pub(crate) type UpdateInstalledHook = Arc<dyn Fn(&primerouter_update::UpdateSnapshot) + Send + Sync>;

#[derive(Clone)]
pub(crate) struct PartnerWebState {
    pub database: crate::infrastructure::database::PartnerDatabase,
    pub client_content: Arc<crate::application::client_content::ClientContentUseCases>,
    pub account_use_cases: Arc<PartnerAccountUseCases>,
    pub oauth_use_cases: Arc<PartnerOAuthUseCases>,
    pub session_use_cases: Arc<PartnerWebSessionUseCases>,
    pub tee_trust_use_cases: Arc<PartnerTeeTrustUseCases>,
    pub status: PartnerWebStatus,
    pub update_manager: Arc<UpdateManager>,
    pub on_update_installed: Option<UpdateInstalledHook>,
    pub network_health: Arc<crate::application::network_health::ClientNetworkHealthService>,
    pub local_login: Option<Arc<crate::application::local_login::LocalLoginUseCases>>,
    pub desktop_capability: Option<String>,
}

#[derive(Clone)]
pub(crate) struct PartnerRequestContext {
    pub config: PartnerClientContext,
    pub account_use_cases: Arc<PartnerAccountUseCases>,
    pub oauth_use_cases: Arc<PartnerOAuthUseCases>,
    pub session_use_cases: Arc<PartnerWebSessionUseCases>,
    pub tee_trust_use_cases: Arc<PartnerTeeTrustUseCases>,
}

impl PartnerWebState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        database: crate::infrastructure::database::PartnerDatabase,
        account_use_cases: Arc<PartnerAccountUseCases>,
        oauth_use_cases: Arc<PartnerOAuthUseCases>,
        session_use_cases: Arc<PartnerWebSessionUseCases>,
        tee_trust_use_cases: Arc<PartnerTeeTrustUseCases>,
        status: PartnerWebStatus,
        client_content: Arc<crate::application::client_content::ClientContentUseCases>,
        update_manager: Arc<UpdateManager>,
        network_health: Arc<crate::application::network_health::ClientNetworkHealthService>,
    ) -> Self {
        Self {
            database,
            client_content,
            account_use_cases,
            oauth_use_cases,
            session_use_cases,
            tee_trust_use_cases,
            status,
            update_manager,
            on_update_installed: None,
            network_health,
            local_login: None,
            desktop_capability: None,
        }
    }
}

pub(crate) async fn require_partner_session(
    State(state): State<PartnerWebState>,
    mut request: Request<Body>,
    next: Next,
) -> Result<Response, ApiError> {
    let token = session_cookie(request.headers()).ok_or_else(|| {
        ApiError::new(
            PartnerClientApiStatus::PartnerWebSessionMissing,
            "Partner Client login is required",
        )
    })?;
    let secure_cookie = super::router::forwarded_https(request.headers());
    let token_hash = session_token_hash(&token);
    let now = unix_now();
    let config: PartnerClientContext = state
        .session_use_cases
        .resolve(&token_hash, now)
        .await
        .map_err(super::error::PartnerWebError::from)?;
    request.extensions_mut().insert(PartnerRequestContext {
        config,
        account_use_cases: state.account_use_cases.clone(),
        oauth_use_cases: state.oauth_use_cases.clone(),
        session_use_cases: state.session_use_cases.clone(),
        tee_trust_use_cases: state.tee_trust_use_cases.clone(),
    });
    // Startup subscribes to instance access and diagnostic endpoints before routing policy checks complete.
    if !matches!(
        request.uri().path(),
        "/api/session"
            | "/api/instance-access/stream"
            | "/api/instance-access/recheck"
            | "/api/local-data"
            | "/api/network-health"
            | "/api/client-content/announcements"
    ) {
        if let Some(reason) = state.update_manager.routing_block_reason() {
            let (status, message) = match reason {
                RoutingBlockReason::PolicyCheckPending => (
                    PartnerClientApiStatus::UpdatePolicyPending,
                    "Client update policy has not been verified yet. Retry shortly",
                ),
                RoutingBlockReason::UpdateRequired => (
                    PartnerClientApiStatus::UpdateRequired,
                    "A required PrimeRouter update must be installed before continuing",
                ),
            };
            return Err(ApiError::new(status, message));
        }
    }
    let mut response = next.run(request).await;
    // Refresh browser retention while in use. Logout and data-reset cookies win.
    if !response.headers().contains_key(SET_COOKIE) {
        let cookie = super::session_service::build_session_cookie(&token, secure_cookie);
        let cookie = HeaderValue::from_str(&cookie).map_err(ApiError::cookie_encoding_failed)?;
        response.headers_mut().insert(SET_COOKIE, cookie);
    }
    Ok(response)
}

pub(crate) fn session_cookie(headers: &axum::http::HeaderMap) -> Option<String> {
    let header = headers.get(COOKIE)?.to_str().ok()?;
    Cookie::split_parse(header)
        .filter_map(Result::ok)
        .find(|cookie| cookie.name() == PARTNER_SESSION_COOKIE)
        .map(|cookie| cookie.value_trimmed().to_string())
}

pub(crate) fn session_token_hash(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    let mut encoded = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(encoded, "{byte:02x}");
    }
    encoded
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}
