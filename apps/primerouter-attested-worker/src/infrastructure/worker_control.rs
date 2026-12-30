use crate::application::account_maintenance::{
    ProbePartnerLlmAccountCommand, account_benefits_job, probe_partner_llm_account_job,
    refresh_partner_llm_account_profile_job, refresh_partner_llm_account_usage_job,
};
use crate::application::config::AttestedWorkerConfig;
use crate::application::oauth_refresh::{
    RefreshPartnerOAuthCredentialCommand, RefreshPartnerOAuthCredentialOutcome,
    refresh_partner_oauth_credential,
};
use crate::application::route_monitor::{
    RouteMonitorCommand, RouteMonitorStage, RouteMonitorStreamSink, run_route_monitor,
};
use crate::domain::credential::PartnerCredentialFence;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{ErrorClassifier, UpstreamFailureDecision};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::domain::upstream_route::{AttestedWorkerUpstreamRoute, AttestedWorkerUpstreamRouteMode};
use crate::ports::account_probe::SharedPartnerLlmAccountProbePort;
use crate::ports::account_status::SharedPartnerLlmAccountStatusReporter;
use crate::ports::completion::SharedCompletionUpstreamPort;
use crate::ports::credential::{ModerationCredentialRuntime, SharedPartnerCredentialRepository};
use crate::ports::oauth_refresh::SharedPartnerOAuthRefreshPort;
use futures_util::StreamExt;
use primerouter_error_contract::ErrorCause;
use primerouter_proto::attested_worker_coordinator::worker_control_command::Command as ControlCommand;
use primerouter_proto::attested_worker_coordinator::worker_control_event::Event as ControlEvent;
use primerouter_proto::attested_worker_coordinator::{
    WorkerControlEvent, WorkerControlHeartbeat, WorkerControlHello, WorkerControlUpstreamRouteMode,
    WorkerModerationAccountRuntimeSnapshot, WorkerOAuthCredentialRefreshCommand,
    WorkerOAuthCredentialRefreshResult, WorkerPartnerLlmAccountMaintenanceCommand,
    WorkerPartnerLlmAccountMaintenanceOperation, WorkerPartnerLlmAccountMaintenanceResult,
    WorkerSealedPartnerClientPayload,
};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{interval, sleep};
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::Channel;
use tracing::Instrument;

use super::coordinator::{coordinator_client, coordinator_request};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum RouteMonitorEventType {
    Stage,
    Delta,
}

impl RouteMonitorEventType {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Stage => "stage",
            Self::Delta => "delta",
        }
    }
}

struct WorkerProbeProgress {
    sender: mpsc::Sender<WorkerControlEvent>,
    config: AttestedWorkerConfig,
    request_id: String,
}

impl RouteMonitorStreamSink for WorkerProbeProgress {
    fn emit_stage<'a>(
        &'a self,
        stage: RouteMonitorStage,
        elapsed_millis: u64,
        ping_latency_millis: Option<u64>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let event =
                primerouter_proto::attested_worker_coordinator::WorkerRouteMonitorStreamEvent {
                    request_id: self.request_id.clone(),
                    event_type: RouteMonitorEventType::Stage.as_str().to_string(),
                    stage: stage.as_str().to_string(),
                    text: String::new(),
                    elapsed_millis,
                    ping_latency_millis: ping_latency_millis.unwrap_or_default(),
                };
            let _ = self
                .sender
                .send(worker_event(
                    &self.config,
                    ControlEvent::RouteMonitorEvent(event),
                ))
                .await;
        })
    }

    fn emit_delta<'a>(
        &'a self,
        text: &'a str,
        elapsed_millis: u64,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let event =
                primerouter_proto::attested_worker_coordinator::WorkerRouteMonitorStreamEvent {
                    request_id: self.request_id.clone(),
                    event_type: RouteMonitorEventType::Delta.as_str().to_string(),
                    stage: String::new(),
                    text: text.to_string(),
                    elapsed_millis,
                    ping_latency_millis: 0,
                };
            let _ = self
                .sender
                .send(worker_event(
                    &self.config,
                    ControlEvent::RouteMonitorEvent(event),
                ))
                .await;
        })
    }
}
impl crate::ports::probe_progress::ProbeProgress for WorkerProbeProgress {
    fn report<'a>(
        &'a self,
        stage: crate::ports::probe_progress::ProbeStage,
        state: crate::ports::probe_progress::ProbeState,
        failure: Option<&'a UpstreamFailureDecision>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let event =
                primerouter_proto::attested_worker_coordinator::WorkerAccountProbeProgress {
                    request_id: self.request_id.clone(),
                    stage: stage.as_str().into(),
                    state: state.as_str().into(),
                    failure: failure.map(UpstreamFailureDecision::to_proto),
                };
            if self
                .sender
                .send(worker_event(
                    &self.config,
                    ControlEvent::AccountProbeProgress(event),
                ))
                .await
                .is_err()
            {
                tracing::warn!(name: "worker.observation", target: crate::application::observation::TARGET,
                    observation = "account_job", stage = "account_probe.progress", request.id = self.request_id.as_str(),
                    "Relay control channel closed before probe progress delivery");
            }
        })
    }
}

