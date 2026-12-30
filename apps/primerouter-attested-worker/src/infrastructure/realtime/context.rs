use super::*;
use crate::domain::error::AttestedWorkerRuntimeStatus;
use crate::domain::realtime::RealtimeInboundOperation;
use crate::domain::request_fingerprint::RequestFingerprintContext;

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(super) struct AttestedWorkerRealtimeStart {
    #[serde(skip)]
    pub(super) compatibility_bundle:
        OnceLock<crate::domain::compatibility::PinnedFingerprintBundle>,
    #[serde(default)]
    pub(super) public_contract_hash: String,
    #[serde(skip, default = "primerouter_public_api::baseline_public_contract")]
    pub(super) public_contract: Arc<primerouter_public_api::PublicProtocolContract>,
    #[serde(default)]
    pub(super) agent_context: primerouter_compat_contract::agent::AgentRequestContext,
    pub(super) request_id: String,
    pub(super) llm_provider_code: String,
    pub(super) model: String,
    pub(super) execution_route_policy: primerouter_core::relay::ExecutionRoutePolicy,
    #[serde(default)]
    pub(super) reasoning_effort: String,
    #[serde(default)]
    pub(super) reasoning_policy_json: String,
    #[serde(default)]
    pub(super) selected_reasoning_source_key: String,
    #[serde(default)]
    pub(super) inbound_operation: RealtimeInboundOperation,
    #[serde(default)]
    pub(super) upstream_headers: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) request_fingerprint: Option<RequestFingerprintContext>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) allowed_upstream_domains: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(super) allow_byok_exact_hosts: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

pub(super) struct RealtimeContext {
    pub(super) content_offers: std::sync::Mutex<BTreeMap<String, Vec<String>>>,
    pub(super) moderation_reporter: Option<SharedModerationResultReporter>,
    pub(super) native_preparation: std::sync::Mutex<Option<super::preparation::ConnectionState>>,
    pub(super) transport_turn_id: Arc<std::sync::Mutex<String>>,
    pub(super) http_fallback: std::sync::atomic::AtomicBool,
    pub(super) observed_upstream: crate::domain::outbound_observation::OutboundObservation,
    pub(super) connection_metrics: Arc<std::sync::Mutex<UsageReceiptLatencyMetrics>>,
    pub(super) start: AttestedWorkerRealtimeStart,
    pub(super) noise_session: Arc<Mutex<NoiseSession>>,
    pub(super) credential: StoredPartnerCredential,
    pub(super) upstream_route: AttestedWorkerUpstreamRoute,
    pub(super) relay_channel: Channel,
    pub(super) responses_turn_state: Arc<Mutex<Option<String>>>,
    pub(super) current_responses_source_request:
        Arc<std::sync::Mutex<Option<Arc<RealtimeActiveRequest>>>>,
    pub(super) upstream_quota_windows: Arc<Mutex<Vec<QuotaWindowSnapshot>>>,
    pub(super) upstream_response_headers: Arc<Mutex<Option<reqwest::header::HeaderMap>>>,
    pub(super) turn_facts: Arc<
        std::sync::Mutex<BTreeMap<String, crate::domain::upstream_facts::UpstreamFactsRecorder>>,
    >,
    pub(super) path_mapping_statuses:
        std::sync::Mutex<BTreeMap<String, crate::domain::completion_request::PathMappingStatus>>,
    pub(super) status_reporter: SharedPartnerLlmAccountStatusReporter,
}

