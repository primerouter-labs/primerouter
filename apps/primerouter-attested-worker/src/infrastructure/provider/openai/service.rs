use crate::application::config::AttestedWorkerConfig;
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::{
    AttestedWorkerApiStatus, AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::infrastructure::http_transport::{
    UpstreamHttpClient, UpstreamHttpRequest, UpstreamHttpResponse, UpstreamTransportFingerprint,
    UpstreamWebSocket, UpstreamWebSocketConnectError, UpstreamWebSocketConnection,
};
use crate::infrastructure::provider::endpoints;
use crate::infrastructure::provider::failure_funnel;
use crate::infrastructure::provider::fingerprint::codex::{
    chatgpt_account_endpoint, chatgpt_codex_image_endpoint, chatgpt_codex_search_endpoint,
    codex_fingerprint_context, codex_session_id, codex_conversation_id, openai_forwarded_headers,
};
use crate::infrastructure::provider::fingerprint::{
    bind_runtime_headers, compile_configured_transport, encode_source_body,
    encode_source_body_for_request, headers_from_wire, noncredential_wire_headers, openai_platform,
    source_text_json_eq,
};
use crate::infrastructure::provider::openai::service::account::{
    extract_account_id_from_access_token, extract_account_id_from_id_token,
};
use crate::infrastructure::provider::shared::{
    UpstreamAccountProbe, account_probe_from_response_with_capabilities,
    account_probe_from_response_with_vendor_quota, model_capability_snapshot_json,
    validated_single_segment_upstream_path,
};
use crate::infrastructure::provider::standard_serving;
use crate::ports::completion::{UpstreamCompletion, UpstreamCompletionStream};
use futures_util::StreamExt;
use primerouter_compat_contract::{
    ChannelKind, ProviderId, TargetTransportKind, WireProtocol,
    auxiliary::{AuxiliaryOperation, EndpointParams, ImageAction, ResolveEndpointInput},
    request::CompiledRequestOutput,
    source::SourceText,
};
use primerouter_transport::websocket::send_ping_and_wait_for_pong_on_stream;
use primerouter_trust::{PartnerCredentialAuthMode, UsageReceiptTransport};
use reqwest::header::{CONTENT_TYPE, HeaderMap};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;
use tonic::transport::Channel;

pub mod account;
pub(crate) mod codex;
mod dispatch;
mod extract;
mod images;
mod multipart;
mod platform;
mod responses;
mod responses_ws;
mod routes;
mod search;
pub(crate) mod subscription;

use self::codex::*;
pub(crate) use self::dispatch::{
    complete_chat_completions, complete_chat_completions_stream, probe_account, probe_account_usage,
};
pub(crate) use self::extract::record_image_request_context;
use self::extract::*;
use self::images::*;
use self::multipart::*;
pub(crate) use self::multipart::parse_multipart_form_data;
pub(crate) use self::platform::post_chatgpt_codex_json_stream_with_url;
use self::platform::*;
pub(crate) use self::responses::{
    ResponsesPreOutputPeek, peek_responses_stream_continuation_retry,
    retry_openai_body_after_inline_continuation_error,
};
use self::responses::*;
use self::routes::*;
pub(crate) use self::search::complete_search_request;

// Shared by configured API Key transports; subscription dispatch remains separate.
pub(crate) fn api_key_image_edit_body(
    request: &CompletionRequest,
) -> AttestedWorkerResult<(bytes::Bytes, String)> {
    let (body, content_type) = request_raw_body(request)?;
    validate_multipart_image_prompt(&body, &content_type)?;
    validate_multipart_image_permission(&body, &content_type, request)?;
    Ok((body, content_type))
}

pub(crate) fn api_key_raw_multipart_body(
    request: &CompletionRequest,
) -> AttestedWorkerResult<(bytes::Bytes, String)> {
    request_raw_body(request)
}

pub(crate) async fn api_key_operation_response(
    response: UpstreamHttpResponse,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletion> {
    completion_from_response_with_credential(
        "API Key",
        response,
        credential,
        request,
        ResponseShape::RawJson,
    )
    .await
}

pub(crate) async fn api_key_operation_stream(
    response: crate::infrastructure::http_transport::UpstreamHttpStreamingResponse,
    credential: &StoredPartnerCredential,
    request: &CompletionRequest,
) -> AttestedWorkerResult<UpstreamCompletionStream> {
    streaming_completion_from_response("API Key", response, credential, request).await
}
