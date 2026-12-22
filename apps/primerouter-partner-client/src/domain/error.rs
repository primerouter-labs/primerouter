use primerouter_error_contract::{
    ApiStatus, ErrorContract, FailureRecord, OperationContext, RemoteErrorIdentity,
};
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::sync::Arc;

pub type PartnerClientResult<T> = Result<T, PartnerClientError>;

#[derive(Debug, Clone, Copy, Eq, PartialEq, ApiStatus)]
pub(crate) enum PartnerClientApiStatus {
    #[api_status(
        http = 500,
        biz = 321185,
        code = "PARTNER_CLIENT_ACCOUNT_COMMAND_LEGACY_FAILURE",
        message = "A previous account maintenance attempt failed"
    )]
    AccountCommandLegacyFailure,
    #[api_status(
        http = 500,
        biz = 321186,
        code = "PARTNER_CLIENT_ACCOUNT_COMMAND_LEASE_EXPIRED",
        message = "The account maintenance execution lease expired"
    )]
    AccountCommandLeaseExpired,
    #[api_status(
        http = 500,
        biz = 320725,
        code = "PARTNER_CLIENT_ACCOUNT_COMMAND_STATE_PERSIST_FAILED",
        message = "Account command state could not be saved"
    )]
    AccountCommandStatePersistFailed,
    #[api_status(
        http = 400,
        biz = 321167,
        code = "PARTNER_CLIENT_ACCOUNT_EGRESS_REQUIRED",
        message = "Choose an egress mode for this account"
    )]
    AccountEgressRequired,
    #[api_status(
        http = 400,
        biz = 321168,
        code = "PARTNER_CLIENT_ACCOUNT_EGRESS_PROXY_REQUIRED",
        message = "Proxy egress requires a bound proxy; direct egress cannot carry a proxy"
    )]
    AccountEgressProxyRequired,
    #[api_status(
        http = 400,
        biz = 321187,
        code = "PARTNER_CLIENT_ACCOUNT_UPLOAD_CLIENT_EGRESS_REGION_UNSUPPORTED",
        message = "This account cannot be uploaded through a Partner Client exit in mainland China"
    )]
    AccountUploadClientEgressRegionUnsupported,
    #[api_status(
        http = 400,
        biz = 321169,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_EGRESS_FORBIDDEN",
        message = "Local login sync requires Client egress or a proxy without direct fallback"
    )]
    LocalLoginEgressForbidden,
    #[api_status(
        http = 404,
        biz = 320002,
        code = "PARTNER_CLIENT_ROUTE_NOT_FOUND",
        message = "Route not found"
    )]
    RouteNotFound,
    #[api_status(
        http = 400,
        biz = 320003,
        code = "PARTNER_CLIENT_OAUTH_ACCOUNT_ID_REQUIRED",
        message = "OAuth account identity is required"
    )]
    OAuthAccountIdRequired,
    #[api_status(
        http = 400,
        biz = 320004,
        code = "PARTNER_CLIENT_OAUTH_TOKEN_EXPIRY_REQUIRED",
        message = "OAuth access token expiry is required when no refresh token is available"
    )]
    OAuthTokenExpiryRequired,
    #[api_status(
        http = 409,
        biz = 320005,
        code = "PARTNER_CLIENT_OAUTH_TOKEN_EXPIRED",
        message = "OAuth access token has expired and no refresh token is available"
    )]
    OAuthTokenExpired,
    #[api_status(
        http = 400,
        biz = 320006,
        code = "PARTNER_CLIENT_LLM_PROVIDER_CODE_REQUIRED",
        message = "LLM provider code is required"
    )]
    LlmProviderCodeRequired,
    #[api_status(
        http = 400,
        biz = 320007,
        code = "PARTNER_CLIENT_ACCOUNT_DISPLAY_NAME_REQUIRED",
        message = "Account display name is required"
    )]
    AccountDisplayNameRequired,
    #[api_status(
        http = 400,
        biz = 320008,
        code = "PARTNER_CLIENT_CREDENTIAL_REGISTRATION_ID_REQUIRED",
        message = "Credential registration id is required"
    )]
    CredentialRegistrationIdRequired,
    #[api_status(
        http = 400,
        biz = 320009,
        code = "PARTNER_CLIENT_LLM_PROVIDER_CHANNEL_UNAVAILABLE",
        message = "The selected LLM provider channel is unavailable"
    )]
    LlmProviderChannelUnavailable,
    #[api_status(
        http = 502,
        biz = 320011,
        code = "PARTNER_CLIENT_RELAY_PAGINATION_LIMIT_EXCEEDED",
        message = "Relay pagination exceeded the Partner Client safety limit"
    )]
    RelayPaginationLimitExceeded,
    #[api_status(
        http = 400,
        biz = 320012,
        code = "PARTNER_CLIENT_PROXY_DISPLAY_NAME_INVALID",
        message = "Proxy display name is invalid"
    )]
    ProxyDisplayNameInvalid,
    #[api_status(
        http = 400,
        biz = 320013,
        code = "PARTNER_CLIENT_PROXY_IMPORT_URL_INVALID",
        message = "Proxy import URL is invalid"
    )]
    ProxyImportUrlInvalid,
    #[api_status(
        http = 400,
        biz = 320015,
        code = "PARTNER_CLIENT_UPSTREAM_TARGET_PIPE_ID_MISSING",
        message = "Upstream pipe id is required"
    )]
    UpstreamTargetPipeIdMissing,
    #[api_status(
        http = 400,
        biz = 320018,
        code = "PARTNER_CLIENT_OAUTH_AUTHORIZATION_CODE_MISSING",
        message = "OAuth authorization code is required"
    )]
    OAuthAuthorizationCodeMissing,
    #[api_status(
        http = 400,
        biz = 320019,
        code = "PARTNER_CLIENT_OAUTH_STATE_MISSING",
        message = "OAuth state is required"
    )]
    OAuthStateMissing,
    #[api_status(
        http = 400,
        biz = 320020,
        code = "PARTNER_CLIENT_OAUTH_STATE_MISMATCH",
        message = "OAuth state does not match the local authorization session"
    )]
    OAuthStateMismatch,
    #[api_status(
        http = 400,
        biz = 320021,
        code = "PARTNER_CLIENT_OAUTH_SESSION_ID_MISSING",
        message = "OAuth session id is required"
    )]
    OAuthSessionIdMissing,
    #[api_status(
        http = 409,
        biz = 320022,
        code = "PARTNER_CLIENT_OAUTH_SESSION_FLOW_MISMATCH",
        message = "OAuth session belongs to a different authorization flow"
    )]
    OAuthSessionFlowMismatch,
    #[api_status(
        http = 410,
        biz = 320023,
        code = "PARTNER_CLIENT_OAUTH_SESSION_EXPIRED",
        message = "OAuth authorization session was not found or has expired"
    )]
    OAuthSessionExpired,
    #[api_status(
        http = 400,
        biz = 320024,
        code = "PARTNER_CLIENT_PROXY_HOST_INVALID",
        message = "Proxy host is invalid"
    )]
    ProxyHostInvalid,
    #[api_status(
        http = 400,
        biz = 320025,
        code = "PARTNER_CLIENT_PROXY_PORT_INVALID",
        message = "Proxy port is invalid"
    )]
    ProxyPortInvalid,
    #[api_status(
        http = 400,
        biz = 320026,
        code = "PARTNER_CLIENT_PROXY_USERNAME_REQUIRED",
        message = "Proxy username is required when a password is configured"
    )]
    ProxyUsernameRequired,
    #[api_status(
        http = 400,
        biz = 320029,
        code = "PARTNER_CLIENT_PROXY_URL_INVALID",
        message = "Proxy URL is invalid"
    )]
    ProxyUrlInvalid,
    #[api_status(
        http = 400,
        biz = 320030,
        code = "PARTNER_CLIENT_PROXY_USERNAME_INVALID",
        message = "Proxy username is invalid"
    )]
    ProxyUsernameInvalid,
    #[api_status(
        http = 400,
        biz = 320031,
        code = "PARTNER_CLIENT_PROXY_PASSWORD_INVALID",
        message = "Proxy password is invalid"
    )]
    ProxyPasswordInvalid,
    #[api_status(
        http = 400,
        biz = 320032,
        code = "PARTNER_CLIENT_UPSTREAM_TARGET_HOST_MISSING",
        message = "Upstream target host is required"
    )]
    UpstreamTargetHostMissing,
    #[api_status(
        http = 400,
        biz = 320033,
        code = "PARTNER_CLIENT_UPSTREAM_TARGET_PORT_INVALID",
        message = "Upstream target port is invalid"
    )]
    UpstreamTargetPortInvalid,
    #[api_status(
        http = 401,
        biz = 320101,
        code = "PARTNER_CLIENT_API_KEY_MISSING",
        message = "Partner API key is missing"
    )]
    PartnerApiKeyMissing,
    #[api_status(
        http = 401,
        biz = 320102,
        code = "PARTNER_CLIENT_API_KEY_UNAUTHORIZED",
        message = "Partner API key is unauthorized"
    )]
    PartnerApiKeyUnauthorized,
    #[api_status(
        http = 401,
        biz = 320103,
        code = "PARTNER_CLIENT_API_KEY_NOT_FOUND",
        message = "Partner API key does not exist or has been deleted"
    )]
    PartnerApiKeyNotFound,
    #[api_status(
        http = 401,
        biz = 320104,
        code = "PARTNER_CLIENT_API_KEY_DISABLED",
        message = "Partner API key is disabled"
    )]
    PartnerApiKeyDisabled,
    #[api_status(
        http = 401,
        biz = 320106,
        code = "PARTNER_CLIENT_WEB_SESSION_MISSING",
        message = "Partner Client login is required"
    )]
    PartnerWebSessionMissing,
    #[api_status(
        http = 401,
        biz = 320107,
        code = "PARTNER_CLIENT_WEB_SESSION_EXPIRED",
        message = "Partner Client login session is invalid or expired"
    )]
    PartnerWebSessionExpired,
    #[api_status(
        http = 502,
        biz = 320311,
        code = "PARTNER_CLIENT_RELAY_GRPC_TRANSPORT_FAILED",
        message = "Relay gRPC transport failed"
    )]
    RelayGrpcTransportFailed,
    #[api_status(
        http = 502,
        biz = 320312,
        code = "PARTNER_CLIENT_RELAY_REMOTE_ERROR_IDENTITY_MISSING",
        message = "Relay error response is missing its structured identity"
    )]
    RelayRemoteErrorIdentityMissing,
    #[api_status(
        http = 502,
        biz = 320315,
        code = "PARTNER_CLIENT_RELAY_REMOTE_ERROR_IDENTITY_INCOMPLETE",
        message = "Relay error response contains an incomplete structured identity"
    )]
    RelayRemoteErrorIdentityIncomplete,
    #[api_status(
        http = 502,
        biz = 320316,
        code = "PARTNER_CLIENT_RELAY_REMOTE_REQUEST_REJECTED",
        message = "Relay rejected the request"
    )]
    RelayRemoteRequestRejected,
    #[api_status(
        http = 502,
        biz = 320317,
        code = "PARTNER_CLIENT_RELAY_HTTP_REQUEST_REJECTED",
        message = "The request failed. Relay returned HTTP {{httpStatus}}."
    )]
    RelayHttpRequestRejected,
    #[api_status(
        http = 502,
        biz = 320406,
        code = "PARTNER_CLIENT_OAUTH_PROVIDER_ACCOUNT_ID_MISSING",
        message = "OAuth provider response did not include an account identity"
    )]
    OAuthProviderAccountIdMissing,
    #[api_status(
        http = 409,
        biz = 320407,
        code = "PARTNER_CLIENT_OAUTH_REFRESH_TOKEN_MISSING",
        message = "OAuth refresh token is missing"
    )]
    OAuthRefreshTokenMissing,
    #[api_status(
        http = 500,
        biz = 320410,
        code = "PARTNER_CLIENT_OAUTH_SESSION_STORE_WRITE_FAILED",
        message = "OAuth authorization session could not be stored"
    )]
    OAuthSessionStoreWriteFailed,
    #[api_status(
        http = 500,
        biz = 320411,
        code = "PARTNER_CLIENT_OAUTH_SESSION_STORE_READ_FAILED",
        message = "OAuth authorization session could not be read"
    )]
    OAuthSessionStoreReadFailed,
    #[api_status(
        http = 500,
        biz = 320412,
        code = "PARTNER_CLIENT_OAUTH_SESSION_STORE_DELETE_FAILED",
        message = "OAuth authorization session could not be deleted"
    )]
    OAuthSessionStoreDeleteFailed,
    #[api_status(
        http = 500,
        biz = 320413,
        code = "PARTNER_CLIENT_OAUTH_STATE_GENERATION_FAILED",
        message = "OAuth authorization state generation failed"
    )]
    OAuthStateGenerationFailed,
    #[api_status(
        http = 403,
        biz = 320416,
        code = "PARTNER_CLIENT_OAUTH_PROVIDER_ACCESS_RESTRICTED",
        message = "OAuth provider access is restricted for the current network or region"
    )]
    OAuthProviderAccessRestricted,
    #[api_status(
        http = 409,
        biz = 320502,
        code = "PARTNER_CLIENT_CREDENTIAL_OPERATION_SUPERSEDED",
        message = "Credential changed while the operation was in progress"
    )]
    CredentialOperationSuperseded,
    #[api_status(
        http = 409,
        biz = 320504,
        code = "PARTNER_CLIENT_CREDENTIAL_REGISTRATION_MISSING_ON_RELAY",
        message = "Credential registration no longer exists on Relay"
    )]
    CredentialRegistrationMissingOnRelay,
    #[api_status(
        http = 500,
        biz = 320506,
        code = "PARTNER_CLIENT_CREDENTIAL_LOCAL_SAVE_VERIFICATION_FAILED",
        message = "Saved credential could not be loaded for verification"
    )]
    CredentialLocalSaveVerificationFailed,
    #[api_status(
        http = 500,
        biz = 320509,
        code = "PARTNER_CLIENT_CREDENTIAL_ENVELOPE_SERIALIZATION_FAILED",
        message = "Encrypted credential envelope serialization failed"
    )]
    CredentialEnvelopeSerializationFailed,
    #[api_status(
        http = 500,
        biz = 320510,
        code = "PARTNER_CLIENT_CREDENTIAL_ENVELOPE_ENCRYPTION_FAILED",
        message = "Credential envelope encryption failed"
    )]
    CredentialEnvelopeEncryptionFailed,
    #[api_status(
        http = 409,
        biz = 320514,
        code = "PARTNER_CLIENT_CREDENTIAL_REGISTRATION_DELETING",
        message = "Credential registration is being deleted"
    )]
    CredentialRegistrationDeleting,
    #[api_status(
        http = 502,
        biz = 320603,
        code = "PARTNER_CLIENT_TEE_REGISTRY_SIGNATURE_INVALID",
        message = "TEE registry signature verification failed"
    )]
    TeeRegistrySignatureInvalid,
    #[api_status(
        http = 502,
        biz = 320604,
        code = "PARTNER_CLIENT_ATTESTED_WORKER_ATTESTATION_FAILED",
        message = "AttestedWorker attestation verification failed"
    )]
    AttestedWorkerAttestationFailed,
    #[api_status(
        http = 403,
        biz = 320605,
        code = "PARTNER_CLIENT_TEE_TRUST_POLICY_DENIED",
        message = "AttestedWorker is not trusted by the Partner Client policy"
    )]
    TeeTrustPolicyDenied,
    #[api_status(
        http = 502,
        biz = 320607,
        code = "PARTNER_CLIENT_TEE_PROTOCOL_VERSION_MISMATCH",
        message = "TEE session protocol version is unsupported"
    )]
    TeeProtocolVersionMismatch,
    #[api_status(
        http = 502,
        biz = 320608,
        code = "PARTNER_CLIENT_TEE_NOISE_PATTERN_MISMATCH",
        message = "TEE session Noise pattern is unsupported"
    )]
    TeeNoisePatternMismatch,
    #[api_status(
        http = 502,
        biz = 320609,
        code = "PARTNER_CLIENT_TEE_TRANSCRIPT_PROTOCOL_MISMATCH",
        message = "TEE attestation transcript protocol does not match the session"
    )]
    TeeTranscriptProtocolMismatch,
    #[api_status(
        http = 502,
        biz = 320610,
        code = "PARTNER_CLIENT_TEE_TRANSCRIPT_CHALLENGE_MISMATCH",
        message = "TEE attestation transcript challenge does not match"
    )]
    TeeTranscriptChallengeMismatch,
    #[api_status(
        http = 502,
        biz = 320611,
        code = "PARTNER_CLIENT_TEE_TRANSCRIPT_SESSION_MISMATCH",
        message = "TEE attestation transcript session does not match"
    )]
    TeeTranscriptSessionMismatch,
    #[api_status(
        http = 502,
        biz = 320612,
        code = "PARTNER_CLIENT_TEE_TRANSCRIPT_NOISE_MISMATCH",
        message = "TEE attestation transcript Noise pattern does not match"
    )]
    TeeTranscriptNoiseMismatch,
    #[api_status(
        http = 502,
        biz = 320613,
        code = "PARTNER_CLIENT_TEE_TRANSCRIPT_KEY_MISMATCH",
        message = "TEE attestation transcript key does not match"
    )]
    TeeTranscriptKeyMismatch,
    #[api_status(
        http = 502,
        biz = 320614,
        code = "PARTNER_CLIENT_TEE_WORKER_PROFILE_MISSING",
        message = "TEE registry does not include the Attested Worker profile"
    )]
    TeeWorkerProfileMissing,
    #[api_status(
        http = 502,
        biz = 320615,
        code = "PARTNER_CLIENT_TEE_WORKER_VERSION_REQUIRED",
        message = "Attested Worker version is required for this TEE profile"
    )]
    TeeWorkerVersionRequired,
    #[api_status(
        http = 502,
        biz = 320616,
        code = "PARTNER_CLIENT_TEE_WORKER_PROFILE_VERSION_MISSING",
        message = "TEE registry does not include the Attested Worker profile version"
    )]
    TeeWorkerProfileVersionMissing,
    #[api_status(
        http = 500,
        biz = 320617,
        code = "PARTNER_CLIENT_TEE_PROFILE_ENCODING_FAILED",
        message = "TEE profile identity encoding failed"
    )]
    TeeProfileEncodingFailed,
    #[api_status(
        http = 500,
        biz = 320618,
        code = "PARTNER_CLIENT_TEE_CHALLENGE_GENERATION_FAILED",
        message = "TEE session challenge generation failed"
    )]
    TeeChallengeGenerationFailed,
    #[api_status(
        http = 500,
        biz = 320701,
        code = "PARTNER_CLIENT_WEB_SESSION_LOOKUP_FAILED",
        message = "Partner Client login session could not be read"
    )]
    WebSessionLookupFailed,
    #[api_status(
        http = 500,
        biz = 320702,
        code = "PARTNER_CLIENT_WEB_SESSION_TOUCH_FAILED",
        message = "Partner Client login session could not be updated"
    )]
    WebSessionTouchFailed,
    #[api_status(
        http = 500,
        biz = 320703,
        code = "PARTNER_CLIENT_WEB_SESSION_USER_SAVE_FAILED",
        message = "Partner Client user session could not be stored"
    )]
    WebSessionUserSaveFailed,
    #[api_status(
        http = 500,
        biz = 320704,
        code = "PARTNER_CLIENT_WEB_SESSION_CREATE_FAILED",
        message = "Partner Client login session could not be created"
    )]
    WebSessionCreateFailed,
    #[api_status(
        http = 500,
        biz = 320705,
        code = "PARTNER_CLIENT_WEB_SESSION_DELETE_FAILED",
        message = "Partner Client login session could not be deleted"
    )]
    WebSessionDeleteFailed,
    #[api_status(
        http = 500,
        biz = 320706,
        code = "PARTNER_CLIENT_WEB_SESSION_CLEANUP_FAILED",
        message = "Expired Partner Client sessions could not be cleaned up"
    )]
    WebSessionCleanupFailed,
    #[api_status(
        http = 500,
        biz = 320707,
        code = "PARTNER_CLIENT_LOCAL_DATA_CLEAR_FAILED",
        message = "Partner Client local data could not be cleared"
    )]
    LocalDataClearFailed,
    #[api_status(
        http = 500,
        biz = 320710,
        code = "PARTNER_CLIENT_TEE_TRUST_POLICY_STORE_READ_FAILED",
        message = "TEE trust policy could not be read"
    )]
    TeeTrustPolicyStoreReadFailed,
    #[api_status(
        http = 500,
        biz = 320711,
        code = "PARTNER_CLIENT_TEE_TRUST_POLICY_STORE_WRITE_FAILED",
        message = "TEE trust policy could not be stored"
    )]
    TeeTrustPolicyStoreWriteFailed,
    #[api_status(
        http = 500,
        biz = 320713,
        code = "PARTNER_CLIENT_LOCAL_ACCOUNT_STORE_READ_FAILED",
        message = "Local account data could not be read"
    )]
    LocalAccountStoreReadFailed,
    #[api_status(
        http = 500,
        biz = 320714,
        code = "PARTNER_CLIENT_LOCAL_ACCOUNT_STORE_WRITE_FAILED",
        message = "Local account data could not be stored"
    )]
    LocalAccountStoreWriteFailed,
    #[api_status(
        http = 500,
        biz = 320715,
        code = "PARTNER_CLIENT_LOCAL_ACCOUNT_STORE_DELETE_FAILED",
        message = "Local account data could not be deleted"
    )]
    LocalAccountStoreDeleteFailed,
    #[api_status(
        http = 500,
        biz = 320716,
        code = "PARTNER_CLIENT_ACCOUNT_COMMAND_ENQUEUE_FAILED",
        message = "Account command could not be queued"
    )]
    AccountCommandEnqueueFailed,
    #[api_status(
        http = 500,
        biz = 320802,
        code = "PARTNER_CLIENT_COOKIE_ENCODING_FAILED",
        message = "Partner Client session cookie encoding failed"
    )]
    CookieEncodingFailed,
    #[api_status(
        http = 502,
        biz = 320901,
        code = "PARTNER_CLIENT_UPSTREAM_AGENT_UNAVAILABLE",
        message = "Upstream agent connection failed"
    )]
    UpstreamAgentUnavailable,
    #[api_status(
        http = 500,
        biz = 320903,
        code = "PARTNER_CLIENT_UPSTREAM_AGENT_AUTHENTICATION_INVALID",
        message = "Upstream agent authentication metadata is invalid"
    )]
    UpstreamAgentAuthenticationInvalid,
    #[api_status(
        http = 502,
        biz = 320904,
        code = "PARTNER_CLIENT_UPSTREAM_AGENT_STREAM_OPEN_FAILED",
        message = "Upstream agent stream could not be opened"
    )]
    UpstreamAgentStreamOpenFailed,
    #[api_status(
        http = 502,
        biz = 320905,
        code = "PARTNER_CLIENT_UPSTREAM_AGENT_STREAM_WRITE_FAILED",
        message = "Upstream agent stream write failed"
    )]
    UpstreamAgentStreamWriteFailed,
    #[api_status(
        http = 502,
        biz = 320906,
        code = "PARTNER_CLIENT_UPSTREAM_AGENT_STREAM_READ_FAILED",
        message = "Upstream agent stream read failed"
    )]
    UpstreamAgentStreamReadFailed,
    #[api_status(
        http = 502,
        biz = 320908,
        code = "PARTNER_CLIENT_UPSTREAM_TARGET_RESOLUTION_FAILED",
        message = "Upstream target name resolution failed"
    )]
    UpstreamTargetResolutionFailed,
    #[api_status(
        http = 502,
        biz = 320909,
        code = "PARTNER_CLIENT_UPSTREAM_TARGET_CONNECTION_FAILED",
        message = "Upstream target connection failed"
    )]
    UpstreamTargetConnectionFailed,
    #[api_status(
        http = 500,
        biz = 320910,
        code = "PARTNER_CLIENT_EGRESS_CLIENT_INITIALIZATION_FAILED",
        message = "Egress observation HTTP client initialization failed"
    )]
    EgressClientInitializationFailed,
    #[api_status(
        http = 502,
        biz = 320911,
        code = "PARTNER_CLIENT_UPSTREAM_PIPE_WRITE_FAILED",
        message = "Upstream pipe write failed"
    )]
    UpstreamPipeWriteFailed,
    #[api_status(
        http = 502,
        biz = 320912,
        code = "PARTNER_CLIENT_UPSTREAM_PIPE_READ_FAILED",
        message = "Upstream pipe read failed"
    )]
    UpstreamPipeReadFailed,
    #[api_status(
        http = 502,
        biz = 320913,
        code = "PARTNER_CLIENT_EGRESS_PRIMARY_REQUEST_FAILED",
        message = "Primary egress observation request failed"
    )]
    EgressPrimaryRequestFailed,
    #[api_status(
        http = 502,
        biz = 320914,
        code = "PARTNER_CLIENT_EGRESS_PRIMARY_STATUS_REJECTED",
        message = "Primary egress observation returned an unsuccessful HTTP status"
    )]
    EgressPrimaryStatusRejected,
    #[api_status(
        http = 502,
        biz = 320915,
        code = "PARTNER_CLIENT_EGRESS_PRIMARY_BODY_READ_FAILED",
        message = "Primary egress observation response body could not be read"
    )]
    EgressPrimaryBodyReadFailed,
    #[api_status(
        http = 502,
        biz = 320916,
        code = "PARTNER_CLIENT_EGRESS_PRIMARY_RESPONSE_JSON_INVALID",
        message = "Primary egress observation response is not valid JSON"
    )]
    EgressPrimaryResponseJsonInvalid,
    #[api_status(
        http = 502,
        biz = 320917,
        code = "PARTNER_CLIENT_EGRESS_PRIMARY_RESPONSE_REJECTED",
        message = "Primary egress observation service rejected the request"
    )]
    EgressPrimaryResponseRejected,
    #[api_status(
        http = 502,
        biz = 320918,
        code = "PARTNER_CLIENT_EGRESS_PRIMARY_OBSERVATION_INVALID",
        message = "Primary egress observation data is invalid"
    )]
    EgressPrimaryObservationInvalid,
    #[api_status(
        http = 502,
        biz = 320919,
        code = "PARTNER_CLIENT_EGRESS_FALLBACK_REQUEST_FAILED",
        message = "Fallback egress observation request failed"
    )]
    EgressFallbackRequestFailed,
    #[api_status(
        http = 502,
        biz = 320920,
        code = "PARTNER_CLIENT_EGRESS_FALLBACK_STATUS_REJECTED",
        message = "Fallback egress observation returned an unsuccessful HTTP status"
    )]
    EgressFallbackStatusRejected,
    #[api_status(
        http = 502,
        biz = 320921,
        code = "PARTNER_CLIENT_EGRESS_FALLBACK_BODY_READ_FAILED",
        message = "Fallback egress observation response body could not be read"
    )]
    EgressFallbackBodyReadFailed,
    #[api_status(
        http = 502,
        biz = 320922,
        code = "PARTNER_CLIENT_EGRESS_FALLBACK_RESPONSE_JSON_INVALID",
        message = "Fallback egress observation response is not valid JSON"
    )]
    EgressFallbackResponseJsonInvalid,
    #[api_status(
        http = 502,
        biz = 320923,
        code = "PARTNER_CLIENT_EGRESS_FALLBACK_OBSERVATION_INVALID",
        message = "Fallback egress observation data is invalid"
    )]
    EgressFallbackObservationInvalid,
    #[api_status(
        http = 500,
        biz = 320924,
        code = "PARTNER_CLIENT_EGRESS_CLOCK_READ_FAILED",
        message = "Egress observation system time could not be read"
    )]
    EgressClockReadFailed,
    #[api_status(
        http = 500,
        biz = 320925,
        code = "PARTNER_CLIENT_EGRESS_TIMESTAMP_OVERFLOW",
        message = "Egress observation timestamp exceeds the supported range"
    )]
    EgressTimestampOverflow,
    #[api_status(
        http = 500,
        biz = 321001,
        code = "PARTNER_CLIENT_PROXY_PROBE_CLIENT_INITIALIZATION_FAILED",
        message = "Proxy probe HTTP client initialization failed"
    )]
    ProxyProbeClientInitializationFailed,
    #[api_status(
        http = 404,
        biz = 321004,
        code = "PARTNER_CLIENT_PROXY_NOT_FOUND",
        message = "Proxy was not found"
    )]
    ProxyNotFound,
    #[api_status(
        http = 400,
        biz = 321005,
        code = "PARTNER_CLIENT_PROXY_BULK_UPDATE_SELECTION_REQUIRED",
        message = "Select proxies and at least one field to update"
    )]
    ProxyBulkUpdateSelectionRequired,
    #[api_status(
        http = 400,
        biz = 321006,
        code = "PARTNER_CLIENT_PROXY_EXPIRY_WARNING_INVALID",
        message = "Proxy expiry warning days are invalid"
    )]
    ProxyExpiryWarningInvalid,
    #[api_status(
        http = 409,
        biz = 321007,
        code = "PARTNER_CLIENT_PROXY_BOUND_ACCOUNT_CONFLICT",
        message = "Proxy is still bound to one or more accounts"
    )]
    ProxyBoundAccountConflict,
    #[api_status(
        http = 400,
        biz = 321008,
        code = "PARTNER_CLIENT_PROXY_FALLBACK_REQUIRED",
        message = "Fallback proxy is required"
    )]
    ProxyFallbackRequired,
    #[api_status(
        http = 400,
        biz = 321009,
        code = "PARTNER_CLIENT_PROXY_FALLBACK_SELF_REFERENCE",
        message = "Proxy cannot use itself as fallback"
    )]
    ProxyFallbackSelfReference,
    #[api_status(
        http = 400,
        biz = 321010,
        code = "PARTNER_CLIENT_PROXY_FALLBACK_EXPIRY_REQUIRED",
        message = "Proxy expiry is required when fallback is configured"
    )]
    ProxyFallbackExpiryRequired,
    #[api_status(
        http = 400,
        biz = 321011,
        code = "PARTNER_CLIENT_PROXY_IMPORT_VERSION_UNSUPPORTED",
        message = "Proxy import file version is unsupported"
    )]
    ProxyImportVersionUnsupported,
    #[api_status(
        http = 400,
        biz = 321012,
        code = "PARTNER_CLIENT_PROXY_IMPORT_IDENTITY_INVALID",
        message = "Proxy import contains empty or duplicate identifiers"
    )]
    ProxyImportIdentityInvalid,
    #[api_status(
        http = 400,
        biz = 321013,
        code = "PARTNER_CLIENT_PROXY_FALLBACK_NOT_FOUND",
        message = "Proxy import references a fallback proxy that does not exist"
    )]
    ProxyFallbackNotFound,
    #[api_status(
        http = 400,
        biz = 321014,
        code = "PARTNER_CLIENT_PROXY_FALLBACK_DISABLED",
        message = "Fallback proxy must be enabled"
    )]
    ProxyFallbackDisabled,
    #[api_status(
        http = 400,
        biz = 321015,
        code = "PARTNER_CLIENT_PROXY_FALLBACK_CYCLE",
        message = "Proxy fallback configuration contains a cycle"
    )]
    ProxyFallbackCycle,
    #[api_status(
        http = 400,
        biz = 321016,
        code = "PARTNER_CLIENT_LOCAL_ACCOUNT_KEY_REQUIRED",
        message = "Local account key is required"
    )]
    LocalAccountKeyRequired,
    #[api_status(
        http = 400,
        biz = 321017,
        code = "PARTNER_CLIENT_CREDENTIAL_TOKEN_MISSING",
        message = "Credential token is required"
    )]
    CredentialTokenMissing,
    #[api_status(
        http = 404,
        biz = 321018,
        code = "PARTNER_CLIENT_LOCAL_ACCOUNT_NOT_FOUND",
        message = "Local account was not found"
    )]
    LocalAccountNotFound,
    #[api_status(
        http = 400,
        biz = 321019,
        code = "PARTNER_CLIENT_ACCOUNT_DISPLAY_NAME_TOO_LONG",
        message = "Account display name exceeds the maximum length"
    )]
    AccountDisplayNameTooLong,
    #[api_status(
        http = 500,
        biz = 321021,
        code = "PARTNER_CLIENT_PROXY_STORE_READ_FAILED",
        message = "Proxy configuration could not be read"
    )]
    ProxyStoreReadFailed,
    #[api_status(
        http = 500,
        biz = 321022,
        code = "PARTNER_CLIENT_PROXY_STORE_LIST_FAILED",
        message = "Proxy list could not be read"
    )]
    ProxyStoreListFailed,
    #[api_status(
        http = 500,
        biz = 321023,
        code = "PARTNER_CLIENT_PROXY_STORE_WRITE_FAILED",
        message = "Proxy configuration could not be stored"
    )]
    ProxyStoreWriteFailed,
    #[api_status(
        http = 500,
        biz = 321024,
        code = "PARTNER_CLIENT_PROXY_STORE_DELETE_FAILED",
        message = "Proxy configuration could not be deleted"
    )]
    ProxyStoreDeleteFailed,
    #[api_status(
        http = 500,
        biz = 321025,
        code = "PARTNER_CLIENT_PROXY_STORE_STATUS_WRITE_FAILED",
        message = "Proxy status could not be updated"
    )]
    ProxyStoreStatusWriteFailed,
    #[api_status(
        http = 500,
        biz = 321026,
        code = "PARTNER_CLIENT_PROXY_PROBE_RESULT_STORE_FAILED",
        message = "Proxy probe result could not be stored"
    )]
    ProxyProbeResultStoreFailed,
    #[api_status(
        http = 500,
        biz = 321027,
        code = "PARTNER_CLIENT_PROXY_QUALITY_RESULT_STORE_FAILED",
        message = "Proxy quality result could not be stored"
    )]
    ProxyQualityResultStoreFailed,
    #[api_status(
        http = 500,
        biz = 321028,
        code = "PARTNER_CLIENT_PROXY_ACCOUNT_LIST_FAILED",
        message = "Proxy account bindings could not be read"
    )]
    ProxyAccountListFailed,
    #[api_status(
        http = 500,
        biz = 321029,
        code = "PARTNER_CLIENT_PROXY_ACCOUNT_BINDING_FAILED",
        message = "Proxy account binding could not be updated"
    )]
    ProxyAccountBindingFailed,
    #[api_status(
        http = 400,
        biz = 321030,
        code = "PARTNER_CLIENT_ACCOUNT_CONNECTION_TEST_MODEL_REQUIRED",
        message = "Select a model before testing the account connection"
    )]
    AccountConnectionTestModelRequired,
    #[api_status(
        http = 400,
        biz = 321031,
        code = "PARTNER_CLIENT_ACCOUNT_CONNECTION_TEST_MODE_REQUIRED",
        message = "Select a request mode before testing the account connection"
    )]
    AccountConnectionTestModeRequired,
    #[api_status(
        http = 400,
        biz = 321032,
        code = "PARTNER_CLIENT_ACCOUNT_BATCH_SELECTION_REQUIRED",
        message = "Select at least one account for the batch operation"
    )]
    AccountBatchSelectionRequired,
    #[api_status(
        http = 400,
        biz = 321033,
        code = "PARTNER_CLIENT_ACCOUNT_BATCH_UPDATE_FIELD_REQUIRED",
        message = "Select at least one account field to update"
    )]
    AccountBatchUpdateFieldRequired,
    #[api_status(
        http = 400,
        biz = 321034,
        code = "PARTNER_CLIENT_ACCOUNT_ERROR_CODE_FILTER_INVALID",
        message = "Account error code filter is invalid"
    )]
    AccountErrorCodeFilterInvalid,
    #[api_status(
        http = 502,
        biz = 321035,
        code = "PARTNER_CLIENT_RELAY_REMOTE_ERROR_IDENTITY_INVALID",
        message = "Relay error response contains an invalid structured identity"
    )]
    RelayRemoteErrorIdentityInvalid,
    #[api_status(
        http = 400,
        biz = 321036,
        code = "PARTNER_CLIENT_OAUTH_CALLBACK_PERCENT_ENCODING_INCOMPLETE",
        message = "OAuth callback contains incomplete percent encoding"
    )]
    OAuthCallbackPercentEncodingIncomplete,
    #[api_status(
        http = 400,
        biz = 321037,
        code = "PARTNER_CLIENT_OAUTH_CALLBACK_PERCENT_ENCODING_INVALID",
        message = "OAuth callback contains invalid percent encoding"
    )]
    OAuthCallbackPercentEncodingInvalid,
    #[api_status(
        http = 400,
        biz = 321038,
        code = "PARTNER_CLIENT_OAUTH_CALLBACK_DECODED_UTF8_INVALID",
        message = "OAuth callback contains invalid UTF-8"
    )]
    OAuthCallbackDecodedUtf8Invalid,
    #[api_status(
        http = 500,
        biz = 321039,
        code = "PARTNER_CLIENT_AUTHENTICATION_TASK_JOIN_FAILED",
        message = "Partner authentication task could not be joined"
    )]
    PartnerAuthenticationTaskJoinFailed,
    #[api_status(
        http = 500,
        biz = 321040,
        code = "PARTNER_CLIENT_WEB_TASK_JOIN_FAILED",
        message = "Partner Web task could not be joined"
    )]
    PartnerWebTaskJoinFailed,
    #[api_status(
        http = 500,
        biz = 321041,
        code = "PARTNER_CLIENT_E2EE_SESSION_REQUEST_SERIALIZATION_FAILED",
        message = "Partner E2EE session request could not be serialized"
    )]
    PartnerE2eeSessionRequestSerializationFailed,
    #[api_status(
        http = 500,
        biz = 321042,
        code = "PARTNER_CLIENT_E2EE_SESSION_RESOLVE_REQUEST_SERIALIZATION_FAILED",
        message = "Partner E2EE session resolve request could not be serialized"
    )]
    PartnerE2eeSessionResolveRequestSerializationFailed,
    #[api_status(
        http = 500,
        biz = 321043,
        code = "PARTNER_CLIENT_CREDENTIAL_PREPARATION_REQUEST_SERIALIZATION_FAILED",
        message = "Credential preparation request could not be serialized"
    )]
    CredentialPreparationRequestSerializationFailed,
    #[api_status(
        http = 500,
        biz = 321044,
        code = "PARTNER_CLIENT_RELAY_ACCOUNT_REQUEST_SERIALIZATION_FAILED",
        message = "Relay account request could not be serialized"
    )]
    RelayAccountRequestSerializationFailed,
    #[api_status(
        http = 502,
        biz = 321045,
        code = "PARTNER_CLIENT_UPSTREAM_AGENT_CONNECT_BEFORE_READY",
        message = "Upstream agent connect request arrived before the ready frame"
    )]
    UpstreamAgentConnectBeforeReady,
    #[api_status(
        http = 500,
        biz = 321051,
        code = "PARTNER_CLIENT_OPENAI_OAUTH_EXCHANGE_CLIENT_INITIALIZATION_FAILED",
        message = "OpenAI OAuth token exchange client initialization failed"
    )]
    OpenAiOAuthExchangeClientInitializationFailed,
    #[api_status(
        http = 502,
        biz = 321052,
        code = "PARTNER_CLIENT_OPENAI_OAUTH_EXCHANGE_REQUEST_FAILED",
        message = "OpenAI OAuth token exchange request failed"
    )]
    OpenAiOAuthExchangeRequestFailed,
    #[api_status(
        http = 502,
        biz = 321053,
        code = "PARTNER_CLIENT_OPENAI_OAUTH_EXCHANGE_RESPONSE_READ_FAILED",
        message = "OpenAI OAuth token exchange response could not be read"
    )]
    OpenAiOAuthExchangeResponseReadFailed,
    #[api_status(
        http = 502,
        biz = 321054,
        code = "PARTNER_CLIENT_OPENAI_OAUTH_EXCHANGE_REJECTED",
        message = "OpenAI OAuth token exchange was rejected"
    )]
    OpenAiOAuthExchangeRejected,
    #[api_status(
        http = 502,
        biz = 321055,
        code = "PARTNER_CLIENT_OPENAI_OAUTH_EXCHANGE_RESPONSE_INVALID",
        message = "OpenAI OAuth token exchange response is invalid"
    )]
    OpenAiOAuthExchangeResponseInvalid,
    #[api_status(
        http = 500,
        biz = 321068,
        code = "PARTNER_CLIENT_CLAUDE_OAUTH_EXCHANGE_CLIENT_INITIALIZATION_FAILED",
        message = "Claude OAuth token exchange client initialization failed"
    )]
    ClaudeOAuthExchangeClientInitializationFailed,
    #[api_status(
        http = 500,
        biz = 321069,
        code = "PARTNER_CLIENT_CLAUDE_OAUTH_EXCHANGE_REQUEST_SERIALIZATION_FAILED",
        message = "Claude OAuth token exchange request could not be serialized"
    )]
    ClaudeOAuthExchangeRequestSerializationFailed,
    #[api_status(
        http = 502,
        biz = 321070,
        code = "PARTNER_CLIENT_CLAUDE_OAUTH_EXCHANGE_REQUEST_FAILED",
        message = "Claude OAuth token exchange request failed"
    )]
    ClaudeOAuthExchangeRequestFailed,
    #[api_status(
        http = 502,
        biz = 321071,
        code = "PARTNER_CLIENT_CLAUDE_OAUTH_EXCHANGE_RESPONSE_READ_FAILED",
        message = "Claude OAuth token exchange response could not be read"
    )]
    ClaudeOAuthExchangeResponseReadFailed,
    #[api_status(
        http = 502,
        biz = 321072,
        code = "PARTNER_CLIENT_CLAUDE_OAUTH_EXCHANGE_REJECTED",
        message = "Claude OAuth token exchange was rejected"
    )]
    ClaudeOAuthExchangeRejected,
    #[api_status(
        http = 502,
        biz = 321073,
        code = "PARTNER_CLIENT_CLAUDE_OAUTH_EXCHANGE_RESPONSE_INVALID",
        message = "Claude OAuth token exchange response is invalid"
    )]
    ClaudeOAuthExchangeResponseInvalid,
    #[api_status(
        http = 400,
        biz = 321074,
        code = "PARTNER_CLIENT_CREDENTIAL_AUTH_MODE_REQUIRED",
        message = "Credential auth mode is required"
    )]
    CredentialAuthModeRequired,
    #[api_status(
        http = 400,
        biz = 321075,
        code = "PARTNER_CLIENT_CREDENTIAL_AUTH_MODE_UNSUPPORTED",
        message = "Credential auth mode is unsupported"
    )]
    CredentialAuthModeUnsupported,
    #[api_status(
        http = 400,
        biz = 321076,
        code = "PARTNER_CLIENT_CREDENTIAL_CHANNEL_CODE_REQUIRED",
        message = "Credential channel code is required"
    )]
    CredentialChannelCodeRequired,
    #[api_status(
        http = 400,
        biz = 321077,
        code = "PARTNER_CLIENT_PROXY_IMPORT_PROTOCOL_UNSUPPORTED",
        message = "Proxy import protocol is unsupported"
    )]
    ProxyImportProtocolUnsupported,
    #[api_status(
        http = 400,
        biz = 321078,
        code = "PARTNER_CLIENT_PROXY_IMPORT_HOST_MISSING",
        message = "Proxy import host is required"
    )]
    ProxyImportHostMissing,
    #[api_status(
        http = 400,
        biz = 321079,
        code = "PARTNER_CLIENT_PROXY_IMPORT_HOST_INVALID",
        message = "Proxy import host is invalid"
    )]
    ProxyImportHostInvalid,
    #[api_status(
        http = 400,
        biz = 321080,
        code = "PARTNER_CLIENT_PROXY_IMPORT_PORT_MISSING",
        message = "Proxy import port is required"
    )]
    ProxyImportPortMissing,
    #[api_status(
        http = 500,
        biz = 321081,
        code = "PARTNER_CLIENT_ACCOUNT_COMMAND_STORE_INITIALIZATION_FAILED",
        message = "Account command storage could not be initialized"
    )]
    AccountCommandStoreInitializationFailed,
    #[api_status(
        http = 500,
        biz = 321082,
        code = "PARTNER_CLIENT_ACCOUNT_COMMAND_ACTIONABLE_LIST_FAILED",
        message = "Actionable account commands could not be read"
    )]
    AccountCommandActionableListFailed,
    #[api_status(
        http = 500,
        biz = 321083,
        code = "PARTNER_CLIENT_ACCOUNT_COMMAND_RECONCILIATION_ENQUEUE_FAILED",
        message = "Reconciliation account command could not be queued"
    )]
    AccountCommandReconciliationEnqueueFailed,
    #[api_status(
        http = 502,
        biz = 321085,
        code = "PARTNER_CLIENT_RELAY_AUTHENTICATED_USER_ID_MISSING",
        message = "Relay authentication response did not include a user identity"
    )]
    RelayAuthenticatedUserIdMissing,
    #[api_status(
        http = 502,
        biz = 321086,
        code = "PARTNER_CLIENT_CREDENTIAL_PREPARATION_PROVISION_ID_MISSING",
        message = "Credential preparation response did not include a provision id"
    )]
    CredentialPreparationProvisionIdMissing,
    #[api_status(
        http = 502,
        biz = 321087,
        code = "PARTNER_CLIENT_CREDENTIAL_PREPARATION_REGISTRATION_ID_MISSING",
        message = "Credential preparation response did not include a credential registration id"
    )]
    CredentialPreparationRegistrationIdMissing,
    #[api_status(
        http = 502,
        biz = 321088,
        code = "PARTNER_CLIENT_CREDENTIAL_PREPARATION_BINDING_ID_MISSING",
        message = "Credential preparation response did not include a binding id"
    )]
    CredentialPreparationBindingIdMissing,
    #[api_status(
        http = 502,
        biz = 321090,
        code = "PARTNER_CLIENT_CREDENTIAL_PREPARATION_WORKER_GENERATION_INVALID",
        message = "Credential preparation response contains an invalid Attested Worker generation"
    )]
    CredentialPreparationWorkerGenerationInvalid,
    #[api_status(
        http = 409,
        biz = 321091,
        code = "PARTNER_CLIENT_CREDENTIAL_PREPARATION_REVISION_MISMATCH",
        message = "Credential preparation response does not match the current account revision"
    )]
    CredentialPreparationRevisionMismatch,
    #[api_status(
        http = 502,
        biz = 321092,
        code = "PARTNER_CLIENT_CREDENTIAL_UPLOAD_RESPONSE_JSON_INVALID",
        message = "Credential upload response is not valid JSON"
    )]
    CredentialUploadResponseJsonInvalid,
    #[api_status(
        http = 502,
        biz = 321093,
        code = "PARTNER_CLIENT_CREDENTIAL_UPLOAD_PROVISION_ID_MISSING",
        message = "Credential upload response did not include a provision id"
    )]
    CredentialUploadProvisionIdMissing,
    #[api_status(
        http = 502,
        biz = 321094,
        code = "PARTNER_CLIENT_CREDENTIAL_UPLOAD_PROVISION_ID_MISMATCH",
        message = "Credential upload response does not match the prepared provision"
    )]
    CredentialUploadProvisionIdMismatch,
    #[api_status(
        http = 500,
        biz = 321095,
        code = "PARTNER_CLIENT_CREDENTIAL_LIFECYCLE_PROVIDER_CODE_MISSING",
        message = "Account lifecycle data does not include an LLM provider code"
    )]
    CredentialLifecycleProviderCodeMissing,
    #[api_status(
        http = 500,
        biz = 321096,
        code = "PARTNER_CLIENT_ACCOUNT_COMMAND_RESPONSE_SERIALIZATION_FAILED",
        message = "Account command response could not be serialized"
    )]
    AccountCommandResponseSerializationFailed,
    #[api_status(
        http = 500,
        biz = 321097,
        code = "PARTNER_CLIENT_TEE_SESSION_CACHE_READ_FAILED",
        message = "TEE session cache could not be read"
    )]
    TeeSessionCacheReadFailed,
    #[api_status(
        http = 500,
        biz = 321098,
        code = "PARTNER_CLIENT_TEE_SESSION_CACHE_WRITE_FAILED",
        message = "TEE session cache could not be updated"
    )]
    TeeSessionCacheWriteFailed,
    #[api_status(
        http = 500,
        biz = 321099,
        code = "PARTNER_CLIENT_RELAY_HTTP_CLIENT_INITIALIZATION_FAILED",
        message = "Relay HTTP client initialization failed"
    )]
    RelayHttpClientInitializationFailed,
    #[api_status(
        http = 504,
        biz = 321100,
        code = "PARTNER_CLIENT_RELAY_HTTP_REQUEST_TIMED_OUT",
        message = "Relay HTTP request timed out"
    )]
    RelayHttpRequestTimedOut,
    #[api_status(
        http = 503,
        biz = 321101,
        code = "PARTNER_CLIENT_RELAY_HTTP_REQUEST_FAILED",
        message = "Relay HTTP request failed"
    )]
    RelayHttpRequestFailed,
    #[api_status(
        http = 504,
        biz = 321102,
        code = "PARTNER_CLIENT_RELAY_HTTP_RESPONSE_BODY_READ_TIMED_OUT",
        message = "Relay HTTP response body read timed out"
    )]
    RelayHttpResponseBodyReadTimedOut,
    #[api_status(
        http = 502,
        biz = 321103,
        code = "PARTNER_CLIENT_RELAY_HTTP_RESPONSE_BODY_READ_FAILED",
        message = "Relay HTTP response body could not be read"
    )]
    RelayHttpResponseBodyReadFailed,
    #[api_status(
        http = 502,
        biz = 321104,
        code = "PARTNER_CLIENT_RELAY_HTTP_RESPONSE_STREAM_READ_FAILED",
        message = "Relay HTTP response stream could not be read"
    )]
    RelayHttpResponseStreamReadFailed,
    #[api_status(
        http = 502,
        biz = 321105,
        code = "PARTNER_CLIENT_RELAY_RESPONSE_JSON_INVALID",
        message = "Relay response is not valid JSON"
    )]
    RelayResponseJsonInvalid,
    #[api_status(
        http = 502,
        biz = 321106,
        code = "PARTNER_CLIENT_RELAY_RESPONSE_PAYLOAD_INVALID",
        message = "Relay response payload is invalid"
    )]
    RelayResponsePayloadInvalid,
    #[api_status(
        http = 502,
        biz = 321107,
        code = "PARTNER_CLIENT_RELAY_RESPONSE_ENVELOPE_INVALID",
        message = "Relay response envelope is invalid"
    )]
    RelayResponseEnvelopeInvalid,
    #[api_status(
        http = 502,
        biz = 321108,
        code = "PARTNER_CLIENT_RELAY_RESPONSE_DATA_MISSING",
        message = "Relay response envelope did not include data"
    )]
    RelayResponseDataMissing,
    #[api_status(
        http = 500,
        biz = 321109,
        code = "PARTNER_CLIENT_RELAY_RESPONSE_DATA_SERIALIZATION_FAILED",
        message = "Relay response data could not be serialized"
    )]
    RelayResponseDataSerializationFailed,
    #[api_status(
        http = 500,
        biz = 321110,
        code = "PARTNER_CLIENT_RELAY_URL_INVALID",
        message = "Relay URL is invalid"
    )]
    RelayUrlInvalid,
    #[api_status(
        http = 500,
        biz = 321111,
        code = "PARTNER_CLIENT_RELAY_URL_SCHEME_UNSUPPORTED",
        message = "Relay URL scheme is unsupported"
    )]
    RelayUrlSchemeUnsupported,
    #[api_status(
        http = 500,
        biz = 321112,
        code = "PARTNER_CLIENT_RELAY_URL_HOST_MISSING",
        message = "Relay URL host is missing"
    )]
    RelayUrlHostMissing,
    #[api_status(
        http = 500,
        biz = 321113,
        code = "PARTNER_CLIENT_RELAY_URL_PORT_MISSING",
        message = "Relay URL port is missing"
    )]
    RelayUrlPortMissing,
    #[api_status(
        http = 502,
        biz = 321114,
        code = "PARTNER_CLIENT_RELAY_RESPONSE_HEADER_MISSING",
        message = "Relay HTTP response header is missing"
    )]
    RelayResponseHeaderMissing,
    #[api_status(
        http = 502,
        biz = 321115,
        code = "PARTNER_CLIENT_RELAY_RESPONSE_STATUS_MISSING",
        message = "Relay HTTP response status is missing"
    )]
    RelayResponseStatusMissing,
    #[api_status(
        http = 502,
        biz = 321116,
        code = "PARTNER_CLIENT_RELAY_RESPONSE_STATUS_INVALID",
        message = "Relay HTTP response status is invalid"
    )]
    RelayResponseStatusInvalid,
    #[api_status(
        http = 502,
        biz = 321117,
        code = "PARTNER_CLIENT_RELAY_CHUNK_SIZE_LINE_MISSING",
        message = "Relay chunked response size line is missing"
    )]
    RelayChunkSizeLineMissing,
    #[api_status(
        http = 502,
        biz = 321118,
        code = "PARTNER_CLIENT_RELAY_CHUNK_SIZE_INVALID",
        message = "Relay chunked response size is invalid"
    )]
    RelayChunkSizeInvalid,
    #[api_status(
        http = 502,
        biz = 321119,
        code = "PARTNER_CLIENT_RELAY_CHUNK_BODY_TRUNCATED",
        message = "Relay chunked response body is truncated"
    )]
    RelayChunkBodyTruncated,
    #[api_status(
        http = 400,
        biz = 321120,
        code = "PARTNER_CLIENT_CODEX_CREDENTIAL_IMPORT_CONTENT_MISSING",
        message = "Codex credential import content is required"
    )]
    CodexCredentialImportContentMissing,
    #[api_status(
        http = 400,
        biz = 321121,
        code = "PARTNER_CLIENT_CODEX_CREDENTIAL_IMPORT_JSON_INVALID",
        message = "Codex auth.json is invalid"
    )]
    CodexCredentialImportJsonInvalid,
    #[api_status(
        http = 400,
        biz = 321122,
        code = "PARTNER_CLIENT_CODEX_CREDENTIAL_IMPORT_ACCESS_TOKEN_MISSING",
        message = "Codex access token is missing"
    )]
    CodexCredentialImportAccessTokenMissing,
    #[api_status(
        http = 400,
        biz = 321123,
        code = "PARTNER_CLIENT_CODEX_CREDENTIAL_IMPORT_ACCESS_TOKEN_INVALID",
        message = "Codex access token is invalid"
    )]
    CodexCredentialImportAccessTokenInvalid,
    #[api_status(
        http = 400,
        biz = 321124,
        code = "PARTNER_CLIENT_CODEX_CREDENTIAL_IMPORT_ACCOUNT_ID_MISSING",
        message = "Codex account identity is missing"
    )]
    CodexCredentialImportAccountIdMissing,
    #[api_status(
        http = 400,
        biz = 321125,
        code = "PARTNER_CLIENT_CODEX_CREDENTIAL_IMPORT_ACCOUNT_ID_MISMATCH",
        message = "Codex account identity does not match the token"
    )]
    CodexCredentialImportAccountIdMismatch,
    #[api_status(
        http = 500,
        biz = 321126,
        code = "PARTNER_CLIENT_CODEX_PAT_CLIENT_INITIALIZATION_FAILED",
        message = "Codex PAT validation client initialization failed"
    )]
    CodexPatClientInitializationFailed,
    #[api_status(
        http = 502,
        biz = 321127,
        code = "PARTNER_CLIENT_CODEX_PAT_VALIDATION_REQUEST_FAILED",
        message = "Codex PAT validation request failed"
    )]
    CodexPatValidationRequestFailed,
    #[api_status(
        http = 400,
        biz = 321128,
        code = "PARTNER_CLIENT_CODEX_PAT_INVALID",
        message = "Codex PAT is invalid or expired"
    )]
    CodexPatInvalid,
    #[api_status(
        http = 502,
        biz = 321129,
        code = "PARTNER_CLIENT_CODEX_PAT_VALIDATION_REJECTED",
        message = "Codex PAT validation was rejected"
    )]
    CodexPatValidationRejected,
    #[api_status(
        http = 502,
        biz = 321130,
        code = "PARTNER_CLIENT_CODEX_PAT_VALIDATION_RESPONSE_INVALID",
        message = "Codex PAT validation response is invalid"
    )]
    CodexPatValidationResponseInvalid,
    #[api_status(
        http = 500,
        biz = 321131,
        code = "PARTNER_CLIENT_CREDENTIAL_SYNC_KEY_STORE_FAILED",
        message = "Credential sync key could not be stored"
    )]
    CredentialSyncKeyStoreFailed,
    #[api_status(
        http = 502,
        biz = 321132,
        code = "PARTNER_CLIENT_CREDENTIAL_REFRESH_RESULT_FETCH_FAILED",
        message = "Credential refresh results could not be fetched"
    )]
    CredentialRefreshResultFetchFailed,
    #[api_status(
        http = 502,
        biz = 321133,
        code = "PARTNER_CLIENT_CREDENTIAL_REFRESH_RESULT_INVALID",
        message = "Credential refresh result is invalid"
    )]
    CredentialRefreshResultInvalid,
    #[api_status(
        http = 500,
        biz = 321134,
        code = "PARTNER_CLIENT_CREDENTIAL_REFRESH_RESULT_DECRYPTION_FAILED",
        message = "Credential refresh result could not be decrypted"
    )]
    CredentialRefreshResultDecryptionFailed,
    #[api_status(
        http = 500,
        biz = 321135,
        code = "PARTNER_CLIENT_CREDENTIAL_REFRESH_RESULT_COMMIT_FAILED",
        message = "Credential refresh result could not be committed"
    )]
    CredentialRefreshResultCommitFailed,
    #[api_status(
        http = 502,
        biz = 321136,
        code = "PARTNER_CLIENT_CREDENTIAL_REFRESH_RESULT_ACK_FAILED",
        message = "Credential refresh result acknowledgement failed"
    )]
    CredentialRefreshResultAckFailed,
    #[api_status(
        http = 409,
        biz = 321138,
        code = "PARTNER_CLIENT_ACCOUNT_DELETION_REVISION_STALE",
        message = "The deletion command targets a stale credential revision"
    )]
    AccountDeletionRevisionStale,
    #[api_status(
        http = 500,
        biz = 321139,
        code = "PARTNER_CLIENT_ACCOUNT_DELETION_STORE_FAILED",
        message = "The local credential deletion could not be committed"
    )]
    AccountDeletionStoreFailed,
    #[api_status(
        http = 502,
        biz = 321140,
        code = "PARTNER_CLIENT_UPDATE_CHECK_FAILED",
        message = "Client update check failed"
    )]
    UpdateCheckFailed,
    #[api_status(
        http = 409,
        biz = 321141,
        code = "PARTNER_CLIENT_UPDATE_INSTALL_FAILED",
        message = "Client update could not be installed"
    )]
    UpdateInstallFailed,
    #[api_status(
        http = 403,
        biz = 321160,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_FORBIDDEN",
        message = "Local login sync is available only in the desktop window"
    )]
    LocalLoginForbidden,
    #[api_status(
        http = 503,
        biz = 321184,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_MONITOR_UNAVAILABLE",
        message = "Local login sync is waiting for the desktop monitor"
    )]
    LocalLoginMonitorUnavailable,
    #[api_status(
        http = 409,
        biz = 321161,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_READ_FAILED",
        message = "The official login could not be read"
    )]
    LocalLoginReadFailed,
    #[api_status(
        http = 409,
        biz = 321162,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_CHANGED",
        message = "The local login changed; review the account again"
    )]
    LocalLoginChanged,
    #[api_status(
        http = 409,
        biz = 321163,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_EXPIRED",
        message = "Waiting for the official client to update its login"
    )]
    LocalLoginExpired,
    #[api_status(
        http = 409,
        biz = 321164,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_ALREADY_MANAGED",
        message = "This account already uses Worker-managed credentials"
    )]
    LocalLoginAlreadyManaged,
    #[api_status(
        http = 409,
        biz = 321165,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_PURPOSE_UNSUPPORTED",
        message = "Local login sync supports standard supplier accounts"
    )]
    LocalLoginPurposeUnsupported,
    #[api_status(
        http = 409,
        biz = 321170,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_MISSING",
        message = "No official local login was found"
    )]
    LocalLoginMissing,
    #[api_status(
        http = 409,
        biz = 321171,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_API_KEY",
        message = "The official client uses an API key instead of a subscription login"
    )]
    LocalLoginApiKey,
    #[api_status(
        http = 409,
        biz = 321172,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_TOKEN_MISSING",
        message = "The local login has no access token"
    )]
    LocalLoginTokenMissing,
    #[api_status(
        http = 409,
        biz = 321173,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_NON_OFFICIAL_PROVIDER",
        message = "The local client is configured for a non-official provider"
    )]
    LocalLoginNonOfficialProvider,
    #[api_status(
        http = 409,
        biz = 321174,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_UNAVAILABLE",
        message = "The local credential store is unavailable"
    )]
    LocalLoginUnavailable,
    #[api_status(
        http = 409,
        biz = 321175,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_AUTHORIZATION_REQUIRED",
        message = "Background local login sync requires credential-store authorization"
    )]
    LocalLoginAuthorizationRequired,
    #[api_status(
        http = 409,
        biz = 321176,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_UNSUPPORTED",
        message = "The local login format or storage is unsupported"
    )]
    LocalLoginUnsupported,
    #[api_status(
        http = 409,
        biz = 321177,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_INVALID",
        message = "The local login data is invalid"
    )]
    LocalLoginInvalid,
    #[api_status(
        http = 409,
        biz = 321178,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_FINGERPRINT_UNAVAILABLE",
        message = "The official client installation identity is unavailable"
    )]
    LocalLoginFingerprintUnavailable,
    #[api_status(
        http = 409,
        biz = 321179,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_CLI_UNAVAILABLE",
        message = "Install the official client CLI to renew the local login"
    )]
    LocalLoginCliUnavailable,
    #[api_status(
        http = 409,
        biz = 321180,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_RENEWAL_FAILED",
        message = "The official client could not renew the local login"
    )]
    LocalLoginRenewalFailed,
    #[api_status(
        http = 409,
        biz = 321181,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_RENEWAL_UNCHANGED",
        message = "The official client has not updated the local login expiry"
    )]
    LocalLoginRenewalUnchanged,
    #[api_status(
        http = 409,
        biz = 321182,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_RENEWAL_INACTIVE",
        message = "Enable local login sync before requesting renewal"
    )]
    LocalLoginRenewalInactive,
    #[api_status(
        http = 409,
        biz = 321183,
        code = "PARTNER_CLIENT_LOCAL_LOGIN_CLI_SIGN_IN_REQUIRED",
        message = "The official client requires sign-in before renewal"
    )]
    LocalLoginCliSignInRequired,
    #[api_status(
        http = 409,
        biz = 321166,
        code = "PARTNER_CLIENT_CREDENTIAL_TAKEOVER_IDENTITY_MISMATCH",
        message = "Reauthorize the same upstream account and account purpose to transfer custody"
    )]
    CredentialTakeoverIdentityMismatch,
    #[api_status(
        http = 426,
        biz = 321142,
        code = "PARTNER_CLIENT_UPDATE_REQUIRED",
        message = "A required client update must be installed before continuing"
    )]
    UpdateRequired,
    #[api_status(
        http = 503,
        biz = 321143,
        code = "PARTNER_CLIENT_UPDATE_POLICY_PENDING",
        message = "Client update policy has not been verified yet. Retry shortly"
    )]
    UpdatePolicyPending,
    #[api_status(
        http = 400,
        biz = 321144,
        code = "PARTNER_CLIENT_UPLOAD_TARGET_INVALID",
        message = "The selected upload Worker is invalid"
    )]
    UploadTargetInvalid,
    #[api_status(
        http = 400,
        biz = 321145,
        code = "PARTNER_CLIENT_ACCOUNT_PURPOSE_INVALID",
        message = "Choose a standard or moderation account role"
    )]
    AccountPurposeInvalid,
    #[api_status(
        http = 403,
        biz = 321146,
        code = "PARTNER_CLIENT_ACCOUNT_PURPOSE_FORBIDDEN",
        message = "This Partner API key cannot change moderation account roles"
    )]
    AccountPurposeForbidden,
    #[api_status(
        http = 400,
        biz = 321147,
        code = "PARTNER_CLIENT_ACCOUNT_PURPOSE_BATCH_MIXED",
        message = "Standard and moderation accounts cannot be uploaded in the same batch"
    )]
    AccountPurposeBatchMixed,
    #[api_status(
        http = 400,
        biz = 321148,
        code = "PARTNER_CLIENT_MODERATION_UPLOAD_TARGET_REQUIRED",
        message = "Choose a Worker for moderation account upload"
    )]
    ModerationUploadTargetRequired,
    #[api_status(
        http = 400,
        biz = 321149,
        code = "PARTNER_CLIENT_STANDARD_UPLOAD_TARGET_FORBIDDEN",
        message = "Standard account upload cannot target a moderation Worker"
    )]
    StandardUploadTargetForbidden,
    #[api_status(
        http = 403,
        biz = 321150,
        code = "PARTNER_CLIENT_CUSTOM_WORKER_UPLOAD_FORBIDDEN",
        message = "This Partner API key cannot select a custom upload Worker"
    )]
    CustomWorkerUploadForbidden,
    #[api_status(
        http = 404,
        biz = 321151,
        code = "PARTNER_CLIENT_REMOTE_ACCOUNT_NOT_FOUND",
        message = "Relay account was not found in the authoritative inventory"
    )]
    RemoteAccountNotFound,
    #[api_status(
        http = 409,
        biz = 321152,
        code = "PARTNER_CLIENT_ACCOUNT_ROUTING_DEPLOYMENT_PENDING",
        message = "Account settings are waiting for the current credential deployment"
    )]
    AccountRoutingDeploymentPending,
    #[api_status(
        http = 409,
        biz = 321153,
        code = "PARTNER_CLIENT_ACCOUNT_SETTINGS_UNAVAILABLE",
        message = "Account settings cannot be changed in the current lifecycle state"
    )]
    AccountSettingsUnavailable,
    #[api_status(
        http = 409,
        biz = 321154,
        code = "PARTNER_CLIENT_ACCOUNT_PROXY_CONFIGURATION_UNAVAILABLE",
        message = "Account proxy cannot be changed in the current lifecycle state"
    )]
    AccountProxyConfigurationUnavailable,
    #[api_status(
        http = 409,
        biz = 321155,
        code = "PARTNER_CLIENT_ACCOUNT_RECHECK_UNAVAILABLE",
        message = "Account cannot be rechecked in the current lifecycle state"
    )]
    AccountRecheckUnavailable,
    #[api_status(
        http = 409,
        biz = 321156,
        code = "PARTNER_CLIENT_ACCOUNT_USAGE_REFRESH_UNAVAILABLE",
        message = "Account usage cannot be refreshed in the current lifecycle state"
    )]
    AccountUsageRefreshUnavailable,
    #[api_status(
        http = 409,
        biz = 321157,
        code = "PARTNER_CLIENT_ACCOUNT_CONNECTION_TEST_UNAVAILABLE",
        message = "Account connection cannot be tested in the current lifecycle state"
    )]
    AccountConnectionTestUnavailable,
    #[api_status(
        http = 409,
        biz = 321158,
        code = "PARTNER_CLIENT_ACCOUNT_UPLOAD_UNAVAILABLE",
        message = "Account cannot be uploaded in the current lifecycle state"
    )]
    AccountUploadUnavailable,
}

