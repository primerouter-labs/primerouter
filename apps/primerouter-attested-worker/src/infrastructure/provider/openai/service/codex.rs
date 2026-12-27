use super::*;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::error_classifier::VendorQuotaSource;
use crate::domain::request_fingerprint::RequestFingerprintContext;
use primerouter_compat_contract::auxiliary::{
    AccountProbeKind, AuxObserve, ObserveOpInput, ObserveOpOutput,
};

pub(super) async fn probe_chatgpt_wham_usage(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request_fingerprint: Option<&RequestFingerprintContext>,
) -> UpstreamAccountProbe {
    let Some(request_fingerprint) = request_fingerprint.filter(|context| context.is_codex()) else {
        return runtime_probe_failure(
            AttestedWorkerRuntimeStatus::CodexFingerprintContextMissing,
            "probe ChatGPT wham usage",
            "Codex request fingerprint context is required",
        );
    };
    let account_id = match chatgpt_account_id_from_credential(credential) {
        Some(account_id) => account_id,
        None => {
            return runtime_probe_failure(
                AttestedWorkerRuntimeStatus::ChatGptAccountIdMissing,
                "probe ChatGPT wham usage",
                "ChatGPT wham usage probe requires account_id",
            );
        }
    };

    let (resolved, headers, transport) = match chatgpt_account_endpoint(
        Some(&account_id),
        Some(&credential.access_token),
        request_fingerprint,
        AuxiliaryOperation::CodexWhamUsage,
        EndpointParams::default(),
    ) {
        Ok(value) => value,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let request = match UpstreamHttpRequest::get(resolved.url)
        .headers(headers)
        .bearer_auth(&credential.access_token)
    {
        Ok(request) => request
            .transport_profile(transport)
            .fingerprint_pool_partition_for_credential(credential),
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let response = match http_client.send_probe(request).await {
        Ok(response) => response,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    account_probe_from_response_with_vendor_quota(
        request_fingerprint,
        &credential.channel_id,
        &credential.llm_provider_code,
        &credential.channel_code,
        credential.auth_mode,
        Some(credential.access_token.as_str()),
        VendorQuotaSource::CodexWham,
        response,
    )
    .await
}

pub(super) async fn probe_chatgpt_models(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request_fingerprint: Option<&RequestFingerprintContext>,
) -> UpstreamAccountProbe {
    let Some(request_fingerprint) = request_fingerprint.filter(|context| context.is_codex()) else {
        return runtime_probe_failure(
            AttestedWorkerRuntimeStatus::CodexFingerprintContextMissing,
            "probe ChatGPT models",
            "Codex request fingerprint context is required",
        );
    };
    let Some(account_id) = chatgpt_account_id_from_credential(credential) else {
        return runtime_probe_failure(
            AttestedWorkerRuntimeStatus::ChatGptAccountIdMissing,
            "probe ChatGPT models",
            "ChatGPT model probe requires account_id",
        );
    };
    let (resolved, headers, transport) = match chatgpt_account_endpoint(
        Some(&account_id),
        Some(&credential.access_token),
        request_fingerprint,
        AuxiliaryOperation::Models,
        EndpointParams::default(),
    ) {
        Ok(value) => value,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let request = match UpstreamHttpRequest::get(resolved.url)
        .headers(headers)
        .bearer_auth(&credential.access_token)
    {
        Ok(request) => request
            .transport_profile(transport)
            .fingerprint_pool_partition_for_credential(credential),
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let response = match http_client.send_probe(request).await {
        Ok(response) => response,
        Err(error) => return UpstreamAccountProbe::network_failure(error),
    };
    let pinned = request_fingerprint.pinned_compatibility().ok();
    account_probe_from_response_with_capabilities(
        pinned.as_ref(),
        &credential.channel_id,
        &credential.llm_provider_code,
        &credential.channel_code,
        credential.auth_mode,
        Some(credential.access_token.as_str()),
        response,
        |body| {
            model_capability_snapshot_json(
                request_fingerprint,
                body,
                "openai",
                "chatgpt_codex_models",
                &["responses", "responses.websocket", "models"],
            )
        },
    )
    .await
}

fn runtime_probe_failure(
    status: AttestedWorkerRuntimeStatus,
    operation: &'static str,
    detail: &'static str,
) -> UpstreamAccountProbe {
    UpstreamAccountProbe::network_failure(
        crate::domain::error::AttestedWorkerError::runtime_message(status, operation, detail),
    )
}

pub(super) async fn get_chatgpt_codex_models_json(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let context = codex_fingerprint_context(request)?;
    let account_id = chatgpt_subscription_account_id(credential, request).ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ChatGptAccountIdMissing,
            "validate provider request",
            "ChatGPT account_id is required",
        )
    })?;
    let (resolved, headers, transport) = chatgpt_account_endpoint(
        Some(&account_id),
        Some(&credential.access_token),
        context,
        AuxiliaryOperation::Models,
        EndpointParams::default(),
    )?;
    let response = http_client
        .send(
            UpstreamHttpRequest::get(resolved.url)
                .headers(headers)
                .bearer_auth(&credential.access_token)?
                .transport_profile(transport)
                .fingerprint_pool_partition_for_credential(credential),
        )
        .await
        .map_err(observe_codex_http_error)?;
    completion_from_response_with_credential(
        "ChatGPT Codex models",
        response,
        credential,
        request,
        ResponseShape::RawJson,
    )
    .await
    .map(|completion| completion.with_transport(Some(codex_http_transport())))
    .map_err(observe_codex_http_error)
}

pub(super) async fn get_openai_platform_codex_models_json(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let mut completion = get_openai_platform_json(
        http_client,
        credential,
        "OpenAI models",
        &endpoints::request_url(request, AuxiliaryOperation::Models)?,
        request,
    )
    .await?;
    completion.content = openai_models_to_codex_manifest(request, &completion.content)?;
    completion.content_type = Some("application/json".to_string());
    Ok(completion)
}

pub(super) fn codex_models_manifest_requested(request: &CompletionRequest) -> bool {
    request
        .wire
        .body_json
        .as_ref()
        .and_then(|body| primerouter_public_api::RequestJson::parse_source(body).ok())
        .and_then(|value| value.get("codex_manifest").and_then(|flag| flag.as_bool()))
        .unwrap_or(false)
}

pub(crate) fn openai_models_to_codex_manifest(
    request: &CompletionRequest,
    body: &str,
) -> AttestedWorkerResult<String> {
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<AuxObserve>(
        request,
        ObserveOpInput::AccountProbe {
            provider: ProviderId::OpenAi,
            kind: AccountProbeKind::CodexModelsManifest {
                body: body.to_string(),
            },
        },
    )?;
    match output {
        ObserveOpOutput::AccountText { text: Some(text) } => Ok(text),
        _ => Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::OpenAiModelsResponseSerializationFailed,
            "decode client model catalogue",
            "module returned no catalogue text",
        )),
    }
}

