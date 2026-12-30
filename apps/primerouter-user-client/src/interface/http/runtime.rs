use super::handler::handle_connection;
use super::response::{write_api_status_error, write_provider_error};
use crate::application::dashboard::ClientDashboardService;
use crate::application::provider_api::ClientProviderApiService;
use crate::application::realtime::ClientRealtimeService;
use crate::application::request_diagnostic::ClientRequestDiagnosticsService;
use crate::application::trust::ClientTrustService;
use crate::application::user_session::ClientUserSessionService;
use crate::domain::client_config::{ClientRuntimeConfig, ClientServiceConfig};
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::provider_error::ProviderError;
use crate::ports::dashboard::ClientPolicyRelay;
use crate::ports::model_catalog::ModelCatalogSource;
use crate::ports::provider_api::ProviderApiRelay;
use crate::ports::realtime::ClientRealtimeRelay;
use crate::ports::request_diagnostic::ClientRequestRecordRepository;
use crate::ports::response_store::{
    ResponseHistoryReader, ResponseHistoryStore, ResponseHistoryStoreFactory,
};
use crate::ports::trust::{
    ClientCompletionRoutePreparer, ClientRealtimeRoutePreparer, ClientTeeRegistryReader,
    ClientTeeTrustPolicyStore, ClientTrustReleaseHistoryReader,
};
use crate::ports::user_session::{ClientAuthenticationGateway, ClientUserRepository};
use primerouter_transport::tcp::{
    bind_std_tcp_listener_with_fallback, connect_addr_for_bound_addr,
};
use primerouter_update::{DistributionKind, UpdateManager};
use std::collections::{HashMap, HashSet};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone)]
pub(crate) struct ClientGatewayDependencies {
    pub(crate) public_protocol:
        Arc<dyn crate::ports::public_protocol::ClientPublicProtocolSource + Send + Sync>,
    pub(crate) client_content: Arc<crate::application::client_content::ClientContentUseCases>,
    pub(crate) usage_store: Arc<dyn crate::ports::usage::ClientUsageStore>,
    pub(crate) request_evidence: Arc<dyn crate::ports::usage::ClientRequestEvidenceStore>,
    pub(crate) usage_scheduler: Arc<dyn crate::ports::usage::ClientUsageSyncScheduler>,
    pub(crate) usage_relay: Arc<dyn crate::ports::usage::ClientUsageRelay + Send + Sync>,
    pub(crate) agent_rules: Arc<dyn crate::ports::agent_rules::ClientAgentRuleSource + Send + Sync>,
    pub(crate) policy_relay: Arc<dyn ClientPolicyRelay + Send + Sync>,
    pub(crate) user_repository: Arc<dyn ClientUserRepository + Send + Sync>,
    pub(crate) user_authentication: Arc<dyn ClientAuthenticationGateway + Send + Sync>,
    pub(crate) request_records: Arc<dyn ClientRequestRecordRepository + Send + Sync>,
    pub(crate) codex_catalog:
        Arc<dyn crate::ports::model_catalog::CodexModelConfigurationSource + Send + Sync>,
    pub(crate) model_catalog: Arc<dyn ModelCatalogSource + Send + Sync>,
    pub(crate) catalog_notifier: Arc<crate::application::model_catalog::CatalogChangeNotifier>,
    pub(crate) response_store_factory: Arc<dyn ResponseHistoryStoreFactory + Send + Sync>,
    pub(crate) provider_api_relay: Arc<dyn ProviderApiRelay + Send + Sync>,
    pub(crate) token_counter: Arc<dyn crate::ports::token_count::ClientTokenCounter>,
    pub(crate) realtime_relay: Arc<dyn ClientRealtimeRelay + Send + Sync>,
    pub(crate) trust_registry: Arc<dyn ClientTeeRegistryReader + Send + Sync>,
    pub(crate) trust_release_history: Arc<dyn ClientTrustReleaseHistoryReader + Send + Sync>,
    pub(crate) trust_registry_store:
        Arc<dyn crate::ports::trust::ClientRouteTeeRegistryStore + Send + Sync>,
    pub(crate) trust_policy_store: Arc<dyn ClientTeeTrustPolicyStore + Send + Sync>,
    pub(crate) trust_completion_routes: Arc<dyn ClientCompletionRoutePreparer + Send + Sync>,
    pub(crate) trust_realtime_routes: Arc<dyn ClientRealtimeRoutePreparer + Send + Sync>,
    pub(crate) network_config_locked: bool,
    pub(crate) update_manager: Arc<UpdateManager>,
}

