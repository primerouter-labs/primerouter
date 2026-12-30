use crate::application::config::AttestedWorkerConfig;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::ports::credential::SharedPartnerCredentialRepository;
use primerouter_core::egress::EgressObservation;
use primerouter_proto::attested_worker_coordinator::{
    AttestedWorkerHeartbeatRequest, AttestedWorkerRegistrationRequest,
    WorkerRegistrationConfigRequest,
};
use primerouter_trust::TeeProfile;
use std::time::Duration;
use tokio::time::{Instant, sleep};
use tonic::transport::Channel;

use super::coordinator::{coordinator_client, coordinator_request};
use super::coordinator_error::AttestedWorkerCoordinatorError;

pub(crate) async fn bootstrap(
    config: AttestedWorkerConfig,
) -> AttestedWorkerResult<(AttestedWorkerConfig, Channel)> {
    let timeout = config.bootstrap_timeout()?;
    tokio::time::timeout(timeout, async {
        let channel = super::coordinator::connect_relay_channel(&config)
            .await
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::WorkerRuntimePolicyInitialUnavailable,
                    "connect Relay for initial Worker policy",
                    error,
                )
            })?;
        let config = resolve_worker_identity(config, &channel).await?;
        super::worker_runtime_policy_control::install_initial(&config, &channel).await?;
        super::upstream_error_rules_control::install_initial(&config, &channel).await?;
        Ok((config, channel))
    })
    .await
    .map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::WorkerRuntimePolicyInitialUnavailable,
            "Worker bootstrap deadline exceeded",
            error,
        )
    })?
}

pub(crate) async fn resolve_worker_identity(
    mut config: AttestedWorkerConfig,
    relay_channel: &Channel,
) -> AttestedWorkerResult<AttestedWorkerConfig> {
    let response = coordinator_client(relay_channel)
        .get_worker_registration_config(
            coordinator_request(
                &config,
                WorkerRegistrationConfigRequest {
                    worker_incarnation_id: config.worker_incarnation_id.clone(),
                },
            )
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::ConfigWorkerIdMissing,
                    "authenticate Worker bootstrap",
                    error,
                )
            })?,
        )
        .await
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::ConfigWorkerIdMissing,
                "resolve Worker identity from Relay",
                error,
            )
        })?
        .into_inner();
    let identity = response.attested_worker_id.trim();
    if identity.is_empty() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::ConfigWorkerIdMissing,
            "resolve Worker identity from Relay",
            "Relay did not return the authenticated Worker ID",
        ));
    }
    config.attested_worker_id = identity.to_string();
    Ok(config)
}

