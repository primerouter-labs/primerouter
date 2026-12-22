use crate::error::{TrustError, TrustErrorCode, TrustResult};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{Signature, SigningKey, VerifyingKey};
use zeroize::Zeroizing;

pub fn decode_ed25519_public_key(
    public_key_b64: &str,
    field_name: &str,
) -> TrustResult<VerifyingKey> {
    let bytes = STANDARD.decode(public_key_b64.trim()).map_err(|error| {
        TrustError::new(
            TrustErrorCode::Ed25519PublicKeyBase64DecodeFailed,
            format!("decode {field_name}: {error}"),
        )
        .with_source(error)
    })?;
    let array: [u8; 32] = bytes.as_slice().try_into().map_err(|_| {
        TrustError::new(
            TrustErrorCode::Ed25519PublicKeyLengthInvalid,
            format!("{field_name} must be 32 bytes"),
        )
    })?;
    VerifyingKey::from_bytes(&array).map_err(|error| {
        TrustError::new(
            TrustErrorCode::Ed25519PublicKeyParseFailed,
            format!("parse {field_name}: {error}"),
        )
        .with_source(error)
    })
}

pub fn decode_ed25519_signature(
    signature_b64: &str,
    field_name: &str,
) -> TrustResult<Signature> {
    let bytes = STANDARD.decode(signature_b64.trim()).map_err(|error| {
        TrustError::new(
            TrustErrorCode::Ed25519SignatureBase64DecodeFailed,
            format!("decode {field_name}: {error}"),
        )
        .with_source(error)
    })?;
    let array: [u8; 64] = bytes.as_slice().try_into().map_err(|_| {
        TrustError::new(
            TrustErrorCode::Ed25519SignatureLengthInvalid,
            format!("{field_name} must be 64 bytes"),
        )
    })?;
    Ok(Signature::from_bytes(&array))
}

pub fn decode_ed25519_signing_key(
    signing_key_b64: &str,
    field_name: &str,
) -> TrustResult<SigningKey> {
    let bytes = Zeroizing::new(STANDARD.decode(signing_key_b64.trim()).map_err(|error| {
        TrustError::new(
            TrustErrorCode::Ed25519SigningKeyBase64DecodeFailed,
            format!("decode {field_name}: {error}"),
        )
        .with_source(error)
    })?);
    let array: Zeroizing<[u8; 32]> = Zeroizing::new(bytes.as_slice().try_into().map_err(|_| {
        TrustError::new(
            TrustErrorCode::Ed25519SigningKeyLengthInvalid,
            format!("{field_name} must be a 32 byte Ed25519 seed"),
        )
    })?);
    Ok(SigningKey::from_bytes(&array))
}