pub(crate) struct ClientGatewayRuntime {
    config: ClientRuntimeConfig,
    dependencies: ClientGatewayDependencies,
}

pub(super) const GATEWAY_FALLBACK_PORT_COUNT: usize = 5;
const LISTENER_SHUTDOWN_POLL_INTERVAL: Duration = Duration::from_millis(200);
const HTTP_REQUEST_READ_TIMEOUT: Duration = Duration::from_secs(60);

impl ClientGatewayRuntime {
    pub(crate) fn new(
        config: ClientRuntimeConfig,
        dependencies: ClientGatewayDependencies,
    ) -> Self {
        Self {
            config,
            dependencies,
        }
    }

    pub(crate) fn start(&self) -> UserClientResult<()> {
        let (listener, bound_addr) = bind_gateway_listener(&self.config.bind_addr)?;
        self.run_listener(listener, bound_addr, None)
    }

    pub(crate) fn bind(self) -> UserClientResult<BoundClientGateway> {
        let (listener, bound_addr) = bind_gateway_listener(&self.config.bind_addr)?;
        Ok(BoundClientGateway {
            runtime: self,
            listener,
            bound_addr,
        })
    }

    fn run_listener(
        &self,
        listener: TcpListener,
        bound_addr: String,
        shutdown: Option<&AtomicBool>,
    ) -> UserClientResult<()> {
        tracing::info!(
            bound_addr = %bound_addr,
            configured_bind_addr = %self.config.bind_addr,
            relay_service_url = %self.config.relay_service_url,
            relay_grpc_target = %self.config.relay_grpc_target,
            tee_registry_public_key_present = !self.config.tee_registry_public_key_b64.is_empty(),
            attestation_max_age_seconds = self.config.attestation_max_age_seconds,
            responses_state_persistent = self.config.responses_state_path.is_some(),
            "primerouter-user-client gateway listening"
        );

        if DistributionKind::from_build_stamp() != DistributionKind::Desktop {
            primerouter_update::mark_update_ready().map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::GatewayListenerConfigurationFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?;
        }
        let response_stores = Arc::new(ResponseStoreRegistry::new(Arc::clone(
            &self.dependencies.response_store_factory,
        )));
        let _prewarm_stop = spawn_response_store_prewarm(
            &self.config,
            Arc::clone(&self.dependencies.user_repository),
            Arc::clone(&response_stores),
        );
        if let Some(shutdown) = shutdown {
            listener.set_nonblocking(true).map_err(|error| {
                UserClientError::new(
                    UserClientApiStatus::GatewayListenerConfigurationFailed,
                    error.to_string(),
                )
                .with_source(error)
            })?;
            while !shutdown.load(Ordering::Acquire) {
                match wait_for_listener_readable(&listener, LISTENER_SHUTDOWN_POLL_INTERVAL) {
                    Ok(false) => continue,
                    Ok(true) => {}
                    Err(error) => {
                        tracing::error!(%error, "failed to wait for client connection");
                        thread::sleep(Duration::from_millis(50));
                        continue;
                    }
                }
                while !shutdown.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if let Err(error) = stream.set_nonblocking(false) {
                                tracing::error!(%error, "failed to configure client connection as blocking");
                                continue;
                            }
                            self.spawn_accepted_connection(&response_stores, stream);
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(error) => {
                            tracing::error!(%error, "failed to accept client connection");
                            break;
                        }
                    }
                }
            }
        } else {
            loop {
                match listener.accept() {
                    Ok((stream, _)) => {
                        self.spawn_accepted_connection(&response_stores, stream);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(error) => tracing::error!(%error, "failed to accept client connection"),
                }
            }
        }
        Ok(())
    }

    fn spawn_accepted_connection(
        &self,
        response_stores: &Arc<ResponseStoreRegistry>,
        stream: TcpStream,
    ) {
        let _ = stream.set_nodelay(true);
        let config = self.config.clone();
        let dependencies = self.dependencies.clone();
        let response_stores = Arc::clone(response_stores);
        if let Err(error) = thread::Builder::new()
            .name("primerouter-client-connection".to_string())
            .spawn(move || {
                handle_accepted_connection(config, dependencies, response_stores, stream);
            })
        {
            tracing::error!(%error, "failed to spawn client connection handler");
        }
    }
}

