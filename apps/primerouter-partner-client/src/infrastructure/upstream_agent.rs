use crate::domain::account_deletion::{
    PartnerAccountDeletionCommand as DomainDeletionCommand, PartnerAccountDeletionResult,
};
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::partner_context::PartnerClientContext;
use crate::domain::upstream_agent::{
    AGENT_RECONNECT_INITIAL_DELAY, PartnerInstanceAccess, PartnerUpstreamConnectTarget,
    next_reconnect_delay, partner_upstream_agent_key, validate_connect_target,
};
use crate::infrastructure::database::PartnerDatabase;
use crate::ports::account_deletion::PartnerAccountDeletionHandler;
use crate::ports::upstream_agent::PartnerUpstreamAgentRuntime;
use primerouter_error_contract::{ApiStatus, FailureRecord, OperationContext};
use primerouter_proto::relay_partner::partner_account_deletion_ack::Result as DeletionAckResult;
use primerouter_proto::relay_partner::partner_upstream_control_command::Command as ControlCommand;
use primerouter_proto::relay_partner::partner_upstream_control_event::Event as ControlEvent;
use primerouter_proto::relay_partner::partner_upstream_control_service_client::PartnerUpstreamControlServiceClient;
use primerouter_proto::relay_partner::partner_upstream_pipe_frame::Frame as PipeFrame;
use primerouter_proto::relay_partner::partner_upstream_pipe_service_client::PartnerUpstreamPipeServiceClient;
use primerouter_proto::relay_partner::{
    PartnerAccountDeletionAck, PartnerAccountDeletionCompleted, PartnerAccountDeletionRejected,
    PartnerAgentHello, PartnerEgressObservation, PartnerProcessStopped, PartnerUpstreamClose,
    PartnerUpstreamConnectResult, PartnerUpstreamControlEvent, PartnerUpstreamData,
    PartnerUpstreamError, PartnerUpstreamHeartbeat, PartnerUpstreamOpenPipeCommand,
    PartnerUpstreamPipeFrame, PartnerUpstreamPipeOpen, PartnerUpstreamPong,
};
use primerouter_transport::grpc::metadata::insert_required_ascii_metadata;
use primerouter_transport::io::connect_tcp_target_with_timeout;
use primerouter_transport::proxy::{
    ProxyEndpoint, ProxyProtocol, ProxyStream, connect_proxy_target,
};
use primerouter_trust::PartnerProxyConfig;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

mod delivery;
mod pipe_observation;
use pipe_observation::PipeObservation;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Notify, mpsc, watch};
use tokio_stream::wrappers::ReceiverStream;
use tonic::Request;

const CONTROL_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(10);
const CONTROL_HEARTBEAT_ACK_TIMEOUT: Duration = Duration::from_secs(20);
const UPSTREAM_TARGET_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_PIPE_FRAME_BYTES: usize = 32 * 1024;

type AgentResult<T> = PartnerClientResult<T>;
type ControlSender = mpsc::Sender<PartnerUpstreamControlEvent>;

#[derive(Debug, Clone)]
struct AgentSession {
    connection_id: String,
    generation: u64,
}

#[derive(Clone)]
pub(crate) struct TonicPartnerUpstreamAgentRuntime {
    deletion_handler: Arc<dyn PartnerAccountDeletionHandler>,
    database: PartnerDatabase,
}

impl TonicPartnerUpstreamAgentRuntime {
    pub(crate) fn new(database: PartnerDatabase) -> Self {
        Self {
            deletion_handler: Arc::new(database.clone()),
            database,
        }
    }
}

impl PartnerUpstreamAgentRuntime for TonicPartnerUpstreamAgentRuntime {
    fn activate_generation(&self, agent_key: String) -> Option<u64> {
        activate_partner_upstream_agent_generation(agent_key)
    }

    fn spawn_agent_generation(&self, config: PartnerClientContext, generation: u64) {
        let deletion_handler = self.deletion_handler.clone();
        let database = self.database.clone();
        let task = tokio::spawn(async move {
            let _generation_guard = GenerationGuard(generation);
            let Some((stop, access, last_error, retry)) = agent_signals(generation) else {
                return;
            };
            let mut reconnect_delay = AGENT_RECONNECT_INITIAL_DELAY;
            while partner_upstream_agent_generation_is_active(generation) && !*stop.borrow() {
                let mut session_established = false;
                let mut retired = false;
                let mut disabled = false;
                match run_partner_upstream_control_once(
                    config.clone(),
                    generation,
                    stop.clone(),
                    deletion_handler.clone(),
                    database.clone(),
                    &access,
                    &last_error,
                    &mut session_established,
                    &mut retired,
                )
                .await
                {
                    Ok(()) if !partner_upstream_agent_generation_is_active(generation) => break,
                    Ok(()) => {
                        pipe_observation::control("ended", "control stream ended; reconnecting");
                        set_last_error(
                            &last_error,
                            Some("Partner control stream ended; reconnecting".to_string()),
                        );
                    }
                    Err(error) => {
                        if !partner_upstream_agent_generation_is_active(generation) {
                            pipe_observation::control("shutdown_failed", &format!("{error:?}"));
                            break;
                        }
                        pipe_observation::control("disconnected", &format!("{error:?}"));
                        set_last_error(&last_error, Some(format_control_stream_error(&error)));
                        disabled = error.error_code() == "PARTNER_CLIENT_INSTANCE_DISABLED";
                        if !disabled && is_terminal_agent_error(&error) {
                            update_instance_access(
                                &access,
                                PartnerInstanceAccess::Unauthorized,
                                &config.user_id,
                            );
                            let mut stop_wait = stop.clone();
                            wait_for_stop(&mut stop_wait).await;
                            break;
                        }
                    }
                };
                if disabled {
                    update_instance_access(
                        &access,
                        PartnerInstanceAccess::Disabled,
                        &config.user_id,
                    );
                    let mut stop_wait = stop.clone();
                    tokio::select! {
                        _ = wait_for_stop(&mut stop_wait) => break,
                        _ = retry.notified() => continue,
                    }
                }
                update_instance_access(
                    &access,
                    PartnerInstanceAccess::Unavailable,
                    &config.user_id,
                );
                if retired {
                    break;
                }
                if session_established {
                    reconnect_delay = AGENT_RECONNECT_INITIAL_DELAY;
                }
                let mut stop_wait = stop.clone();
                let woken_by_retry = tokio::select! {
                    _ = wait_for_stop(&mut stop_wait) => break,
                    _ = retry.notified() => true,
                    _ = tokio::time::sleep(reconnect_delay) => false,
                };
                if woken_by_retry {
                    reconnect_delay = AGENT_RECONNECT_INITIAL_DELAY;
                } else if !session_established {
                    reconnect_delay = next_reconnect_delay(reconnect_delay);
                }
            }
        });
        let mut state = partner_upstream_agent_state()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        state.tasks.retain(|_, task| !task.is_finished());
        if !state.stopping {
            state.tasks.insert(generation, task);
        }
    }
}

