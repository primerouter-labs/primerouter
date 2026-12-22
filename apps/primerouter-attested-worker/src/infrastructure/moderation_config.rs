use crate::application::config::AttestedWorkerConfig;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use futures_util::StreamExt;
use primerouter_error_contract::ErrorCause;
use primerouter_error_contract::ErrorContract;
use primerouter_proto::attested_worker_coordinator::{
    ModerationConfigRequest, ModerationConfigSnapshot, ModerationConfigWorkerAck,
    ModerationConfigWorkerEvent, ModerationConfigWorkerHeartbeat, ModerationConfigWorkerHello,
    ModerationConfigWorkerNack, moderation_config_relay_command, moderation_config_worker_event,
};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{interval, sleep};
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::Channel;

use super::coordinator::{coordinator_client, coordinator_request};

pub(crate) async fn install_initial(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
) -> AttestedWorkerResult<()> {
    crate::application::observation::observe("sync.moderation.initial", async {
        let snapshot = coordinator_client(relay_channel)
            .get_moderation_config(
                coordinator_request(
                    config,
                    ModerationConfigRequest {
                        worker_incarnation_id: config.worker_incarnation_id.clone(),
                        current_version: 0,
                    },
                )
                .map_err(|error| control_error(ErrorCause::source(error)))?,
            )
            .await
            .map_err(|error| control_error(ErrorCause::source(error)))?
            .into_inner();
        install_snapshot(snapshot)?;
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
                "sync.moderation",
                run_control_session(&config, &relay_channel),
            )
            .await;
            let delay = crate::domain::worker_runtime_policy::current()
                .expect("Worker runtime policy must remain available")
                .document
                .control
                .reconnect_delay_ms;
            tracing::warn!(name: "worker.observation", target: crate::application::observation::TARGET,
                observation = "control_connection", stage = "sync.moderation", state = "disconnected",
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
    let active = crate::domain::moderation_config::current()?;
    sender
        .send(worker_event(
            config,
            moderation_config_worker_event::Event::Hello(ModerationConfigWorkerHello {
                version: active.version,
                config_sha256: active.config_sha256.clone(),
            }),
        ))
        .await
        .map_err(|error| control_error(ErrorCause::source(error)))?;
    let response = client
        .moderation_config_control(
            coordinator_request(config, ReceiverStream::new(receiver))
                .map_err(|error| control_error(ErrorCause::source(error)))?,
        )
        .await
        .map_err(|error| control_error(ErrorCause::source(error)))?;
    tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
        observation = "control_connection", stage = "sync.moderation", state = "connected",
        worker_incarnation_id = config.worker_incarnation_id.as_str(), "Relay control stream connected");
    let mut commands = response.into_inner();
    let heartbeat_ms = crate::domain::worker_runtime_policy::current()?
        .document
        .control
        .heartbeat_interval_ms;
    let mut heartbeat = interval(Duration::from_millis(heartbeat_ms));
    heartbeat.tick().await;

    loop {
        tokio::select! {
            command = commands.next() => {
                let command = command
                    .ok_or_else(|| control_error(ErrorCause::message("Relay closed the moderation config control stream")))?
                    .map_err(|error| control_error(ErrorCause::source(error)))?;
                let snapshot = match command.command {
                    Some(moderation_config_relay_command::Command::Snapshot(snapshot)) => snapshot,
                    None => return Err(control_error(ErrorCause::message("Relay moderation config command is empty"))),
                };
                let version = snapshot.version;
                let config_sha256 = snapshot.config_sha256.clone();
                match apply_snapshot(snapshot) {
                    Ok(()) => {
                        sender.send(worker_event(
                            config,
                            moderation_config_worker_event::Event::Ack(ModerationConfigWorkerAck {
                                version,
                                config_sha256,
                            }),
                        )).await.map_err(|error| control_error(ErrorCause::source(error)))?;
                    }
                    Err(error) => {
                        sender.send(worker_event(
                            config,
                            moderation_config_worker_event::Event::Nack(ModerationConfigWorkerNack {
                                version,
                                config_sha256,
                                failure_json: serde_json::to_string(&error.failure_record()).map_err(|error| control_error(ErrorCause::source(error)))?,
                            }),
                        )).await.map_err(|error| control_error(ErrorCause::source(error)))?;
                    }
                }
            }
            _ = heartbeat.tick() => {
                let active = crate::domain::moderation_config::current()?;
                sender.send(worker_event(
                    config,
                    moderation_config_worker_event::Event::Heartbeat(ModerationConfigWorkerHeartbeat {
                        version: active.version,
                        config_sha256: active.config_sha256.clone(),
                    }),
                )).await.map_err(|error| control_error(ErrorCause::source(error)))?;
                heartbeat = runtime_heartbeat_interval()?;
                heartbeat.tick().await;
            }
        }
    }
}

fn runtime_heartbeat_interval() -> AttestedWorkerResult<tokio::time::Interval> {
    let heartbeat_ms = crate::domain::worker_runtime_policy::current()?
        .document
        .control
        .heartbeat_interval_ms;
    Ok(interval(Duration::from_millis(heartbeat_ms)))
}

fn worker_event(
    config: &AttestedWorkerConfig,
    event: moderation_config_worker_event::Event,
) -> ModerationConfigWorkerEvent {
    ModerationConfigWorkerEvent {
        worker_incarnation_id: config.worker_incarnation_id.clone(),
        event: Some(event),
    }
}

fn apply_snapshot(snapshot: ModerationConfigSnapshot) -> AttestedWorkerResult<()> {
    let observed_revision = snapshot.version;
    let observed_digest = snapshot.config_sha256.clone();
    let result = crate::application::observation::observe_sync("sync.moderation.apply", || {
        let active = crate::domain::moderation_config::current()?;
        if snapshot.version == active.version && snapshot.config_sha256 == active.config_sha256 {
            return Ok(());
        }
        install_snapshot(snapshot)
    });
    let active = crate::domain::moderation_config::current().ok();
    tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
        observation = "configuration", stage = "sync.moderation.apply",
        state = if result.is_ok() { "accepted" } else { "rejected" },
        result = if result.is_ok() { "success" } else { "error" },
        config_revision = observed_revision, config_sha256 = observed_digest.as_str(),
        active_revision = active.as_ref().map(|value| value.version),
        active_sha256 = active.as_ref().map(|value| value.config_sha256.as_str()),
        error_code = result.as_ref().err().map(|error| error.error_code()),
        "Configuration update result and remaining active snapshot");
    result
}

fn install_snapshot(snapshot: ModerationConfigSnapshot) -> AttestedWorkerResult<()> {
    crate::domain::moderation_config::install(&snapshot.config_json, &snapshot.config_sha256)
}

fn control_error(error: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(
        AttestedWorkerRuntimeStatus::ModerationConfigUnavailable,
        "synchronize Relay moderation config",
        error,
    )
}