#[derive(Debug, Clone)]
pub struct PartnerClientError {
    status: PartnerClientApiStatus,
    message: Option<String>,
    local_identity: Option<FailureRecord>,
    remote_error: Option<Box<RemoteErrorIdentity>>,
    source: Option<Arc<dyn Error + Send + Sync>>,
    causes: Vec<FailureRecord>,
}

impl PartnerClientError {
    pub(crate) fn new(status: PartnerClientApiStatus, message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            status,
            message: if message.is_empty() {
                None
            } else {
                Some(message)
            },
            local_identity: None,
            remote_error: None,
            source: None,
            causes: Vec::new(),
        }
    }

    pub(crate) fn status(&self) -> PartnerClientApiStatus {
        self.status
    }

    pub(crate) fn remote_error(&self) -> Option<&RemoteErrorIdentity> {
        self.remote_error.as_deref()
    }

    pub(crate) fn error_code(&self) -> &str {
        self.remote_error()
            .map(RemoteErrorIdentity::error_code)
            .or_else(|| {
                self.local_identity
                    .as_ref()
                    .map(|identity| identity.identity.error_code())
            })
            .unwrap_or_else(|| self.status.error_code())
    }

    pub(crate) fn biz_code(&self) -> i32 {
        self.remote_error()
            .map(RemoteErrorIdentity::biz_code)
            .or_else(|| {
                self.local_identity
                    .as_ref()
                    .map(|identity| identity.identity.biz_code())
            })
            .unwrap_or_else(|| self.status.biz_code())
    }

    pub(crate) fn http_code(&self) -> u16 {
        self.remote_error()
            .map(RemoteErrorIdentity::http_code)
            .or_else(|| {
                self.local_identity
                    .as_ref()
                    .map(|record| record.identity.http_code())
            })
            .unwrap_or_else(|| self.status.http_code())
    }

    // Keep the local envelope identity separate from the remote cause. Internal
    // routing may intentionally inspect the preferred remote identity, while a
    // public API response must retain its own stable error contract.
    pub(crate) fn public_error_code(&self) -> &str {
        self.local_identity
            .as_ref()
            .map(|identity| identity.identity.error_code())
            .unwrap_or_else(|| self.status.error_code())
    }

    pub(crate) fn public_biz_code(&self) -> i32 {
        self.local_identity
            .as_ref()
            .map(|identity| identity.identity.biz_code())
            .unwrap_or_else(|| self.status.biz_code())
    }

    pub(crate) fn public_http_code(&self) -> u16 {
        self.local_identity
            .as_ref()
            .map(|record| record.identity.http_code())
            .unwrap_or_else(|| self.status.http_code())
    }

    pub(crate) fn public_safe_message(&self) -> &str {
        self.local_identity
            .as_ref()
            .map(|identity| identity.identity.message())
            .unwrap_or_else(|| self.status.message())
    }

    pub(crate) fn with_remote_error(mut self, remote_error: Option<RemoteErrorIdentity>) -> Self {
        self.remote_error = remote_error.map(Box::new);
        self
    }

    pub(crate) fn with_provision_request(mut self, provision_id: String) -> Self {
        let mut context = OperationContext::new("credential_provision");
        context.request_id = Some(provision_id);
        self.local_identity
            .get_or_insert_with(|| FailureRecord::new(self.status.descriptor_value().identity()))
            .contexts
            .push(context);
        self
    }

    /// Preserve the declared shared error identity and durable cause; never reconstruct it from text.
    pub(crate) fn with_local_error(
        mut self,
        error: impl Error + ErrorContract + Send + Sync + 'static,
    ) -> Self {
        self.local_identity = Some(error.failure_record());
        self.source = Some(Arc::new(error));
        self
    }

    /// Select a new declared business conclusion while retaining the typed original cause.
    pub(crate) fn with_cause(
        mut self,
        source: impl Error + ErrorContract + Send + Sync + 'static,
    ) -> Self {
        self.causes.push(source.failure_record());
        self.source = Some(Arc::new(source));
        self
    }

    pub(crate) fn with_source(mut self, source: impl Error + Send + Sync + 'static) -> Self {
        let mut current = Some(&source as &(dyn Error + 'static));
        for _ in 0..32 {
            let Some(known) = current else { break };
            let cause = known
                .downcast_ref::<Self>()
                .map(ErrorContract::failure_record)
                .or_else(|| {
                    known
                        .downcast_ref::<primerouter_trust::TrustError>()
                        .map(ErrorContract::failure_record)
                })
                .or_else(|| {
                    known
                        .downcast_ref::<primerouter_transport::error::TransportError>()
                        .map(ErrorContract::failure_record)
                })
                .or_else(|| {
                    known
                        .downcast_ref::<primerouter_update::UpdateError>()
                        .map(ErrorContract::failure_record)
                });
            if let Some(cause) = cause {
                self.causes.push(cause);
                break;
            }
            current = known.source();
        }
        self.source = Some(Arc::new(source));
        self
    }

    pub(crate) fn safe_message(&self) -> &str {
        self.remote_error
            .as_deref()
            .map(RemoteErrorIdentity::message)
            .or_else(|| {
                self.local_identity
                    .as_ref()
                    .map(|identity| identity.identity.message())
            })
            .unwrap_or_else(|| self.status.message())
    }

    pub(crate) fn diagnostic_message(&self) -> &str {
        self.message
            .as_deref()
            .unwrap_or_else(|| self.status.message())
    }
}

impl Display for PartnerClientError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{} ({}): {}",
            self.error_code(),
            self.biz_code(),
            self.diagnostic_message()
        )
    }
}

impl Error for PartnerClientError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn Error + 'static))
    }
}

impl ErrorContract for PartnerClientError {
    fn identity(&self) -> RemoteErrorIdentity {
        if let Some(local) = &self.local_identity {
            return local.identity.clone();
        }
        self.status.descriptor_value().identity()
    }

    fn parameters(&self) -> primerouter_error_contract::ErrorParameters {
        self.failure_record().params
    }

    fn failure_record(&self) -> FailureRecord {
        let mut record = self
            .local_identity
            .clone()
            .unwrap_or_else(|| FailureRecord::new(self.identity()));
        for cause in &self.causes {
            if cause.identity == record.identity {
                record.params.extend(cause.params.clone());
            }
        }
        record.causes.extend(self.causes.clone());
        if let Some(remote) = self.remote_error() {
            record.causes.push(FailureRecord::new(remote.clone()));
        }
        record.context(OperationContext::new(self.status.error_code()))
    }
}
