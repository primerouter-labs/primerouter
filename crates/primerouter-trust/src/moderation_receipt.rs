//! Independently signed audit evidence; the original JSON bytes are preserved across services.
use crate::signing::decode_ed25519_signing_key;
use crate::{TrustError, TrustErrorCode, TrustResult, verify_usage_receipt_json_signature};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::Signer;
use serde::{Deserialize, Serialize};
use serde_json::{Value, value::RawValue};

pub const MODERATION_RECEIPT_SCHEMA: &str = "primerouter.moderation_receipt.v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignedModerationReceipt {
    pub payload_json: String,
    pub signature_b64: String,
}

pub fn sign_moderation_receipt(
    payload: &Value,
    signing_key_b64: &str,
) -> TrustResult<SignedModerationReceipt> {
    let key = decode_ed25519_signing_key(signing_key_b64, "moderation receipt signing key")?;
    let public_key = STANDARD.encode(key.verifying_key().to_bytes());
    if payload["schema"].as_str() != Some(MODERATION_RECEIPT_SCHEMA)
        || payload["usageSigningPublicKeyB64"].as_str() != Some(public_key.as_str())
    {
        return Err(TrustError::new(
            TrustErrorCode::UsageReceiptSigningKeyMismatch,
            "moderation receipt schema or signing key mismatch",
        ));
    }
    let payload_json = serde_json::to_string(payload).map_err(|error| {
        TrustError::new(
            TrustErrorCode::UsageReceiptSigningPayloadSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    let signature_b64 = STANDARD.encode(key.sign(payload_json.as_bytes()).to_bytes());
    Ok(SignedModerationReceipt {
        payload_json,
        signature_b64,
    })
}

pub fn verify_moderation_receipt(
    receipt: &SignedModerationReceipt,
    expected_public_key_b64: &str,
) -> TrustResult<Value> {
    let raw: &RawValue = serde_json::from_str(&receipt.payload_json).map_err(|error| {
        TrustError::new(
            TrustErrorCode::UsageReceiptSigningPayloadSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    if raw.get().as_bytes() != receipt.payload_json.as_bytes() {
        return Err(TrustError::new(
            TrustErrorCode::UsageReceiptSignatureVerificationFailed,
            "moderation payload bytes differ from the signed JSON value",
        ));
    }
    verify_usage_receipt_json_signature(raw, &receipt.signature_b64, expected_public_key_b64)?;
    let payload: Value = serde_json::from_str(raw.get()).map_err(|error| {
        TrustError::new(
            TrustErrorCode::UsageReceiptSigningPayloadSerializationFailed,
            error.to_string(),
        )
        .with_source(error)
    })?;
    if payload["schema"].as_str() != Some(MODERATION_RECEIPT_SCHEMA)
        || payload["usageSigningPublicKeyB64"].as_str() != Some(expected_public_key_b64)
    {
        return Err(TrustError::new(
            TrustErrorCode::UsageReceiptSigningKeyMismatch,
            "moderation receipt schema or signing key mismatch",
        ));
    }
    Ok(payload)
}
