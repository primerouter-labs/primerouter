use crate::domain::compatibility::PinnedFingerprintBundle;
use primerouter_trust::{PartnerCredentialAuthMode, UsageReceiptUpstream};
use reqwest::header::HeaderMap;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub(crate) struct ObservationClassificationContext {
    pub(crate) auth_mode: PartnerCredentialAuthMode,
    pub(crate) channel_id: String,
    pub(crate) provider_code: String,
    pub(crate) channel_code: String,
    pub(crate) model: Option<String>,
    pub(crate) secret_to_redact: Option<String>,
    pub(crate) pinned: Option<PinnedFingerprintBundle>,
    pub(crate) response_headers: Option<HeaderMap>,
}

impl std::fmt::Debug for ObservationClassificationContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ObservationClassificationContext")
            .field("auth_mode", &self.auth_mode)
            .field("channel_id", &self.channel_id)
            .field("provider_code", &self.provider_code)
            .field("channel_code", &self.channel_code)
            .field("model", &self.model)
            .field(
                "secret_to_redact",
                &self.secret_to_redact.as_ref().map(|_| "[redacted]"),
            )
            .field("has_pinned", &self.pinned.is_some())
            .field("has_response_headers", &self.response_headers.is_some())
            .finish()
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct OutboundObservation {
    transports: Arc<Mutex<Vec<std::sync::Weak<dyn TransportObservation>>>>,
    upstream: Arc<Mutex<Option<UsageReceiptUpstream>>>,
    mapping: Arc<Mutex<Option<primerouter_compat_contract::agent::DirectoryMappingDescriptor>>>,
    path_mapping_status: Arc<Mutex<Option<super::completion_request::PathMappingStatus>>>,
    agent_context: Arc<Mutex<Option<primerouter_compat_contract::agent::AgentRequestContext>>>,
    classification: Arc<Mutex<Option<ObservationClassificationContext>>>,
    facts: super::upstream_facts::UpstreamFactsRecorder,
}

pub(crate) trait TransportObservation: std::fmt::Debug + Send + Sync {
    fn failure(&self, error: &super::error::AttestedWorkerError);
}

impl OutboundObservation {
    pub(crate) fn recorder(&self) -> &super::upstream_facts::UpstreamFactsRecorder {
        &self.facts
    }
    pub(crate) fn facts(&self) -> super::upstream_facts::UpstreamFactsHandle {
        self.facts.handle()
    }
    /// Share endpoint/mapping/transport observations while selecting an existing turn recording.
    pub(crate) fn for_turn(&self, facts: super::upstream_facts::UpstreamFactsRecorder) -> Self {
        Self {
            facts,
            path_mapping_status: Default::default(),
            agent_context: Default::default(),
            ..self.clone()
        }
    }

    pub(crate) fn register_transport(&self, observation: Arc<dyn TransportObservation>) {
        let mut transports = self.transports.lock().unwrap_or_else(|p| p.into_inner());
        transports.retain(|item| item.strong_count() > 0);
        transports.push(Arc::downgrade(&observation));
    }
    pub(crate) fn transport_failure(&self, error: &super::error::AttestedWorkerError) {
        for observer in self
            .transports
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter_map(std::sync::Weak::upgrade)
        {
            observer.failure(error);
        }
    }

    pub(crate) fn set_mapping(
        &self,
        mapping: Option<primerouter_compat_contract::agent::DirectoryMappingDescriptor>,
    ) {
        *self.mapping.lock().unwrap_or_else(|e| e.into_inner()) = mapping;
    }
    pub(crate) fn mapping(
        &self,
    ) -> Option<primerouter_compat_contract::agent::DirectoryMappingDescriptor> {
        self.mapping
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(crate) fn set_path_mapping_status(
        &self,
        status: Option<super::completion_request::PathMappingStatus>,
    ) {
        *self
            .path_mapping_status
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = status;
    }
    pub(crate) fn path_mapping_status(
        &self,
    ) -> Option<super::completion_request::PathMappingStatus> {
        *self
            .path_mapping_status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn set_agent_context(
        &self,
        agent_context: Option<primerouter_compat_contract::agent::AgentRequestContext>,
    ) {
        *self
            .agent_context
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = agent_context;
    }
    pub(crate) fn agent_context(
        &self,
    ) -> Option<primerouter_compat_contract::agent::AgentRequestContext> {
        self.agent_context
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(crate) fn set_classification_context(&self, context: ObservationClassificationContext) {
        let mut slot = self.classification.lock().unwrap_or_else(|e| e.into_inner());
        let existing_headers = slot.as_ref().and_then(|c| c.response_headers.clone());
        let existing_pinned = slot.as_ref().and_then(|c| c.pinned.clone());
        let mut next = context;
        if next.response_headers.is_none() {
            next.response_headers = existing_headers;
        }
        if next.pinned.is_none() {
            next.pinned = existing_pinned;
        }
        *slot = Some(next);
    }

    pub(crate) fn classification_context(&self) -> Option<ObservationClassificationContext> {
        self.classification
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(crate) fn set_pinned(&self, pinned: Option<PinnedFingerprintBundle>) {
        if let Some(pinned) = pinned
            && let Some(context) = self
                .classification
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_mut()
        {
            context.pinned = Some(pinned);
        }
    }

    pub(crate) fn set_response_headers(&self, headers: HeaderMap) {
        if let Some(context) = self
            .classification
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            context.response_headers = Some(headers);
        }
    }
}

impl std::ops::Deref for OutboundObservation {
    type Target = Mutex<Option<UsageReceiptUpstream>>;
    fn deref(&self) -> &Self::Target {
        &self.upstream
    }
}
impl PartialEq for OutboundObservation {
    fn eq(&self, other: &Self) -> bool {
        let left = self
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        let right = other
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        left == right
    }
}
impl Eq for OutboundObservation {}
