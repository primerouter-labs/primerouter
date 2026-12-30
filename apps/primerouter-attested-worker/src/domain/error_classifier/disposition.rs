use primerouter_compat_runtime::RuntimeStatus as CompatRuntimeStatus;
use primerouter_error_contract::RemoteErrorIdentity;
use primerouter_transport::error::TransportErrorCode;

use crate::domain::error::{AttestedWorkerApiStatus, AttestedWorkerRuntimeStatus};

use super::decision::{AccountFailureEffect, FailureDisposition};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) struct StatusPolicy {
    pub(crate) disposition: FailureDisposition,
    pub(crate) account_effect: AccountFailureEffect,
    pub(crate) affects_account_health: bool,
    pub(crate) record_account_error_event: bool,
}

impl StatusPolicy {
    pub(crate) const fn new(
        disposition: FailureDisposition,
        account_effect: AccountFailureEffect,
        affects_account_health: bool,
        record_account_error_event: bool,
    ) -> Self {
        Self {
            disposition,
            account_effect,
            affects_account_health,
            record_account_error_event,
        }
    }
}

const DISABLE_INVALIDATE_CREDENTIAL: StatusPolicy = StatusPolicy::new(
    FailureDisposition::DisableAccount,
    AccountFailureEffect::InvalidateCredential,
    true,
    true,
);

const DISABLE_BLOCK_ACCOUNT_ACCESS: StatusPolicy = StatusPolicy::new(
    FailureDisposition::DisableAccount,
    AccountFailureEffect::BlockAccountAccess,
    true,
    true,
);

const DISABLE_REQUIRE_IDENTITY_VERIFICATION: StatusPolicy = StatusPolicy::new(
    FailureDisposition::DisableAccount,
    AccountFailureEffect::RequireIdentityVerification,
    true,
    true,
);

const BLOCK_QUOTA: StatusPolicy = StatusPolicy::new(
    FailureDisposition::BlockQuota,
    AccountFailureEffect::BlockQuota,
    true,
    true,
);

const COOLDOWN_RATE_LIMIT: StatusPolicy = StatusPolicy::new(
    FailureDisposition::CooldownAccount,
    AccountFailureEffect::CooldownRateLimit,
    true,
    true,
);

const COOLDOWN_CONCURRENCY: StatusPolicy = StatusPolicy::new(
    FailureDisposition::CooldownAccount,
    AccountFailureEffect::CooldownConcurrency,
    true,
    true,
);

const EXCLUDE_MODEL_UNSUPPORTED: StatusPolicy = StatusPolicy::new(
    FailureDisposition::SwitchAccountTransient,
    AccountFailureEffect::ExcludeModelUnsupported,
    true,
    true,
);

const EXCLUDE_MODEL_NOT_FOUND: StatusPolicy = StatusPolicy::new(
    FailureDisposition::SwitchAccountTransient,
    AccountFailureEffect::ExcludeModelNotFound,
    true,
    true,
);

const COOLDOWN_MODEL_TRANSIENT: StatusPolicy = StatusPolicy::new(
    FailureDisposition::SwitchAccountTransient,
    AccountFailureEffect::CooldownModelTransient,
    true,
    false,
);

pub(crate) const COOLDOWN_UNCLASSIFIED: StatusPolicy = StatusPolicy::new(
    FailureDisposition::SwitchAccountTransient,
    AccountFailureEffect::CooldownAccountUnclassified,
    true,
    true,
);

const RETRY_REFRESH_SILENT: StatusPolicy = StatusPolicy::new(
    FailureDisposition::RetrySameAccount,
    AccountFailureEffect::RefreshCredential,
    false,
    false,
);

const RETRY_REFRESH_RECORDED: StatusPolicy = StatusPolicy::new(
    FailureDisposition::RetrySameAccount,
    AccountFailureEffect::RefreshCredential,
    false,
    true,
);

const RETRY_STALE_BINDING: StatusPolicy = StatusPolicy::new(
    FailureDisposition::RetrySameAccount,
    AccountFailureEffect::StaleBinding,
    false,
    false,
);

const RETRY_SAME_ACCOUNT_TRANSIENT: StatusPolicy = StatusPolicy::new(
    FailureDisposition::RetrySameAccount,
    AccountFailureEffect::None,
    false,
    false,
);

const SWITCH_TRANSIENT_NO_EFFECT: StatusPolicy = StatusPolicy::new(
    FailureDisposition::SwitchAccountTransient,
    AccountFailureEffect::None,
    false,
    false,
);

const SWITCH_EXCLUDE_PARTNER_INSTANCE: StatusPolicy = StatusPolicy::new(
    FailureDisposition::SwitchAccountTransient,
    AccountFailureEffect::ExcludePartnerInstance,
    false,
    false,
);

const CLIENT_ERROR: StatusPolicy = StatusPolicy::new(
    FailureDisposition::ClientError,
    AccountFailureEffect::None,
    false,
    false,
);

const FATAL: StatusPolicy = StatusPolicy::new(
    FailureDisposition::Fatal,
    AccountFailureEffect::None,
    false,
    false,
);

/// Compile-time exhaustive classification of every `AttestedWorkerApiStatus` variant.
pub(crate) fn classify_api_status(status: AttestedWorkerApiStatus) -> StatusPolicy {
    match status {
        AttestedWorkerApiStatus::UpstreamAuthFailed
        | AttestedWorkerApiStatus::UpstreamCredentialInvalid
        | AttestedWorkerApiStatus::UpstreamCredentialExpired
        | AttestedWorkerApiStatus::UpstreamCredentialRevoked
        | AttestedWorkerApiStatus::UpstreamCredentialInvalidated => DISABLE_INVALIDATE_CREDENTIAL,

        AttestedWorkerApiStatus::UpstreamOAuthOrganizationNotAllowed
        | AttestedWorkerApiStatus::UpstreamApiKeyAuthenticationDisabled
        | AttestedWorkerApiStatus::UpstreamClaudeSubscriptionAccessDisabled
        | AttestedWorkerApiStatus::UpstreamWorkspaceDeactivated
        | AttestedWorkerApiStatus::UpstreamTosViolation => DISABLE_BLOCK_ACCOUNT_ACCESS,

        AttestedWorkerApiStatus::UpstreamClaudeIdentityVerificationRequired
        | AttestedWorkerApiStatus::UpstreamIdentityVerificationRequired => {
            DISABLE_REQUIRE_IDENTITY_VERIFICATION
        }

        AttestedWorkerApiStatus::UpstreamErrorUnclassified => COOLDOWN_UNCLASSIFIED,

        AttestedWorkerApiStatus::UpstreamQuotaExceeded
        | AttestedWorkerApiStatus::UpstreamPaymentRequired => BLOCK_QUOTA,

        AttestedWorkerApiStatus::UpstreamRateLimited => COOLDOWN_RATE_LIMIT,

        AttestedWorkerApiStatus::UpstreamConcurrencyLimited => COOLDOWN_CONCURRENCY,

        AttestedWorkerApiStatus::UpstreamModelUnsupported
        | AttestedWorkerApiStatus::UpstreamModelCreditsRequired
        | AttestedWorkerApiStatus::UpstreamModelAccessDenied => EXCLUDE_MODEL_UNSUPPORTED,

        AttestedWorkerApiStatus::UpstreamModelNotFound => EXCLUDE_MODEL_NOT_FOUND,

        AttestedWorkerApiStatus::UpstreamServerOverloaded
        | AttestedWorkerApiStatus::UpstreamServerFailed => COOLDOWN_MODEL_TRANSIENT,

        AttestedWorkerApiStatus::CredentialRefreshRequired => RETRY_REFRESH_SILENT,

        AttestedWorkerApiStatus::UpstreamAccessTokenRefreshRequired => RETRY_REFRESH_RECORDED,

        AttestedWorkerApiStatus::CredentialUnavailable
        | AttestedWorkerApiStatus::RuntimeConfigRevisionMismatch => RETRY_STALE_BINDING,

        AttestedWorkerApiStatus::UpstreamRegionUnavailable
        | AttestedWorkerApiStatus::ProxyUnavailable => SWITCH_TRANSIENT_NO_EFFECT,

        AttestedWorkerApiStatus::AttestedWorkerIdMismatch
        | AttestedWorkerApiStatus::ClaudeFingerprintUnsupported
        | AttestedWorkerApiStatus::MissingEnvelopeUserId
        | AttestedWorkerApiStatus::MissingRemoveCredentialFields
        | AttestedWorkerApiStatus::MissingMaintenanceFields
        | AttestedWorkerApiStatus::InvalidCredentialFence
        | AttestedWorkerApiStatus::MissingSelectedCredential
        | AttestedWorkerApiStatus::AttestedWorkerGenerationMismatch
        | AttestedWorkerApiStatus::CredentialBindingConflict
        | AttestedWorkerApiStatus::StaleCredentialProvision
        | AttestedWorkerApiStatus::RuntimeConfigRevisionConflict
        | AttestedWorkerApiStatus::StaleCredentialTokenProvision
        | AttestedWorkerApiStatus::UnsupportedLlmProvider
        | AttestedWorkerApiStatus::UpstreamRequestMalformed
        | AttestedWorkerApiStatus::UpstreamRequiredParameterMissing
        | AttestedWorkerApiStatus::UpstreamParameterInvalid
        | AttestedWorkerApiStatus::UpstreamParameterUnsupported
        | AttestedWorkerApiStatus::UpstreamContextLengthExceeded
        | AttestedWorkerApiStatus::UpstreamRequestPayloadTooLarge
        | AttestedWorkerApiStatus::UpstreamOutputTokenLimitReached
        | AttestedWorkerApiStatus::UpstreamToolConfigurationInvalid
        | AttestedWorkerApiStatus::UpstreamContentPolicyViolation
        | AttestedWorkerApiStatus::UpstreamPermissionDenied
        | AttestedWorkerApiStatus::UpstreamMisalignmentPolicyViolation
        | AttestedWorkerApiStatus::UpstreamEndpointNotFound
        | AttestedWorkerApiStatus::UpstreamMethodNotAllowed
        | AttestedWorkerApiStatus::UpstreamRequestConflict
        | AttestedWorkerApiStatus::UpstreamClientUpgradeRequired
        | AttestedWorkerApiStatus::UpstreamWebSocketUnsupported
        | AttestedWorkerApiStatus::UpstreamContinuationContentInvalid
        | AttestedWorkerApiStatus::UpstreamPreviousResponseNotFound
        | AttestedWorkerApiStatus::UpstreamUsageEndpointUnsupported => CLIENT_ERROR,

        AttestedWorkerApiStatus::UpstreamWebSocketConnectionExpired
        | AttestedWorkerApiStatus::UpstreamWebSocketServiceRestarted
        | AttestedWorkerApiStatus::UpstreamErrorIdentityMissing
        | AttestedWorkerApiStatus::UpstreamErrorCodeUnsupported
        | AttestedWorkerApiStatus::UpstreamHostNotAllowed
        | AttestedWorkerApiStatus::UpstreamUrlInvalid
        | AttestedWorkerApiStatus::RouteMonitorTimedOut
        | AttestedWorkerApiStatus::RouteMonitorChallengeMismatch
        | AttestedWorkerApiStatus::RouteMonitorResponseTextMissing => FATAL,

        AttestedWorkerApiStatus::Transport(code) => classify_transport_code(code),
        AttestedWorkerApiStatus::Runtime(runtime_status) => classify_runtime_status(runtime_status),
        AttestedWorkerApiStatus::Compatibility(compat_status) => {
            classify_compat_runtime_status(compat_status)
        }
    }
}

