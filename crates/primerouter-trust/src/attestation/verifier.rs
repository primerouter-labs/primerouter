use crate::{
    AttestationDocument, EvidenceFormat, PartnerE2eeAttestationDocument, PartnerE2eeTranscript,
    TeeProfile, TrustResult,
};

/// Verifies the evidence binding for the TEE profile selected by the composition root.
pub trait AttestationVerifier: std::fmt::Debug + Send + Sync {
    fn tee_profile(&self) -> TeeProfile;
    fn evidence_format(&self) -> EvidenceFormat;
    fn profile_label(&self) -> &'static str;
    fn evidence_label(&self) -> &'static str;
    fn verify_worker_evidence(&self, document: &AttestationDocument) -> TrustResult<()>;
    fn verify_partner_evidence(
        &self,
        document: &PartnerE2eeAttestationDocument,
        transcript: &PartnerE2eeTranscript,
    ) -> TrustResult<()>;
}

#[derive(Debug, Clone, Copy)]
pub struct SevSnpAttestationVerifier;

impl AttestationVerifier for SevSnpAttestationVerifier {
    fn tee_profile(&self) -> TeeProfile {
        TeeProfile::SevSnp
    }

    fn evidence_format(&self) -> EvidenceFormat {
        EvidenceFormat::AmdSevSnpReport
    }

    fn profile_label(&self) -> &'static str {
        "AMD SEV-SNP"
    }

    fn evidence_label(&self) -> &'static str {
        "AMD SEV-SNP Report"
    }

    fn verify_worker_evidence(&self, document: &AttestationDocument) -> TrustResult<()> {
        super::attested_worker::validate_sev_snp_evidence(document)
    }

    fn verify_partner_evidence(
        &self,
        document: &PartnerE2eeAttestationDocument,
        transcript: &PartnerE2eeTranscript,
    ) -> TrustResult<()> {
        super::partner_e2ee::validate_sev_snp_evidence(document, transcript)
    }
}