pub(crate) fn start_control_loop(
    config: AttestedWorkerConfig,
    relay_channel: Channel,
    credentials: SharedPartnerCredentialRepository,
    oauth_refresh: SharedPartnerOAuthRefreshPort,
    account_probe: SharedPartnerLlmAccountProbePort,
    status_reporter: SharedPartnerLlmAccountStatusReporter,
    completion_upstream: SharedCompletionUpstreamPort,
    enclave_attested_worker: crate::domain::enclave_attested_worker::EnclaveAttestedWorker,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let result = crate::application::observation::observe(
                "sync.worker_control",
                run_control_session(
                    &config,
                    &relay_channel,
                    credentials.clone(),
                    oauth_refresh.clone(),
                    account_probe.clone(),
                    status_reporter.clone(),
                    completion_upstream.clone(),
                    &enclave_attested_worker,
                ),
            )
            .await;
            // 排空期间只保留已获准请求所需的旧审核快照，控制连接换 Relay 不应打断它们。
            if crate::domain::lifecycle::snapshot().drain_id.is_empty() {
                credentials.disable_moderation_scheduling();
            }
            let delay = crate::domain::worker_runtime_policy::current()
                .expect("Worker runtime policy must remain available")
                .document
                .control
                .reconnect_delay_ms;
            tracing::warn!(name: "worker.observation", target: crate::application::observation::TARGET,
                observation = "control_connection", stage = "sync.worker_control", state = "disconnected",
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
    credentials: SharedPartnerCredentialRepository,
    oauth_refresh: SharedPartnerOAuthRefreshPort,
    account_probe: SharedPartnerLlmAccountProbePort,
    status_reporter: SharedPartnerLlmAccountStatusReporter,
    completion_upstream: SharedCompletionUpstreamPort,
    enclave_attested_worker: &crate::domain::enclave_attested_worker::EnclaveAttestedWorker,
) -> AttestedWorkerResult<()> {
    let mut client = coordinator_client(relay_channel);
    let (sender, receiver) = mpsc::channel(32);
    sender
        .send(worker_event(
            config,
            ControlEvent::Hello(WorkerControlHello {}),
        ))
        .await
        .map_err(|error| control_error(ErrorCause::source(error)))?;
    let response = client
        .worker_control(
            coordinator_request(config, ReceiverStream::new(receiver))
                .map_err(|error| control_error(ErrorCause::source(error)))?,
        )
        .await
        .map_err(|error| control_error(ErrorCause::source(error)))?;
    tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
        observation = "control_connection", stage = "sync.worker_control", state = "connected",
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
                    .ok_or_else(|| control_error(ErrorCause::message("Relay closed the Worker control stream")))?
                    .map_err(|error| control_error(ErrorCause::source(error)))?;
                match command.command {
                    Some(ControlCommand::Lifecycle(command)) => {
                        let action =
                            crate::domain::lifecycle::WorkerLifecycleAction::parse(&command.action);
                        let snapshot =
                            crate::domain::lifecycle::command(&command.drain_id, action);
                        let event = primerouter_proto::attested_worker_coordinator::WorkerLifecycleState {
                            drain_id: snapshot.drain_id.clone(),
                            phase: snapshot.phase().as_str().into(),
                            requests: snapshot.count(crate::domain::lifecycle::WorkerDrainLeaseKind::Requests),
                            sessions: snapshot.count(crate::domain::lifecycle::WorkerDrainLeaseKind::Sessions),
                            maintenance: snapshot.count(crate::domain::lifecycle::WorkerDrainLeaseKind::Maintenance),
                        };
                        sender.send(worker_event(config, ControlEvent::LifecycleState(event))).await
                            .map_err(|e| control_error(ErrorCause::source(e)))?;
                    }
                    Some(ControlCommand::OauthRefresh(refresh)) => {
                        let Some(lease) = crate::domain::lifecycle::enter(
                            crate::domain::lifecycle::WorkerDrainLeaseKind::Maintenance,
                        ) else { continue; };
                        let sender = sender.clone();
                        let config = config.clone();
                        let credentials = credentials.clone();
                        let oauth_refresh = oauth_refresh.clone();
                        tokio::spawn(async move {
                            let _lease = lease;
                            let result = execute_refresh(refresh, credentials, oauth_refresh).await;
                            let operation_id = result.operation_id.clone();
                            if let Err(error) = sender
                                .send(worker_event(
                                    &config,
                                    ControlEvent::OauthRefreshResult(result),
                                ))
                                .await {
                                tracing::warn!(name: "worker.observation", target: crate::application::observation::TARGET,
                                    observation = "account_job", stage = "account.result_delivery",
                                    request.id = operation_id.as_str(), error = %error,
                                    "Relay control channel closed before account result delivery");
                            }
                        });
                    }
                    Some(ControlCommand::AccountMaintenance(maintenance)) => {
                        let Some(lease) = crate::domain::lifecycle::enter(
                            crate::domain::lifecycle::WorkerDrainLeaseKind::Maintenance,
                        ) else { continue; };
                        let sender = sender.clone();
                        let config = config.clone();
                        let credentials = credentials.clone();
                        let account_probe = account_probe.clone();
                        let status_reporter = status_reporter.clone();
                        let completion_upstream = completion_upstream.clone();
                        let enclave_attested_worker = (*enclave_attested_worker).clone();
                        tokio::spawn(async move {
                            let _lease = lease;
                            let progress = WorkerProbeProgress { sender: sender.clone(), config: config.clone(), request_id: maintenance.request_id.clone() };
                            let span = tracing::info_span!(target: crate::application::observation::TARGET,
                                "worker.maintenance", request.id = %maintenance.request_id,
                                credential_registration_id = %maintenance.credential_registration_id,
                                binding_id = %maintenance.binding_id,
                                runtime_config_revision = maintenance.runtime_config_revision,
                                attested_worker_generation = maintenance.attested_worker_generation,
                                operation = maintenance.operation().as_str_name());
                            let result = execute_maintenance(
                                maintenance,
                                credentials,
                                account_probe,
                                status_reporter,
                                completion_upstream,
                                &progress,
                                &enclave_attested_worker,
                            )
                            .instrument(span)
                            .await;
                            let operation_id = result.request_id.clone();
                            if let Err(error) = sender
                                .send(worker_event(
                                    &config,
                                    ControlEvent::AccountMaintenanceResult(result),
                                ))
                                .await {
                                tracing::warn!(name: "worker.observation", target: crate::application::observation::TARGET,
                                    observation = "account_job", stage = "account.result_delivery",
                                    request.id = operation_id.as_str(), error = %error,
                                    "Relay control channel closed before account result delivery");
                            }
                        });
                    }
                    Some(ControlCommand::ModerationAccountRuntimeSnapshot(snapshot)) => {
                        apply_moderation_account_runtime_snapshot(credentials.as_ref(), snapshot)?;
                    }
                    None => {
                        return Err(control_error(ErrorCause::message("Relay Worker control command payload is missing")));
                    }
                }
            }
            _ = heartbeat.tick() => {
                sender.send(worker_event(
                    config,
                    ControlEvent::Heartbeat(WorkerControlHeartbeat {}),
                ))
                    .await
                    .map_err(|error| control_error(ErrorCause::source(error)))?;
                heartbeat = runtime_heartbeat_interval()?;
                heartbeat.tick().await;
            }
        }
    }
}

