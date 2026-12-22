//! Owns encrypted completion delivery independently of an individual Relay RPC.
use crate::domain::error::{AttestedWorkerError, AttestedWorkerRuntimeStatus};
use pb::encrypted_completion_frame::Frame;
use primerouter_proto::attested_worker as pb;
use prost::Message;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};
use tokio::time::{Duration, Instant};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::ReceiverStream;
use tonic::Status;

type Input = Result<pb::EncryptedCompletionFrame, Status>;
type Output = Result<pb::EncryptedCompletionChunk, Status>;
type Key = (String, Vec<u8>);

fn attachment_status(
    status: AttestedWorkerRuntimeStatus,
    operation: &'static str,
    message: &'static str,
) -> Status {
    super::error::attested_worker_error_to_status(AttestedWorkerError::runtime_message(
        status, operation, message,
    ))
}

#[derive(Default)]
pub(super) struct CompletionAttachments {
    executions: Arc<Mutex<BTreeMap<Key, Arc<Execution>>>>,
}

pub(super) struct Execution {
    request_id: String,
    start_digest: [u8; 32],
    retention: Duration,
    input: mpsc::Sender<Input>,
    cancel: watch::Sender<InputDisposition>,
    changed: watch::Sender<()>,
    state: Mutex<Delivery>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InputDisposition {
    Open,
    Released,
    Cancelled,
}

#[derive(Default)]
struct Delivery {
    epoch: u64,
    accepted_input: u64,
    accepted_output: u64,
    sent_output: u64,
    produced_output: u64,
    pending: VecDeque<Arc<Output>>,
    detach_deadline: Option<Instant>,
    terminal_deadline: Option<Instant>,
    finished: bool,
    released: bool,
}

impl CompletionAttachments {
    pub(super) async fn start(
        &self,
        first: &pb::EncryptedCompletionFrame,
    ) -> Result<
        (
            Arc<Execution>,
            impl tokio_stream::Stream<Item = Input> + Unpin + Send + 'static,
        ),
        Status,
    > {
        let Some(Frame::SessionStart(start)) = &first.frame else {
            return Err(attachment_status(
                AttestedWorkerRuntimeStatus::CompletionSessionStartFrameKindInvalid,
                "start completion attachment",
                "expected completion start",
            ));
        };
        if first.sequence != 0
            || first.attachment_input_sequence != 0
            || start.attachment_secret.len() != 32
        {
            return Err(attachment_status(
                AttestedWorkerRuntimeStatus::CompletionSessionStartFrameSequenceInvalid,
                "start completion attachment",
                "invalid completion attachment start",
            ));
        }
        let retention = crate::domain::worker_runtime_policy::current()
            .map_err(super::error::attested_worker_error_to_status)?
            .document
            .realtime
            .detached_retention_ms;
        let retention = Duration::from_millis(retention);
        let key = (first.request_id.clone(), start.attachment_secret.clone());
        let (input, receiver) = mpsc::channel(8);
        let (cancel, cancellation) = watch::channel(InputDisposition::Open);
        let (changed, _) = watch::channel(());
        let execution = Arc::new(Execution {
            request_id: first.request_id.clone(),
            start_digest: Sha256::digest(first.encode_to_vec()).into(),
            retention,
            input,
            cancel,
            changed,
            state: Mutex::new(Delivery {
                detach_deadline: Some(Instant::now() + retention),
                ..Default::default()
            }),
        });
        {
            let mut executions = self.executions.lock().unwrap_or_else(|e| e.into_inner());
            if executions.contains_key(&key) {
                return Err(attachment_status(
                    AttestedWorkerRuntimeStatus::CompletionSessionStartFrameKindInvalid,
                    "start completion attachment",
                    "completion attachment already started",
                ));
            }
            executions.insert(key.clone(), execution.clone());
        }
        let owner = execution.clone();
        let executions = self.executions.clone();
        tokio::spawn(async move {
            owner.retain().await;
            executions.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
        });
        let input = ReceiverStream::new(receiver);
        // Closing this stream terminates an incomplete upload and signals the original retry reader.
        let input = futures_util::stream::unfold(
            (Box::pin(input), cancellation),
            |(mut input, mut cancellation)| async move {
                let frame = tokio::select! {
                    biased;
                    _ = cancellation.wait_for(|status| *status != InputDisposition::Open) => None,
                    item = input.next() => item,
                }?;
                Some((frame, (input, cancellation)))
            },
        );
        Ok((execution, Box::pin(input)))
    }

