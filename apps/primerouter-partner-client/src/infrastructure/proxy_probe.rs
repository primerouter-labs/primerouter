use primerouter_core::protocol::ProviderId;
use primerouter_trust::PartnerProxyConfig;
use serde::Deserialize;
use std::time::{Duration, Instant};
use url::Url;

use crate::domain::error::{PartnerClientApiStatus, PartnerClientError};
use crate::domain::proxy::{
    PartnerProxyProbeResult, PartnerProxyQualityItem, PartnerProxyQualityReport,
    PartnerProxyQualityStatus, PartnerProxyQualityTargetStatus,
};
use crate::ports::proxy::PartnerProxyProber;

const PROBE_URL: &str = "https://ipwho.is/";
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum ProxyQualityTarget {
    BaseConnectivity,
    Provider(ProviderId),
}

impl ProxyQualityTarget {
    const fn as_str(self) -> &'static str {
        match self {
            Self::BaseConnectivity => "baseConnectivity",
            Self::Provider(provider) => provider.as_str(),
        }
    }
}

const QUALITY_TARGETS: &[QualityTarget] = &[
    QualityTarget {
        target: ProxyQualityTarget::Provider(ProviderId::OpenAi),
        url: "https://api.openai.com/v1/models",
        accepted_statuses: &[401],
    },
    QualityTarget {
        target: ProxyQualityTarget::Provider(ProviderId::Anthropic),
        url: "https://api.anthropic.com/v1/messages",
        accepted_statuses: &[400, 401, 404, 405],
    },
];

struct QualityTarget {
    target: ProxyQualityTarget,
    url: &'static str,
    accepted_statuses: &'static [u16],
}

pub struct HttpPartnerProxyProber;

#[derive(Deserialize)]
struct ExitInfoResponse {
    success: bool,
    ip: Option<String>,
    country: Option<String>,
    country_code: Option<String>,
    region: Option<String>,
    city: Option<String>,
}

impl PartnerProxyProber for HttpPartnerProxyProber {
    fn probe(
        &self,
        proxy: &PartnerProxyConfig,
        now: u64,
    ) -> crate::domain::error::PartnerClientResult<PartnerProxyProbeResult> {
        let proxy_url = proxy_url(proxy)?;
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .proxy(reqwest::Proxy::all(proxy_url).map_err(|error| {
                proxy_configuration_error(PartnerClientApiStatus::ProxyUrlInvalid, error)
            })?)
            .connect_timeout(Duration::from_secs(5))
            .timeout(PROBE_TIMEOUT)
            .build()
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::ProxyProbeClientInitializationFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?;
        let started = Instant::now();
        let response = match client.get(PROBE_URL).send() {
            Ok(response) => response,
            Err(error) => return Ok(failed_result(probe_error_message(&error), now)),
        };
        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        if !response.status().is_success() {
            return Ok(failed_result(
                format!("Exit service returned HTTP {}", response.status().as_u16()),
                now,
            ));
        }
        let payload = match response.json::<ExitInfoResponse>() {
            Ok(payload)
                if payload.success && payload.ip.as_deref().is_some_and(|ip| !ip.is_empty()) =>
            {
                payload
            }
            Ok(_) => {
                return Ok(failed_result(
                    "Exit service returned no usable IP".to_string(),
                    now,
                ));
            }
            Err(error) => {
                return Ok(failed_result(
                    format!("Exit service returned an invalid response: {error}"),
                    now,
                ));
            }
        };
        Ok(PartnerProxyProbeResult {
            success: true,
            message: "Proxy is reachable".to_string(),
            observed_exit_ip: payload.ip,
            country: payload.country,
            country_code: payload.country_code,
            region: payload.region,
            city: payload.city,
            latency_ms: Some(latency_ms),
            probed_at_unix: now,
        })
    }

