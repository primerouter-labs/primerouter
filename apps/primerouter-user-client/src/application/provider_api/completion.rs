use super::*;
use crate::application::provider_error::{ProviderErrorStream, project_error_value};
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::provider_api::RelayCompletionPayloadPartKind;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use primerouter_agent_context::directory::ContextAlgorithms;
use primerouter_trust::{
    ATTESTATION_CLOCK_SKEW_SECONDS, ATTESTED_WORKER_USAGE_RECEIPT_SCHEMA, AttestationDocument,
    UsageReceiptOutcome, UsageReceiptOutcomeStatus, verify_usage_receipt_json_signature,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct RelayCompletionPayloadAccumulator {
    content_type: Vec<u8>,
    content_type_seen: bool,
    header_names: BTreeMap<u32, Vec<u8>>,
    header_values: BTreeMap<u32, Vec<u8>>,
    body: Option<Vec<u8>>,
    metadata_complete: bool,
    agent_context: primerouter_compat_contract::agent::AgentRequestContext,
    directory_mapping: Option<primerouter_compat_contract::agent::DirectoryMappingDescriptor>,
    directory_mapper: Option<primerouter_agent_context::directory::DirectoryResponseMapper>,
    error_stream: Option<ProviderErrorStream>,
    anthropic_hint: Option<bool>,
    request_id: String,
}

impl Default for RelayCompletionPayloadAccumulator {
    fn default() -> Self {
        Self::buffered()
    }
}

impl RelayCompletionPayloadAccumulator {
    pub(crate) fn buffered() -> Self {
        Self {
            content_type: Vec::new(),
            content_type_seen: false,
            header_names: BTreeMap::new(),
            header_values: BTreeMap::new(),
            body: Some(Vec::new()),
            metadata_complete: false,
            agent_context: Default::default(),
            directory_mapping: None,
            directory_mapper: None,
            error_stream: None,
            anthropic_hint: None,
            request_id: String::new(),
        }
    }

    pub(crate) fn streaming() -> Self {
        Self {
            body: None,
            ..Self::buffered()
        }
    }

    pub(crate) fn with_request_id(mut self, request_id: &str) -> Self {
        self.request_id = request_id.to_string();
        self
    }

    pub(crate) fn with_anthropic(mut self, anthropic: bool) -> Self {
        self.anthropic_hint = Some(anthropic);
        self
    }

    pub(crate) fn with_agent_context(
        mut self,
        context: &primerouter_compat_contract::agent::AgentRequestContext,
    ) -> Self {
        self.agent_context = context.clone();
        self
    }

    pub(crate) fn observe_payload(
        &mut self,
        payload: &RelayCompletionPayload,
    ) -> UserClientResult<Vec<u8>> {
        if payload.directory_mapping_version
            != primerouter_compat_contract::agent::AGENT_DIRECTORY_MAPPING_VERSION
        {
            return Err(UserClientError::new(
                UserClientApiStatus::CompletionMetadataEndPayloadInvalid,
                "Worker completion mapping protocol version is unsupported",
            ));
        }
        if (self.metadata_complete || self.directory_mapping.is_some())
            && payload.directory_mapping != self.directory_mapping
        {
            return Err(UserClientError::new(
                UserClientApiStatus::CompletionMetadataEndPayloadInvalid,
                "Worker directory mapping changed within a response",
            ));
        }
        if let Some(descriptor) = &payload.directory_mapping {
            self.directory_mapping = Some(descriptor.clone());
        }
        let mut body = Vec::new();
        for part in &payload.parts {
            let bytes = if part.data_b64.is_empty() {
                Vec::new()
            } else {
                STANDARD.decode(part.data_b64.as_bytes()).map_err(|error| {
                    UserClientError::new(
                        UserClientApiStatus::CompletionPayloadBase64Invalid,
                        error.to_string(),
                    )
                    .with_source(error)
                })?
            };
            match part.kind {
                RelayCompletionPayloadPartKind::ContentType => {
                    if part.header_index.is_some() {
                        return Err(UserClientError::new(
                            UserClientApiStatus::CompletionContentTypeHeaderIndexInvalid,
                            "completion content type must not include header index",
                        ));
                    }
                    if self.metadata_complete {
                        return Err(UserClientError::new(
                            UserClientApiStatus::CompletionContentTypeOrderInvalid,
                            "completion content type arrived after metadata end",
                        ));
                    }
                    self.content_type_seen = true;
                    self.content_type.extend_from_slice(&bytes);
                }
                RelayCompletionPayloadPartKind::HeaderName => {
                    if self.metadata_complete {
                        return Err(UserClientError::new(
                            UserClientApiStatus::CompletionHeaderNameOrderInvalid,
                            "completion header name arrived after metadata end",
                        ));
                    }
                    let header_index = part.header_index.ok_or_else(|| {
                        UserClientError::new(
                            UserClientApiStatus::CompletionHeaderNameIndexMissing,
                            "completion header name missing header index",
                        )
                    })?;
                    self.header_names
                        .entry(header_index)
                        .or_default()
                        .extend_from_slice(&bytes);
                }
                RelayCompletionPayloadPartKind::HeaderValue => {
                    if self.metadata_complete {
                        return Err(UserClientError::new(
                            UserClientApiStatus::CompletionHeaderValueOrderInvalid,
                            "completion header value arrived after metadata end",
                        ));
                    }
                    let header_index = part.header_index.ok_or_else(|| {
                        UserClientError::new(
                            UserClientApiStatus::CompletionHeaderValueIndexMissing,
                            "completion header value missing header index",
                        )
                    })?;
                    self.header_values
                        .entry(header_index)
                        .or_default()
                        .extend_from_slice(&bytes);
                }
                RelayCompletionPayloadPartKind::MetadataEnd => {
                    if part.header_index.is_some() || !bytes.is_empty() {
                        return Err(UserClientError::new(
                            UserClientApiStatus::CompletionMetadataEndPayloadInvalid,
                            "completion metadata end must not include data",
                        ));
                    }
                    if self.metadata_complete {
                        return Err(UserClientError::new(
                            UserClientApiStatus::CompletionMetadataEndDuplicated,
                            "completion metadata ended more than once",
                        ));
                    }
                    self.metadata_complete = true;
                    let sse = std::str::from_utf8(&self.content_type)
                        .unwrap_or_default()
                        .trim()
                        .to_ascii_lowercase()
                        .starts_with("text/event-stream");
                    if sse {
                        self.error_stream = Some(ProviderErrorStream::new(
                            &self.request_id,
                            self.body.is_none(),
                            self.anthropic_hint,
                        ));
                    }
                    if let Some(descriptor) = &self.directory_mapping {
                        let mapping = match self.agent_context.mapping_from_descriptor(descriptor) {
                            Ok(mapping) => Some(mapping),
                            Err(reason) => {
                                let fallback = self
                                    .agent_context
                                    .best_effort_mapping_from_descriptor(descriptor);
                                tracing::warn!(
                                    request_id = %self.request_id,
                                    reason,
                                    partial_restore = fallback.is_some(),
                                    "Worker directory mapping did not fully match local Agent context; continuing response delivery"
                                );
                                fallback
                            }
                        };
                        if let Some(mapping) = mapping {
                            self.directory_mapper = Some(
                                primerouter_agent_context::directory::DirectoryResponseMapper::new(
                                    mapping, sse,
                                ),
                            );
                        }
                    }
                }
                RelayCompletionPayloadPartKind::Body => {
                    if part.header_index.is_some() {
                        return Err(UserClientError::new(
                            UserClientApiStatus::CompletionBodyHeaderIndexInvalid,
                            "completion body must not include header index",
                        ));
                    }
                    if !self.metadata_complete {
                        return Err(UserClientError::new(
                            UserClientApiStatus::CompletionBodyOrderInvalid,
                            "completion body arrived before metadata end",
                        ));
                    }
                    let bytes = match self.directory_mapper.as_mut() {
                        Some(mapper) => mapper.push(&bytes).map_err(|error| {
                            UserClientError::new(
                                UserClientApiStatus::CompletionMetadataEndPayloadInvalid,
                                error,
                            )
                        })?,
                        None => bytes,
                    };
                    let bytes = match self.error_stream.as_mut() {
                        Some(projector) => projector.push(&bytes),
                        None => bytes,
                    };
                    if let Some(body_buffer) = self.body.as_mut() {
                        body_buffer.extend_from_slice(&bytes);
                    }
                    body.extend_from_slice(&bytes);
                }
            }
        }
        Ok(body)
    }

    pub(crate) fn finish_stream(&mut self) -> UserClientResult<Vec<u8>> {
        let bytes = match self.directory_mapper.take() {
            Some(mut mapper) => mapper.finish().map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::CompletionMetadataEndPayloadInvalid,
                    error,
                )
            })?,
            None => Vec::new(),
        };
        let bytes = match self.error_stream.as_mut() {
            Some(projector) => {
                let mut output = projector.push(&bytes);
                output.extend_from_slice(&projector.finish());
                output
            }
            None => bytes,
        };
        if let Some(body) = self.body.as_mut() {
            body.extend_from_slice(&bytes);
        }
        Ok(bytes)
    }

    pub(crate) fn withheld_semantic_error(
        &self,
    ) -> Option<crate::domain::realtime::UpstreamErrorKind> {
        self.error_stream
            .as_ref()
            .and_then(ProviderErrorStream::withheld_semantic_error)
    }

    pub(crate) fn take_withheld_failure_tail(&mut self) -> UserClientResult<Option<Vec<u8>>> {
        if !self.metadata_complete {
            return Ok(None);
        }
        let mapped_tail = match self.directory_mapper.take() {
            Some(mut mapper) => mapper.finish().map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::CompletionMetadataEndPayloadInvalid,
                    error,
                )
            })?,
            None => Vec::new(),
        };
        let Some(projector) = self.error_stream.as_mut() else {
            return Ok(None);
        };
        let mut output = projector.push(&mapped_tail);
        if !projector.has_withheld_failure_event() {
            return Ok(None);
        }
        output.extend_from_slice(&projector.finish());
        if output.is_empty() {
            return Ok(None);
        }
        if let Some(body) = self.body.as_mut() {
            body.extend_from_slice(&output);
        }
        Ok(Some(output))
    }

    pub(super) fn is_event_stream(&self) -> bool {
        self.metadata_complete
            && std::str::from_utf8(&self.content_type)
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .starts_with("text/event-stream")
    }

    pub(crate) fn ensure_metadata_complete(&self) -> UserClientResult<()> {
        if !self.metadata_complete {
            return Err(UserClientError::new(
                UserClientApiStatus::CompletionMetadataIncomplete,
                "relay response metadata did not complete",
            ));
        }
        Ok(())
    }

    pub(crate) fn finish(mut self) -> UserClientResult<RelayCompletionResult> {
        self.ensure_metadata_complete()?;
        self.finish_stream()?;
        let content_type = if self.content_type_seen {
            Some(String::from_utf8(self.content_type).map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::CompletionResponseContentTypeUtf8Invalid,
                    error.to_string(),
                )
                .with_source(error)
            })?)
        } else {
            None
        };
        let mut response_headers =
            completion_response_headers(self.header_names, self.header_values)?;
        if !self.request_id.is_empty() {
            response_headers.insert("x-request-id".to_string(), self.request_id.clone());
        }
        if self.directory_mapping.is_some() {
            response_headers.remove("content-length");
            response_headers.remove("content-encoding");
        }
        let mut body = self.body.unwrap_or_default();
        if content_type.as_deref().is_some_and(|value| {
            let media_type = value.split(';').next().unwrap_or("").trim();
            media_type.eq_ignore_ascii_case("application/json")
                || media_type.to_ascii_lowercase().ends_with("+json")
        }) {
            if let Ok(mut value) = serde_json::from_slice(&body) {
                if project_error_value(&mut value, &self.request_id, self.anthropic_hint) {
                    body = value.to_string().into_bytes();
                    response_headers.remove("content-length");
                }
            }
        }
        let content = String::from_utf8(body.clone()).unwrap_or_default();
        Ok(RelayCompletionResult {
            content,
            content_bytes: body,
            content_type,
            response_headers,
        })
    }
}

