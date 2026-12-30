use crate::application::config::AttestedWorkerConfig;
use crate::domain::account_status::{AccountProbeRouteObservation, AccountSuccessScope};
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{AttestedWorkerApiStatus, AttestedWorkerRuntimeStatus};
use crate::domain::error_classifier::ErrorClassifier;
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::domain::upstream_route::{AttestedWorkerUpstreamRoute, AttestedWorkerUpstreamRouteMode};
use crate::infrastructure::http_transport::UpstreamHttpClient;
use crate::infrastructure::provider::claude::service::account::{
    ClaudeAccountProfileProbe, probe_account_profile as probe_claude_account_profile,
};
use crate::infrastructure::provider::dispatch;
use crate::infrastructure::provider::openai::service::account::{
    OpenAiAccountProfileProbe, probe_account_profile,
};
use crate::infrastructure::route_latency::measure_origin_connection;
use crate::ports::account_probe::{
    PartnerLlmAccountProbe, PartnerLlmAccountProbePort, PartnerLlmAccountProfile,
};
use primerouter_trust::PartnerCredentialPayload;
use std::time::{SystemTime, UNIX_EPOCH};
use tonic::transport::Channel;

#[derive(Clone)]
pub(crate) struct AttestedWorkerPartnerLlmAccountProbeAdapter {
    config: AttestedWorkerConfig,
    relay_channel: Channel,
}

impl AttestedWorkerPartnerLlmAccountProbeAdapter {
    pub(crate) fn new(config: AttestedWorkerConfig, relay_channel: Channel) -> Self {
        Self {
            config,
            relay_channel,
        }
    }
}

