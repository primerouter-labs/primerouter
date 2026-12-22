//! Transport/authentication/facts for standalone search. Vendor bodies live in WASM.
use super::*;
use primerouter_compat_contract::auxiliary::{AuxSearch, SearchMode, SearchOpInput, SearchOpOutput};

pub(crate) async fn complete_search_request(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let mode = if credential.auth_mode == PartnerCredentialAuthMode::CodexPat {
        SearchMode::HostedWebSearch
    } else {
        SearchMode::Native
    };
    let session = request
        .request_fingerprint
        .as_ref()
        .map(|ctx| ctx.to_session_anchor(None, None, None))
        .unwrap_or_default();
    let prepared = crate::infrastructure::compatibility::invoke_typed_owned::<AuxSearch>(
        request,
        SearchOpInput::Prepare {
            mode,
            binding: request.binding_context(),
            session,
            body: required_source_body(request)?,
        },
    )?;
    let SearchOpOutput::Body { body } = prepared else {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
            "prepare standalone search request",
            "unexpected search preparation output variant",
        ));
    };
    if mode == SearchMode::HostedWebSearch {
        // Explicit account mode, never an error-triggered fallback. The same
        // account/frozen source/recorder continue through the actual Responses call.
        let mut rendered = request.clone();
        rendered.bind_account(
            credential,
            AttestedWorkerProviderEndpoint::ChatGptCodexResponses,
        );
        let url = endpoints::request_url(&rendered, AuxiliaryOperation::ResponsesHttp)?;
        let mut compiled = crate::infrastructure::provider::dispatch::compile_upstream_request_with_body(
            worker_config,
            relay_channel,
            credential,
            &mut rendered,
            TargetTransportKind::Http,
            true,
            false,
            Some(url.clone()),
            None,
            Some(body),
        )
        .await?;
        let finalized = crate::infrastructure::compatibility::invoke_typed_owned::<AuxSearch>(
            &rendered,
            SearchOpInput::Finalize {
                body: compiled.outbound.body,
            },
        )?;
        let SearchOpOutput::Body { body: finalized_body } = finalized else {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
                "finalize hosted search request",
                "unexpected search finalization output variant",
            ));
        };
        standard_serving::egress_binding_guard(&rendered, &finalized_body)?;
        compiled.outbound.body = finalized_body;
        let mut completion = post_chatgpt_codex_json_with_url(
            client,
            credential,
            "ChatGPT Codex hosted search",
            &url,
            &compiled,
            &rendered,
        )
        .await?;
        let normalized = crate::infrastructure::compatibility::invoke_typed_owned::<AuxSearch>(
            request,
            SearchOpInput::Response {
                body: SourceText::from(std::mem::take(&mut completion.content)),
            },
        )?;
        let SearchOpOutput::NormalizedSearch { output, results } = normalized else {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
                "decode hosted search response",
                "unexpected search response output variant",
            ));
        };
        completion.content = serde_json::to_string(&json!({
            "output": output,
            "results": results,
        }))
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::UpstreamJsonRequestSerializationFailed,
                "serialize standalone search response",
                error,
            )
        })?;
        completion.content_type = Some("application/json".into());
        completion.executed_operation = Some(AttestedWorkerProviderEndpoint::ChatGptCodexResponses);
        return Ok(completion);
    }
    standard_serving::egress_binding_guard(request, &body)?;
    let account = chatgpt_account_id_from_credential(credential);
    let (url, headers, transport) =
        chatgpt_codex_search_endpoint(account.as_deref(), Some(&credential.access_token), request)?;
    if !request.skip_companion_session {
        let guard = crate::infrastructure::compat_session::on_standalone_http_turn_preparing(
            worker_config,
            relay_channel,
            credential,
            request,
            &body,
            noncredential_wire_headers(&headers),
            None,
            TargetTransportKind::Http,
        )
        .await;
        request.attach_compat_turn_guard(guard);
    }
    let response = client
        .send(
            UpstreamHttpRequest::post(url)
                .headers(headers)
                .bearer_auth(&credential.access_token)?
                .source_body(&body)
                .transport_profile(transport)
                .fingerprint_pool_partition_for_credential(credential),
        )
        .await
        .map_err(observe_codex_http_error)?;
    let mut completion = completion_from_response_with_credential(
        "ChatGPT Codex standalone search",
        response,
        credential,
        request,
        ResponseShape::RawJson,
    )
    .await
    .map_err(observe_codex_http_error)?;
    // Any successful 2xx standalone /alpha/search call counts as 1 billable search
    // request, without binding to evolving alpha command names (search_query,
    // weather, finance, sports, time, open, etc.). Non-2xx upstream errors never
    // reach here and are not billed. Unreported token usage stays unknown.
    request
        .observed_upstream
        .recorder()
        .record_upstream(|facts| {
            facts.searches.observe(&BTreeMap::from([(
                request.request_id().to_string(),
                true,
            )]));
            facts.observe_outcome(primerouter_trust::UsageReceiptOutcome::completed(
                "alpha.search.completed",
            ));
        });
    completion.executed_operation = Some(AttestedWorkerProviderEndpoint::OpenAiAlphaSearch);
    Ok(completion.with_transport(Some(codex_http_transport())))
}
