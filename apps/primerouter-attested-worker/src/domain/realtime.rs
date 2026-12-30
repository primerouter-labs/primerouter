use crate::domain::completion_request::PathMappingStatus;
use crate::domain::enclave_attested_worker::AttestedWorkerCompletionResponseHistoryItem;
use primerouter_compat_contract::{history::CompletionHistory, source::SourceText};
use primerouter_core::CanonicalReasoningEffort;
use std::{collections::VecDeque, sync::Arc};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize, Eq, PartialEq)]
pub(crate) enum RealtimeInboundOperation {
    #[default]
    Unspecified,
    #[serde(rename = "openai.responses.websocket")]
    OpenAiResponsesWebsocket,
}

impl RealtimeInboundOperation {
    pub(crate) fn from_wire_name(value: &str) -> Option<Self> {
        match value.trim() {
            primerouter_core::protocol::operation::OPENAI_RESPONSES_WEBSOCKET => {
                Some(Self::OpenAiResponsesWebsocket)
            }
            _ => None,
        }
    }

    pub(crate) fn is_responses_websocket(self) -> bool {
        self == Self::OpenAiResponsesWebsocket
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct RealtimeTurnRequestId(String);

impl RealtimeTurnRequestId {
    pub(crate) fn parse(value: impl Into<String>) -> Result<Self, RealtimeTurnQueueError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(RealtimeTurnQueueError::MissingRequestId);
        }
        let parsed =
            Uuid::parse_str(&value).map_err(|_| RealtimeTurnQueueError::InvalidRequestId)?;
        if parsed.get_version_num() != 7 {
            return Err(RealtimeTurnQueueError::InvalidRequestId);
        }
        Ok(Self(value))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct RealtimeQueuedTurn {
    request_id: RealtimeTurnRequestId,
    request: BoundRealtimeRequest,
}

impl RealtimeQueuedTurn {
    pub(crate) fn into_parts(self) -> (RealtimeTurnRequestId, BoundRealtimeRequest) {
        (self.request_id, self.request)
    }
}

/// The public request body of a realtime turn: its text, which is the client message itself or a
/// part of it, never a second tree of the same content.
#[derive(Debug, Clone)]
pub(crate) struct RealtimePublicBody {
    source: SourceText,
}

impl RealtimePublicBody {
    pub(crate) fn new(source: SourceText, range: std::ops::Range<usize>) -> Self {
        Self {
            source: if range == (0..source.len()) {
                source
            } else {
                SourceText::from_parts(
                    source
                        .slice_parts(range.start, range.len())
                        .expect("public realtime body is a range in the admitted message"),
                )
            },
        }
    }

    pub(crate) fn source(&self) -> &SourceText {
        &self.source
    }
}

impl PartialEq for RealtimePublicBody {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}
impl Eq for RealtimePublicBody {}

/// Admitted realtime client turn carrying the immutable raw message, public body slice,
/// encrypted history envelope, and original requested effort for ABI v1 `request.compile`.
#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct BoundRealtimeRequest {
    raw_message: SourceText,
    public_body: Option<RealtimePublicBody>,
    history: Arc<CompletionHistory<AttestedWorkerCompletionResponseHistoryItem, String>>,
    original_effort: Option<CanonicalReasoningEffort>,
}

impl BoundRealtimeRequest {
    pub(crate) fn new(
        raw_message: SourceText,
        public_body: Option<RealtimePublicBody>,
        history: Arc<CompletionHistory<AttestedWorkerCompletionResponseHistoryItem, String>>,
        original_effort: Option<CanonicalReasoningEffort>,
    ) -> Self {
        Self {
            raw_message,
            public_body,
            history,
            original_effort,
        }
    }

    pub(crate) fn raw_message(&self) -> &SourceText {
        &self.raw_message
    }

    pub(crate) fn public_body(&self) -> Option<&RealtimePublicBody> {
        self.public_body.as_ref()
    }

    pub(crate) fn history(
        &self,
    ) -> &Arc<CompletionHistory<AttestedWorkerCompletionResponseHistoryItem, String>> {
        &self.history
    }

    pub(crate) fn completion_history(&self) -> CompletionHistory {
        CompletionHistory {
            response_history: self
                .history
                .response_history
                .iter()
                .filter_map(|item| serde_json::to_value(item).ok())
                .collect(),
            reasoning_content_by_id: self.history.reasoning_content_by_id.clone(),
        }
    }

