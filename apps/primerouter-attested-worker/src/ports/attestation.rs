use crate::domain::enclave_attested_worker::EnclaveAttestedWorker;
use crate::domain::error::AttestedWorkerResult;
use primerouter_trust::{
    AttestationChallenge, AttestationDocument, PartnerE2eeAttestationDocument,
    PartnerE2eeTranscript, TeeProfile,
};

pub trait AttestedWorkerAttestationProvider: Send + Sync + 'static {
    fn tee_profile(&self) -> TeeProfile;

    fn prepare(&self, _worker: &EnclaveAttestedWorker) -> AttestedWorkerResult<()> {
        Ok(())
    }

    fn attested_worker_attestation(
        &self,
        enclave_attested_worker: &EnclaveAttestedWorker,
        challenge: AttestationChallenge,
    ) -> AttestedWorkerResult<AttestationDocument>;

    fn partner_e2ee_attestation(
        &self,
        enclave_attested_worker: &EnclaveAttestedWorker,
        protocol_version: u32,
        challenge: String,
        session_id: String,
        noise_pattern: String,
    ) -> AttestedWorkerResult<PartnerE2eeAttestation>;
}

#[derive(Debug)]
pub struct PartnerE2eeAttestation {
    pub document: PartnerE2eeAttestationDocument,
    pub transcript: PartnerE2eeTranscript,
}
