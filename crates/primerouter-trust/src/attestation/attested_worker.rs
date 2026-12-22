use crate::error::{TrustError, TrustErrorCode, TrustResult};

use crate::encoding::{decode_base64_present, validate_base64_len};
use crate::tee_registry::{profile_for_attested_worker_claims, validate_tee_claims};

use super::freshness::validate_attestation_freshness;
use super::sev_snp::validate_sev_snp_attestation_evidence;
use super::types::{AttestationDocument, AttestationVerificationPolicy};
use super::{AttestationVerifier, SevSnpAttestationVerifier};

pub fn validate_attestation_document(
    document: &AttestationDocument,
    policy: &AttestationVerificationPolicy<'_>,
) -> TrustResult<()> {
    validate_attestation_document_with_verifier(document, policy, &SevSnpAttestationVerifier)
}

pub fn validate_attestation_document_with_verifier(
    document: &AttestationDocument,
    policy: &AttestationVerificationPolicy<'_>,
    verifier: &dyn AttestationVerifier,
) -> TrustResult<()> {
    validate_attestation_freshness(
        document.issued_at_unix,
        policy.now_unix,
        policy.max_age_seconds,
    )?;
    validate_historical_attestation_document_with_verifier(document, policy, verifier)
}

/// Verify archived evidence and key binding. This does not claim current freshness or availability.
pub fn validate_historical_attestation_document(
    document: &AttestationDocument,
    policy: &AttestationVerificationPolicy<'_>,
) -> TrustResult<()> {
    validate_historical_attestation_document_with_verifier(document, policy, &SevSnpAttestationVerifier)
}

/// Verify archived evidence and key binding with the selected profile implementation.
pub fn validate_historical_attestation_document_with_verifier(
    document: &AttestationDocument,
    policy: &AttestationVerificationPolicy<'_>,
    verifier: &dyn AttestationVerifier,
) -> TrustResult<()> {
    let expected_profile = verifier.tee_profile();
    if document.tee_profile != expected_profile
        || policy.attested_worker_tee_profile != expected_profile
    {
        return Err(TrustError::new(
            TrustErrorCode::AttestationTeeProfileMismatch,
            format!("worker attestation requires {}", expected_profile.as_wire_name()),
        ));
    }
    if document.nonce_b64 != policy.nonce_b64 {
        return Err(TrustError::new(
            TrustErrorCode::AttestationNonceMismatch,
            "attestation nonce does not match challenge",
        ));
    }
    let profile = profile_for_attested_worker_claims(
        policy.registry,
        &document.tee_profile,
        policy.attested_worker_version,
    )?;
    if document.evidence_format != profile.evidence_format
        || document.evidence_format != verifier.evidence_format()
    {
        return Err(TrustError::new(
            TrustErrorCode::AttestationEvidenceFormatMismatch,
            "attestation evidence format does not match TEE registry profile",
        ));
    }
    validate_base64_len(
        &document.attested_worker_public_key_b64,
        "attestation document worker public key",
        32,
    )?;
    validate_base64_len(
        &document.usage_signing_public_key_b64,
        "attestation document usage signing public key",
        32,
    )?;
    validate_tee_claims(profile, &document.claims, "attestation document")?;
    verifier.verify_worker_evidence(document)?;
    crate::cpa_trust::verify_document_cpa_attestation(document)?;
    Ok(())
}

pub(super) fn validate_sev_snp_evidence(document: &AttestationDocument) -> TrustResult<()> {
    let evidence_b64 = document.evidence_b64.as_deref().ok_or_else(|| {
        TrustError::new(
            TrustErrorCode::SevSnpAttestationEvidenceMissing,
            "SEV-SNP attestation evidence is missing",
        )
    })?;
    let evidence = decode_base64_present(evidence_b64, "SEV-SNP attestation evidence")?;
    validate_sev_snp_attestation_evidence(document, &evidence)
}
