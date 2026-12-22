use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::Signer;
use std::collections::BTreeSet;

use crate::error::{TrustError, TrustErrorCode, TrustResult};
use crate::protocol::{
    AttestationDocument, CPA_ATTESTATION_SCHEMA, CpaAttestationPayload, CpaTrustMode,
    CpaTrustPolicy, CpaTrustState, SignedCpaAttestation,
};
use crate::signing::{
    decode_ed25519_public_key, decode_ed25519_signature, decode_ed25519_signing_key,
};

/// Serialize the canonical CPA attestation payload that is signed by the Worker's TEE-attested key.
pub fn cpa_attestation_signing_payload(payload: &CpaAttestationPayload) -> TrustResult<Vec<u8>> {
    serde_json::to_vec(payload).map_err(|error| {
        TrustError::new(
            TrustErrorCode::CpaAttestationPayloadSerializationFailed,
            format!("serialize CPA attestation payload: {error}"),
        )
        .with_source(error)
    })
}

/// Sign a Worker CPA runtime statement using the TEE-attested Ed25519 `usage_signing_key`.
pub fn sign_cpa_attestation(
    payload: CpaAttestationPayload,
    signing_key_b64: &str,
) -> TrustResult<SignedCpaAttestation> {
    if payload.schema != CPA_ATTESTATION_SCHEMA {
        return Err(TrustError::new(
            TrustErrorCode::CpaAttestationSchemaUnsupported,
            "CPA attestation schema is unsupported",
        ));
    }
    validate_cpa_metadata(&payload)?;
    let signing_key = decode_ed25519_signing_key(signing_key_b64, "CPA attestation signing key")?;
    let derived_public_key_b64 = STANDARD.encode(signing_key.verifying_key().to_bytes());
    if payload.usage_signing_public_key_b64 != derived_public_key_b64 {
        return Err(TrustError::new(
            TrustErrorCode::CpaAttestationSigningKeyMismatch,
            "CPA attestation signing key does not match usageSigningPublicKeyB64",
        ));
    }
    let signing_bytes = cpa_attestation_signing_payload(&payload)?;
    let signature_b64 = STANDARD.encode(signing_key.sign(&signing_bytes).to_bytes());
    Ok(SignedCpaAttestation {
        payload,
        signature_b64,
    })
}

/// Verify a signed CPA runtime statement against an `AttestationDocument` nonce and attested key.
pub fn verify_cpa_attestation(
    statement: &SignedCpaAttestation,
    expected_nonce_b64: &str,
    expected_usage_signing_public_key_b64: &str,
) -> TrustResult<()> {
    if statement.payload.schema != CPA_ATTESTATION_SCHEMA {
        return Err(TrustError::new(
            TrustErrorCode::CpaAttestationSchemaUnsupported,
            "CPA attestation schema is unsupported",
        ));
    }
    if statement.payload.nonce_b64 != expected_nonce_b64 {
        return Err(TrustError::new(
            TrustErrorCode::CpaAttestationNonceMismatch,
            "CPA attestation nonce does not match attestation document",
        ));
    }
    if statement.payload.usage_signing_public_key_b64 != expected_usage_signing_public_key_b64 {
        return Err(TrustError::new(
            TrustErrorCode::CpaAttestationSigningKeyMismatch,
            "CPA attestation signing public key does not match attestation document",
        ));
    }
    validate_cpa_metadata(&statement.payload)?;
    let public_key = decode_ed25519_public_key(
        expected_usage_signing_public_key_b64,
        "CPA attestation public key",
    )?;
    let signature =
        decode_ed25519_signature(&statement.signature_b64, "CPA attestation signature")?;
    let payload = cpa_attestation_signing_payload(&statement.payload)?;
    public_key.verify_strict(&payload, &signature).map_err(|error| {
        TrustError::new(
            TrustErrorCode::CpaAttestationSignatureVerificationFailed,
            format!("verify CPA attestation signature: {error}"),
        )
        .with_source(error)
    })
}

/// Verify the optional CPA statement embedded in an `AttestationDocument`.
pub fn verify_document_cpa_attestation(document: &AttestationDocument) -> TrustResult<()> {
    let Some(statement) = document.cpa_attestation.as_ref() else {
        return Ok(());
    };
    verify_cpa_attestation(
        statement,
        &document.nonce_b64,
        &document.usage_signing_public_key_b64,
    )
}

fn validate_cpa_metadata(payload: &CpaAttestationPayload) -> TrustResult<()> {
    let sha = payload.cpa_binary_sha256.trim();
    if sha.len() != 64
        || !sha
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(TrustError::new(
            TrustErrorCode::CpaAttestationMetadataMissing,
            "CPA attestation cpaBinarySha256 must be a lowercase 64-char hex digest",
        ));
    }
    if payload.cpa_git_commit.trim().is_empty() || payload.cpa_version.trim().is_empty() {
        return Err(TrustError::new(
            TrustErrorCode::CpaAttestationMetadataMissing,
            "CPA attestation cpaGitCommit and cpaVersion are required",
        ));
    }
    Ok(())
}

impl CpaTrustPolicy {
    pub fn normalized(self) -> Self {
        Self {
            mode: self.mode,
            trusted_cpa_sha256s: unique_normalized_digests(self.trusted_cpa_sha256s),
            blocked_cpa_sha256s: unique_normalized_digests(self.blocked_cpa_sha256s),
        }
    }

    pub fn allows_cpa_sha256(&self, cpa_binary_sha256: &str) -> bool {
        let normalized = cpa_binary_sha256.trim().to_ascii_lowercase();
        if normalized.is_empty()
            || self
                .blocked_cpa_sha256s
                .iter()
                .any(|item| item.eq_ignore_ascii_case(&normalized))
        {
            return false;
        }
        match self.mode {
            CpaTrustMode::TrustRegistryAll => true,
            CpaTrustMode::ManualAllowlist => self
                .trusted_cpa_sha256s
                .iter()
                .any(|item| item.eq_ignore_ascii_case(&normalized)),
        }
    }

    pub fn cpa_state(&self, cpa_binary_sha256: &str) -> CpaTrustState {
        let normalized = cpa_binary_sha256.trim().to_ascii_lowercase();
        if self
            .blocked_cpa_sha256s
            .iter()
            .any(|item| item.eq_ignore_ascii_case(&normalized))
        {
            return CpaTrustState::Blocked;
        }
        if self.allows_cpa_sha256(&normalized) {
            return CpaTrustState::Trusted;
        }
        CpaTrustState::Untrusted
    }

    pub fn enforce_statement(&self, statement: &SignedCpaAttestation) -> TrustResult<()> {
        if self.allows_cpa_sha256(&statement.payload.cpa_binary_sha256) {
            return Ok(());
        }
        Err(TrustError::new(
            TrustErrorCode::CpaTrustPolicyDenied,
            format!(
                "CPA binary {} (version {}, commit {}) is not trusted by local CPA policy",
                statement.payload.cpa_binary_sha256,
                statement.payload.cpa_version,
                statement.payload.cpa_git_commit
            ),
        ))
    }
}

fn unique_normalized_digests(values: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for value in values {
        let normalized = value.trim().to_ascii_lowercase();
        if normalized.is_empty() || !seen.insert(normalized.clone()) {
            continue;
        }
        result.push(normalized);
    }
    result
}
