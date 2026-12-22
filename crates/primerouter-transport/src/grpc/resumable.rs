//! A logical ordered RPC survives transport replacement. The application task,
//! TLS state and upstream socket stay outside this delivery driver.
use super::byte_stream::DEFAULT_GRPC_BYTE_STREAM_CHANNEL_CAPACITY;
use futures_util::future::BoxFuture;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tonic::{Code, Status, Streaming};

const IDLE_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);

pub struct PhysicalRpc<F> {
    pub outbound: mpsc::Sender<F>,
    pub inbound: Streaming<F>,
}

pub type Connector<F> =
    Arc<dyn Fn(F) -> BoxFuture<'static, Result<PhysicalRpc<F>, Status>> + Send + Sync>;

#[derive(Clone, Copy)]
pub struct DeliveryState {
    pub recovery_window: Duration,
    pub ready: bool,
    pub attached: bool,
}

pub struct FrameOps<F> {
    pub stamp: fn(F, u64, u64) -> F,
    pub sequence: fn(&F) -> u64,
    pub received: fn(&F) -> u64,
    pub delivery: fn(&F) -> Option<DeliveryState>,
    pub ack: Box<dyn Fn(u64, bool) -> F + Send + Sync>,
    pub resume: Box<dyn Fn(u64) -> F + Send + Sync>,
    pub terminal: fn(&F) -> bool,
    pub recoverable: fn(&Status) -> bool,
    pub cancel: Box<dyn Fn() -> F + Send + Sync>,
}

pub struct LogicalRpc<F> {
    pub outbound: mpsc::Sender<F>,
    pub inbound: mpsc::Receiver<Result<F, Status>>,
    pub attachment: watch::Receiver<AttachmentState>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttachmentState {
    Connecting,
    Attached,
    Recovering,
    Closed,
}

/// OPEN is issued once. Every subsequent connection uses RESUME and must find
/// that same live pipe. A missing original never becomes another OPEN.
pub async fn open<F: Clone + Send + 'static>(
    pipe_id: String,
    initial: F,
    connector: Connector<F>,
    ops: FrameOps<F>,
    retry_delay: Duration,
) -> Result<LogicalRpc<F>, Status> {
    let physical = connector(initial).await?;
    let (outbound, writes) = mpsc::channel(DEFAULT_GRPC_BYTE_STREAM_CHANNEL_CAPACITY);
    let (reads, inbound) = mpsc::channel(DEFAULT_GRPC_BYTE_STREAM_CHANNEL_CAPACITY);
    let (state, attachment) = watch::channel(AttachmentState::Connecting);
    tokio::spawn(async move {
        let result = drive(
            &pipe_id,
            physical,
            connector,
            ops,
            retry_delay,
            writes,
            &reads,
            &state,
        )
        .await;
        state.send_replace(AttachmentState::Closed);
        if let Err(error) = result {
            tracing::warn!(pipe_id, error = %error, "original pipe delivery stopped");
            let _ = reads.send(Err(error)).await;
        }
    });
    Ok(LogicalRpc {
        outbound,
        inbound,
        attachment,
    })
}

