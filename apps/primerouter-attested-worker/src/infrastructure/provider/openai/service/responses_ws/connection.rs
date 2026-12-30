use super::*;

pub(super) struct OpenAiResponsesWsLease {
    pub(super) pool: &'static OpenAiResponsesWsPool,
    pub(super) key: String,
    pub(super) policy: OpenAiResponsesWsRuntimePolicy,
    pub(super) conn: Option<OpenAiResponsesWsConnection>,
    pub(super) network: crate::infrastructure::network_route::NetworkAttempt,
}

impl OpenAiResponsesWsLease {
    pub(super) fn pool_key(&self) -> &str {
        &self.key
    }

    pub(super) fn conn_id(&self) -> &str {
        self.conn
            .as_ref()
            .map(|conn| conn.id.as_str())
            .unwrap_or_default()
    }

    pub(super) fn is_socket_closed(&self) -> bool {
        self.conn
            .as_ref()
            .is_none_or(|conn| conn.websocket.is_closed())
    }

    pub(super) fn response_headers(&self) -> AttestedWorkerResult<&HeaderMap> {
        self.conn
            .as_ref()
            .map(|conn| &conn.response_headers)
            .ok_or_else(|| {
                AttestedWorkerError::upstream_response_failure_message(
                    AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketLeaseConnectionMissing,
                    "OpenAI responses websocket",
                    "websocket lease does not have an active connection",
                )
            })
    }

    pub(super) async fn send_text(
        &mut self,
        text: SourceText,
        request: &CompletionRequest,
        tap: &crate::ports::execution_tap::Tap,
    ) -> AttestedWorkerResult<()> {
        let conn = self.conn.as_mut().ok_or_else(|| {
            AttestedWorkerError::upstream_response_failure_message(
                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketConnectionClosed,
                "OpenAI responses websocket",
                "websocket connection is closed",
            )
        })?;
        let proxy_display_name = conn.proxy_display_name.clone();
        if !conn.available_for_new_request() {
            return Err(AttestedWorkerError::upstream_response_failure_message(
                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketBoundConnectionUnavailable,
                "OpenAI responses websocket",
                "Partner original pipe is not attached for a new request",
            ));
        }
        request
            .observed_upstream
            .set_pinned(request.pinned_configuration().ok());
        request
            .observed_upstream
            .set_response_headers(conn.response_headers.clone());
        conn.websocket.bind_observation(
            request.observed_upstream.clone(),
            request.request_id().to_owned(),
            tap.clone(),
        );
        tokio::time::timeout(
            self.policy.write_timeout,
            conn.websocket.send_shared_text(text),
        )
        .await
        .map_err(|_| {
            responses_ws_transport_error(
                proxy_display_name.as_deref(),
                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteTimedOut,
                ErrorCause::message("write timed out"),
            )
        })?
        .map_err(|error| {
            responses_ws_transport_error(
                proxy_display_name.as_deref(),
                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteFailed,
                ErrorCause::source(error),
            )
        })?;
        conn.has_previous_request = true;
        Ok(())
    }

    pub(super) async fn send_preparation_text(
        &mut self,
        text: SourceText,
        request: &CompletionRequest,
        tap: &crate::ports::execution_tap::Tap,
    ) -> AttestedWorkerResult<()> {
        let conn = self.conn.as_mut().ok_or_else(|| {
            AttestedWorkerError::upstream_response_failure_message(
                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketConnectionClosed,
                "OpenAI responses websocket",
                "websocket connection is closed",
            )
        })?;
        let proxy_display_name = conn.proxy_display_name.clone();
        if !conn.available_for_new_request() {
            return Err(AttestedWorkerError::upstream_response_failure_message(
                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketBoundConnectionUnavailable,
                "OpenAI responses websocket",
                "Partner original pipe is not attached for a new request",
            ));
        }
        // Internal WS prewarm runs with an isolated non-billing observer so
        // prewarm frames never record tokens into the user turn's facts.
        conn.websocket
            .bind_preparation_observation(request.request_id().to_owned(), tap.clone());
        tokio::time::timeout(
            self.policy.write_timeout,
            conn.websocket.send_shared_text(text),
        )
        .await
        .map_err(|_| {
            responses_ws_transport_error(
                proxy_display_name.as_deref(),
                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteTimedOut,
                ErrorCause::message("write timed out"),
            )
        })?
        .map_err(|error| {
            responses_ws_transport_error(
                proxy_display_name.as_deref(),
                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteFailed,
                ErrorCause::source(error),
            )
        })?;
        conn.has_previous_request = true;
        Ok(())
    }

