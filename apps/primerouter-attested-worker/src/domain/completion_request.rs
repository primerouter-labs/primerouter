use crate::domain::enclave_attested_worker::{
    AttestedWorkerCompletionRequest, AttestedWorkerCompletionResponseHistoryItem,
    AttestedWorkerProviderEndpoint, AttestedWorkerRequestCharacteristic, ServerCompletionPolicy,
};
use crate::domain::request_fingerprint::RequestFingerprintContext;
use primerouter_compat_contract::{
    BodyCompression,
    history::CompletionHistory,
    request::{CompiledRequestOutput, OpaqueResponsePlan},
    source::SourceText,
    transport::WireHeader,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct SharedCompatTurnGuard(
    Arc<Mutex<Option<crate::infrastructure::compat_session::TurnRegistrationGuard>>>,
);

impl std::fmt::Debug for SharedCompatTurnGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SharedCompatTurnGuard")
    }
}

impl PartialEq for SharedCompatTurnGuard {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for SharedCompatTurnGuard {}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct PrecompressedOutboundBody {
    source: SourceText,
    encoding: BodyCompression,
    bytes: bytes::Bytes,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PathMappingStatus {
    Mapped,
    Unmapped,
    Unsupported,
}

impl PathMappingStatus {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Mapped => "MAPPED",
            Self::Unmapped => "UNMAPPED",
            Self::Unsupported => "UNSUPPORTED",
        }
    }
}

/// Internal request preparation. The original decrypted request is never mutated by
/// account retries or final supplier rendering, and is never serialized through this internal type.
#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct CompletionRequest {
    source: Arc<AttestedWorkerCompletionRequest>,
    account: Option<SelectedCompletionAccount>,
    pub(crate) wire: CompletionWirePayload,
    pub(crate) compatibility_bundle:
        std::sync::OnceLock<crate::domain::compatibility::PinnedFingerprintBundle>,
    pub(crate) public_contract: Arc<primerouter_public_api::PublicProtocolContract>,
    pub(crate) observed_upstream: crate::domain::outbound_observation::OutboundObservation,
    pub(crate) observed_path_mapping: Option<PathMappingStatus>,
    pub(crate) reasoning_policy_sha256: Option<String>,
    pub(crate) reasoning_policy_json: String,
    pub(crate) selected_reasoning_source_key: String,
    pub(crate) parsed_reasoning_policy: Option<crate::domain::reasoning_policy::ReasoningPolicy>,
    pub(crate) agent_context: primerouter_compat_contract::agent::AgentRequestContext,
    pub(crate) reasoning_effort: String,
    /// Opaque response/stream translation plan produced by `request.compile`.
    pub(crate) response_plan: Option<OpaqueResponsePlan>,
    /// Sealed outbound wire request + transport + diagnostics produced by `request.compile`.
    pub(crate) compiled_request: Option<CompiledRequestOutput>,
    pub(crate) precompressed_outbound_body: Option<PrecompressedOutboundBody>,
    compat_turn_guard: SharedCompatTurnGuard,
    pub(crate) admitted_public_request:
        Option<crate::domain::completion_admission::PublicRequestAdmission>,
    pub(crate) client_response_stream: bool,
    pub(crate) selected_cpa_channel: bool,
    /// True for internal Worker probes (moderation, route monitor) that have no
    /// user turn completion lifecycle and must not register pending companion turns.
    pub(crate) skip_companion_session: bool,
    pub(crate) server_completion_policy: Option<ServerCompletionPolicy>,
    pub(crate) request_fingerprint: Option<RequestFingerprintContext>,
    pub(crate) completion_response_history: Arc<Vec<AttestedWorkerCompletionResponseHistoryItem>>,
    pub(crate) reasoning_content_by_id: Arc<BTreeMap<String, String>>,
}

