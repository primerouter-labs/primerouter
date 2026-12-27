use primerouter_error_contract::ErrorCause;
pub(crate) mod observation;
mod route;
use self::observation::{RawHttpResponseObservation, RawHttpStreamObserver};

use crate::application::config::AttestedWorkerConfig;
use crate::application::upstream_signal::{UpstreamSignalFrames, UpstreamSignalObserver};
use crate::domain::credential::StoredPartnerCredential;
use crate::infrastructure::partner_upstream::PartnerUpstreamStream;
use crate::infrastructure::proxy_transport::ProxyStream;
use futures_util::StreamExt;
use hyper::HeaderMap;
use primerouter_transport::error::{TransportError, TransportErrorCode};
use primerouter_transport::http::async_client::{
    AsyncHttpByteStream, AsyncHttpRequest, AsyncHttpResponse, AsyncHttpStreamingResponse,
    send_streaming_http_request,
};
use primerouter_transport::io::{EitherIo, connect_tcp_target_with_timeout};
pub(crate) use primerouter_transport::tls::TransportFingerprint as UpstreamTransportFingerprint;
use primerouter_transport::websocket::{
    TransportWebSocketStream, WebSocketConnectError, WebSocketConnection,
    connect_websocket_with_timing,
};
use std::fmt;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;

use tonic::transport::Channel;

use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::upstream_route::{AttestedWorkerUpstreamRoute, AttestedWorkerUpstreamRouteMode};
use primerouter_trust::{PartnerProxyConfig, UsageReceiptLatencyMetrics};

/// Every JSON sender uses the same content representation, including internal
/// requests whose media comes from several owners or from binary uploads.
pub(crate) fn request_body_from_source(
    text: &primerouter_compat_contract::source::SourceText,
) -> primerouter_transport::http::async_client::HttpRequestBody {
    use primerouter_compat_contract::source::SourcePiece;
    use primerouter_transport::http::async_client::{BodyPiece, HttpRequestBody};
    HttpRequestBody::from_pieces(
        text.shared_parts()
            .into_iter()
            .map(|piece| match piece {
                SourcePiece::Text(text) => BodyPiece::Bytes(bytes::Bytes::from_owner(text)),
                SourcePiece::Base64 { bytes, start, len } => {
                    BodyPiece::Base64Range { bytes, start, len }
                }
            })
            .collect(),
    )
}

impl From<reqwest::header::InvalidHeaderValue> for AttestedWorkerError {
    fn from(error: reqwest::header::InvalidHeaderValue) -> Self {
        Self::runtime(
            AttestedWorkerRuntimeStatus::UpstreamHeaderValueInvalid,
            "build upstream header",
            error,
        )
    }
}

impl From<reqwest::header::InvalidHeaderName> for AttestedWorkerError {
    fn from(error: reqwest::header::InvalidHeaderName) -> Self {
        Self::runtime(
            AttestedWorkerRuntimeStatus::UpstreamHeaderNameInvalid,
            "build upstream header",
            error,
        )
    }
}

pub(crate) type UpstreamWebSocket = TransportWebSocketStream<UpstreamRawStream>;

pub(crate) struct UpstreamWebSocketConnection {
    pub(crate) websocket: UpstreamWebSocket,
    pub(crate) response_headers: hyper::HeaderMap,
    pub(crate) proxy_display_name: Option<String>,
    pub(crate) latency: UsageReceiptLatencyMetrics,
    pub(crate) allowed_domains: Vec<String>,
    pub(crate) attachment: Option<
        tokio::sync::watch::Receiver<primerouter_transport::grpc::resumable::AttachmentState>,
    >,
}

#[derive(Debug)]
pub(crate) struct UpstreamWebSocketConnectError {
    source: WebSocketConnectError,
    proxy_display_name: Option<String>,
    worker_error: Option<Box<AttestedWorkerError>>,
}

impl UpstreamWebSocketConnectError {
    pub(crate) fn status(&self) -> Option<u16> {
        self.source.status()
    }

    pub(crate) fn headers(&self) -> &hyper::HeaderMap {
        self.source.headers()
    }

    pub(crate) fn body(&self) -> Option<&str> {
        self.source.body()
    }

    pub(crate) fn proxy_display_name(&self) -> Option<&str> {
        self.proxy_display_name.as_deref()
    }
}

impl fmt::Display for UpstreamWebSocketConnectError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.source, formatter)
    }
}

impl std::error::Error for UpstreamWebSocketConnectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.worker_error
            .as_deref()
            .map(|e| e as &(dyn std::error::Error + 'static))
            .or(Some(&self.source))
    }
}

impl From<WebSocketConnectError> for UpstreamWebSocketConnectError {
    fn from(error: WebSocketConnectError) -> Self {
        Self {
            source: error,
            proxy_display_name: None,
            worker_error: None,
        }
    }
}

impl UpstreamWebSocketConnectError {
    fn worker(operation: &'static str, error: AttestedWorkerError) -> Self {
        let source = WebSocketConnectError::new(
            TransportErrorCode::WebSocketHandshakeFailed,
            operation,
            &error,
        );
        Self {
            source,
            proxy_display_name: None,
            worker_error: Some(Box::new(error)),
        }
    }

    fn proxy(proxy_display_name: String, error: WebSocketConnectError) -> Self {
        Self {
            // A completed upstream handshake retains its HTTP status, headers and body.
            source: error,
            proxy_display_name: Some(proxy_display_name),
            worker_error: None,
        }
    }

    pub(crate) fn into_attested_worker_error(self, provider: &str) -> AttestedWorkerError {
        if let Some(error) = self.worker_error {
            return *error;
        }
        if let Some(proxy) = self.proxy_display_name {
            return AttestedWorkerError::proxy_unavailable(proxy, self.source);
        }
        AttestedWorkerError::upstream_transport_failure(provider, self.source.code(), self.source)
    }
}

