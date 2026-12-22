use crate::domain::completion_pipeline::{InternalCompletionPurpose, InternalCompletionRequest};
use crate::domain::completion_request::CompletionRequest;
use crate::domain::credential::{PartnerCredentialFence, StoredPartnerCredential};
use crate::domain::enclave_attested_worker::{
    AttestedWorkerProviderEndpoint, ServerCompletionPolicy,
};
use crate::domain::error::{AttestedWorkerError, AttestedWorkerRuntimeStatus};
use crate::domain::error_classifier::{ErrorClassifier, UpstreamFailureDecision};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::domain::upstream_route::AttestedWorkerUpstreamRoute;
use crate::ports::completion::CompletionUpstreamPort;
use crate::ports::credential::PartnerCredentialRepository;
use primerouter_compat_contract::{
    ProviderId, ReasoningEffort,
    auxiliary::{AccountProbeKind, AuxObserve, ObserveOpInput, ObserveOpOutput},
};
use primerouter_error_contract::RemoteErrorIdentity;
use std::time::{Duration, Instant};

pub(crate) struct RouteMonitorCommand {
    pub(crate) request_id: String,
    pub(crate) llm_provider_code: String,
    pub(crate) channel_id: String,
    pub(crate) partner_llm_account_key: String,
    pub(crate) fence: PartnerCredentialFence,
    pub(crate) upstream_route: AttestedWorkerUpstreamRoute,
    pub(crate) request_fingerprint: Option<RequestFingerprintContext>,
    pub(crate) model: String,
    pub(crate) reasoning_effort: String,
    pub(crate) prompt: String,
    pub(crate) expected: String,
    pub(crate) api_mode: String,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RouteMonitorResult {
    #[serde(skip)]
    pub(crate) failure: Option<UpstreamFailureDecision>,
    pub(crate) usage: Option<primerouter_trust::Usage>,
    pub(crate) latency: Option<primerouter_trust::UsageReceiptLatencyMetrics>,
    pub(crate) transport: Option<primerouter_trust::UsageReceiptTransport>,
    pub(crate) service_tier: Option<String>,
    pub(crate) upstream_response_model: Option<String>,
    pub(crate) status: String,
    pub(crate) latency_millis: u64,
    pub(crate) first_content_latency_millis: u64,
    pub(crate) ping_latency_millis: Option<u64>,
    pub(crate) error_identity: Option<RemoteErrorIdentity>,
    pub(crate) upstream_error_code: Option<String>,
    pub(crate) response_excerpt: String,
    pub(crate) upstream_status_code: Option<u16>,
    pub(crate) upstream_body: String,
}

pub(crate) async fn run_route_monitor(
    partner_credentials: &dyn PartnerCredentialRepository,
    completion_upstream: &dyn CompletionUpstreamPort,
    command: RouteMonitorCommand,
) -> RouteMonitorResult {
    let runtime_policy = crate::domain::worker_runtime_policy::current()
        .expect("Worker runtime policy must be installed before route monitoring");
    let policy = &runtime_policy.document.probe;
    let started = Instant::now();
    let credential = match monitor_credential(partner_credentials, &command) {
        Ok(value) => value,
        Err(error) => return failed_result(started, &error, None),
    };
    let started = Instant::now();
    let request = match InternalCompletionRequest::new(
        monitor_request(&credential, &command),
        InternalCompletionPurpose::AccountProbe,
    ) {
        Ok(request) => request,
        Err(error) => return failed_result(started, &error, None),
    };
    let completion = tokio::time::timeout(
        Duration::from_millis(policy.monitor_timeout_ms),
        completion_upstream.complete_internal(command.upstream_route, &credential, &request),
    )
    .await;
    match completion {
        Err(_) => RouteMonitorResult {
            usage: None,
            latency: None,
            transport: None,
            service_tier: None,
            upstream_response_model: None,
            status: "error".to_string(),
            latency_millis: started.elapsed().as_millis() as u64,
            first_content_latency_millis: 0,
            ping_latency_millis: None,
            error_identity: Some(local_error_identity(
                crate::domain::error::AttestedWorkerApiStatus::RouteMonitorTimedOut,
            )),
            failure: Some(ErrorClassifier::classify_status(
                crate::domain::error::AttestedWorkerApiStatus::RouteMonitorTimedOut,
                String::new(),
            )),
            upstream_error_code: None,
            response_excerpt: String::new(),
            upstream_status_code: None,
            upstream_body: String::new(),
        },
        Ok(Err(error)) => failed_result(started, &error, None),
        Ok(Ok(completion)) => {
            let facts = completion.facts.snapshot();
            let latency_millis = started.elapsed().as_millis() as u64;
            let ping_latency_millis = completion.latency.upstream_connect_millis;
            let first_content_latency_millis = completion
                .latency
                .attested_worker_upstream_first_chunk_latency_millis
                .or(completion
                    .latency
                    .attested_worker_upstream_headers_latency_millis)
                .unwrap_or(latency_millis);
            let provider = crate::infrastructure::provider::endpoints::provider_id_for_code(
                &command.llm_provider_code,
            )
            .unwrap_or(ProviderId::Compatible);
            let response_text: Option<String> = match crate::infrastructure::compatibility::invoke_typed_owned::<
                AuxObserve,
            >(
                request.request(),
                ObserveOpInput::AccountProbe {
                    provider,
                    kind: AccountProbeKind::ResponseText {
                        body: completion.content.clone(),
                    },
                },
            ) {
                Ok(ObserveOpOutput::AccountText { text }) => text,
                Ok(_) => None,
                Err(error) => {
                    let mut result = failed_result(started, &error, None);
                    result.usage = Some(facts.usage());
                    result.latency = Some(completion.latency);
                    result.transport = completion.transport;
                    result.service_tier = facts.service_tier().map(str::to_string);
                    result.upstream_response_model = facts.response_model().map(str::to_string);
                    return result;
                }
            };
            let excerpt = response_text
                .as_deref()
                .map(|text| truncate(text, policy.response_excerpt_chars))
                .unwrap_or_else(|| truncate(&completion.content, policy.response_excerpt_chars));
            let Some(response_text) = response_text else {
                return RouteMonitorResult {
                    usage: Some(facts.usage()), latency: Some(completion.latency), transport: completion.transport,
                    service_tier: facts.service_tier().map(str::to_string), upstream_response_model: facts.response_model().map(str::to_string),
                    status: "failed".to_string(),
                    latency_millis,
                    first_content_latency_millis,
                    ping_latency_millis,
                    error_identity: Some(local_error_identity(
                        crate::domain::error::AttestedWorkerApiStatus::RouteMonitorResponseTextMissing,
                    )),
                    failure: Some(ErrorClassifier::classify_status(
                        crate::domain::error::AttestedWorkerApiStatus::RouteMonitorResponseTextMissing,
                        String::new(),
                    )),
                    upstream_error_code: None,
                    response_excerpt: excerpt,
                    upstream_status_code: None,
                    upstream_body: String::new(),
                };
            };
            if !contains_expected_answer(&response_text, &command.expected) {
                return RouteMonitorResult {
                    usage: Some(facts.usage()), latency: Some(completion.latency), transport: completion.transport,
                    service_tier: facts.service_tier().map(str::to_string), upstream_response_model: facts.response_model().map(str::to_string),
                    status: "failed".to_string(),
                    latency_millis,
                    first_content_latency_millis,
                    ping_latency_millis,
                    error_identity: Some(local_error_identity(
                        crate::domain::error::AttestedWorkerApiStatus::RouteMonitorChallengeMismatch,
                    )),
                    failure: Some(ErrorClassifier::classify_status(
                        crate::domain::error::AttestedWorkerApiStatus::RouteMonitorChallengeMismatch,
                        String::new(),
                    )),
                    upstream_error_code: None,
                    response_excerpt: excerpt,
                    upstream_status_code: None,
                    upstream_body: String::new(),
                };
            }
            RouteMonitorResult {
                usage: Some(facts.usage()),
                latency: Some(completion.latency),
                transport: completion.transport,
                service_tier: facts.service_tier().map(str::to_string),
                upstream_response_model: facts.response_model().map(str::to_string),
                status: if ping_latency_millis
                    .is_some_and(|connect| connect >= policy.degraded_threshold_ms)
                {
                    "degraded"
                } else {
                    "operational"
                }
                .to_string(),
                latency_millis,
                first_content_latency_millis,
                ping_latency_millis,
                error_identity: None,
                failure: None,
                upstream_error_code: None,
                response_excerpt: excerpt,
                upstream_status_code: None,
                upstream_body: String::new(),
            }
        }
    }
}

fn monitor_credential(
    partner_credentials: &dyn PartnerCredentialRepository,
    command: &RouteMonitorCommand,
) -> crate::domain::error::AttestedWorkerResult<StoredPartnerCredential> {
    command.fence.validate().map_err(|field| {
        crate::domain::error::AttestedWorkerError::InvalidCredentialFence { field }
    })?;
    let credential = partner_credentials
        .get_for_maintenance(&command.fence)
        .ok_or_else(|| {
            crate::domain::error::AttestedWorkerError::SelectedPartnerCredentialUnavailable {
                llm_provider_code: command.llm_provider_code.clone(),
                model: command.model.clone(),
                partner_llm_account_key: command.partner_llm_account_key.clone(),
                realtime: false,
            }
        })?;
    if credential.llm_provider_code != command.llm_provider_code
        || credential.channel_id != command.channel_id
        || credential.partner_llm_account_key != command.partner_llm_account_key
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RouteMonitorCredentialIdentityMismatch,
            "validate route monitor credential",
            "credential provider, channel, or account key does not match the monitor request",
        ));
    }
    credential.require_fresh_access_token()?;
    Ok(credential)
}

