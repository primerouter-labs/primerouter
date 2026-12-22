use super::{MAX_NOISE_PLAINTEXT_BYTES, ensure_noise_plaintext_size};
use crate::error::{TrustError, TrustErrorCode, TrustResult};
use flate2::{Compression, bufread::GzDecoder, write::GzEncoder};
use std::io::{Read, Write};

const HEADER_BYTES: usize = 5;
const RAW: u8 = 0;
const GZIP: u8 = 1;
const MIN_COMPRESS_BYTES: usize = 1024;
pub(super) const MAX_ENCODED_BYTES: usize = MAX_NOISE_PLAINTEXT_BYTES + HEADER_BYTES;

pub(super) fn encode(plaintext: &[u8]) -> TrustResult<Vec<u8>> {
    ensure_noise_plaintext_size(plaintext)?;
    let compressed = if plaintext.len() >= MIN_COMPRESS_BYTES {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(plaintext).map_err(compression_error)?;
        Some(encoder.finish().map_err(compression_error)?)
    } else {
        None
    };
    let (encoding, body) = match compressed.as_deref() {
        Some(body) if body.len() + 16 < plaintext.len() => (GZIP, body),
        _ => (RAW, plaintext),
    };
    let mut encoded = Vec::with_capacity(HEADER_BYTES + body.len());
    encoded.push(encoding);
    encoded.extend_from_slice(&(plaintext.len() as u32).to_be_bytes());
    encoded.extend_from_slice(body);
    Ok(encoded)
}

pub(super) fn decode(encoded: &[u8]) -> TrustResult<Vec<u8>> {
    if !(HEADER_BYTES..=MAX_ENCODED_BYTES).contains(&encoded.len()) {
        return Err(invalid("Noise frame length is invalid"));
    }
    let expected = u32::from_be_bytes([encoded[1], encoded[2], encoded[3], encoded[4]]) as usize;
    if expected > MAX_NOISE_PLAINTEXT_BYTES {
        return Err(invalid("Noise frame expanded length exceeds its maximum"));
    }
    let body = &encoded[HEADER_BYTES..];
    match encoded[0] {
        RAW if body.len() == expected => Ok(body.to_vec()),
        RAW => Err(invalid(
            "Noise frame expanded length does not match its body",
        )),
        GZIP => {
            // Each authenticated frame has its own gzip member and fixed-size window.
            let mut decoder = GzDecoder::new(body);
            let mut plaintext = Vec::with_capacity(expected);
            decoder
                .by_ref()
                .take(expected as u64 + 1)
                .read_to_end(&mut plaintext)
                .map_err(|error| {
                    TrustError::new(
                        TrustErrorCode::NoiseFrameDecompressionFailed,
                        error.to_string(),
                    )
                    .with_source(error)
                })?;
            if plaintext.len() != expected || !decoder.get_ref().is_empty() {
                return Err(invalid(
                    "Noise gzip frame has an invalid length or trailing data",
                ));
            }
            Ok(plaintext)
        }
        _ => Err(invalid("Noise frame encoding is unsupported")),
    }
}

fn compression_error(error: std::io::Error) -> TrustError {
    TrustError::new(
        TrustErrorCode::NoiseFrameCompressionFailed,
        error.to_string(),
    )
    .with_source(error)
}

fn invalid(message: &'static str) -> TrustError {
    TrustError::new(TrustErrorCode::NoiseFrameInvalid, message)
}