/// Compile-time exhaustive classification of every `TransportErrorCode` variant.
pub(crate) fn classify_transport_code(code: TransportErrorCode) -> StatusPolicy {
    match code {
        TransportErrorCode::OperationTimedOut
        | TransportErrorCode::SseRequestSendFailed
        | TransportErrorCode::SseResponseLineReadFailed
        | TransportErrorCode::TcpConnectFailed
        | TransportErrorCode::TcpInitialFlushFailed
        | TransportErrorCode::TlsHandshakeFailed
        | TransportErrorCode::HttpRequestSendFailed
        | TransportErrorCode::HttpResponseBodyReadFailed
        | TransportErrorCode::HttpResponseStreamReadFailed
        | TransportErrorCode::Http1HandshakeFailed
        | TransportErrorCode::Http1RequestSendFailed
        | TransportErrorCode::Http2HandshakeFailed
        | TransportErrorCode::Http2RequestSendFailed
        | TransportErrorCode::HyperResponseBodyReadFailed
        | TransportErrorCode::RawHttp1RequestWriteFailed
        | TransportErrorCode::RawHttp1RequestFlushFailed
        | TransportErrorCode::RawHttp1ResponseHeadReadFailed
        | TransportErrorCode::RawHttp1ResponseClosedBeforeHeaders
        | TransportErrorCode::RawHttp1BodyReadFailed
        | TransportErrorCode::RawHttp1BodyClosedEarly
        | TransportErrorCode::FingerprintTlsHandshakeFailed
        | TransportErrorCode::TlsHandshakeTimedOut
        | TransportErrorCode::Http1HandshakeTimedOut
        | TransportErrorCode::Http1RequestTimedOut
        | TransportErrorCode::Http2HandshakeTimedOut
        | TransportErrorCode::Http2RequestTimedOut
        | TransportErrorCode::RawHttp1RequestWriteTimedOut
        | TransportErrorCode::RawHttp1RequestFlushTimedOut
        | TransportErrorCode::RawHttp1ResponseHeadReadTimedOut
        | TransportErrorCode::RawHttp1BodyReadTimedOut
        | TransportErrorCode::FingerprintTcpConnectTimedOut
        | TransportErrorCode::FingerprintTlsHandshakeTimedOut
        | TransportErrorCode::WebSocketHandshakeFailed
        | TransportErrorCode::TcpConnectTimedOut
        | TransportErrorCode::SharedPipeReadFailed
        | TransportErrorCode::ResponseBodyUtf8Invalid
        | TransportErrorCode::RawHttp1ResponseHeadUtf8Invalid
        | TransportErrorCode::RawHttp1ResponseStatusLineMissing
        | TransportErrorCode::RawHttp1ResponseStatusCodeMissing
        | TransportErrorCode::RawHttp1ResponseStatusCodeInvalid
        | TransportErrorCode::RawHttp1ResponseHeaderNameInvalid
        | TransportErrorCode::RawHttp1ResponseHeaderValueInvalid
        | TransportErrorCode::RawHttp1ContentLengthInvalid
        | TransportErrorCode::RawHttp1ContentLengthConflicting
        | TransportErrorCode::RawHttp1ChunkSizeUtf8Invalid
        | TransportErrorCode::RawHttp1ChunkSizeInvalid
        | TransportErrorCode::RawHttp1ChunkTerminatorMalformed
        | TransportErrorCode::RawHttp1ChunkedBodyInvalid
        | TransportErrorCode::RawHttp1ContentDecodingFailed
        | TransportErrorCode::WebSocketMessageReadFailed => SWITCH_TRANSIENT_NO_EFFECT,

        TransportErrorCode::HttpRequestInitialReadFailed
        | TransportErrorCode::HttpRequestBodyReadFailed
        | TransportErrorCode::HttpRequestHeadersTooLarge
        | TransportErrorCode::HttpRequestBodyTooLarge
        | TransportErrorCode::HttpRequestEmpty
        | TransportErrorCode::HttpRequestLineMissing
        | TransportErrorCode::HttpRequestMethodMissing
        | TransportErrorCode::HttpRequestPathMissing
        | TransportErrorCode::HttpResponseHeaderWriteFailed
        | TransportErrorCode::HttpResponseBodyWriteFailed
        | TransportErrorCode::HttpResponseFlushFailed
        | TransportErrorCode::SseResponseHeaderWriteFailed
        | TransportErrorCode::SseResponseBodyWriteFailed
        | TransportErrorCode::SseResponseFlushFailed
        | TransportErrorCode::ChunkedResponseStartWriteFailed
        | TransportErrorCode::ChunkedResponseStartFlushFailed
        | TransportErrorCode::ChunkedResponseSizeWriteFailed
        | TransportErrorCode::ChunkedResponseBodyWriteFailed
        | TransportErrorCode::ChunkedResponseTerminatorWriteFailed
        | TransportErrorCode::ChunkedResponseChunkFlushFailed
        | TransportErrorCode::ChunkedResponseEndWriteFailed
        | TransportErrorCode::ChunkedResponseEndFlushFailed
        | TransportErrorCode::SseRequestHeaderNameInvalid
        | TransportErrorCode::SseRequestHeaderValueInvalid
        | TransportErrorCode::SseClientBuildFailed
        | TransportErrorCode::SseResponseStatusRejected
        | TransportErrorCode::SseEventJsonSerializationFailed
        | TransportErrorCode::WebSocketVersionUnsupported
        | TransportErrorCode::WebSocketKeyMissing
        | TransportErrorCode::WebSocketUpgradeWriteFailed
        | TransportErrorCode::WebSocketUpgradeFlushFailed
        | TransportErrorCode::WebSocketReadTimeoutSetFailed
        | TransportErrorCode::WebSocketReadTimeoutResetFailed
        | TransportErrorCode::WebSocketFrameHeaderReadFailed
        | TransportErrorCode::WebSocketFragmentedFrameUnsupported
        | TransportErrorCode::WebSocketExtendedLengthReadFailed
        | TransportErrorCode::WebSocketFrameTooLarge
        | TransportErrorCode::WebSocketMaskReadFailed
        | TransportErrorCode::WebSocketClientFrameUnmasked
        | TransportErrorCode::WebSocketPayloadReadFailed
        | TransportErrorCode::WebSocketTextUtf8Invalid
        | TransportErrorCode::WebSocketOpcodeUnsupported
        | TransportErrorCode::WebSocketFrameWriteFailed
        | TransportErrorCode::WebSocketFrameFlushFailed
        | TransportErrorCode::WebSocketUrlInvalid
        | TransportErrorCode::WebSocketUrlHostMissing
        | TransportErrorCode::WebSocketUrlPortMissing
        | TransportErrorCode::TcpTargetPortMissing
        | TransportErrorCode::TcpTargetPortInvalid
        | TransportErrorCode::SharedPipeWriteFailed
        | TransportErrorCode::RequestAuthorizationHeaderInvalid
        | TransportErrorCode::RequestHeaderValueInvalid
        | TransportErrorCode::RequestJsonSerializationFailed
        | TransportErrorCode::HttpsSchemeRequired
        | TransportErrorCode::HttpsUrlHostMissing
        | TransportErrorCode::TlsServerNameInvalid
        | TransportErrorCode::HttpClientBuildFailed
        | TransportErrorCode::HyperRequestBuildFailed
        | TransportErrorCode::FingerprintHttp2UrlInvalid
        | TransportErrorCode::FingerprintHttp2UrlHostMissing
        | TransportErrorCode::FingerprintHttp2UrlPortMissing
        | TransportErrorCode::RawHttp1RequestBuildFailed
        | TransportErrorCode::RawHttp1ResponseHeadersTooLarge
        | TransportErrorCode::RawHttp1WebSocketHostMissing
        | TransportErrorCode::RawHttp1HeaderNameInvalid
        | TransportErrorCode::RawHttp1HeaderTextInvalid
        | TransportErrorCode::RawHttp1ContentEncodingUnsupported
        | TransportErrorCode::FingerprintUrlInvalid
        | TransportErrorCode::FingerprintHttpsSchemeRequired
        | TransportErrorCode::FingerprintUrlHostMissing
        | TransportErrorCode::FingerprintUrlPortMissing
        | TransportErrorCode::FingerprintTlsProfileUnsupported
        | TransportErrorCode::FingerprintTlsConnectorBuildFailed
        | TransportErrorCode::FingerprintTlsConfigurationFailed
        | TransportErrorCode::FingerprintTlsStreamCreateFailed
        | TransportErrorCode::FingerprintTlsConfigureFailed
        | TransportErrorCode::FingerprintTlsHostConfigurationFailed
        | TransportErrorCode::FingerprintTlsConnectorBuilderFailed
        | TransportErrorCode::FingerprintTlsMinimumVersionSetFailed
        | TransportErrorCode::FingerprintTlsMaximumVersionSetFailed
        | TransportErrorCode::FingerprintTlsCurvesSetFailed
        | TransportErrorCode::FingerprintTlsSignatureAlgorithmsSetFailed
        | TransportErrorCode::FingerprintTlsCipherListSetFailed
        | TransportErrorCode::FingerprintTlsExtensionPermutationSetFailed
        | TransportErrorCode::FingerprintTlsKeySharesSetFailed
        | TransportErrorCode::FingerprintTlsAlpnSetFailed
        | TransportErrorCode::WebSocketRequestBuildFailed
        | TransportErrorCode::WebSocketHandshakeRejected
        | TransportErrorCode::WebSocketAcceptHeaderMissing
        | TransportErrorCode::WebSocketAcceptHeaderInvalid
        | TransportErrorCode::WebSocketSchemeUnsupported
        | TransportErrorCode::UpstreamSsrfAddressBlocked
        | TransportErrorCode::UpstreamInsecureHttpForbidden
        | TransportErrorCode::UpstreamRedirectBlocked => FATAL,
    }
}

