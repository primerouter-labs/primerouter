use crate::application::config::AttestedWorkerConfig;
use crate::domain::error::{
    AttestedWorkerApiStatus, AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::fingerprint_bundle::{
    self, ActiveFingerprintBundle, WORKER_FINGERPRINT_CAPABILITIES,
};
use futures_util::StreamExt;
use primerouter_error_contract::ErrorCause;
use primerouter_error_contract::ErrorContract;
use primerouter_proto::attested_worker_coordinator::{
    FingerprintBundleRequest, FingerprintBundleSnapshot, FingerprintWorkerAck,
    FingerprintWorkerEvent, FingerprintWorkerHeartbeat, FingerprintWorkerHello,
    FingerprintWorkerNack, fingerprint_relay_command, fingerprint_worker_event,
};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{interval, sleep};
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::Channel;

use super::coordinator::{coordinator_client, coordinator_request};

pub(crate) async fn install_initial_bundle(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
) -> AttestedWorkerResult<()> {
    crate::application::observation::observe("sync.fingerprint.initial", async {
        let mut client = coordinator_client(relay_channel);
        let response = client
            .get_fingerprint_bundle(
                coordinator_request(
                    config,
                    FingerprintBundleRequest {
                        worker_incarnation_id: config.worker_incarnation_id.clone(),
                        current_revision: 0,
                        capabilities: capabilities(),
                    },
                )
                .map_err(|error| initial_bundle_error(ErrorCause::source(error)))?,
            )
            .await
            .map_err(|error| initial_bundle_error(ErrorCause::source(error)))?;
        let bundle = compile_snapshot(response.into_inner(), config, relay_channel).await?;
        fingerprint_bundle::install_initial(bundle)?;
        Ok(())
    })
    .await
}

pub(crate) fn start_control_loop(
    config: AttestedWorkerConfig,
    relay_channel: Channel,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let result = crate::application::observation::observe(
                "sync.fingerprint",
                run_control_session(&config, &relay_channel),
            )
            .await;
            let delay = crate::domain::worker_runtime_policy::current()
                .map(|policy| policy.document.control.reconnect_delay_ms)
                .unwrap_or(5_000);
            tracing::warn!(name: "worker.observation", target: crate::application::observation::TARGET,
                observation = "control_connection", stage = "sync.fingerprint", state = "disconnected",
                worker_incarnation_id = config.worker_incarnation_id.as_str(),
                error_code = result.as_ref().err().map(|error| error.error_code()),
                reconnect_delay_ms = delay, "Control stream ended; existing reconnect delay begins");
            sleep(Duration::from_millis(delay)).await;
        }
    })
}

