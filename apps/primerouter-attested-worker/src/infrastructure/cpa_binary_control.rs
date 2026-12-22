//! Relay gRPC control loop for CPA sidecar binary releases (`GetCpaBinaryRelease` / `CpaBinaryControl`).

use crate::application::config::AttestedWorkerConfig;
use crate::application::observation;
use crate::domain::cpa::CpaAttestationMetadata;
use crate::domain::error::{AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus};
use crate::infrastructure::coordinator::{coordinator_client, coordinator_request};
use crate::infrastructure::cpa::CpaSidecarManager;
use futures_util::StreamExt;
use primerouter_error_contract::ErrorCause;
use primerouter_error_contract::ErrorContract;
use primerouter_proto::attested_worker_coordinator::{
    CpaBinaryArtifact, CpaBinaryReleaseRequest, CpaBinaryWorkerAck, CpaBinaryWorkerEvent,
    CpaBinaryWorkerHeartbeat, CpaBinaryWorkerHello, CpaBinaryWorkerNack, cpa_binary_relay_command,
    cpa_binary_worker_event,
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
    observation::observe("sync.cpa_binary.initial", async {
        let mut client = coordinator_client(relay_channel);
        let current_sha = cpa_manager
            .active_release()
            .map(|r| r.binary_sha256)
            .unwrap_or_default();
        let response = match client
            .get_cpa_binary_release(
                coordinator_request(
                    config,
                    CpaBinaryReleaseRequest {
                        worker_incarnation_id: config.worker_incarnation_id.clone(),
                        current_binary_sha256: current_sha,
                        release_id: String::new(),
                    },
                )
                .map_err(|error| control_error("authenticate initial CPA binary release", ErrorCause::source(error)))?,
            )
            .await
        {
            Ok(resp) => resp.into_inner(),
            Err(status) if status.code() == tonic::Code::NotFound => {
                tracing::info!(
                    name: "worker.observation",
                    target: observation::TARGET,
                    observation = "control_connection",
                    stage = "sync.cpa_binary.initial",
                    state = "absent",
                    "Relay has no active CPA binary release yet; waiting on CpaBinaryControl"
                );
                return Ok(());
            }
            Err(error) => {
                return Err(control_error(
                    "fetch initial CPA binary release",
                    ErrorCause::source(error),
                ));
            }
        };
        if response.release_id.trim().is_empty() || response.zstd_bytes.is_empty() {
            tracing::info!(
                name: "worker.observation",
                target: observation::TARGET,
                observation = "control_connection",
                stage = "sync.cpa_binary.initial",
                state = "empty",
                "Relay returned empty initial CPA binary release; waiting on CpaBinaryControl"
            );
            return Ok(());
        }
        apply_artifact(response, cpa_manager).await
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
                "sync.cpa_binary",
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
                stage = "sync.cpa_binary",
                state = "disconnected",
                worker_incarnation_id = config.worker_incarnation_id.as_str(),
                error_code = result.as_ref().err().map(|error| error.error_code()),
                reconnect_delay_ms = delay,
                "CPA binary control stream ended; reconnect delay begins"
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
    let active = cpa_manager.active_release().unwrap_or_default();
    sender
        .send(CpaBinaryWorkerEvent {
            worker_incarnation_id: config.worker_incarnation_id.clone(),
            event: Some(cpa_binary_worker_event::Event::Hello(CpaBinaryWorkerHello {
                release_id: active.release_id,
                version: active.version,
                git_commit: active.git_commit,
                binary_sha256: active.binary_sha256,
            })),
        })
        .await
        .map_err(|error| control_error("send CPA binary control hello", ErrorCause::source(error)))?;

    let response = client
        .cpa_binary_control(
            coordinator_request(config, ReceiverStream::new(receiver))
                .map_err(|error| control_error("open CPA binary control stream", ErrorCause::source(error)))?,
        )
        .await
        .map_err(|error| control_error("open CPA binary control stream", ErrorCause::source(error)))?;

    tracing::info!(
        name: "worker.observation",
        target: observation::TARGET,
        observation = "control_connection",
        stage = "sync.cpa_binary",
        state = "connected",
        worker_incarnation_id = config.worker_incarnation_id.as_str(),
        "CPA binary control stream connected"
    );

    let mut commands = response.into_inner();
    let mut heartbeat = runtime_heartbeat_interval()?;
    heartbeat.tick().await;

    loop {
        tokio::select! {
            command = commands.next() => {
                let command = command
                    .ok_or_else(|| control_error("read CPA binary control stream", ErrorCause::message("Relay closed CPA binary control stream")))?
                    .map_err(|error| control_error("read CPA binary control stream", ErrorCause::source(error)))?;
                match command.command {
                    Some(cpa_binary_relay_command::Command::Artifact(artifact)) => {
                        let release_id = artifact.release_id.clone();
                        let version = artifact.version.clone();
                        let git_commit = artifact.git_commit.clone();
                        let binary_sha256 = artifact.binary_sha256.clone();
                        match apply_artifact(artifact, cpa_manager).await {
                            Ok(()) => {
                                sender.send(CpaBinaryWorkerEvent {
                                    worker_incarnation_id: config.worker_incarnation_id.clone(),
                                    event: Some(cpa_binary_worker_event::Event::Ack(CpaBinaryWorkerAck {
                                        release_id,
                                        version,
                                        git_commit,
                                        binary_sha256,
                                    })),
                                }).await.map_err(|error| control_error("send CPA binary Ack", ErrorCause::source(error)))?;
                            }
                            Err(error) => {
                                tracing::error!(
                                    name: "worker.observation",
                                    target: observation::TARGET,
                                    observation = "runtime_failure",
                                    stage = "sync.cpa_binary",
                                    worker_incarnation_id = config.worker_incarnation_id.as_str(),
                                    release_id = release_id.as_str(),
                                    binary_sha256 = binary_sha256.as_str(),
                                    error_code = error.error_code(),
                                    error = %error,
                                    "CPA binary artifact deploy failed; sending Nack to Relay"
                                );
                                let failure_json = serde_json::to_string(&error.failure_record())
                                    .map_err(|e| control_error("serialize CPA binary Nack", ErrorCause::source(e)))?;
                                sender.send(CpaBinaryWorkerEvent {
                                    worker_incarnation_id: config.worker_incarnation_id.clone(),
                                    event: Some(cpa_binary_worker_event::Event::Nack(CpaBinaryWorkerNack {
                                        release_id,
                                        version,
                                        git_commit,
                                        binary_sha256,
                                        failure_json,
                                    })),
                                }).await.map_err(|e| control_error("send CPA binary Nack", ErrorCause::source(e)))?;
                            }
                        }
                    }
                    Some(cpa_binary_relay_command::Command::Heartbeat(_)) => {}
                    None => {
                        return Err(control_error(
                            "read CPA binary control command",
                            ErrorCause::message("Relay sent empty CPA binary command"),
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

async fn apply_artifact(
    artifact: CpaBinaryArtifact,
    cpa_manager: &Arc<CpaSidecarManager>,
) -> AttestedWorkerResult<()> {
    cpa_manager
        .deploy_binary_release(
            CpaAttestationMetadata {
                release_id: artifact.release_id,
                version: artifact.version,
                git_commit: artifact.git_commit,
                binary_sha256: artifact.binary_sha256,
            },
            &artifact.zstd_bytes,
        )
        .await
}

async fn send_heartbeat(
    config: &AttestedWorkerConfig,
    sender: &mpsc::Sender<CpaBinaryWorkerEvent>,
    cpa_manager: &Arc<CpaSidecarManager>,
) -> AttestedWorkerResult<()> {
    let active = cpa_manager.active_release().unwrap_or_default();
    sender
        .send(CpaBinaryWorkerEvent {
            worker_incarnation_id: config.worker_incarnation_id.clone(),
            event: Some(cpa_binary_worker_event::Event::Heartbeat(
                CpaBinaryWorkerHeartbeat {
                    release_id: active.release_id,
                    version: active.version,
                    git_commit: active.git_commit,
                    binary_sha256: active.binary_sha256,
                },
            )),
        })
        .await
        .map_err(|error| control_error("send CPA binary heartbeat", ErrorCause::source(error)))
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
        AttestedWorkerRuntimeStatus::FingerprintControlStreamOpenFailed,
        operation,
        error,
    )
}
