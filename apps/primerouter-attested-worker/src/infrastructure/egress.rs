use crate::application::config::AttestedWorkerConfig;
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use crate::infrastructure::http_transport::{UpstreamHttpClient, UpstreamHttpRequest};
use primerouter_core::egress::EgressObservation;
use serde::Deserialize;
use std::fmt::{Display, Formatter};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const OBSERVATION_URL: &str =
    "https://ipwho.is/?fields=success,ip,country_code,region,timezone,message";
pub(crate) const FALLBACK_OBSERVATION_URL: &str = "https://api.ip.sb/geoip";

#[derive(Deserialize)]
struct IpWhoResponse {
    success: bool,
    ip: Option<String>,
    country_code: Option<String>,
    region: Option<String>,
    timezone: Option<IpWhoTimezone>,
}

#[derive(Deserialize)]
struct IpWhoTimezone {
    id: Option<String>,
}

#[derive(Deserialize)]
struct IpSbResponse {
    ip: Option<String>,
    country_code: Option<String>,
    region: Option<String>,
    timezone: Option<String>,
}

#[derive(Debug)]
pub(crate) enum PrimaryEgressObservationError {
    ResponseJsonInvalid(serde_json::Error),
    ServiceRejected,
    ClockReadFailed(std::time::SystemTimeError),
    TimestampOverflow,
    ObservationInvalid(&'static str),
}

impl Display for PrimaryEgressObservationError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ResponseJsonInvalid(error) => {
                write!(formatter, "decode exit observation JSON: {error}")
            }
            Self::ServiceRejected => {
                formatter.write_str("exit observation service reported failure")
            }
            Self::ClockReadFailed(error) => {
                write!(formatter, "read primary egress verification time: {error}")
            }
            Self::TimestampOverflow => {
                formatter.write_str("primary egress verification time overflow")
            }
            Self::ObservationInvalid(error) => {
                write!(formatter, "validate primary egress observation: {error}")
            }
        }
    }
}

impl std::error::Error for PrimaryEgressObservationError {}

#[derive(Debug)]
pub(crate) enum FallbackEgressObservationError {
    ResponseJsonInvalid(serde_json::Error),
    ClockReadFailed(std::time::SystemTimeError),
    TimestampOverflow,
    ObservationInvalid(&'static str),
}

impl Display for FallbackEgressObservationError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ResponseJsonInvalid(error) => {
                write!(formatter, "decode fallback exit observation JSON: {error}")
            }
            Self::ClockReadFailed(error) => {
                write!(formatter, "read fallback egress verification time: {error}")
            }
            Self::TimestampOverflow => {
                formatter.write_str("fallback egress verification time overflow")
            }
            Self::ObservationInvalid(error) => {
                write!(formatter, "validate fallback egress observation: {error}")
            }
        }
    }
}

impl std::error::Error for FallbackEgressObservationError {}

pub(crate) fn decode_ipwho(
    body: &[u8],
) -> Result<EgressObservation, PrimaryEgressObservationError> {
    let payload: IpWhoResponse =
        serde_json::from_slice(body).map_err(PrimaryEgressObservationError::ResponseJsonInvalid)?;
    if !payload.success {
        return Err(PrimaryEgressObservationError::ServiceRejected);
    }
    let observation = EgressObservation {
        ip: payload.ip.unwrap_or_default(),
        country_code: payload.country_code.unwrap_or_default(),
        region: payload.region.unwrap_or_default(),
        timezone: payload
            .timezone
            .and_then(|value| value.id)
            .unwrap_or_default(),
        verified_at_unix_millis: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(PrimaryEgressObservationError::ClockReadFailed)?
            .as_millis()
            .try_into()
            .map_err(|_| PrimaryEgressObservationError::TimestampOverflow)?,
    };
    observation
        .validate()
        .map_err(PrimaryEgressObservationError::ObservationInvalid)?;
    Ok(observation)
}

pub(crate) fn decode_ip_sb(
    body: &[u8],
) -> Result<EgressObservation, FallbackEgressObservationError> {
    let payload: IpSbResponse = serde_json::from_slice(body)
        .map_err(FallbackEgressObservationError::ResponseJsonInvalid)?;
    let observation = EgressObservation {
        ip: payload.ip.unwrap_or_default(),
        country_code: payload.country_code.unwrap_or_default(),
        region: payload.region.unwrap_or_default(),
        timezone: payload.timezone.unwrap_or_default(),
        verified_at_unix_millis: current_time_millis()?,
    };
    observation
        .validate()
        .map_err(FallbackEgressObservationError::ObservationInvalid)?;
    Ok(observation)
}