pub(crate) async fn start_attested_worker_registry_loop(
    config: AttestedWorkerConfig,
    relay_channel: Channel,
    partner_credentials: SharedPartnerCredentialRepository,
    tee_profile: TeeProfile,
    tasks: &mut super::supervision::CriticalTasks,
) -> AttestedWorkerResult<()> {
    if !config.registry_enabled() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::FingerprintRegistryRequired,
            "start Relay-controlled Worker",
            "worker API key is not configured",
        ));
    }
    crate::infrastructure::telemetry::lifecycle_metrics(
        config.attested_worker_id.clone(),
        config.worker_incarnation_id.clone(),
    );
    crate::domain::worker_runtime_policy::current()?;
    crate::domain::upstream_error_rules::current()?;
    let cpa_manager = crate::infrastructure::cpa::initialize_global(
        config.clone(),
        relay_channel.clone(),
        partner_credentials.clone(),
    )
    .await?;
    let observation = crate::infrastructure::egress::observe_direct(&config, &relay_channel)
        .await
        .map_err(|error| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::FingerprintInitialBundleUnavailable,
                "observe Worker egress before loading fingerprint bundle",
                error,
            )
        })?;
    register_attested_worker(&config, &relay_channel, &observation, &tee_profile)
        .await
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::FingerprintInitialBundleUnavailable,
                "register Worker before loading fingerprint bundle",
                error,
            )
        })?;
    // Relay validates each CPA request against the registered Worker incarnation.
    // CPA sidecar failures must not block Worker startup for primary channels;
    // the background control loops keep reconnecting and report NACKs to Relay.
    if let Err(error) = crate::infrastructure::cpa_config_control::install_initial(
        &config,
        &relay_channel,
        &cpa_manager,
    )
    .await
    {
        tracing::error!(
            name: "worker.observation",
            target: crate::application::observation::TARGET,
            observation = "runtime_failure",
            stage = "sync.cpa_config.initial",
            worker_incarnation_id = config.worker_incarnation_id.as_str(),
            error_code = error.error_code(),
            error = %error,
            "Initial CPA config install failed; continuing Worker startup while CpaConfigControl retries"
        );
    }
    if let Err(error) = crate::infrastructure::cpa_binary_control::install_initial(
        &config,
        &relay_channel,
        &cpa_manager,
    )
    .await
    {
        tracing::error!(
            name: "worker.observation",
            target: crate::application::observation::TARGET,
            observation = "runtime_failure",
            stage = "sync.cpa_binary.initial",
            worker_incarnation_id = config.worker_incarnation_id.as_str(),
            error_code = error.error_code(),
            error = %error,
            "Initial CPA binary install failed; continuing Worker startup while CpaBinaryControl retries"
        );
    }
    tasks.watch(
        "sync.runtime_policy",
        crate::infrastructure::worker_runtime_policy_control::start_control_loop(
            config.clone(),
            relay_channel.clone(),
        ),
    );
    tasks.watch(
        "sync.upstream_error_rules",
        crate::infrastructure::upstream_error_rules_control::start_control_loop(
            config.clone(),
            relay_channel.clone(),
        ),
    );
    tasks
        .supervise(async {
            crate::infrastructure::fingerprint_control::install_initial_bundle(
                &config,
                &relay_channel,
            )
            .await?;
            crate::infrastructure::protocol_schema_control::install_initial_bundle(
                &config,
                &relay_channel,
            )
            .await?;
            crate::domain::protocol_schema::ensure_active_bundle_set_consistency()
        })
        .await?;
    tasks.watch(
        "sync.fingerprint",
        crate::infrastructure::fingerprint_control::start_control_loop(
            config.clone(),
            relay_channel.clone(),
        ),
    );
    tasks.watch(
        "sync.protocol_schema",
        crate::infrastructure::protocol_schema_control::start_control_loop(
            config.clone(),
            relay_channel.clone(),
        ),
    );
    tasks
        .supervise(crate::infrastructure::moderation_config::install_initial(
            &config,
            &relay_channel,
        ))
        .await?;
    tasks.watch(
        "sync.moderation",
        crate::infrastructure::moderation_config::start_control_loop(
            config.clone(),
            relay_channel.clone(),
        ),
    );
    tasks.watch(
        "sync.telemetry",
        crate::infrastructure::telemetry::control::start(config.clone(), relay_channel.clone()),
    );
    tasks.watch(
        "sync.cpa_binary",
        crate::infrastructure::cpa_binary_control::start_control_loop(
            config.clone(),
            relay_channel.clone(),
            cpa_manager.clone(),
        ),
    );
    tasks.watch(
        "sync.cpa_config",
        crate::infrastructure::cpa_config_control::start_control_loop(
            config.clone(),
            relay_channel.clone(),
            cpa_manager,
        ),
    );
    tasks.watch(
        "sync.registry",
        tokio::spawn(async move {
            attested_worker_registry_loop(
                config,
                relay_channel,
                observation,
                partner_credentials,
                tee_profile,
            )
            .await;
        }),
    );
    Ok(())
}

async fn attested_worker_registry_loop(
    config: AttestedWorkerConfig,
    relay_channel: Channel,
    initial_observation: EgressObservation,
    partner_credentials: SharedPartnerCredentialRepository,
    tee_profile: TeeProfile,
) {
    let mut registered = true;
    let mut observation = Some(initial_observation);
    let mut pending_observation = false;
    let mut last_observation_attempt = Instant::now();
    loop {
        let runtime_policy = crate::domain::worker_runtime_policy::current()
            .expect("Worker runtime policy must remain available during registry synchronization");
        if last_observation_attempt.elapsed()
            >= Duration::from_millis(
                runtime_policy
                    .document
                    .registry
                    .egress_observation_interval_ms,
            )
        {
            last_observation_attempt = Instant::now();
            let mut egress_activity = crate::application::observation::Activity::new("sync.egress");
            let egress_result =
                crate::infrastructure::egress::observe_direct(&config, &relay_channel).await;
            egress_activity.finish(if egress_result.is_ok() {
                primerouter_core::observation::ObservationOutcome::Success
            } else {
                primerouter_core::observation::ObservationOutcome::Error
            });
            match egress_result {
                Ok(value) => {
                    observation = Some(value);
                    pending_observation = true;
                }
                Err(error) => tracing::warn!(%error, "worker egress observation failed"),
            }
        }
        let verified = observation
            .as_ref()
            .expect("verified observation is present");
        let mut sync = crate::application::observation::Activity::new("sync.registry");
        let result = if registered {
            heartbeat_attested_worker(
                &config,
                &relay_channel,
                pending_observation.then_some(verified),
                partner_credentials.len(),
            )
            .await
        } else {
            register_attested_worker(&config, &relay_channel, verified, &tee_profile).await
        };
        sync.finish(if result.is_ok() {
            primerouter_core::observation::ObservationOutcome::Success
        } else {
            primerouter_core::observation::ObservationOutcome::Error
        });
        match result {
            Ok(()) => {
                registered = true;
                pending_observation = false;
            }
            Err(_) => {
                registered = false;
            }
        }
        sleep(Duration::from_millis(
            runtime_policy.document.registry.heartbeat_interval_ms,
        ))
        .await;
    }
}