fn apply_moderation_account_runtime_snapshot(
    credentials: &dyn crate::ports::credential::PartnerCredentialRepository,
    snapshot: WorkerModerationAccountRuntimeSnapshot,
) -> AttestedWorkerResult<()> {
    credentials.set_moderation_cutover(snapshot.cutover_in_progress);
    let accounts = snapshot
        .accounts
        .into_iter()
        .map(|account| ModerationCredentialRuntime {
            fence: PartnerCredentialFence::new(
                account.credential_registration_id,
                account.binding_id,
                account.runtime_config_revision,
                account.attested_worker_generation,
            ),
            max_concurrency: account.max_concurrency.map(|value| value as usize),
            schedulable_profile_keys: account.schedulable_profile_keys,
        })
        .collect::<Vec<_>>();
    credentials.replace_moderation_runtime(&accounts)
}

fn runtime_heartbeat_interval() -> AttestedWorkerResult<tokio::time::Interval> {
    let heartbeat_ms = crate::domain::worker_runtime_policy::current()?
        .document
        .control
        .heartbeat_interval_ms;
    Ok(interval(Duration::from_millis(heartbeat_ms)))
}

async fn execute_refresh(
    request: WorkerOAuthCredentialRefreshCommand,
    credentials: SharedPartnerCredentialRepository,
    oauth_refresh: SharedPartnerOAuthRefreshPort,
) -> WorkerOAuthCredentialRefreshResult {
    let started = std::time::Instant::now();
    let span = tracing::info_span!(target: crate::application::observation::TARGET,
        "worker.account_job", stage = "oauth_refresh", request.id = request.operation_id.as_str(),
        provider = request.llm_provider_code.as_str(), channel = request.channel_id.as_str(),
        account_key = request.partner_llm_account_key.as_str(),
        credential_registration_id = request.credential_registration_id.as_str(),
        binding_id = request.binding_id.as_str(), runtime_config_revision = request.runtime_config_revision,
        expected_token_revision = request.expected_token_revision, worker_generation = request.attested_worker_generation);
    let result = async {
        tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
            observation = "account_job", stage = "oauth_refresh", state = "started", "Account operation started");

    match refresh_command(&request).and_then(|command| Ok((command, request.clone()))) {
        Ok((command, original)) => match refresh_partner_oauth_credential(
            credentials.as_ref(),
            oauth_refresh.as_ref(),
            command,
        )
        .await
        {
            Ok(outcome) => outcome_result(original, outcome),
            Err(error) => error_result(&original, &error),
        },
        Err(error) => error_result(&request, &error),
    }

    }.instrument(span.clone()).await;
    span.in_scope(|| {
        let failure = result.failure.as_ref();
        tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
            observation = "account_job", stage = "oauth_refresh", state = "finished",
            successful = result.successful, result = if result.successful { "success" } else { "error" },
            error_code = failure.map(|f| f.canonical_error_code.as_str()).unwrap_or_default(),
            message = failure.map(|f| f.safe_message.as_str()).unwrap_or_default(),
            upstream_status_code = failure.map(|f| f.upstream_status_code).unwrap_or_default(),
            upstream_error_code = failure.map(|f| f.upstream_error_code.as_str()).unwrap_or_default(),
            duration_seconds = started.elapsed().as_secs_f64(), "Account operation finished");
    });
    result
}

