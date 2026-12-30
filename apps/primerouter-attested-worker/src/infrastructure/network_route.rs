//! Transport facts only. All scores, epochs and admission decisions belong to Relay.
use crate::application::config::AttestedWorkerConfig;
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::ObservationProtocol;
use crate::domain::upstream_route::{AttestedWorkerUpstreamRoute, AttestedWorkerUpstreamRouteMode};
use crate::infrastructure::coordinator::{coordinator_client, coordinator_request};
use crate::infrastructure::coordinator_error::AttestedWorkerCoordinatorError;
use primerouter_core::relay::{NetworkTransportKind, NetworkTransportOutcome};
use primerouter_error_contract::{ErrorContract, FailureRecord};
use primerouter_proto::attested_worker_coordinator::{
    NetworkTransportResult, NetworkTransportStart, SubscriptionTransportRequest,
};
use primerouter_trust::UsageReceiptOutcomeStatus;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use tonic::transport::Channel;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum NetworkAttemptPhase {
    Connect,
    Headers,
    Read,
    Terminal,
    Observation,
    Cancel,
    Lease,
    CpaEgressBridge,
}

impl NetworkAttemptPhase {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Connect => "CONNECT",
            Self::Headers => "HEADERS",
            Self::Read => "READ",
            Self::Terminal => "TERMINAL",
            Self::Observation => "OBSERVATION",
            Self::Cancel => "CANCEL",
            Self::Lease => "LEASE",
            Self::CpaEgressBridge => "cpa.egress_bridge",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct NetworkContext {
    config: AttestedWorkerConfig,
    channel: Channel,
    registration: String,
    binding: String,
    revision: u64,
    generation: u64,
    proxy_id: String,
    configured_proxy_ids: Vec<String>,
    direct_fallback_allowed: bool,
    request_id: String,
    turn_source: Option<Arc<std::sync::Mutex<String>>>,
    scored: bool,
    observation: Option<crate::domain::compatibility::PinnedFingerprintBundle>,
    observation_protocol: ObservationProtocol,
}

impl NetworkContext {
    pub(crate) fn new(
        config: &AttestedWorkerConfig,
        channel: &Channel,
        credential: &StoredPartnerCredential,
        route: &AttestedWorkerUpstreamRoute,
        request_id: &str,
    ) -> AttestedWorkerResult<Self> {
        let proxy_id = credential
            .effective_proxy()?
            .map(|p| p.proxy_id.clone())
            .unwrap_or_default();
        let payload = credential.credential_payload();
        let mut configured_proxy_ids = Vec::new();
        let mut current = payload.proxy.as_ref();
        let mut direct_fallback_allowed = false;
        while let Some(proxy) = current {
            configured_proxy_ids.push(proxy.proxy_id.clone());
            if proxy.fallback_mode == primerouter_trust::PartnerProxyFallbackMode::Direct {
                direct_fallback_allowed = true;
            }
            current = proxy.fallback_proxy.as_deref();
        }
        Ok(Self {
            config: config.clone(),
            channel: channel.clone(),
            registration: credential.credential_registration_id().into(),
            binding: credential.binding_id().into(),
            revision: credential.runtime_config_revision(),
            generation: credential.attested_worker_generation(),
            scored: !proxy_id.is_empty() || route.mode == AttestedWorkerUpstreamRouteMode::Partner,
            proxy_id,
            configured_proxy_ids,
            direct_fallback_allowed,
            request_id: request_id.into(),
            turn_source: None,
            observation: None,
            observation_protocol: ObservationProtocol::Other,
        })
    }

    pub(crate) fn with_observation_configuration(
        mut self,
        pinned: Option<crate::domain::compatibility::PinnedFingerprintBundle>,
        protocol: ObservationProtocol,
    ) -> Self {
        self.observation = pinned;
        self.observation_protocol = protocol;
        self
    }

