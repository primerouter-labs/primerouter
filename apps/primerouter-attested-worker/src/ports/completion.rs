use crate::domain::completion_pipeline::{AccountAttempt, InternalCompletionRequest};
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{AttestedWorkerError, AttestedWorkerResult};
use crate::domain::error_classifier::QuotaWindowSnapshot;
use crate::domain::upstream_facts::{UpstreamFactsHandle, UpstreamFactsRecorder};
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use base64::Engine as _;
use bytes::Bytes;
use futures_util::Stream;
use primerouter_trust::{UsageReceiptLatencyMetrics, UsageReceiptTransport};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

pub(crate) struct UpstreamCompletion {
    pub(crate) executed_operation:
        Option<crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint>,
    pub(crate) content: String,
    pub(crate) content_base64: Option<String>,
    pub(crate) content_type: Option<String>,
    pub(crate) facts: UpstreamFactsHandle,
    pub(crate) quota_windows: Vec<QuotaWindowSnapshot>,
    pub(crate) response_headers: Option<BTreeMap<String, String>>,
    pub(crate) latency: UsageReceiptLatencyMetrics,
    pub(crate) transport: Option<UsageReceiptTransport>,
}

impl UpstreamCompletion {
    pub(crate) fn text_with_content_type(
        content: String,
        content_type: Option<String>,
        facts: UpstreamFactsHandle,
        quota_windows: Vec<QuotaWindowSnapshot>,
    ) -> Self {
        Self {
            executed_operation: None,
            content,
            content_base64: None,
            content_type,
            facts,
            quota_windows,
            response_headers: None,
            latency: UsageReceiptLatencyMetrics::default(),
            transport: None,
        }
    }

    pub(crate) fn binary_with_content_type(
        bytes: &[u8],
        content_type: Option<String>,
        facts: UpstreamFactsHandle,
        quota_windows: Vec<QuotaWindowSnapshot>,
    ) -> Self {
        Self {
            executed_operation: None,
            content: String::new(),
            content_base64: Some(base64::engine::general_purpose::STANDARD.encode(bytes)),
            content_type,
            facts,
            quota_windows,
            response_headers: None,
            latency: UsageReceiptLatencyMetrics::default(),
            transport: None,
        }
    }

    pub(crate) fn with_response_headers(
        mut self,
        response_headers: Option<BTreeMap<String, String>>,
    ) -> Self {
        self.response_headers = response_headers;
        self
    }

    pub(crate) fn with_latency(mut self, latency: UsageReceiptLatencyMetrics) -> Self {
        self.latency = latency;
        self
    }

    pub(crate) fn with_transport(mut self, transport: Option<UsageReceiptTransport>) -> Self {
        self.transport = transport;
        self
    }
}

pub(crate) type CompletionUpstreamFuture<'a> =
    Pin<Box<dyn Future<Output = AttestedWorkerResult<UpstreamCompletion>> + Send + 'a>>;

pub(crate) struct UpstreamCompletionStream {
    /// Only untouched network chunks may install a raw metering observer.
    /// Buffered/WS projections already carry independently recorded facts.
    pub(crate) observe_raw_chunks: bool,
    /// Raw network observation was installed at the receive boundary. Keep
    /// upstream EOF/pre-output guards, but never install another fact parser.
    pub(crate) raw_observed_at_transport: bool,
    pub(crate) executed_operation:
        Option<crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint>,
    pub(crate) content_type: Option<String>,
    pub(crate) quota_windows: Vec<QuotaWindowSnapshot>,
    pub(crate) response_headers: Option<BTreeMap<String, String>>,
    pub(crate) facts: UpstreamFactsHandle,
    pub(crate) latency: UsageReceiptLatencyMetrics,
    pub(crate) transport: Option<UsageReceiptTransport>,
    pub(crate) proxy_display_name: Option<String>,
    pub(crate) delivery: CompletionStreamDelivery,
    pub(crate) chunks: Pin<Box<dyn Stream<Item = AttestedWorkerResult<Bytes>> + Send + 'static>>,
}

pub(crate) trait CompletionStreamFailureRenderer: Send + Sync {
    fn render_failure(&self, error: &AttestedWorkerError) -> AttestedWorkerResult<Vec<u8>>;
}

/// Failure rendering is delivery behavior; all facts live in the attempt recorder.
#[derive(Clone)]
pub(crate) struct CompletionStreamDelivery {
    recorder: UpstreamFactsRecorder,
    failure_renderer: Arc<Mutex<Option<Arc<dyn CompletionStreamFailureRenderer>>>>,
}

impl CompletionStreamDelivery {
    pub(crate) fn new(recorder: UpstreamFactsRecorder) -> Self {
        Self {
            recorder,
            failure_renderer: Arc::new(Mutex::new(None)),
        }
    }

