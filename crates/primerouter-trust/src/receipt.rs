use crate::error::{TrustError, TrustErrorCode, TrustResult};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::Signer;

use crate::protocol::{
    ATTESTED_WORKER_USAGE_RECEIPT_SCHEMA, SignedUsageReceipt, UsageReceiptPayload,
};
use crate::signing::{
    decode_ed25519_public_key, decode_ed25519_signature, decode_ed25519_signing_key,
};

pub fn usage_receipt_signing_payload(payload: &UsageReceiptPayload) -> TrustResult<Vec<u8>> {
    serde_json::to_vec(payload).map_err(|error| {
        TrustError::new(
            TrustErrorCode::UsageReceiptSigningPayloadSerializationFailed,
            format!("serialize usage receipt signing payload: {error}"),
        )
        .with_source(error)
    })
}

pub fn derive_usage_signing_public_key_b64(signing_key_b64: &str) -> TrustResult<String> {
    let signing_key = decode_ed25519_signing_key(signing_key_b64, "usage receipt signing key")?;
    Ok(STANDARD.encode(signing_key.verifying_key().to_bytes()))
}

pub fn sign_usage_receipt_payload(
    payload: &UsageReceiptPayload,
    signing_key_b64: &str,
) -> TrustResult<String> {
    let signing_key = decode_ed25519_signing_key(signing_key_b64, "usage receipt signing key")?;
    let derived_public_key_b64 = STANDARD.encode(signing_key.verifying_key().to_bytes());
    if payload.usage_signing_public_key_b64 != derived_public_key_b64 {
        return Err(TrustError::new(
            TrustErrorCode::UsageReceiptSigningKeyMismatch,
            "usage receipt signing key does not match usageSigningPublicKeyB64",
        ));
    }
    let signing_payload = usage_receipt_signing_payload(payload)?;
    Ok(STANDARD.encode(signing_key.sign(&signing_payload).to_bytes()))
}

pub fn sign_connection_test_payload(
    payload: &serde_json::Value,
    signing_key_b64: &str,
) -> TrustResult<String> {
    let signing_key = decode_ed25519_signing_key(signing_key_b64, "connection test signing key")?;
    let public_key = STANDARD.encode(signing_key.verifying_key().to_bytes());
    if payload
        .get("usageSigningPublicKeyB64")
        .and_then(serde_json::Value::as_str)
        != Some(public_key.as_str())
    {
        return Err(TrustError::new(
            TrustErrorCode::UsageReceiptSigningKeyMismatch,
            "connection test signing key does not match usageSigningPublicKeyB64",
        ));
    }
    let bytes = serde_json::to_vec(payload).map_err(|error| {
        TrustError::new(
            TrustErrorCode::UsageReceiptSigningPayloadSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    Ok(STANDARD.encode(signing_key.sign(&bytes).to_bytes()))
}

pub fn verify_usage_receipt_signature(receipt: &SignedUsageReceipt) -> TrustResult<()> {
    if receipt.payload.schema != ATTESTED_WORKER_USAGE_RECEIPT_SCHEMA {
        return Err(TrustError::new(
            TrustErrorCode::UsageReceiptSignatureVerificationFailed,
            format!(
                "unsupported usage receipt schema '{}'",
                receipt.payload.schema
            ),
        ));
    }
    let signing_payload = usage_receipt_signing_payload(&receipt.payload)?;
    verify_receipt_bytes(
        &signing_payload,
        &receipt.signature_b64,
        &receipt.payload.usage_signing_public_key_b64,
    )
}

/// Verify the original signed JSON without projecting it through a business DTO.
pub fn verify_usage_receipt_json_signature(
    payload: &serde_json::value::RawValue,
    signature_b64: &str,
    public_key_b64: &str,
) -> TrustResult<()> {
    verify_receipt_bytes(payload.get().as_bytes(), signature_b64, public_key_b64)
}

fn verify_receipt_bytes(
    payload: &[u8],
    signature_b64: &str,
    public_key_b64: &str,
) -> TrustResult<()> {
    let public_key = decode_ed25519_public_key(public_key_b64, "usage receipt public key")?;
    let signature = decode_ed25519_signature(signature_b64, "usage receipt signature")?;
    public_key.verify_strict(payload, &signature).map_err(|error| {
        TrustError::new(
            TrustErrorCode::UsageReceiptSignatureVerificationFailed,
            format!("verify usage receipt signature: {error}"),
        )
        .with_source(error)
    })
}