impl CompletionRequest {
    pub(crate) fn from_source(source: AttestedWorkerCompletionRequest) -> Self {
        Self {
            account: None,
            wire: CompletionWirePayload {
                body_json: source.body_json.clone().map(Into::into),
                body_bytes: source.body_bytes.clone(),
                body_content_type: source.body_content_type.clone(),
                upstream_headers: source.upstream_headers.clone(),
                http_method: source.http_method,
            },
            compatibility_bundle: Default::default(),
            public_contract: primerouter_public_api::baseline_public_contract(),
            observed_upstream: Default::default(),
            observed_path_mapping: Default::default(),
            reasoning_policy_sha256: Default::default(),
            reasoning_policy_json: Default::default(),
            selected_reasoning_source_key: String::new(),
            parsed_reasoning_policy: None,
            agent_context: source.agent_context.clone(),
            reasoning_effort: source.reasoning_effort.clone(),
            response_plan: None,
            compiled_request: None,
            precompressed_outbound_body: None,
            compat_turn_guard: SharedCompatTurnGuard::default(),
            admitted_public_request: Default::default(),
            client_response_stream: Default::default(),
            selected_cpa_channel: false,
            skip_companion_session: false,
            server_completion_policy: Default::default(),
            request_fingerprint: source.request_fingerprint.clone(),
            completion_response_history: source.completion_response_history.clone(),
            reasoning_content_by_id: source.reasoning_content_by_id.clone(),
            source: Arc::new(source),
        }
    }

    pub(crate) fn attach_compat_turn_guard(
        &self,
        guard: crate::infrastructure::compat_session::TurnRegistrationGuard,
    ) {
        *self
            .compat_turn_guard
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(guard);
    }

    pub(crate) fn set_precompressed_body(
        &mut self,
        source: SourceText,
        encoding: BodyCompression,
        bytes: bytes::Bytes,
    ) {
        self.precompressed_outbound_body = Some(PrecompressedOutboundBody {
            source,
            encoding,
            bytes,
        });
    }

    pub(crate) fn precompressed_body(
        &self,
        source: &SourceText,
        encoding: BodyCompression,
    ) -> Option<bytes::Bytes> {
        let cached = self.precompressed_outbound_body.as_ref()?;
        (cached.encoding == encoding && cached.source.same(source)).then(|| cached.bytes.clone())
    }

    pub(crate) fn binding_context(&self) -> primerouter_compat_contract::BindingContext {
        self.request_fingerprint
            .as_ref()
            .map(|context| context.binding.clone())
            .unwrap_or_default()
    }

    pub(crate) fn source(&self) -> &AttestedWorkerCompletionRequest {
        &self.source
    }

    pub(crate) fn allowed_upstream_domains(&self) -> &[String] {
        &self.source.allowed_upstream_domains
    }

    pub(crate) fn allow_byok_exact_hosts(&self) -> bool {
        self.source.allow_byok_exact_hosts
    }

    pub(crate) fn source_wire_headers(&self) -> Vec<WireHeader> {
        self.wire
            .upstream_headers
            .as_ref()
            .or(self.source.upstream_headers.as_ref())
            .into_iter()
            .flat_map(|headers| headers.iter())
            .filter(|(name, _)| {
                !crate::domain::fingerprint_bundle::headers::credential_header(name)
            })
            .map(|(name, value)| WireHeader::new(name.clone(), value.clone()))
            .collect()
    }

    pub(crate) fn completion_history(&self) -> CompletionHistory {
        CompletionHistory {
            response_history: self
                .completion_response_history
                .iter()
                .filter_map(|item| serde_json::to_value(item).ok())
                .collect(),
            reasoning_content_by_id: (*self.reasoning_content_by_id).clone(),
        }
    }