    pub(super) fn repeated_start(
        &self,
        first: &pb::EncryptedCompletionFrame,
        secret: &[u8],
    ) -> Result<Option<Arc<Execution>>, Status> {
        let execution = self
            .executions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(first.request_id.clone(), secret.to_vec()))
            .cloned();
        if let Some(execution) = &execution {
            let digest: [u8; 32] = Sha256::digest(first.encode_to_vec()).into();
            if digest != execution.start_digest {
                return Err(attachment_status(
                    AttestedWorkerRuntimeStatus::CompletionStartRequestIdMismatch,
                    "validate repeated completion attachment start",
                    "completion attachment start changed",
                ));
            }
        }
        Ok(execution)
    }

    pub(super) async fn lookup(
        &self,
        request_id: &str,
        secret: &[u8],
    ) -> Result<Arc<Execution>, Status> {
        self.executions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(request_id.to_owned(), secret.to_vec()))
            .cloned()
            .ok_or_else(|| {
                attachment_status(
                    AttestedWorkerRuntimeStatus::CompletionSessionOpenFailed,
                    "lookup completion attachment",
                    "original Worker completion execution unavailable",
                )
            })
    }

    pub(super) async fn attach(
        &self,
        execution: Arc<Execution>,
        stream: tonic::Streaming<pb::EncryptedCompletionFrame>,
        after: u64,
    ) -> Result<ReceiverStream<Output>, Status> {
        let epoch = {
            let mut state = execution.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.released
                || state
                    .detach_deadline
                    .is_some_and(|deadline| deadline <= Instant::now())
                || after < state.accepted_output
                || after > state.sent_output
            {
                return Err(attachment_status(
                    AttestedWorkerRuntimeStatus::CompletionResponseChannelClosed,
                    "attach completion delivery checkpoint",
                    "completion delivery checkpoint unavailable",
                ));
            }
            state.acknowledge(after);
            state.epoch += 1;
            state.epoch
        };
        execution.changed.send_replace(());
        let (sender, receiver) = mpsc::channel(8);
        tokio::spawn(async move {
            if let Err(error) = execution.deliver(epoch, stream, after, &sender).await {
                let _ = sender.send(Err(error)).await;
            }
            let mut state = execution.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.epoch == epoch && !state.released && state.detach_deadline.is_none() {
                state.detach_deadline = Some(Instant::now() + execution.retention);
                execution.changed.send_replace(());
            }
        });
        Ok(ReceiverStream::new(receiver))
    }
}

impl Delivery {
    fn acknowledge(&mut self, sequence: u64) {
        self.pending
            .drain(..(sequence - self.accepted_output) as usize);
        self.accepted_output = sequence;
    }
}

impl Execution {
    pub(super) fn run(self: &Arc<Self>, response: Result<ReceiverStream<Output>, Status>) {
        let execution = self.clone();
        tokio::spawn(async move {
            if let Err(error) = response {
                execution.append(Err(error));
            } else if let Ok(mut response) = response {
                let mut cancel = execution.cancel.subscribe();
                loop {
                    let next = tokio::select! {
                        biased;
                        _ = cancel.wait_for(|status| *status == InputDisposition::Cancelled) => return,
                        next = response.next() => next,
                    };
                    let Some(frame) = next else {
                        break;
                    };
                    let failed = frame.is_err();
                    execution.append(frame);
                    if failed {
                        break;
                    }
                }
            }
            let mut state = execution.state.lock().unwrap_or_else(|e| e.into_inner());
            state.finished = true;
            state.terminal_deadline = Some(Instant::now() + execution.retention);
            execution.changed.send_replace(());
        });
    }

