use crate::domain::completion_request::{
    CompletionRequest, PathMappingStatus, PreparedCompletionContent,
};
use crate::domain::credential::StoredPartnerCredential;
use crate::domain::enclave_attested_worker::AttestedWorkerProviderEndpoint;
use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use crate::domain::upstream_signal::UpstreamRequestPurpose;
use primerouter_compat_contract::{ChannelKind, InitialContentFacts, PlatformKey};
use primerouter_core::protocol::operation;

fn ordinary_completion(operation: AttestedWorkerProviderEndpoint) -> bool {
    matches!(
        operation,
        AttestedWorkerProviderEndpoint::OpenAiResponses
            | AttestedWorkerProviderEndpoint::OpenAiChatCompletions
            | AttestedWorkerProviderEndpoint::ClaudeMessages
    )
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) enum WorkerFingerprintPlatform {
    NotApplicable,
    Macos,
    Windows,
    Linux,
    Unknown,
}

impl WorkerFingerprintPlatform {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::NotApplicable => "NOT_APPLICABLE",
            Self::Macos => "MACOS",
            Self::Windows => "WINDOWS",
            Self::Linux => "LINUX",
            Self::Unknown => "UNKNOWN",
        }
    }

    pub(crate) const fn from_platform_key(key: PlatformKey) -> Self {
        match key {
            PlatformKey::MacosArm64 | PlatformKey::MacosX64 => Self::Macos,
            PlatformKey::WindowsX64 => Self::Windows,
            PlatformKey::LinuxX64 | PlatformKey::LinuxArm64 => Self::Linux,
        }
    }
}

impl CompletionRequest {
    pub(crate) fn supports_path_mapping(&self) -> bool {
        let observed = self.observed_upstream.agent_context();
        let context = observed.as_ref().unwrap_or(&self.agent_context);
        matches!(
            self.channel_code().and_then(ChannelKind::parse),
            Some(ChannelKind::Codex | ChannelKind::ClaudeOauth | ChannelKind::AntigravityOauth)
        ) && (context.source != primerouter_compat_contract::agent::UNKNOWN_AGENT
            || context.real_home.is_some())
    }

    pub(crate) fn path_mapping_status(&self) -> PathMappingStatus {
        self.observed_upstream
            .path_mapping_status()
            .or(self.observed_path_mapping)
            .unwrap_or(if self.supports_path_mapping() {
                PathMappingStatus::Unmapped
            } else {
                PathMappingStatus::Unsupported
            })
    }

    pub(crate) fn worker_fingerprint_platform(&self) -> WorkerFingerprintPlatform {
        if !matches!(
            self.channel_code().and_then(ChannelKind::parse),
            Some(ChannelKind::Codex | ChannelKind::ClaudeOauth | ChannelKind::AntigravityOauth)
        ) {
            return WorkerFingerprintPlatform::NotApplicable;
        }
        match self
            .request_fingerprint
            .as_ref()
            .and_then(|context| context.platform)
        {
            Some(key) => WorkerFingerprintPlatform::from_platform_key(key),
            None => WorkerFingerprintPlatform::Unknown,
        }
    }

    pub(crate) fn observed_fingerprint_platform(
        &self,
        transport: Option<&primerouter_trust::UsageReceiptTransport>,
    ) -> String {
        let fallback = self.worker_fingerprint_platform();
        if fallback == WorkerFingerprintPlatform::NotApplicable {
            return WorkerFingerprintPlatform::NotApplicable.as_str().to_string();
        }
        let snapshot = self
            .request_fingerprint
            .as_ref()
            .and_then(|context| context.observed_platforms.as_ref());
        let platform = if transport.is_some_and(|transport| {
            transport.final_transport_kind()
                == Some(primerouter_trust::ReceiptTransportKind::Websocket)
        }) {
                snapshot.and_then(|snapshot| snapshot.websocket.as_deref())
            } else {
                snapshot.and_then(|snapshot| snapshot.http.as_deref())
            };
        platform.unwrap_or_else(|| fallback.as_str()).to_string()
    }
}

pub(crate) struct BoundCompletionRequest {
    request: CompletionRequest,
}