impl PartnerLlmAccountProbePort for AttestedWorkerPartnerLlmAccountProbeAdapter {
    fn account_benefits<'a>(
        &'a self,
        upstream_route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        request_fingerprint: Option<&'a RequestFingerprintContext>,
        reset_operation: Option<(&'a str, &'a str)>,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = crate::domain::error::AttestedWorkerResult<
                        crate::ports::account_probe::AccountBenefitsReport,
                    >,
                > + Send
                + 'a,
        >,
    > {
        Box::pin(async move {
            credential.validate_egress_route(&upstream_route)?;
            credential.validate_fingerprint(request_fingerprint)?;
            let proxy = credential.effective_proxy()?;
            let client = UpstreamHttpClient::new(
                &self.config,
                self.relay_channel.clone(),
                upstream_route,
                credential.llm_provider_id.clone(),
                proxy.cloned(),
            )
            .with_proxy_fence(
                credential.credential_registration_id(),
                credential.runtime_config_revision(),
            );
            let client = client.with_credential_scope(credential);
            let context = request_fingerprint.ok_or_else(|| {
                crate::domain::error::AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::AccountBenefitsFailed,
                    "query account benefits",
                    "fingerprint context unavailable",
                )
            })?;
            tokio::time::timeout(
                std::time::Duration::from_millis(
                    crate::domain::worker_runtime_policy::current()?
                        .document
                        .probe
                        .account_benefits_timeout_ms,
                ),
                crate::infrastructure::provider::account_benefits::execute(
                    &client,
                    credential,
                    context,
                    reset_operation,
                ),
            )
            .await
            .map_err(|_| {
                crate::domain::error::AttestedWorkerError::runtime_message(
                    AttestedWorkerRuntimeStatus::AccountBenefitsFailed,
                    "query account benefits",
                    "maintenance deadline exceeded",
                )
            })?
        })
    }

    fn probe_partner_credential_profile<'a>(
        &'a self,
        upstream_route: AttestedWorkerUpstreamRoute,
        llm_provider_id: &'a str,
        llm_provider_code: &'a str,
        channel_id: &'a str,
        channel_code: &'a str,
        credential: &'a PartnerCredentialPayload,
        request_fingerprint: Option<&'a RequestFingerprintContext>,
    ) -> crate::ports::account_probe::PartnerLlmAccountProbeFuture<'a> {
        Box::pin(async move {
            let proxy = match effective_payload_proxy(credential) {
                Ok(proxy) => proxy,
                Err(error) => return failed_proxy_probe(error),
            };
            let http_client = UpstreamHttpClient::new(
                &self.config,
                self.relay_channel.clone(),
                upstream_route.clone(),
                llm_provider_id.to_string(),
                proxy.cloned(),
            )
            .with_proxy_fence(
                &credential.credential_registration_id,
                credential.runtime_config_revision,
            )
            .with_api_key_execution(
                request_fingerprint.and_then(|context| context.execution.as_ref()),
            )
            .with_allowed_upstream_domains(
                credential.allowed_upstream_domains.clone(),
                credential.allowed_upstream_domains_exact
                    || request_fingerprint
                        .and_then(|context| context.execution.as_ref())
                        .is_some_and(|execution| execution.custom_endpoint),
            );
            if credential.auth_mode.is_cpa_oauth() {
                let stored =
                    crate::domain::credential::StoredPartnerCredential::for_cpa_profile_probe(
                        llm_provider_id,
                        llm_provider_code,
                        channel_id,
                        channel_code,
                        upstream_route,
                        credential,
                    );
                return crate::infrastructure::provider::cpa::probe_new_credential(&stored).await;
            }
            if credential.auth_mode == primerouter_trust::PartnerCredentialAuthMode::ApiKey
                && let Some(context) =
                    request_fingerprint.filter(|context| context.execution.is_some())
            {
                let effective_channel_code = if channel_code.trim().is_empty() {
                    DEFAULT_API_KEY_CHANNEL_CODE
                } else {
                    channel_code
                };
                let probe = crate::infrastructure::provider::api_key::probe_key(
                    &http_client,
                    channel_id,
                    llm_provider_code,
                    effective_channel_code,
                    &credential.access_token,
                    context,
                )
                .await;
                return PartnerLlmAccountProbe {
                    profile: PartnerLlmAccountProfile {
                        account_tier: AccountTierLabel::ApiKey.as_str().into(),
                        // The API Key tier identifies the credential kind, not authentication evidence.
                        account_tier_verified: probe.successful,
                        ..Default::default()
                    },
                    successful: probe.successful,
                    failure: probe.failure,
                    quota_windows: probe.quota_windows,
                    quota_windows_authoritative: probe.quota_windows_authoritative,
                    success_scope: probe.success_scope,
                    capabilities_json: probe.capabilities_json,
                    route_observation: None,
                    route_latency_millis: None,
                    connection_metrics: None,
                };
            }
            let provider =
                crate::infrastructure::provider::endpoints::provider_id_for_code(llm_provider_code)
                    .ok();
            if provider == Some(primerouter_compat_contract::ProviderId::Anthropic) {
                return claude_profile_probe_to_port(
                    probe_claude_account_profile(
                        &http_client,
                        channel_id,
                        llm_provider_code,
                        channel_code,
                        credential,
                        request_fingerprint,
                    )
                    .await,
                );
            }
            if matches!(
                provider,
                Some(
                    primerouter_compat_contract::ProviderId::Google
                        | primerouter_compat_contract::ProviderId::Antigravity
                )
            ) {
                return antigravity_profile_probe_to_port(
                    crate::infrastructure::provider::antigravity::account::probe_account_profile(
                        &http_client,
                        channel_id,
                        llm_provider_code,
                        channel_code,
                        credential,
                        request_fingerprint,
                    )
                    .await,
                );
            }
            account_profile_probe_to_port(
                probe_account_profile(
                    channel_id,
                    llm_provider_code,
                    channel_code,
                    credential,
                    &self.config.openai_account_tier,
                    &http_client,
                    request_fingerprint,
                )
                .await,
            )
        })
    }

    fn probe_stored_partner_llm_account<'a>(
        &'a self,
        upstream_route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        request_fingerprint: Option<&'a RequestFingerprintContext>,
        progress: Option<&'a dyn crate::ports::probe_progress::ProbeProgress>,
    ) -> crate::ports::account_probe::PartnerLlmAccountProbeFuture<'a> {
        Box::pin(async move {
            if let Err(error) = credential.validate_egress_route(&upstream_route) {
                return failed_route_probe(error, None);
            }
            if let Err(error) = credential.validate_fingerprint(request_fingerprint) {
                return failed_route_probe(error, None);
            }
            let timeout_route_observation =
                attempted_route_observation(credential, &upstream_route);
            let timeout = crate::domain::worker_runtime_policy::current()
                .expect("Worker runtime policy must remain available")
                .document
                .probe
                .account_maintenance_timeout_ms;
            match tokio::time::timeout(
                std::time::Duration::from_millis(timeout),
                probe_stored_account(
                    &self.config,
                    &self.relay_channel,
                    upstream_route,
                    credential,
                    request_fingerprint,
                    progress,
                ),
            )
            .await
            {
                Ok(report) => report,
                Err(_) => failed_route_probe(
                    crate::domain::error::AttestedWorkerError::runtime_message(
                        AttestedWorkerRuntimeStatus::AccountMaintenanceProbeTimedOut,
                        "probe partner LLM account",
                        format!("maintenance probe exceeded {timeout} milliseconds"),
                    ),
                    Some(timeout_route_observation),
                ),
            }
        })
    }

    fn refresh_stored_partner_llm_account_usage<'a>(
        &'a self,
        upstream_route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        request_fingerprint: Option<&'a RequestFingerprintContext>,
    ) -> crate::ports::account_probe::PartnerLlmAccountProbeFuture<'a> {
        Box::pin(async move {
            if let Err(error) = credential.validate_egress_route(&upstream_route) {
                return failed_route_probe(error, None);
            }
            if let Err(error) = credential.validate_fingerprint(request_fingerprint) {
                return failed_route_probe(error, None);
            }
            let effective_proxy = match credential.effective_proxy() {
                Ok(proxy) => proxy,
                Err(error) => return failed_proxy_probe(error),
            };
            let http_client = UpstreamHttpClient::new(
                &self.config,
                self.relay_channel.clone(),
                upstream_route,
                credential.llm_provider_id.clone(),
                effective_proxy.cloned(),
            )
            .with_proxy_fence(
                credential.credential_registration_id(),
                credential.runtime_config_revision(),
            )
            .with_api_key_execution(
                request_fingerprint.and_then(|context| context.execution.as_ref()),
            );
            let http_client = http_client.with_credential_scope(credential);
            // Subscription matching uses the stored tier, not the usage response.
            let subscription_query = async {
                if !credential.auth_mode.is_codex_subscription_token() {
                    return Ok(None);
                }
                let payload = credential.credential_payload();
                let account_id = payload
                    .account_id
                    .as_deref()
                    .unwrap_or(credential.upstream_account_id.as_str());
                let context = request_fingerprint.expect("validated Codex fingerprint");
                crate::infrastructure::provider::openai::service::subscription::query_subscription(
                    &http_client,
                    &payload,
                    &credential.account_tier,
                    account_id,
                    context,
                )
                .await
            };
            let (usage, subscription) = tokio::join!(
                dispatch::probe_account_usage(&http_client, credential, request_fingerprint),
                subscription_query,
            );
            let subscription = match subscription {
                Ok(subscription) => subscription,
                Err(error) => return failed_route_probe(error, None),
            };
            let Some(usage) = usage else {
                return PartnerLlmAccountProbe {
                    profile: PartnerLlmAccountProfile::default(),
                    successful: false,
                    failure: Some(ErrorClassifier::classify_status(
                        AttestedWorkerApiStatus::UpstreamUsageEndpointUnsupported,
                        String::new(),
                    )),
                    quota_windows: Vec::new(),
                    quota_windows_authoritative: false,
                    success_scope: AccountSuccessScope::Full,
                    capabilities_json: None,
                    route_observation: None,
                    route_latency_millis: None,
                    connection_metrics: None,
                };
            };
            let subscription = if usage.successful { subscription } else { None };
            PartnerLlmAccountProbe {
                // Usage refresh does not replace profile/tier observations.
                profile: PartnerLlmAccountProfile {
                    project_id: usage.project_id,
                    subscription,
                    ..Default::default()
                },
                successful: usage.successful,
                failure: usage.failure,
                quota_windows: usage.quota_windows,
                quota_windows_authoritative: usage.quota_windows_authoritative,
                success_scope: usage.success_scope,
                capabilities_json: usage.capabilities_json,
                route_observation: None,
                route_latency_millis: None,
                connection_metrics: None,
            }
        })
    }
}

