//! Trust primitives shared by PrimeRouter open-source clients and workers.
//!
//! This crate owns security behavior: Noise transport, SEV-SNP attestation
//! validation, TEE registry signing/verification, usage receipt
//! signing/verification, request id generation, and the security protocol DTOs
//! needed by those operations.

pub mod attestation;
pub mod cpa_trust;
pub mod crypto;
pub mod domain_allowlist;
mod encoding;
mod error;
mod id;
mod local_installation;
pub mod moderation_receipt;
mod protocol;
pub mod receipt;
pub mod signing;
pub mod tee_registry;

/// The attestation profile accepted by this production trust implementation.
pub const SUPPORTED_TEE_PROFILE: TeeProfile = TeeProfile::SevSnp;

pub use attestation::{
    ATTESTATION_CLOCK_SKEW_SECONDS, AttestationVerificationPolicy,
    AttestationVerifier, PartnerE2eeAttestationVerificationPolicy, SevSnpAttestationVerifier,
    partner_e2ee_challenge_nonce_b64,
    partner_e2ee_transcript_hash_b64, partner_e2ee_transcript_payload,
    sev_snp_attestation_document_from_evidence, sev_snp_attestation_report_data,
    sev_snp_evidence_json, sev_snp_partner_e2ee_attestation_document_from_evidence,
    sev_snp_partner_e2ee_report_data, validate_attestation_document,
    validate_attestation_document_with_verifier, validate_attestation_freshness,
    validate_historical_attestation_document, validate_historical_attestation_document_with_verifier,
    validate_partner_e2ee_attestation_document, validate_partner_e2ee_attestation_document_with_verifier,
    validate_partner_e2ee_transcript,
    verified_sev_snp_claims_from_evidence,
};
pub use encoding::{base64_url_no_pad_to_standard, standard_b64_to_url_no_pad};
pub use error::{TrustError, TrustErrorCode, TrustResult};
pub use id::{new_protocol_response_id, new_request_id};
pub use local_installation::{
    LocalInstallationArchitecture, LocalInstallationClientSurface, LocalInstallationFingerprint,
    LocalInstallationPlatform,
};
pub use cpa_trust::{
    cpa_attestation_signing_payload, sign_cpa_attestation, verify_cpa_attestation,
    verify_document_cpa_attestation,
};
pub use protocol::{
    ATTESTED_WORKER_USAGE_RECEIPT_SCHEMA, AttestationChallenge, AttestationDocument,
    CPA_ATTESTATION_SCHEMA, CpaAttestationPayload, CpaReleaseMetadata, CpaTrustMode,
    CpaTrustPolicy, CpaTrustState, EVIDENCE_FORMAT_AMD_SEV_SNP_REPORT, EvidenceFormat,
    PARTNER_E2EE_NOISE_PATTERN, PARTNER_E2EE_PROTOCOL_VERSION, PartnerAccountEgressSource,
    PartnerCredentialAuthMode, PartnerCredentialPayload, PartnerCredentialRefreshOwner,
    PartnerCredentialRefreshResultPayload, PartnerE2eeAttestationDocument, PartnerE2eeTranscript,
    PartnerProxyConfig, PartnerProxyFallbackMode, PartnerProxyProtocol,
    PartnerProxyResolutionError, ReceiptTransportFamily, ReceiptTransportKind,
    ReceiptTransportPolicyMode, ReceiptWebSocketOutcome, SYNTHETIC_USAGE_FORMAT,
    SealedAttestedWorkerPayload,
    SealedPartnerClientPayload, SignedCpaAttestation, SignedUsageReceipt, TEE_PROFILE_SEV_SNP,
    TEE_REGISTRY_SCHEMA, TeeClaim, TeeClaimPolicy, TeeProfile, TeeProfilePolicy, TeeRegistry,
    TeeTrustMode, TeeTrustProfileState, TrustReleaseHistoryKind, TrustReleaseStatus,
    Usage, UsageReceiptCompatibility, UsageReceiptLatencyMetrics, UsageReceiptObserved,
    UsageReceiptOutcome, UsageReceiptOutcomeStatus, UsageReceiptPayload, UsageReceiptThinking,
    UsageReceiptTransport, UsageReceiptUpstream, WireNoisePayload, WorkerTeeReleaseMetadata,
};
pub use receipt::{
    derive_usage_signing_public_key_b64, sign_connection_test_payload, sign_usage_receipt_payload,
    usage_receipt_signing_payload, verify_usage_receipt_json_signature,
    verify_usage_receipt_signature,
};
pub use tee_registry::{
    TEE_REGISTRY_PUBLIC_KEY_B64, derive_tee_registry_public_key_b64, sign_tee_registry,
    tee_registry_signing_payload, verify_tee_registry_signature,
    verify_tee_registry_signature_with_keys,
};

pub use moderation_receipt::{
    MODERATION_RECEIPT_SCHEMA, SignedModerationReceipt, sign_moderation_receipt,
    verify_moderation_receipt,
};