impl BoundCompletionRequest {
    pub(crate) fn new(request: CompletionRequest) -> AttestedWorkerResult<Self> {
        if !request.cpa_passthrough() {
            request.pinned_configuration()?;
        }
        if ordinary_completion(request.inbound_operation())
            && !request.cpa_passthrough()
            && request.wire.body_json.is_none()
        {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionIngressJsonRequired,
                "bind completion request",
                "ordinary completion must retain its admitted wire JSON body",
            ));
        }
        if request.source().channel_code.is_some()
            || request.source().partner_llm_account_key.is_some()
            || request.selected_account().is_some()
        {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionRouteCredentialIdentityMismatch,
                "bind completion request",
                "account state was present before credential selection",
            ));
        }
        Ok(Self { request })
    }

    pub(crate) fn request(&self) -> &CompletionRequest {
        &self.request
    }

    pub(crate) fn after_moderation(self) -> ModeratedCompletionRequest {
        ModeratedCompletionRequest { bound: self }
    }
}

pub(crate) struct ModeratedCompletionRequest {
    bound: BoundCompletionRequest,
}

impl ModeratedCompletionRequest {
    pub(crate) fn attempt(
        self,
        credential: &StoredPartnerCredential,
        upstream_operation: AttestedWorkerProviderEndpoint,
        fingerprint: Option<RequestFingerprintContext>,
        account_changed: bool,
        reasoning_source_key: &str,
    ) -> AttestedWorkerResult<AccountAttempt> {
        let mut request = self.bound.request;
        request.selected_reasoning_source_key = reasoning_source_key.to_string();
        request.observed_upstream = Default::default();
        request.observed_path_mapping = None;
        request.compiled_request = None;
        request.response_plan = None;
        if account_changed {
            request.wire.upstream_headers = None;
        }
        request.bind_account(credential, upstream_operation);
        request.request_fingerprint = fingerprint;
        if let Some(context) = &mut request.request_fingerprint {
            credential.bind_antigravity_project(context);
        }
        crate::domain::reasoning_policy::bind_completion_attempt(
            &mut request,
            credential,
            upstream_operation,
        )?;
        if !credential.is_cpa_oauth() && !request.cpa_passthrough() {
            let pinned = request.pinned_configuration()?;
            if let Some(context) = &mut request.request_fingerprint {
                context.bind_configuration(pinned);
            }
        }
        Ok(AccountAttempt { request })
    }
}

pub(crate) fn agent_directory_mapping(
    request: &CompletionRequest,
) -> AttestedWorkerResult<Option<primerouter_compat_contract::agent::DirectoryMappingDescriptor>> {
    // The selected private module already constructed the descriptor. The host must not
    // reconstruct a vendor mapping from Client hints or execute a native fallback.
    Ok(request.observed_upstream.mapping())
}

pub(crate) struct AccountAttempt {
    request: CompletionRequest,
}

impl AccountAttempt {
    pub(crate) fn into_request(self) -> CompletionRequest {
        self.request
    }

    pub(crate) fn take_content_draft(&mut self) -> CompletionRequest {
        self.request.clone()
    }

    /// The existing same-account TLS retry retains its attempt's raw facts.
    /// Relay-selected account retries still create an independent recording.
    pub(crate) fn with_upstream_observation(
        mut self,
        observation: crate::domain::outbound_observation::OutboundObservation,
    ) -> Self {
        self.request.observed_upstream = observation;
        self
    }

    pub(crate) fn with_prepared_content(mut self, content: PreparedCompletionContent) -> Self {
        self.request.apply_prepared_content(content);
        self
    }

    pub(crate) fn request(&self) -> &CompletionRequest {
        &self.request
    }
}

#[derive(Clone, Copy)]
pub(crate) enum InternalCompletionPurpose {
    Moderation,
    AccountProbe,
}

pub(crate) struct InternalCompletionRequest {
    request: CompletionRequest,
    purpose: InternalCompletionPurpose,
}

