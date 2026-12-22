//! An atomic opaque payload containing individually authenticated bounded records.
//! The v1 envelope uses one record for small payloads and a container for large ones.
//! Containers exceed the maximum single-record length, making the discriminator unambiguous.
use super::*;

const MAGIC: &[u8; 8] = b"PRNJSON1";
const HEADER: usize = 32;
const INNER_HEADER: usize = 28;
const PIECE: usize = MAX_NOISE_PLAINTEXT_BYTES - INNER_HEADER;
const MIN_CONTAINER: usize = noise_frame::MAX_ENCODED_BYTES + 17;

fn invalid(reason: &'static str) -> TrustError {
    TrustError::new(TrustErrorCode::NoiseFrameInvalid, reason)
}

pub(super) fn encrypt(
    transport: &mut TransportState,
    bytes: &[u8],
) -> TrustResult<WireNoisePayload> {
    if bytes.len() <= MAX_NOISE_PLAINTEXT_BYTES {
        return super::encrypt_bytes(transport, bytes);
    }
    let total = u32::try_from(bytes.len())
        .map_err(|_| invalid("Noise message length cannot be represented by the v1 container"))?;
    let count = u32::try_from(bytes.len().div_ceil(PIECE))
        .map_err(|_| invalid("Noise record count cannot be represented by the v1 container"))?;
    let mut id = [0_u8; 16];
    rand_bytes(&mut id).map_err(|error| {
        TrustError::new(
            TrustErrorCode::NoiseMessageWriteFailed,
            format!("generate Noise message identity: {error}"),
        )
        .with_source(error)
    })?;
    let mut message = Vec::new();
    message.extend_from_slice(MAGIC);
    message.extend_from_slice(&count.to_be_bytes());
    message.extend_from_slice(&total.to_be_bytes());
    message.extend_from_slice(&id);
    for (index, piece) in bytes.chunks(PIECE).enumerate() {
        let mut inner = Vec::with_capacity(INNER_HEADER + piece.len());
        inner.extend_from_slice(&id);
        inner.extend_from_slice(&(index as u32).to_be_bytes());
        inner.extend_from_slice(&count.to_be_bytes());
        inner.extend_from_slice(&total.to_be_bytes());
        inner.extend_from_slice(piece);
        let record = super::encrypt_bytes(transport, &inner)?.message;
        message.extend_from_slice(&(record.len() as u32).to_be_bytes());
        message.extend_from_slice(&record);
    }
    message.resize(message.len().max(MIN_CONTAINER), 0);
    Ok(WireNoisePayload { message })
}

pub(super) fn decrypt(transport: &mut TransportState, message: &[u8]) -> TrustResult<Vec<u8>> {
    const MIN_RECORD_WIRE_BYTES: usize = 4 + 16;
    const MAX_RECORD_WIRE_BYTES: usize = 4 + noise_frame::MAX_ENCODED_BYTES + 16;
    if message.len() < MIN_CONTAINER || message.get(..8) != Some(MAGIC.as_slice()) {
        return Err(invalid("Invalid large Noise message discriminator"));
    }
    let number = |bytes: &[u8]| u32::from_be_bytes(bytes.try_into().unwrap()) as usize;
    let count = number(&message[8..12]);
    let total = number(&message[12..16]);
    if total <= MAX_NOISE_PLAINTEXT_BYTES || count != total.div_ceil(PIECE) {
        return Err(invalid("Invalid large Noise message bounds"));
    }
    let minimum = count
        .checked_mul(MIN_RECORD_WIRE_BYTES)
        .and_then(|bytes| HEADER.checked_add(bytes))
        .ok_or_else(|| invalid("Large Noise container minimum bound overflow"))?;
    let maximum = count
        .checked_mul(MAX_RECORD_WIRE_BYTES)
        .and_then(|bytes| HEADER.checked_add(bytes))
        .ok_or_else(|| invalid("Large Noise container bound overflow"))?;
    if message.len() < minimum || message.len() > maximum.max(MIN_CONTAINER) {
        return Err(invalid("Large Noise container exceeds its encoded bound"));
    }
    let id = &message[16..HEADER];
    let mut offset = HEADER;
    // Never preallocate based on the unauthenticated `total` header field;
    // grow incrementally only as each individual record passes AEAD verification.
    let mut plaintext = Vec::with_capacity(PIECE.min(total));
    for index in 0..count {
        let len_end = offset
            .checked_add(4)
            .ok_or_else(|| invalid("Noise record offset overflow"))?;
        let size = number(
            message
                .get(offset..len_end)
                .ok_or_else(|| invalid("Truncated Noise record length"))?,
        );
        offset = len_end;
        if !(16..=noise_frame::MAX_ENCODED_BYTES + 16).contains(&size) {
            return Err(invalid("Invalid individual Noise record length"));
        }
        let record_end = offset
            .checked_add(size)
            .ok_or_else(|| invalid("Noise record offset overflow"))?;
        let record = message
            .get(offset..record_end)
            .ok_or_else(|| invalid("Truncated Noise record"))?;
        offset = record_end;
        let encoded = read_noise_message(transport, record)?;
        let inner = noise_frame::decode(&encoded)?;
        let remaining = total
            .checked_sub(plaintext.len())
            .ok_or_else(|| invalid("Authenticated Noise plaintext exceeded declared total"))?;
        let expected = remaining.min(PIECE);
        if inner.len() != INNER_HEADER + expected
            || &inner[..16] != id
            || number(&inner[16..20]) != index
            || number(&inner[20..24]) != count
            || number(&inner[24..28]) != total
        {
            return Err(invalid(
                "Authenticated Noise message identity/order/length mismatch",
            ));
        }
        let piece = &inner[INNER_HEADER..];
        if plaintext
            .len()
            .checked_add(piece.len())
            .is_none_or(|next| next > total)
        {
            return Err(invalid("Authenticated Noise plaintext exceeded declared total"));
        }
        plaintext
            .try_reserve(piece.len())
            .map_err(|_| invalid("Large Noise plaintext allocation failed"))?;
        plaintext.extend_from_slice(piece);
    }
    if plaintext.len() != total
        || message.len() != offset.max(MIN_CONTAINER)
        || message[offset..].iter().any(|byte| *byte != 0)
    {
        return Err(invalid(
            "Invalid Noise container padding or trailing records",
        ));
    }
    Ok(plaintext)
}
