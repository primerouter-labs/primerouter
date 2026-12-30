use super::progress::{SessionControl, SessionProgress};
use super::*;
use super::{client, heartbeat, upstream};
use crate::domain::error::AttestedWorkerRuntimeStatus;

pub(super) async fn run_realtime_session(
    enclave_attested_worker: EnclaveAttestedWorker,
    config: AttestedWorkerConfig,
    relay_channel: Channel,
    partner_credentials: SharedPartnerCredentialRepository,
    status_reporter: SharedPartnerLlmAccountStatusReporter,
    completion_upstream: SharedCompletionUpstreamPort,
    moderation_reporter: SharedModerationResultReporter,
    mut inbound: Box<dyn RealtimeInbound>,
    sender: RealtimeSender,
) -> RealtimeResult<()> {
    // Keep the long-lived session future heap-pinned across observation scopes.
    crate::application::observation::observe("request.realtime", Box::pin(async {
    let mut stream_observation = crate::application::observation::StreamObservation::new("realtime.stream");
    let _active = crate::application::observation::ResourceGuard::new("realtime_sessions");
    let start_frame = inbound
        .receive()
        .await
        .map_err(|error| {
            AttestedWorkerError::runtime(
                crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeStartFrameReadFailed,
                "receive realtime start frame",
                error,
            )
        })?
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::RealtimeSessionStartFrameMissing,
                "receive realtime session start frame",
                "realtime stream closed before session_start",
            )
        })?;
    tracing::Span::current().record("request.id", crate::application::observation::correlation_id(&start_frame.session_id));
    let observed_session = start_frame.session_id.clone();
    crate::application::observation::in_request(&observed_session, Box::pin(async {
    let selected_fence = crate::domain::credential::PartnerCredentialFence::new(
        start_frame.selected_credential_registration_id.clone(),
        start_frame.selected_credential_binding_id.clone(),
        start_frame.selected_runtime_config_revision,
        start_frame.selected_attested_worker_generation,
    );
    crate::application::upstream_signal::require_policy_version(
        start_frame.selected_moderation_policy_version,
    )?;
    let mut context = open_realtime_context(
        &config,
        &enclave_attested_worker,
        partner_credentials.as_ref(),
        &relay_channel,
        status_reporter,
        inbound.as_mut(),
        &sender,
        &start_frame,
        start_frame.selected_llm_provider_channel_code.as_str(),
        start_frame.selected_partner_llm_account_key.as_str(),
        &selected_fence,
    )
    .await?;

    crate::application::observation::route(&context.start.llm_provider_code, &context.start.model,
        &context.credential.channel_code, &context.credential.partner_llm_account_key,
        &selected_fence, &context.upstream_route);

    context.moderation_reporter = Some(moderation_reporter.clone());
    context.start.public_contract =
        crate::infrastructure::protocol_schema_control::resolve_public_contract(
            &config,
            &relay_channel,
            &context.start.public_contract_hash,
        )
        .await?;
    sender.execution.retain_context(&context);

    if context.credential.auth_mode != primerouter_trust::PartnerCredentialAuthMode::ApiKey
        && crate::infrastructure::provider::endpoints::provider_id_for_code(
            &context.start.llm_provider_code,
        )
        .ok()
            != Some(primerouter_compat_contract::ProviderId::OpenAi)
    {
        return Err(AttestedWorkerError::UnsupportedLlmProvider {
            llm_provider_code: context.start.llm_provider_code.clone(),
            realtime: true,
        });
    }

    let tap = crate::ports::execution_tap::Tap::for_session(
        &context.start.request_id,
        &context.noise_session,
    );
    let mut tap_lifecycle = tap.lifecycle("realtime-session");
    let url = openai_realtime_url(&context.start, &context.credential)?;
    let upstream = match connect_openai_realtime(&config, &relay_channel, &context, &url).await {
        Ok(upstream) => upstream,
        Err(error) => {
            tap.error("realtime-websocket-connect", &error);
            handle_openai_realtime_connect_error(&context, &error).await;
            return Err(error);
        }
    };
    let (mut upstream_write, mut upstream_read) = upstream.split();
    let noise_session = context.noise_session.clone();
    let mut progress = SessionProgress::new();
    let ping_interval_ms = crate::domain::worker_runtime_policy::current()?
        .document
        .realtime
        .idle_ping_interval_ms;
    let mut upstream_ping_interval = tokio::time::interval(Duration::from_millis(ping_interval_ms));
    upstream_ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let mut cancellation = sender.execution.cancellation_receiver();
    loop {
        // Authenticated cancellation must interrupt preparation reads/writes,
        // not wait until a model event or the preparation deadline arrives.
        let control: RealtimeResult<SessionControl> = tokio::select! {
            biased;
            frame = async {
                loop {
                    if let Some(frame) = cancellation.borrow_and_update().clone() { break frame; }
                    if cancellation.changed().await.is_err() {
                        std::future::pending::<()>().await;
                    }
                }
            } => {
                client::handle(Ok(Some(frame)), &tap, &mut context, &config, &enclave_attested_worker,
                    &partner_credentials, &completion_upstream, &moderation_reporter, &sender,
                    &start_frame, &selected_fence, &url, &noise_session, &mut upstream_write,
                    &mut upstream_read, &mut stream_observation, &mut progress).await
            }
            result = async { Ok(tokio::select! {
            _ = upstream_ping_interval.tick(), if !context.http_fallback.load(std::sync::atomic::Ordering::Acquire) => {
                heartbeat::handle(&context, &config, &enclave_attested_worker, &sender, &start_frame, &url, &mut upstream_write, &mut upstream_read, &mut progress).await?
            }
            inbound_frame = inbound.receive() => {
                if let Ok(Some(frame)) = &inbound_frame {
                    sender.execution.begin_input(frame);
                }
                client::handle(inbound_frame, &tap, &mut context, &config, &enclave_attested_worker, &partner_credentials, &completion_upstream, &moderation_reporter, &sender, &start_frame, &selected_fence, &url, &noise_session, &mut upstream_write, &mut upstream_read, &mut stream_observation, &mut progress).await?
            }
            upstream_message = upstream_read.next() => {
                upstream::handle(upstream_message, &tap, &context, &config, &enclave_attested_worker, &moderation_reporter, &sender, &start_frame, &url, &noise_session, &mut upstream_write, &mut upstream_read, &mut stream_observation, &mut progress).await?
            }
            }) } => result,
        };
        let control = match control {
            Ok(control) => control,
            Err(error) => {
                tap.json("realtime-failure", || {
                    serde_json::json!({
                        "errorCode": error.error_code(),
                        "message": error.to_string(),
                        "debug": format!("{error:?}"),
                    })
                });
                if let Some(turn_id) = progress.pending_responses_client_messages.current_request_id() {
                    send_realtime_failure_receipt(&sender, &start_frame, progress.outgoing_sequence, &enclave_attested_worker, &context, turn_id.as_str(), &error, progress.current_responses_turn_latency.as_ref()).await?;
                    return Ok(());
                }
                return Err(error);
            }
        };
        sender.execution.update_turn(progress.pending_responses_client_messages.in_flight());
        match control {
            SessionControl::Continue => {}
            SessionControl::Close => break,
            SessionControl::Finished => return Ok(()),
        }
    }

    tap_lifecycle.finish("session_ended");
    stream_observation.finish(crate::application::observation::ActivityOutcome::Closed);
    Ok(())

    })).await
})).await
}
