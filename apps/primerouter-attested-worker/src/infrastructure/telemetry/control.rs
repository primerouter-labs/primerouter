//! Authenticated independent telemetry control stream; failures never stop model service.
use crate::application::config::AttestedWorkerConfig;
use crate::domain::worker_runtime_policy;
use crate::infrastructure::coordinator::{coordinator_client, coordinator_request};
use futures_util::StreamExt;
use primerouter_proto::attested_worker_coordinator::WorkerTelemetryEvent;
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::Channel;

const WORKER_TELEMETRY_POLICY_INVALID_ERROR_CODE: &str = "WORKER_TELEMETRY_POLICY_INVALID";

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum TelemetryEventKind {
    Hello,
    Ack,
    Nack,
    Heartbeat,
}

impl TelemetryEventKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Hello => "hello",
            Self::Ack => "ack",
            Self::Nack => "nack",
            Self::Heartbeat => "heartbeat",
        }
    }
}

pub(crate) fn start(config: AttestedWorkerConfig, relay: Channel) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if session(&config, &relay).await.is_err() {
                tracing::warn!(name: "worker.observation", target: crate::application::observation::TARGET,
                    observation = "runtime", stage = "sync.telemetry", state = "disconnected");
            }
            let delay = worker_runtime_policy::current()
                .map(|p| p.document.control.reconnect_delay_ms)
                .unwrap_or(5000);
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        }
    })
}

async fn session(config: &AttestedWorkerConfig, relay: &Channel) -> Result<(), ()> {
    let (sender, receiver) = tokio::sync::mpsc::channel(8);
    sender
        .send(event(config, TelemetryEventKind::Hello, "", ""))
        .await
        .map_err(|error| {
            tracing::warn!(target: crate::application::observation::TARGET,
                stage = "sync.telemetry.hello", error = %error, "Telemetry control hello could not be queued");
        })?;
    let request = coordinator_request(config, ReceiverStream::new(receiver)).map_err(|error| {
        tracing::warn!(target: crate::application::observation::TARGET,
            stage = "sync.telemetry.authenticate", error = %error, "Telemetry control authentication failed");
    })?;
    let response = coordinator_client(relay)
        .worker_telemetry_control(request)
        .await
        .map_err(|error| {
            tracing::warn!(target: crate::application::observation::TARGET,
                stage = "sync.telemetry.connect", error = %error, "Telemetry control connection failed");
        })?;
    tracing::info!(target: crate::application::observation::TARGET,
        observation = "control_connection", stage = "sync.telemetry", state = "connected",
        "Telemetry control stream connected");
    let mut commands = response.into_inner();
    let period = worker_runtime_policy::current()
        .map_err(|error| {
            crate::application::observation::failure("sync.telemetry.runtime_policy", &error);
        })?
        .document
        .control
        .heartbeat_interval_ms;
    let mut heartbeat = tokio::time::interval(std::time::Duration::from_millis(period));
    loop {
        tokio::select! {
            item = commands.next() => {
                let command = item.ok_or_else(|| {
                    tracing::warn!(target: crate::application::observation::TARGET,
                        stage = "sync.telemetry.read", "Relay closed the telemetry control stream");
                })?.map_err(|error| {
                    tracing::warn!(target: crate::application::observation::TARGET,
                        stage = "sync.telemetry.read", error = %error, "Telemetry control read failed");
                })?;
                let value = command.policy.ok_or_else(|| {
                    tracing::warn!(target: crate::application::observation::TARGET,
                        stage = "sync.telemetry.policy", "Relay telemetry command is missing its policy");
                })?;
                let valid = super::policy::apply(&value).is_ok();
                if !valid {
                    tracing::warn!(target: crate::application::observation::TARGET,
                        stage = "sync.telemetry.policy", policy_id = value.policy_id.as_str(),
                        log_level = value.log_level.as_str(), success_log_sample_permyriad = value.success_log_sample_permyriad,
                        trace_sample_permyriad = value.trace_sample_permyriad, expires_at_unix_millis = value.expires_at_unix_millis,
                        "Relay telemetry policy was rejected");
                }
                sender.send(event(config, if valid { TelemetryEventKind::Ack } else { TelemetryEventKind::Nack }, &value.policy_id,
                    if valid { "" } else { WORKER_TELEMETRY_POLICY_INVALID_ERROR_CODE })).await.map_err(|error| {
                        tracing::warn!(target: crate::application::observation::TARGET,
                            stage = "sync.telemetry.ack", error = %error, "Telemetry policy acknowledgement could not be queued");
                    })?;
            }
            _ = heartbeat.tick() => {
                sender.send(event(config, TelemetryEventKind::Heartbeat, &super::policy::current().id, "")).await.map_err(|error| {
                    tracing::warn!(target: crate::application::observation::TARGET,
                        stage = "sync.telemetry.heartbeat", error = %error, "Telemetry control heartbeat could not be queued");
                })?;
            }
        }
    }
}
fn event(
    config: &AttestedWorkerConfig,
    kind: TelemetryEventKind,
    policy: &str,
    error: &str,
) -> WorkerTelemetryEvent {
    WorkerTelemetryEvent {
        worker_incarnation_id: config.worker_incarnation_id.clone(),
        kind: kind.as_str().into(),
        policy_id: policy.into(),
        error_code: error.into(),
    }
}