    fn append(&self, mut chunk: Output) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.released {
            return;
        }
        state.produced_output += 1;
        if let Ok(chunk) = &mut chunk {
            chunk.delivery_sequence = state.produced_output;
        }
        state.pending.push_back(Arc::new(chunk));
        self.changed.send_replace(());
    }

    async fn retain(&self) {
        let mut changes = self.changed.subscribe();
        loop {
            let deadline = {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let deadline = state
                    .detach_deadline
                    .into_iter()
                    .chain(state.terminal_deadline)
                    .min();
                if state.released || deadline.is_some_and(|value| value <= Instant::now()) {
                    state.released = true;
                    state.pending.clear();
                    if *self.cancel.borrow() == InputDisposition::Open {
                        self.cancel.send_replace(InputDisposition::Released);
                    }
                    self.changed.send_replace(());
                    return;
                }
                deadline
            };
            tokio::select! {
                _ = changes.changed() => {},
                _ = async { match deadline { Some(value) => tokio::time::sleep_until(value).await, None => std::future::pending::<()>().await } } => {},
            }
        }
    }

    fn ready(&self, accepted_input_sequence: u64, heartbeat_nonce: u64) -> Output {
        Ok(pb::EncryptedCompletionChunk {
            request_id: self.request_id.clone(),
            attachment_ready: Some(pb::EncryptedCompletionAttachmentReady {
                accepted_input_sequence,
                heartbeat_nonce,
            }),
            ..Default::default()
        })
    }

    async fn deliver(
        &self,
        epoch: u64,
        mut stream: tonic::Streaming<pb::EncryptedCompletionFrame>,
        mut sent: u64,
        sender: &mpsc::Sender<Output>,
    ) -> Result<(), Status> {
        let mut changes = self.changed.subscribe();
        let accepted = self.state.lock().unwrap_or_else(|e| e.into_inner()).accepted_input;
        if sender.send(self.ready(accepted, 0)).await.is_err() {
            return Ok(());
        }
        let mut end_sent = false;
        loop {
            let next = {
                let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if state.released || state.epoch != epoch {
                    return Ok(());
                }
                if state.finished && sent == state.produced_output && !end_sent {
                    Some(Arc::new(Ok(pb::EncryptedCompletionChunk {
                        request_id: self.request_id.clone(),
                        execution_end: true,
                        ..Default::default()
                    })))
                } else {
                    state
                        .pending
                        .get((sent - state.accepted_output) as usize)
                        .cloned()
                }
            };
            tokio::select! {
                _ = changes.changed() => {},
                _ = sender.closed() => return Ok(()),
                response = stream.message() => {
                    let Some(frame) = response? else { return Ok(()); };
                    if frame.request_id != self.request_id {
                        return Err(attachment_status(
                            AttestedWorkerRuntimeStatus::CompletionBodyFrameRequestIdMismatch,
                            "deliver completion attachment frame",
                            "completion attachment request changed",
                        ));
                    }
                    match frame.frame.as_ref() {
                        Some(Frame::DeliveryAck(ack)) => {
                            let accepted = {
                                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                                if state.epoch != epoch || state.released { return Ok(()); }
                                if ack.received_delivery_sequence < state.accepted_output || ack.received_delivery_sequence > sent ||
                                    (ack.terminal_received && (!end_sent || ack.received_delivery_sequence != state.produced_output)) {
                                    return Err(attachment_status(
                                        AttestedWorkerRuntimeStatus::CompletionBodyFrameSequenceMismatch,
                                        "acknowledge completion delivery",
                                        "invalid completion delivery acknowledgment",
                                    ));
                                }
                                state.acknowledge(ack.received_delivery_sequence);
                                if state.detach_deadline.take().is_some() {
                                    self.changed.send_replace(());
                                }
                                if ack.terminal_received {
                                    state.released = true;
                                    self.changed.send_replace(());
                                    return Ok(());
                                }
                                state.accepted_input
                            };
                            if ack.heartbeat_nonce != 0 && sender.send(self.ready(accepted, ack.heartbeat_nonce)).await.is_err() {
                                return Ok(());
                            }
                        }
                        Some(Frame::Cancel(_)) => {
                            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                            if state.epoch == epoch {
                                state.released = true;
                                self.cancel.send_replace(InputDisposition::Cancelled);
                                self.changed.send_replace(());
                            }
                            return Ok(());
                        }
                        Some(Frame::SessionStart(_) | Frame::Resume(_)) | None => {
                            return Err(attachment_status(
                                AttestedWorkerRuntimeStatus::CompletionBodyFrameKindInvalid,
                                "deliver completion attachment frame",
                                "unexpected completion attachment frame",
                            ));
                        }
                        Some(_) => {
                            let permit = self.input.reserve().await.map_err(|_| {
                                attachment_status(
                                    AttestedWorkerRuntimeStatus::CompletionResponseChannelClosed,
                                    "forward completion attachment input",
                                    "original completion input closed",
                                )
                            })?;
                            let accepted = {
                                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                                if state.epoch != epoch || state.released { return Ok(()); }
                                if frame.attachment_input_sequence == state.accepted_input + 1 {
                                    state.accepted_input += 1;
                                    permit.send(Ok(frame));
                                } else if frame.attachment_input_sequence > state.accepted_input || frame.attachment_input_sequence == 0 {
                                    return Err(attachment_status(
                                        AttestedWorkerRuntimeStatus::CompletionBodyFrameSequenceMismatch,
                                        "forward completion attachment input",
                                        "completion input sequence gap",
                                    ));
                                }
                                state.accepted_input
                            };
                            if sender.send(self.ready(accepted, 0)).await.is_err() { return Ok(()); }
                        }
                    }
                },
                permit = sender.reserve(), if next.is_some() => {
                    let Ok(permit) = permit else { return Ok(()); };
                    let frame = next.expect("delivery item selected");
                    let failed = frame.is_err();
                    end_sent |= frame.as_ref().as_ref().is_ok_and(|chunk| chunk.execution_end);
                    if frame.as_ref().as_ref().is_ok_and(|chunk| chunk.delivery_sequence > 0) {
                        sent += 1;
                        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                        if state.epoch != epoch { return Ok(()); }
                        state.sent_output = state.sent_output.max(sent);
                    }
                    permit.send((*frame).clone());
                    if failed { return Ok(()); }
                },
            }
        }
    }
}