async fn run_partner_upstream_control_once(
    config: PartnerClientContext,
    generation: u64,
    mut stop: watch::Receiver<bool>,
    deletion_handler: Arc<dyn PartnerAccountDeletionHandler>,
    database: PartnerDatabase,
    access: &watch::Sender<PartnerInstanceAccess>,
    last_error: &Arc<Mutex<Option<String>>>,
    session_established: &mut bool,
    retired: &mut bool,
) -> AgentResult<()> {
    let observation = crate::infrastructure::egress::observe_direct().await?;
    crate::infrastructure::network_health::observe_initial(&config, observation.clone());
    let (control_lifetime, control_stop) = watch::channel(false);
    let _control_lifetime = ControlLifetime(control_lifetime);
    let tracked =
        primerouter_transport::grpc::channel::connect_control(config.relay_grpc_target.clone())
            .await
            .map_err(|error| control_unavailable(&config, error))?;
    let channel = tracked.channel;
    let _control_transport = ControlTransport {
        target: config.relay_grpc_target.clone(),
        generation: tracked.generation,
    };
    let (sender, receiver) = mpsc::channel(32);
    sender
        .send(hello_event(&config, &observation))
        .await
        .map_err(control_write_error)?;
    let mut request = Request::new(ReceiverStream::new(receiver));
    add_partner_auth(&mut request, &config)?;
    let response = tokio::time::timeout(
        CONTROL_HEARTBEAT_ACK_TIMEOUT,
        PartnerUpstreamControlServiceClient::new(channel.clone()).connect_control(request),
    )
    .await
    .map_err(|_| control_read_timeout("platform did not open the Partner control stream in time"))?
    .map_err(PartnerClientError::from)?;
    let mut inbound = response.into_inner();
    let mut session: Option<AgentSession> = None;
    let mut ack_deadline = tokio::time::Instant::now() + CONTROL_HEARTBEAT_ACK_TIMEOUT;
    while partner_upstream_agent_generation_is_active(generation) && !*stop.borrow() {
        let command = tokio::select! {
            _ = wait_for_stop(&mut stop) => break,
            _ = tokio::time::sleep_until(ack_deadline) => {
                return Err(control_read_timeout("platform stopped acknowledging Partner heartbeats; reconnecting"));
            }
            command = inbound.message() => command.map_err(PartnerClientError::from)?,
        };
        let Some(command) = command else { break };
        match command.command {
            Some(ControlCommand::Ready(_)) => {
                let active = AgentSession {
                    connection_id: command.connection_id,
                    generation: command.generation,
                };
                start_heartbeat(
                    config.clone(),
                    active.clone(),
                    sender.clone(),
                    generation,
                    stop.clone(),
                    control_stop.clone(),
                    observation.clone(),
                );
                session = Some(active);
                *session_established = true;
                set_last_error(last_error, None);
                access.send_replace(PartnerInstanceAccess::Available);
                crate::infrastructure::account_events::wake();
                crate::infrastructure::coordination::request_worker_recovery_reconciliation(
                    &config.user_id,
                );
                ack_deadline = tokio::time::Instant::now() + CONTROL_HEARTBEAT_ACK_TIMEOUT;
            }
            Some(ControlCommand::HeartbeatAck(_)) => {
                require_command_session(&command.connection_id, command.generation, &session)?;
                ack_deadline = tokio::time::Instant::now() + CONTROL_HEARTBEAT_ACK_TIMEOUT;
            }
            Some(ControlCommand::StoppedAck(_)) => {
                require_command_session(&command.connection_id, command.generation, &session)?;
                *retired = true;
                break;
            }
            Some(ControlCommand::OpenPipe(open)) => {
                let active =
                    require_command_session(&command.connection_id, command.generation, &session)?;
                let config = config.clone();
                let database = database.clone();
                let stop = stop.clone();
                tokio::spawn(async move {
                    let mut observation = PipeObservation::new(&active, &open);
                    let result =
                        run_partner_pipe(config, database, active, open, stop, &mut observation)
                            .await;
                    if let Err(error) = observation.finish(&result).await {
                        tracing::warn!(%error, "Partner pipe termination log could not be persisted");
                    }
                });
            }
            Some(ControlCommand::Drain(_)) => {
                require_command_session(&command.connection_id, command.generation, &session)?;
                *retired = true;
                pipe_observation::control(
                    "draining",
                    "control generation replaced; existing pipes retained",
                );
                // Relay retires this control generation after drain. Existing pipes
                // have independent ownership and finish through their own protocol.
            }
            Some(ControlCommand::DeleteAccount(delete)) => {
                let active =
                    require_command_session(&command.connection_id, command.generation, &session)?;
                let domain_command = deletion_command(&delete)?;
                let handler = deletion_handler.clone();
                let config = config.clone();
                let sender = sender.clone();
                let mut deletion_lifetime = control_stop.clone();
                tokio::spawn(async move {
                    let deletion = tokio::task::spawn_blocking(move || {
                        let result = handler.delete_exact(&config, &domain_command);
                        (domain_command, result)
                    })
                    .await;
                    match deletion {
                        Ok((command, Ok(result))) => {
                            let event = match deletion_ack_event(&active, command, result) {
                                Ok(event) => event,
                                Err(error) => {
                                    tracing::warn!(
                                        %error,
                                        "local account deletion acknowledgement could not be encoded"
                                    );
                                    return;
                                }
                            };
                            tokio::select! {
                                _ = deletion_lifetime.changed() => {},
                                sent = sender.send(event) => {
                                    if let Err(error) = sent {
                                        tracing::warn!(%error, "local account deletion completed after control stream closed");
                                    }
                                }
                            }
                        }
                        Ok((_, Err(error))) => {
                            tracing::warn!(%error, "local account deletion will be retried")
                        }
                        Err(error) => tracing::warn!(
                            %error,
                            "local account deletion task failed and will be retried"
                        ),
                    }
                });
            }
            None => {
                return Err(PartnerClientError::new(
                    PartnerClientApiStatus::UpstreamAgentAuthenticationInvalid,
                    "partner upstream control command payload is missing",
                ));
            }
        }
    }
    let process_stopping = partner_upstream_agent_state()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .stopping;
    if process_stopping && let Some(session) = session.as_ref() {
        tokio::time::timeout(CONTROL_HEARTBEAT_ACK_TIMEOUT, async {
            sender
                .send(PartnerUpstreamControlEvent {
                    connection_id: session.connection_id.clone(),
                    generation: session.generation,
                    event: Some(ControlEvent::Stopped(PartnerProcessStopped {})),
                })
                .await
                .map_err(control_write_error)?;
            loop {
                let command = inbound
                    .message()
                    .await
                    .map_err(PartnerClientError::from)?
                    .ok_or_else(|| {
                        PartnerClientError::from(tonic::Status::unavailable(
                            "Partner control ended before process-stop acknowledgment",
                        ))
                    })?;
                require_command_session(
                    &command.connection_id,
                    command.generation,
                    &Some(session.clone()),
                )?;
                if matches!(command.command, Some(ControlCommand::StoppedAck(_))) {
                    break;
                }
            }
            AgentResult::Ok(())
        })
        .await
        .map_err(|_| control_read_timeout("platform did not acknowledge Partner process stop"))??;
        pipe_observation::control("stopped", "original process pipes ended before exit");
    }
    Ok(())
}