pub(crate) type UpstreamDirectStream = EitherIo<TcpStream, PartnerUpstreamStream>;
pub(crate) type UpstreamRawStream = EitherIo<UpstreamDirectStream, ProxyStream>;

/// Read only execution selectors from the final request, before encoding.
/// This records supplied values without interpreting model-specific defaults.
pub(crate) fn observed_thinking(
    value: &serde_json::Value,
) -> primerouter_trust::UsageReceiptThinking {
    primerouter_trust::UsageReceiptThinking {
        mode: value
            .pointer("/thinking/type")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .or_else(|| {
                value
                    .get("enable_thinking")
                    .and_then(serde_json::Value::as_bool)
                    .map(|enabled| if enabled { "enabled" } else { "disabled" }.to_string())
            }),
        budget_tokens: value
            .pointer("/thinking/budget_tokens")
            .or_else(|| value.get("thinking_budget"))
            .and_then(serde_json::Value::as_u64),
    }
}

pub(crate) fn observed_service_tier(value: &serde_json::Value) -> Option<String> {
    value
        .get("service_tier")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

pub(crate) fn observed_service_tier_from_json(
    json: &primerouter_public_api::RequestJson<'_>,
) -> Option<String> {
    json.get("service_tier")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// Bytes and their actual content coding travel together to the send boundary.
pub(crate) struct EncodedHttpBody {
    pub(crate) bytes: primerouter_transport::http::async_client::HttpRequestBody,
    pub(crate) content_encoding: Option<&'static str>,
    pub(crate) sent_model: Option<String>,
    pub(crate) sent_service_tier: Option<String>,
    pub(crate) sent_speed: Option<String>,
    pub(crate) sent_service_tier_observed: Option<bool>,
    pub(crate) thinking: primerouter_trust::UsageReceiptThinking,
}

#[derive(Debug, Clone)]
pub(crate) struct UpstreamHttpRequest {
    inner: AsyncHttpRequest,
    sent_model: Option<String>,
    sent_service_tier: Option<String>,
    sent_speed: Option<String>,
    sent_service_tier_observed: Option<bool>,
    thinking: Option<primerouter_trust::UsageReceiptThinking>,
}

impl UpstreamHttpRequest {
    pub(crate) fn get(url: impl Into<String>) -> Self {
        Self {
            inner: AsyncHttpRequest::get(url),
            sent_model: None,
            sent_service_tier: None,
            sent_speed: None,
            sent_service_tier_observed: None,
            thinking: None,
        }
    }

    pub(crate) fn post(url: impl Into<String>) -> Self {
        Self::method_request(hyper::Method::POST, url)
    }

    pub(crate) fn method_request(method: hyper::Method, url: impl Into<String>) -> Self {
        Self {
            inner: AsyncHttpRequest::new(method, url),
            sent_model: None,
            sent_service_tier: None,
            sent_speed: None,
            sent_service_tier_observed: None,
            thinking: None,
        }
    }

    pub(crate) fn bearer_auth(mut self, token: &str) -> AttestedWorkerResult<Self> {
        self.inner = self.inner.bearer_auth(token).map_err(|error| {
            AttestedWorkerError::runtime(
                crate::domain::error::AttestedWorkerRuntimeStatus::UpstreamAuthorizationHeaderInvalid,
                "build upstream authorization header",
                error,
            )
        })?;
        Ok(self)
    }

    pub(crate) fn header(mut self, name: &'static str, value: &str) -> AttestedWorkerResult<Self> {
        self.inner = self.inner.header(name, value).map_err(|error| {
            AttestedWorkerError::runtime(
                crate::domain::error::AttestedWorkerRuntimeStatus::UpstreamHeaderInvalid,
                "build upstream header",
                error,
            )
        })?;
        Ok(self)
    }

    pub(crate) fn headers(mut self, headers: HeaderMap) -> Self {
        self.inner = self.inner.headers(headers);
        self
    }

    pub(crate) fn with_sent_model(mut self, model: String) -> Self {
        self.sent_model = Some(model);
        self
    }

    /// A compiled body is sent as its own JSON text.
    pub(crate) fn json_source(
        self,
        body: &primerouter_compat_contract::source::SourceText,
    ) -> AttestedWorkerResult<Self> {
        Ok(self
            .header("content-type", "application/json")?
            .source_body(body))
    }

    pub(crate) fn json(mut self, value: &serde_json::Value) -> AttestedWorkerResult<Self> {
        self.thinking = Some(observed_thinking(value));
        self.sent_model = value
            .get("model")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        self.sent_service_tier = observed_service_tier(value);
        self.sent_speed = value
            .get("speed")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        self.sent_service_tier_observed = Some(true);
        self.inner = self.inner.json(value).map_err(|error| {
            AttestedWorkerError::runtime(
                crate::domain::error::AttestedWorkerRuntimeStatus::UpstreamJsonRequestSerializationFailed,
                "encode upstream JSON request",
                error,
            )
        })?;
        Ok(self)
    }

    pub(crate) fn body(mut self, body: Vec<u8>) -> Self {
        if let Ok(text) = std::str::from_utf8(&body) {
            self.record_sent_controls(text);
        }
        self.inner = self.inner.body(body);
        self
    }

    /// A body of bytes that are not JSON (multipart): sent as they are, without a copy.
    pub(crate) fn bytes_body(mut self, body: bytes::Bytes) -> Self {
        self.inner = self.inner.body_parts(vec![body]);
        self
    }

    /// A body sent from shared pieces. Receipt controls are read from actual
    /// source ranges; the JSON skeleton supplies locations, never their values.
    pub(crate) fn source_body(
        mut self,
        text: &primerouter_compat_contract::source::SourceText,
    ) -> Self {
        if let Ok(json) = primerouter_public_api::RequestJson::parse_source(text) {
            self.record_sent_projection(&json);
        }
        self.inner = self.inner.request_body(request_body_from_source(text));
        self
    }

    /// The receipt records only the model and thinking controls, which are read from the borrowed
    /// text; a body that is not JSON (multipart) has none.
    fn record_sent_controls(&mut self, text: &str) {
        if let Ok(json) = primerouter_public_api::RequestJson::parse(text) {
            self.record_sent_projection(&json);
        }
    }

    fn record_sent_projection(&mut self, json: &primerouter_public_api::RequestJson<'_>) {
        self.sent_model = json
            .get("model")
            .and_then(|value| value.as_str())
            .map(|model| model.into_owned());
        self.sent_service_tier = observed_service_tier_from_json(json);
        self.sent_speed = json
            .get("speed")
            .and_then(|v| v.as_str())
            .map(|s| s.into_owned());
        self.sent_service_tier_observed = Some(true);
        let control = |key: &str| json.get(key).map(|value| value.to_value());
        self.thinking = Some(observed_thinking(&serde_json::json!({
            "thinking": control("thinking"),
            "enable_thinking": control("enable_thinking"),
            "thinking_budget": control("thinking_budget"),
        })));
    }

    pub(crate) fn encoded_body(mut self, body: EncodedHttpBody) -> Self {
        if let Some(encoding) = body.content_encoding {
            let mut headers = HeaderMap::new();
            headers.insert(
                hyper::header::CONTENT_ENCODING,
                hyper::header::HeaderValue::from_static(encoding),
            );
            self.inner = self.inner.headers(headers);
        }
        self.sent_model = body.sent_model;
        self.sent_service_tier = body.sent_service_tier;
        self.sent_speed = body.sent_speed;
        self.sent_service_tier_observed = body.sent_service_tier_observed;
        self.thinking = Some(body.thinking);
        self.inner = self.inner.request_body(body.bytes);
        self
    }

    pub(crate) fn transport_profile(mut self, profile: UpstreamTransportFingerprint) -> Self {
        self.inner = self.inner.transport_profile(profile);
        self
    }

    pub(crate) fn fingerprint_pool_partition(self, partition: impl Into<String>) -> Self {
        #[cfg(feature = "transport-fingerprint")]
        {
            let mut request = self;
            request.inner = request.inner.fingerprint_pool_partition(partition);
            request
        }
        #[cfg(not(feature = "transport-fingerprint"))]
        {
            let _ = partition;
            self
        }
    }

    pub(crate) fn fingerprint_pool_partition_for_credential(
        self,
        credential: &StoredPartnerCredential,
    ) -> Self {
        self.fingerprint_pool_partition(format!(
            "provider:{}|channel:{}|account:{}|key:{}|registration:{}|binding:{}|revision:{}|worker-generation:{}",
            credential.llm_provider_code,
            credential.channel_id,
            credential.upstream_account_id,
            credential.partner_llm_account_key,
            credential.credential_registration_id(),
            credential.binding_id(),
            credential.runtime_config_revision(),
            credential.attested_worker_generation()
        ))
    }

    pub(crate) fn fingerprint_pool_partition_for_payload(
        self,
        provider_code: &str,
        channel_id: &str,
        credential: &primerouter_trust::PartnerCredentialPayload,
    ) -> Self {
        let registration_id = credential.credential_registration_id.trim();
        let binding_id = credential.binding_id.trim();
        if registration_id.is_empty() || binding_id.is_empty() {
            return self;
        }
        self.fingerprint_pool_partition(format!(
            "payload|provider:{}|channel:{}|account:{}|registration:{}|binding:{}|revision:{}|worker-generation:{}",
            provider_code,
            channel_id,
            credential.upstream_account_id,
            registration_id,
            binding_id,
            credential.runtime_config_revision,
            credential.attested_worker_generation.unwrap_or_default()
        ))
    }

    fn url(&self) -> &str {
        self.inner.url()
    }

    fn into_inner(self) -> AsyncHttpRequest {
        self.inner
    }
}

#[derive(Debug, Clone)]
pub(crate) struct UpstreamHttpResponse {
    inner: AsyncHttpResponse,
    latency: UsageReceiptLatencyMetrics,
    provider: String,
    raw_observed_at_transport: bool,
}

impl UpstreamHttpResponse {
    fn new(
        inner: AsyncHttpResponse,
        latency: UsageReceiptLatencyMetrics,
        provider: impl Into<String>,
    ) -> Self {
        Self {
            inner,
            latency,
            provider: provider.into(),
            raw_observed_at_transport: false,
        }
    }

    pub(crate) fn raw_observed_at_transport(&self) -> bool {
        self.raw_observed_at_transport
    }

    pub(crate) fn status(&self) -> u16 {
        self.inner.status()
    }

    pub(crate) fn is_success(&self) -> bool {
        self.inner.is_success()
    }

    pub(crate) fn headers(&self) -> &HeaderMap {
        self.inner.headers()
    }

    pub(crate) fn text(&self) -> AttestedWorkerResult<String> {
        self.inner.text().map_err(|error| {
            AttestedWorkerError::upstream_response_failure(
                AttestedWorkerRuntimeStatus::UpstreamResponseBodyTextDecodeFailed,
                self.provider.clone(),
                error,
            )
        })
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        self.inner.bytes()
    }

    pub(crate) fn latency(&self) -> &UsageReceiptLatencyMetrics {
        &self.latency
    }
}

pub(crate) struct UpstreamHttpStreamingResponse {
    inner: AsyncHttpStreamingResponse,
    latency: UsageReceiptLatencyMetrics,
    proxy_display_name: Option<String>,
    signal_observer: Option<UpstreamSignalObserver>,
    tap: Option<crate::ports::execution_tap::Tap>,
    raw_observer: Option<RawHttpStreamObserver>,
    network: Option<crate::infrastructure::network_route::HttpTerminalObserver>,
}

impl UpstreamHttpStreamingResponse {
    fn new(
        inner: AsyncHttpStreamingResponse,
        latency: UsageReceiptLatencyMetrics,
        proxy_display_name: Option<String>,
    ) -> Self {
        Self {
            inner,
            latency,
            proxy_display_name,
            signal_observer: None,
            tap: None,
            raw_observer: None,
            network: None,
        }
    }

    pub(crate) fn raw_observed_at_transport(&self) -> bool {
        self.raw_observer.is_some()
    }

    pub(crate) fn status(&self) -> u16 {
        self.inner.status()
    }

    pub(crate) fn headers(&self) -> &HeaderMap {
        self.inner.headers()
    }

    pub(crate) fn latency(&self) -> &UsageReceiptLatencyMetrics {
        &self.latency
    }

    pub(crate) fn proxy_display_name(&self) -> Option<&str> {
        self.proxy_display_name.as_deref()
    }

    pub(crate) fn into_body(mut self) -> AsyncHttpByteStream {
        let content_type = self
            .headers()
            .get(hyper::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let status = self.status();
        let body = self.inner.into_body();
        let body = match self.tap.take() {
            Some(tap) => tap.stream("upstream-http-response", body),
            None => body,
        };
        // Original received bytes are recorded synchronously in the innermost
        // wrapper, before network observation or any asynchronous signal report.
        let body: AsyncHttpByteStream = if let Some(observer) = self.raw_observer.take() {
            Box::pin(futures_util::stream::unfold(
                (body, observer, false),
                |(mut body, mut observer, finished)| async move {
                    if finished {
                        return None;
                    }
                    match body.next().await {
                        Some(Ok(bytes)) => match observer.push(&bytes) {
                            Ok(()) => Some((Ok(bytes), (body, observer, false))),
                            Err(error) => Some((
                                Err(TransportError::with_source(
                                    TransportErrorCode::RawHttp1BodyReadFailed,
                                    "observe original upstream HTTP bytes",
                                    error,
                                )),
                                (body, observer, true),
                            )),
                        },
                        Some(Err(error)) => {
                            observer.failure(&AttestedWorkerError::upstream_transport(
                                "upstream stream",
                                TransportError::new(error.code(), error.to_string()),
                            ));
                            Some((Err(error), (body, observer, true)))
                        }
                        None => match observer.finish() {
                            Ok(()) => None,
                            Err(error) => Some((
                                Err(TransportError::with_source(
                                    TransportErrorCode::RawHttp1BodyReadFailed,
                                    "finish original upstream HTTP observation",
                                    error,
                                )),
                                (body, observer, true),
                            )),
                        },
                    }
                },
            ))
        } else {
            body
        };

        let body: AsyncHttpByteStream = if let Some(network) = self.network.take() {
            Box::pin(futures_util::stream::unfold(
                (body, network),
                |(mut body, mut network)| async move {
                    match body.next().await {
                        Some(chunk) => {
                            match &chunk {
                                Ok(bytes) => network.push(bytes),
                                Err(error) => {
                                    let failure = AttestedWorkerError::upstream_transport(
                                        "upstream stream",
                                        primerouter_transport::error::TransportError::new(
                                            error.code(),
                                            error.to_string(),
                                        ),
                                    );
                                    network.attempt.finish(
                                        primerouter_core::relay::NetworkTransportOutcome::NetworkFailure,
                                        false,
                                        "READ",
                                        Some(&failure),
                                    );
                                }
                            }
                            Some((chunk, (body, network)))
                        }
                        None => {
                            network.eof();
                            None
                        }
                    }
                },
            ))
        } else {
            body
        };

        if !content_type.is_empty()
            && !content_type.starts_with("text/event-stream")
            && !content_type.contains("json")
            && status < 400
        {
            return body;
        }
        let sse = content_type.starts_with("text/event-stream");
        let http_error = status >= 400;
        let Some(observer) = self.signal_observer else {
            return body;
        };
        let frames = UpstreamSignalFrames::new(observer, sse, http_error);
        Box::pin(futures_util::stream::unfold(
            (body, frames),
            |(mut body, mut frames)| async move {
                match body.next().await {
                    Some(chunk) => {
                        if let Ok(bytes) = &chunk {
                            frames.push(bytes).await;
                        }
                        Some((chunk, (body, frames)))
                    }
                    None => {
                        frames.finish().await;
                        None
                    }
                }
            },
        ))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct UpstreamHttpClient {
    diagnostic: bool,
    outbound_observer: Option<crate::domain::outbound_observation::OutboundObservation>,
    raw_observer: Option<RawHttpResponseObservation>,
    execution_config_sha256: Option<String>,
    attested_worker_config: AttestedWorkerConfig,
    relay_channel: Channel,
    route: AttestedWorkerUpstreamRoute,
    llm_provider_id: String,
    proxy: Option<PartnerProxyConfig>,
    proxy_registration_id: String,
    proxy_runtime_config_revision: u64,
    signal_observer: Option<UpstreamSignalObserver>,
    tap: Option<crate::ports::execution_tap::Tap>,
    network: Option<crate::infrastructure::network_route::NetworkContext>,
    custom_endpoint_policy: primerouter_transport::ssrf::CustomEndpointPolicy,
    allowed_upstream_domains: Vec<String>,
    allowed_upstream_domains_exact: bool,
}

impl UpstreamHttpClient {
    pub(crate) fn with_allowed_upstream_domains(
        mut self,
        domains: Vec<String>,
        exact: bool,
    ) -> Self {
        self.allowed_upstream_domains = domains;
        self.allowed_upstream_domains_exact = exact;
        self
    }

    pub(crate) fn with_credential_scope(mut self, credential: &StoredPartnerCredential) -> Self {
        self.allowed_upstream_domains = credential.allowed_upstream_domains().to_vec();
        self.allowed_upstream_domains_exact = credential.allowed_upstream_domains_exact();
        if self.proxy_registration_id.is_empty() {
            self.proxy_registration_id = credential.credential_registration_id().to_owned();
            self.proxy_runtime_config_revision = credential.runtime_config_revision();
        }
        if self.network.is_none() {
            self.network = crate::infrastructure::network_route::NetworkContext::new(
                &self.attested_worker_config,
                &self.relay_channel,
                credential,
                &self.route,
                "",
            )
            .ok();
        }
        self
    }

    pub(crate) fn with_network_context(
        mut self,
        credential: &StoredPartnerCredential,
        request_id: &str,
    ) -> AttestedWorkerResult<Self> {
        if self.allowed_upstream_domains.is_empty() {
            self.allowed_upstream_domains = credential.allowed_upstream_domains().to_vec();
            self.allowed_upstream_domains_exact = credential.allowed_upstream_domains_exact();
        }
        if self.proxy_registration_id.is_empty() {
            self.proxy_registration_id = credential.credential_registration_id().to_owned();
            self.proxy_runtime_config_revision = credential.runtime_config_revision();
        }
        self.network = Some(crate::infrastructure::network_route::NetworkContext::new(
            &self.attested_worker_config,
            &self.relay_channel,
            credential,
            &self.route,
            request_id,
        )?);
        Ok(self)
    }

    pub(crate) fn with_network_turn_source(
        mut self,
        source: std::sync::Arc<std::sync::Mutex<String>>,
    ) -> Self {
        self.network = self.network.map(|context| context.with_turn_source(source));
        self
    }
    pub(crate) async fn subscription_transport(
        &self,
        credential: &StoredPartnerCredential,
        request_id: &str,
        url: &str,
    ) -> AttestedWorkerResult<bool> {
        // Internal probes/review calls only register their egress binding. They have
        // no buyer route and must not read or change a buyer's transport choice.
        if !self
            .network
            .as_ref()
            .is_some_and(|context| context.is_business_request())
        {
            return Ok(false);
        }
        let context = crate::infrastructure::network_route::NetworkContext::new(
            &self.attested_worker_config,
            &self.relay_channel,
            credential,
            &self.route,
            request_id,
        )?;
        context.subscription_http(url).await
    }

    pub(crate) async fn network_attempt(
        &self,
        url: &str,
        transport: primerouter_core::relay::NetworkTransportKind,
    ) -> AttestedWorkerResult<crate::infrastructure::network_route::NetworkAttempt> {
        let attempt = match &self.network {
            Some(context) => context.begin(url, transport).await?,
            None => crate::infrastructure::network_route::NetworkAttempt::unscored(),
        };
        if let Some(observer) = &self.outbound_observer {
            attempt.register(observer);
        }
        Ok(attempt)
    }

    pub(crate) fn for_egress_diagnostic(mut self) -> Self {
        self.diagnostic = true;
        self
    }

    pub(crate) fn with_custom_endpoint_policy(
        mut self,
        policy: primerouter_transport::ssrf::CustomEndpointPolicy,
    ) -> Self {
        self.custom_endpoint_policy = policy;
        self
    }

    pub(crate) fn with_api_key_execution(
        self,
        config: Option<&crate::domain::api_key_execution::ApiKeyExecutionConfig>,
    ) -> Self {
        match config {
            Some(config) => self.with_custom_endpoint_policy(
                primerouter_transport::ssrf::CustomEndpointPolicy {
                    custom_endpoint: config.custom_endpoint,
                    allow_insecure_http: config.allow_insecure_http,
                },
            ),
            None => self,
        }
    }

    pub(crate) fn enforces_public_ssrf(&self) -> bool {
        self.route.mode == AttestedWorkerUpstreamRouteMode::AttestedWorker
            && !self.attested_worker_config.upstream.allow_private_addresses
    }

    pub(crate) fn validate_endpoint(&self, raw: &str) -> AttestedWorkerResult<()> {
        let invalid = endpoint_error;
        let url = reqwest::Url::parse(raw).map_err(|error| invalid(ErrorCause::source(error)))?;
        let _host = url.host_str().ok_or_else(|| {
            invalid(ErrorCause::message(
                "outbound URL requires a domain".to_string(),
            ))
        })?;
        if !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || raw
                .bytes()
                .any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace())
        {
            return Err(invalid(ErrorCause::message(
                "outbound URL must not contain credentials, fragments, or control characters"
                    .to_string(),
            )));
        }
        if self.custom_endpoint_policy.custom_endpoint {
            if url.port_or_known_default().is_none() {
                return Err(invalid(ErrorCause::message(
                    "custom upstream URL requires a valid port".to_string(),
                )));
            }
            if self.route.mode == AttestedWorkerUpstreamRouteMode::Partner {
                if !matches!(url.scheme(), "https" | "http" | "wss" | "ws") {
                    return Err(invalid(ErrorCause::message(
                        "custom upstream over Partner egress requires http, https, ws, or wss"
                            .to_string(),
                    )));
                }
            } else {
                primerouter_transport::ssrf::validate_scheme(
                    &url,
                    self.custom_endpoint_policy.allow_insecure_http,
                )
                .map_err(|error| {
                    AttestedWorkerError::upstream_transport(&self.llm_provider_id, error)
                })?;
            }
        } else if !matches!(url.scheme(), "https" | "wss")
            || url.port_or_known_default() != Some(443)
        {
            return Err(invalid(ErrorCause::message(
                "upstream requires HTTPS or WSS over verified TLS port 443".to_string(),
            )));
        }
        if self.diagnostic {
            if raw != crate::infrastructure::egress::OBSERVATION_URL
                && raw != crate::infrastructure::egress::FALLBACK_OBSERVATION_URL
            {
                return Err(invalid(ErrorCause::message(
                    "invalid diagnostic endpoint".to_string(),
                )));
            }
            return Ok(());
        }
        primerouter_trust::domain_allowlist::allows_url(
            raw,
            &self.allowed_upstream_domains,
            self.allowed_upstream_domains_exact,
        )
        .map_err(|error| {
            let status = match error {
                primerouter_trust::domain_allowlist::DomainAllowlistError::EmptyAllowlist => {
                    AttestedWorkerRuntimeStatus::AllowedUpstreamHostMissing
                }
                _ => AttestedWorkerRuntimeStatus::AllowedUpstreamHostRejected,
            };
            AttestedWorkerError::runtime_message(
                status,
                "validate upstream allowed domains",
                error.to_string(),
            )
        })?;
        Ok(())
    }

    /// Strict HTTPS public-domain validation for module-planned auxiliary HTTP dispatches.
    /// Rejects non-HTTPS schemes, literal IP addresses, and loopback/local hostnames.
    pub(crate) fn validate_public_https_endpoint(&self, raw: &str) -> AttestedWorkerResult<()> {
        self.validate_endpoint(raw)?;
        let url =
            reqwest::Url::parse(raw).map_err(|error| endpoint_error(ErrorCause::source(error)))?;
        if url.scheme() != "https" {
            return Err(endpoint_error(ErrorCause::message(
                "auxiliary outbound request requires HTTPS".to_string(),
            )));
        }
        let Some(host) = url.host_str() else {
            return Err(endpoint_error(ErrorCause::message(
                "auxiliary outbound request requires a host".to_string(),
            )));
        };
        let stripped = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .trim_end_matches('.');
        if stripped.parse::<std::net::IpAddr>().is_ok() {
            return Err(endpoint_error(ErrorCause::message(
                "auxiliary outbound request cannot target literal IP addresses".to_string(),
            )));
        }
        let lower = stripped.to_ascii_lowercase();
        if lower.is_empty()
            || lower == "localhost"
            || lower.ends_with(".localhost")
            || lower.ends_with(".local")
            || lower.ends_with(".internal")
            || !lower.contains('.')
        {
            return Err(endpoint_error(ErrorCause::message(
                "auxiliary outbound request requires a public domain".to_string(),
            )));
        }
        Ok(())
    }

    fn validate_request(&self, request: &UpstreamHttpRequest) -> AttestedWorkerResult<()> {
        self.validate_endpoint(request.url())?;
        if self.diagnostic {
            let (method, _, headers, body, _) = request.inner.clone().into_parts();
            if method != hyper::Method::GET || !headers.is_empty() || body.is_some() {
                return Err(endpoint_error(ErrorCause::message(
                    "diagnostic requests cannot carry credentials, headers, or bodies",
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn new(
        attested_worker_config: &AttestedWorkerConfig,
        relay_channel: Channel,
        route: AttestedWorkerUpstreamRoute,
        llm_provider_id: impl Into<String>,
        proxy: Option<PartnerProxyConfig>,
    ) -> Self {
        Self {
            attested_worker_config: attested_worker_config.clone(),
            diagnostic: false,
            relay_channel,
            route,
            llm_provider_id: llm_provider_id.into(),
            proxy,
            proxy_registration_id: String::new(),
            proxy_runtime_config_revision: 0,
            signal_observer: None,
            tap: None,
            network: None,
            outbound_observer: None,
            raw_observer: None,
            execution_config_sha256: None,
            custom_endpoint_policy: primerouter_transport::ssrf::CustomEndpointPolicy::default(),
            allowed_upstream_domains: Vec::new(),
            allowed_upstream_domains_exact: false,
        }
    }

    pub(crate) fn with_proxy_fence(
        mut self,
        registration_id: &str,
        runtime_config_revision: u64,
    ) -> Self {
        self.proxy_registration_id = registration_id.to_owned();
        self.proxy_runtime_config_revision = runtime_config_revision;
        self
    }

    pub(crate) async fn send(
        &self,
        request: UpstreamHttpRequest,
    ) -> AttestedWorkerResult<UpstreamHttpResponse> {
        crate::application::observation::observe("upstream.http.buffered", async {
            // One request and network attempt. Buffered delivery collects the
            // same raw-observed byte path as SSE, retaining facts before EOF,
            // report suspension, cancellation or a later read failure.
            let mut response = self.send_stream(request).await?;
            let status = response.status();
            let version = response.inner.version();
            let headers = response.headers().clone();
            let latency = response.latency().clone();
            let raw_observed_at_transport = response.raw_observed_at_transport();
            if let Some(observer) = &mut response.raw_observer {
                observer.buffered();
            }
            let mut body = response.into_body();
            let mut bytes = Vec::new();
            while let Some(chunk) = body.next().await {
                let chunk = chunk.map_err(|error| self.route_transport_error(error))?;
                bytes.extend_from_slice(&chunk);
            }
            let mut response = UpstreamHttpResponse::new(
                AsyncHttpResponse::new(status, version, headers, bytes::Bytes::from(bytes)),
                latency,
                self.llm_provider_id.clone(),
            );
            response.raw_observed_at_transport = raw_observed_at_transport;
            Ok(response)
        })
        .await
    }

    pub(crate) fn with_signal_observer(mut self, observer: Option<UpstreamSignalObserver>) -> Self {
        self.signal_observer = observer;
        self
    }

    pub(crate) fn signal_observer(&self) -> Option<&UpstreamSignalObserver> {
        self.signal_observer.as_ref()
    }

    pub(crate) async fn send_probe(
        &self,
        request: UpstreamHttpRequest,
    ) -> AttestedWorkerResult<UpstreamHttpResponse> {
        let retry_delays = crate::domain::worker_runtime_policy::current()?
            .document
            .retry
            .probe_transport_delays_ms
            .clone();
        for retry_delay in retry_delays.into_iter().map(Duration::from_millis) {
            match self.send(request.clone()).await {
                Ok(response) => return Ok(response),
                Err(error) if probe_transport_failure_is_retryable(&error) => {
                    tokio::time::sleep(retry_delay).await;
                }
                Err(error) => return Err(error),
            }
        }
        self.send(request).await
    }

    pub(crate) async fn send_stream(
        &self,
        request: UpstreamHttpRequest,
    ) -> AttestedWorkerResult<UpstreamHttpStreamingResponse> {
        crate::application::observation::observe("upstream.http.headers", async {
            self.validate_request(&request)?;
            let tap = self.record_http_request(&request);
            let network = self
                .network_attempt(
                    request.url(),
                    primerouter_core::relay::NetworkTransportKind::Http,
                )
                .await?;
            if let Some(observer) = &self.raw_observer {
                observer.begin_upstream_call();
            }
            self.observe_outbound(&request);
            let response = if self.proxy.is_some() {
                self.send_routed_stream(request).await
            } else {
                match self.route.mode {
                    AttestedWorkerUpstreamRouteMode::AttestedWorker => {
                        self.send_attested_worker_stream(request).await
                    }
                    AttestedWorkerUpstreamRouteMode::Partner => {
                        self.send_routed_stream(request).await
                    }
                }
            };
            let mut response = match response {
                Ok(response) => response,
                Err(error) => {
                    if let Some(tap) = &tap {
                        tap.error("upstream-http-send", &error);
                    }
                    if let Some(observer) = &self.raw_observer {
                        observer.call_failure(&error);
                    }
                    network.failure("CONNECT", &error);
                    network.flush().await;
                    return Err(error);
                }
            };
            if let Some(observer) = &self.raw_observer {
                let content_type = response
                    .headers()
                    .get(hyper::header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or("");
                let response_headers = response.headers().clone();
                response.raw_observer =
                    Some(observer.stream(content_type, response.status(), response_headers)?);
            }
            network.latency(response.latency().upstream_connect_millis);
            let sse = response
                .headers()
                .get(hyper::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with("text/event-stream"));
            response.network = Some(
                crate::infrastructure::network_route::HttpTerminalObserver::new(
                    network,
                    sse,
                    response.status(),
                ),
            );
            if let Some(tap) = &tap {
                let headers = tap.headers(response.headers());
                tap.json("upstream-http-response", || {
                    serde_json::json!({
                        "status": response.status(),
                        "headers": headers,
                        "captureLayer": "transport-output",
                    })
                });
            }
            response.tap = tap;
            self.observe_response(response.status());
            response.signal_observer = self.signal_observer.clone();
            Ok(response)
        })
        .await
    }

    fn record_http_request(
        &self,
        request: &UpstreamHttpRequest,
    ) -> Option<crate::ports::execution_tap::Tap> {
        let tap = self
            .tap
            .as_ref()
            .filter(|tap| tap.is_enabled())?
            .attempt("http");
        let (method, url, headers, body, _) = request.inner.clone().into_parts();
        let body = body.map(|body| body.into_vec());
        let encodings = headers
            .get_all(hyper::header::CONTENT_ENCODING)
            .iter()
            .map(|value| value.to_str())
            .collect::<Result<Vec<_>, _>>();
        tap.json("upstream-http-request", || {
            serde_json::json!({
                "method": method.as_str(),
                "url": url,
                "headers": tap.headers(&headers),
                "captureLayer": "transport-input",
                "hasBody": body.is_some(),
            })
        });
        if let Some(body) = body {
            tap.bytes("upstream-http-request-encoded", &body);
            match encodings {
                Ok(encodings) => {
                    match primerouter_transport::http::request::decode_http_request_body(
                        &body,
                        &encodings.join(","),
                    ) {
                        Ok(decoded) => tap.bytes("upstream-http-request", &decoded),
                        Err(error) => {
                            tap.error("upstream-http-request-decode", error);
                            tap.bytes("upstream-http-request-undecoded", &body);
                        }
                    }
                }
                Err(error) => {
                    tap.error("upstream-http-request-content-encoding", error);
                    tap.bytes("upstream-http-request-undecoded", &body);
                }
            }
        }
        Some(tap)
    }

    pub(crate) fn with_outbound_observer(
        mut self,
        request: &crate::domain::completion_request::CompletionRequest,
        credential: &crate::domain::credential::StoredPartnerCredential,
    ) -> AttestedWorkerResult<Self> {
        use sha2::{Digest, Sha256};
        self.raw_observer = Some(RawHttpResponseObservation::new(request, credential)?);
        let tap = crate::ports::execution_tap::Tap::for_request(request);
        tap.input(request);
        self.tap = Some(tap);
        self.outbound_observer = Some(request.observed_upstream.clone());
        let protocol = match request.upstream_operation().unwrap_or(request.inbound_operation()) {
            crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint::OpenAiResponses
            | crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint::OpenAiImagesGenerations
            | crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint::OpenAiImagesEdits => "responses",
            crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint::ClaudeMessages => "messages",
            crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint::AntigravityStreamGenerateContent
            | crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint::AntigravityGenerateContent => "antigravity",
            crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint::OpenAiChatCompletions => "chat",
            _ => "other",
        };
        let pinned = request.pinned_configuration()?;
        self.network = self
            .network
            .map(|context| context.with_observation_configuration(Some(pinned), protocol));
        self.execution_config_sha256 = request
            .request_fingerprint
            .as_ref()
            .and_then(|context| context.execution.as_ref())
            .and_then(|config| serde_json::to_vec(config).ok())
            .map(|bytes| format!("{:x}", Sha256::digest(bytes)));
        Ok(self)
    }

    fn observe_outbound(&self, request: &UpstreamHttpRequest) {
        let Some(observer) = &self.outbound_observer else {
            return;
        };
        let Ok(mut url) = reqwest::Url::parse(request.inner.url()) else {
            return;
        };
        url.set_query(None);
        url.set_fragment(None);
        let _ = url.set_username("");
        let _ = url.set_password(None);
        *observer.lock().unwrap_or_else(|error| error.into_inner()) =
            Some(primerouter_trust::UsageReceiptUpstream {
                url: url.to_string(),
                method: request.inner.method().to_string(),
                sent_model: request.sent_model.clone(),
                sent_service_tier: request.sent_service_tier.clone(),
                sent_speed: request.sent_speed.clone(),
                sent_service_tier_observed: request.sent_service_tier_observed,
                thinking: request.thinking.clone(),
                response_received: false,
                status: None,
                execution_config_sha256: self.execution_config_sha256.clone(),
                allowed_domains: self.allowed_upstream_domains.clone(),
            });
    }

    fn observe_response(&self, status: u16) {
        if let Some(observer) = &self.outbound_observer {
            if let Some(value) = observer
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .as_mut()
            {
                value.response_received = true;
                value.status = Some(status);
            }
        }
    }

    pub(crate) async fn connect_websocket(
        &self,
        url: &str,
        headers: HeaderMap,
        transport_profile: UpstreamTransportFingerprint,
    ) -> Result<UpstreamWebSocketConnection, UpstreamWebSocketConnectError> {
        self.validate_endpoint(url).map_err(|error| {
            UpstreamWebSocketConnectError::worker("authorize upstream websocket", error)
        })?;
        let tap = self
            .tap
            .as_ref()
            .filter(|tap| tap.is_enabled())
            .map(|tap| tap.attempt("websocket-handshake"));
        if let Some(tap) = &tap {
            tap.websocket_handshake_request(url, &headers);
        }
        let started_at = Instant::now();
        let timing = primerouter_transport::tls::ConnectionTimingObserver::new(started_at);
        let (_, stream, diagnostics) = self.open_route_stream(url).await.map_err(|error| {
            UpstreamWebSocketConnectError::worker("open upstream websocket route", error)
        })?;
        let proxy_display_name = self.proxy.as_ref().map(|proxy| proxy.display_name.clone());
        let WebSocketConnection {
            websocket,
            response_headers,
        } = connect_websocket_with_timing(url, headers, stream, transport_profile, timing.clone())
            .await
            .inspect_err(|error| {
                if let Some(tap) = &tap {
                    if let Some(status) = error.status() {
                        tap.websocket_handshake_response(status, error.headers(), error.body());
                    }
                    tap.error("upstream-websocket-handshake", error);
                }
            })
            .map_err(|error| {
                if error
                    .status()
                    .is_some_and(|status| (300..400).contains(&status))
                {
                    return UpstreamWebSocketConnectError::from(WebSocketConnectError::new(
                        TransportErrorCode::UpstreamRedirectBlocked,
                        "connect websocket",
                        format!(
                            "upstream websocket redirect HTTP {} is blocked by outbound domain policy",
                            error.status().unwrap_or_default()
                        ),
                    ));
                }
                match proxy_display_name.as_ref() {
                    Some(proxy_display_name) => {
                        UpstreamWebSocketConnectError::proxy(proxy_display_name.clone(), error)
                    }
                    None => UpstreamWebSocketConnectError::from(error),
                }
            })?;
        if let Some(tap) = &tap {
            tap.websocket_handshake_response(101, &response_headers, None);
        }
        let mut latency = diagnostics.finish_tls(timing.elapsed_millis());
        latency.attested_worker_upstream_headers_latency_millis = Some(elapsed_millis(started_at));
        Ok(UpstreamWebSocketConnection {
            websocket,
            response_headers,
            proxy_display_name,
            latency,
            allowed_domains: self.allowed_upstream_domains.clone(),
            attachment: diagnostics.attachment(),
        })
    }

    pub(crate) fn route_cache_key(&self) -> String {
        use sha2::{Digest, Sha256};
        let proxy = self
            .proxy
            .as_ref()
            .map(|proxy| {
                format!(
                    "{:x}",
                    Sha256::digest(serde_json::to_vec(proxy).expect("proxy config serializes"))
                )
            })
            .unwrap_or_default();
        let identity = format!(
            "{}:{}:{}",
            self.route.selected_partner_owner_user_id,
            self.route.selected_partner_instance_id,
            proxy
        );
        match self.route.mode {
            AttestedWorkerUpstreamRouteMode::AttestedWorker => {
                format!("attested_worker:{identity}")
            }
            AttestedWorkerUpstreamRouteMode::Partner => {
                format!("partner:{identity}")
            }
        }
    }

    #[cfg(feature = "transport-fingerprint")]
    fn transport_pool_route_scope(&self) -> String {
        let proxy_id = self
            .proxy
            .as_ref()
            .map(|proxy| proxy.proxy_id.as_str())
            .unwrap_or_default();
        format!(
            "route:{}|proxy-id:{}|proxy-registration:{}|proxy-revision:{}",
            self.route_cache_key(),
            proxy_id,
            self.proxy_registration_id,
            self.proxy_runtime_config_revision,
        )
    }

    pub(super) fn scope_request_pool_partition(
        &self,
        request: AsyncHttpRequest,
    ) -> AsyncHttpRequest {
        #[cfg(feature = "transport-fingerprint")]
        {
            if self.diagnostic {
                return request;
            }
            let Some(base) = request
                .fingerprint_pool_partition_value()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
            else {
                return request;
            };
            let scoped = format!("{base}|{}", self.transport_pool_route_scope());
            request.fingerprint_pool_partition(scoped)
        }
        #[cfg(not(feature = "transport-fingerprint"))]
        {
            request
        }
    }
}

fn probe_transport_failure_is_retryable(error: &AttestedWorkerError) -> bool {
    use crate::domain::error_classifier::{
        AccountFailureEffect, ErrorClassifier, FailureDisposition,
    };
    let decision = ErrorClassifier::classify_worker_error(error);
    decision.disposition == FailureDisposition::SwitchAccountTransient
        && matches!(
            decision.account_effect,
            AccountFailureEffect::None | AccountFailureEffect::ExcludePartnerInstance
        )
}

async fn connect_upstream_tcp(target: &str) -> AttestedWorkerResult<TcpStream> {
    connect_tcp_target_with_timeout(target, upstream_request_timeout())
        .await
        .map_err(|error| AttestedWorkerError::upstream_transport("upstream websocket", error))
}

fn upstream_request_timeout() -> Duration {
    Duration::from_millis(
        crate::domain::worker_runtime_policy::current()
            .expect("Worker runtime policy must be installed before HTTP transport")
            .document
            .upstream
            .request_timeout_ms,
    )
}

fn elapsed_millis(started_at: Instant) -> u64 {
    started_at.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

fn endpoint_error(detail: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(
        crate::domain::error::AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
        "validate upstream endpoint",
        ErrorCause::source(detail),
    )
}