async fn register_attested_worker(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    observation: &EgressObservation,
    tee_profile: &TeeProfile,
) -> Result<(), AttestedWorkerCoordinatorError> {
    let mut client = coordinator_client(relay_channel);
    let challenge = client
        .get_worker_registration_config(coordinator_request(
            config,
            WorkerRegistrationConfigRequest {
                worker_incarnation_id: config.worker_incarnation_id.clone(),
            },
        )?)
        .await
        .map_err(|source| AttestedWorkerCoordinatorError::Request {
            method: "GetWorkerRegistrationConfig",
            source,
        })?
        .into_inner();
    let cpa = crate::infrastructure::cpa::runtime_snapshot();
    let active_cpa = cpa.active_release.unwrap_or_default();
    let request = AttestedWorkerRegistrationRequest {
        tee_profile: tee_profile.as_wire_name().to_string(),
        attested_worker_version: config.attested_worker_version.clone(),
        worker_incarnation_id: config.worker_incarnation_id.clone(),
        observed_exit_ip: observation.ip.clone(),
        observed_exit_country: observation.country_code.clone(),
        observed_exit_region: observation.region.clone(),
        observed_exit_timezone: observation.timezone.clone(),
        egress_verified_at_unix_millis: observation.verified_at_unix_millis,
        tee_release_id: challenge.tee_release_id,
        cpa_binary_sha256: active_cpa.binary_sha256,
        cpa_git_commit: active_cpa.git_commit,
        cpa_version: active_cpa.version,
        cpa_config_revision: cpa.config_revision,
        cpa_loaded_credential_count: cpa.loaded_credential_count,
    };
    client
        .register_attested_worker(coordinator_request(config, request)?)
        .await
        .map(|_| ())
        .map_err(|source| AttestedWorkerCoordinatorError::Request {
            method: "RegisterAttestedWorker",
            source,
        })
}

async fn heartbeat_attested_worker(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    observation: Option<&EgressObservation>,
    partner_credential_count: usize,
) -> Result<(), AttestedWorkerCoordinatorError> {
    let observed_exit_ip = observation
        .map(|value| value.ip.clone())
        .unwrap_or_default();
    let observed_exit_country = observation
        .map(|value| value.country_code.clone())
        .unwrap_or_default();
    let observed_exit_region = observation
        .map(|value| value.region.clone())
        .unwrap_or_default();
    let observed_exit_timezone = observation
        .map(|value| value.timezone.clone())
        .unwrap_or_default();
    let egress_verified_at_unix_millis = observation
        .map(|value| value.verified_at_unix_millis)
        .unwrap_or_default();
    let cpa = crate::infrastructure::cpa::runtime_snapshot();
    let active_cpa = cpa.active_release.unwrap_or_default();
    let mut client = coordinator_client(relay_channel);
    client
        .heartbeat_attested_worker(coordinator_request(
            config,
            AttestedWorkerHeartbeatRequest {
                worker_incarnation_id: config.worker_incarnation_id.clone(),
                observed_exit_ip,
                observed_exit_country,
                observed_exit_region,
                observed_exit_timezone,
                egress_verified_at_unix_millis,
                partner_credential_count: partner_credential_count.try_into().unwrap_or(u32::MAX),
                cpa_binary_sha256: active_cpa.binary_sha256,
                cpa_git_commit: active_cpa.git_commit,
                cpa_version: active_cpa.version,
                cpa_config_revision: cpa.config_revision,
                cpa_loaded_credential_count: cpa.loaded_credential_count,
            },
        )?)
        .await
        .map(|_| ())
        .map_err(|source| AttestedWorkerCoordinatorError::Request {
            method: "HeartbeatAttestedWorker",
            source,
        })
}
