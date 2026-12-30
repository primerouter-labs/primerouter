use crate::application::config::AttestedWorkerConfig;
use crate::bootstrap::config::config_from_env;
use crate::domain::enclave_attested_worker::{EnclaveAttestedWorker, EnclaveAttestedWorkerConfig};
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::infrastructure::account_probe::AttestedWorkerPartnerLlmAccountProbeAdapter;
use crate::infrastructure::account_status::RelayPartnerLlmAccountStatusReporter;
use crate::infrastructure::attestation::sev_snp::SevSnpAttestedWorkerAttestationProvider;
use crate::infrastructure::completion::AttestedWorkerCompletionUpstreamAdapter;
use crate::infrastructure::credential::PartnerCredentialStore;
use crate::infrastructure::moderation_result::RelayModerationResultReporter;
use crate::infrastructure::oauth_refresh::UpstreamPartnerOAuthRefreshAdapter;
use crate::infrastructure::realtime::AttestedWorkerRealtimeSessionAdapter;
use crate::infrastructure::registry::start_attested_worker_registry_loop;
use crate::infrastructure::supervision::CriticalTasks;
use crate::interface::grpc::{EnclaveAttestedWorkerService, serve_grpc_until};
use crate::ports::attestation::AttestedWorkerAttestationProvider;
use crate::ports::credential::SharedPartnerCredentialRepository;
use std::{future::{Future, pending}, sync::{Arc, Once}};

pub const TOKIO_WORKER_THREAD_STACK_BYTES: usize = 8 * 1024 * 1024;

fn build_tokio_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(TOKIO_WORKER_THREAD_STACK_BYTES)
        .thread_name("primerouter-tokio")
        .build()
}

/// The binary alone maps a main-flow unwind to 101; an ordinary error stays 1.
pub fn run_process() -> std::process::ExitCode {
    match std::panic::catch_unwind(run_from_env) {
        Ok(Ok(())) => std::process::ExitCode::SUCCESS,
        Ok(Err(_)) => std::process::ExitCode::FAILURE,
        Err(_) => std::process::ExitCode::from(101),
    }
}

pub fn run_from_env() -> anyhow::Result<()> {
    let _telemetry = crate::infrastructure::telemetry::TelemetryGuard::install();
    run_on_runtime(async {
        let config = crate::application::observation::observe_sync(
            "runtime.configuration",
            config_from_env,
        )?;
        let attestation_provider =
            SevSnpAttestedWorkerAttestationProvider::new(config.sev_snp_vmpl);
        crate::application::observation::observe(
            "runtime.service",
            AttestedWorkerRuntime::new(config, attestation_provider).start(true, pending()),
        )
        .await?;
        if !crate::domain::lifecycle::snapshot().stopping {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::RuntimeExited,
                "run Worker service",
                "Worker service returned without lifecycle STOP",
            ));
        }
        Ok(())
    })?;
    #[cfg(target_os = "linux")]
    if std::process::id() == 1 {
        // A direct PID 1 entry must power off only after the formal lifecycle STOP.
        let status = std::process::Command::new("/bin/busybox")
            .args(["poweroff", "-f"])
            .status()?;
        anyhow::ensure!(status.success(), "appliance poweroff failed");
    }
    Ok(())
}

/// Run the Worker service with explicit proof and process-shutdown providers.
pub fn run_configured(
    config: AttestedWorkerConfig,
    attestation_provider: impl AttestedWorkerAttestationProvider,
    register: bool,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    config.validate_startup()?;
    anyhow::ensure!(!register || config.registry_enabled(), "registration requires a Worker API key");
    let _telemetry = crate::infrastructure::telemetry::TelemetryGuard::install();
    run_on_runtime(crate::application::observation::observe(
        "runtime.service",
        AttestedWorkerRuntime::new(config, attestation_provider).start(register, shutdown),
    ))
}

/// Run the Worker service with an additional read-only execution tap.
pub fn run_configured_with_tap(
    config: AttestedWorkerConfig,
    attestation_provider: impl AttestedWorkerAttestationProvider,
    tap: Arc<dyn crate::ports::execution_tap::ExecutionTap>,
    register: bool,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    crate::ports::execution_tap::install(tap.clone())?;
    let result = run_configured(config, attestation_provider, register, shutdown);
    let flush = tap.flush();
    result?;
    flush.map_err(anyhow::Error::new)
}

