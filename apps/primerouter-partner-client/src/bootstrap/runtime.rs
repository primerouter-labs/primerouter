use std::future::Future;
use std::sync::Arc;

use crate::application::account::PartnerAccountUseCases;
use crate::application::config::PartnerStorageDriver;
use crate::application::oauth::PartnerOAuthUseCases;
use crate::application::status::PartnerWebStatus;
use crate::application::tee_trust::PartnerTeeTrustUseCases;
use crate::application::web_session::PartnerWebSessionUseCases;
use crate::bootstrap::config::PartnerBootstrapConfig;
use crate::domain::partner_context::PartnerClientContext;
use crate::infrastructure::account::{HttpPartnerAccountRelay, SystemClock};
use crate::infrastructure::database::PartnerDatabase;
use crate::infrastructure::partner_llm_account::HttpPartnerAuthenticationGateway;
use crate::infrastructure::proxy_probe::HttpPartnerProxyProber;
use crate::infrastructure::trust::{HttpPartnerTeeRegistryReader, PartnerE2eeSessionCacheManager};
use crate::interface::web::context::PartnerWebState;
use crate::interface::web::{bind_partner_web_listener, browser_url_for_addr, router};
use crate::ports::proxy::DesktopProxyRuntime;
use crate::ports::web_session::PartnerRuntimeLifecycle;

use super::config::config_from_env;

pub async fn run_from_env() -> std::io::Result<()> {
    PartnerRuntime::new(config_from_env()?).start().await
}

pub struct PartnerRuntime {
    config: PartnerBootstrapConfig,
    desktop_capability: Option<String>,
    desktop_proxies: Option<Arc<dyn DesktopProxyRuntime>>,
}

struct BootstrapPartnerRuntimeLifecycle {
    database: PartnerDatabase,
    desktop_proxy_wake: Option<Arc<tokio::sync::Notify>>,
}

#[async_trait::async_trait]
impl PartnerRuntimeLifecycle for BootstrapPartnerRuntimeLifecycle {
    fn start(&self, context: PartnerClientContext) {
        ensure_partner_runtime_started(&self.database, &context);
    }

    async fn stop(&self, user_id: &str) {
        crate::infrastructure::account_events::stop(user_id);
        crate::infrastructure::partner_llm_account::stop_partner_background_runtime(user_id).await;
    }

    fn instance_access(
        &self,
        context: &PartnerClientContext,
    ) -> tokio::sync::watch::Receiver<crate::domain::upstream_agent::PartnerInstanceAccess> {
        crate::infrastructure::upstream_agent::partner_instance_access(context)
    }

    fn recheck_instance_access(&self, context: &PartnerClientContext) {
        crate::infrastructure::upstream_agent::recheck_partner_instance_access(context);
    }

    fn clear_caches(&self, context: &PartnerClientContext) {
        crate::infrastructure::network_health::clear_user(&context.user_id);
        crate::infrastructure::trust::session::clear_user(&context.user_id);
        crate::infrastructure::partner_llm_account::clear_moderation_capability_cache(context);
        if let Some(wake) = self.desktop_proxy_wake.as_ref() {
            wake.notify_one();
        }
    }
}

impl PartnerRuntime {
    pub fn new(config: PartnerBootstrapConfig) -> Self {
        Self {
            config,
            desktop_capability: None,
            desktop_proxies: None,
        }
    }

    pub fn with_local_login_sync(mut self, capability: String) -> Self {
        self.desktop_capability = Some(capability);
        self
    }

    pub fn with_desktop_proxies(mut self, runtime: Arc<dyn DesktopProxyRuntime>) -> Self {
        self.desktop_proxies = Some(runtime);
        self
    }

    pub async fn start(&self) -> std::io::Result<()> {
        let server = self.bind().await?;
        tracing::info!(
            local_url = %server.local_url(),
            "PrimeRouter partner web is listening"
        );
        server.serve().await
    }