fn completion_response_headers(
    header_names: BTreeMap<u32, Vec<u8>>,
    header_values: BTreeMap<u32, Vec<u8>>,
) -> UserClientResult<BTreeMap<String, String>> {
    let name_indexes = header_names.keys().copied().collect::<BTreeSet<_>>();
    let value_indexes = header_values.keys().copied().collect::<BTreeSet<_>>();
    if name_indexes != value_indexes {
        return Err(UserClientError::new(
            UserClientApiStatus::CompletionHeaderFragmentsIncomplete,
            "completion response header fragments are incomplete",
        ));
    }
    let mut headers = BTreeMap::new();
    for index in name_indexes {
        let name = String::from_utf8(header_names.get(&index).cloned().ok_or_else(|| {
            UserClientError::new(
                UserClientApiStatus::CompletionHeaderNameMissing,
                "completion response header name is missing",
            )
        })?)
        .map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::CompletionResponseHeaderNameUtf8Invalid,
                error.to_string(),
            )
            .with_source(error)
        })?;
        let value = String::from_utf8(header_values.get(&index).cloned().ok_or_else(|| {
            UserClientError::new(
                UserClientApiStatus::CompletionHeaderValueMissing,
                "completion response header value is missing",
            )
        })?)
        .map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::CompletionResponseHeaderValueUtf8Invalid,
                error.to_string(),
            )
            .with_source(error)
        })?;
        headers.insert(name, value);
    }
    Ok(headers)
}