    pub(crate) fn with_turn_source(mut self, source: Arc<std::sync::Mutex<String>>) -> Self {
        self.turn_source = Some(source);
        self
    }
    fn current_request_id(&self) -> String {
        self.turn_source
            .as_ref()
            .map(|source| source.lock().unwrap_or_else(|p| p.into_inner()).clone())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| self.request_id.clone())
    }
    pub(crate) fn is_business_request(&self) -> bool {
        !self.current_request_id().is_empty()
    }
    pub(crate) async fn subscription_http(&self, url: &str) -> AttestedWorkerResult<bool> {
        let parsed = reqwest::Url::parse(url).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
                "resolve subscription target",
                error,
            )
        })?;
        let message = SubscriptionTransportRequest {
            worker_incarnation_id: self.config.worker_incarnation_id.clone(),
            request_id: self.current_request_id(),
            binding_id: self.binding.clone(),
            target_host: parsed.host_str().unwrap_or_default().into(),
            verified_proxy_id: self.proxy_id.clone(),
        };
        let mut request = coordinator_request(&self.config, message).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::AccountStatusMetadataInvalid,
                "authenticate session transport",
                error,
            )
        })?;
        request.set_timeout(Duration::from_millis(
            crate::domain::worker_runtime_policy::current()?
                .document
                .network_route
                .rpc_timeout_ms,
        ));
        let result = coordinator_client(&self.channel)
            .resolve_subscription_transport(request)
            .await
            .map_err(|error| {
                AttestedWorkerCoordinatorError::Request {
                    method: "ResolveSubscriptionTransport",
                    source: error,
                }
                .into_partner_upstream_error("relay-network-admission")
            })?
            .into_inner();
        if !result.admitted {
            let failure: FailureRecord =
                serde_json::from_str(&result.failure_json).map_err(|error| {
                    AttestedWorkerError::runtime(
                        AttestedWorkerRuntimeStatus::PartnerCoordinatorRemoteErrorIdentityInvalid,
                        "decode session transport",
                        error,
                    )
                })?;
            return Err(AttestedWorkerError::partner_route_failure(
                "session transport",
                failure,
            ));
        }
        Ok(NetworkTransportKind::parse(&result.selected_transport)
            == Some(NetworkTransportKind::Http))
    }

    pub(crate) async fn begin(
        &self,
        url: &str,
        transport: NetworkTransportKind,
    ) -> AttestedWorkerResult<NetworkAttempt> {
        if !self.scored && self.configured_proxy_ids.is_empty() {
            return Ok(NetworkAttempt(None));
        }
        let parsed = reqwest::Url::parse(url).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid,
                "resolve network target",
                error,
            )
        })?;
        let policy = crate::domain::worker_runtime_policy::current()?;
        let timeout = Duration::from_millis(policy.document.network_route.rpc_timeout_ms);
        let attempt_id = uuid::Uuid::now_v7().to_string();
        let start = NetworkTransportStart {
            worker_incarnation_id: self.config.worker_incarnation_id.clone(),
            request_id: self.current_request_id(),
            transport_attempt_id: attempt_id.clone(),
            credential_registration_id: self.registration.clone(),
            binding_id: self.binding.clone(),
            runtime_config_revision: self.revision,
            worker_generation: self.generation,
            verified_proxy_id: self.proxy_id.clone(),
            configured_proxy_ids: self.configured_proxy_ids.clone(),
            direct_fallback_allowed: self.direct_fallback_allowed,
            target_host: parsed.host_str().unwrap_or_default().into(),
            target_port: parsed.port_or_known_default().unwrap_or(443).into(),
            transport: if self.request_id.is_empty() {
                NetworkTransportKind::Bind.as_str().into()
            } else {
                transport.as_str().into()
            },
        };
        let mut client = coordinator_client(&self.channel);
        let mut request = coordinator_request(&self.config, start).map_err(|e| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::AccountStatusMetadataInvalid,
                "authenticate network admission",
                e,
            )
        })?;
        request.set_timeout(timeout);
        let admission = match client.begin_network_transport(request).await {
            Ok(result) => result.into_inner(),
            Err(error) if self.request_id.is_empty() => {
                // Provisioning probes can precede activation. Registration is retried by maintenance/business admission.
                tracing::debug!(registration_id = %self.registration, status = ?error.code(), "network binding registration deferred");
                return Ok(NetworkAttempt::unscored());
            }
            Err(error) => {
                return Err(AttestedWorkerCoordinatorError::Request {
                    method: "BeginNetworkTransport",
                    source: error,
                }
                .into_partner_upstream_error("relay-network-admission"));
            }
        };
        if !admission.admitted {
            let failure: FailureRecord =
                serde_json::from_str(&admission.failure_json).map_err(|error| {
                    AttestedWorkerError::runtime(
                        AttestedWorkerRuntimeStatus::PartnerCoordinatorRemoteErrorIdentityInvalid,
                        "decode network admission",
                        error,
                    )
                })?;
            return Err(AttestedWorkerError::partner_route_failure(
                "network route",
                failure,
            ));
        }
        if admission.route_key.is_empty() {
            return Ok(NetworkAttempt(None));
        }
        let attempt = Arc::new(AttemptInner {
            context: self.clone(),
            attempt_id,
            token: admission.lease_token,
            finished: AtomicBool::new(false),
            delivered: Arc::new(AtomicBool::new(false)),
            delivery: Arc::new(tokio::sync::Notify::new()),
            connect_latency: std::sync::Mutex::new(None),
        });
        if admission.lease_until_unix_millis > 0 {
            start_lease_renewal(Arc::downgrade(&attempt));
        }
        Ok(NetworkAttempt(Some(attempt)))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct NetworkAttempt(Option<Arc<AttemptInner>>);