fn refresh_command(
    request: &WorkerOAuthCredentialRefreshCommand,
) -> AttestedWorkerResult<RefreshPartnerOAuthCredentialCommand> {
    let mode = control_upstream_route_mode(request.upstream_route_mode())?;
    Ok(RefreshPartnerOAuthCredentialCommand {
        operation_id: request.operation_id.clone(),
        fence: PartnerCredentialFence::new(
            request.credential_registration_id.clone(),
            request.binding_id.clone(),
            request.runtime_config_revision,
            request.attested_worker_generation,
        ),
        expected_token_revision: request.expected_token_revision,
        expected_sync_key_id: request.expected_sync_key_id.clone(),
        request_fingerprint: crate::domain::request_fingerprint::RequestFingerprintContext::parse(
            &request.request_fingerprint_context_json,
        ),
        llm_provider_code: request.llm_provider_code.clone(),
        channel_id: request.channel_id.clone(),
        partner_llm_account_key: request.partner_llm_account_key.clone(),
        upstream_route: AttestedWorkerUpstreamRoute::new(
            mode,
            request.selected_partner_owner_user_id.clone(),
            request.selected_partner_instance_id.clone(),
        )?,
    })
}

async fn execute_maintenance(
    request: WorkerPartnerLlmAccountMaintenanceCommand,
    credentials: SharedPartnerCredentialRepository,
    account_probe: SharedPartnerLlmAccountProbePort,
    status_reporter: SharedPartnerLlmAccountStatusReporter,
    completion_upstream: SharedCompletionUpstreamPort,
    progress: &WorkerProbeProgress,
    enclave_attested_worker: &crate::domain::enclave_attested_worker::EnclaveAttestedWorker,
) -> WorkerPartnerLlmAccountMaintenanceResult {
    let started = std::time::Instant::now();
    let span = tracing::info_span!(target: crate::application::observation::TARGET,
        "worker.account_job", stage = "account_maintenance", request.id = request.request_id.as_str(),
        provider = request.llm_provider_code.as_str(), channel = request.channel_id.as_str(),
        account_key = request.partner_llm_account_key.as_str(),
        credential_registration_id = request.credential_registration_id.as_str(),
        binding_id = request.binding_id.as_str(), runtime_config_revision = request.runtime_config_revision,
        operation = ?request.operation(), worker_generation = request.attested_worker_generation);
    let result = async {
        tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
            observation = "account_job", stage = "account_maintenance", state = "started", "Account operation started");

    let operation = request.operation();
    let upstream_route = match maintenance_upstream_route(&request) {
        Ok(route) => route,
        Err(error) => return maintenance_error_result(&request, &error),
    };
    let request_fingerprint =
        RequestFingerprintContext::parse(&request.request_fingerprint_context_json);
    match operation {
        WorkerPartnerLlmAccountMaintenanceOperation::BenefitsQuery
        | WorkerPartnerLlmAccountMaintenanceOperation::BenefitsReset => {
            let command = probe_command(&request, upstream_route, request_fingerprint);
            let reset_scope = (operation
                == WorkerPartnerLlmAccountMaintenanceOperation::BenefitsReset)
                .then_some(request.reset_scope_key.as_str());
            match account_benefits_job(
                credentials.as_ref(),
                account_probe.as_ref(),
                status_reporter.as_ref(),
                command,
                reset_scope,
            )
            .await
            {
                Ok(report) => {
                    match (
                        serde_json::to_string(&report.benefits),
                        report
                            .reset_result
                            .as_ref()
                            .map(serde_json::to_string)
                            .transpose(),
                    ) {
                        (Ok(benefits), Ok(reset)) => WorkerPartnerLlmAccountMaintenanceResult {
                            account_benefits_json: benefits,
                            reset_scope_key: report.reset_scope_key,
                            account_reset_json: reset.unwrap_or_default(),
                            ..maintenance_success_result(&request)
                        },
                        _ => maintenance_error_result(
                            &request,
                            &AttestedWorkerError::runtime_message(
                                AttestedWorkerRuntimeStatus::AccountBenefitsFailed,
                                "encode account benefits",
                                "serialization failed",
                            ),
                        ),
                    }
                }
                Err(error) => maintenance_error_result(&request, &error),
            }
        }
        WorkerPartnerLlmAccountMaintenanceOperation::Probe => {
            let command = probe_command(&request, upstream_route, request_fingerprint);
            match probe_partner_llm_account_job(
                credentials.as_ref(),
                account_probe.as_ref(),
                status_reporter.as_ref(),
                command,
                progress,
            )
            .await
            {
                Ok(()) => maintenance_success_result(&request),
                Err(error) => maintenance_error_result(&request, &error),
            }
        }
        WorkerPartnerLlmAccountMaintenanceOperation::UsageRefresh => {
            let command = probe_command(&request, upstream_route, request_fingerprint);
            match refresh_partner_llm_account_usage_job(
                credentials.as_ref(),
                account_probe.as_ref(),
                status_reporter.as_ref(),
                command,
            )
            .await
            {
                Ok(probe) => WorkerPartnerLlmAccountMaintenanceResult {
                    request_id: request.request_id.clone(),
                    successful: probe.successful,
                    failure: probe.failure.as_ref().map(UpstreamFailureDecision::to_proto),
                    ..Default::default()
                },
                Err(error) => maintenance_error_result(&request, &error),
            }
        }
        WorkerPartnerLlmAccountMaintenanceOperation::ProfileRefresh => {
            let command = probe_command(&request, upstream_route, request_fingerprint);
            match refresh_partner_llm_account_profile_job(
                credentials.as_ref(),
                account_probe.as_ref(),
                status_reporter.as_ref(),
                command,
                progress,
            )
            .await
            {
                Ok(()) => maintenance_success_result(&request),
                Err(error) => maintenance_error_result(&request, &error),
            }
        }
        WorkerPartnerLlmAccountMaintenanceOperation::RouteMonitor => {
            let _tap = crate::ports::execution_tap::Tap::for_account_test(&request.request_id);
            let result = run_route_monitor(
                credentials.as_ref(),
                completion_upstream.as_ref(),
                RouteMonitorCommand {
                    request_id: request.request_id.clone(),
                    llm_provider_code: request.llm_provider_code.clone(),
                    channel_id: request.channel_id.clone(),
                    partner_llm_account_key: request.partner_llm_account_key.clone(),
                    fence: maintenance_fence(&request),
                    upstream_route,
                    request_fingerprint,
                    model: request.monitor_model.clone(),
                    reasoning_effort: request.monitor_reasoning_effort.clone(),
                    prompt: request.monitor_prompt.clone(),
                    expected: request.monitor_expected.clone(),
                    api_mode: primerouter_core::account::AccountConnectionTestMode::parse(
                        &request.monitor_api_mode,
                    )
                    .unwrap_or(primerouter_core::account::AccountConnectionTestMode::Responses),
                },
                Some(progress),
            )
            .await;
            let receipt = enclave_attested_worker.sign_connection_test_receipt_json(serde_json::json!({
                "requestId": request.request_id,
                "userId": request.selected_partner_owner_user_id,
                "initiatedByUserId": request.monitor_initiated_by_user_id,
                "accountId": request.credential_registration_id,
                "bindingId": request.binding_id,
                "runtimeConfigRevision": request.runtime_config_revision,
                "attestedWorkerGeneration": request.attested_worker_generation,
                "providerCode": request.llm_provider_code,
                "model": request.monitor_model,
                "reasoningEffort": request.monitor_reasoning_effort,
                "apiMode": request.monitor_api_mode,
                "prompt": request.monitor_prompt,
                "expected": request.monitor_expected,
                "partnerInstanceId": request.selected_partner_instance_id,
                "upstreamRouteMode": request.upstream_route_mode().as_str_name(),
                "issuedAtUnix": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs(),
                "result": &result,
            }));
            let receipt = match receipt {
                Ok(receipt) => receipt,
                Err(error) => return maintenance_error_result(&request, &error),
            };
            WorkerPartnerLlmAccountMaintenanceResult {
                connection_test_receipt_json: receipt,
                request_id: request.request_id.clone(),
                monitor_status: result.status.as_str().to_string(),
                latency_millis: result.latency_millis,
                first_content_latency_millis: result.first_content_latency_millis,
                response_excerpt: result.response_excerpt,
                ping_latency_millis: result.ping_latency_millis.unwrap_or_default(),
                successful: result.status.is_successful(),
                failure: result.failure.as_ref().map(UpstreamFailureDecision::to_proto),
                ..Default::default()
            }
        }
        WorkerPartnerLlmAccountMaintenanceOperation::Unspecified => maintenance_error_result(
            &request,
            &AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::AccountMaintenanceOperationMissing,
                "decode account maintenance control command",
                "maintenance operation is required",
            ),
        ),
    }

    }.instrument(span.clone()).await;
    span.in_scope(|| {
        let failure = result.failure.as_ref();
        tracing::info!(name: "worker.observation", target: crate::application::observation::TARGET,
            observation = "account_job", stage = "account_maintenance", state = "finished",
            successful = result.successful, result = if result.successful { "success" } else { "error" },
            error_code = failure.map(|f| f.canonical_error_code.as_str()).unwrap_or_default(),
            message = failure.map(|f| f.safe_message.as_str()).unwrap_or_default(),
            upstream_status_code = failure.map(|f| f.upstream_status_code).unwrap_or_default(),
            upstream_error_code = failure.map(|f| f.upstream_error_code.as_str()).unwrap_or_default(),
            duration_seconds = started.elapsed().as_secs_f64(), "Account operation finished");
    });
    result
}

