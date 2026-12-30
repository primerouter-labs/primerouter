use chrono::DateTime;
use primerouter_core::egress::EgressObservation;
use primerouter_trust::PartnerCredentialAuthMode;
use serde::Deserialize;
use std::net::IpAddr;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};

const OPENAI_TRACE_URL: &str = "https://api.openai.com/cdn-cgi/trace";
const ANTHROPIC_TRACE_URL: &str = "https://api.anthropic.com/cdn-cgi/trace";
const CODEX_TRACE_URL: &str = "https://chatgpt.com/cdn-cgi/trace";

struct TraceResponse {
    body: String,
    http_date_millis: Option<u64>,
}

struct ObservedModelExit {
    ip: IpAddr,
    server_time_millis: Option<u64>,
    observed_instant: Instant,
}

impl ObservedModelExit {
    fn verified_at_unix_millis(&self) -> PartnerClientResult<u64> {
        if let Some(server_ms) = self.server_time_millis {
            let elapsed_ms = u64::try_from(self.observed_instant.elapsed().as_millis())
                .unwrap_or(u64::MAX);
            return Ok(server_ms.saturating_add(elapsed_ms));
        }
        current_time_millis()
    }
}

#[derive(Deserialize)]
struct IpWhoResponse {
    success: bool,
    country_code: Option<String>,
    region: Option<String>,
    timezone: Option<IpWhoTimezone>,
}

#[derive(Deserialize)]
struct IpWhoTimezone {
    id: Option<String>,
}

#[derive(Deserialize)]
struct IpInfoResponse {
    country: Option<String>,
    region: Option<String>,
    timezone: Option<String>,
}

pub(crate) async fn observe_direct() -> PartnerClientResult<EgressObservation> {
    let client = direct_client()?;
    // Domain-based split routing can send a geolocation API and a model API
    // through different exits. Query metadata for the IP seen by the model host.
    let exit = match observe_model_exit(&client, OPENAI_TRACE_URL).await {
        Ok(exit) => exit,
        Err(primary_error) => observe_model_exit(&client, ANTHROPIC_TRACE_URL)
            .await
            .map_err(|fallback_error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::EgressFallbackRequestFailed,
                    format!("{primary_error}; {fallback_error}"),
                )
            })?,
    };
    match observe_ipwho(&client, &exit).await {
        Ok(observation) => Ok(observation),
        Err(primary_error) => observe_ipinfo(&client, &exit, primary_error).await,
    }
}

async fn observe_model_exit(
    client: &reqwest::Client,
    url: &str,
) -> PartnerClientResult<ObservedModelExit> {
    let trace = model_trace(client, url).await?;
    let observed_instant = Instant::now();
    let ip = trace_field(&trace.body, "ip=")
        .and_then(|ip| ip.parse().ok())
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::EgressPrimaryObservationInvalid,
                format!("model exit trace from {url} did not return a valid IP"),
            )
        })?;
    // Prefer the authoritative UTC timestamp reported by the trace endpoint (or HTTP Date header)
    // so a skewed local OS clock cannot lock out Partner Client's control session.
    let server_time_millis = trace_field(&trace.body, "ts=")
        .and_then(parse_trace_ts_millis)
        .or(trace.http_date_millis);
    Ok(ObservedModelExit {
        ip,
        server_time_millis,
        observed_instant,
    })
}

pub(crate) async fn require_supported_upload_exit(
    provider: &str,
    auth_mode: PartnerCredentialAuthMode,
) -> PartnerClientResult<()> {
    let url = match (
        primerouter_core::protocol::ProviderId::parse(provider),
        auth_mode,
    ) {
        (Some(primerouter_core::protocol::ProviderId::OpenAi), PartnerCredentialAuthMode::Codex) => {
            CODEX_TRACE_URL
        }
        (Some(primerouter_core::protocol::ProviderId::OpenAi), _) => OPENAI_TRACE_URL,
        (Some(primerouter_core::protocol::ProviderId::Anthropic), _) => ANTHROPIC_TRACE_URL,
        _ => return Ok(()),
    };
    let trace = model_trace(&direct_client()?, url).await?;
    let country = trace_field(&trace.body, "loc=")
        .filter(|country| country.len() == 2 && country.bytes().all(|b| b.is_ascii_uppercase()))
        .filter(|&country| country != "XX")
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::EgressPrimaryObservationInvalid,
                format!("model exit trace from {url} did not identify its country"),
            )
        })?;
    if country == "CN" {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::AccountUploadClientEgressRegionUnsupported,
            format!("the {provider} account uses a Partner Client exit in mainland China"),
        ));
    }
    Ok(())
}

fn direct_client() -> PartnerClientResult<reqwest::Client> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(5))
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::EgressClientInitializationFailed,
                format!("build exit observation client: {error}"),
            )
            .with_source(error)
        })
}

fn trace_field<'a>(trace: &'a str, prefix: &str) -> Option<&'a str> {
    trace.lines().find_map(|line| line.strip_prefix(prefix))
}

async fn model_trace(client: &reqwest::Client, url: &str) -> PartnerClientResult<TraceResponse> {
    let response = client.get(url).send().await.map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::EgressPrimaryRequestFailed,
            format!("request model exit trace from {url}: {error}"),
        )
        .with_source(error)
    })?;
    if !response.status().is_success() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::EgressPrimaryStatusRejected,
            format!(
                "model exit trace from {url} returned HTTP {}",
                response.status()
            ),
        ));
    }
    let http_date_millis = response
        .headers()
        .get(reqwest::header::DATE)
        .and_then(|value| value.to_str().ok())
        .and_then(parse_http_date_millis);
    let body = response.text().await.map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::EgressPrimaryBodyReadFailed,
            format!("read model exit trace from {url}: {error}"),
        )
        .with_source(error)
    })?;
    Ok(TraceResponse {
        body,
        http_date_millis,
    })
}

