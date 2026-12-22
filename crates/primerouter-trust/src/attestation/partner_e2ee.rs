use crate::error::{TrustError, TrustErrorCode, TrustResult};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use openssl::sha::sha256;

use crate::encoding::{decode_base64_present, decode_base64_url_no_pad_len};
use crate::tee_registry::{profile_for_attested_worker_claims, validate_tee_claims};

use super::freshness::validate_attestation_freshness;
use super::sev_snp::validate_sev_snp_partner_e2ee_attestation_evidence;
use super::types::{
    PARTNER_E2EE_NOISE_PATTERN, PARTNER_E2EE_PROTOCOL_VERSION, PartnerE2eeAttestationDocument,
    PartnerE2eeAttestationVerificationPolicy, PartnerE2eeTranscript,
};
use super::{AttestationVerifier, SevSnpAttestationVerifier};

pub fn partner_e2ee_transcript_payload(transcript: &PartnerE2eeTranscript) -> TrustResult<Vec<u8>> {
    serde_json::to_vec(transcript).map_err(|error| {
        TrustError::new(
            TrustErrorCode::PartnerE2eeTranscriptSerializationFailed,
            format!("serialize partner E2EE transcript: {error}"),
        )
        .with_source(error)
    })
}

pub fn partner_e2ee_transcript_hash_b64(transcript: &PartnerE2eeTranscript) -> TrustResult<String> {
    Ok(STANDARD.encode(sha256(&partner_e2ee_transcript_payload(transcript)?)))
}

pub fn partner_e2ee_challenge_nonce_b64(challenge: &str) -> TrustResult<String> {
    Ok(STANDARD.encode(decode_base64_url_no_pad_len(
        challenge,
        "partner E2EE challenge",
        32,
    )?))
}

pub fn validate_partner_e2ee_attestation_document(
    document: &PartnerE2eeAttestationDocument,
    transcript: &PartnerE2eeTranscript,
    policy: &PartnerE2eeAttestationVerificationPolicy<'_>,
) -> TrustResult<()> {
    validate_partner_e2ee_attestation_document_with_verifier(
        document, transcript, policy, &SevSnpAttestationVerifier,
    )
}

pub fn validate_partner_e2ee_attestation_document_with_verifier(
    document: &PartnerE2eeAttestationDocument,
    transcript: &PartnerE2eeTranscript,
    policy: &PartnerE2eeAttestationVerificationPolicy<'_>,
    verifier: &dyn AttestationVerifier,
) -> TrustResult<()> {
    let expected_profile = verifier.tee_profile();
    if document.tee_profile != expected_profile
        || policy.attested_worker_tee_profile != expected_profile
    {
        return Err(TrustError::new(
            TrustErrorCode::PartnerE2eeAttestationTeeProfileMismatch,
            format!("partner E2EE attestation requires {}", expected_profile.as_wire_name()),
        ));
    }
    validate_partner_e2ee_transcript(transcript)?;
    let expected_nonce_b64 = partner_e2ee_challenge_nonce_b64(&transcript.challenge)?;
    if document.nonce_b64 != expected_nonce_b64 {
        return Err(TrustError::new(
            TrustErrorCode::PartnerE2eeAttestationNonceMismatch,
            "partner E2EE attestation nonce does not match transcript challenge",
        ));
    }
    validate_attestation_freshness(
        document.issued_at_unix,
        policy.now_unix,
        policy.max_age_seconds,
    )?;
    let profile = profile_for_attested_worker_claims(
        policy.registry,
        &document.tee_profile,
        policy.attested_worker_version,
    )?;
    if document.evidence_format != profile.evidence_format
        || document.evidence_format != verifier.evidence_format()
    {
        return Err(TrustError::new(
            TrustErrorCode::PartnerE2eeAttestationEvidenceFormatMismatch,
            "partner E2EE attestation evidence format does not match TEE registry profile",
        ));
    }
    validate_tee_claims(
        profile,
        &document.claims,
        "partner E2EE attestation document",
    )?;
    verifier.verify_partner_evidence(document, transcript)
}

pub fn validate_partner_e2ee_transcript(transcript: &PartnerE2eeTranscript) -> TrustResult<()> {
    if transcript.protocol_version != PARTNER_E2EE_PROTOCOL_VERSION {
        return Err(TrustError::new(
            TrustErrorCode::PartnerE2eeTranscriptProtocolVersionUnsupported,
            "partner E2EE transcript protocolVersion is unsupported",
        ));
    }
    if transcript.session_id.trim().is_empty() {
        return Err(TrustError::new(
            TrustErrorCode::PartnerE2eeTranscriptSessionIdMissing,
            "partner E2EE transcript sessionId is empty",
        ));
    }
    if transcript.noise_pattern != PARTNER_E2EE_NOISE_PATTERN {
        return Err(TrustError::new(
            TrustErrorCode::PartnerE2eeTranscriptNoisePatternUnsupported,
            "partner E2EE transcript noisePattern is unsupported",
        ));
    }
    decode_base64_url_no_pad_len(&transcript.challenge, "partner E2EE challenge", 32)?;
    decode_base64_url_no_pad_len(
        &transcript.attested_noise_public_key,
        "partner E2EE attested Noise public key",
        32,
    )?;
    Ok(())
}

pub(super) fn validate_sev_snp_evidence(
    document: &PartnerE2eeAttestationDocument,
    transcript: &PartnerE2eeTranscript,
) -> TrustResult<()> {
    let evidence_b64 = document.evidence_b64.as_deref().ok_or_else(|| {
        TrustError::new(
            TrustErrorCode::SevSnpPartnerE2eeEvidenceMissing,
            "SEV-SNP partner E2EE attestation evidence is missing",
        )
    })?;
    let evidence =
        decode_base64_present(evidence_b64, "SEV-SNP partner E2EE attestation evidence")?;
    validate_sev_snp_partner_e2ee_attestation_evidence(document, transcript, &evidence)
}