fn control_read_timeout(message: &str) -> PartnerClientError {
    PartnerClientError::new(
        PartnerClientApiStatus::UpstreamAgentStreamReadFailed,
        message,
    )
}

fn deletion_command(
    command: &primerouter_proto::relay_partner::PartnerAccountDeletionCommand,
) -> AgentResult<DomainDeletionCommand> {
    if command.operation_id.trim().is_empty()
        || command.credential_registration_id.trim().is_empty()
        || command.runtime_config_revision == 0
        || command.runtime_config_revision_id.trim().is_empty()
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::UpstreamAgentAuthenticationInvalid,
            "PrimeRouter sent an incomplete account deletion fence",
        ));
    }
    Ok(DomainDeletionCommand {
        operation_id: command.operation_id.clone(),
        credential_registration_id: command.credential_registration_id.clone(),
        runtime_config_revision: command.runtime_config_revision,
        runtime_config_revision_id: command.runtime_config_revision_id.clone(),
    })
}

fn deletion_ack_event(
    session: &AgentSession,
    command: DomainDeletionCommand,
    result: PartnerAccountDeletionResult,
) -> AgentResult<PartnerUpstreamControlEvent> {
    let result = match result {
        PartnerAccountDeletionResult::Completed => {
            DeletionAckResult::Completed(PartnerAccountDeletionCompleted {})
        }
        PartnerAccountDeletionResult::Rejected { status } => {
            let failure =
                FailureRecord::new(status.descriptor().identity()).context(OperationContext {
                    operation: "ACCOUNT_DELETION".into(),
                    phase: Some("REJECT".into()),
                    request_id: None,
                    attempt_id: None,
                });
            DeletionAckResult::Rejected(PartnerAccountDeletionRejected {
                failure_json: serde_json::to_string(&failure).map_err(|error| {
                    PartnerClientError::new(
                        PartnerClientApiStatus::UpstreamAgentStreamWriteFailed,
                        PartnerClientApiStatus::UpstreamAgentStreamWriteFailed.message(),
                    )
                    .with_source(error)
                })?,
            })
        }
    };
    Ok(PartnerUpstreamControlEvent {
        connection_id: session.connection_id.clone(),
        generation: session.generation,
        event: Some(ControlEvent::DeletionAck(PartnerAccountDeletionAck {
            operation_id: command.operation_id,
            credential_registration_id: command.credential_registration_id,
            runtime_config_revision: command.runtime_config_revision,
            runtime_config_revision_id: command.runtime_config_revision_id,
            result: Some(result),
        })),
    })
}

