//! ABI v1 configuration, endpoint resolution, and auxiliary operations
//! (`config.validate`, `config.reset_scope`, `config.resolve_endpoint`,
//! `aux.images`, `aux.search`, `aux.observe`).
use crate::{
    context::{BindingContext, SessionAnchor},
    operation::Operation,
    protocol::{ChannelKind, ClientSurface, PlatformKey, ProviderId},
    source::SourceText,
    transport::{ConfiguredTransport, WireHeader},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const CONFIG_VALIDATE: &str = "config.validate";
pub const CONFIG_RESET_SCOPE: &str = "config.reset_scope";
pub const CONFIG_RESOLVE_ENDPOINT: &str = "config.resolve_endpoint";
pub const AUX_IMAGES: &str = "aux.images";
pub const AUX_SEARCH: &str = "aux.search";
pub const AUX_OBSERVE: &str = "aux.observe";

// -----------------------------------------------------------------------------
// #1 config.validate
// -----------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfigValidateInput {}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfigValidationReport {
    pub bundle_set_id: String,
    pub profile_count: u32,
    pub schema_profile_count: u32,
    pub transport_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aux_config_sha256: Option<String>,
}

/// Operation #1: `config.validate` — validates auto-bound static bundle & schema once at load time.
pub struct ConfigValidate;
impl Operation for ConfigValidate {
    const NAME: &'static str = CONFIG_VALIDATE;
    type Input = ConfigValidateInput;
    type Output = ConfigValidationReport;
}

// -----------------------------------------------------------------------------
// #2 config.reset_scope
// -----------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResetScopeInput {
    pub scope_id: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResetScopeOutput {}

/// Operation #2: `config.reset_scope` — resets per-case counters/caches inside a pooled WASM session.
pub struct ResetScope;
impl Operation for ResetScope {
    const NAME: &'static str = CONFIG_RESET_SCOPE;
    type Input = ResetScopeInput;
    type Output = ResetScopeOutput;
}

// -----------------------------------------------------------------------------
// #3 config.resolve_endpoint
// -----------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuxiliaryOperation {
    OAuthRefresh,
    OAuthProfile,
    OAuthRoles,
    OAuthBenefitsProfile,
    OAuthUsage,
    OAuthBenefitsUsage,
    ResetCredits,
    ResetConsume,
    Subscriptions,
    Models,
    Organizations,
    CodexWhamUsage,
    AlphaSearch,
    ImagesGenerations,
    ImagesEdits,
    Userinfo,
    LoadCodeAssist,
    FetchAvailableModels,
    FetchUserInfo,
    RetrieveUserQuotaSummary,
    WebSearch,
    ResponsesHttp,
    ResponsesWebSocket,
    ResponsesCompact,
    Messages,
    CountTokens,
    StreamGenerateContent,
    GenerateContent,
}

impl AuxiliaryOperation {
    pub fn parse_bundle_op(raw: &str) -> Option<Self> {
        match raw.trim() {
            "oauth_refresh" => Some(Self::OAuthRefresh),
            "oauth_profile" => Some(Self::OAuthProfile),
            "oauth_roles" => Some(Self::OAuthRoles),
            "oauth_benefits_profile" => Some(Self::OAuthBenefitsProfile),
            "oauth_usage" => Some(Self::OAuthUsage),
            "oauth_benefits_usage" => Some(Self::OAuthBenefitsUsage),
            "reset_credits" => Some(Self::ResetCredits),
            "reset_consume" => Some(Self::ResetConsume),
            "subscriptions" => Some(Self::Subscriptions),
            "models" => Some(Self::Models),
            "organizations" => Some(Self::Organizations),
            "oauth" => Some(Self::CodexWhamUsage),
            "alpha_search" => Some(Self::AlphaSearch),
            "images_generations" | "images_generations_http" => Some(Self::ImagesGenerations),
            "images_edits" | "images_edits_http" => Some(Self::ImagesEdits),
            "userinfo" => Some(Self::Userinfo),
            "load_code_assist" => Some(Self::LoadCodeAssist),
            "fetch_available_models" => Some(Self::FetchAvailableModels),
            "fetch_user_info" => Some(Self::FetchUserInfo),
            "retrieve_user_quota_summary" => Some(Self::RetrieveUserQuotaSummary),
            "web_search" => Some(Self::WebSearch),
            "responses_http" => Some(Self::ResponsesHttp),
            "responses_websocket" => Some(Self::ResponsesWebSocket),
            "responses_compact" => Some(Self::ResponsesCompact),
            "messages" => Some(Self::Messages),
            "count_tokens" => Some(Self::CountTokens),
            "stream_generate_content" => Some(Self::StreamGenerateContent),
            "generate_content" => Some(Self::GenerateContent),
            _ => None,
        }
    }

