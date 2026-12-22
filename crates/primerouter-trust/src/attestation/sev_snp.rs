use crate::encoding::{bytes_to_lower_hex, decode_base64_present};
use crate::error::{TrustError, TrustErrorCode, TrustResult};
use crate::{EvidenceFormat, TeeClaim};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use openssl::sha::sha512;
use serde::{Deserialize, Serialize};
use sev::certs::snp::builtin;
use sev::certs::snp::{Certificate, Chain, Verifiable};
use sev::firmware::guest::AttestationReport as SnpAttestationReport;
use sev::parser::ByteParser;

use super::partner_e2ee::partner_e2ee_transcript_payload;
use super::types::{
    AttestationDocument, PartnerE2eeAttestationDocument, PartnerE2eeTranscript, TeeProfile,
};

const SEV_SNP_REPORT_DATA_SCHEMA: &str = "primerouter.sev_snp.report_data.v1";
const SEV_SNP_ATTESTED_WORKER_ATTESTATION_PURPOSE: &str = "attested_worker_attestation";
const SEV_SNP_PARTNER_E2EE_PURPOSE: &str = "partner_e2ee_attestation";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SevSnpAttestedWorkerReportDataBinding<'a> {
    schema: &'static str,
    purpose: &'static str,
    nonce_b64: &'a str,
    attested_worker_public_key_b64: &'a str,
    usage_signing_public_key_b64: &'a str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SevSnpTranscriptReportDataBinding {
    schema: &'static str,
    purpose: &'static str,
    transcript_sha512_b64: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SevSnpEvidence {
    report_b64: String,
    ark_certificate_pem: String,
    ask_certificate_pem: String,
    vek_certificate_pem: String,
}

pub fn sev_snp_attestation_report_data(
    nonce_b64: &str,
    attested_worker_public_key_b64: &str,
    usage_signing_public_key_b64: &str,
) -> TrustResult<[u8; 64]> {
    let payload = serde_json::to_vec(&SevSnpAttestedWorkerReportDataBinding {
        schema: SEV_SNP_REPORT_DATA_SCHEMA,
        purpose: SEV_SNP_ATTESTED_WORKER_ATTESTATION_PURPOSE,
        nonce_b64,
        attested_worker_public_key_b64,
        usage_signing_public_key_b64,
    })
    .map_err(|error| {
        TrustError::new(
            TrustErrorCode::SevSnpWorkerReportBindingSerializationFailed,
            format!("serialize SEV-SNP worker report data binding: {error}"),
        )
        .with_source(error)
    })?;
    Ok(sha512(&payload))
}

pub fn sev_snp_partner_e2ee_report_data(
    transcript: &PartnerE2eeTranscript,
) -> TrustResult<[u8; 64]> {
    transcript_report_data(
        SEV_SNP_PARTNER_E2EE_PURPOSE,
        &partner_e2ee_transcript_payload(transcript)?,
    )
}

fn transcript_report_data(
    purpose: &'static str,
    transcript_payload: &[u8],
) -> TrustResult<[u8; 64]> {
    let payload = serde_json::to_vec(&SevSnpTranscriptReportDataBinding {
        schema: SEV_SNP_REPORT_DATA_SCHEMA,
        purpose,
        transcript_sha512_b64: STANDARD.encode(sha512(transcript_payload)),
    })
    .map_err(|error| {
        TrustError::new(
            TrustErrorCode::SevSnpTranscriptBindingSerializationFailed,
            format!("serialize SEV-SNP transcript binding: {error}"),
        )
        .with_source(error)
    })?;
    Ok(sha512(&payload))
}

pub fn sev_snp_evidence_json(
    report: &[u8],
    ark_certificate_pem: &str,
    ask_certificate_pem: &str,
    vek_certificate_pem: &str,
) -> TrustResult<Vec<u8>> {
    serde_json::to_vec(&SevSnpEvidence {
        report_b64: STANDARD.encode(report),
        ark_certificate_pem: ark_certificate_pem.to_string(),
        ask_certificate_pem: ask_certificate_pem.to_string(),
        vek_certificate_pem: vek_certificate_pem.to_string(),
    })
    .map_err(|error| {
        TrustError::new(
            TrustErrorCode::SevSnpEvidenceEnvelopeSerializationFailed,
            format!("serialize SEV-SNP evidence envelope: {error}"),
        )
        .with_source(error)
    })
}

