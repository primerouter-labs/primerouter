use uuid::Uuid;

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RelayRealtimeMessage {
    pub(crate) directory_mapping_version: u32,
    pub(crate) message: String,
    #[serde(default)]
    pub(crate) available_content_hashes: Option<Vec<String>>,
    pub(crate) directory_mapping:
        Option<primerouter_compat_contract::agent::DirectoryMappingDescriptor>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct RealtimeTurnRequestId(String);

impl RealtimeTurnRequestId {
    pub(crate) fn new() -> Self {
        Self(Uuid::now_v7().to_string())
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum PrewarmMode {
    /// Normal generating turn (`generate != Some(false)`).
    Generate,
    /// Non-generating probe (`generate == Some(false)` without `request_kind == "prewarm"`;
    /// local prewarms with `request_kind == "prewarm"` are intercepted at ingress).
    /// Sent upstream on `NativeWs`; intercepted as `PrewarmLocal` in `HttpBridge` mode.
    NonGeneratingUpstream,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum TransportMode {
    NativeWs,
    HttpBridge,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum UpstreamErrorKind {
    PreviousResponseNotFound,
    InvalidEncryptedContent,
    RateLimited,
    Transient,
    Fatal,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct ClassifiedUpstreamError {
    pub(crate) kind: UpstreamErrorKind,
    pub(crate) raw_message: String,
}

/// Named recoverable Relay/Worker error identities eligible for pre-output recovery.
/// Purges the 8 dead legacy integers (`140306`, `140787`, `330408`, `330409`, `330604..330607`).
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum RecoverableRelayError {
    PartnerAgentOnDifferentRelayInstance,    // 140720
    RelayInstanceNotActive,                  // 140725
    FreshRouteRetryRequired,                 // 140788
    RelayGrpcAuthUnavailable,                // 140811
    WorkerRealtimeStreamCallbackFailed,      // 141118
    WorkerRealtimeStreamOpenFailed,          // 141120
    RealtimeRecoveryFailed,                  // 141513
    WorkerCredentialRefreshRequired,         // 330209
    WorkerUpstreamAuthFailed,                // 330401
    WorkerUpstreamQuotaExceeded,             // 330402
    WorkerUpstreamRateLimited,               // 330403
    WorkerUpstreamModelUnsupported,          // 330404
    WorkerUpstreamModelNotFound,             // 330405
    WorkerUpstreamConcurrencyLimited,        // 330406
    WorkerUpstreamErrorIdentityMissing,      // 330407
    WorkerProxyUnavailable,                  // 330411
    WorkerUpstreamPermissionDenied,          // 330421
    WorkerUpstreamRegionUnavailable,         // 330431
    WorkerUpstreamPaymentRequired,           // 330436
    WorkerUpstreamWorkspaceDeactivated,      // 330437
    WorkerUpstreamTosViolation,              // 330458
    WorkerUpstreamServerFailed,              // 330439
    WorkerUpstreamModelCreditsRequired,      // 330440
    WorkerUpstreamCredentialFailed,          // 330441..330449, 330455, 330456
    WorkerUpstreamServerOverloaded,          // 330451
    WorkerUpstreamWebSocketConnectionExpired, // 330453
    WorkerUpstreamWebSocketServiceRestarted,  // 330454
}

impl RecoverableRelayError {
    pub(crate) fn from_biz_code(biz_code: i32) -> Option<Self> {
        match biz_code {
            140720 => Some(Self::PartnerAgentOnDifferentRelayInstance),
            140725 => Some(Self::RelayInstanceNotActive),
            140788 => Some(Self::FreshRouteRetryRequired),
            140811 => Some(Self::RelayGrpcAuthUnavailable),
            141118 => Some(Self::WorkerRealtimeStreamCallbackFailed),
            141120 => Some(Self::WorkerRealtimeStreamOpenFailed),
            141513 => Some(Self::RealtimeRecoveryFailed),
            330209 => Some(Self::WorkerCredentialRefreshRequired),
            330401 => Some(Self::WorkerUpstreamAuthFailed),
            330402 => Some(Self::WorkerUpstreamQuotaExceeded),
            330403 => Some(Self::WorkerUpstreamRateLimited),
            330404 => Some(Self::WorkerUpstreamModelUnsupported),
            330405 => Some(Self::WorkerUpstreamModelNotFound),
            330406 => Some(Self::WorkerUpstreamConcurrencyLimited),
            330407 => Some(Self::WorkerUpstreamErrorIdentityMissing),
            330411 => Some(Self::WorkerProxyUnavailable),
            330421 => Some(Self::WorkerUpstreamPermissionDenied),
            330431 => Some(Self::WorkerUpstreamRegionUnavailable),
            330436 => Some(Self::WorkerUpstreamPaymentRequired),
            330437 => Some(Self::WorkerUpstreamWorkspaceDeactivated),
            330458 => Some(Self::WorkerUpstreamTosViolation),
            330439 => Some(Self::WorkerUpstreamServerFailed),
            330440 => Some(Self::WorkerUpstreamModelCreditsRequired),
            330441..=330449 | 330455 | 330456 => Some(Self::WorkerUpstreamCredentialFailed),
            330451 => Some(Self::WorkerUpstreamServerOverloaded),
            330453 => Some(Self::WorkerUpstreamWebSocketConnectionExpired),
            330454 => Some(Self::WorkerUpstreamWebSocketServiceRestarted),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum RelayErrorDisposition {
    /// Upstream continuation/semantic error eligible for `try_semantic_recovery`.
    Semantic(UpstreamErrorKind),
    /// Upstream does not support Responses WebSocket (`330426`); switch to HTTP bridge.
    HttpBridgeRequired,
    /// Recoverable Relay/Worker/upstream error eligible for fresh WS reconnect/retry.
    Retryable(RecoverableRelayError),
}

impl RelayErrorDisposition {
    pub(crate) fn classify(biz_code: i32) -> Option<Self> {
        match biz_code {
            330427 => Some(Self::Semantic(UpstreamErrorKind::InvalidEncryptedContent)),
            330428 => Some(Self::Semantic(UpstreamErrorKind::PreviousResponseNotFound)),
            330426 => Some(Self::HttpBridgeRequired),
            _ => RecoverableRelayError::from_biz_code(biz_code).map(Self::Retryable),
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum WsCloseDisposition {
    /// `None | Some(1000 | 1001 | 1006 | 1011 | 1012 | 1013 | 1014)`
    RetryableTransport,
    /// Non-retryable close code (e.g. 1002, 1003, 1008, 1009, 4xxx) -> forward & close.
    TerminalForward { code: u16 },
}

impl WsCloseDisposition {
    pub(crate) fn classify(code: Option<u16>) -> Self {
        match code {
            None | Some(1000 | 1001 | 1006 | 1011 | 1012 | 1013 | 1014) => Self::RetryableTransport,
            Some(c) if c > 0 => Self::TerminalForward { code: c },
            Some(_) => Self::TerminalForward { code: 1000 },
        }
    }
}