struct PrewarmStopGuard(Arc<AtomicBool>);

impl Drop for PrewarmStopGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

fn spawn_response_store_prewarm(
    config: &ClientRuntimeConfig,
    user_repository: Arc<dyn ClientUserRepository + Send + Sync>,
    response_stores: Arc<ResponseStoreRegistry>,
) -> Option<PrewarmStopGuard> {
    if config.responses_state_path.is_none() {
        return None;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    let runtime_config = config.clone();
    if let Err(error) = thread::Builder::new()
        .name("responses-state-prewarm".to_string())
        .spawn(move || {
            let users = match user_repository.stored_users() {
                Ok(users) => users,
                Err(error) => {
                    tracing::warn!(%error, "failed to enumerate stored users for Responses prewarm");
                    return;
                }
            };
            let mut seen_users = HashSet::new();
            for user in users {
                if thread_stop.load(Ordering::Acquire) {
                    break;
                }
                if !seen_users.insert(user.user_id.clone()) {
                    continue;
                }
                let service_config = runtime_config.for_user(&user);
                if let Err(error) = response_stores.for_config(&service_config) {
                    tracing::warn!(
                        user_id = %user.user_id,
                        %error,
                        "failed to prewarm Responses history store"
                    );
                }
            }
        })
    {
        tracing::warn!(%error, "failed to spawn Responses history prewarm thread");
        return None;
    }
    Some(PrewarmStopGuard(stop))
}

#[cfg(unix)]
fn wait_for_listener_readable(listener: &TcpListener, timeout: Duration) -> std::io::Result<bool> {
    use std::os::fd::AsRawFd;

    let timeout_ms = timeout.as_millis().min(i32::MAX as u128) as libc::c_int;
    let mut pollfd = libc::pollfd {
        fd: listener.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let result = unsafe { libc::poll(&mut pollfd, 1, timeout_ms) };
    if result < 0 {
        let error = std::io::Error::last_os_error();
        if error.kind() == std::io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(error);
    }
    Ok(result > 0)
}

#[cfg(windows)]
fn wait_for_listener_readable(listener: &TcpListener, timeout: Duration) -> std::io::Result<bool> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{
        POLLRDNORM, WSAGetLastError, WSAPOLLFD, WSAPoll,
    };

    let timeout_ms = timeout.as_millis().min(i32::MAX as u128) as i32;
    let mut pollfd = WSAPOLLFD {
        fd: listener.as_raw_socket() as _,
        events: POLLRDNORM,
        revents: 0,
    };
    let result = unsafe { WSAPoll(&mut pollfd, 1, timeout_ms) };
    if result < 0 {
        return Err(std::io::Error::from_raw_os_error(unsafe {
            WSAGetLastError()
        }));
    }
    Ok(result > 0)
}

#[cfg(not(any(unix, windows)))]
fn wait_for_listener_readable(_listener: &TcpListener, timeout: Duration) -> std::io::Result<bool> {
    thread::sleep(timeout.min(Duration::from_millis(50)));
    Ok(true)
}

pub(crate) struct BoundClientGateway {
    runtime: ClientGatewayRuntime,
    listener: TcpListener,
    bound_addr: String,
}

impl BoundClientGateway {
    pub(crate) fn local_url(&self) -> String {
        format!("http://{}", self.bound_addr)
    }

    pub(crate) fn serve_until(self, shutdown: &AtomicBool) -> UserClientResult<()> {
        self.runtime
            .run_listener(self.listener, self.bound_addr, Some(shutdown))
    }
}

fn handle_accepted_connection(
    runtime_config: ClientRuntimeConfig,
    dependencies: ClientGatewayDependencies,
    response_stores: Arc<ResponseStoreRegistry>,
    mut stream: TcpStream,
) {
    let _ = stream.set_read_timeout(Some(HTTP_REQUEST_READ_TIMEOUT));
    let dashboard_service = ClientDashboardService {
        policy_relay: dependencies.policy_relay.as_ref(),
        network_config_locked: dependencies.network_config_locked,
    };
    let user_session_service = ClientUserSessionService {
        policy_relay: dependencies.policy_relay.as_ref(),
        codex_catalog: dependencies.codex_catalog.as_ref(),
        runtime: &runtime_config,
        repository: dependencies.user_repository.as_ref(),
        authentication: dependencies.user_authentication.as_ref(),
    };
    let trust_service = ClientTrustService {
        evidence_store: dependencies.request_evidence.clone(),
        registry: dependencies.trust_registry.as_ref(),
        release_history: dependencies.trust_release_history.as_ref(),
        route_registry_store: dependencies.trust_registry_store.as_ref(),
        policy_store: dependencies.trust_policy_store.as_ref(),
        completion_routes: dependencies.trust_completion_routes.as_ref(),
        realtime_routes: dependencies.trust_realtime_routes.as_ref(),
    };
    let request_diagnostics_service = ClientRequestDiagnosticsService {
        evidence_store: dependencies.request_evidence.clone(),
        repository: dependencies.request_records.as_ref(),
    };
    let usage_service = crate::application::usage::ClientUsageService {
        evidence_store: dependencies.request_evidence.clone(),
        relay: dependencies.usage_relay.as_ref(),
        store: dependencies.usage_store.as_ref(),
        scheduler: dependencies.usage_scheduler.as_ref(),
    };
    let provider_api_service = ClientProviderApiService {
        evidence_store: dependencies.request_evidence.clone(),
        public_protocol: dependencies.public_protocol.as_ref(),
        agent_rules: dependencies.agent_rules.as_ref(),
        trust_verifier: &trust_service,
        relay: dependencies.provider_api_relay.as_ref(),
        cancellation: None,
        token_counter: dependencies.token_counter.as_ref(),
    };
    let realtime_service = ClientRealtimeService {
        evidence_store: dependencies.request_evidence.clone(),
        public_protocol: dependencies.public_protocol.as_ref(),
        trust_verifier: &trust_service,
        relay: dependencies.realtime_relay.as_ref(),
    };

    if let Err(error) = handle_connection(
        dependencies.client_content.as_ref(),
        &user_session_service,
        &usage_service,
        &request_diagnostics_service,
        &dashboard_service,
        &provider_api_service,
        &realtime_service,
        &trust_service,
        dependencies.model_catalog.as_ref(),
        dependencies.update_manager.as_ref(),
        response_stores.as_ref(),
        &mut stream,
    ) {
        let is_expected_rejection = {
            use primerouter_error_contract::ApiStatus;
            error.error_code() == UserClientApiStatus::RouteNotFound.error_code()
                || error.error_code() == UserClientApiStatus::WebSessionExpired.error_code()
        };
        if is_expected_rejection {
            tracing::debug!(
                request_id = error.request_id(),
                error_code = error.error_code(),
                biz_code = error.biz_code(),
                http_status = error.http_code(),
                diagnostic = %error,
                "User Client request rejected"
            );
        } else {
            tracing::warn!(
                request_id = error.request_id(),
                error_code = error.error_code(),
                biz_code = error.biz_code(),
                http_status = error.http_code(),
                diagnostic = %error,
                "User Client request failed"
            );
        }
        // A failed write may have partially committed a response. Never append a second HTTP response.
        if error.response_write_failed() {
            return;
        }
        let is_management_api = error
            .path()
            .map(|path| path.starts_with("/_primerouter/"))
            .unwrap_or(false);
        let result = if is_management_api {
            write_api_status_error(&mut stream, &error, error.remote_error())
        } else {
            write_provider_error(
                &mut stream,
                ProviderError::internal(error.biz_code(), error.http_code()),
                error.request_id(),
                error.path().is_some_and(gateway_error_path_is_messages),
            )
        };
        if let Some(scope) = error.record_scope() {
            let public_status = result.as_ref().ok().map(|_| {
                if is_management_api {
                    error.http_code()
                } else {
                    ProviderError::internal(error.biz_code(), error.http_code()).http_code
                }
            });
            if let Err(persistence) = request_diagnostics_service.record_error_delivery(
                scope,
                error.request_id(),
                public_status,
                result.as_ref().err(),
            ) {
                tracing::warn!(
                    request_id = error.request_id(),
                    diagnostic = %persistence,
                    "failed to persist User Client error response delivery"
                );
            }
            if !is_management_api && is_policy_rejection_biz_code(error.biz_code()) {
                refresh_policy_cache_async(
                    runtime_config,
                    Arc::clone(&dependencies.user_repository),
                    Arc::clone(&dependencies.policy_relay),
                    scope.login_key_id.clone(),
                );
            }
        }
    }
}

fn is_policy_rejection_biz_code(biz_code: i32) -> bool {
    matches!(
        biz_code,
        crate::domain::error_codes::CLIENT_ROUTE_SCOPE_MODEL_NOT_ALLOWED
            | crate::domain::error_codes::CLIENT_API_KEY_PROVIDER_NOT_ALLOWED
            | crate::domain::error_codes::CLIENT_API_KEY_ROUTING_SELECTIONS_MISSING
            | crate::domain::error_codes::CLIENT_API_KEY_POLICY_INACTIVE
            | crate::domain::error_codes::CLIENT_API_KEY_POLICY_NOT_FOUND
    )
}

fn policy_refresh_in_flight() -> &'static Mutex<HashSet<String>> {
    static IN_FLIGHT: std::sync::OnceLock<Mutex<HashSet<String>>> = std::sync::OnceLock::new();
    IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()))
}