async fn probe_stored_account(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    upstream_route: AttestedWorkerUpstreamRoute,
    credential: &StoredPartnerCredential,
    request_fingerprint: Option<&RequestFingerprintContext>,
    progress: Option<&dyn crate::ports::probe_progress::ProbeProgress>,
) -> PartnerLlmAccountProbe {
    use crate::ports::probe_progress::{ProbeStage, ProbeState, finish, report};
    let via_partner = upstream_route.mode == AttestedWorkerUpstreamRouteMode::Partner;
    report(progress, ProbeStage::Egress, ProbeState::Running).await;
    let payload = credential.credential_payload();
    let effective_proxy = match credential.effective_proxy() {
        Ok(proxy) => proxy,
        Err(error) => {
            let mut report = failed_proxy_probe(error);
            let proxy = payload
                .proxy
                .as_ref()
                .expect("effective proxy validation only fails for configured proxies");
            report.route_observation = Some(AccountProbeRouteObservation::ProxyAttempted {
                display_name: proxy.display_name.clone(),
                via_partner,
            });
            finish(progress, ProbeStage::Egress, false, report.failure.as_ref()).await;
            return report;
        }
    };
    let http_client = UpstreamHttpClient::new(
        config,
        relay_channel.clone(),
        upstream_route.clone(),
        credential.llm_provider_id.clone(),
        effective_proxy.cloned(),
    )
    .with_proxy_fence(
        credential.credential_registration_id(),
        credential.runtime_config_revision(),
    )
    .with_api_key_execution(
        request_fingerprint.and_then(|context| context.execution.as_ref()),
    );
    let http_client = http_client.with_credential_scope(credential);
    let proxy_observation = if let Some(proxy) = effective_proxy {
        match crate::infrastructure::egress::observe_upstream(&http_client).await {
            Ok(observation) => Some(observation),
            Err(error) => {
                let failed = failed_egress_probe(error, proxy.display_name.clone(), via_partner);
                finish(progress, ProbeStage::Egress, false, failed.failure.as_ref()).await;
                return failed;
            }
        }
    } else {
        None
    };
    let route_observation = match (effective_proxy, proxy_observation.as_ref()) {
        (Some(proxy), Some(observation)) => AccountProbeRouteObservation::ProxyVerified {
            display_name: proxy.display_name.clone(),
            observation: observation.clone(),
            via_partner,
        },
        (None, None) => AccountProbeRouteObservation::direct(&upstream_route.mode),
        _ => unreachable!("proxy egress observation matches the effective proxy"),
    };
    let routed_fingerprint = match (request_fingerprint.cloned(), proxy_observation.as_ref()) {
        (Some(context), Some(_)) if payload.auth_mode.is_cpa_oauth() => Some(context),
        (Some(context), Some(observation)) => {
            match context.derive_route_context(
                &observation.timezone,
                observation.verified_at_unix_millis,
            ) {
                Ok(context) => Some(context),
                Err(error) => return failed_route_probe(error, Some(route_observation)),
            }
        }
        (context, None) => context,
        (None, Some(_)) => None,
    };
    let request_fingerprint = routed_fingerprint.as_ref();
    let route_timeout = crate::domain::worker_runtime_policy::current()
        .expect("Worker runtime policy must remain available")
        .document
        .probe
        .route_latency_timeout_ms;
    let connection_metrics = tokio::time::timeout(
        std::time::Duration::from_millis(route_timeout),
        measure_origin_connection(&http_client, credential, request_fingerprint),
    )
    .await
    .ok()
    .flatten();
    report(
        progress,
        ProbeStage::Egress,
        if proxy_observation.is_some() {
            ProbeState::Succeeded
        } else {
            ProbeState::Skipped
        },
    )
    .await;
    report(progress, ProbeStage::Authorization, ProbeState::Running).await;
    let profile_probe = if payload.auth_mode.is_cpa_oauth() {
        crate::infrastructure::provider::cpa::probe_credential(credential).await
    } else if payload.auth_mode == primerouter_trust::PartnerCredentialAuthMode::ApiKey
        && request_fingerprint.is_some_and(|context| context.execution.is_some())
    {
        let probe = crate::infrastructure::provider::api_key::probe(
            &http_client,
            credential,
            request_fingerprint.expect("execution context"),
        )
        .await;
        PartnerLlmAccountProbe {
            profile: PartnerLlmAccountProfile {
                account_tier: AccountTierLabel::ApiKey.as_str().into(),
                // Authentication strength is carried separately in success_scope and capabilities.
                account_tier_verified: probe.successful,
                ..Default::default()
            },
            successful: probe.successful,
            failure: probe.failure,
            quota_windows: probe.quota_windows,
            quota_windows_authoritative: probe.quota_windows_authoritative,
            success_scope: probe.success_scope,
            capabilities_json: probe.capabilities_json,
            route_observation: None,
            route_latency_millis: None,
            connection_metrics: None,
        }
    } else if crate::infrastructure::provider::endpoints::provider_id_for_code(
        &credential.llm_provider_code,
    )
    .ok()
        == Some(primerouter_compat_contract::ProviderId::Anthropic)
    {
        claude_profile_probe_to_port(
            probe_claude_account_profile(
                &http_client,
                &credential.channel_id,
                &credential.llm_provider_code,
                &credential.channel_code,
                &payload,
                request_fingerprint,
            )
            .await,
        )
    } else if matches!(
        crate::infrastructure::provider::endpoints::provider_id_for_code(
            &credential.llm_provider_code
        )
        .ok(),
        Some(
            primerouter_compat_contract::ProviderId::Google
                | primerouter_compat_contract::ProviderId::Antigravity
        )
    ) {
        antigravity_profile_probe_to_port(
            crate::infrastructure::provider::antigravity::account::probe_account_profile(
                &http_client,
                &credential.channel_id,
                &credential.llm_provider_code,
                &credential.channel_code,
                &payload,
                request_fingerprint,
            )
            .await,
        )
    } else {
        account_profile_probe_to_port(
            probe_account_profile(
                &credential.channel_id,
                &credential.llm_provider_code,
                &credential.channel_code,
                &payload,
                &config.openai_account_tier,
                &http_client,
                request_fingerprint,
            )
            .await,
        )
    };
    let mut report = profile_probe;
    report.route_observation = Some(route_observation);
    report.route_latency_millis = connection_metrics
        .as_ref()
        .and_then(|metrics| metrics.upstream_connect_millis);
    report.connection_metrics = connection_metrics;
    if report.successful
        && report.success_scope == AccountSuccessScope::Connectivity
    {
        crate::ports::probe_progress::report(
            progress,
            ProbeStage::Authorization,
            ProbeState::Skipped,
        )
        .await;
    } else {
        finish(
            progress,
            ProbeStage::Authorization,
            report.successful,
            report.failure.as_ref(),
        )
        .await;
    }
    if !report.successful {
        return report;
    }
    if (payload.auth_mode == primerouter_trust::PartnerCredentialAuthMode::ApiKey
        && request_fingerprint.is_some_and(|context| context.execution.is_some()))
        || payload.auth_mode.is_cpa_oauth()
    {
        crate::ports::probe_progress::report(progress, ProbeStage::Quota, ProbeState::Skipped)
            .await;
        crate::ports::probe_progress::report(
            progress,
            ProbeStage::Capabilities,
            if report.success_scope == AccountSuccessScope::Connectivity {
                ProbeState::Skipped
            } else {
                ProbeState::Succeeded
            },
        )
        .await;
        return report;
    }
    if !should_probe_upstream_account(&credential.llm_provider_code, &payload, request_fingerprint)
    {
        return report;
    }
    if let Some(upstream_probe) = dispatch::probe_account(
        &http_client,
        credential,
        request_fingerprint,
        progress,
    )
    .await
    {
        apply_current_account_tier_observation(&mut report, &upstream_probe);
        report.successful = upstream_probe.successful;
        report.failure = upstream_probe.failure;
        report.quota_windows = upstream_probe.quota_windows;
        report.quota_windows_authoritative = upstream_probe.quota_windows_authoritative;
        report.success_scope = upstream_probe.success_scope;
        report.capabilities_json = upstream_probe.capabilities_json;
        if upstream_probe.project_id.is_some() {
            report.profile.project_id = upstream_probe.project_id;
        }
    }
    report
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum AccountTierLabel {
    ApiKey,
    Free,
}

impl AccountTierLabel {
    const fn as_str(self) -> &'static str {
        match self {
            Self::ApiKey => "api_key",
            Self::Free => "free",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "api_key" => Some(Self::ApiKey),
            "free" => Some(Self::Free),
            _ => None,
        }
    }
}

