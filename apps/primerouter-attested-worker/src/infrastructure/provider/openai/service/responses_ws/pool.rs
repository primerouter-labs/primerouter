use super::*;

mod state;
use self::state::*;
use futures_util::future::join_all;

pub(super) struct OpenAiResponsesWsBinding {
    pub(super) pool_key: String,
    pub(super) conn_id: String,
    pub(super) expires_at: Instant,
}

pub(super) struct OpenAiResponsesWsPreferredConn {
    pub(super) conn_id: String,
    pub(super) force: bool,
}

pub(super) enum OpenAiResponsesWsIdleTake {
    Acquired(OpenAiResponsesWsConnection),
    NotAvailable,
    ForcedPreferredUnavailable,
}

#[derive(Default)]
pub(super) struct OpenAiResponsesWsPoolInner {
    pub(super) idle: HashMap<String, Vec<OpenAiResponsesWsConnection>>,
    pub(super) active_counts: HashMap<String, usize>,
    pub(super) creating_counts: HashMap<String, usize>,
    pub(super) health_checking_conn_ids: HashSet<String>,
    pub(super) active_conn_ids: HashSet<String>,
    pub(super) prewarm_states: HashMap<String, OpenAiResponsesWsPrewarmState>,
    pub(super) response_bindings: HashMap<String, OpenAiResponsesWsBinding>,
    pub(super) session_bindings: HashMap<String, OpenAiResponsesWsBinding>,
    pub(super) next_id: u64,
}

#[derive(Default)]
pub(super) struct OpenAiResponsesWsPrewarmState {
    pub(super) active: bool,
    pub(super) until: Option<Instant>,
    pub(super) failures: usize,
    pub(super) failed_at: Option<Instant>,
}

pub(super) struct OpenAiResponsesWsPool {
    pub(super) inner: Mutex<OpenAiResponsesWsPoolInner>,
    pub(super) notify: tokio::sync::Notify,
    pub(super) background_sweep_started: AtomicBool,
}

// Cancellation must release reservations even before a socket lease exists.
struct PoolReservation {
    pool: &'static OpenAiResponsesWsPool,
    key: String,
    // None reserves a connecting slot; Some guards an active health check.
    connection_id: Option<String>,
    armed: bool,
}
impl Drop for PoolReservation {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let pool = self.pool;
        let key = self.key.clone();
        let connection_id = self.connection_id.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Some(id) = connection_id {
                    pool.evict_active_conn(&key, &id).await;
                } else {
                    pool.finish_create_slot(&key, None).await;
                }
            });
        }
    }
}

impl Default for OpenAiResponsesWsPool {
    fn default() -> Self {
        Self {
            inner: Mutex::new(OpenAiResponsesWsPoolInner::default()),
            notify: tokio::sync::Notify::new(),
            background_sweep_started: AtomicBool::new(false),
        }
    }
}

pub(super) fn openai_responses_ws_pool() -> &'static OpenAiResponsesWsPool {
    static POOL: OnceLock<OpenAiResponsesWsPool> = OnceLock::new();
    POOL.get_or_init(OpenAiResponsesWsPool::default)
}

impl OpenAiResponsesWsPool {
    pub(super) fn ensure_background_sweep_started(&'static self) {
        if self
            .background_sweep_started
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        tokio::spawn(async move {
            loop {
                let sweep_ms = crate::domain::worker_runtime_policy::current()
                    .expect("Worker runtime policy must remain available")
                    .document
                    .codex_responses_websocket
                    .background_sweep_interval_ms;
                tokio::time::sleep(Duration::from_millis(sweep_ms)).await;
                self.cleanup_idle_and_bindings().await;
            }
        });
    }

    pub(super) async fn cleanup_idle_and_bindings(&self) {
        let health_checks = {
            let now = Instant::now();
            let mut inner = self.inner.lock().await;
            cleanup_openai_responses_ws_pool_locked(&mut inner, now);
            let keys = inner.idle.keys().cloned().collect::<Vec<_>>();
            let mut health_checks = Vec::new();
            for key in keys {
                let mut remove_key = false;
                if let Some(conns) = inner.idle.get_mut(&key) {
                    let mut index = 0;
                    while index < conns.len() {
                        if conns[index].needs_health_check(now) {
                            health_checks.push((key.clone(), conns.swap_remove(index)));
                        } else {
                            index += 1;
                        }
                    }
                    remove_key = conns.is_empty();
                }
                if remove_key {
                    inner.idle.remove(&key);
                }
            }
            for (key, conn) in &health_checks {
                increment_openai_responses_ws_count(&mut inner.active_counts, key);
                inner.health_checking_conn_ids.insert(conn.id.clone());
            }
            health_checks
        };
        let checked = join_all(health_checks.into_iter().map(|(key, mut conn)| async move {
            let healthy = conn.health_check().await.is_ok();
            (key, conn, healthy)
        }))
        .await;
        let policy = OpenAiResponsesWsRuntimePolicy::default();
        for (key, conn, healthy) in checked {
            if healthy {
                self.release(key, conn, true, policy).await;
            } else {
                self.evict_active_conn(&key, &conn.id).await;
            }
        }
    }