#[derive(Debug)]
struct AttemptInner {
    context: NetworkContext,
    attempt_id: String,
    token: String,
    finished: AtomicBool,
    delivered: Arc<AtomicBool>,
    delivery: Arc<tokio::sync::Notify>,
    connect_latency: std::sync::Mutex<Option<u64>>,
}
impl NetworkAttempt {
    pub(crate) fn register(
        &self,
        observation: &crate::domain::outbound_observation::OutboundObservation,
    ) {
        if let Some(inner) = &self.0 {
            observation.register_transport(inner.clone());
        }
    }
    pub(crate) async fn flush(&self) {
        let Some(inner) = &self.0 else {
            return;
        };
        let notified = inner.delivery.notified();
        if inner.delivered.load(Ordering::Acquire) || !inner.finished.load(Ordering::Acquire) {
            return;
        }
        if let Ok(policy) = crate::domain::worker_runtime_policy::current() {
            let _ = tokio::time::timeout(
                Duration::from_millis(policy.document.network_route.rpc_timeout_ms),
                notified,
            )
            .await;
        }
    }
    pub(crate) fn is_finished(&self) -> bool {
        self.0
            .as_ref()
            .is_none_or(|inner| inner.finished.load(Ordering::Acquire))
    }
    pub(crate) fn unscored() -> Self {
        Self(None)
    }
    pub(crate) fn latency(&self, millis: Option<u64>) {
        if let Some(inner) = &self.0 {
            *inner
                .connect_latency
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = millis;
        }
    }
    pub(crate) fn finish(
        &self,
        outcome: NetworkTransportOutcome,
        terminal: bool,
        phase: NetworkAttemptPhase,
        error: Option<&AttestedWorkerError>,
    ) {
        if let Some(inner) = &self.0 {
            inner.finish(outcome, terminal, phase, error);
        }
    }
    pub(crate) fn failure(&self, phase: NetworkAttemptPhase, error: &AttestedWorkerError) {
        use crate::domain::error::AttestedWorkerApiStatus;
        let network = matches!(
            error.status(),
            AttestedWorkerApiStatus::Transport(_) | AttestedWorkerApiStatus::ProxyUnavailable
        ) || matches!(
            error.status(),
            AttestedWorkerApiStatus::Runtime(
                AttestedWorkerRuntimeStatus::CompletionUpstreamStreamIdleTimedOut
                    | AttestedWorkerRuntimeStatus::PartnerUpstreamConnectResultTimedOut
                    | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketReadFailed
                    | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketReadTimedOut
                    | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketStreamClosed
                    | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketConnectFailed
                    | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketConnectTimedOut
                    | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteFailed
                    | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteTimedOut
            )
        );
        self.finish(
            if network {
                NetworkTransportOutcome::NetworkFailure
            } else {
                NetworkTransportOutcome::Neutral
            },
            false,
            phase,
            Some(error),
        );
    }
    /// Interpret only with the pair retained by this network attempt. A later
    /// activation can neither change an in-flight stream nor a pooled WS turn.
    pub(crate) fn json_event(&self, value: &serde_json::Value) -> AttestedWorkerResult<bool> {
        let Some(inner) = &self.0 else {
            return Ok(false);
        };
        let pinned = inner.context.observation.as_ref().ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
                "observe network terminal",
                "network attempt has no pinned compatibility pair",
            )
        })?;
        let observed = crate::infrastructure::provider::error_identity::observe_event(
            pinned,
            inner.context.observation_protocol,
            value,
        )?;
        if !observed.valid {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid,
                "observe network terminal",
                "upstream event cannot be interpreted by the pinned module",
            ));
        }
        if observed.done {
            self.finish(
                NetworkTransportOutcome::Success,
                true,
                NetworkAttemptPhase::Terminal,
                None,
            );
            return Ok(true);
        }
        if let Some(terminal) = observed.terminal {
            self.finish(
                if terminal.status == UsageReceiptOutcomeStatus::Completed {
                    NetworkTransportOutcome::Success
                } else {
                    NetworkTransportOutcome::Neutral
                },
                true,
                NetworkAttemptPhase::Terminal,
                None,
            );
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn observe_or_neutral(&self, value: &serde_json::Value) {
        if let Err(error) = self.json_event(value) {
            tracing::warn!(error = %error, "network terminal observation failed");
            self.finish(
                NetworkTransportOutcome::Neutral,
                false,
                NetworkAttemptPhase::Observation,
                Some(&error),
            );
        }
    }
}
impl AttemptInner {
    fn finish(
        &self,
        outcome: NetworkTransportOutcome,
        terminal: bool,
        phase: NetworkAttemptPhase,
        error: Option<&AttestedWorkerError>,
    ) {
        if self.finished.swap(true, Ordering::AcqRel) {
            return;
        }
        let failure_json = error
            .and_then(|e| serde_json::to_string(&e.failure_record()).ok())
            .unwrap_or_default();
        let message = NetworkTransportResult {
            worker_incarnation_id: self.context.config.worker_incarnation_id.clone(),
            transport_attempt_id: self.attempt_id.clone(),
            lease_token: self.token.clone(),
            outcome: outcome.as_str().into(),
            legal_terminal_observed: terminal,
            cancelled: phase == NetworkAttemptPhase::Cancel,
            phase: phase.as_str().into(),
            connect_latency_millis: *self
                .connect_latency
                .lock()
                .unwrap_or_else(|p| p.into_inner()),
            failure_json,
        };
        let context = self.context.clone();
        let delivered = self.delivered.clone();
        let delivery = self.delivery.clone();
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        runtime.spawn(async move {
            let Ok(policy) = crate::domain::worker_runtime_policy::current() else { return; };
            let policy = &policy.document.network_route;
            for index in 0..policy.report_max_attempts {
                let Ok(mut request) = coordinator_request(&context.config, message.clone()) else { return; };
                request.set_timeout(Duration::from_millis(policy.rpc_timeout_ms));
                if coordinator_client(&context.channel).finish_network_transport(request).await.is_ok() {
                    delivered.store(true, Ordering::Release); delivery.notify_waiters(); return;
                }
                if index + 1 < policy.report_max_attempts {
                    tokio::time::sleep(Duration::from_millis(policy.report_retry_delay_ms)).await;
                }
            }
            tracing::warn!(transport_attempt_id = %message.transport_attempt_id, "network result acknowledgement unavailable; Relay retains admitted attempt");
        });
    }
}
impl Drop for AttemptInner {
    fn drop(&mut self) {
        // Dropped futures/consumer cancellation never become a guessed network failure.
        self.finish(
            NetworkTransportOutcome::Neutral,
            false,
            NetworkAttemptPhase::Cancel,
            None,
        );
    }
}

