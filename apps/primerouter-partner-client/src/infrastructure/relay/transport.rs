use crate::domain::error::PartnerClientResult;
use crate::domain::partner_context::PartnerClientContext;
use primerouter_transport::http::relay_client;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::de::DeserializeOwned;
use std::time::Duration;

pub(crate) fn get_json_from_relay(
    config: &PartnerClientContext,
    url: &str,
) -> PartnerClientResult<Vec<u8>> {
    relay_client::get_json_with_key_header_and_headers(
        partner_api_key_header(),
        &config.partner_api_key,
        url,
        relay_profile_headers(config),
    )
    .map_err(Into::into)
}

pub(crate) fn post_json_to_relay(
    config: &PartnerClientContext,
    url: &str,
    body: &[u8],
) -> PartnerClientResult<Vec<u8>> {
    relay_client::post_json_with_key_header_and_headers(
        partner_api_key_header(),
        &config.partner_api_key,
        url,
        body,
        relay_profile_headers(config),
    )
    .map_err(Into::into)
}

pub(crate) fn post_json_to_relay_with_timeout(
    config: &PartnerClientContext,
    url: &str,
    body: &[u8],
    timeout: Option<Duration>,
) -> PartnerClientResult<Vec<u8>> {
    relay_client::send_json_with_key_header_and_headers_and_timeout(
        reqwest::Method::POST,
        partner_api_key_header(),
        &config.partner_api_key,
        url,
        Some(body),
        relay_profile_headers(config),
        timeout,
    )
    .map_err(Into::into)
}

pub(crate) fn decode_api_response<T: DeserializeOwned>(
    body: &[u8],
    operation: &str,
) -> PartnerClientResult<T> {
    relay_client::decode_api_response(body, operation).map_err(Into::into)
}

fn partner_api_key_header() -> HeaderName {
    HeaderName::from_static("partner-api-key")
}

pub(crate) fn relay_profile_headers(config: &PartnerClientContext) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-primerouter-tee-profile",
        HeaderValue::from_str(config.attestation_verifier.tee_profile().as_wire_name())
            .expect("valid TEE profile header"),
    );
    headers
}
