use primerouter_error_contract::{ErrorContract, FailureRecord, RemoteErrorIdentity};
use std::error::Error;
use std::fmt::{self, Display};
use std::sync::Arc;

pub type TrustResult<T> = std::result::Result<T, TrustError>;

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, primerouter_error_contract::ApiStatus)]
pub enum TrustErrorCode {
    #[api_status(
        http = 502,
        biz = 340001,
        code = "TRUST_STANDARD_BASE64_DECODE_FAILED",
        message = "Standard Base64 Decode Failed"
    )]
    StandardBase64DecodeFailed = 340001,
    #[api_status(
        http = 502,
        biz = 340002,
        code = "TRUST_BASE64_URL_DECODE_FAILED",
        message = "Base64 Url Decode Failed"
    )]
    Base64UrlDecodeFailed = 340002,
    #[api_status(
        http = 502,
        biz = 340003,
        code = "TRUST_REQUIRED_BASE64_DECODE_FAILED",
        message = "Required Base64 Decode Failed"
    )]
    RequiredBase64DecodeFailed = 340003,
    #[api_status(
        http = 502,
        biz = 340004,
        code = "TRUST_REQUIRED_BASE64_VALUE_EMPTY",
        message = "Required Base64 Value Empty"
    )]
    RequiredBase64ValueEmpty = 340004,
    #[api_status(
        http = 502,
        biz = 340005,
        code = "TRUST_FIXED_BASE64_DECODE_FAILED",
        message = "Fixed Base64 Decode Failed"
    )]
    FixedBase64DecodeFailed = 340005,
    #[api_status(
        http = 502,
        biz = 340006,
        code = "TRUST_FIXED_BASE64_LENGTH_INVALID",
        message = "Fixed Base64 Length Invalid"
    )]
    FixedBase64LengthInvalid = 340006,
    #[api_status(
        http = 502,
        biz = 340007,
        code = "TRUST_FIXED_BASE64_URL_DECODE_FAILED",
        message = "Fixed Base64 Url Decode Failed"
    )]
    FixedBase64UrlDecodeFailed = 340007,
    #[api_status(
        http = 502,
        biz = 340008,
        code = "TRUST_FIXED_BASE64_URL_LENGTH_INVALID",
        message = "Fixed Base64 Url Length Invalid"
    )]
    FixedBase64UrlLengthInvalid = 340008,
    #[api_status(
        http = 502,
        biz = 340009,
        code = "TRUST_ED25519_PUBLIC_KEY_BASE64_DECODE_FAILED",
        message = "Ed25519 Public Key Base64 Decode Failed"
    )]
    Ed25519PublicKeyBase64DecodeFailed = 340009,
    #[api_status(
        http = 502,
        biz = 340010,
        code = "TRUST_ED25519_PUBLIC_KEY_LENGTH_INVALID",
        message = "Ed25519 Public Key Length Invalid"
    )]
    Ed25519PublicKeyLengthInvalid = 340010,
    #[api_status(
        http = 502,
        biz = 340011,
        code = "TRUST_ED25519_PUBLIC_KEY_PARSE_FAILED",
        message = "Ed25519 Public Key Parse Failed"
    )]
    Ed25519PublicKeyParseFailed = 340011,
    #[api_status(
        http = 502,
        biz = 340012,
        code = "TRUST_ED25519_SIGNATURE_BASE64_DECODE_FAILED",
        message = "Ed25519 Signature Base64 Decode Failed"
    )]
    Ed25519SignatureBase64DecodeFailed = 340012,
    #[api_status(
        http = 502,
        biz = 340013,
        code = "TRUST_ED25519_SIGNATURE_LENGTH_INVALID",
        message = "Ed25519 Signature Length Invalid"
    )]
    Ed25519SignatureLengthInvalid = 340013,
    #[api_status(
        http = 502,
        biz = 340014,
        code = "TRUST_ED25519_SIGNING_KEY_BASE64_DECODE_FAILED",
        message = "Ed25519 Signing Key Base64 Decode Failed"
    )]
    Ed25519SigningKeyBase64DecodeFailed = 340014,
    #[api_status(
        http = 502,
        biz = 340015,
        code = "TRUST_ED25519_SIGNING_KEY_LENGTH_INVALID",
        message = "Ed25519 Signing Key Length Invalid"
    )]
    Ed25519SigningKeyLengthInvalid = 340015,
    #[api_status(
        http = 502,
        biz = 340016,
        code = "TRUST_USAGE_RECEIPT_SIGNING_PAYLOAD_SERIALIZATION_FAILED",
        message = "Usage Receipt Signing Payload Serialization Failed"
    )]
    UsageReceiptSigningPayloadSerializationFailed = 340016,
    #[api_status(
        http = 502,
        biz = 340017,
        code = "TRUST_USAGE_RECEIPT_SIGNING_KEY_MISMATCH",
        message = "Usage Receipt Signing Key Mismatch"
    )]
    UsageReceiptSigningKeyMismatch = 340017,
    #[api_status(
        http = 502,
        biz = 340018,
        code = "TRUST_USAGE_RECEIPT_SIGNATURE_VERIFICATION_FAILED",
        message = "Usage Receipt Signature Verification Failed"
    )]
    UsageReceiptSignatureVerificationFailed = 340018,
    #[api_status(
        http = 502,
        biz = 340020,
        code = "TRUST_TEE_PROFILE_UNSUPPORTED",
        message = "Tee Profile Unsupported"
    )]
    TeeProfileUnsupported = 340020,
    #[api_status(
        http = 502,
        biz = 340021,
        code = "TRUST_EVIDENCE_FORMAT_UNSUPPORTED",
        message = "Evidence Format Unsupported"
    )]
    EvidenceFormatUnsupported = 340021,
    #[api_status(
        http = 502,
        biz = 340022,
        code = "TRUST_ATTESTATION_ISSUED_AT_MISSING",
        message = "Attestation Issued At Missing"
    )]
    AttestationIssuedAtMissing = 340022,
    #[api_status(
        http = 502,
        biz = 340023,
        code = "TRUST_ATTESTATION_ISSUED_AT_IN_FUTURE",
        message = "Attestation Issued At In Future"
    )]
    AttestationIssuedAtInFuture = 340023,
    #[api_status(
        http = 502,
        biz = 340024,
        code = "TRUST_ATTESTATION_STALE",
        message = "Attestation Stale"
    )]
    AttestationStale = 340024,
    #[api_status(
        http = 502,
        biz = 340025,
        code = "TRUST_ATTESTATION_NONCE_MISMATCH",
        message = "Attestation Nonce Mismatch"
    )]
    AttestationNonceMismatch = 340025,
    #[api_status(
        http = 502,
        biz = 340026,
        code = "TRUST_ATTESTATION_TEE_PROFILE_MISMATCH",
        message = "Attestation Tee Profile Mismatch"
    )]
    AttestationTeeProfileMismatch = 340026,
    #[api_status(
        http = 502,
        biz = 340027,
        code = "TRUST_ATTESTATION_EVIDENCE_FORMAT_MISMATCH",
        message = "Attestation Evidence Format Mismatch"
    )]
    AttestationEvidenceFormatMismatch = 340027,
    #[api_status(
        http = 502,
        biz = 340031,
        code = "TRUST_SEV_SNP_ATTESTATION_EVIDENCE_MISSING",
        message = "Sev Snp Attestation Evidence Missing"
    )]
    SevSnpAttestationEvidenceMissing = 340031,
    #[api_status(
        http = 502,
        biz = 340032,
        code = "TRUST_PARTNER_E2EE_TRANSCRIPT_SERIALIZATION_FAILED",
        message = "Partner E2ee Transcript Serialization Failed"
    )]
    PartnerE2eeTranscriptSerializationFailed = 340032,
    #[api_status(
        http = 502,
        biz = 340033,
        code = "TRUST_PARTNER_E2EE_ATTESTATION_NONCE_MISMATCH",
        message = "Partner E2ee Attestation Nonce Mismatch"
    )]
    PartnerE2eeAttestationNonceMismatch = 340033,
    #[api_status(
        http = 502,
        biz = 340034,
        code = "TRUST_PARTNER_E2EE_ATTESTATION_TEE_PROFILE_MISMATCH",
        message = "Partner E2ee Attestation Tee Profile Mismatch"
    )]
    PartnerE2eeAttestationTeeProfileMismatch = 340034,
    #[api_status(
        http = 502,
        biz = 340035,
        code = "TRUST_PARTNER_E2EE_ATTESTATION_EVIDENCE_FORMAT_MISMATCH",
        message = "Partner E2ee Attestation Evidence Format Mismatch"
    )]
    PartnerE2eeAttestationEvidenceFormatMismatch = 340035,
    #[api_status(
        http = 502,
        biz = 340036,
        code = "TRUST_PARTNER_E2EE_TRANSCRIPT_PROTOCOL_VERSION_UNSUPPORTED",
        message = "Partner E2ee Transcript Protocol Version Unsupported"
    )]
    PartnerE2eeTranscriptProtocolVersionUnsupported = 340036,
    #[api_status(
        http = 502,
        biz = 340037,
        code = "TRUST_PARTNER_E2EE_TRANSCRIPT_SESSION_ID_MISSING",
        message = "Partner E2ee Transcript Session Id Missing"
    )]
    PartnerE2eeTranscriptSessionIdMissing = 340037,
    #[api_status(
        http = 502,
        biz = 340038,
        code = "TRUST_PARTNER_E2EE_TRANSCRIPT_NOISE_PATTERN_UNSUPPORTED",
        message = "Partner E2ee Transcript Noise Pattern Unsupported"
    )]
    PartnerE2eeTranscriptNoisePatternUnsupported = 340038,
    #[api_status(
        http = 502,
        biz = 340049,
        code = "TRUST_SEV_SNP_PARTNER_E2EE_EVIDENCE_MISSING",
        message = "Sev Snp Partner E2ee Evidence Missing"
    )]
    SevSnpPartnerE2eeEvidenceMissing = 340049,
    #[api_status(
        http = 502,
        biz = 340075,
        code = "TRUST_TEE_REGISTRY_SIGNING_PAYLOAD_SERIALIZATION_FAILED",
        message = "Tee Registry Signing Payload Serialization Failed"
    )]
    TeeRegistrySigningPayloadSerializationFailed = 340075,
    #[api_status(
        http = 502,
        biz = 340076,
        code = "TRUST_TEE_REGISTRY_JSON_INVALID",
        message = "Tee Registry Json Invalid"
    )]
    TeeRegistryJsonInvalid = 340076,
    #[api_status(
        http = 502,
        biz = 340077,
        code = "TRUST_TEE_REGISTRY_SIGNATURE_MISSING",
        message = "Tee Registry Signature Missing"
    )]
    TeeRegistrySignatureMissing = 340077,
    #[api_status(
        http = 502,
        biz = 340078,
        code = "TRUST_TEE_REGISTRY_SIGNATURE_VERIFICATION_FAILED",
        message = "Tee Registry Signature Verification Failed"
    )]
    TeeRegistrySignatureVerificationFailed = 340078,
    #[api_status(
        http = 502,
        biz = 340079,
        code = "TRUST_TEE_REGISTRY_PUBLIC_KEYS_MISSING",
        message = "Tee Registry Public Keys Missing"
    )]
    TeeRegistryPublicKeysMissing = 340079,
    #[api_status(
        http = 502,
        biz = 340080,
        code = "TRUST_TEE_REGISTRY_SIGNATURE_NO_MATCHING_KEY",
        message = "Tee Registry Signature No Matching Key"
    )]
    TeeRegistrySignatureNoMatchingKey = 340080,
    #[api_status(
        http = 502,
        biz = 340081,
        code = "TRUST_TEE_REGISTRY_PROFILE_CLAIMS_MISSING",
        message = "Tee Registry Profile Claims Missing"
    )]
    TeeRegistryProfileClaimsMissing = 340081,
    #[api_status(
        http = 502,
        biz = 340082,
        code = "TRUST_ATTESTATION_CLAIMS_MISSING",
        message = "Attestation Claims Missing"
    )]
    AttestationClaimsMissing = 340082,
    #[api_status(
        http = 502,
        biz = 340083,
        code = "TRUST_ATTESTATION_REQUIRED_CLAIM_MISSING",
        message = "Attestation Required Claim Missing"
    )]
    AttestationRequiredClaimMissing = 340083,
    #[api_status(
        http = 502,
        biz = 340084,
        code = "TRUST_ATTESTATION_CLAIM_VALUE_MISMATCH",
        message = "Attestation Claim Value Mismatch"
    )]
    AttestationClaimValueMismatch = 340084,
    #[api_status(
        http = 502,
        biz = 340085,
        code = "TRUST_TEE_REGISTRY_PROFILE_MISSING",
        message = "Tee Registry Profile Missing"
    )]
    TeeRegistryProfileMissing = 340085,
    #[api_status(
        http = 502,
        biz = 340086,
        code = "TRUST_TEE_REGISTRY_WORKER_VERSION_REQUIRED",
        message = "Tee Registry Worker Version Required"
    )]
    TeeRegistryWorkerVersionRequired = 340086,
    #[api_status(
        http = 502,
        biz = 340087,
        code = "TRUST_TEE_REGISTRY_PROFILE_VERSION_MISSING",
        message = "Tee Registry Profile Version Missing"
    )]
    TeeRegistryProfileVersionMissing = 340087,
    #[api_status(
        http = 502,
        biz = 340088,
        code = "TRUST_TEE_REGISTRY_SCHEMA_UNSUPPORTED",
        message = "Tee Registry Schema Unsupported"
    )]
    TeeRegistrySchemaUnsupported = 340088,
    #[api_status(
        http = 502,
        biz = 340089,
        code = "TRUST_TEE_REGISTRY_VERSION_MISSING",
        message = "Tee Registry Version Missing"
    )]
    TeeRegistryVersionMissing = 340089,
    #[api_status(
        http = 502,
        biz = 340090,
        code = "TRUST_TEE_REGISTRY_PROFILES_MISSING",
        message = "Tee Registry Profiles Missing"
    )]
    TeeRegistryProfilesMissing = 340090,
    #[api_status(
        http = 502,
        biz = 340091,
        code = "TRUST_TEE_REGISTRY_PROFILE_WORKER_VERSION_MISSING",
        message = "Tee Registry Profile Worker Version Missing"
    )]
    TeeRegistryProfileWorkerVersionMissing = 340091,
    #[api_status(
        http = 502,
        biz = 340092,
        code = "TRUST_TEE_REGISTRY_PROFILE_DUPLICATED",
        message = "Tee Registry Profile Duplicated"
    )]
    TeeRegistryProfileDuplicated = 340092,
    #[api_status(
        http = 502,
        biz = 340093,
        code = "TRUST_TEE_REGISTRY_PROFILE_CLAIM_NAME_MISSING",
        message = "Tee Registry Profile Claim Name Missing"
    )]
    TeeRegistryProfileClaimNameMissing = 340093,
    #[api_status(
        http = 502,
        biz = 340094,
        code = "TRUST_TEE_REGISTRY_PROFILE_CLAIM_VALUE_MISSING",
        message = "Tee Registry Profile Claim Value Missing"
    )]
    TeeRegistryProfileClaimValueMissing = 340094,
    #[api_status(
        http = 502,
        biz = 340104,
        code = "TRUST_SEV_SNP_WORKER_REPORT_BINDING_SERIALIZATION_FAILED",
        message = "Sev Snp Worker Report Binding Serialization Failed"
    )]
    SevSnpWorkerReportBindingSerializationFailed = 340104,
    #[api_status(
        http = 502,
        biz = 340105,
        code = "TRUST_SEV_SNP_TRANSCRIPT_BINDING_SERIALIZATION_FAILED",
        message = "Sev Snp Transcript Binding Serialization Failed"
    )]
    SevSnpTranscriptBindingSerializationFailed = 340105,
    #[api_status(
        http = 502,
        biz = 340106,
        code = "TRUST_SEV_SNP_EVIDENCE_ENVELOPE_SERIALIZATION_FAILED",
        message = "Sev Snp Evidence Envelope Serialization Failed"
    )]
    SevSnpEvidenceEnvelopeSerializationFailed = 340106,
    #[api_status(
        http = 502,
        biz = 340107,
        code = "TRUST_SEV_SNP_ARK_CERTIFICATE_PARSE_FAILED",
        message = "Sev Snp Ark Certificate Parse Failed"
    )]
    SevSnpArkCertificateParseFailed = 340107,
    #[api_status(
        http = 502,
        biz = 340108,
        code = "TRUST_SEV_SNP_ASK_CERTIFICATE_PARSE_FAILED",
        message = "Sev Snp Ask Certificate Parse Failed"
    )]
    SevSnpAskCertificateParseFailed = 340108,
    #[api_status(
        http = 502,
        biz = 340109,
        code = "TRUST_SEV_SNP_VEK_CERTIFICATE_PARSE_FAILED",
        message = "Sev Snp Vek Certificate Parse Failed"
    )]
    SevSnpVekCertificateParseFailed = 340109,
    #[api_status(
        http = 502,
        biz = 340110,
        code = "TRUST_SEV_SNP_EVIDENCE_VERIFICATION_FAILED",
        message = "Sev Snp Evidence Verification Failed"
    )]
    SevSnpEvidenceVerificationFailed = 340110,
    #[api_status(
        http = 502,
        biz = 340111,
        code = "TRUST_SEV_SNP_EVIDENCE_ENVELOPE_JSON_INVALID",
        message = "Sev Snp Evidence Envelope Json Invalid"
    )]
    SevSnpEvidenceEnvelopeJsonInvalid = 340111,
    #[api_status(
        http = 502,
        biz = 340112,
        code = "TRUST_SEV_SNP_REPORT_PARSE_FAILED",
        message = "Sev Snp Report Parse Failed"
    )]
    SevSnpReportParseFailed = 340112,
    #[api_status(
        http = 502,
        biz = 340113,
        code = "TRUST_SEV_SNP_BUILTIN_ARK_LOAD_FAILED",
        message = "Sev Snp Builtin Ark Load Failed"
    )]
    SevSnpBuiltinArkLoadFailed = 340113,
    #[api_status(
        http = 502,
        biz = 340114,
        code = "TRUST_SEV_SNP_ARK_NOT_PINNED",
        message = "Sev Snp Ark Not Pinned"
    )]
    SevSnpArkNotPinned = 340114,
    #[api_status(
        http = 502,
        biz = 340115,
        code = "TRUST_SEV_SNP_REPORT_DATA_MISMATCH",
        message = "Sev Snp Report Data Mismatch"
    )]
    SevSnpReportDataMismatch = 340115,
    #[api_status(
        http = 502,
        biz = 340116,
        code = "TRUST_SEV_SNP_EVIDENCE_CLAIM_MISSING",
        message = "Sev Snp Evidence Claim Missing"
    )]
    SevSnpEvidenceClaimMissing = 340116,
    #[api_status(
        http = 502,
        biz = 340117,
        code = "TRUST_SEV_SNP_EVIDENCE_CLAIM_MISMATCH",
        message = "Sev Snp Evidence Claim Mismatch"
    )]
    SevSnpEvidenceClaimMismatch = 340117,
    #[api_status(
        http = 502,
        biz = 340118,
        code = "TRUST_WORKER_NOISE_KEYPAIR_GENERATION_FAILED",
        message = "Worker Noise Keypair Generation Failed"
    )]
    WorkerNoiseKeypairGenerationFailed = 340118,
    #[api_status(
        http = 502,
        biz = 340119,
        code = "TRUST_WORKER_NOISE_KEYPAIR_LENGTH_INVALID",
        message = "Worker Noise Keypair Length Invalid"
    )]
    WorkerNoiseKeypairLengthInvalid = 340119,
    #[api_status(
        http = 502,
        biz = 340120,
        code = "TRUST_WORKER_NOISE_PRIVATE_KEY_BASE64_DECODE_FAILED",
        message = "Worker Noise Private Key Base64 Decode Failed"
    )]
    WorkerNoisePrivateKeyBase64DecodeFailed = 340120,
    #[api_status(
        http = 502,
        biz = 340121,
        code = "TRUST_WORKER_NOISE_PUBLIC_KEY_BASE64_DECODE_FAILED",
        message = "Worker Noise Public Key Base64 Decode Failed"
    )]
    WorkerNoisePublicKeyBase64DecodeFailed = 340121,
    #[api_status(
        http = 502,
        biz = 340122,
        code = "TRUST_NOISE_HANDSHAKE_BASE64_DECODE_FAILED",
        message = "Noise Handshake Base64 Decode Failed"
    )]
    NoiseHandshakeBase64DecodeFailed = 340122,
    #[api_status(
        http = 502,
        biz = 340123,
        code = "TRUST_NOISE_RESPONSE_HANDSHAKE_BASE64_DECODE_FAILED",
        message = "Noise Response Handshake Base64 Decode Failed"
    )]
    NoiseResponseHandshakeBase64DecodeFailed = 340123,
    #[api_status(
        http = 502,
        biz = 340124,
        code = "TRUST_NOISE_RESPONDER_BUILD_FAILED",
        message = "Noise Responder Build Failed"
    )]
    NoiseResponderBuildFailed = 340124,
    #[api_status(
        http = 502,
        biz = 340125,
        code = "TRUST_NOISE_RESPONDER_HANDSHAKE_READ_FAILED",
        message = "Noise Responder Handshake Read Failed"
    )]
    NoiseResponderHandshakeReadFailed = 340125,
    #[api_status(
        http = 502,
        biz = 340126,
        code = "TRUST_NOISE_HANDSHAKE_PAYLOAD_UNEXPECTED",
        message = "Noise Handshake Payload Unexpected"
    )]
    NoiseHandshakePayloadUnexpected = 340126,
    #[api_status(
        http = 502,
        biz = 340127,
        code = "TRUST_NOISE_RESPONDER_HANDSHAKE_WRITE_FAILED",
        message = "Noise Responder Handshake Write Failed"
    )]
    NoiseResponderHandshakeWriteFailed = 340127,
    #[api_status(
        http = 502,
        biz = 340128,
        code = "TRUST_NOISE_RESPONDER_TRANSPORT_MODE_FAILED",
        message = "Noise Responder Transport Mode Failed"
    )]
    NoiseResponderTransportModeFailed = 340128,
    #[api_status(
        http = 502,
        biz = 340129,
        code = "TRUST_NOISE_INITIATOR_RESPONSE_HANDSHAKE_READ_FAILED",
        message = "Noise Initiator Response Handshake Read Failed"
    )]
    NoiseInitiatorResponseHandshakeReadFailed = 340129,
    #[api_status(
        http = 502,
        biz = 340130,
        code = "TRUST_NOISE_INITIATOR_TRANSPORT_MODE_FAILED",
        message = "Noise Initiator Transport Mode Failed"
    )]
    NoiseInitiatorTransportModeFailed = 340130,
    #[api_status(
        http = 502,
        biz = 340131,
        code = "TRUST_ENCRYPTED_JSON_SERIALIZATION_FAILED",
        message = "Encrypted Json Serialization Failed"
    )]
    EncryptedJsonSerializationFailed = 340131,
    #[api_status(
        http = 502,
        biz = 340132,
        code = "TRUST_ENCRYPTED_JSON_INVALID",
        message = "Encrypted Json Invalid"
    )]
    EncryptedJsonInvalid = 340132,
    #[api_status(
        http = 502,
        biz = 340133,
        code = "TRUST_NOISE_PATTERN_INVALID",
        message = "Noise Pattern Invalid"
    )]
    NoisePatternInvalid = 340133,
    #[api_status(
        http = 502,
        biz = 340134,
        code = "TRUST_WORKER_NOISE_PUBLIC_KEY_LENGTH_INVALID",
        message = "Worker Noise Public Key Length Invalid"
    )]
    WorkerNoisePublicKeyLengthInvalid = 340134,
    #[api_status(
        http = 502,
        biz = 340135,
        code = "TRUST_NOISE_INITIATOR_BUILD_FAILED",
        message = "Noise Initiator Build Failed"
    )]
    NoiseInitiatorBuildFailed = 340135,
    #[api_status(
        http = 502,
        biz = 340136,
        code = "TRUST_SEALED_WORKER_JSON_SERIALIZATION_FAILED",
        message = "Sealed Worker Json Serialization Failed"
    )]
    SealedWorkerJsonSerializationFailed = 340136,
    #[api_status(
        http = 502,
        biz = 340137,
        code = "TRUST_SEALED_WORKER_JSON_INVALID",
        message = "Sealed Worker Json Invalid"
    )]
    SealedWorkerJsonInvalid = 340137,
    #[api_status(
        http = 502,
        biz = 340138,
        code = "TRUST_SEALED_WORKER_PUBLIC_KEY_BASE64_DECODE_FAILED",
        message = "Sealed Worker Public Key Base64 Decode Failed"
    )]
    SealedWorkerPublicKeyBase64DecodeFailed = 340138,
    #[api_status(
        http = 502,
        biz = 340139,
        code = "TRUST_SEALED_EPHEMERAL_PUBLIC_KEY_BASE64_DECODE_FAILED",
        message = "Sealed Ephemeral Public Key Base64 Decode Failed"
    )]
    SealedEphemeralPublicKeyBase64DecodeFailed = 340139,
    #[api_status(
        http = 502,
        biz = 340140,
        code = "TRUST_SEALED_NONCE_BASE64_DECODE_FAILED",
        message = "Sealed Nonce Base64 Decode Failed"
    )]
    SealedNonceBase64DecodeFailed = 340140,
    #[api_status(
        http = 502,
        biz = 340141,
        code = "TRUST_SEALED_CIPHERTEXT_BASE64_DECODE_FAILED",
        message = "Sealed Ciphertext Base64 Decode Failed"
    )]
    SealedCiphertextBase64DecodeFailed = 340141,
    #[api_status(
        http = 502,
        biz = 340142,
        code = "TRUST_SEALED_TAG_BASE64_DECODE_FAILED",
        message = "Sealed Tag Base64 Decode Failed"
    )]
    SealedTagBase64DecodeFailed = 340142,
    #[api_status(
        http = 502,
        biz = 340143,
        code = "TRUST_SEALED_WORKER_PUBLIC_KEY_LENGTH_INVALID",
        message = "Sealed Worker Public Key Length Invalid"
    )]
    SealedWorkerPublicKeyLengthInvalid = 340143,
    #[api_status(
        http = 502,
        biz = 340144,
        code = "TRUST_SEALED_WORKER_PRIVATE_KEY_LENGTH_INVALID",
        message = "Sealed Worker Private Key Length Invalid"
    )]
    SealedWorkerPrivateKeyLengthInvalid = 340144,
    #[api_status(
        http = 502,
        biz = 340145,
        code = "TRUST_SEALED_EPHEMERAL_PUBLIC_KEY_LENGTH_INVALID",
        message = "Sealed Ephemeral Public Key Length Invalid"
    )]
    SealedEphemeralPublicKeyLengthInvalid = 340145,
    #[api_status(
        http = 502,
        biz = 340146,
        code = "TRUST_SEALED_RECIPIENT_PUBLIC_KEY_PARSE_FAILED",
        message = "Sealed Recipient Public Key Parse Failed"
    )]
    SealedRecipientPublicKeyParseFailed = 340146,
    #[api_status(
        http = 502,
        biz = 340147,
        code = "TRUST_SEALED_EPHEMERAL_KEY_GENERATION_FAILED",
        message = "Sealed Ephemeral Key Generation Failed"
    )]
    SealedEphemeralKeyGenerationFailed = 340147,
    #[api_status(
        http = 502,
        biz = 340148,
        code = "TRUST_SEALED_EPHEMERAL_PUBLIC_KEY_EXPORT_FAILED",
        message = "Sealed Ephemeral Public Key Export Failed"
    )]
    SealedEphemeralPublicKeyExportFailed = 340148,
    #[api_status(
        http = 502,
        biz = 340149,
        code = "TRUST_SEALED_KEY_AGREEMENT_INITIALIZATION_FAILED",
        message = "Sealed Key Agreement Initialization Failed"
    )]
    SealedKeyAgreementInitializationFailed = 340149,
    #[api_status(
        http = 502,
        biz = 340150,
        code = "TRUST_SEALED_RECIPIENT_PUBLIC_KEY_SET_FAILED",
        message = "Sealed Recipient Public Key Set Failed"
    )]
    SealedRecipientPublicKeySetFailed = 340150,
    #[api_status(
        http = 502,
        biz = 340151,
        code = "TRUST_SEALED_SHARED_SECRET_DERIVATION_FAILED",
        message = "Sealed Shared Secret Derivation Failed"
    )]
    SealedSharedSecretDerivationFailed = 340151,
    #[api_status(
        http = 502,
        biz = 340152,
        code = "TRUST_SEALED_NONCE_GENERATION_FAILED",
        message = "Sealed Nonce Generation Failed"
    )]
    SealedNonceGenerationFailed = 340152,
    #[api_status(
        http = 502,
        biz = 340153,
        code = "TRUST_SEALED_PAYLOAD_ENCRYPTION_FAILED",
        message = "Sealed Payload Encryption Failed"
    )]
    SealedPayloadEncryptionFailed = 340153,
    #[api_status(
        http = 502,
        biz = 340154,
        code = "TRUST_SEALED_PAYLOAD_VERSION_UNSUPPORTED",
        message = "Sealed Payload Version Unsupported"
    )]
    SealedPayloadVersionUnsupported = 340154,
    #[api_status(
        http = 502,
        biz = 340155,
        code = "TRUST_SEALED_PAYLOAD_ALGORITHM_UNSUPPORTED",
        message = "Sealed Payload Algorithm Unsupported"
    )]
    SealedPayloadAlgorithmUnsupported = 340155,
    #[api_status(
        http = 502,
        biz = 340156,
        code = "TRUST_SEALED_NONCE_LENGTH_INVALID",
        message = "Sealed Nonce Length Invalid"
    )]
    SealedNonceLengthInvalid = 340156,
    #[api_status(
        http = 502,
        biz = 340157,
        code = "TRUST_SEALED_TAG_LENGTH_INVALID",
        message = "Sealed Tag Length Invalid"
    )]
    SealedTagLengthInvalid = 340157,
    #[api_status(
        http = 502,
        biz = 340158,
        code = "TRUST_SEALED_WORKER_PRIVATE_KEY_PARSE_FAILED",
        message = "Sealed Worker Private Key Parse Failed"
    )]
    SealedWorkerPrivateKeyParseFailed = 340158,
    #[api_status(
        http = 502,
        biz = 340159,
        code = "TRUST_SEALED_EPHEMERAL_PUBLIC_KEY_PARSE_FAILED",
        message = "Sealed Ephemeral Public Key Parse Failed"
    )]
    SealedEphemeralPublicKeyParseFailed = 340159,
    #[api_status(
        http = 502,
        biz = 340160,
        code = "TRUST_SEALED_OPENER_INITIALIZATION_FAILED",
        message = "Sealed Opener Initialization Failed"
    )]
    SealedOpenerInitializationFailed = 340160,
    #[api_status(
        http = 502,
        biz = 340161,
        code = "TRUST_SEALED_SENDER_PUBLIC_KEY_SET_FAILED",
        message = "Sealed Sender Public Key Set Failed"
    )]
    SealedSenderPublicKeySetFailed = 340161,
    #[api_status(
        http = 502,
        biz = 340162,
        code = "TRUST_SEALED_OPEN_SHARED_SECRET_DERIVATION_FAILED",
        message = "Sealed Open Shared Secret Derivation Failed"
    )]
    SealedOpenSharedSecretDerivationFailed = 340162,
    #[api_status(
        http = 502,
        biz = 340163,
        code = "TRUST_SEALED_PAYLOAD_DECRYPTION_FAILED",
        message = "Sealed Payload Decryption Failed"
    )]
    SealedPayloadDecryptionFailed = 340163,
    #[api_status(
        http = 502,
        biz = 340164,
        code = "TRUST_NOISE_MESSAGE_WRITE_FAILED",
        message = "Noise Message Write Failed"
    )]
    NoiseMessageWriteFailed = 340164,
    #[api_status(
        http = 502,
        biz = 340165,
        code = "TRUST_NOISE_PLAINTEXT_TOO_LARGE",
        message = "Noise Plaintext Too Large"
    )]
    NoisePlaintextTooLarge = 340165,
    #[api_status(
        http = 502,
        biz = 340166,
        code = "TRUST_NOISE_MESSAGE_READ_FAILED",
        message = "Noise Message Read Failed"
    )]
    NoiseMessageReadFailed = 340166,
    #[api_status(
        http = 502,
        biz = 340187,
        code = "TRUST_ATTESTATION_NONCE_BASE64_DECODE_FAILED",
        message = "Attestation Nonce Base64 Decode Failed"
    )]
    AttestationNonceBase64DecodeFailed = 340187,
    #[api_status(
        http = 502,
        biz = 340190,
        code = "TRUST_ATTESTATION_WORKER_PUBLIC_KEY_BASE64_DECODE_FAILED",
        message = "Attestation Worker Public Key Base64 Decode Failed"
    )]
    AttestationWorkerPublicKeyBase64DecodeFailed = 340190,
    #[api_status(
        http = 502,
        biz = 340201,
        code = "TRUST_ATTESTATION_EVIDENCE_REJECTED",
        message = "Attestation Evidence Rejected"
    )]
    AttestationEvidenceRejected = 340201,
    #[api_status(
        http = 502,
        biz = 340203,
        code = "TRUST_NOISE_FRAME_INVALID",
        message = "Noise Frame Invalid"
    )]
    NoiseFrameInvalid = 340203,
    #[api_status(
        http = 502,
        biz = 340204,
        code = "TRUST_NOISE_FRAME_COMPRESSION_FAILED",
        message = "Noise Frame Compression Failed"
    )]
    NoiseFrameCompressionFailed = 340204,
    #[api_status(
        http = 502,
        biz = 340205,
        code = "TRUST_NOISE_FRAME_DECOMPRESSION_FAILED",
        message = "Noise Frame Decompression Failed"
    )]
    NoiseFrameDecompressionFailed = 340205,
    #[api_status(
        http = 502,
        biz = 340206,
        code = "TRUST_CPA_ATTESTATION_SCHEMA_UNSUPPORTED",
        message = "CPA Attestation Schema Unsupported"
    )]
    CpaAttestationSchemaUnsupported = 340206,
    #[api_status(
        http = 502,
        biz = 340207,
        code = "TRUST_CPA_ATTESTATION_NONCE_MISMATCH",
        message = "CPA Attestation Nonce Mismatch"
    )]
    CpaAttestationNonceMismatch = 340207,
    #[api_status(
        http = 502,
        biz = 340208,
        code = "TRUST_CPA_ATTESTATION_SIGNING_KEY_MISMATCH",
        message = "CPA Attestation Signing Key Mismatch"
    )]
    CpaAttestationSigningKeyMismatch = 340208,
    #[api_status(
        http = 502,
        biz = 340209,
        code = "TRUST_CPA_ATTESTATION_SIGNATURE_VERIFICATION_FAILED",
        message = "CPA Attestation Signature Verification Failed"
    )]
    CpaAttestationSignatureVerificationFailed = 340209,
    #[api_status(
        http = 502,
        biz = 340210,
        code = "TRUST_CPA_ATTESTATION_PAYLOAD_SERIALIZATION_FAILED",
        message = "CPA Attestation Payload Serialization Failed"
    )]
    CpaAttestationPayloadSerializationFailed = 340210,
    #[api_status(
        http = 502,
        biz = 340211,
        code = "TRUST_CPA_ATTESTATION_METADATA_MISSING",
        message = "CPA Attestation Metadata Missing"
    )]
    CpaAttestationMetadataMissing = 340211,
    #[api_status(
        http = 403,
        biz = 340212,
        code = "TRUST_CPA_TRUST_POLICY_DENIED",
        message = "CPA Trust Policy Denied"
    )]
    CpaTrustPolicyDenied = 340212,
}
impl TrustErrorCode {
    pub const fn as_str(self) -> &'static str {
        self.descriptor_value().error_code
    }
    pub const fn biz_code(self) -> i32 {
        self as i32
    }
}