    pub(crate) fn public_contract_hash(&self) -> &String {
        &self.source.public_contract_hash
    }
    pub(crate) fn request_id(&self) -> &String {
        &self.source.request_id
    }
    pub(crate) fn llm_provider_code(&self) -> &String {
        self.account
            .as_ref()
            .map(|account| &account.llm_provider_code)
            .unwrap_or(&self.source.llm_provider_code)
    }
    pub(crate) fn model(&self) -> &String {
        &self.source.model
    }
    pub(crate) fn execution_route_policy(&self) -> &primerouter_core::relay::ExecutionRoutePolicy {
        &self.source.execution_route_policy
    }
    pub(crate) fn inbound_operation(&self) -> AttestedWorkerProviderEndpoint {
        self.source.inbound_operation
    }
    pub(crate) fn operation_path(&self) -> &Option<String> {
        &self.source.operation_path
    }
    pub(crate) fn http_method(&self) -> Option<primerouter_core::protocol::HttpMethod> {
        self.wire.http_method.or(self.source.http_method)
    }
    pub(crate) fn request_characteristics(&self) -> &Vec<AttestedWorkerRequestCharacteristic> {
        &self.source.request_characteristics
    }
}

/// Only an actual selected credential can produce this complete account binding.
#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct SelectedCompletionAccount {
    pub(crate) llm_provider_code: String,
    pub(crate) channel_id: String,
    pub(crate) channel_code: String,
    pub(crate) partner_llm_account_key: String,
    pub(crate) partner_llm_account_key_type: String,
    pub(crate) upstream_operation: AttestedWorkerProviderEndpoint,
}

/// Supplier projection. Mutating it cannot replace the original authenticated body.
#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub(crate) struct CompletionWirePayload {
    pub(crate) body_json: Option<SourceText>,
    pub(crate) body_bytes: Option<bytes::Bytes>,
    pub(crate) body_content_type: Option<String>,
    pub(crate) upstream_headers: Option<BTreeMap<String, String>>,
    pub(crate) http_method: Option<primerouter_core::protocol::HttpMethod>,
}

/// The complete content result of ingress admission/attempt preparation.
/// Execution identity, fixed configuration, authorization and metering bindings
/// cannot be replaced by this result.
pub(crate) struct PreparedCompletionContent {
    wire: CompletionWirePayload,
    agent_context: primerouter_compat_contract::agent::AgentRequestContext,
    admitted_public_request: Option<crate::domain::completion_admission::PublicRequestAdmission>,
    client_response_stream: bool,
    completion_response_history: Arc<Vec<AttestedWorkerCompletionResponseHistoryItem>>,
    reasoning_content_by_id: Arc<BTreeMap<String, String>>,
    observed_path_mapping: Option<PathMappingStatus>,
    directory_mapping: Option<primerouter_compat_contract::agent::DirectoryMappingDescriptor>,
}

impl PreparedCompletionContent {
    pub(crate) fn from_draft(draft: CompletionRequest) -> Self {
        Self {
            directory_mapping: draft.observed_upstream.mapping(),
            wire: draft.wire,
            agent_context: draft.agent_context,
            admitted_public_request: draft.admitted_public_request,
            client_response_stream: draft.client_response_stream,
            completion_response_history: draft.completion_response_history,
            reasoning_content_by_id: draft.reasoning_content_by_id,
            observed_path_mapping: draft.observed_path_mapping,
        }
    }
}

impl CompletionRequest {
    pub(super) fn apply_prepared_content(&mut self, content: PreparedCompletionContent) {
        self.wire = content.wire;
        self.agent_context = content.agent_context;
        self.admitted_public_request = content.admitted_public_request;
        self.client_response_stream = content.client_response_stream;
        self.completion_response_history = content.completion_response_history;
        self.reasoning_content_by_id = content.reasoning_content_by_id;
        self.observed_path_mapping = content.observed_path_mapping;
        self.observed_upstream
            .set_mapping(content.directory_mapping);
        if let Some(status) = content.observed_path_mapping {
            self.observed_upstream.set_path_mapping_status(Some(status));
        }
    }

