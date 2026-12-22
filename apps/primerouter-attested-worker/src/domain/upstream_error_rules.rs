use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, OnceLock, RwLock};

use primerouter_error_contract::ErrorCause;
use primerouter_trust::PartnerCredentialAuthMode;
use regex::Regex;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::domain::error::{
    AttestedWorkerApiStatus, AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::error_classifier::{
    AccountFailureEffect, CpaErrorKind, FailureDisposition, StatusPolicy,
};

pub(crate) const UPSTREAM_ERROR_RULES_CAPABILITIES: &[&str] = &["upstream-error-rules-v1"];

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Deserialize)]
pub(crate) enum RuleSurface {
    #[serde(rename = "HTTP")]
    Http,
    #[serde(rename = "SSE_EVENT")]
    SseEvent,
    #[serde(rename = "OAUTH_REFRESH")]
    OAuthRefresh,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct UpstreamErrorObservation<'a> {
    pub(crate) http_status: Option<u16>,
    pub(crate) cpa_error_kind: Option<CpaErrorKind>,
    pub(crate) identifiers: &'a [String],
    pub(crate) rpc_status: Option<&'a str>,
    pub(crate) rpc_reasons: &'a [String],
    pub(crate) searchable_message: &'a str,
    pub(crate) has_details_model: bool,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) struct MatchedRuleAction {
    pub(crate) api_status: AttestedWorkerApiStatus,
    pub(crate) policy: StatusPolicy,
}

#[derive(Debug)]
pub(crate) struct ActiveUpstreamErrorRules {
    pub(crate) revision: u64,
    pub(crate) payload_sha256: String,
    channels: Vec<CompiledChannelRules>,
    by_channel_id: HashMap<String, usize>,
    by_provider_channel: HashMap<(String, String), usize>,
}

#[derive(Debug)]
struct CompiledChannelRules {
    rules: Vec<CompiledRule>,
}

#[derive(Debug)]
struct CompiledRule {
    enabled: bool,
    surfaces: Vec<RuleSurface>,
    auth_modes: Vec<PartnerCredentialAuthMode>,
    matcher: CompiledMatcher,
    action: MatchedRuleAction,
}

