use crate::application::config::AttestedWorkerConfig;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::upstream_error_rules::{
    self, ActiveUpstreamErrorRules, UPSTREAM_ERROR_RULES_CAPABILITIES,
};
use crate::domain::worker_runtime_policy::{self, WorkerRuntimePolicyDocument};
use futures_util::StreamExt;
use primerouter_error_contract::{ErrorCause, ErrorContract};
use primerouter_proto::attested_worker_coordinator::{
    UpstreamErrorRulesRequest, UpstreamErrorRulesSnapshot, UpstreamErrorRulesWorkerAck,
    UpstreamErrorRulesWorkerEvent, UpstreamErrorRulesWorkerHeartbeat,
    UpstreamErrorRulesWorkerHello, UpstreamErrorRulesWorkerNack,
    upstream_error_rules_relay_command, upstream_error_rules_worker_event,
};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::Channel;

use super::coordinator::{coordinator_client, coordinator_request};

pub(crate) async fn install_initial(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
) -> AttestedWorkerResult<()> {
    crate::application::observation::observe("sync.upstream_error_rules.initial", async {
        let mut request = coordinator_request(
            config,
            UpstreamErrorRulesRequest {
                worker_incarnation_id: config.worker_incarnation_id.clone(),
                current_revision: 0,
                capabilities: capabilities(),
            },
        )
        .map_err(|error| initial_error(ErrorCause::source(error)))?;
        request.set_timeout(config.bootstrap_timeout()?);
        let response = coordinator_client(relay_channel)
            .get_upstream_error_rules(request)
            .await
            .map_err(|error| initial_error(ErrorCause::source(error)))?
            .into_inner();
        let rules = compile_snapshot(response)?;
        upstream_error_rules::install_initial(rules)?;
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
                "sync.upstream_error_rules",
                run_control_session(&config, &relay_channel),
            )
            .await;
            let delay = Duration::from_millis(
                current_runtime_policy()
                    .expect("Worker runtime policy must remain available")
                    .control
                    .reconnect_delay_ms,
            );
            tracing::warn!(
                name: "worker.observation",
                target: crate::application::observation::TARGET,
                observation = "control_connection",
                stage = "sync.upstream_error_rules",
                state = "disconnected",
                worker_incarnation_id = config.worker_incarnation_id.as_str(),
                error_code = result.as_ref().err().map(|error| error.error_code()),
                reconnect_delay_ms = delay.as_millis() as u64,
                "Control stream ended; existing reconnect delay begins"
            );
            tokio::time::sleep(delay).await;
        }
    })
}

async fn run_control_session(
    config: &AttestedWorkerConfig,
    relay_channel: &Channel,
) -> AttestedWorkerResult<()> {
    let (sender, receiver) = mpsc::channel(8);
    let active = upstream_error_rules::current()?;
    sender
        .send(UpstreamErrorRulesWorkerEvent {
            worker_incarnation_id: config.worker_incarnation_id.clone(),
            event: Some(upstream_error_rules_worker_event::Event::Hello(
                UpstreamErrorRulesWorkerHello {
                    revision: active.revision,
                    payload_sha256: active.payload_sha256.clone(),
                    capabilities: capabilities(),
                },
            )),
        })
        .await
        .map_err(|error| control_error(ErrorCause::source(error)))?;
    let response = coordinator_client(relay_channel)
        .upstream_error_rules_control(
            coordinator_request(config, ReceiverStream::new(receiver))
                .map_err(|error| control_error(ErrorCause::source(error)))?,
        )
        .await
        .map_err(|error| control_error(ErrorCause::source(error)))?;
    tracing::info!(
        name: "worker.observation",
        target: crate::application::observation::TARGET,
        observation = "control_connection",
        stage = "sync.upstream_error_rules",
        state = "connected",
        worker_incarnation_id = config.worker_incarnation_id.as_str(),
        "Relay control stream connected"
    );
    let mut commands = response.into_inner();
    let mut heartbeat = heartbeat_interval()?;
    heartbeat.tick().await;

    loop {
        tokio::select! {
            command = commands.next() => {
                let command = command
                    .ok_or_else(|| control_error(ErrorCause::message("Relay closed the upstream error rules stream")))?
                    .map_err(|error| control_error(ErrorCause::source(error)))?;
                let snapshot = match command.command {
                    Some(upstream_error_rules_relay_command::Command::Snapshot(snapshot)) => snapshot,
                    Some(upstream_error_rules_relay_command::Command::Heartbeat(_)) => continue,
                    None => return Err(control_error(ErrorCause::message("Relay upstream error rules command is empty"))),
                };
                let revision = snapshot.revision;
                let payload_sha256 = snapshot.payload_sha256.clone();
                match apply_snapshot(snapshot) {
                    Ok(_) => sender.send(UpstreamErrorRulesWorkerEvent {
                        worker_incarnation_id: config.worker_incarnation_id.clone(),
                        event: Some(upstream_error_rules_worker_event::Event::Ack(UpstreamErrorRulesWorkerAck {
                            revision,
                            payload_sha256,
                        })),
                    }).await.map_err(|error| control_error(ErrorCause::source(error)))?,
                    Err(error) => sender.send(UpstreamErrorRulesWorkerEvent {
                        worker_incarnation_id: config.worker_incarnation_id.clone(),
                        event: Some(upstream_error_rules_worker_event::Event::Nack(UpstreamErrorRulesWorkerNack {
                            revision,
                            payload_sha256,
                            failure_json: serde_json::to_string(&error.failure_record()).map_err(|error| control_error(ErrorCause::source(error)))?,
                        })),
                    }).await.map_err(|error| control_error(ErrorCause::source(error)))?,
                }
            }
            _ = heartbeat.tick() => {
                let active = upstream_error_rules::current()?;
                sender.send(UpstreamErrorRulesWorkerEvent {
                    worker_incarnation_id: config.worker_incarnation_id.clone(),
                    event: Some(upstream_error_rules_worker_event::Event::Heartbeat(
                        UpstreamErrorRulesWorkerHeartbeat {
                            revision: active.revision,
                            payload_sha256: active.payload_sha256.clone(),
                        },
                    )),
                }).await.map_err(|error| control_error(ErrorCause::source(error)))?;
            }
        }
    }
}

