use crate::domain::account_status::AccountSuccessScope;
use crate::domain::compatibility::PinnedFingerprintBundle;
use crate::domain::error::{AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus};
use crate::domain::error_classifier::{
    ClassifiedFailure, ErrorClassifier, HttpFailureContext, QuotaWindowSnapshot,
    UpstreamFailureDecision, VendorQuotaObservation, VendorQuotaSource,
    extract_client_rate_limit_headers, extract_quota_windows_from_headers,
    extract_vendor_quota_snapshot, now_unix_millis, now_unix_millis_best_effort,
};
use crate::infrastructure::http_transport::UpstreamHttpResponse;
use crate::infrastructure::provider::endpoints;
use crate::infrastructure::provider::error_identity::ObservationSource;
use crate::infrastructure::provider::failure_funnel;
use primerouter_compat_contract::{
    ProviderId,
    auxiliary::{AccountProbeKind, AuxObserve, ObserveOpInput, ObserveOpOutput},
};
use primerouter_trust::PartnerCredentialAuthMode;
use reqwest::header::HeaderMap;
use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};

#[derive(Debug)]
pub(crate) enum CapabilitySnapshotError {
    Execution(AttestedWorkerError),
    EmptyModelList,
    Serialization(String),
}

impl Display for CapabilitySnapshotError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Execution(error) => Display::fmt(error, formatter),
            Self::EmptyModelList => formatter.write_str("capability model list is empty"),
            Self::Serialization(reason) => {
                write!(
                    formatter,
                    "capability snapshot serialization failed: {reason}"
                )
            }
        }
    }
}

impl std::error::Error for CapabilitySnapshotError {}

pub(crate) struct UpstreamAccountProbe {
    pub(crate) successful: bool,
    pub(crate) failure: Option<UpstreamFailureDecision>,
    pub(crate) quota_windows: Vec<QuotaWindowSnapshot>,
    pub(crate) quota_windows_authoritative: bool,
    pub(crate) observed_account_tier: Option<String>,
    pub(crate) success_scope: AccountSuccessScope,
    pub(crate) capabilities_json: Option<String>,
    pub(crate) project_id: Option<String>,
}

impl UpstreamAccountProbe {
    pub(crate) fn successful(
        quota_windows: Vec<QuotaWindowSnapshot>,
        quota_windows_authoritative: bool,
    ) -> Self {
        Self::successful_with_scope(
            quota_windows,
            quota_windows_authoritative,
            AccountSuccessScope::Auth,
        )
    }

    pub(crate) fn successful_with_scope(
        quota_windows: Vec<QuotaWindowSnapshot>,
        quota_windows_authoritative: bool,
        success_scope: AccountSuccessScope,
    ) -> Self {
        Self {
            successful: true,
            failure: None,
            quota_windows,
            quota_windows_authoritative,
            observed_account_tier: None,
            success_scope,
            capabilities_json: None,
            project_id: None,
        }
    }

    pub(crate) fn network_failure(error: AttestedWorkerError) -> Self {
        let quota_windows = ErrorClassifier::quota_windows_from_worker_error(&error);
        let decision = ErrorClassifier::classify_worker_error(&error);
        Self {
            successful: false,
            failure: Some(decision),
            quota_windows,
            quota_windows_authoritative: false,
            observed_account_tier: None,
            success_scope: AccountSuccessScope::Auth,
            capabilities_json: None,
            project_id: None,
        }
    }

    pub(crate) fn from_classified_failure(classified: ClassifiedFailure) -> Self {
        Self {
            successful: false,
            failure: Some(classified.decision),
            quota_windows: classified.quota_windows,
            quota_windows_authoritative: classified.quota_windows_authoritative,
            observed_account_tier: None,
            success_scope: AccountSuccessScope::Auth,
            capabilities_json: None,
            project_id: None,
        }
    }