    pub async fn bind(&self) -> std::io::Result<BoundPartnerServer> {
        let _ = tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .try_init();
        let mut database = PartnerDatabase::connect(&self.config.runtime.storage).await?;
        let login_reader = self
            .desktop_capability
            .as_ref()
            .and_then(|_| {
                crate::infrastructure::local_login::OfficialLocalLoginReader::from_environment()
            })
            .map(Arc::new);
        if let Some(reader) = login_reader.as_ref() {
            database.local_login_reader = Some(reader.clone());
        }
        let desktop_proxy_wake = self
            .desktop_proxies
            .as_ref()
            .map(|_| Arc::new(tokio::sync::Notify::new()));
        let account_use_cases = Arc::new(PartnerAccountUseCases {
            local_accounts: Arc::new(database.clone()),
            relay: Arc::new(HttpPartnerAccountRelay),
            coordinator: Arc::new(database.clone()),
            clock: Arc::new(SystemClock),
            proxies: Arc::new(database.clone()),
            proxy_prober: Arc::new(HttpPartnerProxyProber),
            oauth: Arc::new(database.clone()),
            desktop_proxies: self.desktop_proxies.clone(),
            desktop_proxy_wake: desktop_proxy_wake.clone(),
        });
        if let Some(wake) = desktop_proxy_wake.clone() {
            super::desktop_proxy_monitor::start(&account_use_cases, wake).await;
        }
        let oauth_use_cases = Arc::new(PartnerOAuthUseCases {
            provider: Arc::new(database.clone()),
            account_saver: Arc::new(database.clone()),
        });
        let session_use_cases = Arc::new(PartnerWebSessionUseCases::new(
            Arc::new(self.config.runtime.clone()),
            Arc::new(database.clone()),
            Arc::new(HttpPartnerAuthenticationGateway),
            Arc::new(BootstrapPartnerRuntimeLifecycle {
                database: database.clone(),
                desktop_proxy_wake,
            }),
        ));
        let tee_trust_use_cases = Arc::new(PartnerTeeTrustUseCases {
            policies: Arc::new(database.clone()),
            registry: Arc::new(HttpPartnerTeeRegistryReader),
            sessions: Arc::new(PartnerE2eeSessionCacheManager),
        });
        let update_config = primerouter_update::UpdateConfig::detect(
            primerouter_update::Product::PartnerClient,
            env!("CARGO_PKG_VERSION"),
            self.config.runtime.relay_service_url.clone(),
        )
        .map_err(|error| std::io::Error::other(error.to_string()))?;
        let updates_dir = update_config.state_dir.clone();
        let update_manager = Arc::new(
            primerouter_update::UpdateManager::new(update_config)
                .map_err(|error| std::io::Error::other(error.to_string()))?,
        );
        {
            let startup_updates_dir = updates_dir.clone();
            let startup_snapshot = update_manager.snapshot();
            tokio::task::spawn_blocking(move || {
                crate::infrastructure::update_cleanup::prune_update_downloads(
                    &startup_updates_dir,
                    env!("CARGO_PKG_VERSION"),
                    Some(&startup_snapshot),
                );
            });
        }
        let update_database = database.clone();
        let update_runtime = tokio::runtime::Handle::current();
        update_manager.start_background_checks_with_partner_api_key(move || {
            update_runtime
                .block_on(update_database.background_update_api_key())
                .map_err(|error| {
                    primerouter_update::UpdateError::Io(
                        primerouter_error_contract::ErrorCause::source(error),
                    )
                })?
                .filter(|key| !key.trim().is_empty())
                .ok_or_else(|| {
                    primerouter_update::UpdateError::Configuration(
                        primerouter_error_contract::ErrorCause::message(
                            "no active Partner credential is available",
                        ),
                    )
                })
        });
        let content_runtime =
            primerouter_transport::http::client_content::ClientContentRuntime::new(
                &self.config.runtime.relay_service_url,
                primerouter_core::account::ClientProduct::PartnerClient,
                Arc::new(database.clone()),
            );
        content_runtime.start()?;
        let client_content = Arc::new(crate::application::client_content::ClientContentUseCases {
            source: content_runtime,
        });
        let mut state = PartnerWebState::new(
            database.clone(),
            account_use_cases.clone(),
            oauth_use_cases,
            session_use_cases.clone(),
            tee_trust_use_cases,
            status_from_config(&self.config),
            client_content,
            update_manager,
            Arc::new(
                crate::application::network_health::ClientNetworkHealthService::new(Arc::new(
                    crate::infrastructure::network_health::HttpClientNetworkProbe,
                )),
            ),
        );
        let install_updates_dir = updates_dir.clone();
        state.on_update_installed = Some(Arc::new(move |snapshot| {
            crate::infrastructure::update_cleanup::prune_update_downloads(
                &install_updates_dir,
                env!("CARGO_PKG_VERSION"),
                Some(snapshot),
            );
        }));
        state.desktop_capability = self.desktop_capability.clone();
        let mut login_monitor = None;
        if self.desktop_capability.is_some()
            && let Some(reader) = login_reader
        {
            let signals = Arc::new(
                crate::infrastructure::local_login::monitor::LoginMonitorSignals::default(),
            );
            let watch_reader = reader.clone();
            let watch_files: Box<dyn Fn() -> Vec<std::path::PathBuf> + Send> =
                Box::new(move || watch_reader.watch_files());
            let renewer = Arc::new(
                crate::infrastructure::local_login::renewal::OfficialCliRenewal::new(
                    reader.clone(),
                ),
            );
            let sync = Arc::new(crate::application::local_login::LocalLoginUseCases {
                reader,
                repository: Arc::new(database.clone()),
                accounts: account_use_cases,
                serial: database.local_login_serial.clone(),
                wake: signals.clone(),
                renewer,
                renewals: std::sync::Mutex::new(Default::default()),
            });
            // The monitor's first tick checks immediately without blocking Desktop startup on OS permission prompts.
            super::local_login_monitor::start(
                database.clone(),
                self.config.runtime.clone(),
                Arc::downgrade(&sync),
                watch_files,
                signals.clone(),
            );
            login_monitor = Some(super::local_login_monitor::LocalLoginMonitorHandle { signals });
            state.local_login = Some(sync);
        }
        for user in database.active_partner_users().await? {
            let config = self.config.runtime.for_user(&user.context);
            ensure_partner_runtime_started(&database, &config);
        }
        if let Ok(org_partner_key) = std::env::var("PRIMEROUTER_ORG_PARTNER_KEY") {
            let org_partner_key = org_partner_key.trim().to_string();
            if !org_partner_key.is_empty() {
                let bootstrap_sessions = session_use_cases.clone();
                tokio::spawn(async move {
                    let mut delay = std::time::Duration::from_secs(2);
                    loop {
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|duration| duration.as_secs())
                            .unwrap_or(0);
                        match bootstrap_sessions
                            .bootstrap_org_partner_key(org_partner_key.clone(), now)
                            .await
                        {
                            Ok(context) => {
                                tracing::info!(
                                    org_id = ?context.org_id,
                                    user_id = %context.user_id,
                                    "Enterprise Partner Client bootstrapped org key"
                                );
                                break;
                            }
                            Err(error)
                                if crate::domain::upstream_agent::is_terminal_partner_auth_error(
                                    &error,
                                ) =>
                            {
                                tracing::warn!(
                                    error = %error.safe_message(),
                                    "PRIMEROUTER_ORG_PARTNER_KEY authentication rejected"
                                );
                                break;
                            }
                            Err(error) => {
                                tracing::warn!(
                                    retry_in_secs = delay.as_secs(),
                                    error = %error.safe_message(),
                                    "PRIMEROUTER_ORG_PARTNER_KEY bootstrap retrying"
                                );
                                tokio::time::sleep(delay).await;
                                delay = (delay * 2).min(std::time::Duration::from_secs(30));
                            }
                        }
                    }
                });
            }
        }
        let (listener, bound_addr) = bind_partner_web_listener(self.config.web.bind_addr).await?;
        Ok(BoundPartnerServer {
            listener,
            state,
            local_url: browser_url_for_addr(bound_addr),
            login_monitor,
            updates_dir,
        })
    }
}