    /// Synchronize compilation observations (resolved agent context and path mapping status)
    /// written onto the shared `observed_upstream` handle back onto this request envelope
    /// before response delivery or receipt signing reads its fields directly.
    pub(crate) fn sync_observed_compilation(&mut self) {
        if let Some(agent_context) = self.observed_upstream.agent_context() {
            self.agent_context = agent_context;
        }
        if let Some(status) = self.observed_upstream.path_mapping_status() {
            self.observed_path_mapping = Some(status);
        }
    }

    pub(crate) fn selected_account(&self) -> Option<&SelectedCompletionAccount> {
        self.account.as_ref()
    }
    pub(crate) fn bind_account(
        &mut self,
        credential: &crate::domain::credential::StoredPartnerCredential,
        upstream_operation: AttestedWorkerProviderEndpoint,
    ) {
        self.selected_cpa_channel = crate::domain::cpa::is_cpa_channel(&credential.channel_code);
        self.account = Some(SelectedCompletionAccount {
            llm_provider_code: credential.llm_provider_code.clone(),
            channel_id: credential.channel_id.clone(),
            channel_code: credential.channel_code.clone(),
            partner_llm_account_key: credential.partner_llm_account_key.clone(),
            partner_llm_account_key_type: credential.partner_llm_account_key_type.clone(),
            upstream_operation,
        });
        self.observed_upstream.set_classification_context(
            crate::domain::outbound_observation::ObservationClassificationContext {
                auth_mode: credential.auth_mode,
                channel_id: credential.channel_id.clone(),
                provider_code: credential.llm_provider_code.clone(),
                channel_code: credential.channel_code.clone(),
                model: Some(self.source.model.clone()),
                secret_to_redact: (!credential.access_token.is_empty())
                    .then(|| credential.access_token.clone()),
                pinned: self.compatibility_bundle.get().cloned(),
                response_headers: None,
            },
        );
    }
    pub(crate) fn channel_code(&self) -> Option<&str> {
        self.account
            .as_ref()
            .map(|account| account.channel_code.as_str())
    }

    pub(crate) fn cpa_passthrough(&self) -> bool {
        self.selected_cpa_channel
            || self
                .channel_code()
                .is_some_and(crate::domain::cpa::is_cpa_channel)
            || self
                .request_fingerprint
                .as_ref()
                .and_then(|context| context.execution.as_ref())
                .is_some_and(|config| {
                    config
                        .endpoints
                        .iter()
                        .any(|endpoint| endpoint.is_cpa_sidecar())
                })
    }
    pub(crate) fn partner_llm_account_key(&self) -> Option<&str> {
        self.account
            .as_ref()
            .map(|account| account.partner_llm_account_key.as_str())
    }
    pub(crate) fn partner_llm_account_key_type(&self) -> Option<&str> {
        self.account
            .as_ref()
            .map(|account| account.partner_llm_account_key_type.as_str())
    }
    pub(crate) fn upstream_operation(&self) -> Option<AttestedWorkerProviderEndpoint> {
        self.account
            .as_ref()
            .map(|account| account.upstream_operation)
    }
    /// A realtime turn has a new source identity; it never mutates a previous turn's source.
    pub(crate) fn for_turn(&self, request_id: String) -> Self {
        let mut source = self.source.as_ref().clone();
        source.request_id = request_id;
        let mut next = self.clone();
        next.source = Arc::new(source);
        next
    }

    /// Sub-operation execution (such as Antigravity `webSearchModelIds` substitution)
    /// runs against the substituted model while sharing the original request's
    /// `observed_upstream` recorder so receipt metering stays bound to the caller's model.
    pub(crate) fn with_execution_model(&self, model: String) -> Self {
        let mut source = self.source.as_ref().clone();
        source.model = model;
        let mut next = self.clone();
        next.source = Arc::new(source);
        next.compiled_request = None;
        next.response_plan = None;
        next.request_fingerprint = next
            .request_fingerprint
            .as_ref()
            .map(RequestFingerprintContext::for_new_execution);
        next
    }
}