    pub(crate) fn from_failure_decision(
        decision: UpstreamFailureDecision,
        quota_windows: Vec<QuotaWindowSnapshot>,
        quota_windows_authoritative: bool,
    ) -> Self {
        Self {
            successful: false,
            failure: Some(decision),
            quota_windows,
            quota_windows_authoritative,
            observed_account_tier: None,
            success_scope: AccountSuccessScope::Auth,
            capabilities_json: None,
            project_id: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn account_probe_from_response_with_capabilities(
    pinned: Option<&PinnedFingerprintBundle>,
    channel_id: &str,
    provider_code: &str,
    channel_code: &str,
    auth_mode: PartnerCredentialAuthMode,
    secret_to_redact: Option<&str>,
    response: UpstreamHttpResponse,
    capability_builder: impl FnOnce(&str) -> Result<String, CapabilitySnapshotError>,
) -> UpstreamAccountProbe {
    let status = response.status();
    let headers = response.headers().clone();
    let body = match response.text() {
        Ok(body) => body,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let now_millis = now_unix_millis_best_effort();
    if !response.is_success() {
        let ctx = HttpFailureContext {
            status,
            body: &body,
            headers: &headers,
            auth_mode,
            channel_id,
            provider_code,
            channel_code,
            model: None,
            operation: None,
            cpa_error_kind: None,
            extra_headers: None,
            extra_quota_snapshot: None,
            extra_retry_after_ms: None,
            secret_to_redact,
            raw_observed_at_transport: false,
            now_millis,
            pinned,
        };
        return failure_funnel::http_probe_failure(&ctx);
    }
    let quota_windows = extract_quota_windows_from_headers(pinned, &headers, now_millis);
    match capability_builder(&body) {
        Ok(capabilities_json) => {
            let mut probe = UpstreamAccountProbe::successful_with_scope(
                quota_windows,
                false,
                AccountSuccessScope::Full,
            );
            probe.capabilities_json = Some(capabilities_json);
            probe
        }
        Err(CapabilitySnapshotError::Execution(error)) => {
            UpstreamAccountProbe::network_failure(error)
        }
        Err(_) => UpstreamAccountProbe::successful(quota_windows, false),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn account_probe_from_response_with_vendor_quota(
    scope: &impl ObservationSource,
    channel_id: &str,
    provider_code: &str,
    channel_code: &str,
    auth_mode: PartnerCredentialAuthMode,
    secret_to_redact: Option<&str>,
    source: VendorQuotaSource,
    response: UpstreamHttpResponse,
) -> UpstreamAccountProbe {
    let status = response.status();
    let headers = response.headers().clone();
    let body = match response.text() {
        Ok(body) => body,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let now_millis = match now_unix_millis() {
        Ok(now) => now,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    if !response.is_success() {
        let pinned = scope.observation_configuration().ok();
        let ctx = HttpFailureContext {
            status,
            body: &body,
            headers: &headers,
            auth_mode,
            channel_id,
            provider_code,
            channel_code,
            model: None,
            operation: None,
            cpa_error_kind: None,
            extra_headers: None,
            extra_quota_snapshot: None,
            extra_retry_after_ms: None,
            secret_to_redact,
            raw_observed_at_transport: false,
            now_millis,
            pinned: pinned.as_ref(),
        };
        return failure_funnel::http_probe_failure(&ctx);
    }
    let pinned = match scope.observation_configuration() {
        Ok(pinned) => pinned,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let observation: VendorQuotaObservation =
        match extract_vendor_quota_snapshot(&pinned, source, &body, &headers, now_millis) {
            Ok(obs) => obs,
            Err(error) => return UpstreamAccountProbe::network_failure(error),
        };
    let (windows, authoritative) = if !observation.windows.is_empty() {
        (observation.windows, observation.authoritative)
    } else {
        (
            extract_quota_windows_from_headers(Some(&pinned), &headers, now_millis),
            false,
        )
    };
    let mut probe = UpstreamAccountProbe::successful(windows, authoritative);
    probe.observed_account_tier = observation.observed_account_tier;
    probe
}

pub(crate) fn model_capability_snapshot_json(
    scope: &impl ObservationSource,
    body: &str,
    provider: &str,
    source: &str,
    endpoints_list: &[crate::domain::api_key_execution::ModelCapabilityEndpoint],
) -> Result<String, CapabilitySnapshotError> {
    let pinned = scope
        .observation_configuration()
        .map_err(CapabilitySnapshotError::Execution)?;
    let observed_at_unix_seconds = now_unix_millis().map_err(CapabilitySnapshotError::Execution)? / 1000;
    let provider_id = endpoints::provider_id_for_code(provider).unwrap_or(ProviderId::Compatible);
    let output = crate::infrastructure::compatibility::invoke_pinned_typed_owned::<AuxObserve>(
        &pinned,
        ObserveOpInput::AccountProbe {
            provider: provider_id,
            kind: AccountProbeKind::ModelCapabilitySnapshot {
                body: body.to_string(),
                observed_at_unix_seconds,
                source: source.to_string(),
                endpoints: endpoints_list
                    .iter()
                    .map(|endpoint| endpoint.as_str().to_string())
                    .collect(),
            },
        },
    )
    .map_err(CapabilitySnapshotError::Execution)?;
    match output {
        ObserveOpOutput::AccountText { text: Some(json) } if !json.trim().is_empty() => Ok(json),
        ObserveOpOutput::AccountJson { value } if !value.is_null() => {
            serde_json::to_string(&value)
                .map_err(|error| CapabilitySnapshotError::Serialization(error.to_string()))
        }
        _ => Err(CapabilitySnapshotError::EmptyModelList),
    }
}

pub fn validated_single_segment_upstream_path<'a>(
    upstream_path: Option<&'a str>,
    endpoint_name: &str,
) -> AttestedWorkerResult<Option<&'a str>> {
    let Some(path) = upstream_path.map(str::trim).filter(|path| !path.is_empty()) else {
        return Ok(None);
    };
    if !path.starts_with('/') {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::UpstreamPathPrefixInvalid,
            "validate upstream path",
            format!("{endpoint_name} upstream path must start with /"),
        ));
    }
    if path.contains("..")
        || path.contains("//")
        || path.contains('?')
        || path.contains('#')
        || path.chars().any(char::is_whitespace)
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::UpstreamPathInvalid,
            "validate upstream path",
            format!("invalid {endpoint_name} upstream path"),
        ));
    }
    if path.trim_matches('/').is_empty() || path.trim_matches('/').contains('/') {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::UpstreamPathSegmentCountInvalid,
            "validate upstream path",
            format!("{endpoint_name} upstream path must contain one path segment"),
        ));
    }
    Ok(Some(path))
}

pub(crate) fn rate_limit_response_headers(
    pinned: Option<&PinnedFingerprintBundle>,
    headers: &HeaderMap,
) -> BTreeMap<String, String> {
    extract_client_rate_limit_headers(pinned, headers)
}