pub(crate) fn usage_receipt_from_json(
    receipt_json: &str,
    attestation: &AttestationDocument,
    request_id: &str,
    expected_buyer_domains: &crate::domain::allowed_domains::BuyerAllowedDomainsResolution,
) -> UserClientResult<UsageReceiptOutcome> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ReceiptEnvelope<'a> {
        #[serde(borrow)]
        payload: &'a serde_json::value::RawValue,
        signature_b64: String,
    }
    let invalid_json = |error: serde_json::Error| {
        UserClientError::new(
            UserClientApiStatus::UsageReceiptJsonInvalid,
            error.to_string(),
        )
        .with_source(error)
    };
    let receipt: ReceiptEnvelope<'_> = serde_json::from_str(receipt_json).map_err(invalid_json)?;
    // Use the independently attested key, never a key supplied only by the receipt.
    verify_usage_receipt_json_signature(
        receipt.payload,
        &receipt.signature_b64,
        &attestation.usage_signing_public_key_b64,
    )
    .map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::UsageReceiptSignatureInvalid,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let payload: serde_json::Value =
        serde_json::from_str(receipt.payload.get()).map_err(invalid_json)?;
    validate_usage_receipt_context(&payload, attestation, request_id, expected_buyer_domains)
}

pub(crate) fn validate_usage_receipt_context(
    payload: &serde_json::Value,
    attestation: &AttestationDocument,
    request_id: &str,
    expected_buyer_domains: &crate::domain::allowed_domains::BuyerAllowedDomainsResolution,
) -> UserClientResult<UsageReceiptOutcome> {
    if payload.get("requestId").and_then(serde_json::Value::as_str) != Some(request_id) {
        return Err(UserClientError::new(
            UserClientApiStatus::UsageReceiptRequestMismatch,
            "usage receipt requestId does not match relay request",
        ));
    }
    if payload.get("schema").and_then(serde_json::Value::as_str)
        != Some(ATTESTED_WORKER_USAGE_RECEIPT_SCHEMA)
    {
        return Err(UserClientError::new(
            UserClientApiStatus::UsageReceiptSchemaInvalid,
            "usage receipt schema is invalid",
        ));
    }

    let issued_at_unix = payload
        .get("issuedAtUnix")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| {
            UserClientError::new(
                UserClientApiStatus::UsageReceiptJsonInvalid,
                "usage receipt issuedAtUnix must be an unsigned integer",
            )
        })?;
    if issued_at_unix.saturating_add(ATTESTATION_CLOCK_SKEW_SECONDS) < attestation.issued_at_unix {
        return Err(UserClientError::new(
            UserClientApiStatus::UsageReceiptIssuedBeforeAttestation,
            "usage receipt was issued before attestation",
        ));
    }
    let outcome: UsageReceiptOutcome = serde_json::from_value(
        payload
            .get("outcome")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
    )
    .map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::UsageReceiptJsonInvalid,
            error.to_string(),
        )
        .with_source(error)
    })?;
    if outcome
        .terminal_event
        .as_deref()
        .is_none_or(|value| value.trim().is_empty())
    {
        return Err(UserClientError::new(
            UserClientApiStatus::UsageReceiptTerminalEventInvalid,
            "usage receipt outcome terminal event is invalid",
        ));
    }
    if outcome.status == UsageReceiptOutcomeStatus::Completed {
        if outcome.error_code.is_some()
            || outcome.biz_code.is_some()
            || outcome.http_code.is_some()
            || outcome.message.is_some()
            || outcome.upstream_error_code.is_some()
            || outcome.upstream_status_code.is_some()
            || outcome.error_event_emitted
        {
            return Err(UserClientError::new(
                UserClientApiStatus::UsageReceiptCompletedOutcomeInvalid,
                "completed usage receipt contains failure details",
            ));
        }
    }
    validate_usage_receipt_upstream(payload, expected_buyer_domains)?;
    Ok(outcome)
}