async fn run_partner_pipe(
    config: PartnerClientContext,
    database: PartnerDatabase,
    session: AgentSession,
    open: PartnerUpstreamOpenPipeCommand,
    mut stop: watch::Receiver<bool>,
    observation: &mut PipeObservation,
) -> AgentResult<String> {
    let logical = delivery::open(&config, &session, &open.pipe_id).await?;
    let sender = logical.outbound;
    let mut inbound = logical.inbound;
    let validated = match validate_open_pipe(&database, &config, &open).await {
        Ok(validated) => validated,
        Err(error) => {
            observation.ended("connect_failed", Some(format!("{error:?}")));
            send_terminal_pipe_frame(
                sender,
                connect_result_frame(&session, &open.pipe_id, Some(&error)),
            )
            .await?;
            return Err(error);
        }
    };
    let stream = match connect_partner_target(
        &open,
        validated.proxy.as_ref(),
        validated.allow_private_target,
    )
    .await
    {
        Ok(stream) => {
            sender
                .send(connect_result_frame(&session, &open.pipe_id, None))
                .await
                .map_err(control_write_error)?;
            stream
        }
        Err(error) => {
            observation.ended("connect_failed", Some(format!("{error:?}")));
            send_terminal_pipe_frame(
                sender,
                connect_result_frame(&session, &open.pipe_id, Some(&error)),
            )
            .await?;
            return Err(error);
        }
    };
    let (mut reader, mut writer) = tokio::io::split(stream);
    let upload_sender = sender.clone();
    let upload_observation = observation.clone();
    let upload_session = session.clone();
    let upload_pipe = open.pipe_id.clone();
    let upload = async move {
        while let Some(frame) = inbound.recv().await {
            let frame = frame.map_err(PartnerClientError::from)?;
            validate_pipe_frame_session(&frame, &upload_session, &upload_pipe)?;
            match frame.frame {
                Some(PipeFrame::Data(data)) => {
                    upload_observation.relay_received(data.payload.len());
                    if let Err(source) = writer.write_all(&data.payload).await {
                        let error = PartnerClientError::new(
                            PartnerClientApiStatus::UpstreamPipeWriteFailed,
                            format!("write upstream target: {source}"),
                        )
                        .with_source(source);
                        upload_observation
                            .ended("upstream_write_error", Some(format!("{error:?}")));
                        send_terminal_pipe_frame(
                            upload_sender,
                            error_frame(&upload_session, &upload_pipe, &error),
                        )
                        .await?;
                        return Err(error);
                    }
                }
                Some(PipeFrame::Ping(ping)) => {
                    upload_sender
                        .send(pipe_frame(
                            &upload_session,
                            &upload_pipe,
                            PipeFrame::Pong(PartnerUpstreamPong { nonce: ping.nonce }),
                        ))
                        .await
                        .map_err(control_write_error)?;
                }
                Some(PipeFrame::Close(close)) => return Ok(format!("relay_close: {close:?}")),
                Some(PipeFrame::Error(error)) => return Ok(format!("relay_error: {error:?}")),
                _ => {
                    return Err(PartnerClientError::new(
                        PartnerClientApiStatus::UpstreamAgentAuthenticationInvalid,
                        "Relay sent an invalid business frame on a partner upstream pipe",
                    ));
                }
            }
        }
        Ok("relay_eof".to_string())
    };
    let download_observation = observation.clone();
    let download = async move {
        let mut buffer = vec![0_u8; MAX_PIPE_FRAME_BYTES];
        loop {
            match reader.read(&mut buffer).await {
                Ok(0) => {
                    download_observation.ended("upstream_eof", None);
                    send_terminal_pipe_frame(
                        sender,
                        close_frame(&session, &open.pipe_id, "upstream target closed"),
                    )
                    .await?;
                    return Ok("upstream_eof".to_string());
                }
                Ok(count) => {
                    download_observation.upstream_received(count);
                    sender
                        .send(data_frame(
                            &session,
                            &open.pipe_id,
                            buffer[..count].to_vec(),
                        ))
                        .await
                        .map_err(control_write_error)?;
                }
                Err(source) => {
                    let error = PartnerClientError::new(
                        PartnerClientApiStatus::UpstreamPipeReadFailed,
                        format!("read upstream target: {source}"),
                    )
                    .with_source(source);
                    download_observation.ended("upstream_read_error", Some(format!("{error:?}")));
                    send_terminal_pipe_frame(sender, error_frame(&session, &open.pipe_id, &error))
                        .await?;
                    return Err(error);
                }
            }
        }
    };
    tokio::select! {
        _ = wait_for_stop(&mut stop) => Ok("local_stop".into()),
        result = upload => result,
        result = download => result,
    }
}

// The delivery driver owns terminal retransmission until the peer accepts it;
// dropping a business pump no longer cancels its queued terminal RPC frame.
async fn send_terminal_pipe_frame(
    sender: mpsc::Sender<PartnerUpstreamPipeFrame>,
    terminal: PartnerUpstreamPipeFrame,
) -> AgentResult<()> {
    sender.send(terminal).await.map_err(control_write_error)
}

