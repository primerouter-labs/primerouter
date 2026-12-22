use super::*;
use crate::domain::completion_request::CompletionRequest;
use primerouter_compat_contract::auxiliary::{
    AuxImages, ImageMultipartPart, ImagesOpInput, ImagesOpOutput,
};

fn image_operation(action: ImageAction) -> AuxiliaryOperation {
    match action {
        ImageAction::Generate => AuxiliaryOperation::ImagesGenerations,
        ImageAction::Edit => AuxiliaryOperation::ImagesEdits,
    }
}

pub(super) fn codex_image_body(
    body: SourceText,
    multipart_parts: Vec<ImageMultipartPart>,
    request: &CompletionRequest,
    action: ImageAction,
) -> AttestedWorkerResult<(SourceText, bool)> {
    let session = request
        .request_fingerprint
        .as_ref()
        .map(|ctx| ctx.to_session_anchor(None, None, None))
        .unwrap_or_default();
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<AuxImages>(
        request,
        ImagesOpInput::Prepare {
            action,
            model: request.model().clone(),
            session,
            body,
            multipart_parts,
        },
    )?;
    let ImagesOpOutput::Prepared {
        body,
        stream_requested,
    } = output
    else {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
            "build native Codex image request",
            "unexpected image preparation output variant",
        ));
    };
    standard_serving::egress_binding_guard(request, &body)?;
    Ok((body, stream_requested))
}

fn native_image_request(
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
    body: &SourceText,
    action: ImageAction,
) -> AttestedWorkerResult<(UpstreamHttpRequest, Vec<primerouter_compat_contract::WireHeader>)> {
    let account_id = chatgpt_subscription_account_id(credential, request);
    let (url, headers, transport) = chatgpt_codex_image_endpoint(
        account_id.as_deref(),
        Some(&credential.access_token),
        request,
        image_operation(action),
    )?;
    let companion_headers = noncredential_wire_headers(&headers);
    let upstream_request = UpstreamHttpRequest::post(url)
        .headers(headers)
        .bearer_auth(&credential.access_token)?
        .source_body(body)
        .transport_profile(transport)
        .fingerprint_pool_partition_for_credential(credential);
    Ok((upstream_request, companion_headers))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn post_chatgpt_codex_image_request(
    worker_config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    http_client: &UpstreamHttpClient,
    credential: &StoredPartnerCredential,
    body: SourceText,
    multipart_parts: Vec<ImageMultipartPart>,
    request: &CompletionRequest,
    action: ImageAction,
) -> AttestedWorkerResult<UpstreamCompletion> {
    let (body, stream_requested) = codex_image_body(body, multipart_parts, request, action)?;
    let (upstream_request, companion_headers) =
        native_image_request(credential, request, &body, action)?;
    if request.request_fingerprint.is_some() && !request.skip_companion_session {
        let guard = crate::infrastructure::compat_session::on_standalone_http_turn_preparing(
            worker_config,
            relay_channel,
            credential,
            request,
            &body,
            companion_headers,
            None,
            TargetTransportKind::Http,
        )
        .await;
        request.attach_compat_turn_guard(guard);
    }
    let response = http_client.send(upstream_request).await?;
    let mut completion = completion_from_response_with_credential(
        "ChatGPT Codex Images",
        response,
        credential,
        request,
        ResponseShape::RawJson,
    )
    .await?;
    // completion_from_response_with_credential observes usage/tier/model from the original
    // provider body before private validation or customer-facing conversion.
    let output = crate::infrastructure::compatibility::invoke_typed_owned::<AuxImages>(
        request,
        ImagesOpInput::Response {
            action,
            stream: stream_requested,
            content: std::mem::take(&mut completion.content),
        },
    )?;
    let ImagesOpOutput::Response {
        content,
        content_type,
    } = output
    else {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
            "decode native Codex image response",
            "unexpected image response output variant",
        ));
    };
    completion.content = content;
    if let Some(content_type) = content_type {
        completion.content_type = Some(content_type);
    }
    Ok(completion)
}