impl RealtimeContext {
    pub(super) fn pinned_configuration(
        &self,
    ) -> RealtimeResult<&crate::domain::compatibility::PinnedFingerprintBundle> {
        self.start.compatibility_bundle.get().ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid,
                "execute pinned WebSocket compatibility",
                "realtime session compatibility Bundle was not pinned",
            )
        })
    }

    pub(super) fn fingerprint_for_turn(
        &self,
        turn_request_id: &str,
    ) -> Option<RequestFingerprintContext> {
        let active = self
            .current_responses_source_request
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(active) = active
            .as_ref()
            .filter(|active| active.request_id == turn_request_id)
        {
            return active.request_fingerprint.clone();
        }
        self.start
            .request_fingerprint
            .as_ref()
            .map(RequestFingerprintContext::for_new_execution)
    }

    pub(super) fn selected_reasoning_policy(
        &self,
    ) -> RealtimeResult<crate::domain::reasoning_policy::ReasoningPolicy> {
        let invalid = reasoning_target_error;
        let snapshot = crate::domain::reasoning_policy::ReasoningPolicy::parse(
            &self.start.reasoning_policy_json,
        )
        .map_err(invalid)?;
        let target = snapshot
            .for_source(
                &self.start.selected_reasoning_source_key,
                &self.credential.channel_code,
            )
            .map_err(invalid)?;
        target
            .validate_websocket_credential(&self.credential)
            .map_err(invalid)?;
        if target.model != self.start.model
            || target.source_protocol
                != crate::domain::reasoning_policy::ReasoningPolicyProtocol::OpenAi
            || !target
                .bound_effort()
                .eq_ignore_ascii_case(&self.start.reasoning_effort)
        {
            return Err(invalid(
                "realtime execution differs from the selected target".to_string(),
            ));
        }
        Ok(target.clone())
    }

    pub(super) fn with_fingerprint_snapshot(mut self) -> RealtimeResult<Self> {
        self.selected_reasoning_policy()?;
        if self.credential.auth_mode.is_codex_subscription_token()
            && self.start.request_fingerprint.is_none()
        {
            return Err(AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::CodexFingerprintContextMissing,
                "pin Responses WebSocket compatibility",
                "subscription realtime session requires a fingerprint context",
            ));
        }
        if self.start.compatibility_bundle.get().is_none() {
            let pinned = match &self.start.request_fingerprint {
                Some(fingerprint) => fingerprint.pinned_compatibility()?,
                None => crate::domain::compatibility::PinnedFingerprintBundle::current()?,
            };
            self.start.compatibility_bundle.get_or_init(|| pinned);
        }
        self.observed_upstream.set_classification_context(
            crate::domain::outbound_observation::ObservationClassificationContext {
                auth_mode: self.credential.auth_mode,
                channel_id: self.credential.channel_id.clone(),
                provider_code: self.credential.llm_provider_code.clone(),
                channel_code: self.credential.channel_code.clone(),
                model: Some(self.start.model.clone()),
                secret_to_redact: (!self.credential.access_token.is_empty())
                    .then(|| self.credential.access_token.clone()),
                pinned: self.start.compatibility_bundle.get().cloned(),
                response_headers: None,
            },
        );
        let request = super::receipt::realtime_receipt_request(&self, &self.start.request_id);
        let snapshot =
            crate::infrastructure::provider::fingerprint::request_platform_snapshot(&request);
        if let Some(context) = self.start.request_fingerprint.as_mut() {
            context.observed_platforms = Some(snapshot);
        }
        Ok(self)
    }
}

pub(super) fn realtime_directory_mapping(
    context: &RealtimeContext,
) -> RealtimeResult<Option<primerouter_compat_contract::agent::DirectoryMappingDescriptor>> {
    Ok(context.observed_upstream.mapping())
}