async fn connect_partner_target(
    open: &PartnerUpstreamOpenPipeCommand,
    proxy: Option<&PartnerProxyConfig>,
    allow_private_target: bool,
) -> AgentResult<ProxyStream> {
    if let Some(proxy) = proxy {
        let endpoint = ProxyEndpoint {
            protocol: match proxy.protocol {
                primerouter_trust::PartnerProxyProtocol::Http => ProxyProtocol::Http,
                primerouter_trust::PartnerProxyProtocol::Https => ProxyProtocol::Https,
                primerouter_trust::PartnerProxyProtocol::Socks5 => ProxyProtocol::Socks5,
                primerouter_trust::PartnerProxyProtocol::Socks5h => ProxyProtocol::Socks5h,
            },
            host: proxy.host.clone(),
            port: proxy.port,
            username: proxy.username.clone(),
            password: proxy.password.clone(),
        };
        let result = tokio::time::timeout(
            UPSTREAM_TARGET_CONNECT_TIMEOUT,
            connect_proxy_target(
                &endpoint,
                &open.target_host,
                open.target_port as u16,
                UPSTREAM_TARGET_CONNECT_TIMEOUT,
            ),
        )
        .await
        .map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "Partner proxy tunnel establishment timed out",
            )
        })
        .and_then(|result| result);
        // Proxy negotiation is local; only target bytes enter the Relay pipe.
        return result
            .map(|(stream, _tcp_entry_millis)| stream)
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::UpstreamTargetConnectionFailed,
                    "connect upstream through bound Partner proxy failed",
                )
                .with_source(error)
            });
    }
    if !allow_private_target {
        let target_port = u16::try_from(open.target_port).map_err(|_| {
            PartnerClientError::new(
                PartnerClientApiStatus::UpstreamTargetResolutionFailed,
                "upstream target port is invalid",
            )
        })?;
        let validated_addrs =
            primerouter_transport::ssrf::resolve_and_validate_client_host_port(
                &open.target_host,
                target_port,
            )
            .await
            .map_err(|error| {
                let status = if error.code()
                    == primerouter_transport::error::TransportErrorCode::UpstreamSsrfAddressBlocked
                {
                    PartnerClientApiStatus::UpstreamTargetResolutionFailed
                } else {
                    PartnerClientApiStatus::UpstreamTargetConnectionFailed
                };
                PartnerClientError::new(status, format!("resolve upstream target: {error}"))
                    .with_local_error(error)
            })?;
        return primerouter_transport::ssrf::connect_validated_tcp(
            &validated_addrs,
            UPSTREAM_TARGET_CONNECT_TIMEOUT,
        )
        .await
        .map(|stream| Box::new(stream) as ProxyStream)
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::UpstreamTargetConnectionFailed,
                format!("connect upstream target: {error}"),
            )
            .with_local_error(error)
        });
    }
    let target = if open.target_host.contains(':') && !open.target_host.starts_with('[') {
        format!("[{}]:{}", open.target_host, open.target_port)
    } else {
        format!("{}:{}", open.target_host, open.target_port)
    };
    connect_tcp_target_with_timeout(&target, UPSTREAM_TARGET_CONNECT_TIMEOUT)
        .await
        .map(|stream| Box::new(stream) as ProxyStream)
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::UpstreamTargetConnectionFailed,
                format!("connect upstream target: {error}"),
            )
            .with_local_error(error)
        })
}

pub(crate) fn is_terminal_agent_error(error: &PartnerClientError) -> bool {
    crate::domain::upstream_agent::is_terminal_partner_auth_error(error)
}

fn format_control_stream_error(error: &PartnerClientError) -> String {
    if let Some(remote) = error.remote_error() {
        let code = remote.error_code().trim();
        let message = remote.message().trim();
        if !code.is_empty() && !message.is_empty() {
            return format!("{code}: {message}");
        }
        if !message.is_empty() {
            return message.to_string();
        }
        if !code.is_empty() {
            return code.to_string();
        }
    }
    let code = error.error_code().trim();
    let message = error.diagnostic_message().trim();
    if !code.is_empty() && !message.is_empty() && !message.contains(code) {
        format!("{code}: {message}")
    } else if !message.is_empty() {
        message.to_string()
    } else {
        error.to_string()
    }
}

fn set_last_error(slot: &Arc<Mutex<Option<String>>>, next: Option<String>) {
    if let Ok(mut guard) = slot.lock() {
        *guard = next;
    }
}

fn require_command_session(
    connection_id: &str,
    generation: u64,
    session: &Option<AgentSession>,
) -> AgentResult<AgentSession> {
    session
        .as_ref()
        .filter(|active| active.connection_id == connection_id && active.generation == generation)
        .cloned()
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::UpstreamAgentConnectBeforeReady,
                "partner upstream command does not match the active control session",
            )
        })
}

struct ValidatedOpenPipe {
    proxy: Option<PartnerProxyConfig>,
    allow_private_target: bool,
}

