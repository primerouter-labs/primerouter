use super::{
    context::{PartnerRequestContext, PartnerWebState},
    error::PartnerWebError,
    response::{ApiError, ApiResult, ok},
};
use crate::{
    application::local_login::LocalLoginUseCases,
    domain::{
        error::PartnerClientApiStatus,
        local_login::{LocalLoginProvider, LocalLoginRenewalView, LocalLoginView},
    },
};
use axum::{Extension, Json, extract::State, http::HeaderMap};
use serde::Deserialize;
use std::sync::Arc;

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len() && openssl::memcmp::eq(left, right)
}

async fn authorize(
    state: &PartnerWebState,
    _context: &PartnerRequestContext,
    headers: &HeaderMap,
) -> Result<Arc<LocalLoginUseCases>, ApiError> {
    if state.desktop_capability.as_deref().is_none_or(|expected| {
        headers
            .get("x-primerouter-desktop")
            .and_then(|h| h.to_str().ok())
            .is_none_or(|provided| !constant_time_eq(provided.as_bytes(), expected.as_bytes()))
    }) {
        return Err(ApiError::new(
            PartnerClientApiStatus::LocalLoginForbidden,
            "Desktop authorization is required",
        ));
    }
    state.local_login.clone().ok_or_else(|| {
        ApiError::new(
            PartnerClientApiStatus::LocalLoginMonitorUnavailable,
            "Local login discovery is waiting for the desktop monitor",
        )
    })
}

pub async fn discover(
    State(state): State<PartnerWebState>,
    Extension(context): Extension<PartnerRequestContext>,
    headers: HeaderMap,
) -> ApiResult<Vec<LocalLoginView>> {
    let service = authorize(&state, &context, &headers).await?;
    let result = tokio::task::spawn_blocking(move || service.discover(&context.config))
        .await
        .map_err(ApiError::task_join_failed)?
        .map_err(PartnerWebError::from)?;
    Ok(ok(result))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectRequest {
    egress_source: Option<primerouter_trust::PartnerAccountEgressSource>,
    proxy_id: Option<String>,
    provider: LocalLoginProvider,
    source_id: String,
    identity: String,
    #[serde(default)]
    confirmed_allowed_upstream_domains: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderRequest {
    provider: LocalLoginProvider,
}

pub async fn inspect(
    State(state): State<PartnerWebState>,
    Extension(context): Extension<PartnerRequestContext>,
    headers: HeaderMap,
    Json(request): Json<ProviderRequest>,
) -> ApiResult<LocalLoginView> {
    let service = authorize(&state, &context, &headers).await?;
    let result =
        tokio::task::spawn_blocking(move || service.inspect(&context.config, request.provider))
            .await
            .map_err(ApiError::task_join_failed)?
            .map_err(PartnerWebError::from)?;
    Ok(ok(result))
}

pub async fn connect(
    State(state): State<PartnerWebState>,
    Extension(context): Extension<PartnerRequestContext>,
    headers: HeaderMap,
    Json(request): Json<ConnectRequest>,
) -> ApiResult<()> {
    let service = authorize(&state, &context, &headers).await?;
    tokio::task::spawn_blocking(move || {
        let config = context.account_use_cases.with_account_egress(
            context.config,
            request
                .egress_source
                .unwrap_or(primerouter_trust::PartnerAccountEgressSource::PartnerClient),
            request.proxy_id.as_deref(),
            None,
        )?;
        service.connect(
            &config,
            request.provider,
            request.source_id,
            request.identity,
            request.confirmed_allowed_upstream_domains,
        )
    })
    .await
    .map_err(ApiError::task_join_failed)?
    .map_err(PartnerWebError::from)?;
    Ok(ok(()))
}

pub async fn disconnect(
    State(state): State<PartnerWebState>,
    Extension(context): Extension<PartnerRequestContext>,
    headers: HeaderMap,
    Json(request): Json<ProviderRequest>,
) -> ApiResult<()> {
    let service = authorize(&state, &context, &headers).await?;
    tokio::task::spawn_blocking(move || service.disconnect(&context.config, request.provider))
        .await
        .map_err(ApiError::task_join_failed)?
        .map_err(PartnerWebError::from)?;
    Ok(ok(()))
}

pub async fn renew(
    State(state): State<PartnerWebState>,
    Extension(context): Extension<PartnerRequestContext>,
    headers: HeaderMap,
    Json(request): Json<ProviderRequest>,
) -> ApiResult<LocalLoginRenewalView> {
    let service = authorize(&state, &context, &headers).await?;
    let view = tokio::task::spawn_blocking(move || {
        service.renew_login(&context.config, request.provider, true)
    })
    .await
    .map_err(ApiError::task_join_failed)?
    .map_err(PartnerWebError::from)?;
    Ok(ok(view))
}