const DEFAULT_API_KEY_CHANNEL_CODE: &str = "api_key";

fn apply_current_account_tier_observation(
    report: &mut PartnerLlmAccountProbe,
    upstream_probe: &crate::infrastructure::provider::shared::UpstreamAccountProbe,
) {
    if !upstream_probe.successful {
        return;
    }
    let Some(account_tier) = upstream_probe
        .observed_account_tier
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return;
    };
    if AccountTierLabel::parse(account_tier) == Some(AccountTierLabel::Free) {
        report.profile.subscription = None;
    }
    report.profile.account_tier = account_tier.to_string();
    report.profile.account_tier_verified = true;
}

fn attempted_route_observation(
    credential: &StoredPartnerCredential,
    upstream_route: &AttestedWorkerUpstreamRoute,
) -> AccountProbeRouteObservation {
    credential.credential_payload().proxy.as_ref().map_or_else(
        || AccountProbeRouteObservation::direct(&upstream_route.mode),
        |proxy| AccountProbeRouteObservation::ProxyAttempted {
            display_name: proxy.display_name.clone(),
            via_partner: upstream_route.mode == AttestedWorkerUpstreamRouteMode::Partner,
        },
    )
}

fn effective_payload_proxy(
    credential: &PartnerCredentialPayload,
) -> crate::domain::error::AttestedWorkerResult<Option<&primerouter_trust::PartnerProxyConfig>> {
    let Some(proxy) = credential.proxy.as_ref() else {
        return Ok(None);
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| {
            crate::domain::error::AttestedWorkerError::proxy_unavailable(&proxy.display_name, error)
        })?
        .as_secs();
    proxy.effective_proxy(now).map_err(|error| {
        crate::domain::error::AttestedWorkerError::proxy_unavailable(&proxy.display_name, error)
    })
}