async fn validate_open_pipe(
    database: &PartnerDatabase,
    config: &PartnerClientContext,
    open: &PartnerUpstreamOpenPipeCommand,
) -> AgentResult<ValidatedOpenPipe> {
    validate_connect_target(&PartnerUpstreamConnectTarget {
        pipe_id: open.pipe_id.clone(),
        target_host: open.target_host.clone(),
        target_port: open.target_port,
    })?;
    if open
        .target_host
        .chars()
        .any(|value| value.is_whitespace() || value.is_control())
        || (url::Host::parse(&open.target_host).is_err()
            && open.target_host.parse::<IpAddr>().is_err())
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::UpstreamTargetResolutionFailed,
            "upstream target host syntax is invalid",
        ));
    }
    let mut authorized_proxy = None;
    if !open.proxy_id.is_empty() {
        let denied = || {
            PartnerClientError::new(
                PartnerClientApiStatus::UpstreamAgentAuthenticationInvalid,
                "partner proxy target does not match an active local account binding",
            )
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| {
                PartnerClientError::new(
                    PartnerClientApiStatus::EgressClockReadFailed,
                    PartnerClientApiStatus::EgressClockReadFailed.message(),
                )
                .with_source(error)
            })?
            .as_secs();
        let db = database.clone();
        let user_id = config.user_id.clone();
        let credential_registration_id = open.credential_registration_id.clone();
        let runtime_config_revision = open.runtime_config_revision;
        let proxies = tokio::task::spawn_blocking(move || {
            db.bound_partner_proxy_configs_for_binding(
                &user_id,
                &credential_registration_id,
                runtime_config_revision,
            )
        })
        .await
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::ProxyStoreReadFailed,
                format!("partner proxy binding lookup task failed: {error}"),
            )
            .with_source(error)
        })?
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidInput {
                denied()
            } else {
                PartnerClientError::new(
                    PartnerClientApiStatus::ProxyStoreReadFailed,
                    format!("partner proxy binding lookup failed: {error}"),
                )
                .with_source(error)
            }
        })?;
        let mut resolution_error = None;
        for proxy in proxies {
            match proxy.effective_proxy(now) {
                Ok(Some(effective)) if effective.proxy_id == open.proxy_id => {
                    authorized_proxy = Some(effective.clone());
                    break;
                }
                Ok(_) => {}
                Err(error) => {
                    if resolution_error.is_none() {
                        resolution_error = Some(error);
                    }
                }
            }
        }
        if authorized_proxy.is_none() {
            if let Some(error) = resolution_error {
                return Err(PartnerClientError::new(
                    PartnerClientApiStatus::ProxyStoreReadFailed,
                    format!("partner proxy binding resolution failed: {error}"),
                )
                .with_source(error));
            }
            return Err(denied());
        }
    }
    let normalized_host = open
        .target_host
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let is_egress_diagnostic =
        open.target_port == 443 && matches!(normalized_host.as_str(), "ipwho.is" | "api.ip.sb");
    let mut allow_private_target = false;
    if !is_egress_diagnostic {
        let target_port = u16::try_from(open.target_port).map_err(|_| {
            PartnerClientError::new(
                PartnerClientApiStatus::UpstreamTargetResolutionFailed,
                "upstream target port is invalid",
            )
        })?;
        let db = database.clone();
        let user_id = config.user_id.clone();
        let credential_registration_id = open.credential_registration_id.clone();
        let runtime_config_revision = open.runtime_config_revision;
        let allowlist = tokio::task::spawn_blocking(move || {
            db.bound_allowed_upstream_domains_for_binding(
                &user_id,
                &credential_registration_id,
                runtime_config_revision,
            )
        })
        .await
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::LocalAccountStoreReadFailed,
                format!("allowed upstream domain lookup task failed: {error}"),
            )
            .with_source(error)
        })?
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidInput {
                PartnerClientError::new(
                    PartnerClientApiStatus::UpstreamAgentAuthenticationInvalid,
                    "upstream pipe binding fence is missing or invalid",
                )
            } else {
                PartnerClientError::new(
                    PartnerClientApiStatus::LocalAccountStoreReadFailed,
                    format!("allowed upstream domain lookup failed: {error}"),
                )
                .with_source(error)
            }
        })?
        .ok_or_else(|| {
            PartnerClientError::new(
                PartnerClientApiStatus::UpstreamAgentAuthenticationInvalid,
                "upstream pipe binding does not match an active local account allowlist",
            )
        })?;
        if !allowlist.exact_hosts && target_port != 443 {
            return Err(PartnerClientError::new(
                PartnerClientApiStatus::TeeTrustPolicyDenied,
                format!(
                    "partner pipe target port {target_port} is rejected; only port 443 is allowed"
                ),
            ));
        }
        primerouter_trust::domain_allowlist::allows_host_port(
            &open.target_host,
            target_port,
            &allowlist.domains,
            allowlist.exact_hosts,
        )
        .map_err(|error| {
            PartnerClientError::new(
                PartnerClientApiStatus::TeeTrustPolicyDenied,
                format!("partner pipe target rejected by allowed upstream domains: {error}"),
            )
        })?;
        allow_private_target = allowlist.allow_private_target;
    }
    Ok(ValidatedOpenPipe {
        proxy: authorized_proxy,
        allow_private_target,
    })
}

fn validate_pipe_frame_session(
    frame: &PartnerUpstreamPipeFrame,
    session: &AgentSession,
    pipe_id: &str,
) -> AgentResult<()> {
    if frame.connection_id != session.connection_id
        || frame.generation != session.generation
        || frame.pipe_id != pipe_id
    {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::UpstreamAgentAuthenticationInvalid,
            "partner upstream pipe frame does not match its session fence",
        ));
    }
    Ok(())
}

fn hello_event(
    config: &PartnerClientContext,
    observation: &primerouter_core::egress::EgressObservation,
) -> PartnerUpstreamControlEvent {
    PartnerUpstreamControlEvent {
        connection_id: String::new(),
        generation: 0,
        event: Some(ControlEvent::Hello(PartnerAgentHello {
            partner_instance_id: config.client_instance_id.clone(),
            egress: Some(egress_frame(observation)),
            operating_system: config.client_operating_system.clone(),
            architecture: config.client_architecture.clone(),
            client_version: config.client_version.clone(),
            process_instance_id: process_instance_id().to_owned(),
        })),
    }
}

fn heartbeat_event(
    session: &AgentSession,
    observation: Option<&primerouter_core::egress::EgressObservation>,
) -> PartnerUpstreamControlEvent {
    PartnerUpstreamControlEvent {
        connection_id: session.connection_id.clone(),
        generation: session.generation,
        event: Some(ControlEvent::Heartbeat(PartnerUpstreamHeartbeat {
            egress: observation.map(egress_frame),
        })),
    }
}

fn connect_result_frame(
    session: &AgentSession,
    pipe_id: &str,
    error: Option<&PartnerClientError>,
) -> PartnerUpstreamPipeFrame {
    let status = error.map(PartnerClientError::status);
    pipe_frame(
        session,
        pipe_id,
        PipeFrame::ConnectResult(PartnerUpstreamConnectResult {
            pipe_id: pipe_id.to_string(),
            successful: error.is_none(),
            message: status
                .map(ApiStatus::message)
                .unwrap_or_default()
                .to_string(),
            error_code: status
                .map(ApiStatus::error_code)
                .unwrap_or_default()
                .to_string(),
            biz_code: status.map(ApiStatus::biz_code).unwrap_or_default(),
            http_code: status
                .map(ApiStatus::http_code)
                .map(u32::from)
                .unwrap_or_default(),
            partner_connection_id: String::new(),
            partner_generation: 0,
        }),
    )
}

fn data_frame(session: &AgentSession, pipe_id: &str, payload: Vec<u8>) -> PartnerUpstreamPipeFrame {
    pipe_frame(
        session,
        pipe_id,
        PipeFrame::Data(PartnerUpstreamData {
            pipe_id: pipe_id.to_string(),
            payload,
        }),
    )
}

fn close_frame(session: &AgentSession, pipe_id: &str, reason: &str) -> PartnerUpstreamPipeFrame {
    pipe_frame(
        session,
        pipe_id,
        PipeFrame::Close(PartnerUpstreamClose {
            pipe_id: pipe_id.to_string(),
            reason: reason.to_string(),
            error_code: String::new(),
            biz_code: 0,
            http_code: 0,
        }),
    )
}

