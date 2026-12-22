use axum::http::HeaderMap;
use cookie::{Cookie, SameSite};

use crate::domain::partner_user::PartnerUserSessionView;

use super::context::{PARTNER_SESSION_COOKIE, PartnerWebState, session_cookie, unix_now};
use super::response::ApiError;

pub(crate) async fn login(
    state: &PartnerWebState,
    partner_api_key: String,
    secure_cookie: bool,
) -> Result<(PartnerUserSessionView, String), ApiError> {
    let created = state
        .session_use_cases
        .login(partner_api_key, unix_now())
        .await
        .map_err(super::error::PartnerWebError::from)?;
    Ok((
        created.view,
        build_session_cookie(&created.raw_token, secure_cookie),
    ))
}

pub(crate) async fn logout(
    state: &PartnerWebState,
    headers: &HeaderMap,
    secure_cookie: bool,
) -> Result<String, ApiError> {
    state
        .session_use_cases
        .logout(session_cookie(headers).as_deref())
        .await
        .map_err(super::error::PartnerWebError::from)?;
    Ok(clear_session_cookie(secure_cookie))
}

pub(crate) fn build_session_cookie(token: &str, secure: bool) -> String {
    Cookie::build((PARTNER_SESSION_COOKIE, token.to_string()))
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Strict)
        .path("/")
        // Persistent across browser restarts; local sessions have no expiry.
        .expires(cookie::time::PrimitiveDateTime::MAX.assume_utc())
        .build()
        .to_string()
}

pub(crate) fn clear_session_cookie(secure: bool) -> String {
    Cookie::build((PARTNER_SESSION_COOKIE, String::new()))
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Strict)
        .path("/")
        .max_age(cookie::time::Duration::ZERO)
        .build()
        .to_string()
}
