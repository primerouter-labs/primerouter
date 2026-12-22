use crate::application::config::AttestedWorkerConfig;
use crate::domain::compatibility::PinnedFingerprintBundle;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::infrastructure::http_transport::{UpstreamHttpClient, UpstreamHttpRequest};
use crate::infrastructure::provider::fingerprint::{
    codex::{codex_oauth_refresh_endpoint, codex_resolved_endpoint},
    headers_from_resolved,
};
use crate::ports::oauth_refresh::OAuthRefreshOutcome;
use primerouter_compat_contract::auxiliary::{AuxiliaryOperation, EndpointParams};
use primerouter_trust::PartnerCredentialRefreshOwner;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tonic::transport::Channel;

pub(super) async fn refresh(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    context: Option<&RequestFingerprintContext>,
    emit_refresh_event: bool,
) -> AttestedWorkerResult<OAuthRefreshOutcome> {
    let context = context.ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CodexFingerprintContextMissing,
            "refresh Codex OAuth credential",
            "the bound account fingerprint context is required",
        )
    })?;
    let refresh_token = super::response::require_refresh_token(credential)?;
    let started = Instant::now();
    let (result, http_status) = exchange_with_reason_and_status(
        http,
        &credential.channel_id,
        &credential.llm_provider_code,
        &credential.channel_code,
        refresh_token,
        "proactive_expiry",
        Some(context),
        |request| request.fingerprint_pool_partition_for_credential(credential),
    )
    .await;
    if emit_refresh_event
        && credential.refresh_owner() != PartnerCredentialRefreshOwner::OfficialClient
    {
        let duration_ms = started.elapsed().as_millis() as u64;
        let (ok, credential_invalidated, telemetry_credential) = match &result {
            Ok(OAuthRefreshOutcome::Refreshed(tokens)) => {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                (
                    true,
                    false,
                    credential.with_refreshed_access_token(
                        tokens.access_token.clone(),
                        now.saturating_add(tokens.expires_in_seconds.max(1)),
                    ),
                )
            }
            Ok(OAuthRefreshOutcome::Rejected(rejection)) => (
                false,
                crate::application::oauth_refresh::is_credential_invalidating_rejection(
                    rejection.failure_status,
                ),
                credential.clone(),
            ),
            Err(_) => (false, false, credential.clone()),
        };
        crate::infrastructure::compat_session::on_oauth_token_refreshed(
            worker_config,
            relay_channel,
            &telemetry_credential,
            Some(context),
            duration_ms,
            ok,
            http_status,
            credential_invalidated,
        );
    }
    result
}

pub(super) async fn exchange(
    http: &UpstreamHttpClient,
    channel_id: &str,
    provider: &str,
    channel: &str,
    refresh_token: &str,
    context: Option<&RequestFingerprintContext>,
    partition: impl FnOnce(UpstreamHttpRequest) -> UpstreamHttpRequest + Send,
) -> AttestedWorkerResult<OAuthRefreshOutcome> {
    exchange_with_reason_and_status(
        http,
        channel_id,
        provider,
        channel,
        refresh_token,
        "forced",
        context,
        partition,
    )
    .await
    .0
}

#[allow(clippy::too_many_arguments)]
async fn exchange_with_reason_and_status(
    http: &UpstreamHttpClient,
    channel_id: &str,
    provider: &str,
    channel: &str,
    refresh_token: &str,
    refresh_reason: &str,
    context: Option<&RequestFingerprintContext>,
    partition: impl FnOnce(UpstreamHttpRequest) -> UpstreamHttpRequest + Send,
) -> (AttestedWorkerResult<OAuthRefreshOutcome>, Option<u16>) {
    let pinned = match context {
        Some(context) => match context.pinned_compatibility() {
            Ok(pinned) => pinned,
            Err(error) => return (Err(error), None),
        },
        None => match PinnedFingerprintBundle::current() {
            Ok(pinned) => pinned,
            Err(error) => return (Err(error), None),
        },
    };
    let (resolved, headers, transport) = match context {
        Some(context) => {
            let (resolved, transport) = match codex_resolved_endpoint(
                context,
                AuxiliaryOperation::OAuthRefresh,
                None,
                EndpointParams::default(),
            ) {
                Ok(pair) => pair,
                Err(error) => return (Err(error), None),
            };
            let headers = match headers_from_resolved(&resolved, None, None, None) {
                Ok(headers) => headers,
                Err(error) => return (Err(error), None),
            };
            (resolved, headers, transport)
        }
        None => match codex_oauth_refresh_endpoint(&pinned) {
            Ok(triple) => triple,
            Err(error) => return (Err(error), None),
        },
    };
    let Some(client_config) = resolved.oauth_client else {
        return (
            Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::OAuthRefreshRequestBuildFailed,
                "configure Codex OAuth client",
                "Codex OAuth client configuration is missing in active bundle",
            )),
            None,
        );
    };
    let token_url = client_config
        .token_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or(resolved.url);
    let request = match UpstreamHttpRequest::post(token_url)
        .headers(headers)
        .json(&serde_json::json!({
            "client_id": client_config.client_id,
            "grant_type": "refresh_token",
            "refresh_reason": refresh_reason,
            "refresh_token": refresh_token,
        })) {
        Ok(request) => partition(request.transport_profile(transport)),
        Err(error) => return (Err(error), None),
    };
    let response = match http.send(request).await {
        Ok(response) => response,
        Err(error) => {
            let status = error.upstream_status_code();
            return (Err(error), status);
        }
    };
    let status = response.status();
    let decoded = super::refresh_response(
        response,
        super::response::OAuthProvider::Codex,
        channel_id,
        provider,
        channel,
        Some(refresh_token),
        Some(&pinned),
    )
    .await;
    (decoded, Some(status))
}