fn error_frame(
    session: &AgentSession,
    pipe_id: &str,
    error: &PartnerClientError,
) -> PartnerUpstreamPipeFrame {
    let status = error.status();
    pipe_frame(
        session,
        pipe_id,
        PipeFrame::Error(PartnerUpstreamError {
            pipe_id: pipe_id.to_string(),
            message: status.message().to_string(),
            error_code: status.error_code().to_string(),
            biz_code: status.biz_code(),
            http_code: u32::from(status.http_code()),
        }),
    )
}

fn pipe_frame(session: &AgentSession, pipe_id: &str, frame: PipeFrame) -> PartnerUpstreamPipeFrame {
    PartnerUpstreamPipeFrame {
        connection_id: session.connection_id.clone(),
        generation: session.generation,
        pipe_id: pipe_id.to_string(),
        frame: Some(frame),
        ..Default::default()
    }
}

fn start_heartbeat(
    config: PartnerClientContext,
    session: AgentSession,
    sender: ControlSender,
    generation: u64,
    mut stop: watch::Receiver<bool>,
    mut control_stop: watch::Receiver<bool>,
    initial_observation: primerouter_core::egress::EgressObservation,
) {
    tokio::spawn(async move {
        let mut last_sent_observation = initial_observation.verified_at_unix_millis;
        while partner_upstream_agent_generation_is_active(generation) && !*stop.borrow() {
            tokio::select! {
                _ = wait_for_stop(&mut stop) => break,
                _ = control_stop.changed() => break,
                _ = tokio::time::sleep(CONTROL_HEARTBEAT_INTERVAL) => {}
            }
            crate::infrastructure::network_health::refresh_if_due(&config);
            let refreshed = crate::infrastructure::network_health::snapshot(&config)
                .and_then(|value| value.egress)
                .filter(|value| value.verified_at_unix_millis > last_sent_observation);
            if let Some(value) = &refreshed {
                last_sent_observation = value.verified_at_unix_millis;
            }
            if sender
                .send(heartbeat_event(&session, refreshed.as_ref()))
                .await
                .is_err()
            {
                break;
            }
        }
    });
}

struct ControlTransport {
    target: String,
    generation: u64,
}
impl Drop for ControlTransport {
    fn drop(&mut self) {
        primerouter_transport::grpc::channel::retire_control(&self.target, self.generation);
    }
}

struct ControlLifetime(watch::Sender<bool>);

impl Drop for ControlLifetime {
    fn drop(&mut self) {
        self.0.send_replace(true);
    }
}

fn egress_frame(
    observation: &primerouter_core::egress::EgressObservation,
) -> PartnerEgressObservation {
    PartnerEgressObservation {
        observed_exit_ip: observation.ip.clone(),
        observed_exit_country: observation.country_code.clone(),
        observed_exit_region: observation.region.clone(),
        observed_exit_timezone: observation.timezone.clone(),
        verified_at_unix_millis: observation.verified_at_unix_millis,
    }
}

fn add_partner_auth<T>(request: &mut Request<T>, config: &PartnerClientContext) -> AgentResult<()> {
    let key = config.partner_api_key.trim();
    insert_required_ascii_metadata(request, "partner-api-key", key, metadata_error)?;
    insert_required_ascii_metadata(
        request,
        "x-primerouter-tee-profile",
        config.attestation_verifier.tee_profile().as_wire_name(),
        metadata_error,
    )
}

fn metadata_error(name: &'static str, reason: String) -> PartnerClientError {
    PartnerClientError::new(
        PartnerClientApiStatus::UpstreamAgentAuthenticationInvalid,
        format!("invalid partner upstream metadata {name}: {reason}"),
    )
}

fn control_unavailable(
    config: &PartnerClientContext,
    error: impl std::fmt::Display,
) -> PartnerClientError {
    PartnerClientError::new(
        PartnerClientApiStatus::UpstreamAgentUnavailable,
        format!(
            "connect partner upstream control target {}: {error}",
            config.relay_grpc_target
        ),
    )
}

fn control_write_error(error: impl std::fmt::Display) -> PartnerClientError {
    PartnerClientError::new(
        PartnerClientApiStatus::UpstreamAgentStreamWriteFailed,
        format!("write partner upstream gRPC stream: {error}"),
    )
}

struct GenerationGuard(u64);

impl Drop for GenerationGuard {
    fn drop(&mut self) {
        let mut state = partner_upstream_agent_state()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .active_generations
            .retain(|_, active| active.generation != self.0);
    }
}

async fn wait_for_stop(stop: &mut watch::Receiver<bool>) {
    if *stop.borrow_and_update() {
        return;
    }
    loop {
        match stop.changed().await {
            Ok(()) => {
                if *stop.borrow_and_update() {
                    return;
                }
            }
            Err(_) => {
                if *stop.borrow() {
                    return;
                }
                // Sender dropped without signaling stop (e.g. control generation drained);
                // allow existing in-flight pipes to finish through their own protocol.
                std::future::pending::<()>().await;
            }
        }
    }
}

#[derive(Debug, Default)]
struct AgentRuntimeState {
    active_generations: HashMap<String, AgentGeneration>,
    next_generation: u64,
    tasks: HashMap<u64, tokio::task::JoinHandle<()>>,
    stopping: bool,
}

fn process_instance_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| uuid::Uuid::now_v7().to_string())
}

pub(crate) async fn shutdown_agents() {
    let tasks = {
        let mut state = partner_upstream_agent_state()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        state.stopping = true;
        for agent in state.active_generations.values() {
            agent.stop.send_replace(true);
        }
        state.active_generations.clear();
        std::mem::take(&mut state.tasks)
    };
    for (_, task) in tasks {
        if let Err(error) = task.await {
            pipe_observation::control("shutdown_failed", &error.to_string());
        }
    }
}

