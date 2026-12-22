//! Submit opens the existing model turn. Only missing bytes need a control response.
//! Source snapshots are local to one synchronous resolve and are dropped before replying.
use super::progress::SessionProgress;
use super::*;
use primerouter_transport::content_transfer::{self as transfer, Frame};

pub(super) type Incoming = primerouter_compat_contract::history::RealtimeClientEnvelope<
    crate::domain::enclave_attested_worker::AttestedWorkerCompletionResponseHistoryItem,
    String,
>;

fn invalid(error: impl std::error::Error + Send + Sync + 'static) -> AttestedWorkerError {
    AttestedWorkerError::runtime(
        crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeClientFrameDecryptFailed,
        "prepare realtime content",
        error,
    )
}

fn sources(context: &RealtimeContext, progress: &SessionProgress) -> Vec<SourceText> {
    fn add(sources: &mut Vec<SourceText>, source: SourceText) {
        if !sources.iter().any(|existing| existing.same(&source)) {
            sources.push(source);
        }
    }
    fn strings(sources: &mut Vec<SourceText>, value: &serde_json::Value) {
        match value {
            serde_json::Value::String(text) => add(sources, SourceText::from(text.as_str())),
            serde_json::Value::Array(values) => {
                for value in values {
                    strings(sources, value);
                }
            }
            serde_json::Value::Object(values) => {
                for value in values.values() {
                    strings(sources, value);
                }
            }
            _ => {}
        }
    }
    let mut result = Vec::new();
    if let Some(source) = super::preparation::retained_content(context) {
        add(&mut result, source);
    }
    for source in [
        &progress.first_client_message,
        &progress.last_client_message_sent,
    ]
    .into_iter()
    .flatten()
    {
        add(&mut result, source.clone());
    }
    for value in &progress.last_responses_turn_state.replay.full_input {
        strings(&mut result, value);
    }
    result
}

/// Advertise only previously submitted hashes still present in business-owned content.
/// The response carries identifiers, and this snapshot retains no source beyond the call.
pub(super) fn retained_for_turn(
    context: &RealtimeContext,
    progress: &SessionProgress,
    id: &str,
) -> RealtimeResult<Vec<String>> {
    let offers = context
        .content_offers
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(id)
        .unwrap_or_default();
    if offers.is_empty() {
        return Ok(Vec::new());
    }
    transfer::available(&sources(context, progress), offers).map_err(invalid)
}

pub(super) async fn receive(
    bytes: Vec<u8>,
    frame: EncryptedRealtimeFrame,
    context: &RealtimeContext,
    progress: &mut SessionProgress,
    sender: &RealtimeSender,
    start: &EncryptedRealtimeFrame,
    noise: &Arc<Mutex<NoiseSession>>,
) -> RealtimeResult<Option<(EncryptedRealtimeFrame, Incoming)>> {
    let control = transfer::decode(&bytes).map_err(invalid)?;
    let Some(control) = control else {
        let value = serde_json::from_slice(&bytes).map_err(invalid)?;
        return Ok(Some((frame, value)));
    };
    drop(bytes);
    match &control {
        Frame::Submit { id, .. } => {
            if id.is_empty()
                || *id != frame.turn_request_id
                || progress.pending_content_frame.is_some()
            {
                return Err(invalid(transfer::Error::State(
                    "content submission turn identity mismatch",
                )));
            }
            // This frame already opened one Relay turn and froze its authorization,
            // price/moderation context. Definitions never replace any of those fields.
            progress.pending_content_frame = Some(frame);
        }
        Frame::Define { .. } if frame.turn_request_id.is_empty() => {}
        _ => {
            return Err(invalid(transfer::Error::State(
                "unexpected content request frame",
            )));
        }
    }
    let received = {
        let snapshot = sources(context, progress);
        progress
            .content_transfer
            .receive(control, &snapshot)
            .map_err(invalid)?
    };
    match received {
        transfer::Received::Complete { id, value, offers } => {
            let original = progress.pending_content_frame.take().ok_or_else(|| {
                invalid(transfer::Error::State(
                    "resolved content has no original turn",
                ))
            })?;
            if original.turn_request_id != id {
                return Err(invalid(transfer::Error::State(
                    "resolved content turn mismatch",
                )));
            }
            context
                .content_offers
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(id, offers);
            Ok(Some((original, value)))
        }
        transfer::Received::Need(reply) => {
            let Frame::Need { id, .. } = &reply else {
                unreachable!("receiver returns Need");
            };
            let turn_id = id.clone();
            let bytes = transfer::encode(&reply).map_err(invalid)?;
            let payload = noise
                .lock()
                .await
                .encrypt_attested_worker_large_bytes(&bytes)
                .map_err(invalid)?;
            let mut response = realtime_frame(
                start,
                progress.outgoing_sequence,
                RealtimeFrameKind::AttestedWorkerMessage,
                String::new(),
                Some(payload),
                None,
                None,
                None,
                false,
            );
            response.turn_request_id = turn_id;
            sender.send(Ok(response)).await.map_err(invalid)?;
            progress.outgoing_sequence += 1;
            Ok(None)
        }
    }
}
