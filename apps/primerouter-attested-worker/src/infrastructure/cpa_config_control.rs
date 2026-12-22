//! Relay gRPC control loop for CPA business YAML configs (`GetCpaConfig` / `CpaConfigControl`).

use crate::application::config::AttestedWorkerConfig;
use crate::application::observation;
use crate::domain::error::{AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus};
use crate::infrastructure::coordinator::{coordinator_client, coordinator_request};
use crate::infrastructure::cpa::CpaSidecarManager;
use futures_util::StreamExt;
use primerouter_error_contract::ErrorCause;
use primerouter_error_contract::ErrorContract;
use primerouter_proto::attested_worker_coordinator::{
    CpaConfigRequest, CpaConfigSnapshot, CpaConfigWorkerAck, CpaConfigWorkerEvent,
    CpaConfigWorkerHeartbeat, CpaConfigWorkerHello, CpaConfigWorkerNack, cpa_config_relay_command,
    cpa_config_worker_event,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{interval, sleep};
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::Channel;

pub(crate) async fn install_initial(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    cpa_manager: &Arc<CpaSidecarManager>,
) -> AttestedWorkerResult<()> {
    observation::observe("sync.cpa_config.initial", async {
        let mut client = coordinator_client(relay_channel);
        let current = cpa_manager.runtime_snapshot().config_revision;
        let response = match client
            .get_cpa_config(
                coordinator_request(
                    config,
                    CpaConfigRequest {
                        worker_incarnation_id: config.worker_incarnation_id.clone(),
                        current_revision: current,
                    },
                )
                .map_err(|error| control_error("authenticate initial CPA config", ErrorCause::source(error)))?,
            )
            .await
        {
            Ok(resp) => resp.into_inner(),
            Err(status) if status.code() == tonic::Code::NotFound => {
                tracing::info!(
                    name: "worker.observation",
                    target: observation::TARGET,
                    observation = "control_connection",
                    stage = "sync.cpa_config.initial",
                    state = "absent",
                    "Relay has no active CPA config yet; waiting on CpaConfigControl"
                );
                return Ok(());
            }
            Err(error) => {
                return Err(control_error("fetch initial CPA config", ErrorCause::source(error)));
            }
        };
        if response.revision == 0 && response.yaml_content.trim().is_empty() {
            return Ok(());
        }
        apply_snapshot(response, cpa_manager).await.map(|_| ())
    })
    .await
}

pub(crate) fn start_control_loop(
    config: AttestedWorkerConfig,
    relay_channel: Channel,
    cpa_manager: Arc<CpaSidecarManager>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let result = observation::observe(
                "sync.cpa_config",
                run_control_session(&config, &relay_channel, &cpa_manager),
            )
            .await;
            let delay = crate::domain::worker_runtime_policy::current()
                .map(|policy| policy.document.control.reconnect_delay_ms)
                .unwrap_or(5_000);
            tracing::warn!(
                name: "worker.observation",
                target: observation::TARGET,
                observation = "control_connection",
                stage = "sync.cpa_config",
                state = "disconnected",
                worker_incarnation_id = config.worker_incarnation_id.as_str(),
                error_code = result.as_ref().err().map(|error| error.error_code()),
                reconnect_delay_ms = delay,
                "CPA config control stream ended; reconnect delay begins"
            );
            sleep(Duration::from_millis(delay)).await;
        }
    })
}