#[derive(Debug)]
struct AgentGeneration {
    agent_key: String,
    generation: u64,
    stop: watch::Sender<bool>,
    access: watch::Sender<PartnerInstanceAccess>,
    last_error: Arc<Mutex<Option<String>>>,
    retry: Arc<Notify>,
}

fn partner_upstream_agent_state() -> &'static Mutex<AgentRuntimeState> {
    static STATE: OnceLock<Mutex<AgentRuntimeState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(AgentRuntimeState::default()))
}

fn activate_partner_upstream_agent_generation(agent_key: String) -> Option<u64> {
    let mut state = partner_upstream_agent_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.stopping {
        return None;
    }
    let runtime_identity = agent_key
        .rsplit_once('\u{1f}')
        .map(|(identity, _)| identity)
        .unwrap_or(agent_key.as_str())
        .to_string();
    if state
        .active_generations
        .get(&runtime_identity)
        .is_some_and(|active| {
            active.agent_key == agent_key
                && *active.access.borrow() != PartnerInstanceAccess::Unauthorized
        })
    {
        return None;
    }
    state.next_generation = state.next_generation.saturating_add(1);
    let generation = state.next_generation;
    if let Some(replaced) = state.active_generations.insert(
        runtime_identity,
        AgentGeneration {
            agent_key,
            generation,
            stop: watch::channel(false).0,
            access: watch::channel(PartnerInstanceAccess::Checking).0,
            last_error: Arc::new(Mutex::new(None)),
            retry: Arc::new(Notify::new()),
        },
    ) {
        replaced.stop.send_replace(true);
    }
    Some(generation)
}

fn partner_upstream_agent_generation_is_active(generation: u64) -> bool {
    partner_upstream_agent_state()
        .lock()
        .map(|state| {
            state
                .active_generations
                .values()
                .any(|active| active.generation == generation)
        })
        .unwrap_or(false)
}

fn agent_signals(
    generation: u64,
) -> Option<(
    watch::Receiver<bool>,
    watch::Sender<PartnerInstanceAccess>,
    Arc<Mutex<Option<String>>>,
    Arc<Notify>,
)> {
    partner_upstream_agent_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .active_generations
        .values()
        .find(|active| active.generation == generation)
        .map(|active| {
            (
                active.stop.subscribe(),
                active.access.clone(),
                active.last_error.clone(),
                active.retry.clone(),
            )
        })
}

fn agent_key(config: &PartnerClientContext) -> String {
    partner_upstream_agent_key(
        &config.relay_grpc_target,
        &config.user_id,
        &config.client_instance_id,
        &config.partner_api_key,
    )
}

fn update_instance_access(
    access: &watch::Sender<PartnerInstanceAccess>,
    next: PartnerInstanceAccess,
    user_id: &str,
) {
    if access.send_if_modified(|current| {
        let changed = *current != next;
        *current = next;
        changed
    }) {
        crate::infrastructure::account_events::wake();
        crate::infrastructure::coordination::request_partner_reconciliation(user_id);
    }
}

fn unavailable_access_sender() -> &'static watch::Sender<PartnerInstanceAccess> {
    static UNAVAILABLE: OnceLock<watch::Sender<PartnerInstanceAccess>> = OnceLock::new();
    UNAVAILABLE.get_or_init(|| watch::channel(PartnerInstanceAccess::Unavailable).0)
}

pub(crate) fn partner_instance_access(
    config: &PartnerClientContext,
) -> watch::Receiver<PartnerInstanceAccess> {
    let key = agent_key(config);
    partner_upstream_agent_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .active_generations
        .values()
        .find(|active| active.agent_key == key)
        .map(|active| active.access.subscribe())
        .unwrap_or_else(|| unavailable_access_sender().subscribe())
}

pub(crate) fn partner_control_stream_status(
    config: &PartnerClientContext,
) -> (PartnerInstanceAccess, Option<String>) {
    let key = agent_key(config);
    partner_upstream_agent_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .active_generations
        .values()
        .find(|active| active.agent_key == key)
        .map(|active| {
            let status = *active.access.borrow();
            let error = active
                .last_error
                .lock()
                .ok()
                .and_then(|guard| guard.clone());
            (status, error)
        })
        .unwrap_or((PartnerInstanceAccess::Unavailable, None))
}

pub(crate) fn mark_partner_instance_unauthorized(
    config: &PartnerClientContext,
    error_message: impl Into<String>,
) {
    let key = agent_key(config);
    let target = partner_upstream_agent_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .active_generations
        .values()
        .find(|active| active.agent_key == key)
        .map(|active| (active.access.clone(), active.last_error.clone()));
    if let Some((access, last_error)) = target {
        set_last_error(&last_error, Some(error_message.into()));
        update_instance_access(
            &access,
            PartnerInstanceAccess::Unauthorized,
            &config.user_id,
        );
    }
}

pub(crate) fn recheck_partner_instance_access(config: &PartnerClientContext) {
    let key = agent_key(config);
    let woke = {
        let state = partner_upstream_agent_state()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(agent) = state
            .active_generations
            .values()
            .find(|agent| agent.agent_key == key)
            && agent.access.send_if_modified(|access| {
                if !matches!(
                    *access,
                    PartnerInstanceAccess::Disabled | PartnerInstanceAccess::Unavailable
                ) {
                    return false;
                }
                *access = PartnerInstanceAccess::Rechecking;
                true
            })
        {
            agent.retry.notify_one();
            true
        } else {
            false
        }
    };
    if woke {
        crate::infrastructure::account_events::wake();
    }
}

pub(crate) fn stop_partner_upstream_agent(user_id: &str) {
    let mut state = partner_upstream_agent_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.active_generations.retain(|runtime_identity, active| {
        let keep = runtime_identity.split('\u{1f}').nth(1) != Some(user_id);
        if !keep {
            active.stop.send_replace(true);
        }
        keep
    });
}
