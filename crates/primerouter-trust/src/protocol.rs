use serde::de::Error as DeError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zeroize::Zeroize;

use crate::error::{TrustError, TrustErrorCode, TrustResult};

pub const PARTNER_E2EE_PROTOCOL_VERSION: u32 = 1;
pub const PARTNER_E2EE_NOISE_PATTERN: &str = "Noise_NK_25519_ChaChaPoly_SHA256";
pub const TEE_REGISTRY_SCHEMA: &str = "primerouter.tee_registry.v1";
pub const TEE_PROFILE_SEV_SNP: &str = "sev_snp";
pub const EVIDENCE_FORMAT_AMD_SEV_SNP_REPORT: &str = "amd_sev_snp_report";
pub const ATTESTED_WORKER_USAGE_RECEIPT_SCHEMA: &str =
    "primerouter.attested_worker_usage_receipt.v1";
pub const CPA_ATTESTATION_SCHEMA: &str = "primerouter.cpa_attestation.v1";
pub const SYNTHETIC_USAGE_FORMAT: &str = "primerouter.synthetic.usage.v1";

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AttestationChallenge {
    pub nonce_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CpaAttestationPayload {
    pub schema: String,
    pub nonce_b64: String,
    pub usage_signing_public_key_b64: String,
    pub cpa_binary_sha256: String,
    pub cpa_git_commit: String,
    pub cpa_version: String,
    pub issued_at_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SignedCpaAttestation {
    pub payload: CpaAttestationPayload,
    pub signature_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AttestationDocument {
    pub tee_profile: TeeProfile,
    pub evidence_format: EvidenceFormat,
    pub nonce_b64: String,
    pub attested_worker_public_key_b64: String,
    pub usage_signing_public_key_b64: String,
    pub issued_at_unix: u64,
    #[serde(default)]
    pub claims: Vec<TeeClaim>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_b64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpa_attestation: Option<SignedCpaAttestation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PartnerE2eeTranscript {
    pub protocol_version: u32,
    pub challenge: String,
    pub session_id: String,
    pub noise_pattern: String,
    pub attested_noise_public_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PartnerE2eeAttestationDocument {
    pub tee_profile: TeeProfile,
    pub evidence_format: EvidenceFormat,
    pub nonce_b64: String,
    pub issued_at_unix: u64,
    #[serde(default)]
    pub claims: Vec<TeeClaim>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_b64: Option<String>,
}

fn is_valid_wire_name(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_')
}

#[derive(Debug, Clone, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub enum TeeProfile {
    SevSnp,
    Custom(String),
}

impl TeeProfile {
    pub fn as_wire_name(&self) -> &str {
        match self {
            TeeProfile::SevSnp => TEE_PROFILE_SEV_SNP,
            TeeProfile::Custom(value) => value.as_str(),
        }
    }

    pub fn from_wire_name(value: &str) -> TrustResult<Self> {
        match value {
            TEE_PROFILE_SEV_SNP => Ok(TeeProfile::SevSnp),
            other if is_valid_wire_name(other) => Ok(TeeProfile::Custom(other.to_owned())),
            _ => Err(TrustError::new(
                TrustErrorCode::TeeProfileUnsupported,
                format!("unsupported TEE profile {value}"),
            )),
        }
    }
}

impl Serialize for TeeProfile {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_wire_name())
    }
}

impl<'de> Deserialize<'de> for TeeProfile {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::from_wire_name(&value).map_err(DeError::custom)
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub enum EvidenceFormat {
    AmdSevSnpReport,
    Custom(String),
}

impl EvidenceFormat {
    pub fn as_wire_name(&self) -> &str {
        match self {
            EvidenceFormat::AmdSevSnpReport => EVIDENCE_FORMAT_AMD_SEV_SNP_REPORT,
            EvidenceFormat::Custom(value) => value.as_str(),
        }
    }

    pub fn from_wire_name(value: &str) -> TrustResult<Self> {
        match value {
            EVIDENCE_FORMAT_AMD_SEV_SNP_REPORT => Ok(EvidenceFormat::AmdSevSnpReport),
            other if is_valid_wire_name(other) => Ok(EvidenceFormat::Custom(other.to_owned())),
            _ => Err(TrustError::new(
                TrustErrorCode::EvidenceFormatUnsupported,
                format!("unsupported evidence format {value}"),
            )),
        }
    }
}

impl Serialize for EvidenceFormat {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_wire_name())
    }
}

impl<'de> Deserialize<'de> for EvidenceFormat {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::from_wire_name(&value).map_err(DeError::custom)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TeeRegistry {
    pub schema: String,
    pub version: String,
    #[serde(default)]
    pub profiles: Vec<TeeProfilePolicy>,
    #[serde(default)]
    pub signature_b64: String,
}

impl TeeRegistry {
    pub fn attested_worker_profile(
        &self,
        tee_profile: &TeeProfile,
        attested_worker_version: &str,
    ) -> Option<&TeeProfilePolicy> {
        let attested_worker_version = attested_worker_version.trim();
        self.profiles.iter().find(|profile| {
            &profile.tee_profile == tee_profile
                && profile.attested_worker_version == attested_worker_version
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TeeProfilePolicy {
    pub tee_profile: TeeProfile,
    pub evidence_format: EvidenceFormat,
    pub attested_worker_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_commit: Option<String>,
    #[serde(default)]
    pub claims: Vec<TeeClaimPolicy>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkerTeeReleaseMetadata {
    pub release_id: String,
    pub release_version: String,
    pub release_sequence: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_commit: Option<String>,
    pub bundle_sha256: String,
    pub registry_sha256: String,
    pub status: String,
    pub issued_at_unix_millis: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at_unix_millis: Option<u64>,
}

impl WorkerTeeReleaseMetadata {
    pub fn parsed_status(&self) -> Option<TrustReleaseStatus> {
        TrustReleaseStatus::from_wire_name(&self.status)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CpaReleaseMetadata {
    pub release_id: String,
    pub version: String,
    pub git_commit: String,
    pub binary_sha256: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activated_at_unix_millis: Option<u64>,
    pub created_at_unix_millis: u64,
}

impl CpaReleaseMetadata {
    pub fn parsed_status(&self) -> Option<TrustReleaseStatus> {
        TrustReleaseStatus::from_wire_name(&self.status)
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum TeeTrustMode {
    #[default]
    TrustRegistryAll,
    ManualAllowlist,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum TeeTrustProfileState {
    Trusted,
    Blocked,
    Untrusted,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum TrustReleaseHistoryKind {
    #[default]
    All,
    Tee,
    Cpa,
}

impl TrustReleaseHistoryKind {
    pub const fn as_wire_name(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Tee => "tee",
            Self::Cpa => "cpa",
        }
    }

    pub fn from_wire_name(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "all" => Some(Self::All),
            "tee" => Some(Self::Tee),
            "cpa" => Some(Self::Cpa),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrustReleaseStatus {
    WaitingForWorker,
    ReadyToMigrate,
    Syncing,
    Switching,
    Uploaded,
    Active,
    Draining,
    Retired,
}

impl TrustReleaseStatus {
    pub const fn as_wire_name(self) -> &'static str {
        match self {
            Self::WaitingForWorker => "WAITING_FOR_WORKER",
            Self::ReadyToMigrate => "READY_TO_MIGRATE",
            Self::Syncing => "SYNCING",
            Self::Switching => "SWITCHING",
            Self::Uploaded => "UPLOADED",
            Self::Active => "ACTIVE",
            Self::Draining => "DRAINING",
            Self::Retired => "RETIRED",
        }
    }

    pub fn from_wire_name(value: &str) -> Option<Self> {
        match value.trim().to_ascii_uppercase().as_str() {
            "WAITING_FOR_WORKER" => Some(Self::WaitingForWorker),
            "READY_TO_MIGRATE" => Some(Self::ReadyToMigrate),
            "SYNCING" => Some(Self::Syncing),
            "SWITCHING" => Some(Self::Switching),
            "UPLOADED" => Some(Self::Uploaded),
            "ACTIVE" => Some(Self::Active),
            "DRAINING" => Some(Self::Draining),
            "RETIRED" => Some(Self::Retired),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum CpaTrustMode {
    #[default]
    TrustRegistryAll,
    ManualAllowlist,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CpaTrustPolicy {
    #[serde(default)]
    pub mode: CpaTrustMode,
    #[serde(default)]
    pub trusted_cpa_sha256s: Vec<String>,
    #[serde(default)]
    pub blocked_cpa_sha256s: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum CpaTrustState {
    Trusted,
    Blocked,
    Untrusted,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
pub struct TeeClaimPolicy {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TeeClaim {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SignedUsageReceipt {
    pub payload: UsageReceiptPayload,
    pub signature_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SealedAttestedWorkerPayload {
    pub version: u32,
    pub algorithm: String,
    pub ephemeral_public_key_b64: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
    pub tag_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageReceiptPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compatibility: Option<UsageReceiptCompatibility>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<UsageReceiptUpstream>,
    pub schema: String,
    pub request_id: String,
    pub observed: UsageReceiptObserved,
    pub usage_format: String,
    pub executed_operation: String,
    pub raw_usage_json: Usage,
    pub outcome: UsageReceiptOutcome,
    pub runtime_policy_revision: u64,
    pub runtime_policy_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency: Option<UsageReceiptLatencyMetrics>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<UsageReceiptTransport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpa_binary_sha256: Option<String>,
    pub usage_signing_public_key_b64: String,
    pub issued_at_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageReceiptCompatibility {
    pub abi_version: u32,
    pub wasm_sha256: String,
    pub bundle_set_id: String,
    pub fingerprint_payload_sha256: String,
}

/// Thinking selectors observed in the final outgoing JSON. An empty object means
/// the request omitted these selectors; absence means they were not recorded.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageReceiptThinking {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_tokens: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageReceiptUpstream {
    pub url: String,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_service_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_speed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_service_tier_observed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<UsageReceiptThinking>,
    pub response_received: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_config_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_domains: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageReceiptOutcome {
    pub status: UsageReceiptOutcomeStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biz_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_code: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_status_code: Option<u16>,
    pub error_event_emitted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_event: Option<String>,
}

impl UsageReceiptOutcome {
    pub fn completed(terminal_event: impl Into<String>) -> Self {
        Self {
            status: UsageReceiptOutcomeStatus::Completed,
            error_code: None,
            biz_code: None,
            http_code: None,
            message: None,
            diagnostic: None,
            upstream_error_code: None,
            upstream_status_code: None,
            error_event_emitted: false,
            terminal_event: Some(terminal_event.into()),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageReceiptOutcomeStatus {
    Completed,
    Failed,
    Incomplete,
    Cancelled,
}

impl UsageReceiptOutcomeStatus {
    pub const fn as_wire_name(self) -> &'static str {
        match self {
            Self::Completed => "COMPLETED",
            Self::Failed => "FAILED",
            Self::Incomplete => "INCOMPLETE",
            Self::Cancelled => "CANCELLED",
        }
    }

    pub fn from_wire_name(value: &str) -> Option<Self> {
        match value.trim().to_ascii_uppercase().as_str() {
            "COMPLETED" => Some(Self::Completed),
            "FAILED" => Some(Self::Failed),
            "INCOMPLETE" => Some(Self::Incomplete),
            "CANCELLED" | "CANCELED" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageReceiptObserved {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_policy_sha256: Option<String>,
    pub provider_code: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_response_model: Option<String>,
    pub channel_code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort_adjustment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_fingerprint_platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_operating_system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd_extraction_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_mapping_status: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptTransportFamily {
    OpenAiResponses,
    CodexResponses,
    AntigravityHttp,
    ApiKeyHttp,
    ClaudeHttp,
    CpaHttp,
    CodexHttp,
    OpenAiHttp,
}

impl ReceiptTransportFamily {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenAiResponses => "openai_responses",
            Self::CodexResponses => "codex_responses",
            Self::AntigravityHttp => "antigravity_http",
            Self::ApiKeyHttp => "api_key_http",
            Self::ClaudeHttp => "claude_http",
            Self::CpaHttp => "cpa_http",
            Self::CodexHttp => "codex_http",
            Self::OpenAiHttp => "openai_http",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "openai_responses" => Some(Self::OpenAiResponses),
            "codex_responses" => Some(Self::CodexResponses),
            "antigravity_http" => Some(Self::AntigravityHttp),
            "api_key_http" => Some(Self::ApiKeyHttp),
            "claude_http" => Some(Self::ClaudeHttp),
            "cpa_http" => Some(Self::CpaHttp),
            "codex_http" => Some(Self::CodexHttp),
            "openai_http" => Some(Self::OpenAiHttp),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptTransportPolicyMode {
    HttpOnly,
    WsThenHttp,
    AutoSessionRoute,
}

impl ReceiptTransportPolicyMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HttpOnly => "http_only",
            Self::WsThenHttp => "ws_then_http",
            Self::AutoSessionRoute => "auto_session_route",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "http_only" => Some(Self::HttpOnly),
            "ws_then_http" => Some(Self::WsThenHttp),
            "auto_session_route" => Some(Self::AutoSessionRoute),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptTransportKind {
    Http,
    Websocket,
    None,
}

impl ReceiptTransportKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Websocket => "websocket",
            Self::None => "none",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "http" => Some(Self::Http),
            "websocket" => Some(Self::Websocket),
            "none" => Some(Self::None),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptWebSocketOutcome {
    Success,
    Fallback,
    Failure,
    Skipped,
}

impl ReceiptWebSocketOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Fallback => "fallback",
            Self::Failure => "failure",
            Self::Skipped => "skipped",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "success" => Some(Self::Success),
            "fallback" => Some(Self::Fallback),
            "failure" => Some(Self::Failure),
            "skipped" => Some(Self::Skipped),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageReceiptTransport {
    pub family: String,
    pub policy_mode: String,
    pub attempted: String,
    pub final_transport: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub websocket_outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub websocket_failure_reason: Option<String>,
}

impl UsageReceiptTransport {
    pub fn new(
        family: ReceiptTransportFamily,
        policy_mode: ReceiptTransportPolicyMode,
        attempted: ReceiptTransportKind,
        final_transport: Option<ReceiptTransportKind>,
        websocket_outcome: Option<ReceiptWebSocketOutcome>,
        websocket_failure_reason: Option<String>,
    ) -> Self {
        Self {
            family: family.as_str().to_string(),
            policy_mode: policy_mode.as_str().to_string(),
            attempted: attempted.as_str().to_string(),
            final_transport: final_transport
                .map(|kind| kind.as_str().to_string())
                .unwrap_or_default(),
            http_version: None,
            response_content_type: None,
            websocket_outcome: websocket_outcome.map(|outcome| outcome.as_str().to_string()),
            websocket_failure_reason,
        }
    }

    pub fn http_only(family: ReceiptTransportFamily) -> Self {
        Self::new(
            family,
            ReceiptTransportPolicyMode::HttpOnly,
            ReceiptTransportKind::Http,
            Some(ReceiptTransportKind::Http),
            Some(ReceiptWebSocketOutcome::Skipped),
            None,
        )
    }

    pub fn with_http_metadata(
        mut self,
        http_version: Option<String>,
        response_content_type: Option<String>,
    ) -> Self {
        self.http_version = http_version;
        self.response_content_type = response_content_type;
        self
    }

    pub fn family_kind(&self) -> Option<ReceiptTransportFamily> {
        ReceiptTransportFamily::parse(&self.family)
    }

    pub fn policy_mode_kind(&self) -> Option<ReceiptTransportPolicyMode> {
        ReceiptTransportPolicyMode::parse(&self.policy_mode)
    }

    pub fn attempted_kind(&self) -> Option<ReceiptTransportKind> {
        ReceiptTransportKind::parse(&self.attempted)
    }

    pub fn final_transport_kind(&self) -> Option<ReceiptTransportKind> {
        ReceiptTransportKind::parse(&self.final_transport)
    }

    pub fn websocket_outcome_kind(&self) -> Option<ReceiptWebSocketOutcome> {
        self.websocket_outcome
            .as_deref()
            .and_then(ReceiptWebSocketOutcome::parse)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageReceiptLatencyMetrics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_connect_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_connect_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partner_tunnel_rtt_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_measured_at_unix_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partner_connection_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partner_generation: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attested_worker_pre_upstream_latency_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attested_worker_upstream_headers_latency_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attested_worker_upstream_first_chunk_latency_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attested_worker_first_emit_chunk_latency_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partner_pipe_connect_latency_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partner_tls_http_response_latency_millis: Option<u64>,
}

impl UsageReceiptLatencyMetrics {
    pub fn with_connection_metrics(mut self, sample: &Self) -> Self {
        self.upstream_connect_millis = sample.upstream_connect_millis;
        self.proxy_connect_millis = sample.proxy_connect_millis;
        self.partner_tunnel_rtt_millis = sample.partner_tunnel_rtt_millis;
        self.connect_measured_at_unix_millis = sample.connect_measured_at_unix_millis;
        self.partner_connection_id = sample.partner_connection_id.clone();
        self.partner_generation = sample.partner_generation;
        self.proxy_id = sample.proxy_id.clone();
        self.target_host = sample.target_host.clone();
        self.target_port = sample.target_port;
        self
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Usage {
    raw_json: String,
    usage_format: String,
}

impl Usage {
    pub fn new(value: impl Into<String>) -> Self {
        Self::with_format("opaque.usage", value)
    }

    pub fn with_format(usage_format: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            raw_json: value.into(),
            usage_format: usage_format.into(),
        }
    }

    pub fn from_token_counts(
        input_tokens: u64,
        output_tokens: u64,
        cache_read_input_tokens: u64,
        cache_creation_input_tokens: u64,
        reasoning_output_tokens: u64,
        provider_reported_total_tokens: u64,
    ) -> Self {
        Self::with_format(
            SYNTHETIC_USAGE_FORMAT,
            serde_json::json!({
                "input_tokens": input_tokens,
                "output_tokens": output_tokens,
                "cache_read_input_tokens": cache_read_input_tokens,
                "cache_creation_input_tokens": cache_creation_input_tokens,
                "reasoning_output_tokens": reasoning_output_tokens,
                "total_tokens": provider_reported_total_tokens,
            })
            .to_string(),
        )
    }

    pub fn as_str(&self) -> &str {
        &self.raw_json
    }

    pub fn usage_format(&self) -> &str {
        &self.usage_format
    }
}

impl Serialize for Usage {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let value = serde_json::from_str::<serde_json::Value>(&self.raw_json)
            .map_err(|error| serde::ser::Error::custom(format!("usage must be JSON: {error}")))?;
        value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Usage {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        if !value.is_object() {
            return Err(D::Error::custom("usage must be an object"));
        }
        Ok(Self::new(value.to_string()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WireNoisePayload {
    pub message: Vec<u8>,
}

#[derive(Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartnerCredentialPayload {
    pub egress_source: PartnerAccountEgressSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_installation: Option<crate::LocalInstallationFingerprint>,
    #[serde(default)]
    pub refresh_owner: PartnerCredentialRefreshOwner,
    pub credential_registration_id: String,
    pub binding_id: String,
    pub runtime_config_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attested_worker_generation: Option<u64>,
    pub token_revision: u64,
    pub sync_key_id: String,
    pub sync_public_key_b64: String,
    pub upstream_account_id: String,
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token_expires_at_unix: Option<u64>,
    pub auth_mode: PartnerCredentialAuthMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<PartnerProxyConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpa_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpa_auth_json: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_session_cookie: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_role: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_upstream_domains: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub allowed_upstream_domains_exact: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl std::fmt::Debug for PartnerCredentialPayload {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PartnerCredentialPayload")
            .field("egress_source", &self.egress_source)
            .field("local_installation", &self.local_installation)
            .field("refresh_owner", &self.refresh_owner)
            .field("credential_registration_id", &self.credential_registration_id)
            .field("binding_id", &self.binding_id)
            .field("runtime_config_revision", &self.runtime_config_revision)
            .field("attested_worker_generation", &self.attested_worker_generation)
            .field("token_revision", &self.token_revision)
            .field("sync_key_id", &self.sync_key_id)
            .field("sync_public_key_b64", &self.sync_public_key_b64)
            .field("upstream_account_id", &self.upstream_account_id)
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("id_token", &self.id_token.as_ref().map(|_| "[REDACTED]"))
            .field("email", &self.email)
            .field("account_id", &self.account_id)
            .field("access_token_expires_at_unix", &self.access_token_expires_at_unix)
            .field("auth_mode", &self.auth_mode)
            .field("proxy", &self.proxy)
            .field("cpa_provider", &self.cpa_provider)
            .field(
                "cpa_auth_json",
                &self.cpa_auth_json.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "web_session_cookie",
                &self.web_session_cookie.as_ref().map(|_| "[REDACTED]"),
            )
            .field("organization_id", &self.organization_id)
            .field("organization_role", &self.organization_role)
            .field("allowed_upstream_domains", &self.allowed_upstream_domains)
            .field(
                "allowed_upstream_domains_exact",
                &self.allowed_upstream_domains_exact,
            )
            .finish()
    }
}

impl Drop for PartnerCredentialPayload {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
        self.id_token.zeroize();
        self.cpa_auth_json.zeroize();
        self.web_session_cookie.zeroize();
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum PartnerCredentialRefreshOwner {
    #[default]
    Worker,
    OfficialClient,
}

impl PartnerCredentialRefreshOwner {
    pub const fn as_wire_name(self) -> &'static str {
        match self {
            Self::Worker => "worker",
            Self::OfficialClient => "officialClient",
        }
    }

    pub fn from_wire_name(value: &str) -> Option<Self> {
        match value.trim() {
            "worker" => Some(Self::Worker),
            "officialClient" => Some(Self::OfficialClient),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerAccountEgressSource {
    AttestedWorker,
    PartnerClient,
    Proxy,
    PartnerProxy,
}

impl PartnerAccountEgressSource {
    pub const fn wire_value(self) -> &'static str {
        match self {
            Self::AttestedWorker => "ATTESTED_WORKER",
            Self::PartnerClient => "PARTNER_CLIENT",
            Self::Proxy => "PROXY",
            Self::PartnerProxy => "PARTNER_PROXY",
        }
    }

    pub const fn as_wire_name(self) -> &'static str {
        self.wire_value()
    }

    pub fn from_wire_name(value: &str) -> Option<Self> {
        match value.trim().to_ascii_uppercase().as_str() {
            "ATTESTED_WORKER" => Some(Self::AttestedWorker),
            "PARTNER_CLIENT" => Some(Self::PartnerClient),
            "PROXY" => Some(Self::Proxy),
            "PARTNER_PROXY" => Some(Self::PartnerProxy),
            _ => None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PartnerCredentialRefreshResultPayload {
    pub operation_id: String,
    pub credential_registration_id: String,
    pub binding_id: String,
    pub runtime_config_revision: u64,
    pub attested_worker_generation: u64,
    pub previous_token_revision: u64,
    pub token_revision: u64,
    pub sync_key_id: String,
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
    pub access_token_expires_at_unix: u64,
}

impl std::fmt::Debug for PartnerCredentialRefreshResultPayload {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PartnerCredentialRefreshResultPayload")
            .field("operation_id", &self.operation_id)
            .field("credential_registration_id", &self.credential_registration_id)
            .field("binding_id", &self.binding_id)
            .field("runtime_config_revision", &self.runtime_config_revision)
            .field("attested_worker_generation", &self.attested_worker_generation)
            .field("previous_token_revision", &self.previous_token_revision)
            .field("token_revision", &self.token_revision)
            .field("sync_key_id", &self.sync_key_id)
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("id_token", &self.id_token.as_ref().map(|_| "[REDACTED]"))
            .field("access_token_expires_at_unix", &self.access_token_expires_at_unix)
            .finish()
    }
}

impl Drop for PartnerCredentialRefreshResultPayload {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
        self.id_token.zeroize();
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SealedPartnerClientPayload {
    pub version: u32,
    pub algorithm: String,
    pub ephemeral_public_key_b64: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
    pub tag_b64: String,
}

#[derive(Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PartnerProxyConfig {
    pub proxy_id: String,
    pub display_name: String,
    pub protocol: PartnerProxyProtocol,
    pub host: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_unix: Option<u64>,
    pub fallback_mode: PartnerProxyFallbackMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_proxy: Option<Box<PartnerProxyConfig>>,
}

impl std::fmt::Debug for PartnerProxyConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PartnerProxyConfig")
            .field("proxy_id", &self.proxy_id)
            .field("display_name", &self.display_name)
            .field("protocol", &self.protocol)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username.as_ref().map(|_| "[REDACTED]"))
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("expires_at_unix", &self.expires_at_unix)
            .field("fallback_mode", &self.fallback_mode)
            .field("fallback_proxy", &self.fallback_proxy)
            .finish()
    }
}

impl Drop for PartnerProxyConfig {
    fn drop(&mut self) {
        self.username.zeroize();
        self.password.zeroize();
    }
}

impl PartnerProxyConfig {
    pub fn is_fail_closed(&self) -> bool {
        let mut current = self;
        let mut visited = Vec::new();
        for _ in 0..8 {
            if visited.contains(&current.proxy_id.as_str()) {
                return false;
            }
            visited.push(current.proxy_id.as_str());
            match current.fallback_mode {
                PartnerProxyFallbackMode::None => return true,
                PartnerProxyFallbackMode::Direct => return false,
                PartnerProxyFallbackMode::Proxy => {
                    let Some(next) = current.fallback_proxy.as_deref() else {
                        return false;
                    };
                    current = next;
                }
            }
        }
        false
    }

    pub fn effective_proxy(
        &self,
        now_unix: u64,
    ) -> Result<Option<&PartnerProxyConfig>, PartnerProxyResolutionError> {
        self.resolve_effective_proxy(now_unix, &mut Vec::new())
    }

    fn resolve_effective_proxy<'a>(
        &'a self,
        now_unix: u64,
        visited: &mut Vec<&'a str>,
    ) -> Result<Option<&'a PartnerProxyConfig>, PartnerProxyResolutionError> {
        if visited.len() >= 8 || visited.contains(&self.proxy_id.as_str()) {
            return Err(PartnerProxyResolutionError::FallbackCycle);
        }
        if self
            .expires_at_unix
            .is_none_or(|expires_at| now_unix < expires_at)
        {
            return Ok(Some(self));
        }
        match self.fallback_mode {
            PartnerProxyFallbackMode::None => Err(PartnerProxyResolutionError::Expired),
            PartnerProxyFallbackMode::Direct => Ok(None),
            PartnerProxyFallbackMode::Proxy => {
                visited.push(&self.proxy_id);
                let result = self
                    .fallback_proxy
                    .as_deref()
                    .ok_or(PartnerProxyResolutionError::MissingFallbackProxy)?
                    .resolve_effective_proxy(now_unix, visited);
                visited.pop();
                result
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum PartnerProxyFallbackMode {
    None,
    Direct,
    Proxy,
}

impl PartnerProxyFallbackMode {
    pub const fn as_wire_name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Direct => "direct",
            Self::Proxy => "proxy",
        }
    }

    pub const fn as_upper_wire_name(self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::Direct => "DIRECT",
            Self::Proxy => "PROXY",
        }
    }

    pub fn from_wire_name(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "none" => Some(Self::None),
            "direct" => Some(Self::Direct),
            "proxy" => Some(Self::Proxy),
            _ => None,
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::from_wire_name(value)
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum PartnerProxyResolutionError {
    Expired,
    MissingFallbackProxy,
    FallbackCycle,
}

impl std::fmt::Display for PartnerProxyResolutionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = match self {
            Self::Expired => "proxy has expired and no fallback is configured",
            Self::MissingFallbackProxy => "proxy fallback is missing",
            Self::FallbackCycle => "proxy fallback chain contains a cycle or is too deep",
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for PartnerProxyResolutionError {}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum PartnerProxyProtocol {
    Http,
    Https,
    Socks5,
    Socks5h,
}

impl PartnerProxyProtocol {
    pub const fn as_wire_name(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
            Self::Socks5 => "socks5",
            Self::Socks5h => "socks5h",
        }
    }

    pub const fn as_upper_wire_name(self) -> &'static str {
        match self {
            Self::Http => "HTTP",
            Self::Https => "HTTPS",
            Self::Socks5 => "SOCKS5",
            Self::Socks5h => "SOCKS5H",
        }
    }

    pub fn from_wire_name(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "http" => Some(Self::Http),
            "https" => Some(Self::Https),
            "socks5" => Some(Self::Socks5),
            "socks5h" => Some(Self::Socks5h),
            _ => None,
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::from_wire_name(value)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum PartnerCredentialAuthMode {
    ApiKey,
    Codex,
    CodexPat,
    ClaudeOAuth,
    ClaudeSetupToken,
    #[serde(rename = "antigravity_oauth")]
    AntigravityOAuth,
    KiroCpaOAuth,
}

impl PartnerCredentialAuthMode {
    pub const fn as_wire_name(self) -> &'static str {
        match self {
            Self::ApiKey => "apiKey",
            Self::Codex => "codex",
            Self::CodexPat => "codexPat",
            Self::ClaudeOAuth => "claudeOAuth",
            Self::ClaudeSetupToken => "claudeSetupToken",
            Self::AntigravityOAuth => "antigravity_oauth",
            Self::KiroCpaOAuth => "kiroCpaOAuth",
        }
    }

    pub fn from_wire_name(value: &str) -> Option<Self> {
        match value.trim() {
            "apiKey" => Some(Self::ApiKey),
            "codex" => Some(Self::Codex),
            "codexPat" => Some(Self::CodexPat),
            "claudeOAuth" => Some(Self::ClaudeOAuth),
            "claudeSetupToken" => Some(Self::ClaudeSetupToken),
            "antigravity_oauth" => Some(Self::AntigravityOAuth),
            "kiroCpaOAuth" => Some(Self::KiroCpaOAuth),
            _ => None,
        }
    }

    pub fn from_wire_name_ignore_case(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "apikey" => Some(Self::ApiKey),
            "codex" => Some(Self::Codex),
            "codexpat" => Some(Self::CodexPat),
            "claudeoauth" => Some(Self::ClaudeOAuth),
            "claudesetuptoken" => Some(Self::ClaudeSetupToken),
            "antigravity_oauth" => Some(Self::AntigravityOAuth),
            "kirocpaoauth" => Some(Self::KiroCpaOAuth),
            _ => None,
        }
    }

    pub fn is_codex_subscription_token(self) -> bool {
        matches!(self, Self::Codex | Self::CodexPat)
    }

    pub fn is_claude_oauth_token(self) -> bool {
        matches!(self, Self::ClaudeOAuth | Self::ClaudeSetupToken)
    }

    pub fn is_cpa_oauth(self) -> bool {
        matches!(self, Self::KiroCpaOAuth)
    }

    pub fn supports_refresh(self) -> bool {
        matches!(
            self,
            Self::Codex | Self::ClaudeOAuth | Self::AntigravityOAuth | Self::KiroCpaOAuth
        )
    }
}