struct PolicyRefreshInFlightGuard(String);

impl Drop for PolicyRefreshInFlightGuard {
    fn drop(&mut self) {
        policy_refresh_in_flight()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.0);
    }
}

fn refresh_policy_cache_async(
    runtime_config: ClientRuntimeConfig,
    user_repository: Arc<dyn ClientUserRepository + Send + Sync>,
    policy_relay: Arc<dyn ClientPolicyRelay + Send + Sync>,
    login_key_id: String,
) {
    if !policy_refresh_in_flight()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(login_key_id.clone())
    {
        return;
    }
    let guard = PolicyRefreshInFlightGuard(login_key_id.clone());
    let _ = thread::Builder::new()
        .name("client-policy-refresh".into())
        .spawn(move || {
            let _guard = guard;
            let Ok(stored) = user_repository.stored_users() else {
                return;
            };
            for user in stored.into_iter().filter(|u| u.api_key_id == login_key_id) {
                let _ = policy_relay.refresh_policy(&runtime_config.for_user(&user));
            }
        });
}

pub(super) struct ResponseStoreRegistry {
    factory: Arc<dyn ResponseHistoryStoreFactory + Send + Sync>,
    state: Mutex<ResponseStoreRegistryState>,
}

struct ResponseStoreSlot {
    store: Mutex<Option<Arc<Mutex<Box<dyn ResponseHistoryStore>>>>>,
}