    fn check_quality(
        &self,
        proxy: &PartnerProxyConfig,
        now: u64,
    ) -> crate::domain::error::PartnerClientResult<PartnerProxyQualityReport> {
        let exit = self.probe(proxy, now)?;
        let mut items = vec![PartnerProxyQualityItem {
            target: ProxyQualityTarget::BaseConnectivity.as_str().to_string(),
            status: if exit.success {
                PartnerProxyQualityTargetStatus::Passed
            } else {
                PartnerProxyQualityTargetStatus::Failed
            },
            http_status: None,
            latency_ms: exit.latency_ms,
            message: exit.message.clone(),
        }];

        if exit.success {
            let client = quality_client(Some(proxy))?;
            items.extend(check_targets(&client));
        }

        let passed = count_status(&items, PartnerProxyQualityTargetStatus::Passed);
        let warnings = count_status(&items, PartnerProxyQualityTargetStatus::Warning);
        let failed = count_status(&items, PartnerProxyQualityTargetStatus::Failed);
        let challenges = count_status(&items, PartnerProxyQualityTargetStatus::Challenge);
        let status = if challenges > 0 {
            PartnerProxyQualityStatus::Challenge
        } else if failed > 0 {
            PartnerProxyQualityStatus::Failed
        } else if warnings > 0 {
            PartnerProxyQualityStatus::Warning
        } else {
            PartnerProxyQualityStatus::Healthy
        };
        Ok(PartnerProxyQualityReport {
            proxy_id: proxy.proxy_id.clone(),
            status,
            summary: format!(
                "{passed} passed, {warnings} warnings, {failed} failed, {challenges} challenges"
            ),
            observed_exit_ip: exit.observed_exit_ip,
            country: exit.country,
            country_code: exit.country_code,
            checked_at_unix: now,
            items,
        })
    }
}

pub(crate) fn proxy_client_builder(
    proxy: Option<&PartnerProxyConfig>,
) -> crate::domain::error::PartnerClientResult<reqwest::blocking::ClientBuilder> {
    let builder = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none());
    let builder = if let Some(proxy) = proxy {
        builder.proxy(reqwest::Proxy::all(proxy_url(proxy)?).map_err(|error| {
            proxy_configuration_error(PartnerClientApiStatus::ProxyUrlInvalid, error)
        })?)
    } else {
        builder.no_proxy()
    };
    Ok(builder)
}

fn quality_client(
    proxy: Option<&PartnerProxyConfig>,
) -> crate::domain::error::PartnerClientResult<reqwest::blocking::Client> {
    let builder = proxy_client_builder(proxy)?;
    builder
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .user_agent("PrimeRouter-Partner-Proxy-Check/1.0")
        .build()
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::ProxyProbeClientInitializationFailed,
                error.to_string(),
            )
            .with_source(error)
        })
}

pub(crate) fn check_direct_quality()
-> crate::domain::error::PartnerClientResult<Vec<PartnerProxyQualityItem>> {
    Ok(check_targets(&quality_client(None)?))
}

fn check_targets(client: &reqwest::blocking::Client) -> Vec<PartnerProxyQualityItem> {
    QUALITY_TARGETS
        .iter()
        .map(|target| check_target(client, target))
        .collect()
}