    pub(crate) fn set_failure_renderer(&self, renderer: Arc<dyn CompletionStreamFailureRenderer>) {
        *self
            .failure_renderer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(renderer);
    }

    pub(crate) fn fail(&self, error: &AttestedWorkerError) -> Vec<u8> {
        let renderer = self
            .failure_renderer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let (bytes, rendering_failure) = match renderer {
            Some(renderer) => match renderer.render_failure(error) {
                Ok(bytes) if !bytes.is_empty() => (bytes, None),
                Ok(bytes) => (
                    bytes,
                    Some(
                        "stream failure frame was not emitted: renderer returned no frame"
                            .to_string(),
                    ),
                ),
                Err(render_error) => (
                    Vec::new(),
                    Some(format!(
                        "stream failure frame was not emitted: {}",
                        render_error.internal_diagnostic(),
                    )),
                ),
            },
            None => (
                Vec::new(),
                Some("stream failure frame was not emitted: no renderer was installed".to_string()),
            ),
        };
        self.recorder.record_delivery_failure(
            error,
            !bytes.is_empty(),
            rendering_failure.as_deref(),
        );
        bytes
    }
}

impl UpstreamCompletionStream {
    pub(crate) fn from_completion(
        completion: UpstreamCompletion,
        recorder: UpstreamFactsRecorder,
    ) -> Self {
        let bytes = completion
            .content_base64
            .as_ref()
            .and_then(|content| {
                base64::engine::general_purpose::STANDARD
                    .decode(content)
                    .ok()
            })
            .unwrap_or_else(|| completion.content.into_bytes());
        let chunks = tokio_stream::iter(vec![Ok(Bytes::from(bytes))]);
        Self {
            observe_raw_chunks: false,
            raw_observed_at_transport: false,
            executed_operation: completion.executed_operation,
            content_type: completion.content_type,
            quota_windows: completion.quota_windows,
            response_headers: completion.response_headers,
            facts: completion.facts,
            latency: completion.latency,
            transport: completion.transport,
            proxy_display_name: None,
            delivery: CompletionStreamDelivery::new(recorder),
            chunks: Box::pin(chunks),
        }
    }
}

pub(crate) type CompletionUpstreamStreamFuture<'a> =
    Pin<Box<dyn Future<Output = AttestedWorkerResult<UpstreamCompletionStream>> + Send + 'a>>;

pub(crate) trait CompletionUpstreamPort: Send + Sync + 'static {
    /// Estimate visible input using the request's pinned protocol interpreter.
    /// This is for host limits and must never populate observed upstream usage.
    fn estimate_completion_input_tokens(
        &self,
        request: &CompletionRequest,
    ) -> AttestedWorkerResult<usize>;
    fn prepare_attempt(
        &self,
        attempt: AccountAttempt,
    ) -> Pin<Box<dyn Future<Output = AttestedWorkerResult<AccountAttempt>> + Send + '_>>;
    fn bind_public_request(
        &self,
        request: CompletionRequest,
    ) -> AttestedWorkerResult<CompletionRequest>;
    fn public_contract<'a>(
        &'a self,
        hash: &'a str,
    ) -> Pin<
        Box<
            dyn Future<
                    Output = AttestedWorkerResult<
                        Arc<primerouter_public_api::PublicProtocolContract>,
                    >,
                > + Send
                + 'a,
        >,
    >;
    fn fingerprint_platform_snapshot(
        &self,
        _request: &CompletionRequest,
    ) -> crate::domain::request_fingerprint::FingerprintPlatformSnapshot {
        Default::default()
    }

    fn complete_user<'a>(
        &'a self,
        route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        attempt: AccountAttempt,
    ) -> CompletionUpstreamFuture<'a>;

    fn complete_user_stream<'a>(
        &'a self,
        route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        attempt: AccountAttempt,
    ) -> CompletionUpstreamStreamFuture<'a>;

    fn resolve_upstream_operation(
        &self,
        credential: &StoredPartnerCredential,
        completion: &CompletionRequest,
    ) -> AttestedWorkerResult<crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint>;

    fn complete_internal<'a>(
        &'a self,
        route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        request: &'a InternalCompletionRequest,
    ) -> CompletionUpstreamFuture<'a>;

    fn complete_internal_stream<'a>(
        &'a self,
        route: AttestedWorkerUpstreamRoute,
        credential: &'a StoredPartnerCredential,
        request: &'a InternalCompletionRequest,
    ) -> CompletionUpstreamStreamFuture<'a>;
}

pub(crate) type SharedCompletionUpstreamPort = Arc<dyn CompletionUpstreamPort>;