    pub(super) async fn read_text(
        &mut self,
    ) -> AttestedWorkerResult<(
        String,
        crate::infrastructure::provider::error_identity::EventObservation,
    )> {
        let conn = self.conn.as_mut().ok_or_else(|| {
            AttestedWorkerError::upstream_response_failure_message(
                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketConnectionClosed,
                "OpenAI responses websocket",
                "websocket connection is closed",
            )
        })?;
        let proxy_display_name = conn.proxy_display_name.clone();
        loop {
            let message = tokio::time::timeout(self.policy.read_timeout, conn.websocket.next())
                .await
                .map_err(|_| {
                    responses_ws_transport_error(
                        proxy_display_name.as_deref(),
                        AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketReadTimedOut,
                        ErrorCause::message("read timed out"),
                    )
                })?
                .ok_or_else(|| {
                    responses_ws_transport_error(
                        proxy_display_name.as_deref(),
                        AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketStreamClosed,
                        ErrorCause::message(
                            "upstream websocket stream ended without a close frame",
                        ),
                    )
                })?
                .map_err(|error| {
                    responses_ws_transport_error(
                        proxy_display_name.as_deref(),
                        AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketReadFailed,
                        ErrorCause::source(error),
                    )
                })?;
            match message {
                Message::Text(text) => {
                    return Ok((
                        text,
                        conn.websocket
                            .take_observation()
                            .expect("socket reader records Text before delivering it"),
                    ));
                }
                Message::Binary(bytes) => {
                    return String::from_utf8(bytes)
                        .map(|text| {
                            (
                                text,
                                conn.websocket.take_observation().expect(
                                    "socket reader records UTF-8 Binary before delivering it",
                                ),
                            )
                        })
                        .map_err(|error| {
                            AttestedWorkerError::runtime(
                            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketBinaryUtf8Invalid,
                            "decode OpenAI Responses WebSocket binary message",
                            error,
                        )
                        });
                }
                Message::Ping(_) | Message::Pong(_) => {}
                Message::Close(frame) => {
                    if let Some(error) =
                        crate::infrastructure::upstream_websocket::service_restart(frame.as_ref())
                    {
                        return Err(error);
                    }
                    let reason = match frame {
                        Some(frame) => format!(
                            "upstream websocket close: code={} reason={:?}",
                            u16::from(frame.code),
                            frame.reason.as_ref()
                        ),
                        None => "upstream websocket close: no code or reason".to_string(),
                    };
                    return Err(responses_ws_transport_error(
                        proxy_display_name.as_deref(),
                        AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketStreamClosed,
                        ErrorCause::message(reason),
                    ));
                }
                _ => {}
            }
        }
    }

    pub(super) async fn release(mut self, reusable: bool) {
        if let Some(conn) = self.conn.take() {
            let reusable = reusable && !conn.websocket.is_closed();
            let pool = self.pool;
            let key = self.key.clone();
            let policy = self.policy;
            // Finish pool accounting even if the caller is cancelled while
            // waiting for the pool mutex during release.
            let _ = tokio::spawn(async move {
                pool.release(key, conn, reusable, policy).await;
            })
            .await;
        }
    }
}

impl Drop for OpenAiResponsesWsLease {
    fn drop(&mut self) {
        // An interrupted send/read cannot return a socket to the idle pool: its
        // response boundary is unknown. Cancellation must also free affinity and
        // the active slot, otherwise a cancelled preparation can exhaust a pool.
        let Some(conn) = self.conn.take() else {
            return;
        };
        let pool = self.pool;
        let key = self.key.clone();
        let id = conn.id.clone();
        // Socket I/O ends with this execution; pool bookkeeping must not keep
        // a cancelled response's background reader alive while waiting for its lock.
        drop(conn);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                pool.evict_active_conn(&key, &id).await;
            });
        }
    }
}