async fn run_control_session(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
) -> AttestedWorkerResult<()> {
    let mut client = coordinator_client(relay_channel);
    let (sender, receiver) = mpsc::channel(8);
    let active = fingerprint_bundle::current()?;
    sender
        .send(FingerprintWorkerEvent {
            worker_incarnation_id: config.worker_incarnation_id.clone(),
            event: Some(fingerprint_worker_event::Event::Hello(
                FingerprintWorkerHello {
                    revision: active.revision,
                    payload_sha256: active.payload_sha256.clone(),
                    capabilities: capabilities(),
                },
            )),
        })
        .await
        .map_err(|error| control_send_error(ErrorCause::source(error)))?;
    let response = client
        .fingerprint_control(
            coordinator_request(config, ReceiverStream::new(receiver))
                .map_err(|error| control_open_error(ErrorCause::source(error)))?,
        )
        .await
        .map_err(|error| control_open_error(ErrorCause::source(error)))?;
    tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
        observation = "control_connection", stage = "sync.fingerprint", state = "connected",
        worker_incarnation_id = config.worker_incarnation_id.as_str(), "Relay control stream connected");
    let mut commands = response.into_inner();
    let heartbeat_ms = crate::domain::worker_runtime_policy::current()?
        .document
        .control
        .heartbeat_interval_ms;
    let mut heartbeat = interval(Duration::from_millis(heartbeat_ms));
    heartbeat.tick().await;
    let mut pending_ack: Option<(u64, String)> = None;
    let mut activation = super::upstream_bundle_activation::subscribe();

    loop {
        tokio::select! {
            command = commands.next() => {
                let command = command.ok_or_else(|| control_open_error(ErrorCause::message("Relay closed the fingerprint control stream")))?
                    .map_err(|error| control_open_error(ErrorCause::source(error)))?;
                let snapshot = match command.command {
                    Some(fingerprint_relay_command::Command::Snapshot(snapshot)) => snapshot,
                    Some(fingerprint_relay_command::Command::Heartbeat(_)) | None => return Err(runtime_error(
                        AttestedWorkerRuntimeStatus::FingerprintControlCommandInvalid,ErrorCause::message("Relay sent an unsupported fingerprint control command"),
                    )),
                };
                let revision = snapshot.revision;
                let payload_sha256 = snapshot.payload_sha256.clone();
                let applying = apply_snapshot(snapshot, config, relay_channel);
                tokio::pin!(applying);
                let applied = loop {
                    tokio::select! {
                        result = &mut applying => break result,
                        _ = heartbeat.tick() => {
                            send_heartbeat(config, &sender).await?;
                            heartbeat = runtime_heartbeat_interval()?;
                            heartbeat.tick().await;
                        }
                    }
                };
                match applied {
                    Ok(true) => {
                        pending_ack = None;
                        sender.send(FingerprintWorkerEvent {
                            worker_incarnation_id: config.worker_incarnation_id.clone(),
                            event: Some(fingerprint_worker_event::Event::Ack(FingerprintWorkerAck {
                                revision,
                                payload_sha256,
                            })),
                        }).await.map_err(|error| control_send_error(ErrorCause::source(error)))?;
                    }
                    Ok(false) => pending_ack = Some((revision, payload_sha256)),
                    Err(error) if matches!(error.status(), AttestedWorkerApiStatus::Runtime(AttestedWorkerRuntimeStatus::FingerprintControlStreamOpenFailed)) => {
                        // Reconnecting reselects the Relay's current composition after a temporary download failure.
                        return Err(error);
                    }
                    Err(error) => {
                        sender.send(FingerprintWorkerEvent {
                            worker_incarnation_id: config.worker_incarnation_id.clone(),
                            event: Some(fingerprint_worker_event::Event::Nack(FingerprintWorkerNack {
                                revision,
                                payload_sha256,
                                failure_json: serde_json::to_string(&error.failure_record()).map_err(|error| control_send_error(ErrorCause::source(error)))?,
                            })),
                        }).await.map_err(|error| control_send_error(ErrorCause::source(error)))?;
                    }
                }
            }
            _ = heartbeat.tick() => {
                send_heartbeat(config, &sender).await?;
                heartbeat = runtime_heartbeat_interval()?;
                heartbeat.tick().await;
            }
            _ = activation.changed(), if pending_ack.is_some() => {
                let active = fingerprint_bundle::current()?;
                if pending_ack.as_ref().is_some_and(|(revision, hash)| *revision == active.revision && hash == &active.payload_sha256) {
                    let (revision, payload_sha256) = pending_ack.take().expect("matching pending acknowledgement");
                    sender.send(FingerprintWorkerEvent {
                        worker_incarnation_id: config.worker_incarnation_id.clone(),
                        event: Some(fingerprint_worker_event::Event::Ack(FingerprintWorkerAck {
                            revision,
                            payload_sha256,
                        })),
                    }).await.map_err(|error| control_send_error(ErrorCause::source(error)))?;
                }
            }
        }
    }
}

async fn send_heartbeat(
    config: &AttestedWorkerConfig,
    sender: &mpsc::Sender<FingerprintWorkerEvent>,
) -> AttestedWorkerResult<()> {
    let active = fingerprint_bundle::current()?;
    sender
        .send(FingerprintWorkerEvent {
            worker_incarnation_id: config.worker_incarnation_id.clone(),
            event: Some(fingerprint_worker_event::Event::Heartbeat(
                FingerprintWorkerHeartbeat {
                    revision: active.revision,
                    payload_sha256: active.payload_sha256.clone(),
                },
            )),
        })
        .await
        .map_err(|error| control_send_error(ErrorCause::source(error)))
}

