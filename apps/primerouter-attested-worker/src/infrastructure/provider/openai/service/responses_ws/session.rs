use super::*;
use primerouter_compat_contract::ws::{WsPlanSession, WsPlanSessionInput, WsSessionPlanOutput};

pub(super) fn transport_profile_for_compiled(
    route: ResponsesRoute,
    compiled: &CompiledRequestOutput,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamTransportFingerprint> {
    match route {
        ResponsesRoute::OpenAiPlatform => openai_platform::websocket_transport(),
        ResponsesRoute::ChatGptCodexBackend => {
            let context = codex_fingerprint_context(request)?;
            let pinned = request.pinned_configuration()?;
            compile_configured_transport(
                &pinned.0,
                ProviderId::OpenAi,
                ChannelKind::Codex,
                AuxiliaryOperation::ResponsesWebSocket,
                Some(request.model()),
                context.platform,
                Some(context.client_surface()),
                &compiled.transport,
            )
        }
    }
}

pub(super) fn ws_headers_from_compiled(
    route: ResponsesRoute,
    credential: &StoredPartnerCredential,
    compiled: &CompiledRequestOutput,
    request: &CompletionRequest,
) -> AttestedWorkerResult<HeaderMap> {
    let mut headers = headers_from_wire(&compiled.outbound.headers)?;
    match route {
        ResponsesRoute::OpenAiPlatform => {
            let mut merged = openai_forwarded_headers(request)?;
            merged.extend(headers);
            merged.extend(openai_platform::websocket_headers(
                &request.pinned_configuration()?,
                &credential.access_token,
            )?);
            Ok(merged)
        }
        ResponsesRoute::ChatGptCodexBackend => {
            let account_id = chatgpt_subscription_account_id(credential, request);
            bind_runtime_headers(
                &compiled.transport,
                Some(&credential.access_token),
                account_id.as_deref(),
                None,
                &mut headers,
            )?;
            Ok(headers)
        }
    }
}

pub(super) fn connect_operation(route: ResponsesRoute) -> &'static str {
    match route {
        ResponsesRoute::OpenAiPlatform => "connect OpenAI responses websocket",
        ResponsesRoute::ChatGptCodexBackend => "connect ChatGPT Codex responses websocket",
    }
}

pub(super) fn retry_connect_operation(route: ResponsesRoute) -> &'static str {
    match route {
        ResponsesRoute::OpenAiPlatform => "connect OpenAI responses websocket retry",
        ResponsesRoute::ChatGptCodexBackend => "connect ChatGPT Codex responses websocket retry",
    }
}

pub(crate) fn plan_responses_ws_session(
    route: ResponsesRoute,
    body: SourceText,
    request: &CompletionRequest,
    headers: &HeaderMap,
) -> AttestedWorkerResult<WsSessionPlanOutput> {
    let forwarded = openai_forwarded_headers(request)?;
    crate::infrastructure::compatibility::invoke_typed_owned::<WsPlanSession>(
        request,
        WsPlanSessionInput {
            route,
            binding: request.binding_context(),
            body,
            forwarded_headers: noncredential_wire_headers(&forwarded),
            headers: noncredential_wire_headers(headers),
            session_id: codex_session_id(request),
            conversation_id: codex_conversation_id(request),
            model: Some(request.model().clone()),
        },
    )
}

pub(crate) fn responses_websocket_supported(
    route: ResponsesRoute,
    request: &CompletionRequest,
) -> AttestedWorkerResult<bool> {
    let body = request
        .wire
        .body_json
        .clone()
        .or_else(|| {
            request
                .source()
                .body_json
                .as_ref()
                .map(|s| SourceText::from(s.clone()))
        })
        .unwrap_or_else(|| SourceText::from("{}"));
    let output = plan_responses_ws_session(route, body, request, &HeaderMap::new())?;
    Ok(output.websocket_supported)
}