fn check_target(
    client: &reqwest::blocking::Client,
    target: &QualityTarget,
) -> PartnerProxyQualityItem {
    let started = Instant::now();
    let response = match client
        .get(target.url)
        .header("Accept", "application/json,*/*")
        .send()
    {
        Ok(response) => response,
        Err(error) => {
            return PartnerProxyQualityItem {
                target: target.target.as_str().to_string(),
                status: PartnerProxyQualityTargetStatus::Failed,
                http_status: None,
                latency_ms: Some(elapsed_ms(started)),
                message: probe_error_message(&error),
            };
        }
    };
    let latency_ms = elapsed_ms(started);
    let http_status = response.status().as_u16();
    let headers = response.headers().clone();
    let body = response.bytes().unwrap_or_default();
    if is_cloudflare_challenge(http_status, &headers, &body) {
        return PartnerProxyQualityItem {
            target: target.target.as_str().to_string(),
            status: PartnerProxyQualityTargetStatus::Challenge,
            http_status: Some(http_status),
            latency_ms: Some(latency_ms),
            message: "Cloudflare challenge detected".to_string(),
        };
    }
    let status = classify_target_status(http_status, target.accepted_statuses);
    PartnerProxyQualityItem {
        target: target.target.as_str().to_string(),
        status,
        http_status: Some(http_status),
        latency_ms: Some(latency_ms),
        message: match status {
            PartnerProxyQualityTargetStatus::Passed => format!("HTTP {http_status}"),
            PartnerProxyQualityTargetStatus::Warning => {
                format!("HTTP {http_status}; target is reachable but access is restricted")
            }
            PartnerProxyQualityTargetStatus::Failed => {
                format!("Unexpected HTTP status {http_status}")
            }
            PartnerProxyQualityTargetStatus::Challenge => unreachable!(),
        },
    }
}

fn classify_target_status(
    http_status: u16,
    accepted_statuses: &[u16],
) -> PartnerProxyQualityTargetStatus {
    if accepted_statuses.contains(&http_status) {
        PartnerProxyQualityTargetStatus::Passed
    } else if http_status == 429 {
        PartnerProxyQualityTargetStatus::Warning
    } else {
        PartnerProxyQualityTargetStatus::Failed
    }
}

fn is_cloudflare_challenge(status: u16, headers: &reqwest::header::HeaderMap, body: &[u8]) -> bool {
    let server = headers
        .get(reqwest::header::SERVER)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let text = String::from_utf8_lossy(body).to_ascii_lowercase();
    (status == 403 || status == 503)
        && (server.contains("cloudflare")
            || headers.contains_key("cf-ray")
            || text.contains("cf-chl-")
            || text.contains("challenge-platform"))
}

fn count_status(
    items: &[PartnerProxyQualityItem],
    status: PartnerProxyQualityTargetStatus,
) -> usize {
    items.iter().filter(|item| item.status == status).count()
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn proxy_url(proxy: &PartnerProxyConfig) -> crate::domain::error::PartnerClientResult<Url> {
    let scheme = proxy.protocol.as_wire_name();
    let host = if proxy.host.contains(':') && !proxy.host.starts_with('[') {
        format!("[{}]", proxy.host)
    } else {
        proxy.host.clone()
    };
    let mut url =
        Url::parse(&format!("{scheme}://{host}:{}", proxy.port)).map_err(|error| {
            proxy_configuration_error(PartnerClientApiStatus::ProxyUrlInvalid, error)
        })?;
    if let Some(username) = proxy.username.as_deref().filter(|value| !value.is_empty()) {
        url.set_username(username).map_err(|_| {
            proxy_configuration_error(
                PartnerClientApiStatus::ProxyUsernameInvalid,
                "invalid proxy username",
            )
        })?;
        url.set_password(proxy.password.as_deref()).map_err(|_| {
            proxy_configuration_error(
                PartnerClientApiStatus::ProxyPasswordInvalid,
                "invalid proxy password",
            )
        })?;
    }
    Ok(url)
}

fn failed_result(message: String, now: u64) -> PartnerProxyProbeResult {
    PartnerProxyProbeResult {
        success: false,
        message,
        observed_exit_ip: None,
        country: None,
        country_code: None,
        region: None,
        city: None,
        latency_ms: None,
        probed_at_unix: now,
    }
}

fn probe_error_message(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        format!("Proxy connection timed out: {error}")
    } else if error.is_connect() {
        format!("Proxy connection, authentication, or TLS verification failed: {error}")
    } else {
        format!("Proxy probe request failed: {error}")
    }
}

fn proxy_configuration_error(
    status: PartnerClientApiStatus,
    error: impl std::fmt::Display,
) -> PartnerClientError {
    PartnerClientError::new(status, format!("Invalid proxy configuration: {error}"))
}