async fn run_control_session(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
    cpa_manager: &Arc<CpaSidecarManager>,
) -> AttestedWorkerResult<()> {
    let mut client = coordinator_client(relay_channel);
    let (sender, receiver) = mpsc::channel(8);
    let snap = cpa_manager.runtime_snapshot();
    sender
        .send(CpaConfigWorkerEvent {
            worker_incarnation_id: config.worker_incarnation_id.clone(),
            event: Some(cpa_config_worker_event::Event::Hello(CpaConfigWorkerHello {
                revision: snap.config_revision,
                yaml_sha256: snap.config_sha256,
            })),
        })
        .await
        .map_err(|error| control_error("send CPA config hello", ErrorCause::source(error)))?;

    let response = client
        .cpa_config_control(
            coordinator_request(config, ReceiverStream::new(receiver))
                .map_err(|error| control_error("open CPA config control stream", ErrorCause::source(error)))?,
        )
        .await
        .map_err(|error| control_error("open CPA config control stream", ErrorCause::source(error)))?;

    tracing::info!(
        name: "worker.observation",
        target: observation::TARGET,
        observation = "control_connection",
        stage = "sync.cpa_config",
        state = "connected",
        worker_incarnation_id = config.worker_incarnation_id.as_str(),
        "CPA config control stream connected"
    );

    let mut commands = response.into_inner();
    let mut heartbeat = runtime_heartbeat_interval()?;
    heartbeat.tick().await;

    loop {
        tokio::select! {
            command = commands.next() => {
                let command = command
                    .ok_or_else(|| control_error("read CPA config control stream", ErrorCause::message("Relay closed CPA config control stream")))?
                    .map_err(|error| control_error("read CPA config control stream", ErrorCause::source(error)))?;
                match command.command {
                    Some(cpa_config_relay_command::Command::Snapshot(snapshot)) => {
                        let revision = snapshot.revision;
                        let incoming_sha256 = snapshot.yaml_sha256.clone();
                        match apply_snapshot(snapshot, cpa_manager).await {
                            Ok(source_sha256) => {
                                sender.send(CpaConfigWorkerEvent {
                                    worker_incarnation_id: config.worker_incarnation_id.clone(),
                                    event: Some(cpa_config_worker_event::Event::Ack(CpaConfigWorkerAck {
                                        revision,
                                        yaml_sha256: source_sha256,
                                    })),
                                }).await.map_err(|e| control_error("send CPA config Ack", ErrorCause::source(e)))?;
                            }
                            Err(error) => {
                                tracing::error!(
                                    name: "worker.observation",
                                    target: observation::TARGET,
                                    observation = "runtime_failure",
                                    stage = "sync.cpa_config",
                                    worker_incarnation_id = config.worker_incarnation_id.as_str(),
                                    revision,
                                    yaml_sha256 = incoming_sha256.as_str(),
                                    error_code = error.error_code(),
                                    error = %error,
                                    "CPA config snapshot apply failed; sending Nack to Relay"
                                );
                                let failure_json = serde_json::to_string(&error.failure_record())
                                    .map_err(|e| control_error("serialize CPA config Nack", ErrorCause::source(e)))?;
                                sender.send(CpaConfigWorkerEvent {
                                    worker_incarnation_id: config.worker_incarnation_id.clone(),
                                    event: Some(cpa_config_worker_event::Event::Nack(CpaConfigWorkerNack {
                                        revision,
                                        yaml_sha256: incoming_sha256,
                                        failure_json,
                                    })),
                                }).await.map_err(|e| control_error("send CPA config Nack", ErrorCause::source(e)))?;
                            }
                        }
                    }
                    Some(cpa_config_relay_command::Command::Heartbeat(_)) => {}
                    None => {
                        return Err(control_error(
                            "read CPA config control command",
                            ErrorCause::message("Relay sent empty CPA config command"),
                        ));
                    }
                }
            }
            _ = heartbeat.tick() => {
                send_heartbeat(config, &sender, cpa_manager).await?;
                heartbeat = runtime_heartbeat_interval()?;
                heartbeat.tick().await;
            }
        }
    }
}

async fn apply_snapshot(
    snapshot: CpaConfigSnapshot,
    cpa_manager: &Arc<CpaSidecarManager>,
) -> AttestedWorkerResult<String> {
    if !snapshot.yaml_sha256.trim().is_empty() {
        let actual = crate::domain::cpa::sha256_hex_bytes(snapshot.yaml_content.as_bytes());
        if actual != snapshot.yaml_sha256.to_ascii_lowercase() {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::WorkerRuntimePolicyHashMismatch,
                "verify CPA config YAML sha256",
                format!(
                    "CPA config sha256 mismatch: expected {}, got {actual}",
                    snapshot.yaml_sha256
                ),
            ));
        }
    }
    cpa_manager
        .apply_config_revision(snapshot.revision, &snapshot.yaml_content)
        .await
}

async fn send_heartbeat(
    config: &AttestedWorkerConfig,
    sender: &mpsc::Sender<CpaConfigWorkerEvent>,
    cpa_manager: &Arc<CpaSidecarManager>,
) -> AttestedWorkerResult<()> {
    let snap = cpa_manager.runtime_snapshot();
    sender
        .send(CpaConfigWorkerEvent {
            worker_incarnation_id: config.worker_incarnation_id.clone(),
            event: Some(cpa_config_worker_event::Event::Heartbeat(
                CpaConfigWorkerHeartbeat {
                    revision: snap.config_revision,
                    yaml_sha256: snap.config_sha256,
                },
            )),
        })
        .await
        .map_err(|error| control_error("send CPA config heartbeat", ErrorCause::source(error)))
}

fn runtime_heartbeat_interval() -> AttestedWorkerResult<tokio::time::Interval> {
    let heartbeat_ms = crate::domain::worker_runtime_policy::current()?
        .document
        .control
        .heartbeat_interval_ms;
    Ok(interval(Duration::from_millis(heartbeat_ms)))
}

fn control_error(operation: &'static str, error: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(
        AttestedWorkerRuntimeStatus::WorkerRuntimePolicyControlUnavailable,
        operation,
        error,
    )
}