fn runtime_heartbeat_interval() -> AttestedWorkerResult<tokio::time::Interval> {
    let heartbeat_ms = crate::domain::worker_runtime_policy::current()?
        .document
        .control
        .heartbeat_interval_ms;
    Ok(interval(Duration::from_millis(heartbeat_ms)))
}

async fn apply_snapshot(
    snapshot: FingerprintBundleSnapshot,
    config: &AttestedWorkerConfig,
    channel: &Channel,
) -> AttestedWorkerResult<bool> {
    let observed_revision = snapshot.revision;
    let observed_digest = snapshot.payload_sha256.clone();
    let result: AttestedWorkerResult<bool> =
        crate::application::observation::observe("sync.fingerprint.apply", async {
            let bundle = compile_snapshot(snapshot, config, channel).await?;
            let activated = fingerprint_bundle::activate(bundle)?;
            if activated {
                super::upstream_bundle_activation::notify_activated();
            }
            Ok(activated)
        })
        .await;
    let active = fingerprint_bundle::current().ok();
    tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
        observation = "configuration", stage = "sync.fingerprint.apply",
        state = if result.is_ok() { "accepted" } else { "rejected" },
        result = if result.is_ok() { "success" } else { "error" },
        config_revision = observed_revision, config_sha256 = observed_digest.as_str(),
        active_revision = active.as_ref().map(|value| value.revision),
        active_sha256 = active.as_ref().map(|value| value.payload_sha256.as_str()),
        error_code = result.as_ref().err().map(|error| error.error_code()),
        "Configuration update result and remaining active snapshot");
    result
}

async fn compile_snapshot(
    snapshot: FingerprintBundleSnapshot,
    config: &AttestedWorkerConfig,
    channel: &Channel,
) -> AttestedWorkerResult<ActiveFingerprintBundle> {
    if let Some(bundle) = crate::domain::upstream_bundle_set::selected_fingerprint(
        snapshot.revision,
        &snapshot.payload_sha256,
    )? {
        return Ok((*bundle).clone());
    }
    let mut bundle = ActiveFingerprintBundle::compile(
        snapshot.schema_version,
        snapshot.revision,
        &snapshot.payload_json,
        &snapshot.payload_sha256,
        &snapshot.required_capabilities,
    )?;
    crate::application::observation::configuration_size("fingerprint", snapshot.payload_json.len());
    super::compatibility_artifacts::obtain(&mut bundle, config, channel).await?;
    let span = tracing::Span::current();
    tokio::task::spawn_blocking(move || {
        span.in_scope(|| {
            super::compatibility::prepare_bundle(&bundle)?;
            Ok(bundle)
        })
    })
    .await
    .map_err(|error| {
        runtime_error(
            AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
            ErrorCause::source(error),
        )
    })?
}

fn capabilities() -> Vec<String> {
    WORKER_FINGERPRINT_CAPABILITIES
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn initial_bundle_error(error: ErrorCause) -> AttestedWorkerError {
    runtime_error(
        AttestedWorkerRuntimeStatus::FingerprintInitialBundleUnavailable,
        ErrorCause::source(error),
    )
}

fn control_open_error(error: ErrorCause) -> AttestedWorkerError {
    runtime_error(
        AttestedWorkerRuntimeStatus::FingerprintControlStreamOpenFailed,
        ErrorCause::source(error),
    )
}

fn control_send_error(error: ErrorCause) -> AttestedWorkerError {
    runtime_error(
        AttestedWorkerRuntimeStatus::FingerprintControlEventSendFailed,
        ErrorCause::source(error),
    )
}

fn runtime_error(status: AttestedWorkerRuntimeStatus, error: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(status, "synchronize Relay fingerprint bundle", error)
}