pub fn verified_sev_snp_claims_from_evidence(evidence: &[u8]) -> TrustResult<Vec<TeeClaim>> {
    let report = parse_and_verify_sev_snp_evidence(evidence)?;
    Ok(claims_from_report(&report))
}

pub fn sev_snp_attestation_document_from_evidence(
    nonce_b64: &str,
    attested_worker_public_key_b64: &str,
    usage_signing_public_key_b64: &str,
    issued_at_unix: u64,
    evidence: &[u8],
) -> TrustResult<AttestationDocument> {
    let report = parse_sev_snp_report_from_evidence(evidence)?;
    validate_report_data(
        &report,
        &sev_snp_attestation_report_data(
            nonce_b64,
            attested_worker_public_key_b64,
            usage_signing_public_key_b64,
        )?,
        "SEV-SNP attestation",
    )?;
    Ok(AttestationDocument {
        tee_profile: TeeProfile::SevSnp,
        evidence_format: EvidenceFormat::AmdSevSnpReport,
        nonce_b64: nonce_b64.to_string(),
        attested_worker_public_key_b64: attested_worker_public_key_b64.to_string(),
        usage_signing_public_key_b64: usage_signing_public_key_b64.to_string(),
        issued_at_unix,
        claims: claims_from_report(&report),
        evidence_b64: Some(STANDARD.encode(evidence)),
        cpa_attestation: None,
    })
}

pub fn sev_snp_partner_e2ee_attestation_document_from_evidence(
    transcript: &PartnerE2eeTranscript,
    issued_at_unix: u64,
    evidence: &[u8],
) -> TrustResult<PartnerE2eeAttestationDocument> {
    let report = parse_sev_snp_report_from_evidence(evidence)?;
    validate_report_data(
        &report,
        &sev_snp_partner_e2ee_report_data(transcript)?,
        "SEV-SNP partner E2EE attestation",
    )?;
    Ok(PartnerE2eeAttestationDocument {
        tee_profile: TeeProfile::SevSnp,
        evidence_format: EvidenceFormat::AmdSevSnpReport,
        nonce_b64: super::partner_e2ee::partner_e2ee_challenge_nonce_b64(&transcript.challenge)?,
        issued_at_unix,
        claims: claims_from_report(&report),
        evidence_b64: Some(STANDARD.encode(evidence)),
    })
}

pub(super) fn validate_sev_snp_attestation_evidence(
    document: &AttestationDocument,
    evidence: &[u8],
) -> TrustResult<()> {
    let report = parse_and_verify_sev_snp_evidence(evidence)?;
    validate_report_data(
        &report,
        &sev_snp_attestation_report_data(
            &document.nonce_b64,
            &document.attested_worker_public_key_b64,
            &document.usage_signing_public_key_b64,
        )?,
        "SEV-SNP attestation",
    )?;
    validate_sev_snp_claims_match_evidence(&document.claims, "SEV-SNP attestation", &report)
}

pub(super) fn validate_sev_snp_partner_e2ee_attestation_evidence(
    document: &PartnerE2eeAttestationDocument,
    transcript: &PartnerE2eeTranscript,
    evidence: &[u8],
) -> TrustResult<()> {
    let report = parse_and_verify_sev_snp_evidence(evidence)?;
    validate_report_data(
        &report,
        &sev_snp_partner_e2ee_report_data(transcript)?,
        "SEV-SNP partner E2EE attestation",
    )?;
    validate_sev_snp_claims_match_evidence(
        &document.claims,
        "SEV-SNP partner E2EE attestation",
        &report,
    )
}

