use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::UserClientResult;
use crate::domain::provider_api::InboundOperation;
use primerouter_error_contract::{RemoteErrorIdentity, RemoteErrorIdentityError};
use serde::Serialize;
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct RelayRealtimePayload {
    pub(crate) message: Vec<u8>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct RelaySessionStart {
    pub(crate) session_id: String,
    pub(crate) request_id: String,
    pub(crate) provider_code: String,
    pub(crate) model: String,
    pub(crate) route_token: String,
    pub(crate) inbound_operation: InboundOperation,
    pub(crate) noise_handshake_b64: String,
    pub(crate) cache_session_key: Option<String>,
    pub(crate) client_request_source: String,
    pub(crate) client_request_source_version: String,
    pub(crate) user_client_json: String,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) enum RelayOutboundFrame {
    SessionStart(RelaySessionStart),
    ClientMessage {
        session_id: String,
        request_id: String,
        turn_request_id: String,
        sequence: u64,
        payload: RelayRealtimePayload,
    },
    Close {
        session_id: String,
        request_id: String,
        sequence: u64,
        code: u16,
        reason: String,
    },
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) enum RelayErrorIdentityDefect {
    Missing,
    Incomplete(RemoteErrorIdentityError),
    Invalid(RemoteErrorIdentityError),
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) enum RelayInboundFrame {
    SessionReady {
        noise_handshake_b64: String,
    },
    WorkerMessage {
        request_id: String,
        turn_request_id: String,
        payload: Option<RelayRealtimePayload>,
        usage_receipt_json: Option<String>,
        codex_turn_state: Option<String>,
    },
    Close {
        request_id: String,
        code: Option<u16>,
        reason: Option<String>,
    },
    Error {
        request_id: String,
        identity: Result<RemoteErrorIdentity, RelayErrorIdentityDefect>,
    },
    HttpBridgeRequired,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) enum RelayStreamRead {
    Frame(RelayInboundFrame),
    Timeout,
    CleanEof,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LocalRealtimeStartPayload<'a> {
    pub(crate) public_contract_hash: &'a str,
    pub(crate) agent_context: &'a primerouter_compat_contract::agent::AgentRequestContext,
    pub(crate) request_id: &'a str,
    pub(crate) llm_provider_code: &'a str,
    pub(crate) model: &'a str,
    pub(crate) execution_route_policy: &'a primerouter_core::relay::ExecutionRoutePolicy,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) upstream_headers: Option<&'a BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    pub(crate) allowed_upstream_domains: &'a [String],
    #[serde(skip_serializing_if = "is_false")]
    pub(crate) allow_byok_exact_hosts: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

pub(crate) struct RelayRealtimeStream {
    inner: Box<dyn RealtimeRelayStream + Send>,
}

impl RelayRealtimeStream {
    pub(crate) fn new(inner: Box<dyn RealtimeRelayStream + Send>) -> Self {
        Self { inner }
    }

    pub(crate) fn send_frame(&self, frame: RelayOutboundFrame) -> UserClientResult<()> {
        self.inner.send_frame(frame)
    }

    pub(crate) fn drain_available_frames(&self) -> UserClientResult<Vec<RelayInboundFrame>> {
        self.inner.drain_available_frames()
    }

    pub(crate) fn recv_frame(&self, idle_timeout: Duration) -> UserClientResult<RelayStreamRead> {
        self.inner.recv_frame(idle_timeout)
    }

    pub(crate) fn is_remote_ended(&self) -> bool {
        self.inner.is_remote_ended()
    }
}

pub(crate) trait RealtimeRelayStream {
    fn send_frame(&self, frame: RelayOutboundFrame) -> UserClientResult<()>;

    fn drain_available_frames(&self) -> UserClientResult<Vec<RelayInboundFrame>>;

    fn recv_frame(&self, idle_timeout: Duration) -> UserClientResult<RelayStreamRead>;

    fn is_remote_ended(&self) -> bool;
}

pub(crate) trait ClientRealtimeRelay {
    fn open_realtime_stream(
        &self,
        config: &ClientServiceConfig,
        start: RelaySessionStart,
    ) -> UserClientResult<(RelayRealtimeStream, Vec<RelayInboundFrame>)>;
}
