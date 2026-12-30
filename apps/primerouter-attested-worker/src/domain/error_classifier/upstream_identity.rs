//! Pure structural extraction of upstream error observations across HTTP,
//! SSE/WS, Google RPC, Anthropic, OpenAI, Codex, CPA, and OAuth refresh endpoints.
//!
//! All classification decisions are delegated to Relay-delivered per-channel
//! `domain::upstream_error_rules`; zero hardcoded classification rules live here.

use serde_json::Value;

use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error_classifier::decision::is_valid_upstream_error_code;
use crate::domain::upstream_error_rules::UpstreamErrorObservation;
use crate::domain::usage_receipt::UsageFormat;
use primerouter_compat_contract::WireProtocol;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum ObservationProtocol {
    Responses,
    Messages,
    Chat,
    Antigravity,
    Google,
    GoogleInteractions,
    OpenAiAudio,
    OpenAiFiles,
    Other,
}

impl ObservationProtocol {
    pub(crate) const fn from_endpoint(endpoint: AttestedWorkerProviderEndpoint) -> Self {
        use AttestedWorkerProviderEndpoint as Endpoint;
        match endpoint {
            Endpoint::OpenAiResponses
            | Endpoint::OpenAiAlphaSearch
            | Endpoint::OpenAiImagesGenerations
            | Endpoint::OpenAiImagesEdits
            | Endpoint::ChatGptCodexResponses => Self::Responses,
            Endpoint::ClaudeMessages => Self::Messages,
            Endpoint::OpenAiChatCompletions | Endpoint::OpenAiCompletions => Self::Chat,
            Endpoint::AntigravityStreamGenerateContent | Endpoint::AntigravityGenerateContent => {
                Self::Antigravity
            }
            Endpoint::GoogleGenerateContent | Endpoint::GoogleStreamGenerateContent => Self::Google,
            Endpoint::GoogleInteractions => Self::GoogleInteractions,
            Endpoint::OpenAiAudioSpeech
            | Endpoint::OpenAiAudioTranscriptions
            | Endpoint::OpenAiAudioTranslations => Self::OpenAiAudio,
            Endpoint::OpenAiFiles => Self::OpenAiFiles,
            Endpoint::OpenAiModels
            | Endpoint::GoogleModels
            | Endpoint::ChatGptWhamUsage
            | Endpoint::ClaudeModels
            | Endpoint::ClaudeOrganizations
            | Endpoint::ClaudeOauthUsage
            | Endpoint::AntigravityLoadCodeAssist
            | Endpoint::AntigravityFetchAvailableModels
            | Endpoint::AntigravityRetrieveUserQuotaSummary
            | Endpoint::AntigravityFetchUserInfo
            | Endpoint::AntigravityUserInfo => Self::Other,
        }
    }

    pub(crate) const fn from_wire_protocol(protocol: WireProtocol) -> Self {
        match protocol {
            WireProtocol::OpenAiResponses => Self::Responses,
            WireProtocol::AnthropicMessages => Self::Messages,
            WireProtocol::OpenAiChatCompletions => Self::Chat,
            WireProtocol::GeminiCcpa => Self::Antigravity,
        }
    }

    pub(crate) const fn into_upstream_protocol(self) -> UpstreamProtocol {
        match self {
            Self::Messages => UpstreamProtocol::Messages,
            Self::Chat => UpstreamProtocol::Chat,
            Self::Antigravity | Self::Google | Self::GoogleInteractions => {
                UpstreamProtocol::Antigravity
            }
            Self::Responses | Self::OpenAiAudio | Self::OpenAiFiles | Self::Other => {
                UpstreamProtocol::Responses
            }
        }
    }