fn validate_usage_receipt_upstream(
    payload: &serde_json::Value,
    expected_buyer_domains: &crate::domain::allowed_domains::BuyerAllowedDomainsResolution,
) -> UserClientResult<()> {
    let Some(upstream) = payload.get("upstream").and_then(serde_json::Value::as_object) else {
        return Ok(());
    };
    let url = upstream
        .get("url")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if url.is_empty() {
        return Ok(());
    }
    let receipt_domains: Vec<String> = upstream
        .get("allowedDomains")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if receipt_domains.is_empty() {
        return Err(UserClientError::new(
            UserClientApiStatus::TeeTrustPolicyDenied,
            "usage receipt upstream metadata is missing allowedDomains",
        ));
    }
    match expected_buyer_domains {
        crate::domain::allowed_domains::BuyerAllowedDomainsResolution::AllowByokExactHosts => {
            primerouter_trust::domain_allowlist::allows_url(url, &receipt_domains, true).map_err(
                |error| {
                    UserClientError::new(
                        UserClientApiStatus::TeeTrustPolicyDenied,
                        format!(
                            "usage receipt upstream URL '{url}' does not match BYOK exact allowedDomains [{}]: {error}",
                            receipt_domains.join(", ")
                        ),
                    )
                },
            )?;
        }
        crate::domain::allowed_domains::BuyerAllowedDomainsResolution::Enforce(
            expected_domains,
        ) => {
            let receipt_allows_exact =
                primerouter_trust::domain_allowlist::allows_url(url, &receipt_domains, true)
                    .is_ok();
            let receipt_allows_root =
                primerouter_trust::domain_allowlist::allows_url(url, &receipt_domains, false)
                    .is_ok();
            if !receipt_allows_exact && !receipt_allows_root {
                return Err(UserClientError::new(
                    UserClientApiStatus::TeeTrustPolicyDenied,
                    format!(
                        "usage receipt upstream URL '{url}' is not allowed by receipt allowedDomains [{}]",
                        receipt_domains.join(", ")
                    ),
                ));
            }
            if !expected_domains.is_empty() {
                let subset_as_root = primerouter_trust::domain_allowlist::is_subset_of(
                    &receipt_domains,
                    false,
                    expected_domains,
                );
                let subset_as_exact = primerouter_trust::domain_allowlist::is_subset_of(
                    &receipt_domains,
                    true,
                    expected_domains,
                );
                if !subset_as_root && !subset_as_exact {
                    return Err(UserClientError::new(
                        UserClientApiStatus::TeeTrustPolicyDenied,
                        format!(
                            "usage receipt allowedDomains [{}] exceed expected buyer allowed domains [{}]",
                            receipt_domains.join(", "),
                            expected_domains.join(", ")
                        ),
                    ));
                }
                primerouter_trust::domain_allowlist::allows_url(url, expected_domains, false)
                    .map_err(|error| {
                        UserClientError::new(
                            UserClientApiStatus::TeeTrustPolicyDenied,
                            format!(
                                "usage receipt upstream URL '{url}' is not allowed by buyer allowed domains [{}]: {error}",
                                expected_domains.join(", ")
                            ),
                        )
                    })?;
            }
        }
    }
    Ok(())
}

