use crate::domain::enclave_attested_worker::EnclaveAttestedWorker;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::ports::attestation::{AttestedWorkerAttestationProvider, PartnerE2eeAttestation};
use primerouter_trust::{
    AttestationChallenge, AttestationDocument, PartnerE2eeTranscript, TeeProfile,
    sev_snp_attestation_document_from_evidence, sev_snp_attestation_report_data,
    sev_snp_partner_e2ee_attestation_document_from_evidence, sev_snp_partner_e2ee_report_data,
    standard_b64_to_url_no_pad,
};
#[cfg(target_os = "linux")]
use sev::certs::snp::Certificate;
#[cfg(target_os = "linux")]
use sev::firmware::host::{CertTableEntry, CertType};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy)]
pub(crate) struct SevSnpAttestedWorkerAttestationProvider {
    vmpl: u32,
}

impl SevSnpAttestedWorkerAttestationProvider {
    pub(crate) fn new(vmpl: u32) -> Self {
        Self { vmpl }
    }
}

impl AttestedWorkerAttestationProvider for SevSnpAttestedWorkerAttestationProvider {
    fn tee_profile(&self) -> TeeProfile {
        TeeProfile::SevSnp
    }

    fn attested_worker_attestation(
        &self,
        enclave_attested_worker: &EnclaveAttestedWorker,
        challenge: AttestationChallenge,
    ) -> AttestedWorkerResult<AttestationDocument> {
        let report_data = sev_snp_attestation_report_data(
            &challenge.nonce_b64,
            enclave_attested_worker.attested_worker_public_key_b64(),
            enclave_attested_worker.usage_signing_public_key_b64(),
        )
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::SevSnpWorkerReportDataBuildFailed,
                "build SEV-SNP worker report data",
                error,
            )
        })?;
        let evidence = request_sev_snp_evidence(report_data, self.vmpl)?;
        let mut document = sev_snp_attestation_document_from_evidence(
            &challenge.nonce_b64,
            enclave_attested_worker.attested_worker_public_key_b64(),
            enclave_attested_worker.usage_signing_public_key_b64(),
            now_unix()?,
            &evidence,
        )
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::SevSnpWorkerDocumentBuildFailed,
                "build SEV-SNP worker attestation document",
                error,
            )
        })?;
        if let Some(cpa_attestation) = super::active_cpa_attestation(
            enclave_attested_worker, &challenge.nonce_b64, document.issued_at_unix,
        )? {
            document.cpa_attestation = Some(cpa_attestation);
        }
        Ok(document)
    }

    fn partner_e2ee_attestation(
        &self,
        enclave_attested_worker: &EnclaveAttestedWorker,
        protocol_version: u32,
        challenge: String,
        session_id: String,
        noise_pattern: String,
    ) -> AttestedWorkerResult<PartnerE2eeAttestation> {
        let transcript = PartnerE2eeTranscript {
            protocol_version,
            challenge,
            session_id,
            noise_pattern,
            attested_noise_public_key: standard_b64_to_url_no_pad(
                enclave_attested_worker.attested_worker_public_key_b64(),
            )
            .map_err(|error| {
                AttestedWorkerError::runtime(
                    AttestedWorkerRuntimeStatus::SevSnpPartnerPublicKeyEncodingInvalid,
                    "encode SEV-SNP partner E2EE public key",
                    error,
                )
            })?,
        };
        let report_data = sev_snp_partner_e2ee_report_data(&transcript).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::SevSnpPartnerReportDataBuildFailed,
                "build SEV-SNP partner E2EE report data",
                error,
            )
        })?;
        let evidence = request_sev_snp_evidence(report_data, self.vmpl)?;
        let document = sev_snp_partner_e2ee_attestation_document_from_evidence(
            &transcript,
            now_unix()?,
            &evidence,
        )
        .map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::SevSnpPartnerDocumentBuildFailed,
                "build SEV-SNP partner E2EE attestation document",
                error,
            )
        })?;
        Ok(PartnerE2eeAttestation {
            document,
            transcript,
        })
    }
}