pub(crate) async fn observe_upstream(
    client: &UpstreamHttpClient,
) -> crate::domain::error::AttestedWorkerResult<EgressObservation> {
    use crate::domain::error::{AttestedWorkerError, AttestedWorkerRuntimeStatus};

    let client = client.clone().for_egress_diagnostic();
    let primary = async {
        let response = client
            .send_probe(UpstreamHttpRequest::get(OBSERVATION_URL))
            .await
            .map_err(|error| {
                AttestedWorkerError::upstream_response_failure(
                    AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed,
                    "request primary exit observation",
                    error,
                )
            })?;
        if !response.is_success() {
            return Err(AttestedWorkerError::upstream_response_failure_message(
                AttestedWorkerRuntimeStatus::EgressPrimaryEndpointRejected,
                "primary exit observation",
                format!("ipwho.is returned HTTP {}", response.status()),
            ));
        }
        decode_ipwho(response.bytes()).map_err(|error| {
            let status = match &error {
                PrimaryEgressObservationError::ResponseJsonInvalid(_) => {
                    AttestedWorkerRuntimeStatus::EgressPrimaryResponseJsonInvalid
                }
                PrimaryEgressObservationError::ServiceRejected => {
                    AttestedWorkerRuntimeStatus::EgressPrimaryServiceRejected
                }
                PrimaryEgressObservationError::ClockReadFailed(_) => {
                    AttestedWorkerRuntimeStatus::EgressPrimaryClockReadFailed
                }
                PrimaryEgressObservationError::TimestampOverflow => {
                    AttestedWorkerRuntimeStatus::EgressPrimaryTimestampOverflow
                }
                PrimaryEgressObservationError::ObservationInvalid(_) => {
                    AttestedWorkerRuntimeStatus::EgressPrimaryObservationInvalid
                }
            };
            AttestedWorkerError::upstream_response_failure(
                status,
                "decode primary exit observation",
                error,
            )
        })
    }
    .await;
    let primary_error = match primary {
        Ok(observation) => return Ok(observation),
        Err(error) => error,
    };

    let response = client
        .send_probe(UpstreamHttpRequest::get(FALLBACK_OBSERVATION_URL))
        .await
        .map_err(|error| {
            AttestedWorkerError::upstream_response_failure_message(
                AttestedWorkerRuntimeStatus::EgressFallbackRequestFailed,
                "request fallback exit observation",
                format!("primary failed: {primary_error}; fallback failed: {error}"),
            )
        })?;
    if !response.is_success() {
        return Err(AttestedWorkerError::upstream_response_failure_message(
            AttestedWorkerRuntimeStatus::EgressFallbackEndpointRejected,
            "fallback exit observation",
            format!(
                "primary failed: {primary_error}; api.ip.sb returned HTTP {}",
                response.status()
            ),
        ));
    }
    decode_ip_sb(response.bytes()).map_err(|error| {
        let status = match &error {
            FallbackEgressObservationError::ResponseJsonInvalid(_) => {
                AttestedWorkerRuntimeStatus::EgressFallbackResponseJsonInvalid
            }
            FallbackEgressObservationError::ClockReadFailed(_) => {
                AttestedWorkerRuntimeStatus::EgressFallbackClockReadFailed
            }
            FallbackEgressObservationError::TimestampOverflow => {
                AttestedWorkerRuntimeStatus::EgressFallbackTimestampOverflow
            }
            FallbackEgressObservationError::ObservationInvalid(_) => {
                AttestedWorkerRuntimeStatus::EgressFallbackObservationInvalid
            }
        };
        AttestedWorkerError::upstream_response_failure_message(
            status,
            "decode fallback exit observation",
            format!("primary failed: {primary_error}; fallback failed: {error}"),
        )
    })
}

pub(crate) async fn observe_direct(
    config: &AttestedWorkerConfig,
    relay_channel: &tonic::transport::Channel,
) -> Result<EgressObservation, String> {
    let client = UpstreamHttpClient::new(
        config,
        relay_channel.clone(),
        AttestedWorkerUpstreamRoute::attested_worker(),
        "egress-observation",
        None,
    );
    observe_upstream(&client)
        .await
        .map_err(|error| error.to_string())
}

fn current_time_millis() -> Result<u64, FallbackEgressObservationError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(FallbackEgressObservationError::ClockReadFailed)?
        .as_millis()
        .try_into()
        .map_err(|_| FallbackEgressObservationError::TimestampOverflow)
}