/// Compile-time exhaustive classification of every `primerouter_compat_runtime::RuntimeStatus` variant.
pub(crate) fn classify_compat_runtime_status(status: CompatRuntimeStatus) -> StatusPolicy {
    match status {
        CompatRuntimeStatus::Engine
        | CompatRuntimeStatus::Compilation
        | CompatRuntimeStatus::Abi
        | CompatRuntimeStatus::Payload
        | CompatRuntimeStatus::Memory
        | CompatRuntimeStatus::Execution
        | CompatRuntimeStatus::Limit
        | CompatRuntimeStatus::Terminated => FATAL,
    }
}

/// Compile-time exhaustive classification of every `AttestedWorkerRuntimeStatus` variant.
pub(crate) fn classify_runtime_status(status: AttestedWorkerRuntimeStatus) -> StatusPolicy {
    match status {
        AttestedWorkerRuntimeStatus::OAuthRefreshTokenMissing
        | AttestedWorkerRuntimeStatus::OAuthRefreshGrantInvalid
        | AttestedWorkerRuntimeStatus::OAuthRefreshTokenInvalid
        | AttestedWorkerRuntimeStatus::OAuthRefreshTokenExpired
        | AttestedWorkerRuntimeStatus::OAuthRefreshTokenRevoked
        | AttestedWorkerRuntimeStatus::OAuthRefreshTokenInvalidated
        | AttestedWorkerRuntimeStatus::OAuthRefreshTokenReused
        | AttestedWorkerRuntimeStatus::OAuthRefreshTokenRejected => DISABLE_INVALIDATE_CREDENTIAL,

        AttestedWorkerRuntimeStatus::OAuthRefreshAccountOnHold => DISABLE_BLOCK_ACCOUNT_ACCESS,

        AttestedWorkerRuntimeStatus::OAuthRefreshCredentialUnavailable => RETRY_STALE_BINDING,

        AttestedWorkerRuntimeStatus::OAuthRefreshOperationConflict
        | AttestedWorkerRuntimeStatus::OAuthRefreshRequestBuildFailed
        | AttestedWorkerRuntimeStatus::OAuthRefreshResponseReadFailed
        | AttestedWorkerRuntimeStatus::OAuthRefreshResponseInvalid
        | AttestedWorkerRuntimeStatus::OAuthRefreshResultSealFailed
        | AttestedWorkerRuntimeStatus::OAuthRefreshControlStreamFailed
        | AttestedWorkerRuntimeStatus::OAuthRefreshUpstreamRejectionUnconfirmed => {
            RETRY_SAME_ACCOUNT_TRANSIENT
        }

        AttestedWorkerRuntimeStatus::UpstreamStreamIncomplete
        | AttestedWorkerRuntimeStatus::UpstreamResponseBodyTextDecodeFailed
        | AttestedWorkerRuntimeStatus::CompletionUpstreamStreamIdleTimedOut
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketConnectionClosed
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteTimedOut
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketWriteFailed
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketReadTimedOut
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketStreamClosed
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketReadFailed
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketHealthCheckFailed
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketConnectFailed
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketPingTimedOut
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketPingFailed
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketPongWriteFailed
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketConnectTimedOut
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketEventJsonInvalid
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketTerminalResponseMissing => SWITCH_TRANSIENT_NO_EFFECT,

        AttestedWorkerRuntimeStatus::EgressPrimaryEndpointRejected
        | AttestedWorkerRuntimeStatus::EgressPrimaryRequestFailed
        | AttestedWorkerRuntimeStatus::EgressFallbackEndpointRejected
        | AttestedWorkerRuntimeStatus::EgressFallbackRequestFailed
        | AttestedWorkerRuntimeStatus::EgressPrimaryResponseJsonInvalid
        | AttestedWorkerRuntimeStatus::EgressPrimaryServiceRejected
        | AttestedWorkerRuntimeStatus::EgressPrimaryClockReadFailed
        | AttestedWorkerRuntimeStatus::EgressPrimaryTimestampOverflow
        | AttestedWorkerRuntimeStatus::EgressPrimaryObservationInvalid
        | AttestedWorkerRuntimeStatus::EgressFallbackResponseJsonInvalid
        | AttestedWorkerRuntimeStatus::EgressFallbackObservationInvalid
        | AttestedWorkerRuntimeStatus::EgressFallbackClockReadFailed
        | AttestedWorkerRuntimeStatus::EgressFallbackTimestampOverflow => SWITCH_TRANSIENT_NO_EFFECT,

        AttestedWorkerRuntimeStatus::CompletionNoiseSessionHandshakeFailed
        | AttestedWorkerRuntimeStatus::RealtimeNoiseSessionHandshakeFailed
        | AttestedWorkerRuntimeStatus::CompletionStartMetadataDecryptionFailed
        | AttestedWorkerRuntimeStatus::CompletionStartChunkDecryptionFailed
        | AttestedWorkerRuntimeStatus::CompletionStartMetadataJsonInvalid
        | AttestedWorkerRuntimeStatus::CompletionRequestBodyUtf8Invalid
        | AttestedWorkerRuntimeStatus::SealedWorkerPayloadOpenFailed
        | AttestedWorkerRuntimeStatus::CompletionBodyChunkDecryptionFailed
        | AttestedWorkerRuntimeStatus::SevSnpWorkerReportDataBuildFailed
        | AttestedWorkerRuntimeStatus::SevSnpPartnerReportDataBuildFailed
        | AttestedWorkerRuntimeStatus::ClaudeRequestJsonInvalid
        | AttestedWorkerRuntimeStatus::CompletionAdapterSourceBodyJsonInvalid
        | AttestedWorkerRuntimeStatus::CompletionReasoningBodyJsonInvalid
        | AttestedWorkerRuntimeStatus::CompletionHistoryBodyJsonInvalid
        | AttestedWorkerRuntimeStatus::OpenAiMultipartHeadersUtf8Invalid
        | AttestedWorkerRuntimeStatus::OpenAiResponsesRequestJsonInvalid
        | AttestedWorkerRuntimeStatus::OpenAiRawBodyBase64Invalid
        | AttestedWorkerRuntimeStatus::ModelCapabilityInputJsonInvalid
        | AttestedWorkerRuntimeStatus::ModelCapabilityModelListEmpty
        | AttestedWorkerRuntimeStatus::CompletionRequestMetadataFrameMissing
        | AttestedWorkerRuntimeStatus::CompletionMetadataChunkInitialSequenceInvalid
        | AttestedWorkerRuntimeStatus::CompletionMetadataChunkSequenceMismatch
        | AttestedWorkerRuntimeStatus::CompletionMetadataChunkIndexMismatch
        | AttestedWorkerRuntimeStatus::CompletionMetadataChunkCountInvalid
        | AttestedWorkerRuntimeStatus::CompletionMetadataChunkBase64Invalid
        | AttestedWorkerRuntimeStatus::CompletionMetadataSizeExceeded
        | AttestedWorkerRuntimeStatus::CompletionMetadataFinalFlagInvalid
        | AttestedWorkerRuntimeStatus::CompletionMetadataChunkMissing
        | AttestedWorkerRuntimeStatus::CompletionBodyBeforeMetadataComplete
        | AttestedWorkerRuntimeStatus::CompletionBodyFrameRequestIdMismatch
        | AttestedWorkerRuntimeStatus::CompletionBodyFrameSequenceMismatch
        | AttestedWorkerRuntimeStatus::CompletionBodyChunkDataMissing
        | AttestedWorkerRuntimeStatus::CompletionRequestBodySizeExceeded
        | AttestedWorkerRuntimeStatus::CompletionBodyEndPayloadPresent
        | AttestedWorkerRuntimeStatus::CompletionBodyFrameKindInvalid
        | AttestedWorkerRuntimeStatus::CompletionBodyEndFrameMissing
        | AttestedWorkerRuntimeStatus::CompletionRetryMetadataInvalid
        | AttestedWorkerRuntimeStatus::ProvisionCredentialFieldsMissing
        | AttestedWorkerRuntimeStatus::CompletionMetadataFrameKindInvalid
        | AttestedWorkerRuntimeStatus::CompletionMetadataFrameRequestIdMismatch
        | AttestedWorkerRuntimeStatus::CompletionMetadataFrameSequenceInvalid
        | AttestedWorkerRuntimeStatus::CompletionMetadataFramePayloadMissing
        | AttestedWorkerRuntimeStatus::CompletionMetadataChunkFrameKindInvalid
        | AttestedWorkerRuntimeStatus::CompletionMetadataChunkFrameRequestIdMismatch
        | AttestedWorkerRuntimeStatus::CompletionMetadataChunkFramePayloadMissing
        | AttestedWorkerRuntimeStatus::CompletionMetadataChunkPayloadRequestIdMismatch
        | AttestedWorkerRuntimeStatus::CompletionMetadataRequestIdMismatch
        | AttestedWorkerRuntimeStatus::CompletionMetadataModelMismatch
        | AttestedWorkerRuntimeStatus::CompletionBodyLengthMismatch
        | AttestedWorkerRuntimeStatus::CompletionBodyDigestMismatch
        | AttestedWorkerRuntimeStatus::CompletionBodyEncodingUnsupported
        | AttestedWorkerRuntimeStatus::CanonicalCompletionRequestInvalid
        | AttestedWorkerRuntimeStatus::CompletionIngressJsonRequired
        | AttestedWorkerRuntimeStatus::CompletionBodyChunkPayloadMissing
        | AttestedWorkerRuntimeStatus::PartnerRouteOwnerUserIdMissing
        | AttestedWorkerRuntimeStatus::PartnerRouteInstanceIdMissing
        | AttestedWorkerRuntimeStatus::CompletionSessionStartFrameMissing
        | AttestedWorkerRuntimeStatus::CompletionSessionStartFrameKindInvalid
        | AttestedWorkerRuntimeStatus::CompletionSessionStartFrameSequenceInvalid
        | AttestedWorkerRuntimeStatus::ProvisionSealedPayloadMissing
        | AttestedWorkerRuntimeStatus::AccountMaintenanceOperationMissing
        | AttestedWorkerRuntimeStatus::UpstreamRouteModeMissing
        | AttestedWorkerRuntimeStatus::UpstreamRouteModeUnsupported
        | AttestedWorkerRuntimeStatus::ClaudeEndpointUnsupported
        | AttestedWorkerRuntimeStatus::CompletionReasoningEffortMismatch
        | AttestedWorkerRuntimeStatus::CompletionReasoningEffortUnsupported
        | AttestedWorkerRuntimeStatus::ResponsesRequestBodyObjectRequired
        | AttestedWorkerRuntimeStatus::ChatCompletionsRequestBodyObjectRequired
        | AttestedWorkerRuntimeStatus::ChatCompletionsMessagesArrayRequired
        | AttestedWorkerRuntimeStatus::ChatCompletionsMessagesMissing
        | AttestedWorkerRuntimeStatus::ClaudeMessagesRequestBodyObjectRequired
        | AttestedWorkerRuntimeStatus::ClaudeMessagesArrayRequired
        | AttestedWorkerRuntimeStatus::ClaudeMessagesMissing
        | AttestedWorkerRuntimeStatus::ResponsesInputMissing
        | AttestedWorkerRuntimeStatus::ResponsesMessagesMissing
        | AttestedWorkerRuntimeStatus::ChatGptAccountIdMissing
        | AttestedWorkerRuntimeStatus::ChatGptUsageAccountIdMissing
        | AttestedWorkerRuntimeStatus::OpenAiEndpointUnsupported
        | AttestedWorkerRuntimeStatus::CodexEndpointUnsupported
        | AttestedWorkerRuntimeStatus::OpenAiImageRequestBodyObjectRequired
        | AttestedWorkerRuntimeStatus::OpenAiImagePromptMissing
        | AttestedWorkerRuntimeStatus::OpenAiImageEditInputMissing
        | AttestedWorkerRuntimeStatus::CodexImageCountUnsupported
        | AttestedWorkerRuntimeStatus::OpenAiImageEditMultipartPromptMissing
        | AttestedWorkerRuntimeStatus::OpenAiImageEditMultipartFileMissing
        | AttestedWorkerRuntimeStatus::MultipartBoundaryParameterMissing
        | AttestedWorkerRuntimeStatus::MultipartBoundaryValueMissing
        | AttestedWorkerRuntimeStatus::MultipartPartInvalid
        | AttestedWorkerRuntimeStatus::OpenAiImageEditMultipartFileEmpty
        | AttestedWorkerRuntimeStatus::RawUpstreamBodyMissing
        | AttestedWorkerRuntimeStatus::RawUpstreamContentTypeMissing
        | AttestedWorkerRuntimeStatus::OpenAiResponsesPathPrefixInvalid
        | AttestedWorkerRuntimeStatus::OpenAiResponsesPathInvalid
        | AttestedWorkerRuntimeStatus::OpenAiResponsesPathEmpty
        | AttestedWorkerRuntimeStatus::UpstreamPathPrefixInvalid
        | AttestedWorkerRuntimeStatus::UpstreamPathInvalid
        | AttestedWorkerRuntimeStatus::UpstreamPathSegmentCountInvalid
        | AttestedWorkerRuntimeStatus::OAuthRefreshFieldsMissing
        | AttestedWorkerRuntimeStatus::OAuthRefreshTokenRevisionMismatch
        | AttestedWorkerRuntimeStatus::OAuthRefreshSyncKeyMismatch
        | AttestedWorkerRuntimeStatus::OAuthRefreshModeUnsupported
        | AttestedWorkerRuntimeStatus::OAuthRefreshScopeInvalid
        | AttestedWorkerRuntimeStatus::ModerationRuntimeMetadataInvalid
        | AttestedWorkerRuntimeStatus::CrossProviderCompactionProfileMissing
        | AttestedWorkerRuntimeStatus::CrossProviderCompactionForeignCapsuleUnsupported
        | AttestedWorkerRuntimeStatus::CrossProviderCompactionCapsuleInvalid
        | AttestedWorkerRuntimeStatus::CrossProviderCompactionCapsuleVersionUnsupported
        | AttestedWorkerRuntimeStatus::ClaudeFingerprintContextInvalid
        | AttestedWorkerRuntimeStatus::CodexFingerprintContextInvalid
        | AttestedWorkerRuntimeStatus::CodexFingerprintProfileMismatch
        | AttestedWorkerRuntimeStatus::CodexFingerprintVersionMismatch
        | AttestedWorkerRuntimeStatus::CodexFingerprintOriginatorMismatch
        | AttestedWorkerRuntimeStatus::CodexFingerprintInstallationIdInvalid
        | AttestedWorkerRuntimeStatus::CodexFingerprintSessionIdInvalid
        | AttestedWorkerRuntimeStatus::CodexFingerprintThreadIdInvalid
        | AttestedWorkerRuntimeStatus::CodexFingerprintRootSessionThreadMismatch
        | AttestedWorkerRuntimeStatus::CodexFingerprintAgentNameInvalid
        | AttestedWorkerRuntimeStatus::CodexFingerprintSandboxModeMismatch
        | AttestedWorkerRuntimeStatus::CodexFingerprintReviewFlagsMismatch
        | AttestedWorkerRuntimeStatus::CodexFingerprintTurnIdInvalid
        | AttestedWorkerRuntimeStatus::CodexFingerprintWindowIdInvalid
        | AttestedWorkerRuntimeStatus::CodexFingerprintHttpHeaderMismatch
        | AttestedWorkerRuntimeStatus::CodexFingerprintWebSocketHeaderMismatch
        | AttestedWorkerRuntimeStatus::CodexFingerprintOAuthHeaderMismatch
        | AttestedWorkerRuntimeStatus::CodexMetadataSizeExceeded
        | AttestedWorkerRuntimeStatus::CodexMetadataJsonInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataObjectRequired
        | AttestedWorkerRuntimeStatus::CodexMetadataInstallationIdInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataSessionIdInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataThreadIdInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataAgentNameFieldInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataRequestKindFieldInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataRequestKindUnsupported
        | AttestedWorkerRuntimeStatus::CodexMetadataTurnIdFieldInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataTurnIdInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataWindowIdFieldInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataWindowIdInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataSandboxModeFieldInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataSandboxFieldInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataSandboxTokenInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataSandboxModeUnsupported
        | AttestedWorkerRuntimeStatus::CodexMetadataReviewFlagInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataOptionalUuidInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataSubagentKindInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataExtraEntryCountExceeded
        | AttestedWorkerRuntimeStatus::CodexMetadataExtraKeyInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataExtraValueTypeInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataExtraValueSizeExceeded
        | AttestedWorkerRuntimeStatus::CodexMetadataAgentPathInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataAgentPathRootInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataAgentPathEmptySegment
        | AttestedWorkerRuntimeStatus::CodexMetadataAgentPathSegmentInvalid
        | AttestedWorkerRuntimeStatus::CodexMetadataSubagentHeaderMismatch
        | AttestedWorkerRuntimeStatus::CodexMetadataSubagentLineageIncomplete
        | AttestedWorkerRuntimeStatus::CodexMetadataHeaderMismatch
        | AttestedWorkerRuntimeStatus::AllowedUpstreamUrlInvalid
        | AttestedWorkerRuntimeStatus::AllowedUpstreamSchemeInvalid
        | AttestedWorkerRuntimeStatus::AllowedUpstreamHostMissing
        | AttestedWorkerRuntimeStatus::AllowedUpstreamHostRejected
        | AttestedWorkerRuntimeStatus::CodexUpstreamRouteMissing
        | AttestedWorkerRuntimeStatus::CodexImageUpstreamRouteMissing
        | AttestedWorkerRuntimeStatus::RealtimeUpstreamRouteMissing
        | AttestedWorkerRuntimeStatus::RealtimeResumeStateMissing
        | AttestedWorkerRuntimeStatus::RealtimeStartMetadataFrameMissing
        | AttestedWorkerRuntimeStatus::RealtimeStartMetadataFrameKindInvalid
        | AttestedWorkerRuntimeStatus::RealtimeStartMetadataFrameSessionMismatch
        | AttestedWorkerRuntimeStatus::RealtimeStartMetadataFrameSequenceInvalid
        | AttestedWorkerRuntimeStatus::RealtimeStartMetadataFramePayloadMissing
        | AttestedWorkerRuntimeStatus::RealtimeInboundOperationUnsupported
        | AttestedWorkerRuntimeStatus::RealtimeSessionStartFrameKindInvalid
        | AttestedWorkerRuntimeStatus::RealtimeSessionIdMissing
        | AttestedWorkerRuntimeStatus::RealtimeRequestIdMissing
        | AttestedWorkerRuntimeStatus::RealtimeNoiseHandshakeMissing
        | AttestedWorkerRuntimeStatus::RealtimeInboundOperationMissing
        | AttestedWorkerRuntimeStatus::RealtimeWebSocketPayloadEmpty
        | AttestedWorkerRuntimeStatus::RealtimeWebSocketPayloadJsonInvalid
        | AttestedWorkerRuntimeStatus::RealtimeWebSocketMessageTypeMissing
        | AttestedWorkerRuntimeStatus::RealtimeResponseAppendUnsupported
        | AttestedWorkerRuntimeStatus::RealtimeWebSocketRequestTypeUnsupported
        | AttestedWorkerRuntimeStatus::RealtimeSessionStartFrameMissing
        | AttestedWorkerRuntimeStatus::RealtimeTurnQueueRestoreFailed
        | AttestedWorkerRuntimeStatus::RealtimeClientMessagePayloadMissing
        | AttestedWorkerRuntimeStatus::RealtimeTurnRequestIdInvalid
        | AttestedWorkerRuntimeStatus::RealtimeClientFrameKindUnexpected
        | AttestedWorkerRuntimeStatus::RealtimeCodexFingerprintMissing
        | AttestedWorkerRuntimeStatus::RealtimeCodexFingerprintInvalid
        | AttestedWorkerRuntimeStatus::AccountProbeCredentialIdentityMismatch
        | AttestedWorkerRuntimeStatus::CompletionRouteCredentialIdentityMismatch
        | AttestedWorkerRuntimeStatus::CompletionStartRequestIdMismatch
        | AttestedWorkerRuntimeStatus::CompletionStartProviderMismatch
        | AttestedWorkerRuntimeStatus::CompletionStartModelMismatch
        | AttestedWorkerRuntimeStatus::ProvisionAccountKeyMismatch
        | AttestedWorkerRuntimeStatus::ProvisionAccountKeyTypeMismatch
        | AttestedWorkerRuntimeStatus::ProvisionCredentialRegistrationIdMismatch
        | AttestedWorkerRuntimeStatus::ProvisionCredentialBindingIdMismatch
        | AttestedWorkerRuntimeStatus::ProvisionCredentialRuntimeRevisionMismatch
        | AttestedWorkerRuntimeStatus::ProvisionCredentialWorkerGenerationMismatch
        | AttestedWorkerRuntimeStatus::RouteMonitorCredentialIdentityMismatch
        | AttestedWorkerRuntimeStatus::RealtimeFrameRequestIdMismatch
        | AttestedWorkerRuntimeStatus::RealtimeFrameProviderMismatch
        | AttestedWorkerRuntimeStatus::RealtimeFrameModelMismatch
        | AttestedWorkerRuntimeStatus::RealtimeFrameInboundOperationMismatch
        | AttestedWorkerRuntimeStatus::RealtimeRouteCredentialIdentityMismatch
        | AttestedWorkerRuntimeStatus::FingerprintBundleRevisionStale
        | AttestedWorkerRuntimeStatus::AccountUsageProbeUnsupported
        | AttestedWorkerRuntimeStatus::ProtocolSchemaBundleRevisionStale
        | AttestedWorkerRuntimeStatus::ProtocolSchemaRequestJsonInvalid
        | AttestedWorkerRuntimeStatus::ProtocolSchemaRequiredFieldMissing
        | AttestedWorkerRuntimeStatus::ResponsesToolDeclarationConflict
        | AttestedWorkerRuntimeStatus::ResponsesToolChoiceInvalid
        | AttestedWorkerRuntimeStatus::CompletionFrameVariantMissing
        | AttestedWorkerRuntimeStatus::RealtimeFrameVariantMissing
        | AttestedWorkerRuntimeStatus::ModerationContentBlocked
        | AttestedWorkerRuntimeStatus::CompletionInputTokenLimitExceeded
        | AttestedWorkerRuntimeStatus::ModerationSessionKeyInvalid
        | AttestedWorkerRuntimeStatus::WorkerRuntimePolicyRevisionStale => CLIENT_ERROR,

        AttestedWorkerRuntimeStatus::TeeProfileParseFailed
        | AttestedWorkerRuntimeStatus::SystemTimeReadFailed
        | AttestedWorkerRuntimeStatus::InternalGrpcServerOpenFailed
        | AttestedWorkerRuntimeStatus::PartnerAccountIdentityResolutionFailed
        | AttestedWorkerRuntimeStatus::AccountProbeClockReadFailed
        | AttestedWorkerRuntimeStatus::CredentialBindingSerializationFailed
        | AttestedWorkerRuntimeStatus::UpstreamAuthorizationHeaderInvalid
        | AttestedWorkerRuntimeStatus::UpstreamHeaderInvalid
        | AttestedWorkerRuntimeStatus::UpstreamJsonRequestSerializationFailed
        | AttestedWorkerRuntimeStatus::WorkerAttestationSerializationFailed
        | AttestedWorkerRuntimeStatus::PartnerE2eeAttestationDocumentSerializationFailed
        | AttestedWorkerRuntimeStatus::PartnerE2eeAttestationTranscriptSerializationFailed
        | AttestedWorkerRuntimeStatus::CompletionGrpcStreamReadFailed
        | AttestedWorkerRuntimeStatus::CompletionSessionOpenFailed
        | AttestedWorkerRuntimeStatus::CompletionResponseChannelClosed
        | AttestedWorkerRuntimeStatus::CompletionRetryRequestWriteFailed
        | AttestedWorkerRuntimeStatus::CompletionRetrySelectionTimedOut
        | AttestedWorkerRuntimeStatus::CompletionRetrySelectionClosed
        | AttestedWorkerRuntimeStatus::CompletionResponseFragmentTooLarge
        | AttestedWorkerRuntimeStatus::CompletionPayloadSerializationFailed
        | AttestedWorkerRuntimeStatus::CompletionPayloadEncryptionFailed
        | AttestedWorkerRuntimeStatus::CompletionResponseMeasurementFailed
        | AttestedWorkerRuntimeStatus::CompletionUsageReceiptSerializationFailed
        | AttestedWorkerRuntimeStatus::RealtimeGrpcFrameReadFailed
        | AttestedWorkerRuntimeStatus::RealtimeGrpcFrameWriteFailed
        | AttestedWorkerRuntimeStatus::RealtimeStartFrameReadFailed
        | AttestedWorkerRuntimeStatus::RealtimeSessionStartFrameWriteFailed
        | AttestedWorkerRuntimeStatus::RealtimeStartMetadataReadFailed
        | AttestedWorkerRuntimeStatus::RealtimeStartMetadataDecryptFailed
        | AttestedWorkerRuntimeStatus::RealtimeClientFrameReadFailed
        | AttestedWorkerRuntimeStatus::RealtimeClientFrameDecryptFailed
        | AttestedWorkerRuntimeStatus::RealtimePingCloseFrameWriteFailed
        | AttestedWorkerRuntimeStatus::RealtimeCloseFrameWriteFailed
        | AttestedWorkerRuntimeStatus::RealtimeInvalidQueuedMessageCloseFrameWriteFailed
        | AttestedWorkerRuntimeStatus::RealtimeQueuedPreflightCloseFrameWriteFailed
        | AttestedWorkerRuntimeStatus::RealtimeUpstreamErrorCloseFrameWriteFailed
        | AttestedWorkerRuntimeStatus::RealtimeWorkerFrameEncryptFailed
        | AttestedWorkerRuntimeStatus::RealtimeWorkerFrameWriteFailed
        | AttestedWorkerRuntimeStatus::RealtimeFailureReceiptWriteFailed
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketAuthorizationHeaderInvalid
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketTurnStateHeaderInvalid
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketForwardedHeaderInvalid
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketFingerprintHeaderInvalid
        | AttestedWorkerRuntimeStatus::ExecutedOperationSerializationFailed
        | AttestedWorkerRuntimeStatus::CompletionHeaderCountOverflow
        | AttestedWorkerRuntimeStatus::WorkerNoiseKeypairInitializationFailed
        | AttestedWorkerRuntimeStatus::UsageSigningPublicKeyDerivationFailed
        | AttestedWorkerRuntimeStatus::CompletionPartsEncryptionFailed
        | AttestedWorkerRuntimeStatus::UsageReceiptJsonSerializationFailed
        | AttestedWorkerRuntimeStatus::UsageReceiptSigningFailed
        | AttestedWorkerRuntimeStatus::SevSnpWorkerDocumentBuildFailed
        | AttestedWorkerRuntimeStatus::SevSnpPartnerPublicKeyEncodingInvalid
        | AttestedWorkerRuntimeStatus::SevSnpPartnerDocumentBuildFailed
        | AttestedWorkerRuntimeStatus::PartnerAttestationPublicKeyEncodingInvalid
        | AttestedWorkerRuntimeStatus::ClaudeRequestWireSerializationFailed
        | AttestedWorkerRuntimeStatus::ClaudeSignatureRetryWireSerializationFailed
        | AttestedWorkerRuntimeStatus::ClaudeToolSignatureRetryWireSerializationFailed
        | AttestedWorkerRuntimeStatus::CompletionAdapterUpstreamBodySerializationFailed
        | AttestedWorkerRuntimeStatus::CompletionAdapterResponseUtf8Invalid
        | AttestedWorkerRuntimeStatus::CompletionAdapterResponseShapeInvalid
        | AttestedWorkerRuntimeStatus::CompletionHistoryBodySerializationFailed
        | AttestedWorkerRuntimeStatus::CompletionAdapterSseDataSerializationFailed
        | AttestedWorkerRuntimeStatus::ResponsesToAnthropicSerializationFailed
        | AttestedWorkerRuntimeStatus::ResponsesToChatSerializationFailed
        | AttestedWorkerRuntimeStatus::AnthropicToResponsesSerializationFailed
        | AttestedWorkerRuntimeStatus::CompletionAdapterSseEventUtf8Invalid
        | AttestedWorkerRuntimeStatus::CompletionAdapterPendingSseUtf8Invalid
        | AttestedWorkerRuntimeStatus::OpenAiModelsResponseSerializationFailed
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketBinaryUtf8Invalid
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketRequestSerializationFailed
        | AttestedWorkerRuntimeStatus::OpenAiResponseAdaptationFailed
        | AttestedWorkerRuntimeStatus::ClaudeResponseAdaptationFailed
        | AttestedWorkerRuntimeStatus::OpenAiStreamAdaptationFailed
        | AttestedWorkerRuntimeStatus::ClaudeStreamAdaptationFailed
        | AttestedWorkerRuntimeStatus::OpenAiModelsResponseJsonInvalid
        | AttestedWorkerRuntimeStatus::OpenAiModelsResponseShapeInvalid
        | AttestedWorkerRuntimeStatus::OpenAiModelsResponseEmpty
        | AttestedWorkerRuntimeStatus::UsageOutcomeMissing
        | AttestedWorkerRuntimeStatus::PartnerUpstreamConnectResultFrameInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFailureIdentityMissing
        | AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFailureMessageMissing
        | AttestedWorkerRuntimeStatus::PartnerUpstreamConnectSuccessPipeIdMissing
        | AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFailureErrorCodeInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFailureMessageInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamConnectSuccessPipeIdInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamCloseErrorCodeInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamCloseErrorMessageMissing
        | AttestedWorkerRuntimeStatus::PartnerUpstreamCloseErrorMessageInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamErrorCodeMissing
        | AttestedWorkerRuntimeStatus::PartnerUpstreamErrorCodeInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamErrorMessageMissing
        | AttestedWorkerRuntimeStatus::PartnerUpstreamErrorMessageInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamInboundFrameKindInvalid
        | AttestedWorkerRuntimeStatus::ClaudeOAuthProfileResponseJsonInvalid
        | AttestedWorkerRuntimeStatus::OpenAiCompletionTerminalPayloadInvalid
        | AttestedWorkerRuntimeStatus::ClaudeOAuthProfileResponseReadFailed
        | AttestedWorkerRuntimeStatus::CodexFingerprintContextMissing
        | AttestedWorkerRuntimeStatus::RealtimePreflightFailureCloseFrameWriteFailed
        | AttestedWorkerRuntimeStatus::RealtimeUpstreamEndedCloseFrameWriteFailed
        | AttestedWorkerRuntimeStatus::RealtimeUpstreamCloseMessageFrameWriteFailed
        | AttestedWorkerRuntimeStatus::ConfigInternalGrpcAddressInvalid
        | AttestedWorkerRuntimeStatus::ConfigWorkerIdMissing
        | AttestedWorkerRuntimeStatus::ConfigWorkerIncarnationIdInvalid
        | AttestedWorkerRuntimeStatus::ConfigWorkerVersionMissing
        | AttestedWorkerRuntimeStatus::ConfigSevSnpVmplInvalid
        | AttestedWorkerRuntimeStatus::ConfigInternalGrpcBindAddressInvalid
        | AttestedWorkerRuntimeStatus::ConfigRelayGrpcTargetMissing
        | AttestedWorkerRuntimeStatus::ConfigWorkerApiKeyMissing
        | AttestedWorkerRuntimeStatus::ModelCapabilitySerializationFailed
        | AttestedWorkerRuntimeStatus::AccountStatusRelayConnectFailed
        | AttestedWorkerRuntimeStatus::AccountStatusWorkerApiKeyMissing
        | AttestedWorkerRuntimeStatus::AccountStatusMetadataInvalid
        | AttestedWorkerRuntimeStatus::AccountStatusRpcFailed
        | AttestedWorkerRuntimeStatus::UsageSigningPublicKeyMismatch
        | AttestedWorkerRuntimeStatus::UsageExecutedOperationMissing
        | AttestedWorkerRuntimeStatus::AccountBenefitsFailed
        | AttestedWorkerRuntimeStatus::UpstreamHeaderValueInvalid
        | AttestedWorkerRuntimeStatus::UpstreamHeaderNameInvalid
        | AttestedWorkerRuntimeStatus::CompletionUpstreamOperationMissing
        | AttestedWorkerRuntimeStatus::OpenAiInputTokenCountMissing
        | AttestedWorkerRuntimeStatus::CodexImageResponseDataMissing
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketUrlSchemeInvalid
        | AttestedWorkerRuntimeStatus::CompletionReasoningEffortMissing
        | AttestedWorkerRuntimeStatus::CrossProviderCompactionSummaryEmpty
        | AttestedWorkerRuntimeStatus::CrossProviderCompactionSummaryTooLarge
        | AttestedWorkerRuntimeStatus::CrossProviderCompactionResponseInvalid
        | AttestedWorkerRuntimeStatus::CrossProviderCompactionResponseSerializationFailed
        | AttestedWorkerRuntimeStatus::CodexFingerprintTurnMetadataBuildFailed
        | AttestedWorkerRuntimeStatus::CodexMetadataBuildFailed
        | AttestedWorkerRuntimeStatus::CodexMetadataSerializationFailed
        | AttestedWorkerRuntimeStatus::ProxiedUpstreamUrlInvalid
        | AttestedWorkerRuntimeStatus::ProxiedUpstreamSchemeInvalid
        | AttestedWorkerRuntimeStatus::ProxiedUpstreamHostMissing
        | AttestedWorkerRuntimeStatus::ProxiedUpstreamPortMissing
        | AttestedWorkerRuntimeStatus::ProxiedUpstreamProxyConfigMissing
        | AttestedWorkerRuntimeStatus::PartnerUpstreamUrlInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamSchemeInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamHostMissing
        | AttestedWorkerRuntimeStatus::PartnerUpstreamPortMissing
        | AttestedWorkerRuntimeStatus::CodexModelsUrlInvalid
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketUrlInvalid
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketSchemeConversionFailed
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketBaseUrlInvalid
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketBaseSchemeInvalid
        | AttestedWorkerRuntimeStatus::RealtimeWebSocketUrlInvalid
        | AttestedWorkerRuntimeStatus::RealtimeUpstreamTargetInvalid
        | AttestedWorkerRuntimeStatus::RealtimeUpstreamMessageTypeUnsupported
        | AttestedWorkerRuntimeStatus::PartnerAccountTierMissing
        | AttestedWorkerRuntimeStatus::SevSnpGuestDeviceUnavailable
        | AttestedWorkerRuntimeStatus::SevSnpReportRequestFailed
        | AttestedWorkerRuntimeStatus::SevSnpCertificateChainMissing
        | AttestedWorkerRuntimeStatus::SevSnpArkCertificateMissing
        | AttestedWorkerRuntimeStatus::SevSnpArkCertificateParseFailed
        | AttestedWorkerRuntimeStatus::SevSnpArkCertificatePemEncodingFailed
        | AttestedWorkerRuntimeStatus::SevSnpArkCertificatePemUtf8Invalid
        | AttestedWorkerRuntimeStatus::SevSnpAskCertificateMissing
        | AttestedWorkerRuntimeStatus::SevSnpAskCertificateParseFailed
        | AttestedWorkerRuntimeStatus::SevSnpAskCertificatePemEncodingFailed
        | AttestedWorkerRuntimeStatus::SevSnpAskCertificatePemUtf8Invalid
        | AttestedWorkerRuntimeStatus::SevSnpVekCertificateMissing
        | AttestedWorkerRuntimeStatus::SevSnpVekCertificateParseFailed
        | AttestedWorkerRuntimeStatus::SevSnpVekCertificatePemEncodingFailed
        | AttestedWorkerRuntimeStatus::SevSnpVekCertificatePemUtf8Invalid
        | AttestedWorkerRuntimeStatus::SevSnpPlatformUnsupported
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketLeaseConnectionMissing
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketBoundConnectionUnavailable
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketPoolAcquireTimedOut
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketFinalResponseSerializationFailed
        | AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFailureBizCodeInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFailureHttpCodeInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamCloseBizCodeInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamCloseHttpCodeInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamErrorBizCodeInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamErrorHttpCodeInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFailureIdentityInvalid
        | AttestedWorkerRuntimeStatus::PartnerCoordinatorConnectFailed
        | AttestedWorkerRuntimeStatus::PartnerCoordinatorRequestFailed
        | AttestedWorkerRuntimeStatus::PartnerCoordinatorRemoteErrorIdentityMissing
        | AttestedWorkerRuntimeStatus::PartnerCoordinatorRemoteErrorIdentityIncomplete
        | AttestedWorkerRuntimeStatus::PartnerCoordinatorRemoteErrorIdentityInvalid
        | AttestedWorkerRuntimeStatus::PartnerCoordinatorMetadataInvalid
        | AttestedWorkerRuntimeStatus::PartnerUpstreamConnectFrameSendFailed
        | AttestedWorkerRuntimeStatus::PartnerUpstreamConnectResultTimedOut
        | AttestedWorkerRuntimeStatus::PartnerUpstreamConnectResultStreamClosed
        | AttestedWorkerRuntimeStatus::CompletionRetryTerminalErrorIdentityMissing
        | AttestedWorkerRuntimeStatus::CompletionRetryTerminalErrorIdentityIncomplete
        | AttestedWorkerRuntimeStatus::CompletionRetryTerminalErrorIdentityInvalid
        | AttestedWorkerRuntimeStatus::FingerprintRegistryRequired
        | AttestedWorkerRuntimeStatus::FingerprintInitialBundleUnavailable
        | AttestedWorkerRuntimeStatus::FingerprintBundleHashMismatch
        | AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid
        | AttestedWorkerRuntimeStatus::FingerprintBundleSchemaUnsupported
        | AttestedWorkerRuntimeStatus::FingerprintBundleProfilesMissing
        | AttestedWorkerRuntimeStatus::FingerprintBundleCapabilityUnsupported
        | AttestedWorkerRuntimeStatus::FingerprintBundleNotLoaded
        | AttestedWorkerRuntimeStatus::FingerprintControlStreamOpenFailed
        | AttestedWorkerRuntimeStatus::FingerprintControlEventSendFailed
        | AttestedWorkerRuntimeStatus::FingerprintControlCommandInvalid
        | AttestedWorkerRuntimeStatus::OpenAiProfileAccessTokenMissing
        | AttestedWorkerRuntimeStatus::ClaudeOAuthProfileAuthorizationHeaderInvalid
        | AttestedWorkerRuntimeStatus::ProtocolSchemaRegistryRequired
        | AttestedWorkerRuntimeStatus::ProtocolSchemaInitialBundleUnavailable
        | AttestedWorkerRuntimeStatus::ProtocolSchemaBundleHashMismatch
        | AttestedWorkerRuntimeStatus::ProtocolSchemaBundleJsonInvalid
        | AttestedWorkerRuntimeStatus::ProtocolSchemaBundleSchemaUnsupported
        | AttestedWorkerRuntimeStatus::ProtocolSchemaBundleProfilesMissing
        | AttestedWorkerRuntimeStatus::ProtocolSchemaBundleCapabilityUnsupported
        | AttestedWorkerRuntimeStatus::ProtocolSchemaBundleNotLoaded
        | AttestedWorkerRuntimeStatus::ProtocolSchemaProfileMissing
        | AttestedWorkerRuntimeStatus::ProtocolSchemaRequestJsonSerializationFailed
        | AttestedWorkerRuntimeStatus::ProtocolSchemaControlStreamOpenFailed
        | AttestedWorkerRuntimeStatus::ProtocolSchemaControlEventSendFailed
        | AttestedWorkerRuntimeStatus::ProtocolSchemaControlCommandInvalid
        | AttestedWorkerRuntimeStatus::ChatToResponsesSerializationFailed
        | AttestedWorkerRuntimeStatus::CompletionAdapterToolCallArgumentsInvalid
        | AttestedWorkerRuntimeStatus::RealtimeOutboundFrameKindInvalid
        | AttestedWorkerRuntimeStatus::CodexHttpRequestCompressionFailed
        | AttestedWorkerRuntimeStatus::ModerationConfigUnavailable
        | AttestedWorkerRuntimeStatus::ModerationConfigHashMismatch
        | AttestedWorkerRuntimeStatus::ModerationConfigJsonInvalid
        | AttestedWorkerRuntimeStatus::ModerationExecutionUnavailable
        | AttestedWorkerRuntimeStatus::ModerationResultInvalid
        | AttestedWorkerRuntimeStatus::ModerationResultReportFailed
        | AttestedWorkerRuntimeStatus::ModerationUpstreamTimedOut
        | AttestedWorkerRuntimeStatus::CompletionInputTokenLimitMissing
        | AttestedWorkerRuntimeStatus::AccountMaintenanceProbeTimedOut
        | AttestedWorkerRuntimeStatus::OpenAiUsageProfileRequestBuildFailed
        | AttestedWorkerRuntimeStatus::OpenAiUsageProfileResponseReadFailed
        | AttestedWorkerRuntimeStatus::OpenAiUsageProfileResponseJsonInvalid
        | AttestedWorkerRuntimeStatus::OpenAiUsageProfileTierMissing
        | AttestedWorkerRuntimeStatus::UpstreamBundleSetMismatch
        | AttestedWorkerRuntimeStatus::WorkerRuntimePolicyInitialUnavailable
        | AttestedWorkerRuntimeStatus::WorkerRuntimePolicyHashMismatch
        | AttestedWorkerRuntimeStatus::WorkerRuntimePolicyJsonInvalid
        | AttestedWorkerRuntimeStatus::WorkerRuntimePolicySchemaUnsupported
        | AttestedWorkerRuntimeStatus::WorkerRuntimePolicyCapabilityUnsupported
        | AttestedWorkerRuntimeStatus::WorkerRuntimePolicyNotLoaded
        | AttestedWorkerRuntimeStatus::WorkerRuntimePolicyControlUnavailable
        | AttestedWorkerRuntimeStatus::SevSnpEvidenceSerializationFailed
        | AttestedWorkerRuntimeStatus::CriticalTaskExited
        | AttestedWorkerRuntimeStatus::RuntimeExited
        | AttestedWorkerRuntimeStatus::OpenAiResponsesWebSocketAggregationStateInvalid
        | AttestedWorkerRuntimeStatus::UpstreamErrorRulesInitialFetchFailed
        | AttestedWorkerRuntimeStatus::UpstreamErrorRulesNotLoaded
        | AttestedWorkerRuntimeStatus::UpstreamErrorRulesInvalid
        | AttestedWorkerRuntimeStatus::UpstreamErrorRulesHashMismatch
        | AttestedWorkerRuntimeStatus::UpstreamErrorRulesCapabilityUnsupported
        | AttestedWorkerRuntimeStatus::UpstreamErrorRulesControlStreamFailed => FATAL,
    }
}

