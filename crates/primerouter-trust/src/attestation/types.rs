pub use crate::protocol::{
    AttestationChallenge, AttestationDocument, EvidenceFormat, PARTNER_E2EE_NOISE_PATTERN,
    PARTNER_E2EE_PROTOCOL_VERSION, PartnerE2eeAttestationDocument, PartnerE2eeTranscript,
    TeeProfile, TeeRegistry,
};

pub const ATTESTATION_CLOCK_SKEW_SECONDS: u64 = 30;

pub struct PartnerE2eeAttestationVerificationPolicy<'a> {
    pub attested_worker_tee_profile: TeeProfile,
    pub attested_worker_version: &'a str,
    pub registry: &'a TeeRegistry,
    pub max_age_seconds: u64,
    pub now_unix: u64,
}

pub struct AttestationVerificationPolicy<'a> {
    pub attested_worker_tee_profile: TeeProfile,
    pub attested_worker_version: &'a str,
    pub registry: &'a TeeRegistry,
    pub nonce_b64: &'a str,
    pub max_age_seconds: u64,
    pub now_unix: u64,
}