    pub(crate) const fn usage_format(self) -> UsageFormat {
        match self {
            Self::Messages => UsageFormat::AnthropicMessages,
            Self::Responses => UsageFormat::OpenAiResponses,
            Self::Antigravity => UsageFormat::GoogleAntigravity,
            Self::OpenAiAudio => UsageFormat::OpenAiAudio,
            Self::OpenAiFiles => UsageFormat::OpenAiFiles,
            Self::Google => UsageFormat::Google,
            Self::GoogleInteractions => UsageFormat::GoogleInteractions,
            Self::Chat | Self::Other => UsageFormat::OpenAiChatCompletion,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum UpstreamProtocol {
    Responses,
    Messages,
    Chat,
    Antigravity,
}

impl UpstreamProtocol {
    pub(crate) const fn from_observation(protocol: ObservationProtocol) -> Self {
        protocol.into_upstream_protocol()
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Responses => "responses",
            Self::Messages => "messages",
            Self::Chat => "chat",
            Self::Antigravity => "antigravity",
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum CpaErrorKind {
    AccountSuspended,
    QuotaExceeded,
    PaymentRequired,
    RateLimited,
    ConcurrencyLimited,
    CredentialExpired,
    CredentialInvalid,
    CredentialRevoked,
    CredentialInvalidated,
    AuthFailed,
    PermissionDenied,
    ModelNotFound,
    ModelUnsupported,
    ModelAccessDenied,
    ServerOverloaded,
    ServerFailed,
    RegionUnavailable,
    ContentPolicyViolation,
    ContextLengthExceeded,
    RequestMalformed,
}

impl CpaErrorKind {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "account_suspended" => Some(Self::AccountSuspended),
            "quota_exceeded" => Some(Self::QuotaExceeded),
            "payment_required" => Some(Self::PaymentRequired),
            "rate_limited" => Some(Self::RateLimited),
            "concurrency_limited" => Some(Self::ConcurrencyLimited),
            "credential_expired" => Some(Self::CredentialExpired),
            "credential_invalid" => Some(Self::CredentialInvalid),
            "credential_revoked" => Some(Self::CredentialRevoked),
            "credential_invalidated" => Some(Self::CredentialInvalidated),
            "auth_failed" => Some(Self::AuthFailed),
            "permission_denied" => Some(Self::PermissionDenied),
            "model_not_found" => Some(Self::ModelNotFound),
            "model_unsupported" => Some(Self::ModelUnsupported),
            "model_access_denied" => Some(Self::ModelAccessDenied),
            "server_overloaded" => Some(Self::ServerOverloaded),
            "server_failed" => Some(Self::ServerFailed),
            "region_unavailable" => Some(Self::RegionUnavailable),
            "content_policy_violation" => Some(Self::ContentPolicyViolation),
            "context_length_exceeded" => Some(Self::ContextLengthExceeded),
            "request_malformed" => Some(Self::RequestMalformed),
            _ => None,
        }
    }
}

/// Lossless typed error fields extracted from canonical ABI v1 events or parsed
/// raw upstream JSON frames.
#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub(crate) struct CanonicalUpstreamError {
    pub(crate) http_status: Option<u16>,
    pub(crate) provider_code: Option<String>,
    pub(crate) provider_type: Option<String>,
    pub(crate) rpc_status: Option<String>,
    pub(crate) rpc_reasons: Vec<String>,
    pub(crate) message: Option<String>,
}

impl From<&primerouter_compat_contract::CanonicalUpstreamError> for CanonicalUpstreamError {
    fn from(value: &primerouter_compat_contract::CanonicalUpstreamError) -> Self {
        Self {
            http_status: value.http_status,
            provider_code: value.provider_code.clone(),
            provider_type: value.provider_type.clone(),
            rpc_status: value.rpc_status.clone(),
            rpc_reasons: value.rpc_reasons.clone(),
            message: (!value.message.trim().is_empty()).then(|| value.message.clone()),
        }
    }
}

/// Pure structural observation extracted from an upstream HTTP, SSE/WS, or OAuth
/// refresh error response before evaluating Relay-configured channel rules.
#[derive(Debug, Clone)]
pub(crate) struct ExtractedUpstreamError {
    pub(crate) http_status: Option<u16>,
    pub(crate) cpa_error_kind: Option<CpaErrorKind>,
    pub(crate) identifiers: Vec<String>,
    pub(crate) rpc_status: Option<String>,
    pub(crate) rpc_reasons: Vec<String>,
    pub(crate) searchable_message: String,
    pub(crate) has_details_model: bool,
    pub(crate) upstream_error_code: Option<String>,
    pub(crate) description: Option<String>,
}

impl ExtractedUpstreamError {
    pub(crate) fn as_observation(&self) -> UpstreamErrorObservation<'_> {
        UpstreamErrorObservation {
            http_status: self.http_status,
            cpa_error_kind: self.cpa_error_kind,
            identifiers: &self.identifiers,
            rpc_status: self.rpc_status.as_deref(),
            rpc_reasons: &self.rpc_reasons,
            searchable_message: &self.searchable_message,
            has_details_model: self.has_details_model,
        }
    }
}

fn unwrap_json_error_value(value: &Value) -> &Value {
    if let Some(items) = value.as_array() {
        if let Some(found) = items.iter().find(|item| {
            item.get("error").is_some_and(|v| !v.is_null())
                || item.pointer("/response/error").is_some_and(|v| !v.is_null())
                || item.pointer("/body/error").is_some_and(|v| !v.is_null())
        }) {
            return found;
        }
        if let Some(first) = items.first() {
            return first;
        }
    }
    value
}

pub(crate) fn extract_http_observation(
    status: u16,
    body: &str,
    cpa_error_kind: Option<CpaErrorKind>,
) -> ExtractedUpstreamError {
    let parsed_raw = serde_json::from_str::<Value>(body).ok();
    let parsed_json = parsed_raw.as_ref().map(unwrap_json_error_value);
    let rpc_reasons = parsed_json
        .map(google_rpc_detail_reasons)
        .unwrap_or_default();
    let rpc_status = parsed_json.and_then(extract_rpc_status_from_value);
    let extracted_messages = parsed_json
        .map(extract_messages_from_value)
        .unwrap_or_default();

    let mut identifiers = Vec::new();
    if let Some(value) = parsed_json {
        extend_unique_identifiers(&mut identifiers, upstream_error_identifiers_from_value(value));
    }
    for message in &extracted_messages {
        extend_unique_identifiers(&mut identifiers, bracketed_message_identifiers(message));
    }

    let searchable_message = if extracted_messages.is_empty() {
        body.to_string()
    } else {
        extracted_messages.join("\n")
    };
    let has_details_model = parsed_json.is_some_and(has_details_model_value);
    let upstream_error_code = parsed_json
        .and_then(extract_upstream_error_code_from_value)
        .or_else(|| {
            extracted_messages
                .iter()
                .flat_map(|message| bracketed_message_identifiers(message))
                .next()
        });

    ExtractedUpstreamError {
        http_status: Some(status),
        cpa_error_kind,
        identifiers,
        rpc_status,
        rpc_reasons,
        searchable_message,
        has_details_model,
        upstream_error_code,
        description: None,
    }
}

pub(crate) fn extract_stream_event_observation(
    raw_frame: &str,
    canonical: Option<&CanonicalUpstreamError>,
    http_status_hint: Option<u16>,
) -> ExtractedUpstreamError {
    let parsed_raw = serde_json::from_str::<Value>(raw_frame).ok();
    let parsed_json = parsed_raw.as_ref().map(unwrap_json_error_value);
    let extracted = canonical
        .cloned()
        .or_else(|| parsed_json.map(extract_canonical_error_from_value))
        .unwrap_or_default();
    let effective_status = http_status_hint.or(extracted.http_status);

    let mut rpc_reasons = Vec::new();
    for reason in &extracted.rpc_reasons {
        push_unique_ci(&mut rpc_reasons, reason.trim());
    }
    if let Some(value) = parsed_json {
        for reason in google_rpc_detail_reasons(value) {
            push_unique_ci(&mut rpc_reasons, reason.trim());
        }
    }
    let rpc_status = extracted
        .rpc_status
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| parsed_json.and_then(extract_rpc_status_from_value));