    pub(crate) fn original_effort(&self) -> Option<CanonicalReasoningEffort> {
        self.original_effort
    }
}

/// The existing active turn's immutable source and the mapping actually applied
/// to its content. Shared with its transport send, never a session-history cache.
#[derive(Debug, Clone)]
pub(crate) struct RealtimeActiveRequest {
    pub(crate) request_id: String,
    pub(crate) request: BoundRealtimeRequest,
    pub(crate) request_fingerprint:
        Option<crate::domain::request_fingerprint::RequestFingerprintContext>,
    pub(crate) mapping_context: Option<primerouter_compat_contract::agent::AgentRequestContext>,
    pub(crate) mapping_status: Option<PathMappingStatus>,
    pub(crate) directory_mapping:
        Option<primerouter_compat_contract::agent::DirectoryMappingDescriptor>,
}

#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub(crate) struct RealtimeTurnQueue {
    current: Option<RealtimeTurnRequestId>,
    pending: VecDeque<RealtimeQueuedTurn>,
    phase: RealtimeTurnPhase,
}

#[derive(Debug, Clone, Copy, Default, Eq, PartialEq)]
enum RealtimeTurnPhase {
    #[default]
    Idle,
    Active,
    TerminalPending,
}

impl RealtimeTurnQueue {
    pub(crate) fn begin(
        &mut self,
        request_id: RealtimeTurnRequestId,
    ) -> Result<(), RealtimeTurnQueueError> {
        if self.phase != RealtimeTurnPhase::Idle {
            return Err(RealtimeTurnQueueError::PreviousTurnNotCommitted);
        }
        self.current = Some(request_id);
        self.phase = RealtimeTurnPhase::Active;
        Ok(())
    }

    pub(crate) fn reopen_current(&mut self) -> Result<(), RealtimeTurnQueueError> {
        if self.current.is_none() {
            return Err(RealtimeTurnQueueError::MissingCurrentRequestId);
        }
        self.phase = RealtimeTurnPhase::Active;
        Ok(())
    }

    pub(crate) fn mark_terminal(&mut self) -> Result<(), RealtimeTurnQueueError> {
        if self.phase != RealtimeTurnPhase::Active {
            return Err(RealtimeTurnQueueError::NoActiveTurn);
        }
        self.phase = RealtimeTurnPhase::TerminalPending;
        Ok(())
    }

    pub(crate) fn in_flight(&self) -> bool {
        self.phase == RealtimeTurnPhase::Active
    }

    pub(crate) fn current_request_id(&self) -> Option<&RealtimeTurnRequestId> {
        self.current.as_ref()
    }

    pub(crate) fn enqueue(
        &mut self,
        request_id: RealtimeTurnRequestId,
        request: BoundRealtimeRequest,
    ) {
        self.pending.push_back(RealtimeQueuedTurn {
            request_id,
            request,
        });
    }

    pub(crate) fn complete_and_advance(
        &mut self,
    ) -> Result<Option<RealtimeQueuedTurn>, RealtimeTurnQueueError> {
        if self.phase == RealtimeTurnPhase::Active {
            return Err(RealtimeTurnQueueError::ActiveTurnNotTerminal);
        }
        let next = self.pending.pop_front();
        self.current = next.as_ref().map(|turn| turn.request_id.clone());
        self.phase = if next.is_some() {
            RealtimeTurnPhase::Active
        } else {
            RealtimeTurnPhase::Idle
        };
        Ok(next)
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) enum RealtimeTurnQueueError {
    MissingRequestId,
    MissingCurrentRequestId,
    InvalidRequestId,
    ActiveTurnNotTerminal,
    PreviousTurnNotCommitted,
    NoActiveTurn,
}

impl std::fmt::Display for RealtimeTurnQueueError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingRequestId => {
                formatter.write_str("responses realtime turn_request_id is required")
            }
            Self::MissingCurrentRequestId => formatter
                .write_str("responses realtime execution has an active turn without a request id"),
            Self::InvalidRequestId => {
                formatter.write_str("responses realtime turn_request_id must be a UUIDv7")
            }
            Self::ActiveTurnNotTerminal => formatter
                .write_str("responses realtime turn cannot advance before its terminal event"),
            Self::PreviousTurnNotCommitted => formatter
                .write_str("responses realtime turn cannot start before the previous turn commits"),
            Self::NoActiveTurn => {
                formatter.write_str("responses realtime terminal event has no active turn")
            }
        }
    }
}

impl std::error::Error for RealtimeTurnQueueError {}