pub(super) async fn realtime_codex_turn_state(context: &RealtimeContext) -> Option<String> {
    if !attested_worker_realtime_inbound_is_responses(&context.start) {
        return None;
    }
    context
        .responses_turn_state
        .lock()
        .await
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub(super) async fn open_realtime_context(
    config: &AttestedWorkerConfig,
    enclave_attested_worker: &EnclaveAttestedWorker,
    partner_credentials: &dyn PartnerCredentialRepository,
    relay_channel: &Channel,
    status_reporter: SharedPartnerLlmAccountStatusReporter,
    inbound: &mut dyn RealtimeInbound,
    sender: &RealtimeSender,
    frame: &EncryptedRealtimeFrame,
    selected_llm_provider_channel_code: &str,
    selected_partner_llm_account_key: &str,
    selected_fence: &crate::domain::credential::PartnerCredentialFence,
) -> RealtimeResult<RealtimeContext> {
    ensure_session_start_frame(frame)?;
    let upstream_route = frame.upstream_route.clone().ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeUpstreamRouteMissing,
            "open realtime session",
            "realtime session start requires an upstream route",
        )
    })?;
    let credential = preflight_realtime_selected_credential(
        partner_credentials,
        frame,
        selected_llm_provider_channel_code,
        selected_partner_llm_account_key,
        selected_fence,
    )?;
    let (response_handshake_b64, noise_session) = open_realtime_start_session(
        enclave_attested_worker,
        frame,
        "open realtime worker session",
    )?;
    send_realtime_response_handshake(sender, frame, &response_handshake_b64, false).await?;
    let metadata_frame = receive_realtime_start_metadata(inbound).await?;
    let mut start =
        decrypt_realtime_start_metadata(noise_session.clone(), frame, metadata_frame).await?;
    start.public_contract =
        crate::infrastructure::protocol_schema_control::resolve_public_contract(
            config,
            relay_channel,
            &start.public_contract_hash,
        )
        .await?;
    ensure_frame_matches_start(frame, &start)?;
    let credential = verify_realtime_selected_credential(
        partner_credentials,
        &start,
        selected_llm_provider_channel_code,
        selected_partner_llm_account_key,
        selected_fence,
        credential,
    )?;
    bind_realtime_reasoning_target(&mut start, frame, &credential)?;

    Ok(RealtimeContext {
        content_offers: Default::default(),
        native_preparation: Default::default(),
        moderation_reporter: None,
        transport_turn_id: Arc::new(std::sync::Mutex::new(start.request_id.clone())),
        http_fallback: std::sync::atomic::AtomicBool::new(false),
        connection_metrics: Default::default(),
        observed_upstream: Default::default(),
        start,
        noise_session,
        credential,
        upstream_route,
        relay_channel: relay_channel.clone(),
        responses_turn_state: Arc::new(Mutex::new(None)),
        current_responses_source_request: Arc::new(std::sync::Mutex::new(None)),
        upstream_quota_windows: Arc::new(Mutex::new(Vec::new())),
        upstream_response_headers: Arc::new(Mutex::new(None)),
        turn_facts: Default::default(),
        path_mapping_statuses: Default::default(),
        status_reporter,
    }
    .with_fingerprint_snapshot()?)
}

pub(super) fn preflight_realtime_selected_credential(
    partner_credentials: &dyn PartnerCredentialRepository,
    frame: &EncryptedRealtimeFrame,
    selected_llm_provider_channel_code: &str,
    selected_partner_llm_account_key: &str,
    selected_fence: &crate::domain::credential::PartnerCredentialFence,
) -> RealtimeResult<StoredPartnerCredential> {
    let start = AttestedWorkerRealtimeStart {
        compatibility_bundle: Default::default(),
        public_contract_hash: String::new(),
        public_contract: primerouter_public_api::baseline_public_contract(),
        agent_context: Default::default(),
        request_id: frame.request_id.clone(),
        llm_provider_code: frame.llm_provider_code.clone(),
        model: frame.model.clone(),
        execution_route_policy: Default::default(),
        reasoning_effort: require_realtime_reasoning_effort(&frame.reasoning_effort)?,
        reasoning_policy_json: frame.reasoning_policy_json.clone(),
        selected_reasoning_source_key: frame.selected_reasoning_source_key.clone(),
        inbound_operation: realtime_inbound_operation(frame)?,
        upstream_headers: None,
        request_fingerprint: RequestFingerprintContext::parse(
            &frame.request_fingerprint_context_json,
        ),
        allowed_upstream_domains: Vec::new(),
        allow_byok_exact_hosts: false,
    };
    select_realtime_credential(
        partner_credentials,
        &start,
        selected_llm_provider_channel_code,
        selected_partner_llm_account_key,
        selected_fence,
    )
}