/// Structural terminal recognition shares the bounded upstream SSE decoder.
/// It never examines generated prose and agrees with HTTP-to-WS event framing.
pub(crate) struct HttpTerminalObserver {
    pub attempt: NetworkAttempt,
    decoder: crate::domain::upstream_signal::UpstreamSignalDecoder,
    sse: bool,
    status: u16,
}
impl HttpTerminalObserver {
    pub(crate) fn new(attempt: NetworkAttempt, sse: bool, status: u16) -> Self {
        if status >= 400 {
            attempt.finish(
                NetworkTransportOutcome::Neutral,
                true,
                NetworkAttemptPhase::Headers,
                None,
            );
        }
        Self {
            attempt,
            decoder: crate::domain::upstream_signal::UpstreamSignalDecoder::new(sse, false),
            sse,
            status,
        }
    }
    fn observe(&self, events: Vec<serde_json::Value>) {
        for event in events {
            self.attempt.observe_or_neutral(&event);
        }
        if self.decoder.has_invalid_event() {
            self.attempt.finish(
                NetworkTransportOutcome::Neutral,
                false,
                NetworkAttemptPhase::Read,
                None,
            );
        }
    }
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        if self.sse {
            let events = self.decoder.push(bytes);
            self.observe(events);
        }
    }
    pub(crate) fn eof(&mut self) {
        if self.sse {
            let events = self.decoder.finish();
            self.observe(events);
        }
        if self.sse && self.status < 400 {
            let error = AttestedWorkerError::upstream_transport(
                "upstream stream",
                primerouter_transport::error::TransportError::new(
                    primerouter_transport::error::TransportErrorCode::RawHttp1BodyClosedEarly,
                    "upstream stream ended before a legal terminal event",
                ),
            );
            self.attempt.finish(
                NetworkTransportOutcome::NetworkFailure,
                false,
                NetworkAttemptPhase::Read,
                Some(&error),
            );
        } else if self.status < 400 {
            self.attempt.finish(
                NetworkTransportOutcome::Success,
                true,
                NetworkAttemptPhase::Terminal,
                None,
            );
        }
    }
}