    let mut extracted_messages = Vec::new();
    if let Some(message) = extracted
        .message
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        push_unique_exact(&mut extracted_messages, message);
    }
    if let Some(value) = parsed_json {
        for message in extract_messages_from_value(value) {
            push_unique_exact(&mut extracted_messages, &message);
        }
    }

    let mut identifiers = completion_event_error_identifiers(
        extracted.provider_code.as_deref(),
        extracted.provider_type.as_deref(),
        extracted.message.as_deref(),
    );
    if let Some(value) = parsed_json {
        extend_unique_identifiers(&mut identifiers, upstream_error_identifiers_from_value(value));
    }
    for reason in &rpc_reasons {
        extend_unique_identifiers(&mut identifiers, exact_error_identifiers([Some(reason.as_str())]));
    }
    if let Some(status_str) = rpc_status.as_deref() {
        extend_unique_identifiers(&mut identifiers, exact_error_identifiers([Some(status_str)]));
    }
    for message in &extracted_messages {
        extend_unique_identifiers(&mut identifiers, bracketed_message_identifiers(message));
    }

    let searchable_message = if extracted_messages.is_empty() {
        raw_frame.to_string()
    } else {
        extracted_messages.join("\n")
    };
    let has_details_model = parsed_json.is_some_and(has_details_model_value);
    let upstream_error_code = first_valid_code([
        extracted.provider_code.as_deref(),
        extracted.provider_type.as_deref(),
    ])
    .or_else(|| {
        rpc_reasons
            .iter()
            .map(String::as_str)
            .find_map(valid_code_owned)
    })
    .or_else(|| rpc_status.as_deref().and_then(valid_code_owned))
    .or_else(|| {
        completion_event_upstream_error_code(
            extracted.provider_code.as_deref(),
            extracted.provider_type.as_deref(),
            extracted.message.as_deref(),
        )
    })
    .or_else(|| parsed_json.and_then(extract_upstream_error_code_from_value));

    ExtractedUpstreamError {
        http_status: effective_status,
        cpa_error_kind: None,
        identifiers,
        rpc_status,
        rpc_reasons,
        searchable_message,
        has_details_model,
        upstream_error_code,
        description: None,
    }
}

