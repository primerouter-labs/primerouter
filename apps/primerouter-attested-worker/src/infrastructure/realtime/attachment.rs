//! Relay streams attach to one live session. Only the original task owns upstream execution.
//! Retained output is already encrypted; replay never calls Noise or a model again.
use super::*;
use crate::domain::error::AttestedWorkerRuntimeStatus;
use tokio::sync::{Notify, mpsc, watch};

type Executions = Arc<Mutex<BTreeMap<String, Arc<Execution>>>>;
type TurnFacts =
    Arc<std::sync::Mutex<BTreeMap<String, crate::domain::upstream_facts::UpstreamFactsRecorder>>>;

pub(super) struct Execution {
    process_instance: String,
    tap: std::sync::OnceLock<crate::ports::execution_tap::Tap>,
    start: EncryptedRealtimeFrame,
    input: mpsc::UnboundedSender<EncryptedRealtimeFrame>,
    cancellation: watch::Sender<Option<EncryptedRealtimeFrame>>,
    state: std::sync::Mutex<Delivery>,
    changed: Notify,
    retention: Duration,
    _active: crate::application::observation::ResourceGuard,
}

struct Delivery {
    attached: bool,
    detached_resource: Option<crate::application::observation::ResourceGuard>,
    attaching: bool,
    detached_deadline: Option<Instant>,
    running_turn: bool,
    pending_inputs: usize,
    finished: bool,
    error: Option<AttestedWorkerError>,
    cancelled: bool,
    received: BTreeMap<u64, String>,
    next_input_sequence: u64,
    output: BTreeMap<u64, EncryptedRealtimeFrame>,
    last_output_sequence: u64,
    sent_output_sequence: u64,
    terminal_output_sequence: Option<u64>,
    terminal_acknowledged: bool,
    released: bool,
    acknowledged_output: u64,
    handshake: Option<EncryptedRealtimeFrame>,
    // These are the original handles, never a restored/duplicated meter or Noise session.
    turn_facts: Option<TurnFacts>,
    noise_session: Option<Arc<Mutex<NoiseSession>>>,
    route_policy: Option<primerouter_core::relay::ExecutionRoutePolicy>,
    allowed_upstream_domains: Vec<String>,
    allow_byok_exact_hosts: bool,
}