fn probe_command(
    request: &WorkerPartnerLlmAccountMaintenanceCommand,
    upstream_route: AttestedWorkerUpstreamRoute,
    request_fingerprint: Option<RequestFingerprintContext>,
) -> ProbePartnerLlmAccountCommand {
    ProbePartnerLlmAccountCommand {
        request_id: request.request_id.clone(),
        llm_provider_code: request.llm_provider_code.clone(),
        channel_id: request.channel_id.clone(),
        partner_llm_account_key: request.partner_llm_account_key.clone(),
        fence: maintenance_fence(request),
        upstream_route,
        request_fingerprint,
        upstream_route_config_revision: request.upstream_route_config_revision,
    }
}

fn maintenance_fence(
    request: &WorkerPartnerLlmAccountMaintenanceCommand,
) -> PartnerCredentialFence {
    PartnerCredentialFence::new(
        request.credential_registration_id.clone(),
        request.binding_id.clone(),
        request.runtime_config_revision,
        request.attested_worker_generation,
    )
}

fn maintenance_upstream_route(
    request: &WorkerPartnerLlmAccountMaintenanceCommand,
) -> AttestedWorkerResult<AttestedWorkerUpstreamRoute> {
    AttestedWorkerUpstreamRoute::new(
        control_upstream_route_mode(request.upstream_route_mode())?,
        request.selected_partner_owner_user_id.clone(),
        request.selected_partner_instance_id.clone(),
    )
}