fn failed_proxy_probe(error: crate::domain::error::AttestedWorkerError) -> PartnerLlmAccountProbe {
    let quota_windows = ErrorClassifier::quota_windows_from_worker_error(&error);
    let decision = ErrorClassifier::classify_worker_error(&error);
    PartnerLlmAccountProbe {
        profile: PartnerLlmAccountProfile::default(),
        successful: false,
        failure: Some(decision),
        quota_windows,
        quota_windows_authoritative: false,
        success_scope: AccountSuccessScope::Auth,
        capabilities_json: None,
        route_observation: None,
        route_latency_millis: None,
        connection_metrics: None,
    }
}

fn failed_egress_probe(
    error: crate::domain::error::AttestedWorkerError,
    proxy_display_name: String,
    via_partner: bool,
) -> PartnerLlmAccountProbe {
    let mut report = failed_proxy_probe(error);
    report.route_observation = Some(AccountProbeRouteObservation::ProxyAttempted {
        display_name: proxy_display_name,
        via_partner,
    });
    report
}

fn failed_route_probe(
    error: crate::domain::error::AttestedWorkerError,
    route_observation: Option<AccountProbeRouteObservation>,
) -> PartnerLlmAccountProbe {
    let mut report = failed_proxy_probe(error);
    report.route_observation = route_observation;
    report
}