fn apply_snapshot(snapshot: UpstreamErrorRulesSnapshot) -> AttestedWorkerResult<bool> {
    let observed_revision = snapshot.revision;
    let observed_digest = snapshot.payload_sha256.clone();
    let result: AttestedWorkerResult<bool> =
        crate::application::observation::observe_sync("sync.upstream_error_rules.apply", || {
            let current = upstream_error_rules::current()?;
            if snapshot.revision == current.revision
                && snapshot.payload_sha256 == current.payload_sha256
            {
                return Ok(false);
            }
            let rules = compile_snapshot(snapshot)?;
            upstream_error_rules::activate(rules)?;
            Ok(true)
        });
    let active = upstream_error_rules::current().ok();
    tracing::info!(
        name: "worker.observation",
        target: crate::application::observation::TARGET,
        observation = "configuration",
        stage = "sync.upstream_error_rules.apply",
        state = if result.is_ok() { "accepted" } else { "rejected" },
        result = if result.is_ok() { "success" } else { "error" },
        config_revision = observed_revision,
        config_sha256 = observed_digest.as_str(),
        active_revision = active.as_ref().map(|value| value.revision),
        active_sha256 = active.as_ref().map(|value| value.payload_sha256.as_str()),
        error_code = result.as_ref().err().map(|error| error.error_code()),
        "Configuration update result and remaining active snapshot"
    );
    result
}

fn compile_snapshot(
    snapshot: UpstreamErrorRulesSnapshot,
) -> AttestedWorkerResult<ActiveUpstreamErrorRules> {
    ActiveUpstreamErrorRules::compile(
        snapshot.schema_version,
        snapshot.revision,
        &snapshot.payload_json,
        &snapshot.payload_sha256,
        &snapshot.required_capabilities,
    )
}

fn capabilities() -> Vec<String> {
    UPSTREAM_ERROR_RULES_CAPABILITIES
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn current_runtime_policy() -> AttestedWorkerResult<std::sync::Arc<WorkerRuntimePolicyDocument>> {
    worker_runtime_policy::current().map(|policy| std::sync::Arc::new(policy.document.clone()))
}

fn heartbeat_interval() -> AttestedWorkerResult<tokio::time::Interval> {
    Ok(tokio::time::interval(Duration::from_millis(
        current_runtime_policy()?.control.heartbeat_interval_ms,
    )))
}

fn initial_error(error: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(
        AttestedWorkerRuntimeStatus::UpstreamErrorRulesInitialFetchFailed,
        "load initial upstream error rules",
        error,
    )
}

fn control_error(error: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(
        AttestedWorkerRuntimeStatus::UpstreamErrorRulesControlStreamFailed,
        "synchronize upstream error rules",
        error,
    )
}