#[derive(Debug, Clone)]
pub struct TrustError {
    code: TrustErrorCode,
    detail: String,
    source: Option<Arc<dyn Error + Send + Sync>>,
    cause: Option<Box<FailureRecord>>,
}

impl TrustError {
    pub fn new(code: TrustErrorCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
            source: None,
            cause: None,
        }
    }

    pub fn code(&self) -> TrustErrorCode {
        self.code
    }
}

impl Display for TrustError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code.as_str(), self.detail)
    }
}

impl Error for TrustError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn Error + 'static))
    }
}
impl TrustError {
    pub fn with_source(mut self, source: impl Error + Send + Sync + 'static) -> Self {
        self.source = Some(Arc::new(source));
        self
    }
    pub fn with_cause(
        mut self,
        source: impl Error + ErrorContract + Send + Sync + 'static,
    ) -> Self {
        self.cause = Some(Box::new(source.failure_record()));
        self.with_source(source)
    }
}
impl ErrorContract for TrustError {
    fn identity(&self) -> RemoteErrorIdentity {
        self.code.descriptor_value().identity()
    }
    fn failure_record(&self) -> FailureRecord {
        let mut record = FailureRecord::new(self.identity());
        if let Some(cause) = &self.cause {
            record.causes.push((**cause).clone());
        }
        record
    }
}
