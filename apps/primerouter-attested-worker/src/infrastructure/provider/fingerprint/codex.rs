use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::infrastructure::provider::endpoints;
use crate::infrastructure::provider::fingerprint::{
    bind_runtime_headers, compile_resolved_transport, headers_from_resolved,
};
use primerouter_compat_contract::{
    ChannelKind, ConfiguredTransport, ProviderId,
    auxiliary::{AuxiliaryOperation, EndpointParams, ResolveEndpointInput, ResolvedEndpoint},
};
use primerouter_transport::tls::TransportFingerprint;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};

pub(crate) fn codex_fingerprint_context(
    request: &CompletionRequest,
) -> AttestedWorkerResult<&RequestFingerprintContext> {
    request.request_fingerprint.as_ref().ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CodexFingerprintContextMissing,
            "load Codex request fingerprint",
            "Codex request fingerprint context is required",
        )
    })
}

pub(crate) fn codex_resolved_endpoint(
    context: &RequestFingerprintContext,
    operation: AuxiliaryOperation,
    model: Option<&str>,
    params: EndpointParams,
) -> AttestedWorkerResult<(ResolvedEndpoint, TransportFingerprint)> {
    let resolved = endpoints::resolve_context(context, ChannelKind::Codex, operation, model, params)?;
    let bundle = context.pinned_bundle()?;
    let transport = compile_resolved_transport(
        &bundle,
        ProviderId::OpenAi,
        ChannelKind::Codex,
        operation,
        model,
        context.platform,
        Some(context.client_surface()),
        &resolved,
    )?;
    Ok((resolved, transport))
}

pub(crate) fn codex_transport_for_context(
    operation: AuxiliaryOperation,
    model: Option<&str>,
    context: Option<&RequestFingerprintContext>,
) -> AttestedWorkerResult<TransportFingerprint> {
    let context = context.ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CodexFingerprintContextMissing,
            "select bound Codex transport",
            "Codex transport requires the request's fixed fingerprint context",
        )
    })?;
    Ok(codex_resolved_endpoint(context, operation, model, EndpointParams::default())?.1)
}

pub(crate) fn codex_oauth_refresh_endpoint(
    pinned: &crate::domain::compatibility::PinnedFingerprintBundle,
) -> AttestedWorkerResult<(ResolvedEndpoint, HeaderMap, TransportFingerprint)> {
    let resolved = endpoints::resolve_pinned(
        pinned,
        &ResolveEndpointInput {
            provider: ProviderId::OpenAi,
            channel: ChannelKind::Codex,
            operation: AuxiliaryOperation::OAuthRefresh,
            surface: None,
            platform: None,
            model: None,
            params: EndpointParams::default(),
        },
    )?;
    let headers = headers_from_resolved(&resolved, None, None, None)?;
    let transport = compile_resolved_transport(
        &pinned.0,
        ProviderId::OpenAi,
        ChannelKind::Codex,
        AuxiliaryOperation::OAuthRefresh,
        None,
        None,
        None,
        &resolved,
    )?;
    Ok((resolved, headers, transport))
}

/// Bind only the host runtime credential/account slots declared on `ConfiguredTransport`.
pub(crate) fn codex_websocket_runtime_headers(
    credential: &StoredPartnerCredential,
    transport: &ConfiguredTransport,
) -> AttestedWorkerResult<HeaderMap> {
    let account =
        crate::infrastructure::provider::openai::service::codex::chatgpt_account_id_from_credential(
            credential,
        );
    let mut headers = HeaderMap::new();
    bind_runtime_headers(
        transport,
        Some(&credential.access_token),
        account.as_deref(),
        None,
        &mut headers,
    )?;
    Ok(headers)
}

pub(crate) fn chatgpt_codex_image_endpoint(
    account_id: Option<&str>,
    access_token: Option<&str>,
    request: &CompletionRequest,
    operation: AuxiliaryOperation,
) -> AttestedWorkerResult<(String, HeaderMap, TransportFingerprint)> {
    let context = codex_fingerprint_context(request)?;
    let (resolved, transport) =
        codex_resolved_endpoint(context, operation, Some(request.model()), EndpointParams::default())?;
    let headers = headers_from_resolved(&resolved, access_token, account_id, None)?;
    Ok((resolved.url, headers, transport))
}

pub(crate) fn chatgpt_codex_search_endpoint(
    account_id: Option<&str>,
    access_token: Option<&str>,
    request: &CompletionRequest,
) -> AttestedWorkerResult<(String, HeaderMap, TransportFingerprint)> {
    let context = codex_fingerprint_context(request)?;
    let (resolved, transport) = codex_resolved_endpoint(
        context,
        AuxiliaryOperation::AlphaSearch,
        None,
        EndpointParams::default(),
    )?;
    let headers = headers_from_resolved(&resolved, access_token, account_id, None)?;
    Ok((resolved.url, headers, transport))
}

pub(crate) fn chatgpt_account_endpoint(
    account_id: Option<&str>,
    access_token: Option<&str>,
    context: &RequestFingerprintContext,
    operation: AuxiliaryOperation,
    params: EndpointParams,
) -> AttestedWorkerResult<(ResolvedEndpoint, HeaderMap, TransportFingerprint)> {
    let (resolved, transport) = codex_resolved_endpoint(context, operation, None, params)?;
    let headers = headers_from_resolved(&resolved, access_token, account_id, None)?;
    Ok((resolved, headers, transport))
}

pub(crate) fn openai_forwarded_headers(
    request: &CompletionRequest,
) -> Result<HeaderMap, reqwest::header::InvalidHeaderValue> {
    let mut headers = HeaderMap::new();
    for (name, value) in request
        .wire
        .upstream_headers
        .iter()
        .flat_map(|headers| headers.iter())
    {
        let normalized = name.trim().to_ascii_lowercase();
        if normalized.is_empty() || is_transport_managed_header(&normalized) {
            continue;
        }
        let Ok(name) = HeaderName::from_bytes(normalized.as_bytes()) else {
            continue;
        };
        headers.insert(name, HeaderValue::from_str(value.trim())?);
    }
    Ok(headers)
}

fn is_transport_managed_header(name: &str) -> bool {
    crate::domain::fingerprint_bundle::headers::credential_header(name)
        || matches!(
            name,
            "host" | "connection" | "content-length" | "transfer-encoding" | "upgrade"
        )
        || name.starts_with("sec-websocket-")
}

pub(crate) fn codex_session_id(request: &CompletionRequest) -> Option<String> {
    request
        .request_fingerprint
        .as_ref()
        .map(|ctx| ctx.identity.session_id.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub(crate) fn codex_conversation_id(request: &CompletionRequest) -> Option<String> {
    request
        .request_fingerprint
        .as_ref()
        .and_then(|ctx| ctx.identity.thread_id.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}