/// Classify a remote partner-route error identity returned from the relay/partner coordinator.
pub(crate) fn classify_remote_identity(identity: &RemoteErrorIdentity) -> StatusPolicy {
    if is_partner_route_retry_code(identity.error_code()) {
        return SWITCH_EXCLUDE_PARTNER_INSTANCE;
    }
    if is_transient_relay_retry_code(identity.error_code()) {
        return SWITCH_TRANSIENT_NO_EFFECT;
    }
    if (400..=499).contains(&identity.http_code()) {
        CLIENT_ERROR
    } else {
        FATAL
    }
}

mod remote_retry_codes {
    pub(super) const TRANSIENT_RELAY: &[&str] = &[
        "NO_ROUTABLE_PARTNER_LLM_ACCOUNT",
        "RELAY_INSTANCE_NOT_ACTIVE",
    ];

    pub(super) const PARTNER_ROUTE: &[&str] = &[
        "PARTNER_ACCOUNT_EGRESS_ROUTE_MISMATCH",
        "PARTNER_ACCOUNT_EGRESS_SNAPSHOT_EXPIRED",
        "PARTNER_ACCOUNT_EGRESS_SNAPSHOT_MISSING",
        "PARTNER_ACCOUNT_EGRESS_SNAPSHOT_REVISION_STALE",
        "PARTNER_ACCOUNT_EGRESS_SNAPSHOT_TIME_INVALID",
        "PARTNER_ACCOUNT_EGRESS_SOURCE_INVALID",
        "PARTNER_CLIENT_EGRESS_OBSERVATION_UNAVAILABLE",
        "PARTNER_CLIENT_INSTANCE_DISABLED",
        "PARTNER_CLIENT_UPSTREAM_AGENT_STREAM_OPEN_FAILED",
        "PARTNER_CLIENT_UPSTREAM_AGENT_STREAM_READ_FAILED",
        "PARTNER_CLIENT_UPSTREAM_AGENT_STREAM_WRITE_FAILED",
        "PARTNER_CLIENT_UPSTREAM_AGENT_UNAVAILABLE",
        "PARTNER_CLIENT_UPSTREAM_PIPE_READ_FAILED",
        "PARTNER_CLIENT_UPSTREAM_PIPE_WRITE_FAILED",
        "PARTNER_CLIENT_UPSTREAM_TARGET_CONNECTION_FAILED",
        "PARTNER_CLIENT_UPSTREAM_TARGET_RESOLUTION_FAILED",
        "PARTNER_RUNTIME_SESSION_NOT_ACTIVE",
        primerouter_core::relay::PARTNER_UPSTREAM_AGENT_DISCONNECTED,
        "PARTNER_UPSTREAM_AGENT_NOT_CONNECTED",
        "PARTNER_UPSTREAM_AGENT_ON_DIFFERENT_RELAY_INSTANCE",
        "PARTNER_UPSTREAM_AGENT_REPLACED",
        "PARTNER_UPSTREAM_PIPE_SESSION_NOT_USABLE",
        "RELAY_PARTNER_UPSTREAM_FORWARD_FAILED",
    ];
}

fn is_transient_relay_retry_code(code: &str) -> bool {
    remote_retry_codes::TRANSIENT_RELAY.contains(&code)
}

fn is_partner_route_retry_code(code: &str) -> bool {
    remote_retry_codes::PARTNER_ROUTE.contains(&code)
}