fn control_upstream_route_mode(
    mode: WorkerControlUpstreamRouteMode,
) -> AttestedWorkerResult<AttestedWorkerUpstreamRouteMode> {
    match mode {
        WorkerControlUpstreamRouteMode::AttestedWorker => {
            Ok(AttestedWorkerUpstreamRouteMode::AttestedWorker)
        }
        WorkerControlUpstreamRouteMode::PartnerUpstream => {
            Ok(AttestedWorkerUpstreamRouteMode::Partner)
        }
        WorkerControlUpstreamRouteMode::Unspecified => Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::UpstreamRouteModeMissing,
            "decode Worker control command",
            "upstream route mode is required",
        )),
    }
}

fn maintenance_success_result(
    request: &WorkerPartnerLlmAccountMaintenanceCommand,
) -> WorkerPartnerLlmAccountMaintenanceResult {
    WorkerPartnerLlmAccountMaintenanceResult {
        request_id: request.request_id.clone(),
        successful: true,
        ..Default::default()
    }
}

fn maintenance_error_result(
    request: &WorkerPartnerLlmAccountMaintenanceCommand,
    error: &AttestedWorkerError,
) -> WorkerPartnerLlmAccountMaintenanceResult {
    crate::application::observation::failure("account.maintenance_error_result", error);
    let decision = ErrorClassifier::classify_worker_error(error);
    WorkerPartnerLlmAccountMaintenanceResult {
        request_id: request.request_id.clone(),
        successful: false,
        failure: Some(decision.to_proto()),
        ..Default::default()
    }
}