pub(super) fn verify_realtime_selected_credential(
    partner_credentials: &dyn PartnerCredentialRepository,
    start: &AttestedWorkerRealtimeStart,
    selected_llm_provider_channel_code: &str,
    selected_partner_llm_account_key: &str,
    selected_fence: &crate::domain::credential::PartnerCredentialFence,
    preflight: StoredPartnerCredential,
) -> RealtimeResult<StoredPartnerCredential> {
    let selected_llm_provider_channel_code = selected_llm_provider_channel_code.trim();
    let selected_partner_llm_account_key = selected_partner_llm_account_key.trim();
    if preflight.llm_provider_code == start.llm_provider_code
        && preflight.channel_code == selected_llm_provider_channel_code
        && preflight.partner_llm_account_key == selected_partner_llm_account_key
        && preflight.matches_fence(selected_fence)
    {
        preflight.require_execution_route(
            &start.execution_route_policy,
            &start.llm_provider_code,
            &start.model,
            &start.allowed_upstream_domains,
            start.allow_byok_exact_hosts,
        )?;
        return Ok(preflight);
    }
    select_realtime_credential(
        partner_credentials,
        start,
        selected_llm_provider_channel_code,
        selected_partner_llm_account_key,
        selected_fence,
    )
}

pub(super) fn open_realtime_start_session(
    enclave_attested_worker: &EnclaveAttestedWorker,
    frame: &EncryptedRealtimeFrame,
    operation: &'static str,
) -> RealtimeResult<(String, Arc<Mutex<NoiseSession>>)> {
    let (response_handshake_b64, session) = enclave_attested_worker
        .open_realtime_start(&frame.request_id, &frame.noise_handshake_b64)
        .map_err(|error| {
            AttestedWorkerError::runtime(
                crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeWorkerFrameEncryptFailed,
                operation,
                error,
            )
        })?;
    Ok((response_handshake_b64, Arc::new(Mutex::new(session))))
}

pub(super) async fn send_realtime_response_handshake(
    sender: &RealtimeSender,
    start_frame: &EncryptedRealtimeFrame,
    response_handshake_b64: &str,
    resume_checkpoint_committed: bool,
) -> RealtimeResult<()> {
    sender
        .send(Ok(realtime_frame(
            start_frame,
            0,
            RealtimeFrameKind::SessionStart,
            response_handshake_b64.to_string(),
            None,
            None,
            None,
            None,
            resume_checkpoint_committed,
        )))
        .await
        .map_err(|error| {
            AttestedWorkerError::runtime(
                crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeSessionStartFrameWriteFailed,
                "send realtime session_start frame",
                error,
            )
        })
}

pub(super) async fn receive_realtime_start_metadata(
    inbound: &mut dyn RealtimeInbound,
) -> RealtimeResult<EncryptedRealtimeFrame> {
    inbound
        .receive()
        .await
        .map_err(|error| {
            AttestedWorkerError::runtime(
                crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeStartMetadataReadFailed,
                "receive realtime start metadata frame",
                error,
            )
        })?
        .ok_or_else(|| {
            AttestedWorkerError::runtime_message(
                AttestedWorkerRuntimeStatus::RealtimeStartMetadataFrameMissing,
                "receive realtime start metadata frame",
                "realtime stream closed before encrypted start metadata",
            )
        })
}