fn parse_and_verify_sev_snp_evidence(evidence: &[u8]) -> TrustResult<SnpAttestationReport> {
    let evidence = parse_sev_snp_evidence(evidence)?;
    let report = parse_report(&evidence.report_b64)?;
    let ark = Certificate::from_pem(evidence.ark_certificate_pem.as_bytes()).map_err(|error| {
        TrustError::new(
            TrustErrorCode::SevSnpArkCertificateParseFailed,
            format!("parse SEV-SNP ARK certificate: {error}"),
        )
        .with_source(error)
    })?;
    ensure_pinned_amd_ark(&ark)?;
    let ask = Certificate::from_pem(evidence.ask_certificate_pem.as_bytes()).map_err(|error| {
        TrustError::new(
            TrustErrorCode::SevSnpAskCertificateParseFailed,
            format!("parse SEV-SNP ASK certificate: {error}"),
        )
        .with_source(error)
    })?;
    let vek = Certificate::from_pem(evidence.vek_certificate_pem.as_bytes()).map_err(|error| {
        TrustError::new(
            TrustErrorCode::SevSnpVekCertificateParseFailed,
            format!("parse SEV-SNP VEK certificate: {error}"),
        )
        .with_source(error)
    })?;
    let chain = Chain::from((ask, ark, vek));
    (&chain, &report).verify().map_err(|error| {
        TrustError::new(
            TrustErrorCode::SevSnpEvidenceVerificationFailed,
            format!("verify SEV-SNP certificate chain and report signature: {error}"),
        )
        .with_source(error)
    })?;
    validate_sev_snp_report_invariants(&report)?;
    Ok(report)
}

fn validate_sev_snp_report_invariants(report: &SnpAttestationReport) -> TrustResult<()> {
    if report.policy.debug_allowed() {
        return Err(TrustError::new(
            TrustErrorCode::SevSnpEvidenceVerificationFailed,
            "SEV-SNP guest policy permits debugging",
        ));
    }
    if report.policy.migrate_ma_allowed() {
        return Err(TrustError::new(
            TrustErrorCode::SevSnpEvidenceVerificationFailed,
            "SEV-SNP guest policy permits migration agent",
        ));
    }
    if report.vmpl != 0 {
        return Err(TrustError::new(
            TrustErrorCode::SevSnpEvidenceVerificationFailed,
            format!("SEV-SNP report VMPL must be 0, got {}", report.vmpl),
        ));
    }
    if report.sig_algo != 1 {
        return Err(TrustError::new(
            TrustErrorCode::SevSnpEvidenceVerificationFailed,
            format!(
                "SEV-SNP report signature algorithm must be ECDSA P-384 (1), got {}",
                report.sig_algo
            ),
        ));
    }
    Ok(())
}

fn parse_sev_snp_report_from_evidence(evidence: &[u8]) -> TrustResult<SnpAttestationReport> {
    let evidence = parse_sev_snp_evidence(evidence)?;
    parse_report(&evidence.report_b64)
}

fn parse_sev_snp_evidence(evidence: &[u8]) -> TrustResult<SevSnpEvidence> {
    serde_json::from_slice(evidence).map_err(|error| {
        TrustError::new(
            TrustErrorCode::SevSnpEvidenceEnvelopeJsonInvalid,
            format!("parse SEV-SNP evidence envelope: {error}"),
        )
        .with_source(error)
    })
}

fn parse_report(report_b64: &str) -> TrustResult<SnpAttestationReport> {
    let report = decode_base64_present(report_b64, "SEV-SNP report")?;
    SnpAttestationReport::from_bytes(&report).map_err(|error| {
        TrustError::new(
            TrustErrorCode::SevSnpReportParseFailed,
            format!("parse SEV-SNP report: {error}"),
        )
        .with_source(error)
    })
}

fn ensure_pinned_amd_ark(ark: &Certificate) -> TrustResult<()> {
    let builtins = [
        builtin::milan::ark,
        builtin::genoa::ark,
        builtin::turin::ark,
    ];
    for builtin_ark in builtins {
        let builtin_ark = builtin_ark().map_err(|error| {
            TrustError::new(
                TrustErrorCode::SevSnpBuiltinArkLoadFailed,
                format!("load built-in AMD SEV-SNP ARK certificate: {error}"),
            )
            .with_source(error)
        })?;
        if &builtin_ark == ark {
            return Ok(());
        }
    }
    Err(TrustError::new(
        TrustErrorCode::SevSnpArkNotPinned,
        "SEV-SNP ARK certificate is not a pinned AMD root",
    ))
}

fn validate_report_data(
    report: &SnpAttestationReport,
    expected: &[u8; 64],
    document_name: &str,
) -> TrustResult<()> {
    if report.report_data != *expected {
        return Err(TrustError::new(
            TrustErrorCode::SevSnpReportDataMismatch,
            format!("{document_name} REPORT_DATA does not match PrimeRouter binding"),
        ));
    }
    Ok(())
}