fn outcome_result(
    request: WorkerOAuthCredentialRefreshCommand,
    outcome: RefreshPartnerOAuthCredentialOutcome,
) -> WorkerOAuthCredentialRefreshResult {
    match outcome {
        RefreshPartnerOAuthCredentialOutcome::Refreshed {
            payload,
            sync_public_key_b64,
        } => {
            match primerouter_trust::crypto::seal_refresh_result_to_partner_client(
                &sync_public_key_b64,
                &payload.operation_id,
                &payload,
            ) {
                Ok(sealed) => WorkerOAuthCredentialRefreshResult {
                    operation_id: payload.operation_id.clone(),
                    credential_registration_id: payload.credential_registration_id.clone(),
                    binding_id: payload.binding_id.clone(),
                    runtime_config_revision: payload.runtime_config_revision,
                    attested_worker_generation: payload.attested_worker_generation,
                    previous_token_revision: payload.previous_token_revision,
                    token_revision: payload.token_revision,
                    sync_key_id: payload.sync_key_id.clone(),
                    access_token_expires_at_unix: payload.access_token_expires_at_unix,
                    successful: true,
                    sealed_result: Some(WorkerSealedPartnerClientPayload {
                        version: sealed.version,
                        algorithm: sealed.algorithm,
                        ephemeral_public_key_b64: sealed.ephemeral_public_key_b64,
                        nonce_b64: sealed.nonce_b64,
                        ciphertext_b64: sealed.ciphertext_b64,
                        tag_b64: sealed.tag_b64,
                    }),
                    failure: None,
                },
                Err(error) => error_result(
                    &request,
                    &AttestedWorkerError::runtime_cause(
                        AttestedWorkerRuntimeStatus::OAuthRefreshResultSealFailed,
                        "seal OAuth refresh result to Partner Client",
                        ErrorCause::source(error),
                    ),
                ),
            }
        }
        RefreshPartnerOAuthCredentialOutcome::Rejected { failure } => {
            failed_result(&request, failure)
        }
    }
}

