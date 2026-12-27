use crate::domain::account_command::AccountRecovery;
use crate::domain::credential_key::CredentialKind;
use crate::domain::error::{PartnerClientApiStatus, PartnerClientError, PartnerClientResult};
use crate::domain::oauth_account::{LocalAccountIntent, OAuthAccountView};
use primerouter_core::account::{
    AccountConnectionTestMode, AccountConnectionTestStatus, AccountPurpose, ChannelTypeCode,
    PartnerAccountKeyType,
};
use primerouter_core::relay::{CircuitState, NetworkTransportKind};
use primerouter_error_contract::is_canonical_error_code;
use primerouter_trust::{PartnerAccountEgressSource, PartnerCredentialAuthMode};
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LifecycleRowIntent {
    LocalOnly,
    Active,
    DeleteRequested,
    RemoteOnly,
}

impl From<LocalAccountIntent> for LifecycleRowIntent {
    fn from(value: LocalAccountIntent) -> Self {
        match value {
            LocalAccountIntent::LocalOnly => Self::LocalOnly,
            LocalAccountIntent::Active => Self::Active,
            LocalAccountIntent::DeleteRequested => Self::DeleteRequested,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LifecycleSummaryPhase {
    LocalOnly,
    Deleting,
    ActionRequired,
    Pending,
    Ready,
    Blocked,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerAccountHealthState {
    Available,
    Observing,
    Open,
    Disabled,
    Closed,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ServingReasonSource {
    ErrorEvent,
    RuntimeFact,
    InconsistentState,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ServingReasonEffect {
    Block,
    Pending,
    Warning,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ClientCleanupStatus {
    Pending,
    Acked,
    Rejected,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountMaintenanceProbeStatus {
    Disabled,
    Ready,
    Running,
    Failed,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountProblemScopeType {
    Account,
    Model,
    ModelFamily,
    Capability,
    ModelCapability,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountProblemKind {
    Auth,
    Access,
    IdentityVerification,
    AuthRefresh,
    Quota,
    RateLimit,
    Concurrency,
    Unclassified,
    Route,
    Model,
    Operation,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountProblemImpact {
    Credential,
    AccountAccess,
    AccountCapacity,
    EgressRoute,
    Model,
    Operation,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountProblemRecovery {
    Reauthorize,
    RefreshToken,
    VerifyQuota,
    VerifyRateLimit,
    VerifyConcurrency,
    VerifyRoute,
    VerifyModel,
    VerifyOperation,
}

impl AccountProblemRecovery {
    pub const fn to_account_recovery(self) -> AccountRecovery {
        match self {
            Self::Reauthorize => AccountRecovery::Reauthorize,
            Self::RefreshToken
            | Self::VerifyQuota
            | Self::VerifyRateLimit
            | Self::VerifyConcurrency
            | Self::VerifyRoute
            | Self::VerifyModel
            | Self::VerifyOperation => AccountRecovery::None,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QuotaWindowScopeType {
    Account,
    Model,
    Surface,
    ModelSurface,
    ModelGroup,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QuotaWindowObservationStatus {
    Ok,
    Allowed,
    Exhausted,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ModelCapabilityStatus {
    Discovered,
    VerifiedAvailable,
    Restricted,
    Unavailable,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ServingReasonDimension {
    Registration,
    RoutingPolicy,
    Authorization,
    PartnerRuntime,
    WorkerRuntime,
    WorkerBinding,
    Probe,
    Egress,
    Quota,
    RateLimit,
    Concurrency,
    Circuit,
    RouteScope,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerLlmAccountServingState {
    Ready,
    Pending,
    Blocked,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerAccountCredentialState {
    Present,
    Absent,
    ReauthorizationRequired,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerAccountRegistrationState {
    Unregistered,
    Active,
    DeletePending,
    Deleted,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerAccountDeploymentState {
    NotRequested,
    Loaded,
    Stale,
    Pending,
    Missing,
    Superseded,
    DeletePending,
    Removed,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerAccountMaintenanceOwner {
    ThisClient,
    OtherClient,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerAccountAuthorizationState {
    PendingCheck,
    Ok,
    Refreshing,
    AccessBlocked,
    AuthError,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerAccountQuotaState {
    PendingCheck,
    Ok,
    Exhausted,
    NotApplicable,
    Unavailable,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerAccountRateLimitState {
    PendingCheck,
    Ok,
    RateLimited,
    Unavailable,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerAccountConcurrencyState {
    PendingCheck,
    Ok,
    Limited,
    Unavailable,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerLlmAccountWorkerRuntimeStatus {
    Online,
    Offline,
    GenerationStale,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerLlmAccountWorkerCredentialStatus {
    Loaded,
    Unconfirmed,
    Missing,
    Pending,
    Superseded,
    DeletePending,
    Removed,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerAccountWorkerRuntimeState {
    Unobserved,
    Online,
    Offline,
    GenerationStale,
}

impl From<PartnerLlmAccountWorkerRuntimeStatus> for PartnerAccountWorkerRuntimeState {
    fn from(value: PartnerLlmAccountWorkerRuntimeStatus) -> Self {
        match value {
            PartnerLlmAccountWorkerRuntimeStatus::Online => Self::Online,
            PartnerLlmAccountWorkerRuntimeStatus::Offline => Self::Offline,
            PartnerLlmAccountWorkerRuntimeStatus::GenerationStale => Self::GenerationStale,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerAccountAvailabilityState {
    Unregistered,
    Ready,
    Pending,
    Blocked,
}

impl From<PartnerLlmAccountServingState> for PartnerAccountAvailabilityState {
    fn from(value: PartnerLlmAccountServingState) -> Self {
        match value {
            PartnerLlmAccountServingState::Ready => Self::Ready,
            PartnerLlmAccountServingState::Pending => Self::Pending,
            PartnerLlmAccountServingState::Blocked => Self::Blocked,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PartnerLlmAccountSettingsUpdate {
    pub account_purpose: Option<AccountPurpose>,
    pub target_worker_name: Option<String>,
    pub credential_registration_id: String,
    pub routing_enabled: bool,
    pub public_route_enabled: bool,
    pub account_display_name: String,
}

#[derive(Debug, Clone)]
pub struct PartnerLlmAccountConfigurationUpdate {
    pub credential_registration_id: String,
    pub account_purpose: Option<AccountPurpose>,
    pub routing_enabled: Option<bool>,
    pub public_route_enabled: Option<bool>,
    pub account_display_name: Option<String>,
    pub private_space_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct PartnerLlmAccountPrivateSpacesUpdate {
    pub credential_registration_id: String,
    pub private_space_ids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountBatchUpdateRequest {
    pub items: Vec<PartnerLlmAccountBatchTarget>,
    pub routing_enabled: Option<bool>,
    pub public_route_enabled: Option<bool>,
    #[serde(default)]
    pub update_private_spaces: bool,
    #[serde(default)]
    pub private_space_ids: Vec<String>,
    #[serde(default)]
    pub update_egress: bool,
    pub egress_source: Option<primerouter_trust::PartnerAccountEgressSource>,
    pub proxy_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountBatchTarget {
    pub lifecycle_key: String,
    pub account_key: Option<String>,
    pub credential_registration_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountBatchSelectionRequest {
    pub credential_registration_ids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountBatchProvisionRequest {
    pub account_keys: Vec<String>,
    pub target_worker_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountBatchDeleteItem {
    pub lifecycle_key: String,
    pub account_key: Option<String>,
    pub credential_registration_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountBatchDeleteRequest {
    pub items: Vec<PartnerLlmAccountBatchDeleteItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountBatchResult {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub items: Vec<PartnerLlmAccountBatchItemResult>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountBatchItemResult {
    pub account_id: String,
    pub success: bool,
    pub error_code: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountConnectionTestRequest {
    pub model: String,
    pub api_mode: AccountConnectionTestMode,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelEffortVariant {
    pub base_model: String,
    pub base_display_name: String,
    pub effort: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountConnectionTestModel {
    pub model: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_variant: Option<ModelEffortVariant>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialProvisionEvidence {
    pub upstream_status_code: Option<u16>,
    pub upstream_error_code: Option<String>,
    pub upstream_body: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountConnectionTestOptions {
    pub provider_code: String,
    pub models: Vec<PartnerLlmAccountConnectionTestModel>,
    pub modes: Vec<AccountConnectionTestMode>,
    pub default_model: String,
    pub default_mode: AccountConnectionTestMode,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountConnectionTestResult {
    pub successful: bool,
    pub status: AccountConnectionTestStatus,
    pub model: String,
    pub api_mode: AccountConnectionTestMode,
    pub latency_millis: u64,
    pub first_content_latency_millis: u64,
    pub ping_latency_millis: Option<u64>,
    pub error_code: Option<String>,
    pub biz_code: Option<u32>,
    pub http_code: Option<u16>,
    pub message: Option<String>,
    pub response_excerpt: Option<String>,
    pub upstream_status_code: Option<u16>,
    pub upstream_error_code: Option<String>,
    pub upstream_body: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountErrorEvent {
    pub scope_type: AccountProblemScopeType,
    pub scope_key: Option<String>,
    pub id: String,
    pub account_id: String,
    pub owner_user_id: String,
    pub account_display_name: Option<String>,
    pub account_email: Option<String>,
    pub operation_type: String,
    pub request_id: Option<String>,
    pub route_attempt_id: Option<String>,
    pub attempt_no: Option<u32>,
    pub model: Option<String>,
    pub problem_kind: AccountProblemKind,
    pub impact: AccountProblemImpact,
    pub recovery: AccountProblemRecovery,
    pub error_code: String,
    pub biz_code: Option<u32>,
    pub http_code: Option<u16>,
    pub upstream_error_code: Option<String>,
    pub upstream_status_code: Option<u16>,
    pub failure_reason: Option<String>,
    pub upstream_body: Option<String>,
    pub egress_source: Option<PartnerAccountEgressSource>,
    pub partner_instance_id: Option<String>,
    pub worker_name: Option<String>,
    pub runtime_config_revision: Option<u64>,
    pub downstream_committed: bool,
    pub recovered: bool,
    pub recovered_at: Option<String>,
    pub occurred_at: String,
    pub first_occurred_at: String,
    pub occurrence_count: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountErrorEventPage {
    pub items: Vec<PartnerLlmAccountErrorEvent>,
    pub total: u64,
    pub page_no: u64,
    pub page_size: u64,
}

#[derive(Debug, Clone)]
pub struct PartnerLlmAccountErrorEventQuery {
    pub page_no: u64,
    pub page_size: u64,
    pub account_id: Option<String>,
    pub operation_type: Option<String>,
    pub error_code: Option<String>,
    pub recovered: Option<bool>,
}

impl PartnerLlmAccountErrorEventQuery {
    pub fn normalize(mut self) -> PartnerClientResult<Self> {
        self.page_no = self.page_no.max(1);
        self.page_size = self.page_size.clamp(1, 100);
        self.account_id = normalized_optional_identifier(self.account_id);
        self.operation_type = normalized_optional_filter(self.operation_type);
        self.error_code = validate_optional_error_code(self.error_code)?;
        Ok(self)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountCircuitResponse {
    pub state: PartnerAccountHealthState,
    pub available: bool,
    pub error_code: Option<String>,
    pub failure_count: i32,
    pub opened_until: Option<String>,
    pub last_reason: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountServingResponse {
    pub state: PartnerLlmAccountServingState,
    pub routing_effective: bool,
    pub primary_reason: Option<PartnerLlmAccountServingReasonResponse>,
    pub blockers: Vec<PartnerLlmAccountServingReasonResponse>,
    pub warnings: Vec<PartnerLlmAccountServingReasonResponse>,
    pub evaluated_at: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountServingReasonResponse {
    pub code: String,
    pub dimension: ServingReasonDimension,
    pub source: ServingReasonSource,
    pub effect: ServingReasonEffect,
    pub evidence: Option<PartnerLlmAccountProblemResponse>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountDeletionResponse {
    pub client_cleanup_status: ClientCleanupStatus,
    pub worker_cleanup_pending: bool,
    pub attempt_count: u32,
    pub operation_id: String,
    pub current_failure_attempt_id: Option<String>,
    pub operation_history: primerouter_operations::OperationHistory,
    pub worker_cleanup_operations: Vec<primerouter_operations::OperationHistory>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountMaintenanceResponse {
    pub probe_status: AccountMaintenanceProbeStatus,
    pub error_code: Option<String>,
    pub biz_code: Option<u32>,
    pub http_code: Option<u16>,
    pub upstream_error_code: Option<String>,
    pub message: Option<String>,
    pub next_probe_at: String,
    pub last_probe_at: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountStatusResponse {
    pub current_problems: Vec<PartnerLlmAccountProblemResponse>,
    pub auth_status: PartnerAccountAuthorizationState,
    pub quota_status: PartnerAccountQuotaState,
    pub rate_limit_status: PartnerAccountRateLimitState,
    pub concurrency_status: PartnerAccountConcurrencyState,
    pub quota_windows: Vec<PartnerLlmAccountSubscriptionQuotaWindowStatusResponse>,
    pub current_concurrency: i32,
    pub max_concurrency: Option<i32>,
    pub configured_max_concurrency: Option<i32>,
    pub effective_max_concurrency: Option<i32>,
    pub request_success_count: i64,
    pub request_failure_count: i64,
    pub last_success_at: Option<String>,
    pub last_failure_at: Option<String>,
    pub last_observed_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountProblemResponse {
    pub scope_type: AccountProblemScopeType,
    pub scope_key: Option<String>,
    pub impact: AccountProblemImpact,
    pub recovery: AccountProblemRecovery,
    pub event_id: String,
    pub operation_type: String,
    pub kind: AccountProblemKind,
    pub model: Option<String>,
    pub error_code: String,
    pub biz_code: Option<i32>,
    pub http_code: Option<u16>,
    pub message: Option<String>,
    pub upstream_status_code: Option<u16>,
    pub upstream_error_code: Option<String>,
    pub upstream_body: Option<String>,
    pub request_id: Option<String>,
    pub occurred_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountSubscriptionQuotaWindowStatusResponse {
    pub window_id: String,
    pub window_code: String,
    pub display_name: String,
    pub duration_minutes: Option<i32>,
    pub upstream_window_minutes: Option<i32>,
    pub used_percent: Option<serde_json::Value>,
    pub remaining_percent: Option<serde_json::Value>,
    pub reset_at: Option<String>,
    pub status: Option<QuotaWindowObservationStatus>,
    pub threshold_exceeded: Option<bool>,
    pub reserve_percent: Option<serde_json::Value>,
    pub scope_type: QuotaWindowScopeType,
    pub scope_model_id: Option<String>,
    pub scope_model_name: Option<String>,
    pub scope_surface: Option<String>,
    pub upstream_limit_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_detail: Option<serde_json::Value>,
    pub last_observed_at: Option<String>,
    pub usage: Option<PartnerLlmAccountUsageMetricResponse>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountUsageMetricResponse {
    pub request_count: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub total_tokens: i64,
    pub user_charge_usd: serde_json::Value,
    pub partner_gross_revenue_usd: Option<serde_json::Value>,
    pub partner_net_revenue_usd: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountModelCapabilityResponse {
    pub model: String,
    pub display_name: String,
    pub status: ModelCapabilityStatus,
    pub error_code: Option<String>,
    pub reason: Option<String>,
    pub last_verified_at: Option<String>,
    pub updated_at: Option<String>,
    pub opened_until: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_variant: Option<ModelEffortVariant>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountCapabilityResponse {
    pub models: Vec<PartnerLlmAccountModelCapabilityResponse>,
    pub endpoints: Vec<String>,
    pub features: std::collections::BTreeMap<String, bool>,
    pub source: String,
    pub observed_at: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountResponse {
    pub connection_metrics: Option<PartnerAccountConnectionMetrics>,
    pub credential_registration_id: String,
    pub owner_user_id: String,
    pub partner_instance_id: String,
    pub partner_client_online: bool,
    pub llm_provider_code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_provider_name: Option<String>,
    pub channel_id: String,
    pub channel_code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_type_code: Option<ChannelTypeCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_type_display_name: Option<String>,
    pub upstream_account_id: String,
    pub partner_llm_account_key: String,
    pub partner_llm_account_key_type: PartnerAccountKeyType,
    pub credential_auth_mode: PartnerCredentialAuthMode,
    pub refresh_owner: primerouter_trust::PartnerCredentialRefreshOwner,
    #[serde(rename = "estimatedOAuthRefreshAt")]
    pub estimated_oauth_refresh_at: Option<String>,
    pub account_purpose: AccountPurpose,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_channel_id: Option<String>,
    pub moderation_model: Option<String>,
    pub account_tier: Option<String>,
    pub plan_name: Option<String>,
    pub account_tier_observed_at: Option<String>,
    pub subscription_expires_at_unix: Option<u64>,
    pub subscription_active: Option<bool>,
    pub subscription_will_renew: Option<bool>,
    pub subscription_renewal_at_unix: Option<u64>,
    pub subscription_observed_at: Option<String>,
    pub account_display_name: String,
    pub credential_hint: Option<String>,
    pub account_email: Option<String>,
    pub proxy_display_name: Option<String>,
    pub egress_source: Option<PartnerAccountEgressSource>,
    pub configured_egress_source: Option<PartnerAccountEgressSource>,
    pub observed_exit_ip: Option<String>,
    pub observed_exit_country: Option<String>,
    pub observed_exit_region: Option<String>,
    pub observed_exit_timezone: Option<String>,
    pub egress_verified_at: Option<String>,
    pub routing_policy_enabled: bool,
    pub routing_minimum_online_seconds: u64,
    pub routing_disable_allowed_at: Option<String>,
    pub routing_effective: bool,
    pub public_route_enabled: bool,
    pub private_space_ids: Vec<String>,
    pub network_routes: Vec<NetworkRouteResponse>,
    pub account_score_rule: String,
    pub circuit: PartnerLlmAccountCircuitResponse,
    pub serving: PartnerLlmAccountServingResponse,
    pub maintenance: Option<PartnerLlmAccountMaintenanceResponse>,
    pub last_call_at: Option<String>,
    pub status_snapshot: PartnerLlmAccountStatusResponse,
    pub capability: Option<PartnerLlmAccountCapabilityResponse>,
    pub today_usage: PartnerLlmAccountUsageMetricResponse,
    pub active_binding_id: Option<String>,
    pub worker_name: Option<String>,
    pub bound_worker_retired: bool,
    pub worker_deployment_enabled: bool,
    pub runtime_config_revision: u64,
    pub runtime_config_revision_id: String,
    pub pending_runtime_config_revision: Option<u64>,
    pub pending_runtime_config_revision_id: Option<String>,
    pub token_revision: u64,
    pub registration_status: PartnerAccountRegistrationState,
    pub binding_status: Option<PartnerCredentialBindingStatus>,
    pub worker_credential_status: PartnerLlmAccountWorkerCredentialStatus,
    pub attested_worker_generation: Option<u64>,
    pub worker_runtime_status: Option<PartnerLlmAccountWorkerRuntimeStatus>,
    pub worker_runtime_generation: Option<u64>,
    pub plaintext_visible: bool,
    pub created_at: String,
    pub updated_at: String,
    pub deletion: Option<PartnerLlmAccountDeletionResponse>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerAccountConnectionMetrics {
    pub upstream_connect_millis: Option<u64>,
    pub proxy_connect_millis: Option<u64>,
    pub partner_tunnel_rtt_millis: Option<u64>,
    pub connect_measured_at_unix_millis: Option<u64>,
    pub partner_connection_id: Option<String>,
    pub partner_generation: Option<u64>,
    pub proxy_id: Option<String>,
    pub target_host: Option<String>,
    pub target_port: Option<u16>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartnerCredentialBindingStatus {
    Pending,
    Loaded,
    Missing,
    Superseded,
    DeletePending,
    Removed,
}

impl From<PartnerCredentialBindingStatus> for PartnerAccountDeploymentState {
    fn from(value: PartnerCredentialBindingStatus) -> Self {
        match value {
            PartnerCredentialBindingStatus::Pending => Self::Pending,
            PartnerCredentialBindingStatus::Loaded => Self::Loaded,
            PartnerCredentialBindingStatus::Missing => Self::Missing,
            PartnerCredentialBindingStatus::Superseded => Self::Superseded,
            PartnerCredentialBindingStatus::DeletePending => Self::DeletePending,
            PartnerCredentialBindingStatus::Removed => Self::Removed,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerAccountCredentialProjection {
    pub state: PartnerAccountCredentialState,
    pub kind: Option<CredentialKind>,
    pub runtime_config_revision: Option<u64>,
    pub runtime_config_revision_id: Option<String>,
    pub token_revision: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerAccountRegistrationProjection {
    pub state: PartnerAccountRegistrationState,
    pub credential_registration_id: Option<String>,
    pub runtime_config_revision: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerAccountDeploymentProjection {
    pub state: PartnerAccountDeploymentState,
    pub binding_id: Option<String>,
    pub attested_worker_generation: Option<u64>,
    pub reasons: Vec<PartnerLlmAccountServingReasonResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerAccountAuthorizationProjection {
    pub state: PartnerAccountAuthorizationState,
    pub observed_at: Option<String>,
    pub reason_code: Option<String>,
    pub reasons: Vec<PartnerLlmAccountServingReasonResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerAccountQuotaProjection {
    pub state: PartnerAccountQuotaState,
    pub observed_at: Option<String>,
    pub reasons: Vec<PartnerLlmAccountServingReasonResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerAccountRateLimitProjection {
    pub state: PartnerAccountRateLimitState,
    pub observed_at: Option<String>,
    pub reasons: Vec<PartnerLlmAccountServingReasonResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerAccountConcurrencyProjection {
    pub state: PartnerAccountConcurrencyState,
    pub observed_at: Option<String>,
    pub reasons: Vec<PartnerLlmAccountServingReasonResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerAccountWorkerRuntimeProjection {
    pub state: PartnerAccountWorkerRuntimeState,
    pub generation: Option<u64>,
    pub reasons: Vec<PartnerLlmAccountServingReasonResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerAccountAvailabilityProjection {
    pub state: PartnerAccountAvailabilityState,
    pub effective: bool,
    pub evaluated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerAccountLifecycleSummary {
    pub phase: LifecycleSummaryPhase,
    pub code: String,
    pub message: Option<String>,
    pub recovery: AccountRecovery,
    pub user_action_required: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerTokenRefreshSubmission {
    pub credential_registration_id: Option<String>,
    pub command: Option<crate::domain::account_command::AccountCommandView>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerAccountActions {
    pub upload: bool,
    pub unload: bool,
    pub replace_credential: bool,
    pub edit: bool,
    pub update_routing: bool,
    pub configure_private_spaces: bool,
    pub configure_egress: bool,
    pub test_connection: bool,
    pub recheck: bool,
    pub refresh_usage: bool,
    pub refresh_token: bool,
    pub view_model_capabilities: bool,
    pub view_errors: bool,
    pub delete: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountLifecycleView {
    pub lifecycle_key: String,
    pub display_name: String,
    pub llm_provider_code: String,
    pub channel_id: Option<String>,
    pub channel_code: Option<String>,
    pub upstream_account_id: Option<String>,
    pub remote_facts_current: bool,
    pub maintenance_owner: PartnerAccountMaintenanceOwner,
    pub intent: LifecycleRowIntent,
    pub credential: PartnerAccountCredentialProjection,
    pub registration: PartnerAccountRegistrationProjection,
    pub deployment: PartnerAccountDeploymentProjection,
    pub authorization: PartnerAccountAuthorizationProjection,
    pub quota: PartnerAccountQuotaProjection,
    pub rate_limit: PartnerAccountRateLimitProjection,
    pub concurrency: PartnerAccountConcurrencyProjection,
    pub worker_runtime: PartnerAccountWorkerRuntimeProjection,
    pub availability: PartnerAccountAvailabilityProjection,
    pub summary: PartnerAccountLifecycleSummary,
    pub actions: PartnerAccountActions,
    pub local: Option<OAuthAccountView>,
    pub remote: Option<PartnerLlmAccountResponse>,
    pub account_command: Option<crate::domain::account_command::AccountCommandView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountLifecycleSnapshot {
    pub projection_version: String,
    pub excluded_keys: Vec<String>,
    pub rows: Vec<PartnerLlmAccountLifecycleView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLlmAccountLifecycleUpdate {
    pub projection_version: String,
    pub registration_deleted: bool,
    pub credential_registration_id: Option<String>,
    pub local_account_id: Option<String>,
    pub row: Option<PartnerLlmAccountLifecycleView>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerAccountChange {
    pub account_purpose: Option<AccountPurpose>,
    pub account_key: Option<String>,
    pub local_account_id: Option<String>,
    pub credential_registration_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PartnerAccountInventory {
    pub moderation_allowed: bool,
    pub accounts: Vec<PartnerLlmAccountResponse>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerCredentialRegistrationPreparationResponse {
    pub provision_id: String,
    pub credential_registration_id: String,
    pub binding_id: String,
    pub runtime_config_revision: u64,
    pub attested_worker_generation: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmProviderChannelPlanResponse {
    pub plan_id: String,
    pub channel_id: String,
    pub llm_provider_code: String,
    pub channel_code: String,
    pub plan_code: String,
    pub display_name: String,
    pub sort_order: i32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmProviderChannelResponse {
    pub channel_id: String,
    pub llm_provider_code: String,
    pub channel_type_id: String,
    pub channel_type_code: String,
    pub channel_type_display_name: String,
    pub channel_code: String,
    pub display_name: String,
    pub status: String,
    pub sort_order: i32,
    pub plans: Vec<LlmProviderChannelPlanResponse>,
    pub credential_auth_modes: Vec<String>,
    #[serde(default)]
    pub allowed_upstream_domains: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmProviderChannelTreeResponse {
    pub llm_provider_code: String,
    pub display_name: String,
    pub sort_order: i32,
    pub channels: Vec<LlmProviderChannelResponse>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerPrivateSpaceResponse {
    pub id: String,
    pub code: String,
    pub name: String,
    pub description: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LlmProviderRef {
    code: String,
    name: String,
    sort_order: i32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelTypeRef {
    id: String,
    code: String,
    name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelRef {
    id: String,
    code: String,
    name: String,
    #[serde(rename = "type")]
    channel_type: ChannelTypeRef,
    sort_order: i32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlanRef {
    id: String,
    name: String,
    sort_order: i32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuotaWindowRef {
    id: String,
    name: String,
    duration_minutes: Option<i32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PartnerLlmAccountSubscriptionQuotaWindowStatusWireResponse {
    window: QuotaWindowRef,
    upstream_window_minutes: Option<i32>,
    used_percent: Option<serde_json::Value>,
    remaining_percent: Option<serde_json::Value>,
    reset_at: Option<String>,
    status: Option<QuotaWindowObservationStatus>,
    threshold_exceeded: Option<bool>,
    reserve_percent: Option<serde_json::Value>,
    scope_type: QuotaWindowScopeType,
    scope_model_id: Option<String>,
    scope_model_name: Option<String>,
    scope_surface: Option<String>,
    upstream_limit_group: Option<String>,
    #[serde(default)]
    quota_detail: Option<serde_json::Value>,
    last_observed_at: Option<String>,
    usage: Option<PartnerLlmAccountUsageMetricResponse>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PartnerLlmAccountWireResponse {
    credential_registration_id: String,
    owner_user_id: String,
    partner_instance_id: String,
    partner_client_online: bool,
    llm_provider: LlmProviderRef,
    channel: ChannelRef,
    plan: Option<PlanRef>,
    upstream_account_id: String,
    partner_llm_account_key: String,
    partner_llm_account_key_type: PartnerAccountKeyType,
    credential_auth_mode: PartnerCredentialAuthMode,
    refresh_owner: primerouter_trust::PartnerCredentialRefreshOwner,
    #[serde(default, rename = "estimatedOAuthRefreshAt")]
    estimated_oauth_refresh_at: Option<String>,
    account_purpose: AccountPurpose,
    #[serde(default)]
    org_id: Option<String>,
    #[serde(default)]
    custom_channel_id: Option<String>,
    #[serde(default)]
    moderation_model: Option<String>,
    account_tier: Option<String>,
    #[serde(default)]
    account_tier_observed_at: Option<String>,
    #[serde(default)]
    subscription_expires_at_unix: Option<u64>,
    subscription_active: Option<bool>,
    subscription_will_renew: Option<bool>,
    subscription_renewal_at_unix: Option<u64>,
    subscription_observed_at: Option<String>,
    account_display_name: String,
    #[serde(default)]
    credential_hint: Option<String>,
    account_email: Option<String>,
    #[serde(default)]
    proxy_display_name: Option<String>,
    #[serde(default)]
    connection_metrics: Option<PartnerAccountConnectionMetrics>,
    egress_source: Option<PartnerAccountEgressSource>,
    #[serde(default)]
    configured_egress_source: Option<PartnerAccountEgressSource>,
    #[serde(default)]
    observed_exit_ip: Option<String>,
    #[serde(default)]
    observed_exit_country: Option<String>,
    #[serde(default)]
    observed_exit_region: Option<String>,
    observed_exit_timezone: Option<String>,
    #[serde(default)]
    egress_verified_at: Option<String>,
    routing_policy_enabled: bool,
    routing_minimum_online_seconds: u64,
    routing_disable_allowed_at: Option<String>,
    routing_effective: bool,
    public_route_enabled: bool,
    private_spaces: Vec<PartnerLlmAccountPrivateSpaceRefWireResponse>,
    #[serde(default)]
    network_routes: Vec<NetworkRouteResponse>,
    #[serde(default)]
    account_score_rule: String,
    circuit: PartnerLlmAccountCircuitResponse,
    serving: PartnerLlmAccountServingResponse,
    #[serde(default)]
    maintenance: Option<PartnerLlmAccountMaintenanceResponse>,
    #[serde(default)]
    last_call_at: Option<String>,
    status_snapshot: PartnerLlmAccountStatusResponse,
    #[serde(default)]
    capability: Option<PartnerLlmAccountCapabilityResponse>,
    today_usage: PartnerLlmAccountUsageMetricResponse,
    #[serde(default)]
    active_binding_id: Option<String>,
    worker_name: Option<String>,
    #[serde(default)]
    bound_worker_retired: bool,
    worker_deployment_enabled: bool,
    runtime_config_revision: u64,
    runtime_config_revision_id: String,
    pending_runtime_config_revision: Option<u64>,
    pending_runtime_config_revision_id: Option<String>,
    token_revision: u64,
    registration_status: PartnerAccountRegistrationState,
    #[serde(default)]
    binding_status: Option<PartnerCredentialBindingStatus>,
    worker_credential_status: PartnerLlmAccountWorkerCredentialStatus,
    #[serde(default)]
    attested_worker_generation: Option<u64>,
    worker_runtime_status: Option<PartnerLlmAccountWorkerRuntimeStatus>,
    worker_runtime_generation: Option<u64>,
    plaintext_visible: bool,
    created_at: String,
    updated_at: String,
    #[serde(default)]
    deletion: Option<PartnerLlmAccountDeletionResponse>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PartnerLlmAccountPrivateSpaceRefWireResponse {
    id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LlmProviderChannelPlanWireResponse {
    llm_provider: LlmProviderRef,
    channel: ChannelRef,
    plan: PlanRef,
    channel_code: String,
    plan_code: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LlmProviderChannelWireResponse {
    llm_provider: LlmProviderRef,
    channel: ChannelRef,
    channel_code: String,
    status: String,
    plans: Vec<LlmProviderChannelPlanWireResponse>,
    credential_auth_modes: Vec<String>,
    #[serde(default)]
    allowed_upstream_domains: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LlmProviderChannelTreeWireResponse {
    llm_provider: LlmProviderRef,
    channels: Vec<LlmProviderChannelWireResponse>,
}

impl From<PartnerLlmAccountSubscriptionQuotaWindowStatusWireResponse>
    for PartnerLlmAccountSubscriptionQuotaWindowStatusResponse
{
    fn from(response: PartnerLlmAccountSubscriptionQuotaWindowStatusWireResponse) -> Self {
        let window_code = response.window.id.clone();
        Self {
            window_id: response.window.id,
            window_code,
            display_name: response.window.name,
            duration_minutes: response.window.duration_minutes,
            upstream_window_minutes: response.upstream_window_minutes,
            used_percent: response.used_percent,
            remaining_percent: response.remaining_percent,
            reset_at: response.reset_at,
            status: response.status,
            threshold_exceeded: response.threshold_exceeded,
            reserve_percent: response.reserve_percent,
            scope_type: response.scope_type,
            scope_model_id: response.scope_model_id,
            scope_model_name: response.scope_model_name,
            scope_surface: response.scope_surface,
            upstream_limit_group: response.upstream_limit_group,
            quota_detail: response.quota_detail,
            last_observed_at: response.last_observed_at,
            usage: response.usage,
        }
    }
}

impl From<PartnerLlmAccountWireResponse> for PartnerLlmAccountResponse {
    fn from(response: PartnerLlmAccountWireResponse) -> Self {
        let channel_code = response.channel.code.clone();
        let private_space_ids = response
            .private_spaces
            .into_iter()
            .map(|space| space.id)
            .collect();
        Self {
            connection_metrics: response.connection_metrics,
            credential_registration_id: response.credential_registration_id,
            owner_user_id: response.owner_user_id,
            partner_instance_id: response.partner_instance_id,
            partner_client_online: response.partner_client_online,
            llm_provider_code: response.llm_provider.code,
            llm_provider_name: (!response.llm_provider.name.trim().is_empty())
                .then_some(response.llm_provider.name),
            channel_id: response.channel.id,
            channel_code,
            channel_name: (!response.channel.name.trim().is_empty())
                .then_some(response.channel.name),
            channel_type_code: ChannelTypeCode::parse(&response.channel.channel_type.code),
            channel_type_display_name: (!response.channel.channel_type.name.trim().is_empty())
                .then_some(response.channel.channel_type.name),
            upstream_account_id: response.upstream_account_id,
            partner_llm_account_key: response.partner_llm_account_key,
            partner_llm_account_key_type: response.partner_llm_account_key_type,
            credential_auth_mode: response.credential_auth_mode,
            refresh_owner: response.refresh_owner,
            estimated_oauth_refresh_at: response.estimated_oauth_refresh_at,
            account_purpose: response.account_purpose,
            org_id: response.org_id,
            custom_channel_id: response.custom_channel_id,
            moderation_model: response.moderation_model,
            account_tier: response.account_tier,
            plan_name: response.plan.map(|plan| plan.name),
            account_tier_observed_at: response.account_tier_observed_at,
            subscription_expires_at_unix: response.subscription_expires_at_unix,
            subscription_active: response.subscription_active,
            subscription_will_renew: response.subscription_will_renew,
            subscription_renewal_at_unix: response.subscription_renewal_at_unix,
            subscription_observed_at: response.subscription_observed_at,
            account_display_name: response.account_display_name,
            credential_hint: response.credential_hint,
            account_email: response.account_email,
            proxy_display_name: response.proxy_display_name,
            egress_source: response.egress_source,
            configured_egress_source: response.configured_egress_source,
            observed_exit_ip: response.observed_exit_ip,
            observed_exit_country: response.observed_exit_country,
            observed_exit_region: response.observed_exit_region,
            observed_exit_timezone: response.observed_exit_timezone,
            egress_verified_at: response.egress_verified_at,
            routing_policy_enabled: response.routing_policy_enabled,
            routing_minimum_online_seconds: response.routing_minimum_online_seconds,
            routing_disable_allowed_at: response.routing_disable_allowed_at,
            routing_effective: response.routing_effective,
            public_route_enabled: response.public_route_enabled,
            private_space_ids,
            network_routes: response.network_routes,
            account_score_rule: response.account_score_rule,
            circuit: response.circuit,
            serving: response.serving,
            maintenance: response.maintenance,
            last_call_at: response.last_call_at,
            status_snapshot: response.status_snapshot,
            capability: response.capability,
            today_usage: response.today_usage,
            active_binding_id: response.active_binding_id,
            worker_name: response.worker_name,
            bound_worker_retired: response.bound_worker_retired,
            worker_deployment_enabled: response.worker_deployment_enabled,
            runtime_config_revision: response.runtime_config_revision,
            runtime_config_revision_id: response.runtime_config_revision_id,
            pending_runtime_config_revision: response.pending_runtime_config_revision,
            pending_runtime_config_revision_id: response.pending_runtime_config_revision_id,
            token_revision: response.token_revision,
            registration_status: response.registration_status,
            binding_status: response.binding_status,
            worker_credential_status: response.worker_credential_status,
            attested_worker_generation: response.attested_worker_generation,
            worker_runtime_status: response.worker_runtime_status,
            worker_runtime_generation: response.worker_runtime_generation,
            plaintext_visible: response.plaintext_visible,
            created_at: response.created_at,
            updated_at: response.updated_at,
            deletion: response.deletion,
        }
    }
}

impl From<LlmProviderChannelPlanWireResponse> for LlmProviderChannelPlanResponse {
    fn from(response: LlmProviderChannelPlanWireResponse) -> Self {
        Self {
            plan_id: response.plan.id,
            channel_id: response.channel.id,
            llm_provider_code: response.llm_provider.code,
            channel_code: response.channel_code,
            plan_code: response.plan_code,
            display_name: response.plan.name,
            sort_order: response.plan.sort_order,
        }
    }
}

impl From<LlmProviderChannelWireResponse> for LlmProviderChannelResponse {
    fn from(response: LlmProviderChannelWireResponse) -> Self {
        Self {
            channel_id: response.channel.id,
            llm_provider_code: response.llm_provider.code,
            channel_type_id: response.channel.channel_type.id,
            channel_type_code: response.channel.channel_type.code,
            channel_type_display_name: response.channel.channel_type.name,
            channel_code: response.channel_code,
            display_name: response.channel.name,
            status: response.status,
            sort_order: response.channel.sort_order,
            plans: response.plans.into_iter().map(Into::into).collect(),
            credential_auth_modes: response.credential_auth_modes,
            allowed_upstream_domains: response.allowed_upstream_domains,
        }
    }
}

impl From<LlmProviderChannelTreeWireResponse> for LlmProviderChannelTreeResponse {
    fn from(response: LlmProviderChannelTreeWireResponse) -> Self {
        Self {
            llm_provider_code: response.llm_provider.code,
            display_name: response.llm_provider.name,
            sort_order: response.llm_provider.sort_order,
            channels: response.channels.into_iter().map(Into::into).collect(),
        }
    }
}

impl<'de> Deserialize<'de> for PartnerLlmAccountSubscriptionQuotaWindowStatusResponse {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        PartnerLlmAccountSubscriptionQuotaWindowStatusWireResponse::deserialize(deserializer)
            .map(Into::into)
    }
}

impl<'de> Deserialize<'de> for PartnerLlmAccountResponse {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        PartnerLlmAccountWireResponse::deserialize(deserializer).map(Into::into)
    }
}

impl<'de> Deserialize<'de> for LlmProviderChannelPlanResponse {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        LlmProviderChannelPlanWireResponse::deserialize(deserializer).map(Into::into)
    }
}

impl<'de> Deserialize<'de> for LlmProviderChannelResponse {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        LlmProviderChannelWireResponse::deserialize(deserializer).map(Into::into)
    }
}

impl<'de> Deserialize<'de> for LlmProviderChannelTreeResponse {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        LlmProviderChannelTreeWireResponse::deserialize(deserializer).map(Into::into)
    }
}

fn normalized_optional_filter(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_ascii_uppercase())
        .filter(|value| !value.is_empty())
}

fn validate_optional_error_code(value: Option<String>) -> PartnerClientResult<Option<String>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if !is_canonical_error_code(&value) {
        return Err(PartnerClientError::new(
            PartnerClientApiStatus::AccountErrorCodeFilterInvalid,
            "errorCode must be a canonical SCREAMING_SNAKE_CASE value",
        ));
    }
    Ok(Some(value))
}

fn normalized_optional_identifier(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkRouteResponse {
    pub route_key: String,
    pub partner_instance_id: String,
    pub subject_type: String,
    pub target: String,
    pub transport: NetworkTransportKind,
    pub state: CircuitState,
    pub health_epoch: u64,
    pub score: Option<f64>,
    pub effective_samples: u64,
    pub affected_requests: u64,
    pub independent_failures: u64,
    pub cooldown_until_millis: u64,
    pub trial_available: bool,
    pub connect_latency_millis: Option<u64>,
    pub last_failure: Option<primerouter_error_contract::FailureRecord>,
    pub policy_revision: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrgCustomChannelResponse {
    pub id: String,
    pub org_id: String,
    pub code: String,
    pub name: String,
    #[serde(default)]
    pub llm_provider_id: Option<String>,
    pub llm_provider_code: String,
    #[serde(default)]
    pub execution_config: Option<serde_json::Value>,
    #[serde(default)]
    pub allow_insecure_http: bool,
    #[serde(default)]
    pub auto_discover_models: bool,
    pub status: String,
    #[serde(default)]
    pub allowed_upstream_domains: Vec<String>,
    #[serde(default)]
    pub created_at: Option<serde_json::Value>,
    #[serde(default)]
    pub updated_at: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerByokAccountProvisionRequest {
    #[serde(default)]
    pub org_id: Option<String>,
    #[serde(default)]
    pub llm_provider_code: Option<String>,
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub channel_code: Option<String>,
    #[serde(default)]
    pub custom_channel_id: Option<String>,
    pub account_display_name: String,
    pub api_key: String,
    pub egress_source: primerouter_trust::PartnerAccountEgressSource,
    #[serde(default)]
    pub proxy_id: Option<String>,
    #[serde(default)]
    pub target_worker_name: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartnerByokAccountQuery {
    #[serde(default)]
    pub org_id: Option<String>,
    #[serde(default)]
    pub keyword: Option<String>,
    #[serde(default)]
    pub custom_channel_id: Option<String>,
}
