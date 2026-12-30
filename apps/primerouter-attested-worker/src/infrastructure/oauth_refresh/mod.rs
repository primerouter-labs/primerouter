mod antigravity;
mod claude;
mod codex;
mod response;

use crate::application::config::AttestedWorkerConfig;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use crate::infrastructure::http_transport::UpstreamHttpClient;
use crate::ports::oauth_refresh::{
    ImportedOAuthCredential, OAuthCredentialImportFuture, OAuthRefreshFuture, OAuthRefreshOutcome,
    OAuthRefreshRejection, PartnerOAuthRefreshPort,
};
use primerouter_trust::PartnerCredentialAuthMode;
use tonic::transport::Channel;

pub(crate) struct UpstreamPartnerOAuthRefreshAdapter {
    config: AttestedWorkerConfig,
    relay_channel: Channel,
}

impl UpstreamPartnerOAuthRefreshAdapter {
    pub(crate) fn new(config: AttestedWorkerConfig, relay_channel: Channel) -> Self {
        Self {
            config,
            relay_channel,
        }
    }
}

impl PartnerOAuthRefreshPort for UpstreamPartnerOAuthRefreshAdapter {
    fn import_codex_refresh_token<'a>(
        &'a self,
        llm_provider_id: &'a str,
        operation_id: &'a str,
        refresh_token: &'a str,
        allowed_upstream_domains: &'a [String],
    ) -> OAuthRefreshFuture<'a> {
        Box::pin(async move {
            let http = UpstreamHttpClient::new(
                &self.config,
                self.relay_channel.clone(),
                AttestedWorkerUpstreamRoute::attested_worker(),
                llm_provider_id.to_owned(),
                None,
            )
            .with_allowed_upstream_domains(allowed_upstream_domains.to_vec(), false);
            codex::exchange(
                &http,
                "",
                primerouter_compat_contract::ProviderId::OpenAi.as_str(),
                primerouter_compat_contract::ChannelKind::Codex.as_str(),
                refresh_token,
                None,
                |request| request.fingerprint_pool_partition(format!("codex-import:{operation_id}")),
            )
            .await
        })
    }

    fn import_oauth_credential<'a>(
        &'a self,
        llm_provider_id: &'a str,
        llm_provider_code: &'a str,
        route: AttestedWorkerUpstreamRoute,
        proxy: Option<primerouter_trust::PartnerProxyConfig>,
        operation_id: &'a str,
        access_token: Option<&'a str>,
        refresh_token: Option<&'a str>,
        allowed_upstream_domains: &'a [String],
    ) -> OAuthCredentialImportFuture<'a> {
        Box::pin(async move {
            let http = UpstreamHttpClient::new(
                &self.config,
                self.relay_channel.clone(),
                route,
                llm_provider_id.to_owned(),
                proxy,
            )
            .with_proxy_fence(operation_id, 1)
            .with_allowed_upstream_domains(allowed_upstream_domains.to_vec(), false);
            match primerouter_compat_contract::ProviderId::parse(llm_provider_code) {
                Some(primerouter_compat_contract::ProviderId::OpenAi) => {
                    let rt = refresh_token.ok_or_else(|| {
                        AttestedWorkerError::runtime_message(
                            AttestedWorkerRuntimeStatus::OAuthRefreshTokenMissing,
                            "import OpenAI OAuth credential",
                            "refresh token is missing",
                        )
                    })?;
                    let tokens = match codex::exchange(
                        &http,
                        "",
                        primerouter_compat_contract::ProviderId::OpenAi.as_str(),
                        primerouter_compat_contract::ChannelKind::Codex.as_str(),
                        rt,
                        None,
                        |request| {
                            request
                                .fingerprint_pool_partition(format!("oauth-import:{operation_id}"))
                        },
                    )
                    .await?
                    {
                        OAuthRefreshOutcome::Refreshed(tokens) => tokens,
                        OAuthRefreshOutcome::Rejected(rejection) => {
                            return Err(rejection_to_error(
                                primerouter_compat_contract::ProviderId::OpenAi.as_str(),
                                rejection,
                            ));
                        }
                    };
                    let resolved_refresh = tokens
                        .refresh_token
                        .as_deref()
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| rt.to_owned());
                    Ok(ImportedOAuthCredential {
                        access_token: tokens.access_token,
                        refresh_token: Some(resolved_refresh),
                        id_token: tokens.id_token,
                        expires_in: Some(tokens.expires_in_seconds),
                        account_id: None,
                        email: None,
                        organization_id: None,
                        rate_limit_tier: None,
                    })
                }
                Some(primerouter_compat_contract::ProviderId::Anthropic) => {
                    claude::import_credential(&http, operation_id, access_token, refresh_token)
                        .await
                }
                Some(primerouter_compat_contract::ProviderId::Antigravity) => {
                    antigravity::import_credential(&http, operation_id, access_token, refresh_token)
                        .await
                }
                _ => Err(AttestedWorkerError::UnsupportedLlmProvider {
                    llm_provider_code: llm_provider_code.to_owned(),
                    realtime: false,
                }),
            }
        })
    }

    fn refresh<'a>(
        &'a self,
        upstream_route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        context: Option<&'a crate::domain::request_fingerprint::RequestFingerprintContext>,
        emit_refresh_event: bool,
    ) -> OAuthRefreshFuture<'a> {
        Box::pin(async move {
            credential.validate_egress_route(&upstream_route)?;
            if credential.is_cpa_oauth() {
                return crate::infrastructure::provider::cpa::refresh_credential(credential).await;
            }
            let proxy = credential.effective_proxy()?.cloned();
            let http = UpstreamHttpClient::new(
                &self.config,
                self.relay_channel.clone(),
                upstream_route,
                credential.llm_provider_id.clone(),
                proxy,
            )
            .with_proxy_fence(
                credential.credential_registration_id(),
                credential.runtime_config_revision(),
            )
            .with_credential_scope(credential);
            match credential.auth_mode {
                PartnerCredentialAuthMode::Codex => {
                    codex::refresh(
                        &self.config,
                        &self.relay_channel,
                        &http,
                        credential,
                        context,
                        emit_refresh_event,
                    )
                    .await
                }
                PartnerCredentialAuthMode::ClaudeOAuth => {
                    claude::refresh(
                        &self.config,
                        &self.relay_channel,
                        &http,
                        credential,
                        context,
                        emit_refresh_event,
                    )
                    .await
                }
                PartnerCredentialAuthMode::AntigravityOAuth => {
                    antigravity::refresh(
                        &self.config,
                        &self.relay_channel,
                        &http,
                        credential,
                        context,
                        emit_refresh_event,
                    )
                    .await
                }
                _ => Err(AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::OAuthRefreshModeUnsupported,
                    "dispatch OAuth credential refresh",
                    "credential auth mode does not support refresh",
                )),
            }
        })
    }
}

pub(super) async fn refresh_response(
    response: crate::infrastructure::http_transport::UpstreamHttpResponse,
    provider: response::OAuthProvider,
    channel_id: &str,
    provider_code: &str,
    channel_code: &str,
    secret_to_redact: Option<&str>,
    pinned: Option<&crate::domain::compatibility::PinnedFingerprintBundle>,
) -> AttestedWorkerResult<OAuthRefreshOutcome> {
    response::decode(
        response,
        provider,
        channel_id,
        provider_code,
        channel_code,
        secret_to_redact,
        pinned,
    )
    .await
}

pub(super) fn rejection_to_error(
    provider: &str,
    rejection: OAuthRefreshRejection,
) -> AttestedWorkerError {
    AttestedWorkerError::from_decision_http(
        provider,
        rejection.failure_status,
        rejection
            .upstream_error_description
            .unwrap_or_else(|| "OAuth refresh was rejected".into()),
        rejection.failure,
        Vec::new(),
    )
}