fn validate_sev_snp_claims_match_evidence(
    claims: &[TeeClaim],
    document_name: &str,
    report: &SnpAttestationReport,
) -> TrustResult<()> {
    let evidence_claims = claims_from_report(report);
    for claim in claims {
        let Some(evidence_claim) = evidence_claims
            .iter()
            .find(|evidence_claim| evidence_claim.name == claim.name)
        else {
            return Err(TrustError::new(
                TrustErrorCode::SevSnpEvidenceClaimMissing,
                format!(
                    "{document_name} claim {} is not derived from SEV-SNP evidence",
                    claim.name
                ),
            ));
        };
        if evidence_claim.value != claim.value {
            return Err(TrustError::new(
                TrustErrorCode::SevSnpEvidenceClaimMismatch,
                format!(
                    "{document_name} claim {} does not match SEV-SNP evidence",
                    claim.name
                ),
            ));
        }
    }
    Ok(())
}

fn claims_from_report(report: &SnpAttestationReport) -> Vec<TeeClaim> {
    let mut claims = Vec::with_capacity(24);
    claims.push(claim(
        "snp.measurement",
        bytes_to_lower_hex(&report.measurement),
    ));
    claims.push(claim(
        "snp.report_data",
        bytes_to_lower_hex(&report.report_data),
    ));
    claims.push(claim(
        "snp.host_data",
        bytes_to_lower_hex(&report.host_data),
    ));
    claims.push(claim(
        "snp.id_key_digest",
        bytes_to_lower_hex(&report.id_key_digest),
    ));
    claims.push(claim(
        "snp.author_key_digest",
        bytes_to_lower_hex(&report.author_key_digest),
    ));
    claims.push(claim(
        "snp.report_id",
        bytes_to_lower_hex(&report.report_id),
    ));
    claims.push(claim("snp.vmpl", report.vmpl.to_string()));
    claims.push(claim("snp.guest_svn", report.guest_svn.to_string()));
    claims.push(claim("snp.report.version", report.version.to_string()));
    claims.push(claim("snp.signature_algo", report.sig_algo.to_string()));
    claims.push(claim(
        "snp.policy",
        format!("{:016x}", u64::from(report.policy)),
    ));
    claims.push(claim(
        "snp.policy.debug",
        report.policy.debug_allowed().to_string(),
    ));
    claims.push(claim(
        "snp.policy.smt",
        report.policy.smt_allowed().to_string(),
    ));
    claims.push(claim(
        "snp.policy.migration_agent",
        report.policy.migrate_ma_allowed().to_string(),
    ));
    claims.push(claim(
        "snp.policy.single_socket",
        report.policy.single_socket_required().to_string(),
    ));
    claims.push(claim(
        "snp.reported_tcb.bootloader",
        report.reported_tcb.bootloader.to_string(),
    ));
    claims.push(claim(
        "snp.reported_tcb.tee",
        report.reported_tcb.tee.to_string(),
    ));
    claims.push(claim(
        "snp.reported_tcb.snp",
        report.reported_tcb.snp.to_string(),
    ));
    claims.push(claim(
        "snp.reported_tcb.microcode",
        report.reported_tcb.microcode.to_string(),
    ));
    if let Some(fmc) = report.reported_tcb.fmc {
        claims.push(claim("snp.reported_tcb.fmc", fmc.to_string()));
    }
    if report.chip_id != [0; 64] {
        claims.push(claim("snp.chip_id", bytes_to_lower_hex(&report.chip_id)));
    }
    if let Some(cpuid_fam_id) = report.cpuid_fam_id {
        claims.push(claim("snp.cpuid.family_id", cpuid_fam_id.to_string()));
    }
    if let Some(cpuid_mod_id) = report.cpuid_mod_id {
        claims.push(claim("snp.cpuid.model_id", cpuid_mod_id.to_string()));
    }
    if let Some(cpuid_step) = report.cpuid_step {
        claims.push(claim("snp.cpuid.step", cpuid_step.to_string()));
    }
    claims
}

fn claim(name: impl Into<String>, value: impl Into<String>) -> TeeClaim {
    TeeClaim {
        name: name.into(),
        value: value.into(),
    }
}
