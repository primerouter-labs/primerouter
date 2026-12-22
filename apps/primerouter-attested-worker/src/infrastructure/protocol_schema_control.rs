use crate::application::config::AttestedWorkerConfig;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::protocol_schema::{
    self, ActiveProtocolSchemaBundle, WORKER_PROTOCOL_SCHEMA_CAPABILITIES,
};
use futures_util::StreamExt;
use primerouter_error_contract::ErrorCause;
use primerouter_error_contract::ErrorContract;
use primerouter_proto::attested_worker_coordinator::{
    ProtocolSchemaBundleRequest, ProtocolSchemaBundleSnapshot, ProtocolSchemaWorkerAck,
    ProtocolSchemaWorkerEvent, ProtocolSchemaWorkerHeartbeat, ProtocolSchemaWorkerHello,
    ProtocolSchemaWorkerNack, protocol_schema_relay_command, protocol_schema_worker_event,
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
    crate::application::observation::observe("sync.protocol_schema.initial", async {
        let mut client = coordinator_client(relay_channel);
        let response = client
            .get_protocol_schema_bundle(
                coordinator_request(
                    config,
                    ProtocolSchemaBundleRequest {
                        public_contract_sha256: String::new(),
                        worker_incarnation_id: config.worker_incarnation_id.clone(),
                        current_revision: 0,
                        capabilities: capabilities(),
                    },
                )
                .map_err(|error| initial_bundle_error(ErrorCause::message(error.to_string())))?,
            )
            .await
            .map_err(|error| initial_bundle_error(ErrorCause::message(error.to_string())))?;
        let bundle = compile_snapshot(response.into_inner())?;
        protocol_schema::install_initial(bundle)?;
        Ok(())
    })
    .await
}