    pub(super) async fn preferred_conn(
        &self,
        pool_key: &str,
        bindings: &[PreferredBinding],
    ) -> Option<OpenAiResponsesWsPreferredConn> {
        let now = Instant::now();
        let inner = self.inner.lock().await;
        // WASM supplies the ordered affinity references; the host resolves only
        // live bindings within the authenticated route/account pool.
        bindings.iter().find_map(|binding| {
            let table = match binding.kind {
                BindingKind::Response => &inner.response_bindings,
                BindingKind::Session => &inner.session_bindings,
            };
            binding_conn_id(table.get(&binding.key), pool_key, now).map(|conn_id| {
                OpenAiResponsesWsPreferredConn {
                    conn_id,
                    force: binding.force,
                }
            })
        })
    }

    pub(super) async fn acquire(
        &'static self,
        http_client: &UpstreamHttpClient,
        key: String,
        url: String,
        headers: HeaderMap,
        handshake_state: OpaqueWsHandshakeState,
        transport_profile: UpstreamTransportFingerprint,
        preferred_conn: Option<OpenAiResponsesWsPreferredConn>,
        force_new_conn: bool,
        policy: OpenAiResponsesWsRuntimePolicy,
    ) -> Result<OpenAiResponsesWsLease, OpenAiResponsesWsAcquireError> {
        let network = http_client
            .network_attempt(&url, primerouter_core::relay::NetworkTransportKind::Ws)
            .await
            .map_err(|error| OpenAiResponsesWsAcquireError {
                reason: error.to_string(),
                status: None,
                headers: HeaderMap::new(),
                body: None,
                proxy_display_name: None,
                source_error: Some(Box::new(error)),
            })?;
        let mut acquiring =
            crate::application::observation::Activity::new("upstream.websocket.acquire");
        let acquiring_started = Instant::now();
        match self
            .acquire_inner(
                http_client,
                key,
                url,
                headers,
                handshake_state,
                transport_profile,
                preferred_conn,
                force_new_conn,
                policy,
            )
            .await
        {
            Ok(mut lease) => {
                acquiring.finish(primerouter_core::observation::ObservationOutcome::Success);
                if let Some(conn) = lease
                    .conn
                    .as_ref()
                    .filter(|conn| conn.created_at >= acquiring_started)
                {
                    network.latency(conn.latency.upstream_connect_millis);
                }
                lease.network = network;
                Ok(lease)
            }
            Err(error) => {
                acquiring.finish(primerouter_core::observation::ObservationOutcome::Error);
                if error.status.is_some() {
                    network.finish(
                        primerouter_core::relay::NetworkTransportOutcome::Neutral,
                        true,
                        crate::infrastructure::network_route::NetworkAttemptPhase::Headers,
                        None,
                    );
                } else if let Some(source) = error.source_error.as_deref() {
                    network.failure(
                        crate::infrastructure::network_route::NetworkAttemptPhase::Connect,
                        source,
                    );
                }
                network.flush().await;
                Err(error)
            }
        }
    }