fn run_on_runtime(start: impl Future<Output = AttestedWorkerResult<()>>) -> anyhow::Result<()> {
    install_rustls_crypto_provider();
    let mut startup = crate::application::observation::Activity::new("runtime.tokio");
    let runtime = match build_tokio_runtime() {
        Ok(runtime) => {
            startup.finish(primerouter_core::observation::ObservationOutcome::Success);
            runtime
        }
        Err(error) => {
            startup.finish(primerouter_core::observation::ObservationOutcome::Error);
            startup.span().in_scope(|| tracing::error!(name: "worker.observation", target: crate::application::observation::TARGET,
                observation = "runtime_failure", stage = "runtime.tokio", io_kind = format!("{:?}", error.kind())));
            return Err(error.into());
        }
    };
    drop(startup);
    let result = runtime.block_on(start);
    // Runtime cancellation drops request/control guards while the pipeline is still live.
    drop(runtime);
    result.map_err(anyhow::Error::new)
}

pub fn install_rustls_crypto_provider() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

struct AttestedWorkerRuntime<P> {
    config: AttestedWorkerConfig,
    attestation_provider: P,
}

impl<P: AttestedWorkerAttestationProvider> AttestedWorkerRuntime<P> {
    fn new(config: AttestedWorkerConfig, attestation_provider: P) -> Self {
        Self {
            config,
            attestation_provider,
        }
    }

    async fn start(
        self,
        register: bool,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> AttestedWorkerResult<()> {
        let Self {
            config,
            attestation_provider,
        } = self;
        let mut tasks = CriticalTasks::default();
        let credential_store = Arc::new(PartnerCredentialStore::default());
        crate::infrastructure::telemetry::credential_inventory({
            let credential_store = credential_store.clone();
            move || credential_store.local_credential_count()
        });
        let partner_credentials: SharedPartnerCredentialRepository = credential_store;
        let (config, relay_channel) = crate::application::observation::observe(
            "runtime.bootstrap",
            crate::infrastructure::registry::bootstrap(config),
        )
        .await?;
        let listener = tokio::net::TcpListener::bind(config.grpc_addr)
            .await
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::InternalGrpcServerOpenFailed,
                    "bind Worker gRPC before registration",
                    error,
                )
            })?;
        let enclave_attested_worker = enclave_attested_worker_for(&config)?;
        attestation_provider.prepare(&enclave_attested_worker)?;

        if register {
            start_attested_worker_registry_loop(
                config.clone(),
                relay_channel.clone(),
                partner_credentials.clone(),
                attestation_provider.tee_profile(),
                &mut tasks,
            )
            .await?;
        }
        let oauth_refresh = Arc::new(UpstreamPartnerOAuthRefreshAdapter::new(
            config.clone(),
            relay_channel.clone(),
        ));
        let completion_upstream = Arc::new(AttestedWorkerCompletionUpstreamAdapter::new(
            config.clone(),
            relay_channel.clone(),
            enclave_attested_worker.clone(),
        ));
        let account_probe = Arc::new(AttestedWorkerPartnerLlmAccountProbeAdapter::new(
            config.clone(),
            relay_channel.clone(),
        ));
        let status_reporter = Arc::new(RelayPartnerLlmAccountStatusReporter::new(
            config.clone(),
            relay_channel.clone(),
        ));
        let moderation_reporter = Arc::new(RelayModerationResultReporter::new(
            config.clone(),
            relay_channel.clone(),
            enclave_attested_worker.clone(),
        ));
        if register {
            tasks.watch(
                "sync.worker_control",
                crate::infrastructure::worker_control::start_control_loop(
                    config.clone(),
                    relay_channel.clone(),
                    partner_credentials.clone(),
                    oauth_refresh.clone(),
                    account_probe.clone(),
                    status_reporter.clone(),
                    completion_upstream.clone(),
                    enclave_attested_worker.clone(),
                ),
            );
        }

        let service = EnclaveAttestedWorkerService::new(
            config.clone(),
            relay_channel.clone(),
            enclave_attested_worker.clone(),
            partner_credentials,
            oauth_refresh,
            completion_upstream.clone(),
            account_probe,
            status_reporter,
            moderation_reporter.clone(),
            Arc::new(AttestedWorkerRealtimeSessionAdapter::new(
                config.clone(),
                relay_channel.clone(),
                Arc::new(RelayPartnerLlmAccountStatusReporter::new(
                    config.clone(),
                    relay_channel.clone(),
                )),
                completion_upstream.clone(),
                moderation_reporter.clone(),
            )),
            attestation_provider,
        );
        let result = tasks
            .supervise(serve_grpc_until(service, listener, shutdown))
            .await;
        crate::infrastructure::compat_session::shutdown_all().await;
        result
    }
}

pub fn enclave_attested_worker_for(
    config: &AttestedWorkerConfig,
) -> AttestedWorkerResult<EnclaveAttestedWorker> {
    let mut attested_worker_config = EnclaveAttestedWorkerConfig::default();
    attested_worker_config.attested_worker_id = config.attested_worker_id.clone();
    EnclaveAttestedWorker::try_new(attested_worker_config)
}
