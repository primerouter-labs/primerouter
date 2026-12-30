use crate::domain::error_codes;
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
            error_codes::PARTNER_UPSTREAM_AGENT_ON_DIFFERENT_RELAY_INSTANCE => {
                Some(Self::PartnerAgentOnDifferentRelayInstance)
            }
            error_codes::RELAY_INSTANCE_NOT_ACTIVE => Some(Self::RelayInstanceNotActive),
            error_codes::FRESH_ROUTE_RETRY_REQUIRED => Some(Self::FreshRouteRetryRequired),
            error_codes::RELAY_GRPC_AUTH_SERVICE_UNAVAILABLE => {
                Some(Self::RelayGrpcAuthUnavailable)
            }
            error_codes::ATTESTED_WORKER_REALTIME_STREAM_CALLBACK_FAILED => {
                Some(Self::WorkerRealtimeStreamCallbackFailed)
            }
            error_codes::ATTESTED_WORKER_REALTIME_STREAM_OPEN_FAILED => {
                Some(Self::WorkerRealtimeStreamOpenFailed)
            }
            error_codes::REALTIME_ORIGINAL_EXECUTION_RECOVERY_FAILED => {
                Some(Self::RealtimeRecoveryFailed)
            }
            error_codes::ATTESTED_WORKER_CREDENTIAL_REFRESH_REQUIRED => {
                Some(Self::WorkerCredentialRefreshRequired)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_AUTH_FAILED => {
                Some(Self::WorkerUpstreamAuthFailed)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_QUOTA_EXCEEDED => {
                Some(Self::WorkerUpstreamQuotaExceeded)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_RATE_LIMITED => {
                Some(Self::WorkerUpstreamRateLimited)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_MODEL_UNSUPPORTED => {
                Some(Self::WorkerUpstreamModelUnsupported)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_MODEL_NOT_FOUND => {
                Some(Self::WorkerUpstreamModelNotFound)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_CONCURRENCY_LIMITED => {
                Some(Self::WorkerUpstreamConcurrencyLimited)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_ERROR_IDENTITY_MISSING => {
                Some(Self::WorkerUpstreamErrorIdentityMissing)
            }
            error_codes::ATTESTED_WORKER_PROXY_UNAVAILABLE => Some(Self::WorkerProxyUnavailable),
            error_codes::ATTESTED_WORKER_UPSTREAM_PERMISSION_DENIED => {
                Some(Self::WorkerUpstreamPermissionDenied)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_REGION_UNAVAILABLE => {
                Some(Self::WorkerUpstreamRegionUnavailable)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_PAYMENT_REQUIRED => {
                Some(Self::WorkerUpstreamPaymentRequired)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_WORKSPACE_DEACTIVATED => {
                Some(Self::WorkerUpstreamWorkspaceDeactivated)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_TOS_VIOLATION => {
                Some(Self::WorkerUpstreamTosViolation)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_SERVER_FAILED => {
                Some(Self::WorkerUpstreamServerFailed)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_MODEL_CREDITS_REQUIRED => {
                Some(Self::WorkerUpstreamModelCreditsRequired)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_CREDENTIAL_INVALID
            | error_codes::ATTESTED_WORKER_UPSTREAM_CREDENTIAL_EXPIRED
            | error_codes::ATTESTED_WORKER_UPSTREAM_CREDENTIAL_REVOKED
            | error_codes::ATTESTED_WORKER_UPSTREAM_CREDENTIAL_INVALIDATED
            | error_codes::ATTESTED_WORKER_UPSTREAM_ACCESS_TOKEN_REFRESH_REQUIRED
            | error_codes::ATTESTED_WORKER_UPSTREAM_OAUTH_ORGANIZATION_NOT_ALLOWED
            | error_codes::ATTESTED_WORKER_UPSTREAM_API_KEY_AUTHENTICATION_DISABLED
            | error_codes::ATTESTED_WORKER_UPSTREAM_CLAUDE_SUBSCRIPTION_ACCESS_DISABLED
            | error_codes::ATTESTED_WORKER_UPSTREAM_MODEL_ACCESS_DENIED
            | error_codes::ATTESTED_WORKER_UPSTREAM_CLAUDE_IDENTITY_VERIFICATION_REQUIRED
            | error_codes::ATTESTED_WORKER_UPSTREAM_IDENTITY_VERIFICATION_REQUIRED => {
                Some(Self::WorkerUpstreamCredentialFailed)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_SERVER_OVERLOADED => {
                Some(Self::WorkerUpstreamServerOverloaded)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_WEBSOCKET_CONNECTION_EXPIRED => {
                Some(Self::WorkerUpstreamWebSocketConnectionExpired)
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_WEBSOCKET_SERVICE_RESTARTED => {
                Some(Self::WorkerUpstreamWebSocketServiceRestarted)
            }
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
            error_codes::ATTESTED_WORKER_UPSTREAM_CONTINUATION_CONTENT_INVALID => {
                Some(Self::Semantic(UpstreamErrorKind::InvalidEncryptedContent))
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_PREVIOUS_RESPONSE_NOT_FOUND => {
                Some(Self::Semantic(UpstreamErrorKind::PreviousResponseNotFound))
            }
            error_codes::ATTESTED_WORKER_UPSTREAM_WEBSOCKET_UNSUPPORTED => {
                Some(Self::HttpBridgeRequired)
            }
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