    pub(super) async fn acquire_inner(
        &'static self,
        http_client: &UpstreamHttpClient,
        key: String,
        url: String,
        headers: HeaderMap,
        handshake_state: OpaqueWsHandshakeState,
        transport_profile: UpstreamTransportFingerprint,
        preferred_conn: Option<OpenAiResponsesWsPreferredConn>,
        force_new_conn: bool,
        policy: OpenAiResponsesWsRuntimePolicy,
    ) -> Result<OpenAiResponsesWsLease, OpenAiResponsesWsAcquireError> {
        self.ensure_background_sweep_started();
        let deadline = Instant::now() + policy.acquire_wait_timeout;
        let preferred_conn_id = preferred_conn
            .as_ref()
            .map(|preferred| preferred.conn_id.as_str());
        let force_preferred_conn = preferred_conn
            .as_ref()
            .is_some_and(|preferred| preferred.force);
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let now = Instant::now();
            if !force_new_conn {
                match self
                    .take_healthy_idle(&key, preferred_conn_id, force_preferred_conn, now, policy)
                    .await
                {
                    OpenAiResponsesWsIdleTake::Acquired(mut conn) => {
                        conn.last_used_at = Instant::now();
                        let lease = OpenAiResponsesWsLease {
                            network: crate::infrastructure::network_route::NetworkAttempt::unscored(
                            ),
                            pool: self,
                            key: key.clone(),
                            policy,
                            conn: Some(conn),
                        };
                        self.ensure_target_idle_async(
                            http_client.clone(),
                            key.clone(),
                            url.clone(),
                            headers.clone(),
                            transport_profile,
                            policy,
                        )
                        .await;
                        return Ok(lease);
                    }
                    OpenAiResponsesWsIdleTake::ForcedPreferredUnavailable => {
                        return Err(OpenAiResponsesWsAcquireError::runtime(
                            AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketBoundConnectionUnavailable,
                            "OpenAI responses websocket bound connection is unavailable",
                        ));
                    }
                    OpenAiResponsesWsIdleTake::NotAvailable => {}
                }
            }

            if !force_preferred_conn && self.reserve_create_slot(&key, policy).await {
                let mut reservation = PoolReservation {
                    pool: self,
                    key: key.clone(),
                    connection_id: None,
                    armed: true,
                };
                let connected = openai_responses_ws_connect(
                    http_client,
                    &url,
                    headers.clone(),
                    transport_profile.clone(),
                    policy,
                )
                .await;
                let connected = match connected {
                    Ok(connected) => connected,
                    Err(error) => {
                        self.finish_create_slot(&key, None).await;
                        reservation.armed = false;
                        return Err(error.into());
                    }
                };
                let id = self.next_conn_id().await;
                self.finish_create_slot(&key, Some(&id)).await;
                reservation.armed = false;
                let lease = OpenAiResponsesWsLease {
                    network: crate::infrastructure::network_route::NetworkAttempt::unscored(),
                    pool: self,
                    key: key.clone(),
                    policy,
                    conn: Some(OpenAiResponsesWsConnection {
                        url: url.clone(),
                        id: id.clone(),
                        websocket: ResponsesWebSocketIo::new(
                            connected.websocket,
                            id,
                            connected.proxy_display_name.clone(),
                        ),
                        response_headers: connected.response_headers,
                        request_headers: headers.clone(),
                        proxy_display_name: connected.proxy_display_name,
                        latency: connected.latency,
                        allowed_domains: connected.allowed_domains,
                        attachment: connected.attachment,
                        created_at: Instant::now(),
                        last_used_at: Instant::now(),
                        handshake_state: handshake_state.clone(),
                        has_previous_request: false,
                    }),
                };
                self.ensure_target_idle_async(
                    http_client.clone(),
                    key.clone(),
                    url.clone(),
                    headers.clone(),
                    transport_profile.clone(),
                    policy,
                )
                .await;
                return Ok(lease);
            }

            let now = Instant::now();
            if now >= deadline {
                return Err(OpenAiResponsesWsAcquireError::runtime(
                    AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketPoolAcquireTimedOut,
                    "OpenAI responses websocket pool acquire timed out",
                ));
            }
            let remaining = deadline.saturating_duration_since(now);
            tokio::time::timeout(remaining, notified)
                .await
                .map_err(|_| {
                    OpenAiResponsesWsAcquireError::runtime(
                        AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketPoolAcquireTimedOut,
                        "OpenAI responses websocket pool acquire timed out",
                    )
                })?;
        }
    }

    pub(super) async fn release(
        &self,
        key: String,
        mut conn: OpenAiResponsesWsConnection,
        reusable: bool,
        policy: OpenAiResponsesWsRuntimePolicy,
    ) {
        let max_age_ms = crate::domain::worker_runtime_policy::current()
            .expect("Worker runtime policy must remain available")
            .document
            .codex_responses_websocket
            .connection_max_age_ms;
        if !reusable
            || !conn.available_for_new_request()
            || conn.created_at.elapsed() > Duration::from_millis(max_age_ms)
        {
            self.evict_active_conn(&key, &conn.id).await;
            return;
        }
        conn.last_used_at = Instant::now();
        let mut inner = self.inner.lock().await;
        cleanup_openai_responses_ws_pool_locked(&mut inner, Instant::now());
        inner.health_checking_conn_ids.remove(&conn.id);
        inner.active_conn_ids.remove(&conn.id);
        decrement_openai_responses_ws_count(&mut inner.active_counts, &key);
        let conns = inner.idle.entry(key).or_default();
        conns.push(conn);
        let evicted_conn_ids =
            evict_excess_openai_responses_ws_idle_locked(conns, policy.max_idle_per_pool);
        for conn_id in evicted_conn_ids {
            evict_openai_responses_ws_conn_bindings_locked(&mut inner, &conn_id);
        }
        drop(inner);
        self.notify.notify_waiters();
    }

    pub(super) async fn bind_response(&self, pool_key: &str, response_id: &str, conn_id: &str) {
        self.bind(&BindingKind::Response, pool_key, response_id, conn_id)
            .await;
    }

    pub(super) async fn bind_session(&self, pool_key: &str, session_key: &str, conn_id: &str) {
        self.bind(&BindingKind::Session, pool_key, session_key, conn_id)
            .await;
    }

    pub(super) async fn bind(
        &self,
        kind: &BindingKind,
        pool_key: &str,
        binding_key: &str,
        conn_id: &str,
    ) {
        let binding_key = binding_key.trim();
        if binding_key.is_empty() || conn_id.trim().is_empty() {
            return;
        }
        let binding = OpenAiResponsesWsBinding {
            pool_key: pool_key.to_string(),
            conn_id: conn_id.to_string(),
            expires_at: Instant::now()
                + Duration::from_millis(
                    crate::domain::worker_runtime_policy::current()
                        .expect("Worker runtime policy must remain available")
                        .document
                        .codex_responses_websocket
                        .binding_ttl_ms,
                ),
        };
        let mut inner = self.inner.lock().await;
        match kind {
            BindingKind::Response => {
                inner
                    .response_bindings
                    .insert(binding_key.to_string(), binding);
            }
            BindingKind::Session => {
                inner
                    .session_bindings
                    .insert(binding_key.to_string(), binding);
            }
        }
    }

    pub(super) async fn has_idle_conn_bound_to_other_chain(
        &self,
        key: &str,
        session_key: &str,
    ) -> bool {
        let now = Instant::now();
        let mut inner = self.inner.lock().await;
        cleanup_openai_responses_ws_pool_locked(&mut inner, now);
        let Some(conns) = inner.idle.get(key) else {
            return false;
        };
        let idle_conn_ids = conns
            .iter()
            .map(|conn| conn.id.as_str())
            .collect::<HashSet<_>>();
        inner.response_bindings.values().any(|binding| {
            binding.pool_key == key
                && binding.expires_at > now
                && idle_conn_ids.contains(binding.conn_id.as_str())
        }) || inner
            .session_bindings
            .iter()
            .any(|(bound_execution_key, binding)| {
                bound_execution_key != session_key
                    && binding.pool_key == key
                    && binding.expires_at > now
                    && idle_conn_ids.contains(binding.conn_id.as_str())
            })
    }

    pub(super) async fn take_healthy_idle(
        &'static self,
        key: &str,
        preferred_conn_id: Option<&str>,
        force_preferred_conn: bool,
        now: Instant,
        policy: OpenAiResponsesWsRuntimePolicy,
    ) -> OpenAiResponsesWsIdleTake {
        let mut rejected_forced_conn_ids = HashSet::new();
        loop {
            let conn = {
                let mut inner = self.inner.lock().await;
                cleanup_openai_responses_ws_pool_locked(&mut inner, now);
                let active = inner.active_counts.get(key).copied().unwrap_or(0);
                if active >= policy.max_active_per_pool {
                    return OpenAiResponsesWsIdleTake::NotAvailable;
                }
                let conn = {
                    let Some(conns) = inner.idle.get_mut(key) else {
                        if force_preferred_conn {
                            if preferred_conn_id.is_some_and(|conn_id| {
                                inner.health_checking_conn_ids.contains(conn_id)
                                    || inner.active_conn_ids.contains(conn_id)
                            }) {
                                return OpenAiResponsesWsIdleTake::NotAvailable;
                            }
                            return OpenAiResponsesWsIdleTake::ForcedPreferredUnavailable;
                        }
                        return OpenAiResponsesWsIdleTake::NotAvailable;
                    };
                    if let Some(conn_id) = preferred_conn_id
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                    {
                        if rejected_forced_conn_ids.contains(conn_id) {
                            return OpenAiResponsesWsIdleTake::ForcedPreferredUnavailable;
                        }
                        if let Some(index) = conns.iter().position(|conn| conn.id == conn_id) {
                            Some(conns.swap_remove(index))
                        } else if force_preferred_conn {
                            if inner.health_checking_conn_ids.contains(conn_id)
                                || inner.active_conn_ids.contains(conn_id)
                            {
                                return OpenAiResponsesWsIdleTake::NotAvailable;
                            }
                            return OpenAiResponsesWsIdleTake::ForcedPreferredUnavailable;
                        } else {
                            conns.pop()
                        }
                    } else {
                        conns.pop()
                    }
                };
                if let Some(conn) = conn.as_ref() {
                    inner.active_conn_ids.insert(conn.id.clone());
                    increment_openai_responses_ws_count(&mut inner.active_counts, key);
                }
                conn
            };
            let Some(mut conn) = conn else {
                return OpenAiResponsesWsIdleTake::NotAvailable;
            };
            if !conn.available_for_new_request() {
                let id = conn.id.clone();
                self.evict_active_conn(key, &id).await;
                if force_preferred_conn {
                    rejected_forced_conn_ids.insert(id);
                }
                continue;
            }
            if !conn.needs_health_check(Instant::now()) {
                return OpenAiResponsesWsIdleTake::Acquired(conn);
            }
            let conn_id = conn.id.clone();
            let mut reservation = PoolReservation {
                pool: self,
                key: key.to_string(),
                connection_id: Some(conn_id.clone()),
                armed: true,
            };
            if conn.health_check().await.is_ok() {
                reservation.armed = false;
                return OpenAiResponsesWsIdleTake::Acquired(conn);
            }
            self.evict_active_conn(key, &conn_id).await;
            reservation.armed = false;
            if force_preferred_conn {
                rejected_forced_conn_ids.insert(conn_id);
            }
        }
    }

    pub(super) async fn reserve_create_slot(
        &self,
        key: &str,
        policy: OpenAiResponsesWsRuntimePolicy,
    ) -> bool {
        let mut inner = self.inner.lock().await;
        cleanup_openai_responses_ws_pool_locked(&mut inner, Instant::now());
        let idle = openai_responses_ws_idle_count(&inner, key);
        let active = inner.active_counts.get(key).copied().unwrap_or(0);
        let creating = inner.creating_counts.get(key).copied().unwrap_or(0);
        if active + idle + creating >= policy.max_active_per_pool {
            return false;
        }
        increment_openai_responses_ws_count(&mut inner.creating_counts, key);
        true
    }

    pub(super) async fn finish_create_slot(&self, key: &str, connected: Option<&str>) {
        let mut inner = self.inner.lock().await;
        decrement_openai_responses_ws_count(&mut inner.creating_counts, key);
        if let Some(id) = connected {
            inner.active_conn_ids.insert(id.to_string());
            increment_openai_responses_ws_count(&mut inner.active_counts, key);
        }
        drop(inner);
        self.notify.notify_waiters();
    }

    pub(super) async fn ensure_target_idle_async(
        &'static self,
        http_client: UpstreamHttpClient,
        key: String,
        url: String,
        headers: HeaderMap,
        transport_profile: UpstreamTransportFingerprint,
        policy: OpenAiResponsesWsRuntimePolicy,
    ) {
        if !policy.prewarm_enabled || policy.min_idle_per_pool == 0 {
            return;
        }
        let now = Instant::now();
        let should_spawn = {
            let mut inner = self.inner.lock().await;
            cleanup_openai_responses_ws_pool_locked(&mut inner, now);
            let idle = openai_responses_ws_idle_count(&inner, &key);
            let active = inner.active_counts.get(&key).copied().unwrap_or(0);
            let creating = inner.creating_counts.get(&key).copied().unwrap_or(0);
            if idle >= policy.min_idle_per_pool
                || active + idle + creating >= policy.max_active_per_pool
            {
                false
            } else {
                let state = inner.prewarm_states.entry(key.clone()).or_default();
                let cooling = state.until.is_some_and(|until| now < until);
                let suppressing = openai_responses_ws_prewarm_suppressed(state, now);
                if state.active || cooling || suppressing {
                    false
                } else {
                    state.active = true;
                    let cooldown_ms = crate::domain::worker_runtime_policy::current()
                        .expect("Worker runtime policy must remain available")
                        .document
                        .codex_responses_websocket
                        .prewarm_cooldown_ms;
                    state.until = Some(now + Duration::from_millis(cooldown_ms));
                    increment_openai_responses_ws_count(&mut inner.creating_counts, &key);
                    true
                }
            }
        };
        if should_spawn {
            tokio::spawn(async move {
                self.prewarm_one(http_client, key, url, headers, transport_profile, policy)
                    .await;
            });
        }
    }

    pub(super) async fn prewarm_one(
        &'static self,
        http_client: UpstreamHttpClient,
        key: String,
        url: String,
        headers: HeaderMap,
        transport_profile: UpstreamTransportFingerprint,
        policy: OpenAiResponsesWsRuntimePolicy,
    ) {
        let connected = openai_responses_ws_connect(
            &http_client,
            &url,
            headers.clone(),
            transport_profile,
            policy,
        )
        .await;
        let mut inner = self.inner.lock().await;
        decrement_openai_responses_ws_count(&mut inner.creating_counts, &key);
        match connected {
            Ok(connected) => {
                let idle = openai_responses_ws_idle_count(&inner, &key);
                let active = inner.active_counts.get(&key).copied().unwrap_or(0);
                let creating = inner.creating_counts.get(&key).copied().unwrap_or(0);
                if active + idle + creating >= policy.max_active_per_pool {
                    let state = inner.prewarm_states.entry(key.clone()).or_default();
                    state.active = false;
                    drop(inner);
                    self.notify.notify_waiters();
                    return;
                }
                let state = inner.prewarm_states.entry(key.clone()).or_default();
                state.active = false;
                state.failures = 0;
                state.failed_at = None;
                let id = next_openai_responses_ws_conn_id_locked(&mut inner);
                let conns = inner.idle.entry(key).or_default();
                conns.push(OpenAiResponsesWsConnection {
                    url: url.clone(),
                    id: id.clone(),
                    websocket: ResponsesWebSocketIo::new(
                        connected.websocket,
                        id,
                        connected.proxy_display_name.clone(),
                    ),
                    response_headers: connected.response_headers,
                    request_headers: headers.clone(),
                    proxy_display_name: connected.proxy_display_name,
                    latency: connected.latency,
                    allowed_domains: connected.allowed_domains,
                    attachment: connected.attachment,
                    created_at: Instant::now(),
                    last_used_at: Instant::now(),
                    handshake_state: OpaqueWsHandshakeState::default(),
                    has_previous_request: false,
                });
                let evicted_conn_ids =
                    evict_excess_openai_responses_ws_idle_locked(conns, policy.max_idle_per_pool);
                for conn_id in evicted_conn_ids {
                    evict_openai_responses_ws_conn_bindings_locked(&mut inner, &conn_id);
                }
            }
            Err(_) => {
                let state = inner.prewarm_states.entry(key.clone()).or_default();
                state.active = false;
                state.failures = state.failures.saturating_add(1);
                state.failed_at = Some(Instant::now());
            }
        }
        drop(inner);
        self.notify.notify_waiters();
    }

    pub(super) async fn next_conn_id(&self) -> String {
        let mut inner = self.inner.lock().await;
        next_openai_responses_ws_conn_id_locked(&mut inner)
    }

    pub(super) async fn evict_active_conn(&self, key: &str, conn_id: &str) {
        let mut inner = self.inner.lock().await;
        inner.health_checking_conn_ids.remove(conn_id);
        inner.active_conn_ids.remove(conn_id);
        decrement_openai_responses_ws_count(&mut inner.active_counts, key);
        evict_openai_responses_ws_conn_bindings_locked(&mut inner, conn_id);
        drop(inner);
        self.notify.notify_waiters();
    }
}

pub(super) fn binding_conn_id(
    binding: Option<&OpenAiResponsesWsBinding>,
    pool_key: &str,
    now: Instant,
) -> Option<String> {
    let binding = binding?;
    (binding.pool_key == pool_key && binding.expires_at > now).then(|| binding.conn_id.clone())
}

pub(super) fn openai_responses_ws_pool_key(
    url: &str,
    credential: &StoredPartnerCredential,
    http_client: &UpstreamHttpClient,
    transport_profile: &UpstreamTransportFingerprint,
) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{:?}|{}|{}",
        http_client.route_cache_key(),
        url,
        credential.llm_provider_code,
        credential.channel_id,
        credential.upstream_account_id,
        credential.partner_llm_account_key,
        credential.credential_registration_id(),
        credential.binding_id(),
        credential.runtime_config_revision(),
        credential.attested_worker_generation(),
        credential.auth_mode,
        transport_profile.identity.as_str(),
        credential_incarnation(credential),
    )
}