pub(crate) fn usage_receipt_error_identity(
    outcome: &primerouter_trust::UsageReceiptOutcome,
) -> UserClientResult<primerouter_error_contract::RemoteErrorIdentity> {
    let error_code = outcome.error_code.clone().ok_or_else(|| {
        UserClientError::new(
            UserClientApiStatus::UsageReceiptFailureErrorCodeMissing,
            "failed usage receipt is missing errorCode",
        )
    })?;

    let biz_code = outcome.biz_code.ok_or_else(|| {
        UserClientError::new(
            UserClientApiStatus::UsageReceiptFailureBizCodeMissing,
            "failed usage receipt is missing bizCode",
        )
    })?;

    let http_code = outcome.http_code.ok_or_else(|| {
        UserClientError::new(
            UserClientApiStatus::UsageReceiptFailureHttpCodeMissing,
            "failed usage receipt is missing httpCode",
        )
    })?;

    let message = outcome.message.clone().ok_or_else(|| {
        UserClientError::new(
            UserClientApiStatus::UsageReceiptFailureMessageMissing,
            "failed usage receipt is missing message",
        )
    })?;

    primerouter_error_contract::RemoteErrorIdentity::new(
        error_code, biz_code, http_code, None, message,
    )
    .map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::UsageReceiptFailureIdentityConstructionFailed,
            error.to_string(),
        )
        .with_source(error)
    })
}
