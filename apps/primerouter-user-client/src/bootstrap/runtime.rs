use crate::bootstrap::config::{ClientNetwork, client_runtime_config};
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[cfg(feature = "integration-test")]
#[derive(Debug, Clone)]
pub struct IntegrationUserClientConfig {
    pub bind_addr: String,
    pub relay_service_url: String,
    pub relay_grpc_target: String,
    pub database_url: String,
    pub responses_state_path: Option<String>,
    pub desktop_mode: bool,
}

pub(super) fn run(network: ClientNetwork) -> UserClientResult<()> {
    init_logging(
        crate::infrastructure::data_paths::default_client_data_dir()
            .ok()
            .as_deref(),
    );
    let config = client_runtime_config(network, None).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::GatewayConfigLoadFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let dependencies = client_gateway_dependencies(&config)?;
    crate::interface::http::ClientGatewayRuntime::new(config, dependencies).start()
}

pub struct DesktopUserClientServer {
    local_url: String,
    desktop_capability: String,
    config: crate::domain::client_config::ClientRuntimeConfig,
    user_repository: Arc<dyn crate::ports::user_session::ClientUserRepository + Send + Sync>,
    policy_relay: Arc<dyn crate::ports::dashboard::ClientPolicyRelay + Send + Sync>,
    model_catalog: Arc<dyn crate::ports::model_catalog::ModelCatalogSource + Send + Sync>,
    catalog_notifier: Arc<crate::application::model_catalog::CatalogChangeNotifier>,
    update_manager: Arc<primerouter_update::UpdateManager>,
    shutdown: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl DesktopUserClientServer {
    pub fn desktop_capability(&self) -> &str {
        &self.desktop_capability
    }

    pub fn local_url(&self) -> &str {
        &self.local_url
    }

    pub fn tool_config_source(
        &self,
        credential: &str,
    ) -> Result<
        crate::domain::desktop_tool_config::DesktopToolConfigSource,
        crate::domain::desktop_tool_config::DesktopToolConfigAccessError,
    > {
        crate::application::desktop_tool_config::resolve_source(
            &self.config,
            self.user_repository.as_ref(),
            self.policy_relay.as_ref(),
            credential,
        )
    }

    pub fn codex_model_catalog_json(
        &self,
        credential: &str,
    ) -> Result<String, crate::domain::desktop_tool_config::DesktopToolConfigAccessError> {
        crate::application::desktop_tool_config::resolve_codex_model_catalog_json(
            &self.config,
            self.user_repository.as_ref(),
            self.model_catalog.as_ref(),
            credential,
        )
    }

    pub fn register_catalog_change_listener(&self, listener: Arc<dyn Fn() + Send + Sync>) {
        self.catalog_notifier.subscribe(listener);
    }

    pub fn shutdown(&self) {
        self.update_manager.shutdown();
        self.shutdown.store(true, Ordering::Release);
        let thread = self
            .thread
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}

impl Drop for DesktopUserClientServer {
    fn drop(&mut self) {
        // Destruction can run on the native event loop, including after the
        // cleanup deadline. Only explicit background shutdown may join.
        self.update_manager.shutdown();
        self.shutdown.store(true, Ordering::Release);
    }
}

pub fn start_desktop_server(app_data_dir: &Path) -> UserClientResult<DesktopUserClientServer> {
    start_desktop_server_with_network(app_data_dir, ClientNetwork::production())
}

pub fn start_desktop_server_with_network(
    app_data_dir: &Path,
    network: ClientNetwork,
) -> UserClientResult<DesktopUserClientServer> {
    init_logging(Some(app_data_dir));
    let config = client_runtime_config(network, Some(app_data_dir)).map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::GatewayConfigLoadFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    start_bound_server(config)
}

#[cfg(feature = "integration-test")]
pub fn start_integration_server(
    config: IntegrationUserClientConfig,
) -> UserClientResult<DesktopUserClientServer> {
    init_logging(None);
    let storage_driver = if config.database_url.starts_with("mysql://") {
        crate::domain::client_config::ClientStorageDriver::Mysql
    } else {
        crate::domain::client_config::ClientStorageDriver::Sqlite
    };
    let runtime = crate::domain::client_config::ClientRuntimeConfig {
        client_instance: crate::infrastructure::client_instance::load(
            &crate::domain::client_config::ClientStorageConfig {
                driver: storage_driver,
                database_url: config.database_url.clone(),
            },
            None,
            config.desktop_mode,
            &config.bind_addr,
        )
        .map_err(|error| {
            UserClientError::new(
                crate::domain::error::UserClientApiStatus::GatewayConfigLoadFailed,
                error.to_string(),
            )
            .with_source(error)
        })?,
        bind_addr: config.bind_addr,
        relay_service_url: config.relay_service_url,
        relay_grpc_target: config.relay_grpc_target,
        portal_base_url: "http://127.0.0.1".to_string(),
        tee_registry_public_key_b64: primerouter_trust::TEE_REGISTRY_PUBLIC_KEY_B64.into(),
        attestation_verifier: Arc::new(primerouter_trust::SevSnpAttestationVerifier),
        network_config_locked: true,
        attestation_max_age_seconds: 300,
        responses_state_path: config.responses_state_path,
        responses_state_capacity: 128,
        storage: crate::domain::client_config::ClientStorageConfig {
            driver: storage_driver,
            database_url: config.database_url,
        },
        desktop_mode: config.desktop_mode,
        org_gateway: None,
        desktop_capability_hash: None,
        speed_modes: std::sync::Arc::new(std::sync::RwLock::new(std::collections::BTreeMap::new())),
        last_conversation_models: std::sync::Arc::new(std::sync::RwLock::new(
            std::collections::BTreeMap::new(),
        )),
    };
    start_bound_server(runtime)
}

fn start_bound_server(
    mut config: crate::domain::client_config::ClientRuntimeConfig,
) -> UserClientResult<DesktopUserClientServer> {
    let desktop_capability = crate::application::user_session::new_session_token()?;
    config.desktop_capability_hash = Some(crate::application::user_session::sha256_hex(&desktop_capability));
    let dependencies = client_gateway_dependencies(&config)?;
    let update_manager = dependencies.update_manager.clone();
    let user_repository = Arc::clone(&dependencies.user_repository);
    let policy_relay = Arc::clone(&dependencies.policy_relay);
    let model_catalog = Arc::clone(&dependencies.model_catalog);
    let catalog_notifier = Arc::clone(&dependencies.catalog_notifier);
    let desktop_config = config.clone();
    let bound = crate::interface::http::ClientGatewayRuntime::new(config, dependencies).bind()?;
    let local_url = bound.local_url();
    let shutdown = Arc::new(AtomicBool::new(false));
    let thread_shutdown = Arc::clone(&shutdown);
    let (startup_tx, startup_rx) = mpsc::sync_channel(1);
    let thread = thread::Builder::new()
        .name("user-client-desktop-runtime".to_string())
        .spawn(move || {
            let _ = startup_tx.send(());
            if let Err(error) = bound.serve_until(&thread_shutdown) {
                tracing::error!(diagnostic = %error, "PrimeRouter User desktop server stopped");
            }
        })
        .map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::GatewayListenerConfigurationFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
    startup_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::GatewayListenerConfigurationFailed,
                format!("Desktop User Client startup did not complete: {error}"),
            )
            .with_source(error)
        })?;
    Ok(DesktopUserClientServer {
        desktop_capability,
        local_url,
        config: desktop_config,
        user_repository,
        policy_relay,
        model_catalog,
        catalog_notifier,
        shutdown,
        update_manager,
        thread: Mutex::new(Some(thread)),
    })
}