fn monitor_request(
    credential: &StoredPartnerCredential,
    command: &RouteMonitorCommand,
) -> CompletionRequest {
    let is_anthropic = credential
        .llm_provider_code
        .eq_ignore_ascii_case("anthropic")
        || credential.llm_provider_code.eq_ignore_ascii_case("claude");
    let inbound_operation = if command.api_mode.eq_ignore_ascii_case("messages")
        || (is_anthropic
            && credential.auth_mode != primerouter_trust::PartnerCredentialAuthMode::ApiKey)
    {
        AttestedWorkerProviderEndpoint::ClaudeMessages
    } else if command.api_mode.eq_ignore_ascii_case("chat_completions") {
        AttestedWorkerProviderEndpoint::OpenAiChatCompletions
    } else {
        AttestedWorkerProviderEndpoint::OpenAiResponses
    };
    let instructions =
        (inbound_operation == AttestedWorkerProviderEndpoint::OpenAiResponses).then(|| {
            if command.expected.trim().is_empty() {
                "Respond briefly to the user.".to_string()
            } else {
                "Answer the arithmetic challenge exactly and briefly.".to_string()
            }
        });
    let is_compact = command.api_mode.eq_ignore_ascii_case("compact");
    let effort = ReasoningEffort::parse(&command.reasoning_effort);
    let body_json = match inbound_operation {
        AttestedWorkerProviderEndpoint::ClaudeMessages => {
            let mut body = serde_json::json!({
                "model": command.model,
                "max_tokens": 256,
                "stream": false,
                "messages": [{
                    "role": "user",
                    "content": command.prompt,
                }],
            });
            if let Some(effort) = effort {
                body["output_config"] = serde_json::json!({ "effort": effort.as_str() });
            }
            serde_json::to_string(&body).expect("route monitor Claude body serializes")
        }
        AttestedWorkerProviderEndpoint::OpenAiChatCompletions => {
            let mut body = serde_json::json!({
                "model": command.model,
                "stream": false,
                "messages": [{
                    "role": "user",
                    "content": command.prompt,
                }],
            });
            if let Some(effort) = effort {
                body["reasoning_effort"] = serde_json::json!(effort.as_str());
            }
            serde_json::to_string(&body).expect("route monitor Chat body serializes")
        }
        _ => {
            let mut body = serde_json::json!({
                "model": command.model,
                "input": [{
                    "type": "message",
                    "role": "user",
                    "content": [{
                        "type": "input_text",
                        "text": command.prompt,
                    }],
                }],
            });
            if !is_compact {
                body["stream"] = serde_json::json!(false);
                if let Some(effort) = effort {
                    body["reasoning"] = serde_json::json!({ "effort": effort.as_str() });
                }
            }
            serde_json::to_string(&body).expect("route monitor Responses body serializes")
        }
    };
    let mut request_fingerprint = command.request_fingerprint.clone();
    if let Some(context) = &mut request_fingerprint {
        credential.bind_antigravity_project(context);
    }
    {
        let mut request = CompletionRequest::from_source(
            crate::domain::enclave_attested_worker::AttestedWorkerCompletionRequest {
                public_contract_hash: String::new(),
                agent_context: Default::default(),
                request_id: command.request_id.clone(),
                llm_provider_code: command.llm_provider_code.clone(),
                model: command.model.clone(),
                execution_route_policy: Default::default(),
                reasoning_effort: command.reasoning_effort.to_ascii_lowercase(),
                channel_code: Some(credential.channel_code.clone()),
                partner_llm_account_key: Some(credential.partner_llm_account_key.clone()),
                partner_llm_account_key_type: Some(credential.partner_llm_account_key_type.clone()),
                inbound_operation,
                operation_path: is_compact.then(|| "/compact".to_string()),
                request_characteristics: Vec::new(),
                body_json: Some(std::sync::Arc::new(body_json)),
                body_bytes: None,
                body_content_type: Some("application/json".to_string()),
                upstream_headers: None,
                request_fingerprint,
                completion_response_history: Default::default(),
                reasoning_content_by_id: Default::default(),
                allowed_upstream_domains: Vec::new(),
                allow_byok_exact_hosts: false,
            },
        );
        request.compatibility_bundle = Default::default();
        request.observed_upstream = Default::default();
        request.observed_path_mapping = None;
        request.reasoning_policy_sha256 = None;
        request.reasoning_policy_json = String::new();
        request.public_contract = primerouter_public_api::baseline_public_contract();
        request.admitted_public_request = None;
        request.client_response_stream = false;
        request.server_completion_policy = Some(ServerCompletionPolicy {
            instructions,
            max_output_tokens: Some(256),
            ..ServerCompletionPolicy::default()
        });
        request
    }
}