pub struct BoundPartnerServer {
    listener: tokio::net::TcpListener,
    state: PartnerWebState,
    local_url: String,
    login_monitor: Option<super::local_login_monitor::LocalLoginMonitorHandle>,
    updates_dir: std::path::PathBuf,
}

impl BoundPartnerServer {
    pub fn local_url(&self) -> &str {
        &self.local_url
    }
    pub fn local_login_monitor(
        &self,
    ) -> Option<super::local_login_monitor::LocalLoginMonitorHandle> {
        self.login_monitor.clone()
    }

    pub async fn serve(self) -> std::io::Result<()> {
        let exit = Arc::new(tokio::sync::Notify::new());
        let update_exit = exit.clone();
        primerouter_update::register_exit_handler(Arc::new(move || update_exit.notify_one()));
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            let mut interrupt = signal(SignalKind::interrupt())?;
            let mut terminate = signal(SignalKind::terminate())?;
            self.serve_with_shutdown(async move {
                tokio::select! {
                    _ = exit.notified() => {},
                    _ = interrupt.recv() => {},
                    _ = terminate.recv() => {},
                }
            })
            .await
        }
        #[cfg(windows)]
        {
            let mut interrupt = tokio::signal::windows::ctrl_c()?;
            let mut terminate = tokio::signal::windows::ctrl_break()?;
            self.serve_with_shutdown(async move {
                tokio::select! {
                    _ = exit.notified() => {},
                    _ = interrupt.recv() => {},
                    _ = terminate.recv() => {},
                }
            })
            .await
        }
    }

    pub async fn serve_with_shutdown<F>(self, shutdown: F) -> std::io::Result<()>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        if primerouter_update::DistributionKind::from_build_stamp()
            != primerouter_update::DistributionKind::Desktop
        {
            primerouter_update::mark_update_ready()
                .map_err(|error| std::io::Error::other(error.to_string()))?;
            let ready_updates_dir = self.updates_dir;
            let ready_snapshot = self.state.update_manager.snapshot();
            tokio::task::spawn_blocking(move || {
                crate::infrastructure::update_cleanup::prune_update_downloads(
                    &ready_updates_dir,
                    env!("CARGO_PKG_VERSION"),
                    Some(&ready_snapshot),
                );
            });
        }
        let updates = self.state.update_manager.clone();
        let (draining_tx, draining_rx) = tokio::sync::oneshot::channel();
        let server = axum::serve(
            self.listener,
            router(self.state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            shutdown.await;
            updates.shutdown();
            crate::infrastructure::upstream_agent::shutdown_agents().await;
            let _ = draining_tx.send(());
        });
        let drain_budget = async move {
            let _ = draining_rx.await;
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        };
        tokio::select! {
            result = std::future::IntoFuture::into_future(server) => result,
            _ = drain_budget => {
                tracing::warn!("Partner desktop HTTP drain budget expired; closing remaining connections");
                Ok(())
            }
        }
    }
}

pub(crate) fn ensure_partner_runtime_started(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
) {
    crate::infrastructure::partner_llm_account::start_partner_background_runtime(
        database.clone(),
        config.clone(),
    );
    if !config.is_org_partner_key() {
        crate::infrastructure::account_events::start(config.clone());
    }
}

fn status_from_config(config: &PartnerBootstrapConfig) -> PartnerWebStatus {
    PartnerWebStatus {
        client_version: config.runtime.client_version.clone(),
        relay_service_url: config.runtime.relay_service_url.clone(),
        user_id: String::new(),
        authenticated: false,
        storage_driver: match config.runtime.storage.driver {
            PartnerStorageDriver::Sqlite => "sqlite".to_string(),
            PartnerStorageDriver::Mysql => "mysql".to_string(),
        },
        debug_mode: cfg!(debug_assertions),
        network_config_locked: config.runtime.network_config_locked,
    }
}