pub(crate) fn extract_oauth_refresh_observation(
    status: u16,
    body: &str,
    cpa_error_kind: Option<CpaErrorKind>,
) -> ExtractedUpstreamError {
    let parsed_raw = serde_json::from_str::<Value>(body).ok();
    let parsed_json = parsed_raw.as_ref().map(unwrap_json_error_value);
    let description = parsed_json.and_then(|value| {
        [
            "/error/description",
            "/error/message",
            "/detail/message",
            "/error_description",
            "/message",
        ]
        .into_iter()
        .find_map(|path| {
            value
                .pointer(path)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty() && v.len() <= 1024)
        })
        .map(str::to_string)
    });

    let rpc_reasons = parsed_json
        .map(google_rpc_detail_reasons)
        .unwrap_or_default();
    let rpc_status = parsed_json.and_then(extract_rpc_status_from_value);
    let extracted_messages = parsed_json
        .map(extract_messages_from_value)
        .unwrap_or_default();

    let mut identifiers = Vec::new();
    if let Some(value) = parsed_json {
        extend_unique_identifiers(&mut identifiers, upstream_error_identifiers_from_value(value));
    }
    if let Some(desc) = description.as_deref() {
        extend_unique_identifiers(&mut identifiers, exact_error_identifiers([Some(desc)]));
    }
    for message in &extracted_messages {
        extend_unique_identifiers(&mut identifiers, bracketed_message_identifiers(message));
    }

    let searchable_message = if extracted_messages.is_empty() {
        body.to_string()
    } else {
        extracted_messages.join("\n")
    };
    let has_details_model = parsed_json.is_some_and(has_details_model_value);
    let oauth_code = parsed_json.and_then(|value| {
        [
            "/detail/code",
            "/error/code",
            "/error/type",
            "/error",
            "/code",
            "/type",
        ]
        .into_iter()
        .find_map(|path| {
            value
                .pointer(path)
                .and_then(Value::as_str)
                .and_then(valid_code_owned)
        })
    });
    let upstream_error_code =
        oauth_code.or_else(|| parsed_json.and_then(extract_upstream_error_code_from_value));

    ExtractedUpstreamError {
        http_status: Some(status),
        cpa_error_kind,
        identifiers,
        rpc_status,
        rpc_reasons,
        searchable_message,
        has_details_model,
        upstream_error_code,
        description,
    }
}