impl Execution {
    pub(super) fn cancellation_receiver(&self) -> watch::Receiver<Option<EncryptedRealtimeFrame>> {
        self.cancellation.subscribe()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, Delivery> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(super) fn retain_context(&self, context: &RealtimeContext) {
        self.tap.get_or_init(|| {
            crate::ports::execution_tap::Tap::for_session(
                &context.start.request_id,
                &context.noise_session,
            )
        });
        let mut state = self.state();
        state.turn_facts = Some(context.turn_facts.clone());
        state.noise_session = Some(context.noise_session.clone());
        state.route_policy = Some(context.start.execution_route_policy.clone());
        state.allowed_upstream_domains = context.start.allowed_upstream_domains.clone();
        state.allow_byok_exact_hosts = context.start.allow_byok_exact_hosts;
        self.record_state("context-retained", &state, None, None, None, None);
    }

    pub(super) fn observe_selected_context(&self, context: &RealtimeContext, turn_id: &str) {
        self.record_state(
            "context-retained",
            &self.state(),
            Some(turn_id),
            None,
            Some(super::preparation::observed_connection(context)),
            None,
        );
    }

    fn record_state(
        &self,
        event: &str,
        state: &Delivery,
        turn_id: Option<&str>,
        frame: Option<&EncryptedRealtimeFrame>,
        connection: Option<serde_json::Value>,
        release_reason: Option<&str>,
    ) {
        let Some(tap) = self.tap.get().filter(|tap| tap.is_enabled()) else {
            return;
        };
        let turns = state
            .turn_facts
            .as_ref()
            .map(|facts| {
                facts
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .iter()
                    .map(|(turn_id, recorder)| {
                        serde_json::json!({
                            "turnRequestId": turn_id,
                            "recorderFactsHandle": recorder.allocation_identity(),
                            "facts": recorder.handle().snapshot(),
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let turn_id = turn_id.or_else(|| {
            if turns.len() == 1 {
                turns[0]["turnRequestId"].as_str()
            } else {
                None
            }
        });
        tap.event(
            "realtime-attachment",
            event,
            turn_id,
            &self.process_instance,
            || {
                serde_json::json!({
                    "executionHandle": format!("{:p}", self),
                    "noiseHandle": state.noise_session.as_ref().map(|p| format!("{:p}", Arc::as_ptr(p))),
                    "turnFactsHandle": state.turn_facts.as_ref().map(|p| format!("{:p}", Arc::as_ptr(p))),
                    "turns": turns,
                    "received": state.received,
                    "nextInput": state.next_input_sequence,
                    "lastOutput": state.last_output_sequence,
                    "sentOutput": state.sent_output_sequence,
                    "acknowledgedOutput": state.acknowledged_output,
                    "attached": state.attached,
                    "attaching": state.attaching,
                    "finished": state.finished,
                    "released": state.released,
                    "cancelled": state.cancelled,
                    "terminalAcknowledged": state.terminal_acknowledged,
                    "terminalOutputSequence": state.terminal_output_sequence,
                    "resumeAfterSequence": frame.map(|frame| frame.resume_after_sequence),
                    "currentConnection": connection,
                    "releaseReason": release_reason,
                })
            },
        );
    }

    pub(super) fn begin_input(&self, frame: &EncryptedRealtimeFrame) {
        if frame.kind == RealtimeFrameKind::ClientMessage {
            let mut state = self.state();
            state.pending_inputs = state.pending_inputs.saturating_sub(1);
            state.running_turn = true;
        }
    }

    pub(super) fn update_turn(&self, active: bool) {
        self.state().running_turn = active;
        self.changed.notify_waiters();
    }

    fn detach(&self) {
        let mut state = self.state();
        if state.attached {
            state.attached = false;
            state.detached_resource = Some(crate::application::observation::ResourceGuard::new(
                "realtime_detached_execution",
            ));
            // One absolute deadline per real detach; reads, pings and failed resumes do not touch it.
            if !state.attaching {
                state.detached_deadline = Some(Instant::now() + self.retention);
            }
            state.attaching = false;
            self.record_state("detached", &state, None, None, None, None);
        }
        drop(state);
        self.changed.notify_waiters();
    }

    fn enqueue(&self, frame: EncryptedRealtimeFrame) -> RealtimeResult<()> {
        if frame.session_id != self.start.session_id || frame.request_id != self.start.request_id {
            return Err(recovery_failure(
                "client frame belongs to another realtime execution",
            ));
        }
        if frame.kind == RealtimeFrameKind::DeliveryAck {
            if frame.sequence != 0 {
                return Err(recovery_failure(
                    "delivery ACK must use control sequence zero",
                ));
            }
            return self.acknowledge(frame.received_sequence, frame.terminal_received);
        }
        if !matches!(
            frame.kind,
            RealtimeFrameKind::ClientMessage | RealtimeFrameKind::Close
        ) {
            return Err(recovery_failure("unexpected realtime client frame kind"));
        }
        // Compare the whole typed encrypted envelope, including moderation metadata, before
        // discarding a duplicate. No duplicate reaches Noise, moderation, quota or upstream.
        let identity = client_frame_identity(&frame)?;
        let mut state = self.state();
        if let Some(accepted) = state.received.get(&frame.sequence) {
            return if accepted == &identity {
                Ok(())
            } else {
                Err(recovery_failure(
                    "replayed client sequence changed its encrypted envelope",
                ))
            };
        }
        let valid_sequence = if frame.kind == RealtimeFrameKind::Close {
            // The previous send may have failed before Worker acceptance. Authenticated
            // terminal cancellation skips missing input; it never decrypts/replays that input.
            frame.sequence >= state.next_input_sequence
        } else {
            frame.sequence == state.next_input_sequence
        };
        if state.finished || state.cancelled || !valid_sequence {
            return Err(recovery_failure(
                "client sequence is not the next frame of the live execution",
            ));
        }
        if frame.kind == RealtimeFrameKind::ClientMessage && frame.sequence > 1 {
            state.pending_inputs = state.pending_inputs.saturating_add(1);
        }
        state.cancelled |= frame.kind == RealtimeFrameKind::Close;
        let sequence = frame.sequence;
        if frame.kind == RealtimeFrameKind::Close {
            self.cancellation.send_replace(Some(frame));
        } else {
            self.input
                .send(frame)
                .map_err(|_| recovery_failure("original realtime execution is gone"))?;
        }
        state.received.insert(sequence, identity);
        state.next_input_sequence = sequence.saturating_add(1);
        drop(state);
        self.changed.notify_waiters();
        Ok(())
    }

    pub(super) async fn send(&self, frame: EncryptedRealtimeFrame) -> RealtimeResult<()> {
        let mut state = self.state();
        if frame.kind == RealtimeFrameKind::SessionStart {
            state.handshake = Some(frame.clone());
        }
        state.last_output_sequence = state.last_output_sequence.max(frame.sequence);
        if matches!(
            frame.kind,
            RealtimeFrameKind::Close | RealtimeFrameKind::Error
        ) {
            state.terminal_output_sequence = Some(frame.sequence);
        }
        if state.output.contains_key(&frame.sequence) {
            return Err(recovery_failure(
                "original execution reused a downstream sequence",
            ));
        }
        state.output.insert(frame.sequence, frame);
        drop(state);
        self.changed.notify_waiters();
        Ok(())
    }
}

fn client_frame_identity(frame: &EncryptedRealtimeFrame) -> RealtimeResult<String> {
    // Only encrypted ClientMessage/Close enter here; retain a digest rather than another
    // complete request/history copy. The typed gRPC adapter fixes all other fields to defaults.
    let mut identity = FrameIdentity(sha2::Sha256::default());
    serde_json::to_writer(
        &mut identity,
        &(
            &frame.session_id,
            &frame.request_id,
            frame.sequence,
            if frame.kind == RealtimeFrameKind::ClientMessage {
                "client_message"
            } else {
                "close"
            },
            &frame.turn_request_id,
            &frame.payload,
            &frame.close_reason,
            frame.selected_moderation_execution_mode,
            frame.selected_moderation_policy_version,
            &frame.selected_moderation_decision_id,
            &frame.selected_moderation_threshold_scheme_id,
        ),
    )
    .map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::RealtimeClientFrameReadFailed,
            "retain encrypted realtime frame identity",
            error,
        )
    })?;
    Ok(format!("{:x}", sha2::Digest::finalize(identity.0)))
}

struct FrameIdentity(sha2::Sha256);
impl std::io::Write for FrameIdentity {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        sha2::Digest::update(&mut self.0, bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn has_pending_receipts(state: &Delivery) -> bool {
    state
        .output
        .values()
        .any(|frame| !frame.usage_receipt_json.is_empty())
}

fn recovery_failure(message: &'static str) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::RealtimeResumeStateMissing,
        "attach original realtime execution",
        message,
    )
}

struct AttachmentGuard(Arc<Execution>);
impl Drop for AttachmentGuard {
    fn drop(&mut self) {
        self.0.detach();
    }
}

struct ExecutionInbound {
    input: mpsc::UnboundedReceiver<EncryptedRealtimeFrame>,
    cancellation: watch::Receiver<Option<EncryptedRealtimeFrame>>,
}
impl RealtimeInbound for ExecutionInbound {
    fn receive(
        &mut self,
    ) -> crate::ports::realtime::RealtimeFuture<'_, Option<EncryptedRealtimeFrame>> {
        Box::pin(async move {
            let cancelled = self.cancellation.borrow_and_update().clone();
            if cancelled.is_some() {
                return Ok(cancelled);
            }
            tokio::select! {
                biased;
                _ = self.cancellation.changed() => Ok(self.cancellation.borrow_and_update().clone()),
                frame = self.input.recv() => Ok(frame),
            }
        })
    }
}

impl AttestedWorkerRealtimeSessionAdapter {
    pub(super) async fn attach(
        &self,
        enclave_attested_worker: EnclaveAttestedWorker,
        partner_credentials: SharedPartnerCredentialRepository,
        mut inbound: Box<dyn RealtimeInbound>,
        outbound: Arc<dyn RealtimeOutbound>,
        lease: crate::domain::lifecycle::Lease,
    ) -> RealtimeResult<()> {
        let start = inbound
            .receive()
            .await?
            .ok_or_else(|| recovery_failure("missing session start"))?;
        ensure_session_start_frame(&start)?;
        let fence = crate::domain::credential::PartnerCredentialFence::new(
            start.selected_credential_registration_id.clone(),
            start.selected_credential_binding_id.clone(),
            start.selected_runtime_config_revision,
            start.selected_attested_worker_generation,
        );
        let credential = preflight_realtime_selected_credential(
            partner_credentials.as_ref(),
            &start,
            &start.selected_llm_provider_channel_code,
            &start.selected_partner_llm_account_key,
            &fence,
        )?;
        let mut registry = self.executions.lock().await;
        let execution = if start.resume_session {
            let execution = registry.get(&start.session_id).cloned().ok_or_else(|| {
                recovery_failure("original Worker process/session execution is unavailable")
            })?;
            execution.validate_resume(&start, &credential)?;
            drop(lease);
            execution
        } else {
            if start.sequence != 0
                || start.resume_after_sequence != 0
                || registry.contains_key(&start.session_id)
            {
                return Err(recovery_failure(
                    "realtime execution already exists or start sequence is invalid",
                ));
            }
            let retention = Duration::from_millis(
                crate::domain::worker_runtime_policy::current()?
                    .document
                    .realtime
                    .detached_retention_ms,
            );
            let (input, receiver) = mpsc::unbounded_channel();
            let (cancellation, cancel_receiver) = watch::channel(None);
            let execution = Arc::new(Execution {
                process_instance: self.config.worker_incarnation_id.clone(),
                tap: std::sync::OnceLock::new(),
                start: start.clone(),
                input,
                cancellation,
                state: std::sync::Mutex::new(Delivery {
                    attached: true,
                    detached_resource: None,
                    attaching: false,
                    detached_deadline: None,
                    running_turn: false,
                    pending_inputs: 0,
                    finished: false,
                    error: None,
                    cancelled: false,
                    received: BTreeMap::new(),
                    next_input_sequence: 1,
                    output: BTreeMap::new(),
                    last_output_sequence: 0,
                    sent_output_sequence: 0,
                    terminal_output_sequence: None,
                    terminal_acknowledged: false,
                    released: false,
                    acknowledged_output: 0,
                    handshake: None,
                    turn_facts: None,
                    noise_session: None,
                    route_policy: None,
                    allowed_upstream_domains: Vec::new(),
                    allow_byok_exact_hosts: false,
                }),
                changed: Notify::new(),
                retention,
                _active: crate::application::observation::ResourceGuard::new("realtime_execution"),
            });
            execution
                .input
                .send(start.clone())
                .map_err(|_| recovery_failure("cannot start realtime execution"))?;
            registry.insert(start.session_id.clone(), execution.clone());
            let adapter = self.clone();
            let running = execution.clone();
            let task = tokio::spawn(async move {
                let _lease = lease;
                let result = run_realtime_session(
                    enclave_attested_worker,
                    adapter.config,
                    adapter.relay_channel,
                    partner_credentials,
                    adapter.status_reporter,
                    adapter.completion_upstream,
                    adapter.moderation_reporter,
                    Box::new(ExecutionInbound {
                        input: receiver,
                        cancellation: cancel_receiver,
                    }),
                    RealtimeSender {
                        execution: running.clone(),
                    },
                )
                .await;
                // Close acknowledges normal transport completion after any signed receipt.
                // An execution error goes through the existing structured gRPC status.
                {
                    let mut state = running.state();
                    if result.is_ok() && state.terminal_output_sequence.is_none() {
                        let sequence = state.last_output_sequence.saturating_add(1);
                        let close = realtime_frame(
                            &running.start,
                            sequence,
                            RealtimeFrameKind::Close,
                            String::new(),
                            None,
                            Some("realtime_execution_finished".to_string()),
                            None,
                            None,
                            false,
                        );
                        state.output.insert(sequence, close);
                        state.last_output_sequence = sequence;
                        state.terminal_output_sequence = Some(sequence);
                    }
                    if state.cancelled {
                        state.received.clear();
                        state.handshake = None;
                        state.output.retain(|_, frame| {
                            !frame.usage_receipt_json.is_empty()
                                || matches!(
                                    frame.kind,
                                    RealtimeFrameKind::Close | RealtimeFrameKind::Error
                                )
                        });
                        if let Some(facts) = &state.turn_facts {
                            facts
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .retain(|turn_id, _| {
                                    state.output.values().any(|frame| {
                                        !frame.usage_receipt_json.is_empty()
                                            && &frame.turn_request_id == turn_id
                                    })
                                });
                        }
                    }
                    state.noise_session = None;
                    state.route_policy = None;
                    state.allowed_upstream_domains.clear();
                    state.allow_byok_exact_hosts = false;
                    state.finished = true;
                    state.running_turn = false;
                    state.pending_inputs = 0;
                    state.error = result.err();
                }
                running.changed.notify_waiters();
            });
            tokio::spawn(release_detached(
                self.executions.clone(),
                execution.clone(),
                task,
            ));
            execution
        };
        drop(registry);
        let _attachment = AttachmentGuard(execution.clone());
        let mut cursor = if start.resume_session {
            Some(start.resume_after_sequence)
        } else {
            None
        };
        // This confirms attachment to the original Noise session, not a new handshake.
        if start.resume_session {
            let handshake =
                execution.state().handshake.clone().ok_or_else(|| {
                    recovery_failure("original Noise handshake is not established")
                })?;
            outbound.send(handshake).await?;
        }
        loop {
            let changed = execution.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let (next, finished, released) = {
                let state = execution.state();
                let next = state
                    .output
                    .iter()
                    .find(|(sequence, _)| cursor.is_none_or(|cursor| **sequence > cursor))
                    .map(|(_, frame)| frame.clone());
                (next, state.finished, state.released)
            };
            if released {
                return Err(recovery_failure("original execution retention expired"));
            }
            if finished && next.is_none() {
                let can_release = {
                    let state = execution.state();
                    state.terminal_acknowledged
                        || ((state.error.is_some() || state.cancelled)
                            && !has_pending_receipts(&state))
                };
                if can_release {
                    let error = {
                        let mut entries = self.executions.lock().await;
                        let mut state = execution.state();
                        state.released = true;
                        execution.record_state(
                            "released",
                            &state,
                            None,
                            None,
                            None,
                            Some(if state.terminal_acknowledged {
                                "terminal_acknowledged"
                            } else {
                                "cancelled_receipts_delivered"
                            }),
                        );
                        if entries
                            .get(&start.session_id)
                            .is_some_and(|entry| Arc::ptr_eq(entry, &execution))
                        {
                            entries.remove(&start.session_id);
                        }
                        state.error.take()
                    };
                    execution.changed.notify_waiters();
                    return error.map_or(Ok(()), Err);
                }
            }
            tokio::select! {
                frame = inbound.receive() => match frame? {
                    Some(frame) => execution.enqueue(frame)?,
                    None => return Ok(()), // Detach, never EOF/cancel the original execution.
                },
                sent = async {
                    match next.as_ref() {
                        Some(frame) => outbound.send(frame.clone()).await,
                        None => std::future::pending::<RealtimeResult<()>>().await,
                    }
                } => {
                    sent?;
                    cursor = next.as_ref().map(|frame| frame.sequence);
                    if let Some(sequence) = cursor {
                        let mut state = execution.state();
                        state.sent_output_sequence = state.sent_output_sequence.max(sequence);
                    }
                },
                _ = &mut changed => {},
            }
        }
    }
}

impl Execution {
    fn validate_resume(
        &self,
        frame: &EncryptedRealtimeFrame,
        credential: &StoredPartnerCredential,
    ) -> RealtimeResult<()> {
        // Resume is an attachment to an immutable binding. It cannot refresh private context,
        // switch accounts/egress, reauthorize another Noise session or recreate generation.
        let mut expected = self.start.clone();
        expected.resume_session = true;
        expected.resume_after_sequence = frame.resume_after_sequence;
        if frame.sequence != 0 || expected != *frame {
            return Err(recovery_failure(
                "resume changed the frozen realtime binding",
            ));
        }
        let mut state = self.state();
        if state.attached
            || state.cancelled
            || state.released
            || state
                .detached_deadline
                .is_none_or(|deadline| Instant::now() >= deadline)
        {
            return Err(recovery_failure(
                "original execution is attached, released or its detach deadline expired",
            ));
        }
        if let Some(policy) = &state.route_policy {
            credential.require_execution_route(
                policy,
                &self.start.llm_provider_code,
                &self.start.model,
                &state.allowed_upstream_domains,
                state.allow_byok_exact_hosts,
            )?;
        }
        validate_watermark(&state, frame.resume_after_sequence)?;
        if state.handshake.is_none() {
            return Err(recovery_failure(
                "original Noise handshake is not established",
            ));
        }
        acknowledge_output(&mut state, frame.resume_after_sequence);
        state.attached = true;
        state.detached_resource = None;
        state.attaching = true;
        self.record_state("resume-accepted", &state, None, Some(frame), None, None);
        // Preserve the deadline until Relay explicitly acknowledges this attachment.
        // A ready-frame queue write alone does not prove a reconnect succeeded.
        drop(state);
        self.changed.notify_waiters();
        Ok(())
    }
}

impl Execution {
    fn acknowledge(&self, sequence: u64, terminal_received: bool) -> RealtimeResult<()> {
        let mut state = self.state();
        if state.attaching
            && state
                .detached_deadline
                .is_none_or(|deadline| Instant::now() >= deadline)
        {
            return Err(recovery_failure(
                "reconnect acknowledgement arrived after original detach expiry",
            ));
        }
        validate_watermark(&state, sequence)?;
        if terminal_received && state.terminal_output_sequence != Some(sequence) {
            return Err(recovery_failure(
                "terminal ACK does not identify original terminal output",
            ));
        }
        acknowledge_output(&mut state, sequence);
        state.terminal_acknowledged |= terminal_received;
        if state.attaching {
            state.attaching = false;
            state.detached_deadline = None;
        }
        self.record_state("acknowledged", &state, None, None, None, None);
        drop(state);
        self.changed.notify_waiters();
        Ok(())
    }
}

fn validate_watermark(state: &Delivery, sequence: u64) -> RealtimeResult<()> {
    if sequence < state.acknowledged_output || sequence > state.sent_output_sequence {
        return Err(recovery_failure(
            "delivery watermark is outside originally sent frames",
        ));
    }
    Ok(())
}

fn acknowledge_output(state: &mut Delivery, sequence: u64) {
    // Relay acceptance is not a claim of Client consumption. Signed receipts and original
    // facts stay linked until this handoff succeeds; expiry never fabricates acceptance.
    if let Some(facts) = &state.turn_facts {
        let mut turns = facts.lock().unwrap_or_else(|error| error.into_inner());
        for frame in state
            .output
            .values()
            .filter(|frame| frame.sequence <= sequence)
        {
            if !frame.usage_receipt_json.is_empty() {
                turns.remove(&frame.turn_request_id);
            }
        }
    }
    state.acknowledged_output = sequence;
    state
        .output
        .retain(|frame_sequence, _| *frame_sequence > sequence);
}

async fn release_detached(
    registry: Executions,
    execution: Arc<Execution>,
    mut task: tokio::task::JoinHandle<()>,
) {
    let mut task_completed = false;
    loop {
        let changed = execution.changed.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        let (deadline, active, released, cancelled_done) = {
            let state = execution.state();
            (
                state.detached_deadline,
                state.running_turn || state.pending_inputs > 0,
                state.released,
                state.cancelled && state.finished && !has_pending_receipts(&state),
            )
        };
        if released || cancelled_done {
            let mut entries = registry.lock().await;
            if entries
                .get(&execution.start.session_id)
                .is_some_and(|entry| Arc::ptr_eq(entry, &execution))
            {
                if !released {
                    execution.record_state(
                        "released",
                        &execution.state(),
                        None,
                        None,
                        None,
                        Some("cancelled_receipts_delivered"),
                    );
                }
                entries.remove(&execution.start.session_id);
            }
            task.abort();
            return;
        }
        if let Some(deadline) = deadline {
            if Instant::now() >= deadline && !active {
                // Pending ciphertext/receipts expire with their original facts. They are never
                // replaced by a replayed generation or a fabricated successful delivery.
                let mut entries = registry.lock().await;
                let mut state = execution.state();
                if (!state.attached || state.attaching)
                    && state.detached_deadline == Some(deadline)
                    && !state.running_turn
                    && state.pending_inputs == 0
                {
                    if entries
                        .get(&execution.start.session_id)
                        .is_some_and(|entry| Arc::ptr_eq(entry, &execution))
                    {
                        entries.remove(&execution.start.session_id);
                    }
                    state.released = true;
                    execution.record_state(
                        "released",
                        &state,
                        None,
                        None,
                        None,
                        Some("detached_retention_expired"),
                    );
                    state.finished = true;
                    state.noise_session = None;
                    state.output.clear();
                    state.turn_facts = None;
                    state.received.clear();
                    drop(state);
                    drop(entries);
                    task.abort();
                    execution.changed.notify_waiters();
                    return;
                }
                continue;
            }
        }
        tokio::select! {
            _ = &mut changed => {},
            _ = async {
                if let Some(deadline) = deadline.filter(|deadline| *deadline > Instant::now()) {
                    tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await;
                } else { std::future::pending::<()>().await; }
            } => {},
            result = &mut task, if !task_completed => {
                task_completed = true;
                if result.is_err() {
                    let mut state = execution.state();
                    let sequence = state.last_output_sequence.saturating_add(1);
                    let close = realtime_error_frame(
                        &execution.start,
                        sequence,
                        &recovery_failure("original execution task was lost"),
                    );
                    state.output.insert(sequence, close);
                    state.last_output_sequence = sequence;
                    state.terminal_output_sequence = Some(sequence);
                    state.running_turn = false;
                    state.pending_inputs = 0;
                    state.noise_session = None;
                    state.route_policy = None;
                    state.allowed_upstream_domains.clear();
                    state.allow_byok_exact_hosts = false;
                    state.finished = true;
                    drop(state);
                    execution.changed.notify_waiters();
                }
            },
        }
    }
}