#[derive(Debug)]
struct CompiledMatcher {
    http_statuses: Vec<u16>,
    http_statuses_exclude: Vec<u16>,
    cpa_error_kinds: Vec<CpaErrorKind>,
    identifiers_any: Vec<String>,
    identifiers_none: Vec<String>,
    rpc_statuses_any: Vec<String>,
    rpc_reasons_any: Vec<String>,
    message_contains_any_lower: Vec<String>,
    message_contains_all_lower: Vec<String>,
    message_regex: Option<Regex>,
    requires_details_model: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpstreamErrorRulesDocument {
    schema_version: u32,
    channels: Vec<ChannelErrorRulesDocument>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChannelErrorRulesDocument {
    channel_id: String,
    provider_code: String,
    channel_code: String,
    rules: Vec<UpstreamErrorRuleDocument>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpstreamErrorRuleDocument {
    rule_key: String,
    name: String,
    enabled: bool,
    priority: i32,
    surfaces: Vec<RuleSurface>,
    #[serde(default)]
    auth_modes: Vec<String>,
    matcher: UpstreamErrorMatcherDocument,
    action: UpstreamErrorActionDocument,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpstreamErrorMatcherDocument {
    #[serde(default)]
    http_statuses: Vec<u16>,
    #[serde(default)]
    http_statuses_exclude: Vec<u16>,
    #[serde(default)]
    cpa_error_kinds: Vec<String>,
    #[serde(default)]
    identifiers_any: Vec<String>,
    #[serde(default)]
    identifiers_none: Vec<String>,
    #[serde(default)]
    rpc_statuses_any: Vec<String>,
    #[serde(default)]
    rpc_reasons_any: Vec<String>,
    #[serde(default)]
    message_contains_any: Vec<String>,
    #[serde(default)]
    message_contains_all: Vec<String>,
    #[serde(default)]
    message_regex: Option<String>,
    #[serde(default)]
    requires_details_model: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpstreamErrorActionDocument {
    error_identity: String,
    disposition: String,
    account_effect: String,
    affects_account_health: bool,
    record_account_error_event: bool,
}

impl ActiveUpstreamErrorRules {
    pub(crate) fn compile(
        schema_version: u32,
        revision: u64,
        payload_json: &str,
        payload_sha256: &str,
        required_capabilities: &[String],
    ) -> AttestedWorkerResult<Self> {
        if schema_version != 1 {
            return Err(rules_error(
                AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                ErrorCause::message(format!("unsupported schema version {schema_version}")),
            ));
        }
        let actual_hash = format!("{:x}", Sha256::digest(payload_json.as_bytes()));
        if actual_hash != payload_sha256 {
            return Err(rules_error(
                AttestedWorkerRuntimeStatus::UpstreamErrorRulesHashMismatch,
                ErrorCause::message("payload SHA-256 mismatch"),
            ));
        }
        let supported = UPSTREAM_ERROR_RULES_CAPABILITIES
            .iter()
            .copied()
            .collect::<BTreeSet<_>>();
        let missing = required_capabilities
            .iter()
            .map(String::as_str)
            .filter(|capability| !supported.contains(capability))
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            return Err(rules_error(
                AttestedWorkerRuntimeStatus::UpstreamErrorRulesCapabilityUnsupported,
                ErrorCause::message(format!("unsupported capabilities: {}", missing.join(", "))),
            ));
        }
        let document: UpstreamErrorRulesDocument =
            serde_json::from_str(payload_json).map_err(|error| {
                rules_error(
                    AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                    ErrorCause::source(error),
                )
            })?;
        if document.schema_version != schema_version {
            return Err(rules_error(
                AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                ErrorCause::message("envelope and payload schema versions differ"),
            ));
        }

        let mut channels = Vec::with_capacity(document.channels.len());
        let mut by_channel_id = HashMap::with_capacity(document.channels.len());
        let mut by_provider_channel = HashMap::with_capacity(document.channels.len());

        for channel_doc in document.channels {
            let channel_id = channel_doc.channel_id.trim();
            let provider_code = channel_doc.provider_code.trim();
            let channel_code = channel_doc.channel_code.trim();
            if channel_id.is_empty() || provider_code.is_empty() || channel_code.is_empty() {
                return Err(rules_error(
                    AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                    ErrorCause::message(
                        "channelId, providerCode, and channelCode must be non-empty",
                    ),
                ));
            }
            let channel_index = channels.len();
            if by_channel_id
                .insert(channel_id.to_string(), channel_index)
                .is_some()
            {
                return Err(rules_error(
                    AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                    ErrorCause::message(format!("duplicate channelId '{channel_id}'")),
                ));
            }
            let provider_channel_key = (
                provider_code.to_ascii_lowercase(),
                channel_code.to_ascii_lowercase(),
            );
            if by_provider_channel
                .insert(provider_channel_key, channel_index)
                .is_some()
            {
                return Err(rules_error(
                    AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                    ErrorCause::message(format!(
                        "duplicate (providerCode, channelCode) '({provider_code}, {channel_code})'"
                    )),
                ));
            }

            let mut seen_rule_keys = BTreeSet::new();
            let mut indexed_rules = Vec::with_capacity(channel_doc.rules.len());
            for (index, rule_doc) in channel_doc.rules.into_iter().enumerate() {
                let rule_key = rule_doc.rule_key.trim();
                if rule_key.is_empty() {
                    return Err(rules_error(
                        AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                        ErrorCause::message(format!(
                            "channel '{channel_id}' contains a rule with empty ruleKey"
                        )),
                    ));
                }
                if !seen_rule_keys.insert(rule_key.to_string()) {
                    return Err(rules_error(
                        AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                        ErrorCause::message(format!(
                            "channel '{channel_id}' contains duplicate ruleKey '{rule_key}'"
                        )),
                    ));
                }
                if rule_doc.name.trim().is_empty() {
                    return Err(rules_error(
                        AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                        ErrorCause::message(format!(
                            "rule '{rule_key}' in channel '{channel_id}' has empty name"
                        )),
                    ));
                }
                if rule_doc.surfaces.is_empty() {
                    return Err(rules_error(
                        AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                        ErrorCause::message(format!(
                            "rule '{rule_key}' in channel '{channel_id}' must declare at least one surface"
                        )),
                    ));
                }
                let auth_modes = rule_doc
                    .auth_modes
                    .iter()
                    .map(|raw| {
                        parse_auth_mode(raw).ok_or_else(|| {
                            rules_error(
                                AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                                ErrorCause::message(format!(
                                    "rule '{rule_key}' in channel '{channel_id}' has unknown authMode '{raw}'"
                                )),
                            )
                        })
                    })
                    .collect::<AttestedWorkerResult<Vec<_>>>()?;

                let matcher = compile_matcher(channel_id, rule_key, rule_doc.matcher)?;
                let action = compile_action(channel_id, rule_key, rule_doc.action)?;
                indexed_rules.push((
                    rule_doc.priority,
                    index,
                    CompiledRule {
                        enabled: rule_doc.enabled,
                        surfaces: rule_doc.surfaces,
                        auth_modes,
                        matcher,
                        action,
                    },
                ));
            }
            indexed_rules.sort_by_key(|(priority, index, _)| (*priority, *index));
            let rules = indexed_rules
                .into_iter()
                .map(|(_, _, rule)| rule)
                .collect();
            channels.push(CompiledChannelRules { rules });
        }

        Ok(Self {
            revision,
            payload_sha256: payload_sha256.to_string(),
            channels,
            by_channel_id,
            by_provider_channel,
        })
    }

    pub(crate) fn evaluate(
        &self,
        channel_id: &str,
        provider_code: &str,
        channel_code: &str,
        surface: RuleSurface,
        auth_mode: PartnerCredentialAuthMode,
        obs: &UpstreamErrorObservation<'_>,
    ) -> Option<MatchedRuleAction> {
        let channel = {
            let trimmed_id = channel_id.trim();
            if !trimmed_id.is_empty() {
                self.by_channel_id
                    .get(trimmed_id)
                    .map(|&idx| &self.channels[idx])
            } else {
                let provider = provider_code.trim().to_ascii_lowercase();
                let channel = channel_code.trim().to_ascii_lowercase();
                if provider.is_empty() || channel.is_empty() {
                    None
                } else {
                    self.by_provider_channel
                        .get(&(provider, channel))
                        .map(|&idx| &self.channels[idx])
                }
            }
        }?;

        for rule in &channel.rules {
            if !rule.enabled {
                continue;
            }
            if !rule.surfaces.contains(&surface) {
                continue;
            }
            if !rule.auth_modes.is_empty() && !rule.auth_modes.contains(&auth_mode) {
                continue;
            }
            if rule.matcher.matches(obs) {
                return Some(rule.action);
            }
        }
        None
    }
}

impl CompiledMatcher {
    fn matches(&self, obs: &UpstreamErrorObservation<'_>) -> bool {
        if !self.http_statuses.is_empty()
            && !obs
                .http_status
                .is_some_and(|status| self.http_statuses.contains(&status))
        {
            return false;
        }
        if !self.http_statuses_exclude.is_empty()
            && obs
                .http_status
                .is_some_and(|status| self.http_statuses_exclude.contains(&status))
        {
            return false;
        }
        if !self.cpa_error_kinds.is_empty()
            && !obs
                .cpa_error_kind
                .is_some_and(|kind| self.cpa_error_kinds.contains(&kind))
        {
            return false;
        }
        if !self.identifiers_any.is_empty()
            && !obs.identifiers.iter().any(|identifier| {
                self.identifiers_any
                    .iter()
                    .any(|expected| identifier.eq_ignore_ascii_case(expected))
            })
        {
            return false;
        }
        if !self.identifiers_none.is_empty()
            && obs.identifiers.iter().any(|identifier| {
                self.identifiers_none
                    .iter()
                    .any(|forbidden| identifier.eq_ignore_ascii_case(forbidden))
            })
        {
            return false;
        }
        if !self.rpc_statuses_any.is_empty()
            && !obs.rpc_status.is_some_and(|status| {
                self.rpc_statuses_any
                    .iter()
                    .any(|expected| status.eq_ignore_ascii_case(expected))
            })
        {
            return false;
        }
        if !self.rpc_reasons_any.is_empty()
            && !obs.rpc_reasons.iter().any(|reason| {
                self.rpc_reasons_any
                    .iter()
                    .any(|expected| reason.eq_ignore_ascii_case(expected))
            })
        {
            return false;
        }
        if !self.message_contains_any_lower.is_empty()
            || !self.message_contains_all_lower.is_empty()
        {
            let msg_lower = obs.searchable_message.to_ascii_lowercase();
            if !self.message_contains_any_lower.is_empty()
                && !self
                    .message_contains_any_lower
                    .iter()
                    .any(|needle| msg_lower.contains(needle.as_str()))
            {
                return false;
            }
            if !self.message_contains_all_lower.is_empty()
                && !self
                    .message_contains_all_lower
                    .iter()
                    .all(|needle| msg_lower.contains(needle.as_str()))
            {
                return false;
            }
        }
        if let Some(regex) = self.message_regex.as_ref()
            && !regex.is_match(obs.searchable_message)
        {
            return false;
        }
        if self.requires_details_model && !obs.has_details_model {
            return false;
        }
        true
    }
}

fn compile_matcher(
    channel_id: &str,
    rule_key: &str,
    doc: UpstreamErrorMatcherDocument,
) -> AttestedWorkerResult<CompiledMatcher> {
    let cpa_error_kinds = doc
        .cpa_error_kinds
        .iter()
        .map(|raw| {
            CpaErrorKind::parse(raw).ok_or_else(|| {
                rules_error(
                    AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                    ErrorCause::message(format!(
                        "rule '{rule_key}' in channel '{channel_id}' has unknown cpaErrorKind '{raw}'"
                    )),
                )
            })
        })
        .collect::<AttestedWorkerResult<Vec<_>>>()?;

    let identifiers_any = validate_non_empty_strings(
        channel_id,
        rule_key,
        "identifiersAny",
        doc.identifiers_any,
    )?;
    let identifiers_none = validate_non_empty_strings(
        channel_id,
        rule_key,
        "identifiersNone",
        doc.identifiers_none,
    )?;
    let rpc_statuses_any = validate_non_empty_strings(
        channel_id,
        rule_key,
        "rpcStatusesAny",
        doc.rpc_statuses_any,
    )?;
    let rpc_reasons_any = validate_non_empty_strings(
        channel_id,
        rule_key,
        "rpcReasonsAny",
        doc.rpc_reasons_any,
    )?;
    let message_contains_any_lower = validate_non_empty_strings(
        channel_id,
        rule_key,
        "messageContainsAny",
        doc.message_contains_any,
    )?
    .into_iter()
    .map(|value| value.to_ascii_lowercase())
    .collect();
    let message_contains_all_lower = validate_non_empty_strings(
        channel_id,
        rule_key,
        "messageContainsAll",
        doc.message_contains_all,
    )?
    .into_iter()
    .map(|value| value.to_ascii_lowercase())
    .collect();

    let message_regex = match doc.message_regex {
        Some(pattern) => {
            if pattern.is_empty() {
                return Err(rules_error(
                    AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                    ErrorCause::message(format!(
                        "rule '{rule_key}' in channel '{channel_id}' has empty messageRegex"
                    )),
                ));
            }
            let compiled = Regex::new(&pattern).map_err(|error| {
                rules_error(
                    AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                    ErrorCause::with_detail(
                        format!(
                            "rule '{rule_key}' in channel '{channel_id}' has invalid messageRegex"
                        ),
                        error,
                    ),
                )
            })?;
            Some(compiled)
        }
        None => None,
    };

    Ok(CompiledMatcher {
        http_statuses: doc.http_statuses,
        http_statuses_exclude: doc.http_statuses_exclude,
        cpa_error_kinds,
        identifiers_any,
        identifiers_none,
        rpc_statuses_any,
        rpc_reasons_any,
        message_contains_any_lower,
        message_contains_all_lower,
        message_regex,
        requires_details_model: doc.requires_details_model,
    })
}

fn validate_non_empty_strings(
    channel_id: &str,
    rule_key: &str,
    field: &str,
    values: Vec<String>,
) -> AttestedWorkerResult<Vec<String>> {
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(rules_error(
                AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                ErrorCause::message(format!(
                    "rule '{rule_key}' in channel '{channel_id}' contains empty entry in {field}"
                )),
            ));
        }
        out.push(trimmed.to_string());
    }
    Ok(out)
}

fn compile_action(
    channel_id: &str,
    rule_key: &str,
    doc: UpstreamErrorActionDocument,
) -> AttestedWorkerResult<MatchedRuleAction> {
    let api_status = parse_error_identity(&doc.error_identity).ok_or_else(|| {
        rules_error(
            AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
            ErrorCause::message(format!(
                "rule '{rule_key}' in channel '{channel_id}' has unknown errorIdentity '{}'",
                doc.error_identity
            )),
        )
    })?;
    let disposition = parse_disposition(&doc.disposition).ok_or_else(|| {
        rules_error(
            AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
            ErrorCause::message(format!(
                "rule '{rule_key}' in channel '{channel_id}' has unknown disposition '{}'",
                doc.disposition
            )),
        )
    })?;
    let account_effect = parse_account_effect(&doc.account_effect).ok_or_else(|| {
        rules_error(
            AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
            ErrorCause::message(format!(
                "rule '{rule_key}' in channel '{channel_id}' has unknown accountEffect '{}'",
                doc.account_effect
            )),
        )
    })?;
    Ok(MatchedRuleAction {
        api_status,
        policy: StatusPolicy::new(
            disposition,
            account_effect,
            doc.affects_account_health,
            doc.record_account_error_event,
        ),
    })
}

fn parse_auth_mode(raw: &str) -> Option<PartnerCredentialAuthMode> {
    match raw {
        "apiKey" => Some(PartnerCredentialAuthMode::ApiKey),
        "codex" => Some(PartnerCredentialAuthMode::Codex),
        "codexPat" => Some(PartnerCredentialAuthMode::CodexPat),
        "claudeOAuth" => Some(PartnerCredentialAuthMode::ClaudeOAuth),
        "claudeSetupToken" => Some(PartnerCredentialAuthMode::ClaudeSetupToken),
        "antigravity_oauth" => Some(PartnerCredentialAuthMode::AntigravityOAuth),
        "kiroCpaOAuth" => Some(PartnerCredentialAuthMode::KiroCpaOAuth),
        _ => None,
    }
}

fn parse_disposition(raw: &str) -> Option<FailureDisposition> {
    match raw {
        "RETRY_SAME_ACCOUNT" => Some(FailureDisposition::RetrySameAccount),
        "SWITCH_ACCOUNT_TRANSIENT" => Some(FailureDisposition::SwitchAccountTransient),
        "COOLDOWN_ACCOUNT" => Some(FailureDisposition::CooldownAccount),
        "BLOCK_QUOTA" => Some(FailureDisposition::BlockQuota),
        "DISABLE_ACCOUNT" => Some(FailureDisposition::DisableAccount),
        "CLIENT_ERROR" => Some(FailureDisposition::ClientError),
        "FATAL" => Some(FailureDisposition::Fatal),
        _ => None,
    }
}

fn parse_account_effect(raw: &str) -> Option<AccountFailureEffect> {
    match raw {
        "NONE" => Some(AccountFailureEffect::None),
        "INVALIDATE_CREDENTIAL" => Some(AccountFailureEffect::InvalidateCredential),
        "BLOCK_ACCOUNT_ACCESS" => Some(AccountFailureEffect::BlockAccountAccess),
        "REQUIRE_IDENTITY_VERIFICATION" => {
            Some(AccountFailureEffect::RequireIdentityVerification)
        }
        "REFRESH_CREDENTIAL" => Some(AccountFailureEffect::RefreshCredential),
        "STALE_BINDING" => Some(AccountFailureEffect::StaleBinding),
        "BLOCK_QUOTA" => Some(AccountFailureEffect::BlockQuota),
        "COOLDOWN_RATE_LIMIT" => Some(AccountFailureEffect::CooldownRateLimit),
        "COOLDOWN_CONCURRENCY" => Some(AccountFailureEffect::CooldownConcurrency),
        "EXCLUDE_MODEL_UNSUPPORTED" => Some(AccountFailureEffect::ExcludeModelUnsupported),
        "EXCLUDE_MODEL_NOT_FOUND" => Some(AccountFailureEffect::ExcludeModelNotFound),
        "COOLDOWN_MODEL_TRANSIENT" => Some(AccountFailureEffect::CooldownModelTransient),
        "EXCLUDE_PARTNER_INSTANCE" => Some(AccountFailureEffect::ExcludePartnerInstance),
        "COOLDOWN_ACCOUNT_UNCLASSIFIED" => {
            Some(AccountFailureEffect::CooldownAccountUnclassified)
        }
        _ => None,
    }
}

fn parse_error_identity(raw: &str) -> Option<AttestedWorkerApiStatus> {
    use AttestedWorkerApiStatus as Api;
    use AttestedWorkerRuntimeStatus as Rt;
    match raw {
        "API_KEY_AUTHENTICATION_DISABLED" => Some(Api::UpstreamApiKeyAuthenticationDisabled),
        "AUTH_FAILED" => Some(Api::UpstreamAuthFailed),
        "CLAUDE_IDENTITY_VERIFICATION_REQUIRED" => {
            Some(Api::UpstreamClaudeIdentityVerificationRequired)
        }
        "IDENTITY_VERIFICATION_REQUIRED" => Some(Api::UpstreamIdentityVerificationRequired),
        "CLAUDE_SUBSCRIPTION_ACCESS_DISABLED" => {
            Some(Api::UpstreamClaudeSubscriptionAccessDisabled)
        }
        "CLIENT_UPGRADE_REQUIRED" => Some(Api::UpstreamClientUpgradeRequired),
        "CONCURRENCY_LIMITED" => Some(Api::UpstreamConcurrencyLimited),
        "CONTENT_POLICY_VIOLATION" => Some(Api::UpstreamContentPolicyViolation),
        "CONTEXT_LENGTH_EXCEEDED" => Some(Api::UpstreamContextLengthExceeded),
        "CONTINUATION_CONTENT_INVALID" => Some(Api::UpstreamContinuationContentInvalid),
        "CREDENTIAL_EXPIRED" => Some(Api::UpstreamCredentialExpired),
        "CREDENTIAL_INVALID" => Some(Api::UpstreamCredentialInvalid),
        "CREDENTIAL_INVALIDATED" => Some(Api::UpstreamCredentialInvalidated),
        "CREDENTIAL_REVOKED" => Some(Api::UpstreamCredentialRevoked),
        "ENDPOINT_NOT_FOUND" => Some(Api::UpstreamEndpointNotFound),
        "METHOD_NOT_ALLOWED" => Some(Api::UpstreamMethodNotAllowed),
        "MISALIGNMENT_POLICY_VIOLATION" => Some(Api::UpstreamMisalignmentPolicyViolation),
        "MODEL_ACCESS_DENIED" => Some(Api::UpstreamModelAccessDenied),
        "MODEL_CREDITS_REQUIRED" => Some(Api::UpstreamModelCreditsRequired),
        "MODEL_NOT_FOUND" => Some(Api::UpstreamModelNotFound),
        "MODEL_UNSUPPORTED" => Some(Api::UpstreamModelUnsupported),
        "OAUTH_ORGANIZATION_NOT_ALLOWED" => Some(Api::UpstreamOAuthOrganizationNotAllowed),
        "OUTPUT_TOKEN_LIMIT_REACHED" => Some(Api::UpstreamOutputTokenLimitReached),
        "PARAMETER_INVALID" => Some(Api::UpstreamParameterInvalid),
        "PARAMETER_UNSUPPORTED" => Some(Api::UpstreamParameterUnsupported),
        "PAYMENT_REQUIRED" => Some(Api::UpstreamPaymentRequired),
        "PERMISSION_DENIED" => Some(Api::UpstreamPermissionDenied),
        "PREVIOUS_RESPONSE_NOT_FOUND" => Some(Api::UpstreamPreviousResponseNotFound),
        "QUOTA_EXCEEDED" => Some(Api::UpstreamQuotaExceeded),
        "RATE_LIMITED" => Some(Api::UpstreamRateLimited),
        "REGION_UNAVAILABLE" => Some(Api::UpstreamRegionUnavailable),
        "REQUEST_CONFLICT" => Some(Api::UpstreamRequestConflict),
        "REQUEST_MALFORMED" => Some(Api::UpstreamRequestMalformed),
        "REQUEST_PAYLOAD_TOO_LARGE" => Some(Api::UpstreamRequestPayloadTooLarge),
        "REQUIRED_PARAMETER_MISSING" => Some(Api::UpstreamRequiredParameterMissing),
        "SERVER_FAILED" => Some(Api::UpstreamServerFailed),
        "SERVER_OVERLOADED" => Some(Api::UpstreamServerOverloaded),
        "TOOL_CONFIGURATION_INVALID" => Some(Api::UpstreamToolConfigurationInvalid),
        "TOS_VIOLATION" => Some(Api::UpstreamTosViolation),
        "USAGE_ENDPOINT_UNSUPPORTED" => Some(Api::UpstreamUsageEndpointUnsupported),
        "WEBSOCKET_CONNECTION_EXPIRED" => Some(Api::UpstreamWebSocketConnectionExpired),
        "WEBSOCKET_SERVICE_RESTARTED" => Some(Api::UpstreamWebSocketServiceRestarted),
        "WEBSOCKET_UNSUPPORTED" => Some(Api::UpstreamWebSocketUnsupported),
        "WORKSPACE_DEACTIVATED" => Some(Api::UpstreamWorkspaceDeactivated),
        "ACCESS_TOKEN_REFRESH_REQUIRED" => Some(Api::UpstreamAccessTokenRefreshRequired),
        "UNCLASSIFIED_ERROR" => Some(Api::UpstreamErrorUnclassified),
        "OAUTH_REFRESH_GRANT_INVALID" => Some(Api::Runtime(Rt::OAuthRefreshGrantInvalid)),
        "OAUTH_REFRESH_TOKEN_EXPIRED" => Some(Api::Runtime(Rt::OAuthRefreshTokenExpired)),
        "OAUTH_REFRESH_TOKEN_REUSED" => Some(Api::Runtime(Rt::OAuthRefreshTokenReused)),
        "OAUTH_REFRESH_TOKEN_INVALIDATED" => Some(Api::Runtime(Rt::OAuthRefreshTokenInvalidated)),
        "OAUTH_REFRESH_TOKEN_REVOKED" => Some(Api::Runtime(Rt::OAuthRefreshTokenRevoked)),
        "OAUTH_REFRESH_TOKEN_INVALID" => Some(Api::Runtime(Rt::OAuthRefreshTokenInvalid)),
        "OAUTH_REFRESH_TOKEN_REJECTED" => Some(Api::Runtime(Rt::OAuthRefreshTokenRejected)),
        "OAUTH_REFRESH_SCOPE_INVALID" => Some(Api::Runtime(Rt::OAuthRefreshScopeInvalid)),
        "OAUTH_REFRESH_ACCOUNT_ON_HOLD" => Some(Api::Runtime(Rt::OAuthRefreshAccountOnHold)),
        "OAUTH_REFRESH_UPSTREAM_REJECTION_UNCONFIRMED" => {
            Some(Api::Runtime(Rt::OAuthRefreshUpstreamRejectionUnconfirmed))
        }
        _ => None,
    }
}

pub(crate) fn install_initial(rules: ActiveUpstreamErrorRules) -> AttestedWorkerResult<()> {
    active_store()
        .set(RwLock::new(Arc::new(rules)))
        .map_err(|_| {
            rules_error(
                AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid,
                ErrorCause::message("initial upstream error rules are already installed"),
            )
        })
}

pub(crate) fn activate(rules: ActiveUpstreamErrorRules) -> AttestedWorkerResult<()> {
    let store = active_store().get().ok_or_else(|| {
        rules_error(
            AttestedWorkerRuntimeStatus::UpstreamErrorRulesNotLoaded,
            ErrorCause::message("initial upstream error rules are not installed"),
        )
    })?;
    let mut current = store.write().map_err(|_| {
        rules_error(
            AttestedWorkerRuntimeStatus::UpstreamErrorRulesNotLoaded,
            ErrorCause::message("upstream error rules store is poisoned"),
        )
    })?;
    *current = Arc::new(rules);
    Ok(())
}

pub(crate) fn current() -> AttestedWorkerResult<Arc<ActiveUpstreamErrorRules>> {
    current_if_installed()?.ok_or_else(|| {
        rules_error(
            AttestedWorkerRuntimeStatus::UpstreamErrorRulesNotLoaded,
            ErrorCause::message("upstream error rules are not initialized"),
        )
    })
}

pub(crate) fn current_if_installed() -> AttestedWorkerResult<Option<Arc<ActiveUpstreamErrorRules>>>
{
    let Some(store) = active_store().get() else {
        return Ok(None);
    };
    store
        .read()
        .map(|rules| Some(Arc::clone(&rules)))
        .map_err(|_| {
            rules_error(
                AttestedWorkerRuntimeStatus::UpstreamErrorRulesNotLoaded,
                ErrorCause::message("upstream error rules store is poisoned"),
            )
        })
}

fn active_store() -> &'static OnceLock<RwLock<Arc<ActiveUpstreamErrorRules>>> {
    static ACTIVE: OnceLock<RwLock<Arc<ActiveUpstreamErrorRules>>> = OnceLock::new();
    &ACTIVE
}

fn rules_error(status: AttestedWorkerRuntimeStatus, message: ErrorCause) -> AttestedWorkerError {
    AttestedWorkerError::runtime_cause(status, "apply upstream error rules", message)
}