struct ResponseStoreRegistryState {
    stores: HashMap<String, Arc<ResponseStoreSlot>>,
    blocked_users: HashSet<String>,
}

pub(super) struct SharedResponseHistoryStore {
    store: Arc<Mutex<Box<dyn ResponseHistoryStore>>>,
}

impl SharedResponseHistoryStore {
    pub(super) fn new(store: Arc<Mutex<Box<dyn ResponseHistoryStore>>>) -> Self {
        Self { store }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Box<dyn ResponseHistoryStore>> {
        self.store
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn mutate(&mut self, mutation: impl FnOnce(&mut dyn ResponseHistoryStore)) {
        let persistence = {
            let mut store = self.lock();
            mutation(store.as_mut());
            store.persistence()
        };
        if let Some(persistence) = persistence {
            if let Err(error) = persistence.flush() {
                tracing::warn!(%error, "failed to persist Responses history");
            }
        }
    }
}

impl ResponseHistoryReader for SharedResponseHistoryStore {
    fn platform_request_id_for_response(&self, id: &str) -> Option<String> {
        self.lock().platform_request_id_for_response(id)
    }
    fn get(&self, id: &str) -> Option<crate::domain::response_store::StoredResponse> {
        self.lock().get(id)
    }
    fn get_shared(&self, id: &str) -> Option<Arc<crate::domain::response_store::StoredResponse>> {
        self.lock().get_shared(id)
    }
    fn response_for_item(&self, id: &str) -> Option<crate::domain::response_store::StoredResponse> {
        self.lock().response_for_item(id)
    }
    fn response_for_item_shared(
        &self,
        id: &str,
    ) -> Option<Arc<crate::domain::response_store::StoredResponse>> {
        self.lock().response_for_item_shared(id)
    }
    fn cache_session_key_for_response(&self, id: &str) -> Option<String> {
        self.lock().cache_session_key_for_response(id)
    }
    fn get_session_turn_state(&self, key: &str) -> Option<String> {
        self.lock().get_session_turn_state(key)
    }
    fn reasoning_content_for_item(&self, id: &str) -> Option<String> {
        self.lock().reasoning_content_for_item(id)
    }
}

impl ResponseHistoryStore for SharedResponseHistoryStore {
    fn clear(&mut self) -> UserClientResult<()> {
        self.lock().clear()
    }
    fn insert(&mut self, record: crate::domain::response_store::StoredResponse) {
        self.mutate(|store| store.insert(record));
    }
    fn insert_shared(&mut self, record: Arc<crate::domain::response_store::StoredResponse>) {
        self.mutate(|store| store.insert_shared(record));
    }
    fn bind_session_turn_state(&mut self, key: &str, state: &str, updated_at: u64) {
        self.mutate(|store| store.bind_session_turn_state(key, state, updated_at));
    }
    fn bind_response_session(
        &mut self,
        id: &str,
        key: &str,
        platform_request_id: Option<&str>,
        updated_at: u64,
    ) {
        self.mutate(|store| store.bind_response_session(id, key, platform_request_id, updated_at));
    }
}

impl ResponseStoreRegistry {
    fn new(factory: Arc<dyn ResponseHistoryStoreFactory + Send + Sync>) -> Self {
        Self {
            factory,
            state: Mutex::new(ResponseStoreRegistryState {
                stores: HashMap::new(),
                blocked_users: HashSet::new(),
            }),
        }
    }

    pub(super) fn ensure_user_active(&self, user_id: &str) -> UserClientResult<()> {
        let state = self.state.lock().map_err(|_| {
            UserClientError::new(
                UserClientApiStatus::ResponseStoreLockFailed,
                "response history registry lock poisoned",
            )
        })?;
        if state.blocked_users.contains(user_id) {
            return Err(UserClientError::new(
                UserClientApiStatus::LocalDataClearInProgress,
                "Local data for this account has been cleared",
            ));
        }
        Ok(())
    }

    pub(super) fn for_config(
        &self,
        config: &ClientServiceConfig,
    ) -> UserClientResult<Arc<Mutex<Box<dyn ResponseHistoryStore>>>> {
        let slot = {
            let mut state = self.state.lock().map_err(|_| {
                UserClientError::new(
                    UserClientApiStatus::ResponseStoreLockFailed,
                    "response history registry lock poisoned",
                )
            })?;
            if state.blocked_users.contains(&config.user_id) {
                return Err(UserClientError::new(
                    UserClientApiStatus::LocalDataClearInProgress,
                    "Local data for this account has been cleared",
                ));
            }
            Arc::clone(
                state
                    .stores
                    .entry(config.api_key_id.clone())
                    .or_insert_with(|| {
                        Arc::new(ResponseStoreSlot {
                            store: Mutex::new(None),
                        })
                    }),
            )
        };
        let mut slot_guard = slot.store.lock().map_err(|_| {
            UserClientError::new(
                UserClientApiStatus::ResponseStoreLockFailed,
                "response history store slot lock poisoned",
            )
        })?;
        if let Some(existing) = slot_guard.as_ref() {
            return Ok(Arc::clone(existing));
        }
        let loaded = Arc::new(Mutex::new(self.factory.load(config)));
        *slot_guard = Some(Arc::clone(&loaded));
        Ok(loaded)
    }

    pub(super) fn clear_for_user<'a>(
        &self,
        runtime: &ClientRuntimeConfig,
        user_id: &str,
        keys: impl Iterator<Item = &'a str>,
    ) -> UserClientResult<()> {
        let mut state = self.state.lock().map_err(|_| {
            UserClientError::new(
                UserClientApiStatus::ResponseStoreLockFailed,
                "response history registry lock poisoned",
            )
        })?;
        for api_key_id in keys {
            let path = runtime.response_history_path(user_id, api_key_id);
            if let Some(slot) = state.stores.get(api_key_id).cloned() {
                let mut slot_guard = match slot.store.try_lock() {
                    Ok(guard) => guard,
                    Err(std::sync::TryLockError::WouldBlock) => {
                        return Err(UserClientError::new(
                            UserClientApiStatus::LocalDataClearInProgress,
                            "An active Responses session must finish before local data can be cleared",
                        ));
                    }
                    Err(std::sync::TryLockError::Poisoned(_)) => {
                        return Err(UserClientError::new(
                            UserClientApiStatus::ResponseStoreLockFailed,
                            "response history store slot lock poisoned",
                        ));
                    }
                };
                if let Some(store) = slot_guard.as_ref() {
                    if Arc::strong_count(store) > 1 {
                        return Err(UserClientError::new(
                            UserClientApiStatus::LocalDataClearInProgress,
                            "An active Responses session must finish before local data can be cleared",
                        ));
                    }
                    let result = match store.try_lock() {
                        Ok(mut store) => store.clear(),
                        Err(std::sync::TryLockError::WouldBlock) => Err(UserClientError::new(
                            UserClientApiStatus::LocalDataClearInProgress,
                            "An active Responses session must finish before local data can be cleared",
                        )),
                        Err(std::sync::TryLockError::Poisoned(_)) => Err(UserClientError::new(
                            UserClientApiStatus::ResponseStoreLockFailed,
                            "response history store lock poisoned",
                        )),
                    };
                    result?;
                    *slot_guard = None;
                } else {
                    crate::infrastructure::response_store::ResponseStore::clear_files(
                        path.as_deref(),
                    )?;
                }
            } else {
                crate::infrastructure::response_store::ResponseStore::clear_files(path.as_deref())?;
            }
            state.stores.remove(api_key_id);
        }
        state.blocked_users.insert(user_id.to_owned());
        Ok(())
    }

    pub(super) fn activate_user(&self, user_id: &str) -> UserClientResult<()> {
        let mut state = self.state.lock().map_err(|_| {
            UserClientError::new(
                UserClientApiStatus::ResponseStoreLockFailed,
                "response history registry lock poisoned",
            )
        })?;
        state.blocked_users.remove(user_id.trim());
        Ok(())
    }
}

pub(super) fn gateway_error_path_is_messages(path: &str) -> bool {
    let route = path.split('?').next().unwrap_or(path).trim_end_matches('/');
    route == "/v1/messages" || route.starts_with("/v1/messages/")
}

pub(super) fn bind_gateway_listener(bind_addr: &str) -> UserClientResult<(TcpListener, String)> {
    let bind_addr = bind_addr.trim();
    let primary_addr = bind_addr.parse::<SocketAddr>().ok();
    if let Some(primary_addr) = primary_addr {
        let bound = bind_std_tcp_listener_with_fallback(
            primary_addr,
            GATEWAY_FALLBACK_PORT_COUNT,
            "client gateway",
        )
        .map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::GatewayListenerBindFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
        let actual_addr = gateway_connect_addr_for_addr(bound.bound_addr);
        if bound.fallback_used {
            tracing::warn!(
                requested_addr = %bound.requested_addr,
                actual_addr = %actual_addr,
                "primerouter-user-client port unavailable; using fallback address"
            );
        }
        return Ok((bound.listener, actual_addr));
    }

    let listener = TcpListener::bind(bind_addr).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::GatewayListenerBindFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let actual_addr = listener
        .local_addr()
        .map(gateway_connect_addr_for_addr)
        .unwrap_or_else(|_| bind_addr.to_string());
    Ok((listener, actual_addr))
}

pub(super) fn gateway_connect_addr_for_addr(addr: SocketAddr) -> String {
    connect_addr_for_bound_addr(addr)
}
