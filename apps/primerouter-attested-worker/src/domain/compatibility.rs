use super::fingerprint_bundle::ActiveFingerprintBundle;
use crate::domain::completion_request::CompletionRequest;
use std::sync::{Arc, OnceLock};

/// Immutable configuration identity retained through account retries and streams.
#[derive(Clone, Debug)]
pub(crate) struct PinnedFingerprintBundle(
    pub Arc<ActiveFingerprintBundle>,
    pub Arc<OnceLock<primerouter_trust::UsageReceiptCompatibility>>,
    pub Arc<super::protocol_schema::ActiveProtocolSchemaBundle>,
);

impl PinnedFingerprintBundle {
    pub(crate) fn new(
        bundle: Arc<ActiveFingerprintBundle>,
        schema: Arc<super::protocol_schema::ActiveProtocolSchemaBundle>,
    ) -> Self {
        Self(bundle, Arc::new(OnceLock::new()), schema)
    }

    pub(crate) fn current() -> super::error::AttestedWorkerResult<Self> {
        let (bundle, schema) = super::upstream_bundle_set::current_pair()?;
        Ok(Self::new(bundle, schema))
    }
}

impl PartialEq for PinnedFingerprintBundle {
    fn eq(&self, other: &Self) -> bool {
        self.0.revision == other.0.revision
            && self.0.payload_sha256 == other.0.payload_sha256
            && self.2.revision == other.2.revision
            && self.2.payload_sha256 == other.2.payload_sha256
    }
}
impl Eq for PinnedFingerprintBundle {}

impl CompletionRequest {
    pub(crate) fn pinned_configuration(
        &self,
    ) -> super::error::AttestedWorkerResult<PinnedFingerprintBundle> {
        if let Some(bundle) = self.compatibility_bundle.get() {
            return Ok(bundle.clone());
        }
        let bundle = match &self.request_fingerprint {
            Some(context) => context.pinned_compatibility()?,
            None => PinnedFingerprintBundle::current()?,
        };
        Ok(self.compatibility_bundle.get_or_init(|| bundle).clone())
    }
}

/// Apply the public content-reference action without parsing private metadata.
pub(crate) fn apply_responses_history_update(
    state: &mut primerouter_compat_contract::ws::WsTurnState,
    previous: Option<primerouter_compat_contract::source::SourceText>,
    input: primerouter_compat_contract::source::SourceText,
    update: primerouter_compat_contract::ws::WsHistoryUpdate,
) {
    use primerouter_compat_contract::ws::WsHistoryUpdate;
    state.history = match update {
        WsHistoryUpdate::Retain => previous,
        WsHistoryUpdate::Clear => None,
        WsHistoryUpdate::InputRequest => Some(input),
        WsHistoryUpdate::Replace { body } => Some(body),
    };
}