#[cfg(target_os = "linux")]
fn request_sev_snp_evidence(report_data: [u8; 64], vmpl: u32) -> AttestedWorkerResult<Vec<u8>> {
    use sev::firmware::guest::Firmware;

    let mut firmware = Firmware::open().map_err(|error| {
        AttestedWorkerError::runtime_cause(
            AttestedWorkerRuntimeStatus::SevSnpGuestDeviceUnavailable,
            "request SEV-SNP attestation",
            primerouter_error_contract::ErrorCause::with_detail(
                format!("open /dev/sev-guest: {error}"),
                error,
            ),
        )
    })?;
    let (report, certificates) = firmware
        .get_ext_report(Some(1), Some(report_data), Some(vmpl))
        .map_err(|error| {
            AttestedWorkerError::runtime_cause(
                AttestedWorkerRuntimeStatus::SevSnpReportRequestFailed,
                "request SEV-SNP attestation",
                primerouter_error_contract::ErrorCause::with_detail(
                    format!("SNP_GET_EXT_REPORT failed: {error}"),
                    error,
                ),
            )
        })?;
    if certificates.as_ref().is_none_or(|entries| {
        !entries.iter().any(|entry| entry.cert_type == CertType::ARK)
            || !entries.iter().any(|entry| entry.cert_type == CertType::ASK)
            || !entries
                .iter()
                .any(|entry| matches!(entry.cert_type, CertType::VCEK | CertType::VLEK))
    }) {
        let chain = super::amd_kds::certificates(&report)?;
        return verified_evidence(&report, &chain.ark, &chain.ask, &chain.vek);
    }
    let certificates = certificates.ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::SevSnpCertificateChainMissing,
            "request SEV-SNP attestation",
            "SNP_GET_EXT_REPORT did not return ARK/ASK/VEK certificates",
        )
    })?;
    let ark = certificate_pem(
        &certificates,
        CertType::ARK,
        AttestedWorkerRuntimeStatus::SevSnpArkCertificateMissing,
        AttestedWorkerRuntimeStatus::SevSnpArkCertificateParseFailed,
        AttestedWorkerRuntimeStatus::SevSnpArkCertificatePemEncodingFailed,
        AttestedWorkerRuntimeStatus::SevSnpArkCertificatePemUtf8Invalid,
    )?;
    let ask = certificate_pem(
        &certificates,
        CertType::ASK,
        AttestedWorkerRuntimeStatus::SevSnpAskCertificateMissing,
        AttestedWorkerRuntimeStatus::SevSnpAskCertificateParseFailed,
        AttestedWorkerRuntimeStatus::SevSnpAskCertificatePemEncodingFailed,
        AttestedWorkerRuntimeStatus::SevSnpAskCertificatePemUtf8Invalid,
    )?;
    let vek_type = if certificates
        .iter()
        .any(|entry| entry.cert_type == CertType::VCEK)
    {
        CertType::VCEK
    } else {
        CertType::VLEK
    };
    let vek = certificate_pem(
        &certificates,
        vek_type,
        AttestedWorkerRuntimeStatus::SevSnpVekCertificateMissing,
        AttestedWorkerRuntimeStatus::SevSnpVekCertificateParseFailed,
        AttestedWorkerRuntimeStatus::SevSnpVekCertificatePemEncodingFailed,
        AttestedWorkerRuntimeStatus::SevSnpVekCertificatePemUtf8Invalid,
    )?;
    verified_evidence(&report, &ark, &ask, &vek)
}

#[cfg(target_os = "linux")]
fn verified_evidence(
    report: &[u8],
    ark: &str,
    ask: &str,
    vek: &str,
) -> AttestedWorkerResult<Vec<u8>> {
    let evidence =
        primerouter_trust::sev_snp_evidence_json(report, ark, ask, vek).map_err(|error| {
            AttestedWorkerError::runtime(
                AttestedWorkerRuntimeStatus::SevSnpEvidenceSerializationFailed,
                "serialize SEV-SNP evidence",
                error,
            )
        })?;
    primerouter_trust::verified_sev_snp_claims_from_evidence(&evidence).map_err(|error| {
        AttestedWorkerError::runtime(
            AttestedWorkerRuntimeStatus::SevSnpReportRequestFailed,
            "verify SNP report and fixed AMD trust root",
            error,
        )
    })?;
    Ok(evidence)
}

#[cfg(not(target_os = "linux"))]
fn request_sev_snp_evidence(_report_data: [u8; 64], _vmpl: u32) -> AttestedWorkerResult<Vec<u8>> {
    Err(AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::SevSnpPlatformUnsupported,
        "request SEV-SNP attestation",
        "SEV-SNP attestation requires Linux with /dev/sev-guest",
    ))
}

#[cfg(target_os = "linux")]
fn certificate_pem(
    certificates: &[CertTableEntry],
    cert_type: CertType,
    missing_status: AttestedWorkerRuntimeStatus,
    parse_status: AttestedWorkerRuntimeStatus,
    pem_encoding_status: AttestedWorkerRuntimeStatus,
    pem_utf8_status: AttestedWorkerRuntimeStatus,
) -> AttestedWorkerResult<String> {
    let entry = certificates
        .iter()
        .find(|entry| entry.cert_type == cert_type)
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                missing_status,
                "request SEV-SNP attestation",
                format!("SEV-SNP certificate table is missing {cert_type}"),
            )
        })?;
    let certificate = Certificate::from_bytes(entry.data()).map_err(|error| {
        AttestedWorkerError::runtime_cause(
            parse_status,
            "request SEV-SNP attestation",
            primerouter_error_contract::ErrorCause::with_detail(
                format!("parse {cert_type} certificate: {error}"),
                error,
            ),
        )
    })?;
    let pem = certificate.to_pem().map_err(|error| {
        AttestedWorkerError::runtime_cause(
            pem_encoding_status,
            "request SEV-SNP attestation",
            primerouter_error_contract::ErrorCause::with_detail(
                format!("encode {cert_type} certificate PEM: {error}"),
                error,
            ),
        )
    })?;
    String::from_utf8(pem).map_err(|error| {
        AttestedWorkerError::runtime_cause(
            pem_utf8_status,
            "request SEV-SNP attestation",
            primerouter_error_contract::ErrorCause::with_detail(
                format!("decode {cert_type} certificate PEM: {error}"),
                error,
            ),
        )
    })
}

fn now_unix() -> AttestedWorkerResult<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| {
            AttestedWorkerError::runtime(
                crate::domain::error::AttestedWorkerRuntimeStatus::SystemTimeReadFailed,
                "read system time",
                error,
            )
        })?
        .as_secs())
}
