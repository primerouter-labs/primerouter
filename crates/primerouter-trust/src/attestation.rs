mod attested_worker;
mod freshness;
mod partner_e2ee;
mod sev_snp;
mod types;
mod verifier;

pub use attested_worker::{
    validate_attestation_document, validate_historical_attestation_document,
    validate_attestation_document_with_verifier, validate_historical_attestation_document_with_verifier,
};
pub use freshness::validate_attestation_freshness;
pub use partner_e2ee::{
    partner_e2ee_challenge_nonce_b64, partner_e2ee_transcript_hash_b64,
    partner_e2ee_transcript_payload, validate_partner_e2ee_attestation_document,
    validate_partner_e2ee_attestation_document_with_verifier, validate_partner_e2ee_transcript,
};
pub use verifier::{AttestationVerifier, SevSnpAttestationVerifier};
pub use sev_snp::{
    sev_snp_attestation_document_from_evidence, sev_snp_attestation_report_data,
    sev_snp_evidence_json, sev_snp_partner_e2ee_attestation_document_from_evidence,
    sev_snp_partner_e2ee_report_data, verified_sev_snp_claims_from_evidence,
};
pub use types::{
    ATTESTATION_CLOCK_SKEW_SECONDS, AttestationChallenge, AttestationDocument,
    AttestationVerificationPolicy, EvidenceFormat, PARTNER_E2EE_NOISE_PATTERN,
    PARTNER_E2EE_PROTOCOL_VERSION, PartnerE2eeAttestationDocument,
    PartnerE2eeAttestationVerificationPolicy, PartnerE2eeTranscript, TeeProfile, TeeRegistry,
};