impl InternalCompletionRequest {
    pub(crate) fn new(
        mut request: CompletionRequest,
        purpose: InternalCompletionPurpose,
    ) -> AttestedWorkerResult<Self> {
        if ordinary_completion(request.inbound_operation()) && request.wire.body_json.is_none() {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionIngressJsonRequired,
                "construct internal completion request",
                "internal completion requires a Worker-created wire JSON body",
            ));
        }
        // A probe constructs its own first content and does not enter the
        // caller-history binder. Record that real construction observation
        // against the already assigned supplier turn before rendering it.
        if matches!(purpose, InternalCompletionPurpose::AccountProbe)
            && let Some(context) = request.request_fingerprint.as_mut()
            && let Some(turn_id) = context.identity.turn_id.as_ref()
            && context.identity.initial_content_facts.is_none()
        {
            let observed_at_unix_millis = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|error| {
                    AttestedWorkerError::runtime_cause(
                        AttestedWorkerRuntimeStatus::CodexFingerprintContextInvalid,
                        "observe internal completion content construction",
                        primerouter_error_contract::ErrorCause::source(error),
                    )
                })?
                .as_millis() as u64;
            context.identity.initial_content_facts = Some(InitialContentFacts {
                turn_id: turn_id.clone(),
                observed_at_unix_millis,
            });
        }
        request.skip_companion_session = true;
        Ok(Self { request, purpose })
    }

    pub(crate) fn request(&self) -> &CompletionRequest {
        &self.request
    }

    pub(crate) fn purpose(&self) -> UpstreamRequestPurpose {
        match self.purpose {
            InternalCompletionPurpose::Moderation => UpstreamRequestPurpose::Moderation,
            InternalCompletionPurpose::AccountProbe => UpstreamRequestPurpose::AccountProbe,
        }
    }
}

pub(crate) struct CompiledWireRequest {
    request: CompletionRequest,
}

impl CompiledWireRequest {
    pub(crate) fn new(
        request: CompletionRequest,
        _credential: &StoredPartnerCredential,
    ) -> AttestedWorkerResult<Self> {
        if request.upstream_operation().is_none() {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionUpstreamOperationMissing,
                "compile upstream completion request",
                "selected upstream operation is missing",
            ));
        }
        if ordinary_completion(request.inbound_operation())
            && !request.cpa_passthrough()
            && request.wire.body_json.is_none()
        {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CompletionIngressJsonRequired,
                "compile upstream completion request",
                "ordinary completion has no compiled wire body",
            ));
        }
        Ok(Self { request })
    }

    pub(crate) fn validate(self) -> AttestedWorkerResult<ValidatedWireRequest> {
        // Subscription requests are sealed in Stage 5 of `request.compile`.
        // Validate standalone public wire envelopes that bypass `request.compile`.
        if self.request.inbound_operation() == AttestedWorkerProviderEndpoint::OpenAiAlphaSearch
            && let Some(body) = self.request.wire.body_json.as_ref()
        {
            crate::domain::protocol_schema::validate_public_wire_source(
                &self.request.public_contract,
                AttestedWorkerProviderEndpoint::OpenAiAlphaSearch.wire_name(),
                body,
            )?;
        } else if self.request.inbound_operation()
            == AttestedWorkerProviderEndpoint::OpenAiResponses
            && self.request.operation_path().as_deref() == Some("/compact")
            && self.request.compiled_request.is_none()
            && let Some(body) = self.request.wire.body_json.as_ref()
        {
            crate::domain::protocol_schema::validate_public_wire_source(
                &self.request.public_contract,
                operation::OPENAI_RESPONSES_COMPACT,
                body,
            )?;
        }
        Ok(ValidatedWireRequest {
            request: self.request,
        })
    }
}

pub(crate) struct ValidatedWireRequest {
    request: CompletionRequest,
}

impl ValidatedWireRequest {
    pub(crate) fn request(&self) -> &CompletionRequest {
        &self.request
    }
}

impl CompletionRequest {
    pub(crate) fn requested_effort(&self) -> Option<primerouter_core::CanonicalReasoningEffort> {
        crate::domain::completion_ingress::requested_completion_effort(self)
            .ok()
            .flatten()
    }
}