pub(super) struct OpenAiResponsesWsConnection {
    pub(super) url: String,
    pub(super) id: String,
    pub(super) websocket: ResponsesWebSocketIo,
    pub(super) response_headers: HeaderMap,
    pub(super) request_headers: HeaderMap,
    pub(super) proxy_display_name: Option<String>,
    pub(super) latency: primerouter_trust::UsageReceiptLatencyMetrics,
    pub(super) allowed_domains: Vec<String>,
    pub(super) attachment: Option<
        tokio::sync::watch::Receiver<primerouter_transport::grpc::resumable::AttachmentState>,
    >,
    pub(super) created_at: Instant,
    pub(super) last_used_at: Instant,
    // Provider continuation data belongs only to this authenticated socket.
    // A transport ping or pool preconnect never writes either field.
    pub(super) handshake_state: OpaqueWsHandshakeState,
    pub(super) has_previous_request: bool,
}

impl OpenAiResponsesWsConnection {
    pub(super) fn available_for_new_request(&self) -> bool {
        !self.websocket.is_closed()
            && self.attachment.as_ref().is_none_or(|state| {
                state.has_changed().is_ok()
                    && *state.borrow()
                        == primerouter_transport::grpc::resumable::AttachmentState::Attached
            })
    }

    pub(super) fn needs_health_check(&self, now: Instant) -> bool {
        let idle_ms = crate::domain::worker_runtime_policy::current()
            .expect("Worker runtime policy must remain available")
            .document
            .codex_responses_websocket
            .health_check_idle_ms;
        self.websocket.is_closed()
            || now.duration_since(self.last_used_at) >= Duration::from_millis(idle_ms)
    }

    pub(super) async fn health_check(&mut self) -> AttestedWorkerResult<()> {
        if !self.available_for_new_request() {
            return Err(AttestedWorkerError::upstream_response_failure_message(
                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketBoundConnectionUnavailable,
                "OpenAI responses websocket",
                "Partner original pipe is not attached for an idle connection check",
            ));
        }
        let outcome = send_ping_and_wait_for_pong_on_stream(
            &mut self.websocket,
            Duration::from_millis(
                crate::domain::worker_runtime_policy::current()?
                    .document
                    .codex_responses_websocket
                    .health_check_timeout_ms,
            ),
        )
        .await;
        if outcome.is_pong() {
            self.last_used_at = Instant::now();
            Ok(())
        } else {
            Err(responses_ws_transport_error(
                self.proxy_display_name.as_deref(),
                AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketHealthCheckFailed,
                ErrorCause::message(outcome.reason()),
            ))
        }
    }
}

pub(super) fn responses_ws_transport_error(
    proxy_display_name: Option<&str>,
    status: AttestedWorkerRuntimeStatus,
    reason: ErrorCause,
) -> AttestedWorkerError {
    match proxy_display_name {
        Some(proxy) => AttestedWorkerError::proxy_unavailable_cause(proxy, reason),
        None => AttestedWorkerError::upstream_response_failure_cause(
            status,
            "OpenAI responses websocket",
            reason,
        ),
    }
}

pub(super) async fn openai_responses_ws_connect(
    http_client: &UpstreamHttpClient,
    url: &str,
    headers: HeaderMap,
    transport_profile: UpstreamTransportFingerprint,
    policy: OpenAiResponsesWsRuntimePolicy,
) -> Result<UpstreamWebSocketConnection, OpenAiResponsesWsAcquireError> {
    tokio::time::timeout(
        policy.connect_timeout,
        http_client.connect_websocket(url, headers, transport_profile),
    )
    .await
    .map_err(|_| {
        OpenAiResponsesWsAcquireError::runtime(
            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketConnectTimedOut,
            "OpenAI responses websocket connect timed out",
        )
    })?
    .map_err(OpenAiResponsesWsAcquireError::from)
}