pub(crate) fn client_gateway_dependencies(
    config: &crate::domain::client_config::ClientRuntimeConfig,
) -> UserClientResult<crate::interface::http::ClientGatewayDependencies> {
    use std::sync::Arc;

    let database = Arc::new(
        crate::infrastructure::user_database::ClientUserDatabase::connect_blocking(
            config.storage.clone(),
        )?,
    );
    let update_config = primerouter_update::UpdateConfig::detect(
        primerouter_update::Product::UserClient,
        env!("CARGO_PKG_VERSION"),
        config.relay_service_url.clone(),
    )
    .map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::GatewayConfigLoadFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let update_manager =
        primerouter_update::UpdateManager::new(update_config).map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::GatewayConfigLoadFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
    update_manager.start_background_checks();
    let catalog_notifier = Arc::new(
        crate::application::model_catalog::CatalogChangeNotifier::default(),
    );
    let policy_relay = Arc::new(
        crate::infrastructure::policy_cache::CachedClientPolicyRelay::new(
            database.clone(),
            Arc::clone(&catalog_notifier),
        ),
    );
    let codex_catalog = crate::infrastructure::codex_catalog::CachedCodexModelCatalog::new(
        &config.relay_service_url,
        database.clone(),
        Arc::clone(&catalog_notifier),
    );
    codex_catalog.start_background().map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::GatewayConfigLoadFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    policy_relay
        .start_background(config.clone(), database.clone())
        .map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::GatewayConfigLoadFailed,
                error.to_string(),
            )
            .with_source(error)
        })?;
    let content_runtime = primerouter_transport::http::client_content::ClientContentRuntime::new(
        &config.relay_service_url,
        primerouter_core::account::ClientProduct::UserClient,
        database.clone(),
    );
    content_runtime.start().map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::GatewayConfigLoadFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let client_content = Arc::new(crate::application::client_content::ClientContentUseCases {
        source: content_runtime,
    });
    let agent_rules = Arc::new(crate::infrastructure::agent_rules::CachedAgentRules::new(
        config.relay_service_url.clone(),
        database.clone(),
    ));
    let public_protocol = Arc::new(
        crate::infrastructure::public_protocol::CachedPublicProtocol::new(
            config.relay_service_url.clone(),
            database.clone(),
        ),
    );
    public_protocol.start_background().map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::GatewayConfigLoadFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    agent_rules.start_background().map_err(|error| {
        UserClientError::new(
            UserClientApiStatus::GatewayConfigLoadFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let usage_relay: Arc<dyn crate::ports::usage::ClientUsageRelay + Send + Sync> =
        Arc::new(crate::infrastructure::usage::HttpClientUsageRelay);
    let usage_store: Arc<dyn crate::ports::usage::ClientUsageStore> = database.clone();
    let usage_scheduler = Arc::new(
        crate::infrastructure::usage_runtime::UsageSyncRuntime::new(
            usage_relay.clone(),
            usage_store.clone(),
            database.clone(),
        )
        .map_err(|error| {
            UserClientError::new(
                UserClientApiStatus::GatewayConfigLoadFailed,
                error.to_string(),
            )
            .with_source(error)
        })?,
    );
    Ok(crate::interface::http::ClientGatewayDependencies {
        token_counter: Arc::new(crate::infrastructure::token_count::LocalTokenCounter::new()?),
        usage_store,
        request_evidence: database.clone(),
        usage_scheduler,
        agent_rules,
        public_protocol,
        client_content,
        policy_relay: policy_relay.clone(),
        usage_relay,
        user_repository: database.clone(),
        request_records: database.clone(),
        user_authentication: Arc::new(
            crate::infrastructure::user_session::RelayClientAuthenticationGateway,
        ),
        model_catalog: Arc::new(crate::application::model_catalog::LocalModelCatalog::new(
            policy_relay,
            codex_catalog.clone(),
        )),
        codex_catalog,
        catalog_notifier,
        response_store_factory: Arc::new(
            crate::infrastructure::response_store::LocalResponseHistoryStoreFactory,
        ),
        provider_api_relay: Arc::new(crate::infrastructure::provider_api::HttpProviderApiRelay),
        realtime_relay: Arc::new(crate::infrastructure::relay::GrpcClientRealtimeRelay),
        trust_registry: Arc::new(crate::infrastructure::trust::HttpClientTeeRegistryReader),
        trust_release_history: Arc::new(
            crate::infrastructure::trust::GrpcClientTrustReleaseHistoryReader,
        ),
        trust_registry_store: database.clone(),
        trust_policy_store: database,
        trust_completion_routes: Arc::new(
            crate::infrastructure::trust::HttpClientCompletionRoutePreparer,
        ),
        trust_realtime_routes: Arc::new(
            crate::infrastructure::trust::GrpcClientRealtimeRoutePreparer,
        ),
        network_config_locked: config.network_config_locked,
        update_manager: Arc::new(update_manager),
    })
}

pub(crate) fn init_logging(log_dir: Option<&Path>) {
    let file = log_dir
        .and_then(open_log_file)
        .map(|file| Arc::new(Mutex::new(file)));
    let _ = tracing_subscriber::fmt()
        .with_max_level(configured_log_level())
        .with_ansi(false)
        .with_target(true)
        .with_thread_names(true)
        .with_writer(DualLogWriterFactory { file })
        .try_init();
}

fn open_log_file(data_dir: &Path) -> Option<std::fs::File> {
    let logs_dir = data_dir.join("logs");
    if let Err(error) = std::fs::create_dir_all(&logs_dir) {
        let _ = std::io::Write::write_fmt(
            &mut std::io::stderr(),
            format_args!(
                "failed to create User Client log directory {}: {error}\n",
                logs_dir.display()
            ),
        );
        return None;
    }
    let log_path = logs_dir.join("user-client.log");
    match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        Ok(file) => Some(file),
        Err(error) => {
            let _ = std::io::Write::write_fmt(
                &mut std::io::stderr(),
                format_args!(
                    "failed to open User Client log file {}: {error}\n",
                    log_path.display()
                ),
            );
            None
        }
    }
}

fn configured_log_level() -> tracing::metadata::LevelFilter {
    use std::str::FromStr;
    use tracing::metadata::LevelFilter;

    let Ok(raw) = std::env::var("RUST_LOG") else {
        return LevelFilter::INFO;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return LevelFilter::INFO;
    }
    if let Ok(level) = LevelFilter::from_str(trimmed) {
        return level;
    }
    for part in trimmed.split(',').map(str::trim) {
        if let Some(value) = part.strip_prefix("primerouter_user_client=") {
            if let Ok(level) = LevelFilter::from_str(value.trim()) {
                return level;
            }
        }
    }
    for part in trimmed.split(',').map(str::trim) {
        if !part.contains('=') {
            if let Ok(level) = LevelFilter::from_str(part) {
                return level;
            }
        }
    }
    LevelFilter::INFO
}

struct DualLogWriterFactory {
    file: Option<Arc<Mutex<std::fs::File>>>,
}

struct DualLogWriter {
    stderr: std::io::Stderr,
    file: Option<Arc<Mutex<std::fs::File>>>,
}

impl std::io::Write for DualLogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = self.stderr.write_all(buf);
        if let Some(file) = &self.file {
            if let Ok(mut guard) = file.lock() {
                let _ = guard.write_all(buf);
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let _ = self.stderr.flush();
        if let Some(file) = &self.file {
            if let Ok(mut guard) = file.lock() {
                let _ = guard.flush();
            }
        }
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for DualLogWriterFactory {
    type Writer = DualLogWriter;

    fn make_writer(&'a self) -> Self::Writer {
        DualLogWriter {
            stderr: std::io::stderr(),
            file: self.file.clone(),
        }
    }
}