impl crate::domain::outbound_observation::TransportObservation for AttemptInner {
    fn failure(&self, error: &AttestedWorkerError) {
        self.finish(
            NetworkTransportOutcome::NetworkFailure,
            false,
            NetworkAttemptPhase::Read,
            Some(error),
        );
    }
}

/// A live WS remains credential-bound. Each subsequent business turn obtains its own Relay admission.
pub(crate) struct TrackedWebSocket<S> {
    inner: S,
    context: NetworkContext,
    url: String,
    attempt: NetworkAttempt,
    pending: Option<
        std::pin::Pin<
            Box<dyn std::future::Future<Output = AttestedWorkerResult<NetworkAttempt>> + Send>,
        >,
    >,
    buffered: Option<tokio_tungstenite::tungstenite::Message>,
    active: bool,
}
impl<S> TrackedWebSocket<S> {
    pub(crate) fn new(
        inner: S,
        context: NetworkContext,
        url: &str,
        attempt: NetworkAttempt,
    ) -> Self {
        Self {
            inner,
            context,
            url: url.into(),
            attempt,
            pending: None,
            buffered: None,
            active: false,
        }
    }
    fn read_failure(&self, reason: impl Into<String>) {
        if self.active {
            let error = AttestedWorkerError::upstream_transport(
                "upstream websocket",
                primerouter_transport::error::TransportError::new(
                    primerouter_transport::error::TransportErrorCode::SharedPipeReadFailed,
                    reason,
                ),
            );
            self.attempt.failure(NetworkAttemptPhase::Read, &error);
        } else {
            self.attempt.finish(
                NetworkTransportOutcome::Neutral,
                false,
                NetworkAttemptPhase::Cancel,
                None,
            );
        }
    }
}
impl<S> futures_util::Stream for TrackedWebSocket<S>
where
    S: futures_util::Stream<
            Item = Result<
                tokio_tungstenite::tungstenite::Message,
                tokio_tungstenite::tungstenite::Error,
            >,
        > + Unpin,
{
    type Item =
        Result<tokio_tungstenite::tungstenite::Message, tokio_tungstenite::tungstenite::Error>;
    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        use tokio_tungstenite::tungstenite::Message;
        let this = self.get_mut();
        let result = std::pin::Pin::new(&mut this.inner).poll_next(cx);
        match &result {
            std::task::Poll::Ready(Some(Ok(Message::Text(text)))) => {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(text) {
                    this.attempt.observe_or_neutral(&value);
                    if this.attempt.is_finished() {
                        this.active = false;
                    }
                }
            }
            std::task::Poll::Ready(Some(Err(error))) => this.read_failure(error.to_string()),
            std::task::Poll::Ready(Some(Ok(Message::Close(frame)))) => {
                if let Some(error) =
                    crate::infrastructure::upstream_websocket::service_restart(frame.as_ref())
                {
                    this.attempt.finish(
                        NetworkTransportOutcome::Neutral,
                        false,
                        NetworkAttemptPhase::Read,
                        Some(&error),
                    );
                } else {
                    this.read_failure("upstream closed before terminal");
                }
            }
            std::task::Poll::Ready(None) => this.read_failure("upstream closed before terminal"),
            _ => {}
        }
        result
    }
}
impl<S> futures_util::Sink<tokio_tungstenite::tungstenite::Message> for TrackedWebSocket<S>
where
    S: futures_util::Sink<
            tokio_tungstenite::tungstenite::Message,
            Error = tokio_tungstenite::tungstenite::Error,
        > + Unpin,
{
    type Error = tokio_tungstenite::tungstenite::Error;
    fn poll_ready(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        let this = self.get_mut();
        if this.buffered.is_some() {
            return futures_util::Sink::poll_flush(std::pin::Pin::new(this), cx);
        }
        std::pin::Pin::new(&mut this.inner).poll_ready(cx)
    }
    fn start_send(
        self: std::pin::Pin<&mut Self>,
        item: tokio_tungstenite::tungstenite::Message,
    ) -> Result<(), Self::Error> {
        use tokio_tungstenite::tungstenite::Message;
        let this = self.get_mut();
        if matches!(item, Message::Text(_) | Message::Binary(_)) {
            this.active = true;
            if this.attempt.is_finished() {
                let context = this.context.clone();
                let url = this.url.clone();
                this.pending = Some(Box::pin(async move {
                    context.begin(&url, NetworkTransportKind::Ws).await
                }));
                this.buffered = Some(item);
                return Ok(());
            }
        }
        std::pin::Pin::new(&mut this.inner).start_send(item)
    }
    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        use std::task::{Poll, ready};
        let this = self.get_mut();
        if let Some(pending) = this.pending.as_mut() {
            match ready!(pending.as_mut().poll(cx)) {
                Ok(attempt) => this.attempt = attempt,
                Err(error) => {
                    return Poll::Ready(Err(Self::Error::Io(std::io::Error::other(error))));
                }
            }
            this.pending = None;
            if let Some(item) = this.buffered.take() {
                std::pin::Pin::new(&mut this.inner).start_send(item)?;
            }
        }
        let result = std::pin::Pin::new(&mut this.inner).poll_flush(cx);
        if let Poll::Ready(Err(error)) = &result {
            this.read_failure(error.to_string());
        }
        result
    }
    fn poll_close(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        let this = self.get_mut();
        this.attempt.finish(
            NetworkTransportOutcome::Neutral,
            false,
            NetworkAttemptPhase::Cancel,
            None,
        );
        std::pin::Pin::new(&mut this.inner).poll_close(cx)
    }
}

fn start_lease_renewal(attempt: std::sync::Weak<AttemptInner>) {
    tokio::spawn(async move {
        loop {
            let Ok(policy) = crate::domain::worker_runtime_policy::current() else {
                return;
            };
            tokio::time::sleep(Duration::from_millis(
                policy.document.network_route.lease_renew_interval_ms,
            ))
            .await;
            let Some(attempt) = attempt.upgrade() else {
                return;
            };
            if attempt.finished.load(Ordering::Acquire) {
                return;
            }
            let message = NetworkTransportResult {
                worker_incarnation_id: attempt.context.config.worker_incarnation_id.clone(),
                transport_attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.token.clone(),
                outcome: NetworkTransportOutcome::InProgress.as_str().into(),
                phase: NetworkAttemptPhase::Lease.as_str().into(),
                legal_terminal_observed: false,
                cancelled: false,
                connect_latency_millis: None,
                failure_json: String::new(),
            };
            if let Ok(mut request) = coordinator_request(&attempt.context.config, message) {
                request.set_timeout(Duration::from_millis(
                    policy.document.network_route.rpc_timeout_ms,
                ));
                let _ = coordinator_client(&attempt.context.channel)
                    .finish_network_transport(request)
                    .await;
            }
        }
    });
}