pub(super) async fn decrypt_realtime_start_metadata(
    noise_session: Arc<Mutex<NoiseSession>>,
    start_frame: &EncryptedRealtimeFrame,
    metadata_frame: EncryptedRealtimeFrame,
) -> RealtimeResult<AttestedWorkerRealtimeStart> {
    if metadata_frame.kind != RealtimeFrameKind::ClientMessage {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeStartMetadataFrameKindInvalid,
            "validate realtime start metadata frame",
            "realtime start metadata frame must be client_message",
        ));
    }
    if metadata_frame.session_id != start_frame.session_id
        || metadata_frame.request_id != start_frame.request_id
    {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeStartMetadataFrameSessionMismatch,
            "validate realtime start metadata frame",
            "realtime start metadata frame does not match session_start",
        ));
    }
    if metadata_frame.sequence != 1 {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeStartMetadataFrameSequenceInvalid,
            "validate realtime start metadata frame",
            "realtime start metadata frame sequence must be 1",
        ));
    }
    let payload = metadata_frame.payload.ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeStartMetadataFramePayloadMissing,
            "validate realtime start metadata frame",
            "realtime start metadata frame missing encrypted payload",
        )
    })?;
    let mut session = noise_session.lock().await;
    let mut start: AttestedWorkerRealtimeStart = session
        .decrypt_attested_worker_json(&payload)
        .map_err(|error| {
            AttestedWorkerError::runtime(
                crate::domain::error::AttestedWorkerRuntimeStatus::RealtimeStartMetadataDecryptFailed,
                "decrypt realtime start metadata frame",
                error,
            )
        })?;
    start.reasoning_effort = require_realtime_reasoning_effort(&start_frame.reasoning_effort)?;
    start.reasoning_policy_json = start_frame.reasoning_policy_json.clone();
    start.selected_reasoning_source_key = start_frame.selected_reasoning_source_key.clone();
    start.inbound_operation = realtime_inbound_operation(start_frame)?;
    start.request_fingerprint =
        RequestFingerprintContext::parse(&start_frame.request_fingerprint_context_json);
    Ok(start)
}

fn require_realtime_reasoning_effort(value: &str) -> RealtimeResult<String> {
    use crate::domain::reasoning_policy::BoundReasoningEffort;
    use primerouter_core::CanonicalReasoningEffort;
    let normalized = value.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionReasoningEffortMissing,
            "validate realtime reasoning effort",
            "Relay realtime session start did not contain a resolved reasoning effort",
        ));
    }
    let parsed = BoundReasoningEffort::parse(&normalized);
    let supported = match parsed {
        Some(BoundReasoningEffort::Unspecified) => true,
        Some(BoundReasoningEffort::Canonical(effort)) => {
            effort != CanonicalReasoningEffort::Disabled
        }
        _ => false,
    };
    if !supported {
        return Err(AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::CompletionReasoningEffortUnsupported,
            "validate realtime reasoning effort",
            format!("unsupported resolved realtime reasoning effort {normalized}"),
        ));
    }
    Ok(normalized)
}

fn realtime_inbound_operation(
    frame: &EncryptedRealtimeFrame,
) -> RealtimeResult<RealtimeInboundOperation> {
    RealtimeInboundOperation::from_wire_name(&frame.inbound_operation).ok_or_else(|| {
        AttestedWorkerError::runtime_message(
            AttestedWorkerRuntimeStatus::RealtimeInboundOperationUnsupported,
            "decode realtime inbound operation",
            format!(
                "unsupported realtime inbound_operation={}",
                frame.inbound_operation
            ),
        )
    })
}

fn reasoning_target_error(message: String) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::CompletionReasoningEffortMismatch,
        "bind realtime selected reasoning target",
        message,
    )
}

pub(super) fn bind_realtime_reasoning_target(
    start: &mut AttestedWorkerRealtimeStart,
    frame: &EncryptedRealtimeFrame,
    credential: &StoredPartnerCredential,
) -> RealtimeResult<()> {
    let invalid = reasoning_target_error;
    if frame.reasoning_policy_json != start.reasoning_policy_json
        || frame.selected_llm_provider_channel_code.trim() != credential.channel_code
    {
        return Err(invalid(
            "realtime snapshot or selected channel changed".to_string(),
        ));
    }
    let snapshot =
        crate::domain::reasoning_policy::ReasoningPolicy::parse(&start.reasoning_policy_json)
            .map_err(invalid)?;
    let target = snapshot
        .for_source(
            &start.selected_reasoning_source_key,
            &credential.channel_code,
        )
        .map_err(invalid)?;
    target
        .validate_websocket_credential(credential)
        .map_err(invalid)?;
    if target.model != start.model
        || target.source_protocol
            != crate::domain::reasoning_policy::ReasoningPolicyProtocol::OpenAi
        || !target
            .bound_effort()
            .eq_ignore_ascii_case(&frame.reasoning_effort)
    {
        return Err(invalid(
            "realtime frame differs from its selected reasoning target".to_string(),
        ));
    }
    start.reasoning_effort = target.bound_effort().to_ascii_lowercase();
    Ok(())
}