    /// Bundle profile selector `operation` string for this operation on `channel`.
    pub const fn bundle_profile_op(self, channel: ChannelKind) -> &'static str {
        match (channel, self) {
            (ChannelKind::Codex, Self::CodexWhamUsage | Self::OAuthUsage) => "oauth",
            (ChannelKind::Codex, Self::ImagesGenerations) => "images_generations_http",
            (ChannelKind::Codex, Self::ImagesEdits) => "images_edits_http",
            (_, Self::OAuthRefresh) => "oauth_refresh",
            (_, Self::OAuthProfile) => "oauth_profile",
            (_, Self::OAuthRoles) => "oauth_roles",
            (_, Self::OAuthBenefitsProfile) => "oauth_benefits_profile",
            (_, Self::OAuthUsage | Self::CodexWhamUsage) => "oauth_usage",
            (_, Self::OAuthBenefitsUsage) => "oauth_benefits_usage",
            (_, Self::ResetCredits) => "reset_credits",
            (_, Self::ResetConsume) => "reset_consume",
            (_, Self::Subscriptions) => "subscriptions",
            (_, Self::Models) => "models",
            (_, Self::Organizations) => "organizations",
            (_, Self::AlphaSearch) => "alpha_search",
            (_, Self::ImagesGenerations) => "images_generations",
            (_, Self::ImagesEdits) => "images_edits",
            (_, Self::Userinfo) => "userinfo",
            (_, Self::LoadCodeAssist) => "load_code_assist",
            (_, Self::FetchAvailableModels) => "fetch_available_models",
            (_, Self::FetchUserInfo) => "fetch_user_info",
            (_, Self::RetrieveUserQuotaSummary) => "retrieve_user_quota_summary",
            (_, Self::WebSearch) => "web_search",
            (_, Self::ResponsesHttp) => "responses_http",
            (_, Self::ResponsesWebSocket) => "responses_websocket",
            (_, Self::ResponsesCompact) => "responses_compact",
            (_, Self::Messages) => "messages",
            (_, Self::CountTokens) => "count_tokens",
            (_, Self::StreamGenerateContent) => "stream_generate_content",
            (_, Self::GenerateContent) => "generate_content",
        }
    }

    /// `subscriptionEndpoints[provider][channel][key]` lookup key for this operation.
    pub const fn subscription_endpoint_key(self, channel: ChannelKind) -> &'static str {
        match (channel, self) {
            (ChannelKind::Codex, Self::CodexWhamUsage | Self::OAuthUsage) => "oauth_usage",
            (ChannelKind::ClaudeOauth, Self::OAuthBenefitsProfile) => "oauth_profile",
            (_, Self::OAuthRefresh) => "oauth_refresh",
            (_, Self::OAuthProfile) => "oauth_profile",
            (_, Self::OAuthRoles) => "oauth_roles",
            (_, Self::OAuthBenefitsProfile) => "oauth_benefits_profile",
            (_, Self::OAuthUsage | Self::CodexWhamUsage) => "oauth_usage",
            (_, Self::OAuthBenefitsUsage) => "oauth_benefits_usage",
            (_, Self::ResetCredits) => "reset_credits",
            (_, Self::ResetConsume) => "reset_consume",
            (_, Self::Subscriptions) => "subscriptions",
            (_, Self::Models) => "models",
            (_, Self::Organizations) => "organizations",
            (_, Self::AlphaSearch) => "alpha_search",
            (_, Self::ImagesGenerations) => "images_generations",
            (_, Self::ImagesEdits) => "images_edits",
            (_, Self::Userinfo) => "userinfo",
            (_, Self::LoadCodeAssist) => "load_code_assist",
            (_, Self::FetchAvailableModels) => "fetch_available_models",
            (_, Self::FetchUserInfo) => "fetch_user_info",
            (_, Self::RetrieveUserQuotaSummary) => "retrieve_user_quota_summary",
            (_, Self::WebSearch) => "web_search",
            (_, Self::ResponsesHttp) => "responses_http",
            (_, Self::ResponsesWebSocket) => "responses_websocket",
            (_, Self::ResponsesCompact) => "responses_compact",
            (_, Self::Messages) => "messages",
            (_, Self::CountTokens) => "count_tokens",
            (_, Self::StreamGenerateContent) => "stream_generate_content",
            (_, Self::GenerateContent) => "generate_content",
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EndpointParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_query: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionAnchor>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OAuthClientConfig {
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorize_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResolveEndpointInput {
    pub provider: ProviderId,
    pub channel: ChannelKind,
    pub operation: AuxiliaryOperation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<ClientSurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<PlatformKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub params: EndpointParams,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResolvedEndpoint {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth_client: Option<OAuthClientConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<ConfiguredTransport>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub static_headers: Vec<WireHeader>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub responses_path: Option<String>,
}

/// Operation #3: `config.resolve_endpoint` — single-call endpoint, OAuth client, transport, and static headers resolver.
pub struct ResolveEndpoint;
impl Operation for ResolveEndpoint {
    const NAME: &'static str = CONFIG_RESOLVE_ENDPOINT;
    type Input = ResolveEndpointInput;
    type Output = ResolvedEndpoint;
}

// -----------------------------------------------------------------------------
// #16 aux.images
// -----------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageAction {
    Generate,
    Edit,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImageMultipartPart<Body = SourceText> {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    pub data: Body,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "op",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields,
    bound(deserialize = "Body: Deserialize<'de>")
)]
pub enum ImagesOpInput<Body = SourceText> {
    Prepare {
        action: ImageAction,
        model: String,
        session: SessionAnchor,
        body: Body,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        multipart_parts: Vec<ImageMultipartPart<Body>>,
    },
    Response {
        action: ImageAction,
        stream: bool,
        content: String,
    },
    ExtractInput {
        body: Body,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "op",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ImagesOpOutput<Body = SourceText> {
    Prepared {
        body: Body,
        stream_requested: bool,
    },
    Response {
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content_type: Option<String>,
    },
    ExtractedInput {
        value: Value,
    },
}

/// Operation #16: `aux.images` — image request preparation, response normalization, and input extraction.
pub struct AuxImages;
impl Operation for AuxImages {
    const NAME: &'static str = AUX_IMAGES;
    type Input = ImagesOpInput;
    type Output = ImagesOpOutput;
}

// -----------------------------------------------------------------------------
// #17 aux.search
// -----------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    Native,
    HostedWebSearch,
    AntigravityWebSearch,
    ClaudeWebSearch,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SearchResultItem {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "ref_id")]
    pub ref_id: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "op",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SearchOpInput<Body = SourceText> {
    Prepare {
        mode: SearchMode,
        #[serde(default)]
        binding: BindingContext,
        session: SessionAnchor,
        body: Body,
    },
    Response {
        body: Body,
    },
    Finalize {
        body: Body,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "op",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SearchOpOutput<Body = SourceText> {
    Body {
        body: Body,
    },
    NormalizedSearch {
        output: String,
        results: Vec<SearchResultItem>,
    },
}

/// Operation #17: `aux.search` — standalone web search request/response/finalization bridge.
pub struct AuxSearch;
impl Operation for AuxSearch {
    const NAME: &'static str = AUX_SEARCH;
    type Input = SearchOpInput;
    type Output = SearchOpOutput;
}

// -----------------------------------------------------------------------------
// #18 aux.observe
// -----------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VendorQuotaSource {
    CodexWham,
    ClaudeOAuth,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitTargetKind {
    Account,
    Model,
    ModelFamily,
    Capability,
    ModelCapability,
    ModelGroup,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaWindowStatus {
    Ok,
    Warning,
    Exhausted,
}

impl QuotaWindowStatus {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "exhausted" | "rejected" => Some(Self::Exhausted),
            "warning" | "allowed_warning" => Some(Self::Warning),
            "ok" | "allowed" => Some(Self::Ok),
            _ => None,
        }
    }
}

/// Scoped rate-limit target aligned 1:1 with `upstream_failure.proto`'s `RateLimitTarget`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RateLimitTargetObservation {
    pub target_kind: LimitTargetKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_key: String,
    #[serde(default)]
    pub retry_at_unix_millis: u64,
}

/// Structured quota-window telemetry aligned 1:1 with `upstream_failure.proto`'s `QuotaWindowSnapshot`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuotaWindowSnapshot {
    pub window_code: String,
    pub target_kind: LimitTargetKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_key: String,
    pub status: QuotaWindowStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_exceeded: Option<bool>,
    #[serde(default)]
    pub reset_at_unix_millis: u64,
    #[serde(default)]
    pub authoritative: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_limit_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_model_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_detail_json: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModerationProjectionMode {
    Body,
    RequestJson,
    ContentValue,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModerationTextPart {
    pub source_path: String,
    pub claimed_role: String,
    pub text: String,
    pub start_char: usize,
    pub end_char: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModerationImage<Body = SourceText> {
    pub source: Body,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubscriptionStatusObservation {
    pub active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub will_renew: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_unix: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renewal_at_unix: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "probe",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum AccountProbeKind {
    Benefits {
        usage: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        details: Option<Value>,
        now_unix_seconds: u64,
    },
    ResetRequest {
        operation_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        credit_id: Option<String>,
    },
    ResetOutcome {
        status: u16,
        body: Value,
    },
    ProfileTier {
        body: Value,
    },
    NormalizeTier {
        tier: String,
    },
    Subscription {
        body: Value,
        expected_plan: String,
    },
    SubscriptionHeaders,
    CodexModelsManifest {
        body: String,
    },
    ModelCapabilitySnapshot {
        body: String,
        observed_at_unix_seconds: u64,
        source: String,
        endpoints: Vec<String>,
    },
    ResponseText {
        body: String,
    },
    LoadCodeAssistBody,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "op",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields,
    bound(deserialize = "Body: Deserialize<'de>")
)]
pub enum ObserveOpInput<Body = SourceText> {
    ExtractVendorQuotaSnapshot {
        source: VendorQuotaSource,
        body: String,
        now_unix_millis: u64,
    },
    ModerationProject {
        mode: ModerationProjectionMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<Body>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<Value>,
        #[serde(default)]
        source_path: String,
        #[serde(default)]
        role: String,
    },
    ModerationDecision {
        body: String,
    },
    AccountProbe {
        provider: ProviderId,
        kind: AccountProbeKind,
    },
    FilterResponseHeaders {
        provider: ProviderId,
        channel: ChannelKind,
        headers: Vec<WireHeader>,
    },
    AnalyzeRateLimitResponse {
        provider: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channel: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        status_code: u16,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        headers: Vec<WireHeader>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        body: String,
        now_unix_millis: u64,
    },
    ExtractRateLimitHeaders {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        headers: Vec<WireHeader>,
        now_unix_millis: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "op",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ObserveOpOutput<Body = SourceText> {
    VendorQuotaSnapshot {
        windows: Vec<QuotaWindowSnapshot>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account_tier: Option<String>,
    },
    ModerationProjected {
        text: Vec<ModerationTextPart>,
        images: Vec<ModerationImage<Body>>,
    },
    ModerationDecision {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        decision: Option<Value>,
    },
    AccountJson {
        value: Value,
    },
    AccountText {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    AccountHeaders {
        headers: Vec<WireHeader>,
    },
    SubscriptionStatus {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<SubscriptionStatusObservation>,
    },
    FilteredResponseHeaders {
        headers: Vec<WireHeader>,
    },
    RateLimitAnalysis {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        limit_targets: Vec<RateLimitTargetObservation>,
        #[serde(default)]
        primary_retry_at_unix_millis: u64,
        #[serde(default)]
        transient_rate_limit: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        quota_windows: Vec<QuotaWindowSnapshot>,
        #[serde(default)]
        quota_windows_authoritative: bool,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        client_rate_limit_headers: BTreeMap<String, String>,
    },
    RateLimitHeaders {
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        client_rate_limit_headers: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        quota_windows: Vec<QuotaWindowSnapshot>,
        #[serde(default)]
        authoritative: bool,
    },
}

/// Operation #18: `aux.observe` — vendor quota snapshots, rate-limit response/header observation, moderation projection, account probes, and response header filtering.
pub struct AuxObserve;
impl Operation for AuxObserve {
    const NAME: &'static str = AUX_OBSERVE;
    type Input = ObserveOpInput;
    type Output = ObserveOpOutput;
}
