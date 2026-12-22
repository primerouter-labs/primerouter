use crate::domain::error::AttestedWorkerResult;
use crate::infrastructure::provider::endpoints;
use primerouter_compat_contract::{
    ChannelKind, ProviderId,
    auxiliary::{AuxiliaryOperation, EndpointParams, ResolveEndpointInput},
};
use primerouter_transport::tls::TransportFingerprint;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};

pub(crate) fn websocket_headers(
    pinned: &crate::domain::compatibility::PinnedFingerprintBundle,
    access_token: &str,
) -> AttestedWorkerResult<HeaderMap> {
    let mut headers = HeaderMap::new();
    headers.insert(
        AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {}", access_token.trim()))?,
    );
    let resolved = endpoints::resolve_pinned(
        pinned,
        &ResolveEndpointInput {
            provider: ProviderId::OpenAi,
            channel: ChannelKind::ApiKey,
            operation: AuxiliaryOperation::ResponsesWebSocket,
            surface: None,
            platform: None,
            model: None,
            params: EndpointParams::default(),
        },
    )?;
    headers.extend(super::headers_from_wire(&resolved.static_headers)?);
    Ok(headers)
}

pub(crate) fn websocket_transport() -> AttestedWorkerResult<TransportFingerprint> {
    Ok(TransportFingerprint::default())
}