fn antigravity_profile_probe_to_port(
    probe: crate::infrastructure::provider::antigravity::account::AntigravityAccountProfileProbe,
) -> PartnerLlmAccountProbe {
    let account_tier_verified = probe.successful && !probe.profile.account_tier.trim().is_empty();
    let successful = probe.successful && account_tier_verified;
    let failure = if probe.successful && !account_tier_verified {
        Some(ErrorClassifier::classify_status(
            AttestedWorkerApiStatus::Runtime(AttestedWorkerRuntimeStatus::PartnerAccountTierMissing),
            String::new(),
        ))
    } else {
        probe.failure
    };
    PartnerLlmAccountProbe {
        profile: PartnerLlmAccountProfile {
            account_tier: probe.profile.account_tier,
            account_tier_verified,
            email: probe.profile.email,
            project_id: probe.profile.project_id,
            ..Default::default()
        },
        successful,
        failure,
        quota_windows: Vec::new(),
        quota_windows_authoritative: false,
        success_scope: AccountSuccessScope::Auth,
        capabilities_json: probe.capabilities_json,
        route_observation: None,
        route_latency_millis: None,
        connection_metrics: None,
    }
}

fn claude_profile_probe_to_port(probe: ClaudeAccountProfileProbe) -> PartnerLlmAccountProbe {
    let account_tier_verified = probe.successful && !probe.profile.account_tier.trim().is_empty();
    let successful = probe.successful && account_tier_verified;
    let failure = if probe.successful && !account_tier_verified {
        Some(ErrorClassifier::classify_status(
            AttestedWorkerApiStatus::Runtime(AttestedWorkerRuntimeStatus::PartnerAccountTierMissing),
            String::new(),
        ))
    } else {
        probe.failure
    };
    PartnerLlmAccountProbe {
        profile: PartnerLlmAccountProfile {
            account_tier: probe.profile.account_tier,
            account_tier_verified,
            email: probe.profile.email,
            organization_id: probe.profile.organization_id,
            organization_role: probe.profile.organization_role,
            rate_limit_tier: probe.profile.rate_limit_tier,
            ..Default::default()
        },
        successful,
        failure,
        quota_windows: Vec::new(),
        quota_windows_authoritative: false,
        success_scope: AccountSuccessScope::Auth,
        capabilities_json: None,
        route_observation: None,
        route_latency_millis: None,
        connection_metrics: None,
    }
}