pub(super) async fn get_chatgpt_wham_usage_json(
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let account_id = chatgpt_subscription_account_id(credential, request).ok_or_else(|| {
        crate::domain::error::AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ChatGptUsageAccountIdMissing,
            "validate provider request",
            "ChatGPT wham usage account_id is required",
        )
    })?;
    let context = codex_fingerprint_context(request)?;
    let (resolved, headers, transport) = chatgpt_account_endpoint(
        Some(&account_id),
        Some(&credential.access_token),
        context,
        AuxiliaryOperation::CodexWhamUsage,
        EndpointParams::default(),
    )?;
    let response = http_client
        .send(
            UpstreamHttpRequest::get(resolved.url)
                .headers(headers)
                .bearer_auth(&credential.access_token)?
                .transport_profile(transport)
                .fingerprint_pool_partition_for_credential(credential),
        )
        .await
        .map_err(observe_codex_http_error)?;
    completion_from_response_with_credential(
        "ChatGPT wham usage",
        response,
        credential,
        request,
        ResponseShape::RawJson,
    )
    .await
    .map(|completion| completion.with_transport(Some(codex_http_transport())))
    .map_err(observe_codex_http_error)
}

pub(super) fn codex_http_transport() -> UsageReceiptTransport {
    UsageReceiptTransport {
        family: "codex_http".to_string(),
        policy_mode: "http_only".to_string(),
        attempted: "http".to_string(),
        final_transport: "http".to_string(),
        http_version: None,
        response_content_type: None,
        websocket_outcome: Some("skipped".to_string()),
        websocket_failure_reason: None,
    }
}

pub(super) fn observe_codex_http_error(error: AttestedWorkerError) -> AttestedWorkerError {
    error.with_observed_transport(codex_http_transport())
}

pub(super) fn chatgpt_subscription_account_id(
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> Option<String> {
    chatgpt_account_id_from_credential(credential)
        .or_else(|| account_id_from_request_key(request))
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub(crate) fn chatgpt_account_id_from_credential(
    credential: &StoredPartnerCredential,
) -> Option<String> {
    let payload = credential.credential_payload();
    payload
        .account_id
        .clone()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| {
            payload
                .id_token
                .as_deref()
                .and_then(extract_account_id_from_id_token)
        })
        .or_else(|| extract_account_id_from_access_token(&credential.access_token))
}

pub(super) fn account_id_from_request_key(request: &CompletionRequest) -> Option<String> {
    let key_type = request.partner_llm_account_key_type()?;
    if primerouter_core::account::PartnerAccountKeyType::parse(key_type)
        != Some(primerouter_core::account::PartnerAccountKeyType::OAuthAccountId)
    {
        return None;
    }
    request
        .partner_llm_account_key()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}