fn failed_result(
    started: Instant,
    error: &crate::domain::error::AttestedWorkerError,
    ping_latency_millis: Option<u64>,
) -> RouteMonitorResult {
    crate::application::observation::failure("maintenance.route_monitor", error);
    let decision = ErrorClassifier::classify_worker_error(error);
    let upstream_status_code =
        (decision.upstream_status_code > 0).then_some(decision.upstream_status_code);
    let upstream_error_code =
        (!decision.upstream_error_code.is_empty()).then(|| decision.upstream_error_code.clone());
    let upstream_body = decision.audit_upstream_body.clone();
    RouteMonitorResult {
        usage: None,
        latency: None,
        transport: None,
        service_tier: None,
        upstream_response_model: None,
        status: "error".to_string(),
        latency_millis: started.elapsed().as_millis() as u64,
        first_content_latency_millis: 0,
        ping_latency_millis,
        error_identity: Some(
            RemoteErrorIdentity::new(
                decision.canonical_error_code.clone(),
                decision.canonical_biz_code,
                decision.canonical_http_code,
                None,
                decision.safe_message.clone(),
            )
            .expect("Attested Worker errors must produce valid identities"),
        ),
        failure: Some(decision),
        upstream_error_code,
        response_excerpt: String::new(),
        upstream_status_code,
        upstream_body,
    }
}

fn local_error_identity(
    status: crate::domain::error::AttestedWorkerApiStatus,
) -> RemoteErrorIdentity {
    RemoteErrorIdentity::new(
        status.error_code().to_string(),
        status.biz_code(),
        status.http_code(),
        None,
        status.message().to_string(),
    )
    .expect("Attested Worker status identities must be valid")
}

fn contains_expected_answer(content: &str, expected: &str) -> bool {
    if expected.trim().is_empty() {
        return !content.trim().is_empty();
    }
    content
        .split(|ch: char| !(ch.is_ascii_digit() || ch == '-'))
        .any(|token| token == expected)
}

fn truncate(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}