fn account_profile_probe_to_port(probe: OpenAiAccountProfileProbe) -> PartnerLlmAccountProbe {
    let account_tier_verified =
        probe.account_tier_verified && !probe.profile.account_tier.trim().is_empty();
    let successful = probe.successful && account_tier_verified;
    let failure = if probe.successful && !account_tier_verified {
        Some(ErrorClassifier::classify_status(
            AttestedWorkerApiStatus::Runtime(AttestedWorkerRuntimeStatus::PartnerAccountTierMissing),
            String::new(),
        ))
    } else {
        probe.failure
    };
    PartnerLlmAccountProbe {
        profile: PartnerLlmAccountProfile {
            account_tier: probe.profile.account_tier,
            account_tier_verified,
            email: probe.profile.email,
            subscription: probe.profile.subscription.clone(),
            ..Default::default()
        },
        successful,
        failure,
        quota_windows: Vec::new(),
        quota_windows_authoritative: false,
        success_scope: AccountSuccessScope::Auth,
        capabilities_json: None,
        route_observation: None,
        route_latency_millis: None,
        connection_metrics: None,
    }
}

fn should_probe_upstream_account(
    llm_provider_code: &str,
    credential: &PartnerCredentialPayload,
    request_fingerprint: Option<&RequestFingerprintContext>,
) -> bool {
    if credential.auth_mode.is_claude_oauth_token() && request_fingerprint.is_none() {
        return false;
    }
    if credential.auth_mode == primerouter_trust::PartnerCredentialAuthMode::AntigravityOAuth
        && request_fingerprint.is_none()
    {
        return false;
    }
    if credential.auth_mode.is_codex_subscription_token()
        && !request_fingerprint.is_some_and(|context| context.is_codex())
    {
        return false;
    }
    matches!(
        crate::infrastructure::provider::endpoints::provider_id_for_code(llm_provider_code).ok(),
        Some(
            primerouter_compat_contract::ProviderId::OpenAi
                | primerouter_compat_contract::ProviderId::Anthropic
                | primerouter_compat_contract::ProviderId::Google
                | primerouter_compat_contract::ProviderId::Antigravity
        )
    )
}