fn error_result(
    request: &WorkerOAuthCredentialRefreshCommand,
    error: &AttestedWorkerError,
) -> WorkerOAuthCredentialRefreshResult {
    crate::application::observation::failure("account.error_result", error);
    failed_result(request, ErrorClassifier::classify_worker_error(error))
}

fn failed_result(
    request: &WorkerOAuthCredentialRefreshCommand,
    failure: UpstreamFailureDecision,
) -> WorkerOAuthCredentialRefreshResult {
    WorkerOAuthCredentialRefreshResult {
        operation_id: request.operation_id.clone(),
        credential_registration_id: request.credential_registration_id.clone(),
        binding_id: request.binding_id.clone(),
        runtime_config_revision: request.runtime_config_revision,
        attested_worker_generation: request.attested_worker_generation,
        previous_token_revision: request.expected_token_revision,
        token_revision: request.expected_token_revision,
        sync_key_id: request.expected_sync_key_id.clone(),
        access_token_expires_at_unix: 0,
        successful: false,
        sealed_result: None,
        failure: Some(failure.to_proto()),
    }
}

fn worker_event(config: &AttestedWorkerConfig, event: ControlEvent) -> WorkerControlEvent {
    WorkerControlEvent {
        worker_incarnation_id: config.worker_incarnation_id.clone(),
        event: Some(event),
    }
}

fn control_error(error: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(
        AttestedWorkerRuntimeStatus::OAuthRefreshControlStreamFailed,
        "run Relay Worker control stream",
        error,
    )
}