pub(crate) async fn resolve_public_contract(
    config: &AttestedWorkerConfig,
    channel: &Channel,
    hash: &str,
) -> AttestedWorkerResult<std::sync::Arc<primerouter_public_api::PublicProtocolContract>> {
    crate::application::observation::observe("configuration.public_contract", async {
        let active = protocol_schema::current()?;
        if hash.is_empty() || hash == active.public_contract.hash() {
            return Ok(active.public_contract.clone());
        }
        let baseline = primerouter_public_api::baseline_public_contract();
        if hash == baseline.hash() {
            return Ok(baseline);
        }
        static CACHE: std::sync::OnceLock<
            tokio::sync::Mutex<Vec<std::sync::Arc<primerouter_public_api::PublicProtocolContract>>>,
        > = std::sync::OnceLock::new();
        let cache = CACHE.get_or_init(|| tokio::sync::Mutex::new(Vec::new()));
        // Coalesce historical fetches; only this small fallback cache holds the async lock.
        let mut cache = cache.lock().await;
        if let Some(contract) = cache
            .iter()
            .find(|contract| contract.hash() == hash)
            .cloned()
        {
            return Ok(contract);
        }
        let mut client = coordinator_client(channel);
        let mut request = coordinator_request(
            config,
            ProtocolSchemaBundleRequest {
                worker_incarnation_id: config.worker_incarnation_id.clone(),
                current_revision: 0,
                capabilities: capabilities(),
                public_contract_sha256: hash.into(),
            },
        )
        .map_err(|error| initial_bundle_error(ErrorCause::message(error.to_string())))?;
        request.set_timeout(Duration::from_millis(
            crate::domain::worker_runtime_policy::current()?
                .document
                .rpc
                .protocol_schema_timeout_ms,
        ));
        let snapshot = client
            .get_protocol_schema_bundle(request)
            .await
            .map_err(|error| initial_bundle_error(ErrorCause::message(error.to_string())))?
            .into_inner();
        let payload: serde_json::Value = serde_json::from_str(&snapshot.payload_json)
            .map_err(|error| initial_bundle_error(ErrorCause::message(error.to_string())))?;
        let text = payload["publicContractJson"].as_str().ok_or_else(|| {
            initial_bundle_error(ErrorCause::message("published contract is missing"))
        })?;
        let contract = primerouter_public_api::PublicProtocolContract::load_published(text)
            .map_err(|error| initial_bundle_error(ErrorCause::message(error.to_string())))?;
        if cache.len() >= 4 {
            cache.remove(0);
        }
        cache.push(contract.clone());
        Ok(contract)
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
                "sync.protocol_schema",
                run_control_session(&config, &relay_channel),
            )
            .await;
            let delay = crate::domain::worker_runtime_policy::current()
                .expect("Worker runtime policy must remain available")
                .document
                .control
                .reconnect_delay_ms;
            tracing::warn!(name: "worker.observation", target: crate::application::observation::TARGET,
                observation = "control_connection", stage = "sync.protocol_schema", state = "disconnected",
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
    let active = protocol_schema::current()?;
    sender
        .send(ProtocolSchemaWorkerEvent {
            worker_incarnation_id: config.worker_incarnation_id.clone(),
            event: Some(protocol_schema_worker_event::Event::Hello(
                ProtocolSchemaWorkerHello {
                    revision: active.revision,
                    payload_sha256: active.payload_sha256.clone(),
                    capabilities: capabilities(),
                },
            )),
        })
        .await
        .map_err(|error| control_send_error(ErrorCause::source(error)))?;
    let response = client
        .protocol_schema_control(
            coordinator_request(config, ReceiverStream::new(receiver))
                .map_err(|error| control_open_error(ErrorCause::source(error)))?,
        )
        .await
        .map_err(|error| control_open_error(ErrorCause::source(error)))?;
    tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
        observation = "control_connection", stage = "sync.protocol_schema", state = "connected",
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
                let command = command.ok_or_else(|| control_open_error(ErrorCause::message("Relay closed the protocol schema control stream")))?
                    .map_err(|error| control_open_error(ErrorCause::source(error)))?;
                let snapshot = match command.command {
                    Some(protocol_schema_relay_command::Command::Snapshot(snapshot)) => snapshot,
                    Some(protocol_schema_relay_command::Command::Heartbeat(_)) | None => return Err(runtime_error(
                        AttestedWorkerRuntimeStatus::ProtocolSchemaControlCommandInvalid,ErrorCause::message("Relay sent an unsupported protocol schema control command"))),
                };
                let revision = snapshot.revision;
                let payload_sha256 = snapshot.payload_sha256.clone();
                match apply_snapshot(snapshot) {
                    Ok(true) => {
                        pending_ack = None;
                        sender.send(ProtocolSchemaWorkerEvent {
                        worker_incarnation_id: config.worker_incarnation_id.clone(),
                        event: Some(protocol_schema_worker_event::Event::Ack(ProtocolSchemaWorkerAck {
                            revision,
                            payload_sha256,
                        })),
                        }).await.map_err(|error| control_send_error(ErrorCause::source(error)))?;
                    }
                    Ok(false) => pending_ack = Some((revision, payload_sha256)),
                    Err(error) => sender.send(ProtocolSchemaWorkerEvent {
                        worker_incarnation_id: config.worker_incarnation_id.clone(),
                        event: Some(protocol_schema_worker_event::Event::Nack(ProtocolSchemaWorkerNack {
                            revision,
                            payload_sha256,
                            failure_json: serde_json::to_string(&error.failure_record()).map_err(|error| control_send_error(ErrorCause::source(error)))?,
                        })),
                    }).await.map_err(|error| control_send_error(ErrorCause::source(error)))?,
                }
            }
            _ = heartbeat.tick() => {
                let active = protocol_schema::current()?;
                sender.send(ProtocolSchemaWorkerEvent {
                    worker_incarnation_id: config.worker_incarnation_id.clone(),
                    event: Some(protocol_schema_worker_event::Event::Heartbeat(ProtocolSchemaWorkerHeartbeat {
                        revision: active.revision,
                        payload_sha256: active.payload_sha256.clone(),
                    })),
                }).await.map_err(|error| control_send_error(ErrorCause::source(error)))?;
                heartbeat = runtime_heartbeat_interval()?;
                heartbeat.tick().await;
            }
            _ = activation.changed(), if pending_ack.is_some() => {
                let active = protocol_schema::current()?;
                if pending_ack.as_ref().is_some_and(|(revision, hash)| *revision == active.revision && hash == &active.payload_sha256) {
                    let (revision, payload_sha256) = pending_ack.take().expect("matching pending acknowledgement");
                    sender.send(ProtocolSchemaWorkerEvent {
                        worker_incarnation_id: config.worker_incarnation_id.clone(),
                        event: Some(protocol_schema_worker_event::Event::Ack(ProtocolSchemaWorkerAck {
                            revision,
                            payload_sha256,
                        })),
                    }).await.map_err(|error| control_send_error(ErrorCause::source(error)))?;
                }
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

fn apply_snapshot(snapshot: ProtocolSchemaBundleSnapshot) -> AttestedWorkerResult<bool> {
    let observed_revision = snapshot.revision;
    let observed_digest = snapshot.payload_sha256.clone();
    let result: AttestedWorkerResult<bool> =
        crate::application::observation::observe_sync("sync.protocol_schema.apply", || {
            let bundle = compile_snapshot(snapshot)?;
            let activated = protocol_schema::activate(bundle)?;
            if activated {
                super::upstream_bundle_activation::notify_activated();
            }
            Ok(activated)
        });
    let active = protocol_schema::current().ok();
    tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
        observation = "configuration", stage = "sync.protocol_schema.apply",
        state = if result.is_ok() { "accepted" } else { "rejected" },
        result = if result.is_ok() { "success" } else { "error" },
        config_revision = observed_revision, config_sha256 = observed_digest.as_str(),
        active_revision = active.as_ref().map(|value| value.revision),
        active_sha256 = active.as_ref().map(|value| value.payload_sha256.as_str()),
        error_code = result.as_ref().err().map(|error| error.error_code()),
        "Configuration update result and remaining active snapshot");
    result
}

fn compile_snapshot(
    snapshot: ProtocolSchemaBundleSnapshot,
) -> AttestedWorkerResult<ActiveProtocolSchemaBundle> {
    if let Some(bundle) = crate::domain::upstream_bundle_set::selected_schema(
        snapshot.revision,
        &snapshot.payload_sha256,
    )? {
        return Ok((*bundle).clone());
    }
    let bundle = ActiveProtocolSchemaBundle::compile(
        snapshot.schema_version,
        snapshot.revision,
        &snapshot.payload_json,
        &snapshot.payload_sha256,
        &snapshot.required_capabilities,
    )?;
    crate::application::observation::configuration_size("schema", snapshot.payload_json.len());
    Ok(bundle)
}

fn capabilities() -> Vec<String> {
    WORKER_PROTOCOL_SCHEMA_CAPABILITIES
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn initial_bundle_error(error: ErrorCause) -> AttestedWorkerError {
    runtime_error(
        AttestedWorkerRuntimeStatus::ProtocolSchemaInitialBundleUnavailable,
        ErrorCause::source(error),
    )
}

fn control_open_error(error: ErrorCause) -> AttestedWorkerError {
    runtime_error(
        AttestedWorkerRuntimeStatus::ProtocolSchemaControlStreamOpenFailed,
        ErrorCause::source(error),
    )
}

fn control_send_error(error: ErrorCause) -> AttestedWorkerError {
    runtime_error(
        AttestedWorkerRuntimeStatus::ProtocolSchemaControlEventSendFailed,
        ErrorCause::source(error),
    )
}

fn runtime_error(status: AttestedWorkerRuntimeStatus, error: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(status, "synchronize Relay protocol schema bundle", error)
}