async fn observe_ipwho(
    client: &reqwest::Client,
    exit: &ObservedModelExit,
) -> PartnerClientResult<EgressObservation> {
    let ip = exit.ip;
    let response = client
        .get(format!(
            "https://ipwho.is/{ip}?fields=success,country_code,region,timezone"
        ))
        .send()
        .await
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::EgressPrimaryRequestFailed,
                format!("request ipwho.is exit observation: {error}"),
            )
            .with_source(error)
        })?;
    if !response.status().is_success() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::EgressPrimaryStatusRejected,
            format!(
                "ipwho.is exit observation returned HTTP {}",
                response.status()
            ),
        ));
    }
    let body = response.bytes().await.map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::EgressPrimaryBodyReadFailed,
            format!("read ipwho.is exit observation: {error}"),
        )
        .with_source(error)
    })?;
    decode_ipwho(ip, &body, exit.verified_at_unix_millis()?)
}

async fn observe_ipinfo(
    client: &reqwest::Client,
    exit: &ObservedModelExit,
    primary_error: PartnerClientError,
) -> PartnerClientResult<EgressObservation> {
    let ip = exit.ip;
    let response = client
        .get(format!("https://ipinfo.io/{ip}/json"))
        .send()
        .await
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::EgressFallbackRequestFailed,
                format!("{primary_error}; request ipinfo.io exit observation: {error}"),
            )
            .with_source(error)
        })?;
    if !response.status().is_success() {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::EgressFallbackStatusRejected,
            format!(
                "{primary_error}; ipinfo.io exit observation returned HTTP {}",
                response.status()
            ),
        ));
    }
    let body = response.bytes().await.map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::EgressFallbackBodyReadFailed,
            format!("{primary_error}; read ipinfo.io exit observation: {error}"),
        )
        .with_source(error)
    })?;
    decode_ipinfo(ip, &body, exit.verified_at_unix_millis()?).map_err(|fallback_error| {
        PartnerClientError::new(
            fallback_error.status(),
            format!("{primary_error}; {}", fallback_error.diagnostic_message()),
        )
    })
}

fn decode_ipwho(
    ip: IpAddr,
    body: &[u8],
    verified_at_unix_millis: u64,
) -> PartnerClientResult<EgressObservation> {
    let payload: IpWhoResponse = serde_json::from_slice(body).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::EgressPrimaryResponseJsonInvalid,
            format!("decode exit observation: {error}"),
        )
        .with_source(error)
    })?;
    if !payload.success {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::EgressPrimaryResponseRejected,
            "exit observation service reported failure",
        ));
    }
    let observation = EgressObservation {
        ip: ip.to_string(),
        country_code: payload.country_code.unwrap_or_default(),
        region: payload.region.unwrap_or_default(),
        timezone: payload
            .timezone
            .and_then(|value| value.id)
            .unwrap_or_default(),
        verified_at_unix_millis,
    };
    observation.validate().map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::EgressPrimaryObservationInvalid,
            error,
        )
    })?;
    Ok(observation)
}

fn decode_ipinfo(
    ip: IpAddr,
    body: &[u8],
    verified_at_unix_millis: u64,
) -> PartnerClientResult<EgressObservation> {
    let payload: IpInfoResponse = serde_json::from_slice(body).map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::EgressFallbackResponseJsonInvalid,
            format!("decode fallback exit observation: {error}"),
        )
        .with_source(error)
    })?;
    let observation = EgressObservation {
        ip: ip.to_string(),
        country_code: payload.country.unwrap_or_default(),
        region: payload.region.unwrap_or_default(),
        timezone: payload.timezone.unwrap_or_default(),
        verified_at_unix_millis,
    };
    observation.validate().map_err(|error| {
        PartnerClientError::new(
            PartnerClientApiStatus::EgressFallbackObservationInvalid,
            error,
        )
    })?;
    Ok(observation)
}

fn parse_trace_ts_millis(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (secs_part, frac_part) = match trimmed.split_once('.') {
        Some((s, f)) => (s, f),
        None => (trimmed, ""),
    };
    if secs_part.is_empty() || !secs_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if !frac_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let secs: u64 = secs_part.parse().ok()?;
    if secs == 0 {
        return None;
    }
    let mut millis_digits = [b'0'; 3];
    for (slot, byte) in millis_digits.iter_mut().zip(frac_part.bytes()) {
        *slot = byte;
    }
    let millis: u64 = std::str::from_utf8(&millis_digits).ok()?.parse().ok()?;
    secs.checked_mul(1_000)?.checked_add(millis)
}

fn parse_http_date_millis(raw: &str) -> Option<u64> {
    let parsed = DateTime::parse_from_rfc2822(raw.trim()).ok()?;
    let millis = parsed.timestamp_millis();
    u64::try_from(millis).ok().filter(|&value| value > 0)
}

fn current_time_millis() -> PartnerClientResult<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::EgressClockReadFailed,
                format!("read egress verification time: {error}"),
            )
            .with_source(error)
        })?
        .as_millis()
        .try_into()
        .map_err(|_| {
            PartnerClientError::new(
                PartnerClientApiStatus::EgressTimestampOverflow,
                "egress verification time overflow",
            )
        })
}