pub(crate) fn completion_event_upstream_error_code(
    code: Option<&str>,
    error_type: Option<&str>,
    message: Option<&str>,
) -> Option<String> {
    first_valid_code([code, error_type]).or_else(|| {
        message
            .into_iter()
            .flat_map(bracketed_message_identifiers)
            .next()
    })
}

fn extract_canonical_error_from_value(value: &Value) -> CanonicalUpstreamError {
    let error = value
        .get("error")
        .filter(|v| !v.is_null())
        .or_else(|| value.pointer("/response/error").filter(|v| !v.is_null()))
        .or_else(|| value.pointer("/body/error").filter(|v| !v.is_null()));
    let provider_code = error
        .and_then(|v| v.get("code"))
        .or_else(|| value.get("code"))
        .or_else(|| value.pointer("/response/incomplete_details/reason"))
        .or_else(|| value.pointer("/incomplete_details/reason"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    let provider_type = error
        .and_then(|v| v.get("type"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    let message = error
        .and_then(|v| v.get("message"))
        .and_then(Value::as_str)
        .or_else(|| value.get("message").and_then(Value::as_str))
        .map(str::to_string);
    let rpc_reasons = google_rpc_detail_reasons(value);
    let rpc_status = error
        .and_then(|v| v.get("status"))
        .or_else(|| value.get("status"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    let http_status = error
        .and_then(|v| v.get("status"))
        .or_else(|| value.get("status"))
        .and_then(Value::as_u64)
        .or_else(|| {
            error
                .and_then(|v| v.get("code"))
                .or_else(|| value.get("code"))
                .and_then(Value::as_u64)
        })
        .and_then(|v| u16::try_from(v).ok())
        .filter(|code| (100..=599).contains(code));
    CanonicalUpstreamError {
        http_status,
        provider_code,
        provider_type,
        rpc_status,
        rpc_reasons,
        message,
    }
}

fn extract_upstream_error_code_from_value(value: &Value) -> Option<String> {
    let candidates = [
        value.pointer("/error/details/error_code"),
        value.pointer("/body/error/details/error_code"),
        value.pointer("/response/error/details/error_code"),
        value.pointer("/detail/code"),
        value.pointer("/body/detail/code"),
        value.pointer("/error/code"),
        value.pointer("/error/type"),
        value.pointer("/response/error/code"),
        value.pointer("/response/error/type"),
        value.get("code"),
        value.get("error"),
    ];
    if let Some(code) = candidates
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find_map(valid_code_owned)
    {
        return Some(code);
    }
    if let Some(reason) = google_rpc_detail_reasons(value)
        .into_iter()
        .find_map(|reason| valid_code_owned(&reason))
    {
        return Some(reason);
    }
    [
        value.pointer("/error/status"),
        value.pointer("/body/error/status"),
        value.pointer("/response/error/status"),
        value.get("status"),
    ]
    .into_iter()
    .flatten()
    .filter_map(Value::as_str)
    .find_map(valid_code_owned)
}

fn extract_rpc_status_from_value(value: &Value) -> Option<String> {
    [
        "/error/status",
        "/body/error/status",
        "/response/error/status",
        "/status",
    ]
    .into_iter()
    .find_map(|path| {
        value
            .pointer(path)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|status| !status.is_empty())
            .map(str::to_string)
    })
}

fn extract_messages_from_value(value: &Value) -> Vec<String> {
    let mut messages = Vec::new();
    for path in [
        "/error/message",
        "/body/error/message",
        "/response/error/message",
        "/error/description",
        "/detail/message",
        "/body/detail/message",
        "/error_description",
        "/message",
        "/body/message",
        "/detail",
        "/body/detail",
    ] {
        if let Some(text) = value
            .pointer(path)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            push_unique_exact(&mut messages, text);
        }
    }
    messages
}

fn has_details_model_value(value: &Value) -> bool {
    [
        value.pointer("/error/details"),
        value.pointer("/body/error/details"),
        value.pointer("/response/error/details"),
    ]
    .into_iter()
    .flatten()
    .any(|details| {
        details
            .get("model")
            .and_then(Value::as_str)
            .is_some_and(|model| !model.trim().is_empty())
    })
}

fn google_rpc_detail_reasons(value: &Value) -> Vec<String> {
    let mut reasons = Vec::new();
    for path in [
        "/error/details",
        "/body/error/details",
        "/response/error/details",
        "/details",
    ] {
        let Some(details) = value.pointer(path).and_then(Value::as_array) else {
            continue;
        };
        for detail in details {
            if let Some(reason) = detail
                .get("reason")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|reason| !reason.is_empty())
            {
                push_unique_ci(&mut reasons, reason);
            }
        }
    }
    reasons
}

fn upstream_error_identifiers_from_value(value: &Value) -> Vec<String> {
    let mut identifiers = exact_error_identifiers([
        value.pointer("/detail/code").and_then(Value::as_str),
        value.pointer("/body/detail/code").and_then(Value::as_str),
        value
            .pointer("/error/details/error_code")
            .and_then(Value::as_str),
        value
            .pointer("/body/error/details/error_code")
            .and_then(Value::as_str),
        value
            .pointer("/response/error/details/error_code")
            .and_then(Value::as_str),
        value.pointer("/error/code").and_then(Value::as_str),
        value.pointer("/error/type").and_then(Value::as_str),
        value
            .pointer("/response/error/code")
            .and_then(Value::as_str),
        value
            .pointer("/response/error/type")
            .and_then(Value::as_str),
        value.get("code").and_then(Value::as_str),
        value.get("type").and_then(Value::as_str),
        value.get("error").and_then(Value::as_str),
    ]);
    for reason in google_rpc_detail_reasons(value) {
        extend_unique_identifiers(
            &mut identifiers,
            exact_error_identifiers([Some(reason.as_str())]),
        );
    }
    for path in [
        "/error/status",
        "/body/error/status",
        "/response/error/status",
        "/status",
    ] {
        if let Some(status) = value.pointer(path).and_then(Value::as_str) {
            extend_unique_identifiers(&mut identifiers, exact_error_identifiers([Some(status)]));
        }
    }
    identifiers
}

fn completion_event_error_identifiers(
    code: Option<&str>,
    error_type: Option<&str>,
    message: Option<&str>,
) -> Vec<String> {
    let mut identifiers = exact_error_identifiers([code, error_type]);
    if let Some(message) = message {
        extend_unique_identifiers(&mut identifiers, bracketed_message_identifiers(message));
    }
    identifiers
}

fn bracketed_message_identifiers(message: &str) -> Vec<String> {
    message
        .split_ascii_whitespace()
        .filter_map(|token| {
            let identifier = token.strip_prefix('[')?.strip_suffix(']')?;
            valid_code_owned(identifier)
        })
        .collect()
}

fn exact_error_identifiers<const N: usize>(values: [Option<&str>; N]) -> Vec<String> {
    let mut identifiers = Vec::new();
    for value in values.into_iter().flatten() {
        let trimmed = value.trim();
        if is_valid_upstream_error_code(trimmed) {
            push_unique_ci(&mut identifiers, trimmed);
        }
    }
    identifiers
}

fn first_valid_code<const N: usize>(values: [Option<&str>; N]) -> Option<String> {
    values.into_iter().flatten().find_map(valid_code_owned)
}

fn valid_code_owned(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    is_valid_upstream_error_code(trimmed).then(|| trimmed.to_string())
}

fn extend_unique_identifiers(target: &mut Vec<String>, additions: Vec<String>) {
    for candidate in additions {
        push_unique_ci(target, &candidate);
    }
}

fn push_unique_ci(target: &mut Vec<String>, candidate: &str) {
    if candidate.is_empty() {
        return;
    }
    if !target
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(candidate))
    {
        target.push(candidate.to_string());
    }
}

fn push_unique_exact(target: &mut Vec<String>, candidate: &str) {
    if candidate.is_empty() {
        return;
    }
    if !target.iter().any(|existing| existing == candidate) {
        target.push(candidate.to_string());
    }
}