async fn drive<F: Clone + Send + 'static>(
    pipe_id: &str,
    mut wire: PhysicalRpc<F>,
    connector: Connector<F>,
    ops: FrameOps<F>,
    retry_delay: Duration,
    mut writes: mpsc::Receiver<F>,
    reads: &mpsc::Sender<Result<F, Status>>,
    attachment: &watch::Sender<AttachmentState>,
) -> Result<(), Status> {
    let mut pending: VecDeque<(u64, F)> = VecDeque::new();
    let mut next_sequence = 1_u64;
    let mut acknowledged = 0_u64;
    let mut sent = 0_u64;
    let mut accepted = 0_u64;
    let mut delivery: Option<F> = None;
    let mut ack_pending = false;
    let mut ready = false;
    let mut attached = false;
    let mut retention: Option<Duration> = None;
    let mut deadline: Option<Instant> = None;
    let mut local_terminal = None;
    let mut remote_terminal = false;
    let mut application_closed = false;
    let mut reader_closed = false;
    let mut keepalive_at = Instant::now() + IDLE_KEEPALIVE_INTERVAL;

    loop {
        if reader_closed && let Some(frame) = delivery.take() {
            remote_terminal |= (ops.terminal)(&frame);
            accepted = (ops.sequence)(&frame);
            ack_pending = true;
        }
        if local_terminal.is_some_and(|sequence| acknowledged >= sequence) {
            return Ok(());
        }
        let next = if ack_pending {
            Some((0, (ops.ack)(accepted, ready)))
        } else if attached {
            pending
                .iter()
                .find(|(sequence, _)| *sequence > sent)
                .map(|(sequence, frame)| {
                    (*sequence, (ops.stamp)(frame.clone(), *sequence, accepted))
                })
        } else {
            None
        };
        let broken = tokio::select! {
            _ = async { match deadline {
                Some(end) => tokio::time::sleep_until(end).await,
                None => std::future::pending::<()>().await,
            } } => {
                return Err(Status::deadline_exceeded("original pipe recovery expired"));
            }
            _ = tokio::time::sleep_until(keepalive_at),
                if attached && !ack_pending && next.is_none() && local_terminal.is_none() && !remote_terminal => {
                ack_pending = true;
                keepalive_at = Instant::now() + IDLE_KEEPALIVE_INTERVAL;
                None
            }
            slot = reads.reserve(), if delivery.is_some() && !reader_closed => {
                let frame = delivery.take().unwrap();
                remote_terminal |= (ops.terminal)(&frame);
                accepted = (ops.sequence)(&frame);
                match slot {
                    Ok(slot) => slot.send(Ok(frame)),
                    Err(_) => {
                        // Still drain writes already queued by the original
                        // producer, including bytes preceding its terminal.
                        // Closing the write channel supplies explicit cancel
                        // only after those accepted application frames.
                        reader_closed = true;
                    }
                }
                ack_pending = true;
                None
            }
            slot = wire.outbound.reserve(), if next.is_some() => {
                match slot {
                    Ok(slot) => {
                        let (sequence, frame) = next.unwrap();
                        slot.send(frame);
                        keepalive_at = Instant::now() + IDLE_KEEPALIVE_INTERVAL;
                        if sequence == 0 { ack_pending = false; } else { sent = sequence; }
                        None
                    }
                    Err(_) => Some(Status::unavailable("pipe request transport ended")),
                }
            }
            frame = writes.recv(), if !application_closed && local_terminal.is_none() &&
                !remote_terminal && pending.len() < DEFAULT_GRPC_BYTE_STREAM_CHANNEL_CAPACITY => {
                let frame = match frame {
                    Some(frame) => frame,
                    None => { application_closed = true; (ops.cancel)() }
                };
                if (ops.terminal)(&frame) { local_terminal = Some(next_sequence); }
                pending.push_back((next_sequence, frame));
                next_sequence += 1;
                None
            }
            message = wire.inbound.message(), if delivery.is_none() => {
                match message {
                    Ok(Some(frame)) => {
                        let peer_ack = (ops.received)(&frame);
                        if peer_ack >= next_sequence {
                            return Err(Status::data_loss("pipe acknowledged unsent delivery"));
                        }
                        acknowledged = acknowledged.max(peer_ack);
                        while pending.front().is_some_and(|(sequence, _)| *sequence <= acknowledged) {
                            pending.pop_front();
                        }
                        if let Some(state) = (ops.delivery)(&frame) {
                            retention = Some(state.recovery_window);
                            if state.ready && !ready { ready = true; ack_pending = true; }
                            if state.attached && !attached {
                                attached = true;
                                keepalive_at = Instant::now() + IDLE_KEEPALIVE_INTERVAL;
                                attachment.send_replace(AttachmentState::Attached);
                                if deadline.take().is_some() {
                                    tracing::info!(pipe_id, received_sequence = accepted, "original pipe reattached");
                                }
                            }
                        } else {
                            let sequence = (ops.sequence)(&frame);
                            if sequence == accepted + 1 {
                                delivery = Some(frame);
                            } else if sequence > 0 && sequence <= accepted {
                                ack_pending = true;
                            } else {
                                return Err(Status::data_loss("pipe delivery is out of order"));
                            }
                        }
                        None
                    }
                    Ok(None) if remote_terminal => return Ok(()),
                    Ok(None) => Some(Status::unavailable("pipe response transport ended")),
                    Err(error) => Some(error),
                }
            }
        };
        let Some(error) = broken else { continue };
        if (super::metadata::RemoteGrpcBizError::from_status(&error).is_some()
            && !(ops.recoverable)(&error))
            || matches!(
                error.code(),
                Code::Unauthenticated
                    | Code::PermissionDenied
                    | Code::NotFound
                    | Code::InvalidArgument
                    | Code::FailedPrecondition
                    | Code::DataLoss
            )
        {
            return Err(error);
        }
        let Some(retention) = retention else {
            return Err(error);
        };
        let end = *deadline.get_or_insert_with(|| Instant::now() + retention);
        attachment.send_replace(AttachmentState::Recovering);
        tracing::warn!(pipe_id, received_sequence = accepted, error = %error, "pipe transport detached; retaining original execution");
        // Drop the physical RPC only. The application channels and all original
        // protocol/socket state remain owned by their existing tasks.
        drop(wire);
        attached = false;
        ready = false;
        sent = acknowledged;
        loop {
            let result = tokio::select! {
                _ = tokio::time::sleep_until(end) => {
                    return Err(Status::deadline_exceeded("original pipe recovery expired"));
                }
                result = connector((ops.resume)(accepted)) => result,
            };
            match result {
                Ok(replacement) => {
                    wire = replacement;
                    break;
                }
                Err(error)
                    if (super::metadata::RemoteGrpcBizError::from_status(&error).is_some()
                        && !(ops.recoverable)(&error))
                        || matches!(
                            error.code(),
                            Code::Unauthenticated
                                | Code::PermissionDenied
                                | Code::NotFound
                                | Code::InvalidArgument
                                | Code::FailedPrecondition
                                | Code::DataLoss
                        ) =>
                {
                    return Err(error);
                }
                Err(error) => {
                    tracing::warn!(pipe_id, error = %error, "original pipe reattachment failed");
                    tokio::time::sleep_until((Instant::now() + retry_delay).min(end)).await;
                }
            }
        }
        ack_pending = false;
        keepalive_at = Instant::now() + IDLE_KEEPALIVE_INTERVAL;
    }
}
