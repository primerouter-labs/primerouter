//! Submit directly against availability piggybacked on the preceding response.
//! Only incomplete current requests retain their send bytes for a possible definition reply.
use super::relay_session::{ActiveRelaySession, realtime_payload_encrypt_error};
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::ports::realtime::{RelayOutboundFrame, RelayRealtimePayload};
use primerouter_compat_contract::history::RealtimeClientEnvelope;
use primerouter_transport::content_transfer::{self as transfer, Frame, Outgoing};

pub(super) struct PendingContent {
    outgoing: Outgoing,
    reference_bytes: usize,
    encrypted_bytes: usize,
    refill_bytes: usize,
    refill_round_trips: usize,
}

fn invalid(message: impl Into<String>) -> UserClientError {
    UserClientError::new(UserClientApiStatus::RealtimePayloadDecryptFailed, message)
}

fn transfer_error(error: transfer::Error) -> UserClientError {
    invalid(error.to_string()).with_source(error)
}

impl ActiveRelaySession {
    fn content_payload(&mut self, bytes: &[u8]) -> UserClientResult<RelayRealtimePayload> {
        let payload = self
            .noise_session
            .encrypt_attested_worker_large_bytes(bytes)
            .map_err(realtime_payload_encrypt_error)?;
        Ok(RelayRealtimePayload {
            message: payload.message,
        })
    }

    pub(super) fn prepare_client_content(
        &mut self,
        message: &RealtimeClientEnvelope,
        id: &str,
    ) -> UserClientResult<RelayRealtimePayload> {
        let outgoing = Outgoing::new(message).map_err(transfer_error)?;
        if outgoing.bytes().len() <= primerouter_trust::crypto::MAX_NOISE_PLAINTEXT_BYTES {
            return self.content_payload(outgoing.bytes());
        }
        let reference_bytes = outgoing.reference_bytes(&self.available_content_hashes);
        let frame = Frame::Submit {
            id: id.to_string(),
            parts: outgoing.plan(&self.available_content_hashes),
            offers: outgoing.offers(),
        };
        let payload = self.content_payload(&transfer::encode(&frame).map_err(transfer_error)?)?;
        self.pending_content.insert(
            id.to_string(),
            PendingContent {
                outgoing,
                reference_bytes,
                encrypted_bytes: payload.message.len(),
                refill_bytes: 0,
                refill_round_trips: 0,
            },
        );
        Ok(payload)
    }

    pub(super) fn fill_client_content(
        &mut self,
        id: &str,
        hashes: &[String],
    ) -> UserClientResult<()> {
        let pending = self.pending_content.get(id).ok_or_else(|| {
            invalid(
                "content definitions requested after input was accepted or for an unknown request",
            )
        })?;
        let parts = pending
            .outgoing
            .definitions(hashes)
            .map_err(transfer_error)?;
        let refill_bytes = parts
            .iter()
            .map(|part| match part {
                transfer::Part::Literal(bytes) => bytes.len(),
                _ => 0,
            })
            .sum::<usize>();
        let bytes = transfer::encode(&Frame::Define {
            id: id.to_string(),
            parts,
        })
        .map_err(transfer_error)?;
        let payload = self.content_payload(&bytes)?;
        let sent = payload.message.len();
        let frame = RelayOutboundFrame::ClientMessage {
            session_id: self.session_id.clone(),
            request_id: self.request_id.clone(),
            turn_request_id: String::new(),
            sequence: self.sequence,
            payload,
        };
        self.sequence += 1;
        self.stream.send_frame(frame)?;
        if let Some(pending) = self.pending_content.get_mut(id) {
            pending.encrypted_bytes += sent;
            pending.refill_bytes += refill_bytes;
            pending.refill_round_trips += 1;
        }
        Ok(())
    }

    pub(crate) fn finish_content_send(&mut self, id: &str) {
        if let Some(pending) = self.pending_content.remove(id) {
            tracing::debug!(
                request_id = %id,
                original_bytes = pending.outgoing.bytes().len(),
                offered_reference_bytes = pending.reference_bytes,
                encrypted_upload_bytes = pending.encrypted_bytes,
                refill_bytes = pending.refill_bytes,
                added_round_trips = pending.refill_round_trips,
                "realtime content upload finished"
            );
        }
    }
}
