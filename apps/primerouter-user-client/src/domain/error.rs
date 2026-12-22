use primerouter_error_contract::{
    ApiStatus, ErrorContract, FailureRecord, OperationContext, RemoteErrorIdentity,
};
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::sync::Arc;

pub type UserClientResult<T> = Result<T, UserClientError>;

#[derive(Debug, Clone, Copy, Eq, PartialEq, ApiStatus)]
pub(crate) enum UserClientApiStatus {
    #[api_status(
        http = 404,
        biz = 310001,
        code = "USER_CLIENT_ROUTE_NOT_FOUND",
        message = "Route not found"
    )]
    RouteNotFound,
    #[api_status(
        http = 426,
        biz = 310002,
        code = "USER_CLIENT_WEBSOCKET_UPGRADE_REQUIRED",
        message = "WebSocket upgrade is required"
    )]
    WebSocketUpgradeRequired,
    #[api_status(
        http = 400,
        biz = 310003,
        code = "USER_CLIENT_REQUEST_BODY_REQUIRED",
        message = "Request body is required"
    )]
    RequestBodyRequired,
    #[api_status(
        http = 400,
        biz = 310005,
        code = "USER_CLIENT_REQUEST_BODY_OBJECT_REQUIRED",
        message = "Request body must be a JSON object"
    )]
    RequestBodyObjectRequired,
    #[api_status(
        http = 400,
        biz = 310006,
        code = "USER_CLIENT_REQUEST_MODEL_REQUIRED",
        message = "Request body model is required"
    )]
    RequestModelRequired,
    #[api_status(
        http = 400,
        biz = 310014,
        code = "USER_CLIENT_COMPLETION_ROUTE_HINT_INVALID",
        message = "Completion route hint is invalid"
    )]
    CompletionRouteHintInvalid,
    #[api_status(
        http = 400,
        biz = 310007,
        code = "USER_CLIENT_REQUEST_CONTENT_TYPE_REQUIRED",
        message = "Request content type is required"
    )]
    RequestContentTypeRequired,
    #[api_status(
        http = 400,
        biz = 310008,
        code = "USER_CLIENT_MULTIPART_MODEL_REQUIRED",
        message = "Multipart request body model is required"
    )]
    MultipartModelRequired,
    #[api_status(
        http = 400,
        biz = 310009,
        code = "USER_CLIENT_INBOUND_OPERATION_UNSUPPORTED",
        message = "Inbound operation is unsupported"
    )]
    InboundOperationUnsupported,
    #[api_status(
        http = 413,
        biz = 310010,
        code = "USER_CLIENT_COMPLETION_REQUEST_TOO_LARGE",
        message = "Completion request body exceeds the allowed size"
    )]
    CompletionRequestTooLarge,
    #[api_status(
        http = 400,
        biz = 310011,
        code = "USER_CLIENT_COMPLETION_REQUEST_BODY_CONFLICT",
        message = "Completion request cannot contain both JSON and byte bodies"
    )]
    CompletionRequestBodyConflict,
    #[api_status(
        http = 400,
        biz = 310015,
        code = "USER_CLIENT_LOCAL_KEY_POLICY_INVALID",
        message = "Local key policy is invalid"
    )]
    LocalKeyPolicyInvalid,
    #[api_status(
        http = 400,
        biz = 310026,
        code = "USER_CLIENT_LOCAL_KEY_MODEL_CAPACITY_CONFLICT",
        message = "Selected routes have different input limits for the same model. Select routes with matching limits."
    )]
    LocalKeyModelCapacityConflict,
    #[api_status(
        http = 400,
        biz = 310027,
        code = "USER_CLIENT_LOCAL_KEY_MODEL_CAPACITY_UNAVAILABLE",
        message = "A selected model has no configured input limit. Refresh the catalog or ask the administrator to configure it."
    )]
    LocalKeyModelCapacityUnavailable,
    #[api_status(
        http = 429,
        biz = 310028,
        code = "USER_CLIENT_TOKEN_COUNTER_BUSY",
        message = "Local token counter is busy. Retry later."
    )]
    TokenCounterBusy,
    #[api_status(
        http = 500,
        biz = 310029,
        code = "USER_CLIENT_TOKEN_COUNTER_UNAVAILABLE",
        message = "Local tokenizer initialization failed"
    )]
    TokenCounterUnavailable,
    #[api_status(
        http = 400,
        biz = 310016,
        code = "USER_CLIENT_WEBSOCKET_HANDSHAKE_INVALID",
        message = "WebSocket handshake is invalid"
    )]
    WebSocketHandshakeInvalid,
    #[api_status(
        http = 400,
        biz = 310017,
        code = "USER_CLIENT_WEBSOCKET_FRAME_READ_FAILED",
        message = "WebSocket frame could not be read"
    )]
    WebSocketFrameReadFailed,
    #[api_status(
        http = 400,
        biz = 310021,
        code = "USER_CLIENT_CLI_COMMAND_UNSUPPORTED",
        message = "CLI command is unsupported"
    )]
    CliCommandUnsupported,
    #[api_status(
        http = 401,
        biz = 310101,
        code = "USER_CLIENT_API_KEY_MISSING",
        message = "Client API key is missing"
    )]
    ClientApiKeyMissing,
    #[api_status(
        http = 404,
        biz = 310102,
        code = "USER_CLIENT_LOCAL_KEY_NOT_FOUND",
        message = "Local key not found"
    )]
    LocalKeyNotFound,
    #[api_status(
        http = 409,
        biz = 310103,
        code = "USER_CLIENT_LOCAL_KEY_POLICY_SCOPE_MISSING",
        message = "Configure at least one channel for this API key before sending requests"
    )]
    LocalKeyPolicyScopeMissing,
    #[api_status(
        http = 403,
        biz = 310104,
        code = "USER_CLIENT_TEE_TRUST_POLICY_DENIED",
        message = "TEE profile is not trusted by local policy"
    )]
    TeeTrustPolicyDenied,
    #[api_status(
        http = 401,
        biz = 310105,
        code = "USER_CLIENT_WEB_SESSION_EXPIRED",
        message = "User Client login session is invalid or expired"
    )]
    WebSessionExpired,
    #[api_status(
        http = 403,
        biz = 310106,
        code = "USER_CLIENT_DESKTOP_ACCOUNT_OPERATION_UNAVAILABLE",
        message = "Desktop account operation is unavailable"
    )]
    DesktopAccountOperationUnavailable,
    #[api_status(
        http = 404,
        biz = 310107,
        code = "USER_CLIENT_STORED_USER_NOT_FOUND",
        message = "Stored User Client account was not found"
    )]
    StoredUserNotFound,
    #[api_status(
        http = 409,
        biz = 310108,
        code = "USER_CLIENT_LOCAL_KEY_POLICY_SCOPE_UNAVAILABLE",
        message = "A selected local key route or model is no longer available"
    )]
    LocalKeyPolicyScopeUnavailable,
    #[api_status(
        http = 409,
        biz = 310109,
        code = "USER_CLIENT_LOCAL_DATA_CLEAR_IN_PROGRESS",
        message = "Local data for this account is being cleared"
    )]
    LocalDataClearInProgress,
    #[api_status(
        http = 409,
        biz = 310110,
        code = "USER_CLIENT_REQUEST_PROVIDER_AMBIGUOUS",
        message = "Select a provider for this model through the API key channels or the provider-specific URL"
    )]
    RequestProviderAmbiguous,
    #[api_status(
        http = 502,
        biz = 311080,
        code = "USER_CLIENT_USAGE_SYNC_INVALID",
        message = "Usage synchronization data is invalid"
    )]
    UsageSyncInvalid,
    #[api_status(
        http = 404,
        biz = 311081,
        code = "USER_CLIENT_USAGE_RECORD_NOT_FOUND",
        message = "This request is not stored on this Client"
    )]
    UsageRecordNotFound,
    #[api_status(
        http = 404,
        biz = 311082,
        code = "USER_CLIENT_REQUEST_RECORD_NOT_FOUND",
        message = "This diagnostic record is not stored for the current local user"
    )]
    RequestRecordNotFound,
    #[api_status(
        http = 502,
        biz = 310312,
        code = "USER_CLIENT_RELAY_REMOTE_ERROR_IDENTITY_MISSING",
        message = "Relay error response is missing its structured identity"
    )]
    RelayRemoteErrorIdentityMissing,
    #[api_status(
        http = 502,
        biz = 310313,
        code = "USER_CLIENT_RELAY_REMOTE_REQUEST_REJECTED",
        message = "Relay rejected the request"
    )]
    RelayRemoteRequestRejected,
    #[api_status(
        http = 500,
        biz = 310320,
        code = "USER_CLIENT_COMPLETION_RUNTIME_INITIALIZATION_FAILED",
        message = "Completion runtime initialization failed"
    )]
    CompletionRuntimeInitializationFailed,
    #[api_status(
        http = 500,
        biz = 310321,
        code = "USER_CLIENT_COMPLETION_STREAM_STATE_UNAVAILABLE",
        message = "Completion stream state is unavailable"
    )]
    CompletionStreamStateUnavailable,
    #[api_status(
        http = 502,
        biz = 310322,
        code = "USER_CLIENT_COMPLETION_STREAM_CLOSED",
        message = "Completion stream is already closed"
    )]
    CompletionStreamClosed,
    #[api_status(
        http = 504,
        biz = 310323,
        code = "USER_CLIENT_COMPLETION_STREAM_IDLE_TIMED_OUT",
        message = "Completion stream timed out while waiting for Relay frames"
    )]
    CompletionStreamIdleTimedOut,
    #[api_status(
        http = 502,
        biz = 310324,
        code = "USER_CLIENT_COMPLETION_GRPC_CONNECT_FAILED",
        message = "Completion gRPC connection failed"
    )]
    CompletionGrpcConnectFailed,
    #[api_status(
        http = 500,
        biz = 310325,
        code = "USER_CLIENT_REALTIME_RUNTIME_INITIALIZATION_FAILED",
        message = "Realtime runtime initialization failed"
    )]
    RealtimeRuntimeInitializationFailed,
    #[api_status(
        http = 504,
        biz = 310326,
        code = "USER_CLIENT_REALTIME_STREAM_IDLE_TIMED_OUT",
        message = "Realtime stream timed out while waiting for a Relay frame"
    )]
    RealtimeStreamIdleTimedOut,
    #[api_status(
        http = 502,
        biz = 310327,
        code = "USER_CLIENT_REALTIME_GRPC_CONNECT_FAILED",
        message = "Realtime gRPC connection failed"
    )]
    RealtimeGrpcConnectFailed,
    #[api_status(
        http = 500,
        biz = 310328,
        code = "USER_CLIENT_REALTIME_ROUTE_RUNTIME_INITIALIZATION_FAILED",
        message = "Realtime route runtime initialization failed"
    )]
    RealtimeRouteRuntimeInitializationFailed,
    #[api_status(
        http = 502,
        biz = 310329,
        code = "USER_CLIENT_REALTIME_ROUTE_GRPC_CONNECT_FAILED",
        message = "Realtime route gRPC connection failed"
    )]
    RealtimeRouteGrpcConnectFailed,
    #[api_status(
        http = 502,
        biz = 310330,
        code = "USER_CLIENT_REALTIME_ROUTE_ATTESTATION_INVALID",
        message = "Realtime route attestation document is invalid"
    )]
    RealtimeRouteAttestationInvalid,
    #[api_status(
        http = 502,
        biz = 310331,
        code = "USER_CLIENT_REALTIME_ROUTE_TEE_PROFILE_INVALID",
        message = "Realtime route TEE profile is invalid"
    )]
    RealtimeRouteTeeProfileInvalid,
    #[api_status(
        http = 503,
        biz = 310332,
        code = "USER_CLIENT_TEE_REGISTRY_UNAVAILABLE",
        message = "TEE registry is unavailable"
    )]
    TeeRegistryUnavailable,
    #[api_status(
        http = 502,
        biz = 310333,
        code = "USER_CLIENT_TEE_REGISTRY_DOCUMENT_MISSING",
        message = "TEE registry response did not include a registry document"
    )]
    TeeRegistryDocumentMissing,
    #[api_status(
        http = 502,
        biz = 310334,
        code = "USER_CLIENT_TEE_REGISTRY_INVALID",
        message = "TEE registry response is invalid"
    )]
    TeeRegistryInvalid,
    #[api_status(
        http = 503,
        biz = 310335,
        code = "USER_CLIENT_RELAY_FRESH_ROUTE_RETRY_FAILED",
        message = "Relay could not provide a fresh completion route"
    )]
    RelayFreshRouteRetryFailed,
    #[api_status(
        http = 502,
        biz = 310337,
        code = "USER_CLIENT_RELAY_REMOTE_ERROR_IDENTITY_INCOMPLETE",
        message = "Relay error response contains an incomplete structured identity"
    )]
    RelayRemoteErrorIdentityIncomplete,
    #[api_status(
        http = 504,
        biz = 310338,
        code = "USER_CLIENT_COMPLETION_REQUEST_BODY_SEND_TIMED_OUT",
        message = "Completion request body upload timed out while waiting for the Relay stream queue"
    )]
    CompletionRequestBodySendTimedOut,
    #[api_status(
        http = 504,
        biz = 310339,
        code = "USER_CLIENT_COMPLETION_RECOVERY_EXPIRED",
        message = "Completion connection could not be restored within the recovery window"
    )]
    CompletionRecoveryExpired,
    #[api_status(
        http = 502,
        biz = 310340,
        code = "USER_CLIENT_COMPLETION_RECOVERY_PROTOCOL_INVALID",
        message = "Relay completion recovery protocol is invalid"
    )]
    CompletionRecoveryProtocolInvalid,
    #[api_status(
        http = 503,
        biz = 310341,
        code = "USER_CLIENT_COMPLETION_RECOVERY_BUFFER_EXCEEDED",
        message = "Completion connection recovery buffer capacity was exceeded"
    )]
    CompletionRecoveryBufferExceeded,
    #[api_status(
        http = 400,
        biz = 310401,
        code = "USER_CLIENT_HTTP_REQUEST_READ_FAILED",
        message = "Failed to read the local HTTP request"
    )]
    HttpRequestReadFailed,
    #[api_status(
        http = 500,
        biz = 310404,
        code = "USER_CLIENT_SSE_RESPONSE_WRITE_FAILED",
        message = "Failed to write the local SSE response"
    )]
    SseResponseWriteFailed,
    #[api_status(
        http = 500,
        biz = 310405,
        code = "USER_CLIENT_WEBSOCKET_UPGRADE_WRITE_FAILED",
        message = "Failed to write the WebSocket upgrade response"
    )]
    WebSocketUpgradeWriteFailed,
    #[api_status(
        http = 500,
        biz = 310502,
        code = "USER_CLIENT_RESPONSE_STORE_DIRECTORY_CREATE_FAILED",
        message = "Response history directory could not be created"
    )]
    ResponseStoreDirectoryCreateFailed,
    #[api_status(
        http = 500,
        biz = 310503,
        code = "USER_CLIENT_RESPONSE_STORE_SERIALIZATION_FAILED",
        message = "Response history could not be serialized"
    )]
    ResponseStoreSerializationFailed,
    #[api_status(
        http = 500,
        biz = 310504,
        code = "USER_CLIENT_RESPONSE_STORE_WRITE_FAILED",
        message = "Response history temporary file could not be written"
    )]
    ResponseStoreWriteFailed,
    #[api_status(
        http = 500,
        biz = 310505,
        code = "USER_CLIENT_RESPONSE_STORE_COMMIT_FAILED",
        message = "Response history file could not be committed"
    )]
    ResponseStoreCommitFailed,
    #[api_status(
        http = 500,
        biz = 310506,
        code = "USER_CLIENT_RESPONSE_STORE_CLEAR_FAILED",
        message = "Response history could not be cleared"
    )]
    ResponseStoreClearFailed,
    #[api_status(
        http = 502,
        biz = 310605,
        code = "USER_CLIENT_COMPLETION_PAYLOAD_BASE64_INVALID",
        message = "Completion payload Base64 data is invalid"
    )]
    CompletionPayloadBase64Invalid,
    #[api_status(
        http = 502,
        biz = 310607,
        code = "USER_CLIENT_USAGE_RECEIPT_JSON_INVALID",
        message = "AttestedWorker usage receipt JSON is invalid"
    )]
    UsageReceiptJsonInvalid,
    #[api_status(
        http = 502,
        biz = 310608,
        code = "USER_CLIENT_USAGE_RECEIPT_SIGNATURE_INVALID",
        message = "AttestedWorker usage receipt signature is invalid"
    )]
    UsageReceiptSignatureInvalid,
    #[api_status(
        http = 500,
        biz = 310609,
        code = "USER_CLIENT_COMPLETION_SESSION_PREPARATION_FAILED",
        message = "Completion encryption session could not be prepared"
    )]
    CompletionSessionPreparationFailed,
    #[api_status(
        http = 502,
        biz = 310610,
        code = "USER_CLIENT_COMPLETION_SESSION_HANDSHAKE_FAILED",
        message = "Completion encryption session handshake failed"
    )]
    CompletionSessionHandshakeFailed,
    #[api_status(
        http = 500,
        biz = 310611,
        code = "USER_CLIENT_COMPLETION_PAYLOAD_ENCRYPT_FAILED",
        message = "Completion request payload encryption failed"
    )]
    CompletionPayloadEncryptFailed,
    #[api_status(
        http = 500,
        biz = 310618,
        code = "USER_CLIENT_REALTIME_SESSION_PREPARATION_FAILED",
        message = "Realtime encryption session could not be prepared"
    )]
    RealtimeSessionPreparationFailed,
    #[api_status(
        http = 502,
        biz = 310619,
        code = "USER_CLIENT_REALTIME_SESSION_HANDSHAKE_FAILED",
        message = "Realtime encryption session handshake failed"
    )]
    RealtimeSessionHandshakeFailed,
    #[api_status(
        http = 500,
        biz = 310620,
        code = "USER_CLIENT_REALTIME_PAYLOAD_ENCRYPT_FAILED",
        message = "Realtime payload encryption failed"
    )]
    RealtimePayloadEncryptFailed,
    #[api_status(
        http = 502,
        biz = 310621,
        code = "USER_CLIENT_REALTIME_PAYLOAD_DECRYPT_FAILED",
        message = "Realtime payload decryption failed"
    )]
    RealtimePayloadDecryptFailed,
    #[api_status(
        http = 500,
        biz = 310624,
        code = "USER_CLIENT_TEE_CLAIMS_SERIALIZATION_FAILED",
        message = "TEE claim identity serialization failed"
    )]
    TeeClaimsSerializationFailed,
    #[api_status(
        http = 500,
        biz = 310625,
        code = "USER_CLIENT_LOCAL_KEY_GENERATION_FAILED",
        message = "Local API key generation failed"
    )]
    LocalKeyGenerationFailed,
    #[api_status(
        http = 500,
        biz = 310626,
        code = "USER_CLIENT_TRUST_POLICY_SERIALIZATION_FAILED",
        message = "TEE trust policy serialization failed"
    )]
    TrustPolicySerializationFailed,
    #[api_status(
        http = 500,
        biz = 310627,
        code = "USER_CLIENT_HTTP_RESPONSE_SERIALIZATION_FAILED",
        message = "Local HTTP response serialization failed"
    )]
    HttpResponseSerializationFailed,
    #[api_status(
        http = 500,
        biz = 310628,
        code = "USER_CLIENT_SIDE_CHANNEL_RESPONSE_SERIALIZATION_FAILED",
        message = "Local side-channel response serialization failed"
    )]
    SideChannelResponseSerializationFailed,
    #[api_status(
        http = 500,
        biz = 310703,
        code = "USER_CLIENT_GATEWAY_LISTENER_CONFIGURATION_FAILED",
        message = "Local gateway listener configuration failed"
    )]
    GatewayListenerConfigurationFailed,
    #[api_status(
        http = 500,
        biz = 310704,
        code = "USER_CLIENT_GATEWAY_LISTENER_BIND_FAILED",
        message = "Local gateway listener could not be bound"
    )]
    GatewayListenerBindFailed,
    #[api_status(
        http = 500,
        biz = 310705,
        code = "USER_CLIENT_GATEWAY_CONFIG_LOAD_FAILED",
        message = "Local gateway configuration could not be loaded"
    )]
    GatewayConfigLoadFailed,
    #[api_status(
        http = 500,
        biz = 310706,
        code = "USER_CLIENT_CLI_CONFIG_LOAD_FAILED",
        message = "CLI configuration could not be loaded"
    )]
    CliConfigLoadFailed,
    #[api_status(
        http = 500,
        biz = 310710,
        code = "USER_CLIENT_RESPONSE_STORE_LOCK_FAILED",
        message = "Response history store lock is unavailable"
    )]
    ResponseStoreLockFailed,
    #[api_status(
        http = 500,
        biz = 310713,
        code = "USER_CLIENT_RESPONSE_HISTORY_COMMIT_REQUIRED",
        message = "Response history must be committed before writing the provider response"
    )]
    ResponseHistoryCommitRequired,
    #[api_status(
        http = 502,
        biz = 310801,
        code = "USER_CLIENT_COMPLETION_PAYLOAD_MISSING",
        message = "Relay completion response did not include an encrypted payload"
    )]
    CompletionPayloadMissing,
    #[api_status(
        http = 502,
        biz = 310802,
        code = "USER_CLIENT_COMPLETION_CONTENT_TYPE_HEADER_INDEX_INVALID",
        message = "Completion content-type fragment included a header index"
    )]
    CompletionContentTypeHeaderIndexInvalid,
    #[api_status(
        http = 502,
        biz = 310803,
        code = "USER_CLIENT_COMPLETION_CONTENT_TYPE_ORDER_INVALID",
        message = "Completion content-type fragment arrived after metadata end"
    )]
    CompletionContentTypeOrderInvalid,
    #[api_status(
        http = 502,
        biz = 310804,
        code = "USER_CLIENT_COMPLETION_HEADER_NAME_ORDER_INVALID",
        message = "Completion header-name fragment arrived after metadata end"
    )]
    CompletionHeaderNameOrderInvalid,
    #[api_status(
        http = 502,
        biz = 310805,
        code = "USER_CLIENT_COMPLETION_HEADER_NAME_INDEX_MISSING",
        message = "Completion header-name fragment did not include a header index"
    )]
    CompletionHeaderNameIndexMissing,
    #[api_status(
        http = 502,
        biz = 310806,
        code = "USER_CLIENT_COMPLETION_HEADER_VALUE_ORDER_INVALID",
        message = "Completion header-value fragment arrived after metadata end"
    )]
    CompletionHeaderValueOrderInvalid,
    #[api_status(
        http = 502,
        biz = 310807,
        code = "USER_CLIENT_COMPLETION_HEADER_VALUE_INDEX_MISSING",
        message = "Completion header-value fragment did not include a header index"
    )]
    CompletionHeaderValueIndexMissing,
    #[api_status(
        http = 502,
        biz = 310808,
        code = "USER_CLIENT_COMPLETION_METADATA_END_PAYLOAD_INVALID",
        message = "Completion metadata-end fragment included unexpected data"
    )]
    CompletionMetadataEndPayloadInvalid,
    #[api_status(
        http = 502,
        biz = 310809,
        code = "USER_CLIENT_COMPLETION_METADATA_END_DUPLICATED",
        message = "Completion metadata ended more than once"
    )]
    CompletionMetadataEndDuplicated,
    #[api_status(
        http = 502,
        biz = 310810,
        code = "USER_CLIENT_COMPLETION_BODY_HEADER_INDEX_INVALID",
        message = "Completion body fragment included a header index"
    )]
    CompletionBodyHeaderIndexInvalid,
    #[api_status(
        http = 502,
        biz = 310811,
        code = "USER_CLIENT_COMPLETION_BODY_ORDER_INVALID",
        message = "Completion body fragment arrived before metadata end"
    )]
    CompletionBodyOrderInvalid,
    #[api_status(
        http = 502,
        biz = 310812,
        code = "USER_CLIENT_COMPLETION_METADATA_INCOMPLETE",
        message = "Relay completion response metadata did not complete"
    )]
    CompletionMetadataIncomplete,
    #[api_status(
        http = 502,
        biz = 310813,
        code = "USER_CLIENT_COMPLETION_HEADER_FRAGMENTS_INCOMPLETE",
        message = "Completion response header fragments are incomplete"
    )]
    CompletionHeaderFragmentsIncomplete,
    #[api_status(
        http = 502,
        biz = 310814,
        code = "USER_CLIENT_COMPLETION_HEADER_NAME_MISSING",
        message = "Completion response header name is missing"
    )]
    CompletionHeaderNameMissing,
    #[api_status(
        http = 502,
        biz = 310815,
        code = "USER_CLIENT_COMPLETION_HEADER_VALUE_MISSING",
        message = "Completion response header value is missing"
    )]
    CompletionHeaderValueMissing,
    #[api_status(
        http = 502,
        biz = 310816,
        code = "USER_CLIENT_COMPLETION_HANDSHAKE_MISSING",
        message = "Relay completion response did not include the worker Noise handshake"
    )]
    CompletionHandshakeMissing,
    #[api_status(
        http = 502,
        biz = 310850,
        code = "USER_CLIENT_USAGE_RECEIPT_MISSING",
        message = "Relay response did not include an AttestedWorker usage receipt"
    )]
    UsageReceiptMissing,
    #[api_status(
        http = 502,
        biz = 310851,
        code = "USER_CLIENT_USAGE_RECEIPT_REQUEST_MISMATCH",
        message = "Usage receipt request id does not match the Relay request"
    )]
    UsageReceiptRequestMismatch,
    #[api_status(
        http = 502,
        biz = 310852,
        code = "USER_CLIENT_USAGE_RECEIPT_SCHEMA_INVALID",
        message = "Usage receipt schema is invalid"
    )]
    UsageReceiptSchemaInvalid,
    #[api_status(
        http = 502,
        biz = 310855,
        code = "USER_CLIENT_USAGE_RECEIPT_ISSUED_BEFORE_ATTESTATION",
        message = "Usage receipt predates the worker attestation"
    )]
    UsageReceiptIssuedBeforeAttestation,
    #[api_status(
        http = 502,
        biz = 310856,
        code = "USER_CLIENT_USAGE_RECEIPT_TERMINAL_EVENT_INVALID",
        message = "Usage receipt terminal event is invalid"
    )]
    UsageReceiptTerminalEventInvalid,
    #[api_status(
        http = 502,
        biz = 310857,
        code = "USER_CLIENT_USAGE_RECEIPT_COMPLETED_OUTCOME_INVALID",
        message = "Completed usage receipt contains failure details"
    )]
    UsageReceiptCompletedOutcomeInvalid,
    #[api_status(
        http = 400,
        biz = 310901,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_APPEND_UNSUPPORTED",
        message = "response.append is unsupported by Responses WebSocket v2"
    )]
    ResponsesWebSocketAppendUnsupported,
    #[api_status(
        http = 400,
        biz = 310902,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_EVENT_UNSUPPORTED",
        message = "Responses WebSocket event type is unsupported"
    )]
    ResponsesWebSocketEventUnsupported,
    #[api_status(
        http = 400,
        biz = 310903,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_MESSAGE_TYPE_REQUIRED",
        message = "Responses WebSocket message type is required"
    )]
    ResponsesWebSocketMessageTypeRequired,
    #[api_status(
        http = 400,
        biz = 310904,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_RESPONSE_CREATE_REQUIRED",
        message = "Responses WebSocket message must have type response.create"
    )]
    ResponsesWebSocketResponseCreateRequired,
    #[api_status(
        http = 400,
        biz = 310905,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_MODEL_REQUIRED",
        message = "Responses WebSocket response.create model is required"
    )]
    ResponsesWebSocketModelRequired,
    #[api_status(
        http = 400,
        biz = 310906,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_TOOLS_INVALID",
        message = "Responses WebSocket response.create tools must be an array"
    )]
    ResponsesWebSocketToolsInvalid,
    #[api_status(
        http = 400,
        biz = 310907,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_PAYLOAD_OBJECT_REQUIRED",
        message = "Responses WebSocket response.create payload must be a JSON object"
    )]
    ResponsesWebSocketPayloadObjectRequired,
    #[api_status(
        http = 400,
        biz = 310908,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_PAYLOAD_EMPTY",
        message = "Responses WebSocket request payload is empty"
    )]
    ResponsesWebSocketPayloadEmpty,
    #[api_status(
        http = 400,
        biz = 310909,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_PREVIOUS_RESPONSE_ID_INVALID",
        message = "Responses WebSocket previous_response_id is invalid"
    )]
    ResponsesWebSocketPreviousResponseIdInvalid,
    #[api_status(
        http = 502,
        biz = 310910,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_BRIDGE_STREAM_INCOMPLETE",
        message = "Responses HTTP bridge stream ended before a terminal event"
    )]
    ResponsesWebSocketBridgeStreamIncomplete,
    #[api_status(
        http = 500,
        biz = 310912,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_SESSION_NOT_STARTED",
        message = "Responses WebSocket Relay session has not been started"
    )]
    ResponsesWebSocketSessionNotStarted,
    #[api_status(
        http = 500,
        biz = 310913,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_MODEL_STATE_MISSING",
        message = "Responses WebSocket model state is missing"
    )]
    ResponsesWebSocketModelStateMissing,
    #[api_status(
        http = 502,
        biz = 310914,
        code = "USER_CLIENT_REALTIME_WORKER_PAYLOAD_MISSING",
        message = "Realtime worker message did not include an encrypted payload"
    )]
    RealtimeWorkerPayloadMissing,
    #[api_status(
        http = 502,
        biz = 310915,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_BRIDGE_REPLAY_UNAVAILABLE",
        message = "Responses WebSocket turn cannot be replayed through the HTTP bridge"
    )]
    ResponsesWebSocketBridgeReplayUnavailable,
    #[api_status(
        http = 502,
        biz = 310916,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_BRIDGE_EVENTS_MISSING",
        message = "Responses HTTP bridge response did not include WebSocket events"
    )]
    ResponsesWebSocketBridgeEventsMissing,
    #[api_status(
        http = 502,
        biz = 310917,
        code = "USER_CLIENT_REALTIME_HANDSHAKE_MISSING",
        message = "Realtime session start did not include the worker Noise handshake"
    )]
    RealtimeHandshakeMissing,
    #[api_status(
        http = 400,
        biz = 310924,
        code = "USER_CLIENT_WEBSOCKET_BINARY_MESSAGE_UNSUPPORTED",
        message = "Binary WebSocket messages are unsupported"
    )]
    WebSocketBinaryMessageUnsupported,
    #[api_status(
        http = 502,
        biz = 310927,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_TRANSPORT_FAILED",
        message = "Responses WebSocket upstream transport failed"
    )]
    ResponsesWebSocketTransportFailed,
    #[api_status(
        http = 502,
        biz = 310928,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_ACTIVE_TURN_CLOSED",
        message = "Responses WebSocket closed during an active turn"
    )]
    ResponsesWebSocketActiveTurnClosed,
    #[api_status(
        http = 502,
        biz = 310929,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_ERROR_IDENTITY_MISSING",
        message = "Responses WebSocket error frame did not include an error identity"
    )]
    ResponsesWebSocketErrorIdentityMissing,
    #[api_status(
        http = 502,
        biz = 310930,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_BRIDGE_FALLBACK_UNAVAILABLE",
        message = "Responses WebSocket HTTP bridge fallback payload is unavailable"
    )]
    ResponsesWebSocketBridgeFallbackUnavailable,
    #[api_status(
        http = 502,
        biz = 310931,
        code = "USER_CLIENT_COMPLETION_ERROR_IDENTITY_MISSING",
        message = "Relay completion error frame did not include an error identity"
    )]
    CompletionErrorIdentityMissing,
    #[api_status(
        http = 502,
        biz = 310932,
        code = "USER_CLIENT_COMPLETION_ERROR_IDENTITY_INCOMPLETE",
        message = "Relay completion error frame contains an incomplete error identity"
    )]
    CompletionErrorIdentityIncomplete,
    #[api_status(
        http = 502,
        biz = 310934,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_ERROR_IDENTITY_INCOMPLETE",
        message = "Relay Responses WebSocket error frame contains an incomplete error identity"
    )]
    ResponsesWebSocketErrorIdentityIncomplete,
    #[api_status(
        http = 502,
        biz = 310936,
        code = "USER_CLIENT_RELAY_REMOTE_ERROR_IDENTITY_INVALID",
        message = "Relay error response contains an invalid structured identity"
    )]
    RelayRemoteErrorIdentityInvalid,
    #[api_status(
        http = 502,
        biz = 310937,
        code = "USER_CLIENT_COMPLETION_ERROR_IDENTITY_INVALID",
        message = "Relay completion error frame contains an invalid error identity"
    )]
    CompletionErrorIdentityInvalid,
    #[api_status(
        http = 502,
        biz = 310939,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_ERROR_IDENTITY_INVALID",
        message = "Relay Responses WebSocket error frame contains an invalid error identity"
    )]
    ResponsesWebSocketErrorIdentityInvalid,
    #[api_status(
        http = 502,
        biz = 310940,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_BRIDGE_ERROR_CODE_MISSING",
        message = "Responses WebSocket bridge error code is missing"
    )]
    ResponsesWebSocketBridgeErrorCodeMissing,
    #[api_status(
        http = 502,
        biz = 310941,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_BRIDGE_ERROR_TYPE_MISSING",
        message = "Responses WebSocket bridge error type is missing"
    )]
    ResponsesWebSocketBridgeErrorTypeMissing,
    #[api_status(
        http = 502,
        biz = 310942,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_BRIDGE_ERROR_MESSAGE_MISSING",
        message = "Responses WebSocket bridge error message is missing"
    )]
    ResponsesWebSocketBridgeErrorMessageMissing,
    #[api_status(
        http = 500,
        biz = 310943,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_BRIDGE_ERROR_EVENT_SERIALIZATION_FAILED",
        message = "Responses WebSocket bridge error event could not be serialized"
    )]
    ResponsesWebSocketBridgeErrorEventSerializationFailed,
    #[api_status(
        http = 500,
        biz = 310944,
        code = "USER_CLIENT_COMPLETION_START_METADATA_JSON_SERIALIZATION_FAILED",
        message = "Completion start metadata could not be serialized"
    )]
    CompletionStartMetadataJsonSerializationFailed,
    #[api_status(
        http = 400,
        biz = 310945,
        code = "USER_CLIENT_COMPLETION_START_METADATA_TOO_LARGE",
        message = "Completion start metadata exceeds the protocol size limit"
    )]
    CompletionStartMetadataTooLarge,
    #[api_status(
        http = 500,
        biz = 310946,
        code = "USER_CLIENT_COMPLETION_START_METADATA_CHUNK_COUNT_OVERFLOW",
        message = "Completion start metadata chunk count overflowed"
    )]
    CompletionStartMetadataChunkCountOverflow,
    #[api_status(
        http = 500,
        biz = 310947,
        code = "USER_CLIENT_COMPLETION_START_METADATA_CHUNK_INDEX_OVERFLOW",
        message = "Completion start metadata chunk index overflowed"
    )]
    CompletionStartMetadataChunkIndexOverflow,
    #[api_status(
        http = 500,
        biz = 310948,
        code = "USER_CLIENT_COMPLETION_START_METADATA_CHUNK_SERIALIZATION_FAILED",
        message = "Completion start metadata chunk could not be serialized"
    )]
    CompletionStartMetadataChunkSerializationFailed,
    #[api_status(
        http = 500,
        biz = 310949,
        code = "USER_CLIENT_COMPLETION_START_METADATA_CHUNK_ENVELOPE_TOO_LARGE",
        message = "Completion start metadata chunk envelope exceeds the Noise plaintext limit"
    )]
    CompletionStartMetadataChunkEnvelopeTooLarge,
    #[api_status(
        http = 500,
        biz = 310950,
        code = "USER_CLIENT_COMPLETION_START_METADATA_CHUNK_SIZE_OVERFLOW",
        message = "Completion start metadata chunk size overflowed"
    )]
    CompletionStartMetadataChunkSizeOverflow,
    #[api_status(
        http = 500,
        biz = 310951,
        code = "USER_CLIENT_COMPLETION_START_METADATA_CHUNK_MEASUREMENT_FAILED",
        message = "Completion start metadata chunk size could not be measured"
    )]
    CompletionStartMetadataChunkMeasurementFailed,
    #[api_status(
        http = 502,
        biz = 310952,
        code = "USER_CLIENT_COMPLETION_RESPONSE_CONTENT_TYPE_UTF8_INVALID",
        message = "Completion response content type is not valid UTF-8"
    )]
    CompletionResponseContentTypeUtf8Invalid,
    #[api_status(
        http = 502,
        biz = 310953,
        code = "USER_CLIENT_COMPLETION_RESPONSE_HEADER_NAME_UTF8_INVALID",
        message = "Completion response header name is not valid UTF-8"
    )]
    CompletionResponseHeaderNameUtf8Invalid,
    #[api_status(
        http = 502,
        biz = 310954,
        code = "USER_CLIENT_COMPLETION_RESPONSE_HEADER_VALUE_UTF8_INVALID",
        message = "Completion response header value is not valid UTF-8"
    )]
    CompletionResponseHeaderValueUtf8Invalid,
    #[api_status(
        http = 502,
        biz = 310955,
        code = "USER_CLIENT_BUFFERED_COMPLETION_PAYLOAD_DECRYPT_FAILED",
        message = "Buffered completion payload decryption failed"
    )]
    BufferedCompletionPayloadDecryptFailed,
    #[api_status(
        http = 502,
        biz = 310956,
        code = "USER_CLIENT_PREFETCHED_COMPLETION_PAYLOAD_DECRYPT_FAILED",
        message = "Prefetched completion payload decryption failed"
    )]
    PrefetchedCompletionPayloadDecryptFailed,
    #[api_status(
        http = 502,
        biz = 310957,
        code = "USER_CLIENT_INITIAL_STREAMING_COMPLETION_PAYLOAD_DECRYPT_FAILED",
        message = "Initial streaming completion payload decryption failed"
    )]
    InitialStreamingCompletionPayloadDecryptFailed,
    #[api_status(
        http = 502,
        biz = 310958,
        code = "USER_CLIENT_STREAMING_COMPLETION_PAYLOAD_DECRYPT_FAILED",
        message = "Streaming completion payload decryption failed"
    )]
    StreamingCompletionPayloadDecryptFailed,
    #[api_status(
        http = 500,
        biz = 310961,
        code = "USER_CLIENT_COMPLETION_ROUTE_REQUEST_SERIALIZATION_FAILED",
        message = "Completion route request could not be serialized"
    )]
    CompletionRouteRequestSerializationFailed,
    #[api_status(
        http = 500,
        biz = 310963,
        code = "USER_CLIENT_COMPLETION_REQUEST_BODY_SERIALIZATION_FAILED",
        message = "Completion request body could not be serialized"
    )]
    CompletionRequestBodySerializationFailed,
    #[api_status(
        http = 500,
        biz = 310964,
        code = "USER_CLIENT_STREAMING_REQUEST_BODY_SERIALIZATION_FAILED",
        message = "Streaming request body could not be serialized"
    )]
    StreamingRequestBodySerializationFailed,
    #[api_status(
        http = 502,
        biz = 310965,
        code = "USER_CLIENT_HTTP_BRIDGE_RESPONSE_JSON_INVALID",
        message = "Responses WebSocket HTTP bridge response is not valid JSON"
    )]
    HttpBridgeResponseJsonInvalid,
    #[api_status(
        http = 400,
        biz = 310966,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_MESSAGE_JSON_INVALID",
        message = "Responses WebSocket message is not valid JSON"
    )]
    ResponsesWebSocketMessageJsonInvalid,
    #[api_status(
        http = 400,
        biz = 310967,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_REQUEST_JSON_INVALID",
        message = "Responses WebSocket request is not valid JSON"
    )]
    ResponsesWebSocketRequestJsonInvalid,
    #[api_status(
        http = 502,
        biz = 310968,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_TRANSCRIPT_JSON_INVALID",
        message = "Responses WebSocket transcript message is not valid JSON"
    )]
    ResponsesWebSocketTranscriptJsonInvalid,
    #[api_status(
        http = 500,
        biz = 310969,
        code = "USER_CLIENT_HTTP_BRIDGE_REQUEST_BODY_JSON_INVALID",
        message = "Responses WebSocket HTTP bridge request body is not valid JSON"
    )]
    HttpBridgeRequestBodyJsonInvalid,
    #[api_status(
        http = 500,
        biz = 310970,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_PROTOCOL_MESSAGE_SERIALIZATION_FAILED",
        message = "Responses WebSocket protocol message could not be serialized"
    )]
    ResponsesWebSocketProtocolMessageSerializationFailed,
    #[api_status(
        http = 500,
        biz = 310971,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_TRANSCRIPT_SERIALIZATION_FAILED",
        message = "Responses WebSocket transcript message could not be serialized"
    )]
    ResponsesWebSocketTranscriptSerializationFailed,
    #[api_status(
        http = 500,
        biz = 310972,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_LOCAL_ERROR_EVENT_SERIALIZATION_FAILED",
        message = "Responses WebSocket local error event could not be serialized"
    )]
    ResponsesWebSocketLocalErrorEventSerializationFailed,
    #[api_status(
        http = 500,
        biz = 310973,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_REMOTE_ERROR_EVENT_SERIALIZATION_FAILED",
        message = "Responses WebSocket remote error event could not be serialized"
    )]
    ResponsesWebSocketRemoteErrorEventSerializationFailed,
    #[api_status(
        http = 500,
        biz = 310974,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_LOCAL_ERROR_WRITE_FAILED",
        message = "Responses WebSocket local error event could not be sent"
    )]
    ResponsesWebSocketLocalErrorWriteFailed,
    #[api_status(
        http = 500,
        biz = 310975,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_REMOTE_ERROR_WRITE_FAILED",
        message = "Responses WebSocket remote error event could not be sent"
    )]
    ResponsesWebSocketRemoteErrorWriteFailed,
    #[api_status(
        http = 500,
        biz = 310976,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_HTTP_BRIDGE_MESSAGE_WRITE_FAILED",
        message = "Responses WebSocket HTTP bridge message could not be sent"
    )]
    ResponsesWebSocketHttpBridgeMessageWriteFailed,
    #[api_status(
        http = 500,
        biz = 310977,
        code = "USER_CLIENT_REALTIME_DOWNSTREAM_MESSAGE_WRITE_FAILED",
        message = "Realtime downstream message could not be sent"
    )]
    RealtimeDownstreamMessageWriteFailed,
    #[api_status(
        http = 500,
        biz = 310978,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_LOCAL_ERROR_CLOSE_WRITE_FAILED",
        message = "Responses WebSocket local error close frame could not be sent"
    )]
    ResponsesWebSocketLocalErrorCloseWriteFailed,
    #[api_status(
        http = 500,
        biz = 310979,
        code = "USER_CLIENT_RESPONSES_WEBSOCKET_REMOTE_ERROR_CLOSE_WRITE_FAILED",
        message = "Responses WebSocket remote error close frame could not be sent"
    )]
    ResponsesWebSocketRemoteErrorCloseWriteFailed,
    #[api_status(
        http = 500,
        biz = 310980,
        code = "USER_CLIENT_REALTIME_DOWNSTREAM_CLOSE_WRITE_FAILED",
        message = "Realtime downstream close frame could not be sent"
    )]
    RealtimeDownstreamCloseWriteFailed,
    #[api_status(
        http = 500,
        biz = 310981,
        code = "USER_CLIENT_CORS_PREFLIGHT_RESPONSE_WRITE_FAILED",
        message = "CORS preflight response could not be written"
    )]
    CorsPreflightResponseWriteFailed,
    #[api_status(
        http = 500,
        biz = 310982,
        code = "USER_CLIENT_JSON_UPSTREAM_RESPONSE_WRITE_FAILED",
        message = "JSON upstream response could not be written"
    )]
    JsonUpstreamResponseWriteFailed,
    #[api_status(
        http = 500,
        biz = 310984,
        code = "USER_CLIENT_RAW_UPSTREAM_RESPONSE_WRITE_FAILED",
        message = "Raw upstream response could not be written"
    )]
    RawUpstreamResponseWriteFailed,
    #[api_status(
        http = 500,
        biz = 310985,
        code = "USER_CLIENT_ERROR_RESPONSE_WRITE_FAILED",
        message = "HTTP response could not be fully delivered"
    )]
    ErrorResponseWriteFailed,
    #[api_status(
        http = 403,
        biz = 310986,
        code = "USER_CLIENT_LOCAL_KEY_REQUEST_SCOPE_DENIED",
        message = "Local key policy does not allow the requested provider or model"
    )]
    LocalKeyRequestScopeDenied,
    #[api_status(
        http = 400,
        biz = 310988,
        code = "USER_CLIENT_PROVIDER_REQUEST_BODY_JSON_INVALID",
        message = "Provider request body is not valid JSON"
    )]
    ProviderRequestBodyJsonInvalid,
    #[api_status(
        http = 400,
        biz = 310989,
        code = "USER_CLIENT_MANAGEMENT_REQUEST_BODY_JSON_INVALID",
        message = "Management request body is not valid JSON"
    )]
    ManagementRequestBodyJsonInvalid,
    #[api_status(
        http = 500,
        biz = 310990,
        code = "USER_CLIENT_COMPLETION_START_METADATA_ENCRYPT_FAILED",
        message = "Completion start metadata encryption failed"
    )]
    CompletionStartMetadataEncryptFailed,
    #[api_status(
        http = 500,
        biz = 310991,
        code = "USER_CLIENT_COMPLETION_START_METADATA_CHUNK_ENCRYPT_FAILED",
        message = "Completion start metadata chunk encryption failed"
    )]
    CompletionStartMetadataChunkEncryptFailed,
    #[api_status(
        http = 500,
        biz = 310993,
        code = "USER_CLIENT_PROVIDER_SSE_EVENT_SERIALIZATION_FAILED",
        message = "Provider SSE event could not be serialized"
    )]
    ProviderSseEventSerializationFailed,
    #[api_status(
        http = 502,
        biz = 310997,
        code = "USER_CLIENT_COMPLETION_ROUTE_REQUEST_ID_MISMATCH",
        message = "Completion route request id does not match the client request"
    )]
    CompletionRouteRequestIdMismatch,
    #[api_status(
        http = 502,
        biz = 311001,
        code = "USER_CLIENT_REALTIME_ROUTE_REQUEST_ID_MISMATCH",
        message = "Realtime route request id does not match the client request"
    )]
    RealtimeRouteRequestIdMismatch,
    #[api_status(
        http = 502,
        biz = 311004,
        code = "USER_CLIENT_TEE_REGISTRY_PROFILE_MISSING",
        message = "TEE registry does not include the selected TEE profile"
    )]
    TeeRegistryProfileMissing,
    #[api_status(
        http = 502,
        biz = 311005,
        code = "USER_CLIENT_TEE_REGISTRY_WORKER_VERSION_REQUIRED",
        message = "Attested Worker version is required to select the TEE registry profile"
    )]
    TeeRegistryWorkerVersionRequired,
    #[api_status(
        http = 502,
        biz = 311006,
        code = "USER_CLIENT_TEE_REGISTRY_PROFILE_VERSION_MISSING",
        message = "TEE registry does not include the selected TEE profile version"
    )]
    TeeRegistryProfileVersionMissing,
    #[api_status(
        http = 502,
        biz = 311007,
        code = "USER_CLIENT_ATTESTATION_EVIDENCE_VERIFICATION_FAILED",
        message = "Attested Worker evidence verification failed"
    )]
    AttestationEvidenceVerificationFailed,
    #[api_status(
        http = 500,
        biz = 311008,
        code = "USER_CLIENT_RELAY_HTTP_CLIENT_INITIALIZATION_FAILED",
        message = "Relay HTTP client initialization failed"
    )]
    RelayHttpClientInitializationFailed,
    #[api_status(
        http = 504,
        biz = 311009,
        code = "USER_CLIENT_RELAY_HTTP_REQUEST_TIMED_OUT",
        message = "Relay HTTP request timed out"
    )]
    RelayHttpRequestTimedOut,
    #[api_status(
        http = 503,
        biz = 311010,
        code = "USER_CLIENT_RELAY_HTTP_REQUEST_FAILED",
        message = "Relay HTTP request failed"
    )]
    RelayHttpRequestFailed,
    #[api_status(
        http = 504,
        biz = 311011,
        code = "USER_CLIENT_RELAY_HTTP_RESPONSE_BODY_READ_TIMED_OUT",
        message = "Relay HTTP response body read timed out"
    )]
    RelayHttpResponseBodyReadTimedOut,
    #[api_status(
        http = 502,
        biz = 311012,
        code = "USER_CLIENT_RELAY_HTTP_RESPONSE_BODY_READ_FAILED",
        message = "Relay HTTP response body could not be read"
    )]
    RelayHttpResponseBodyReadFailed,
    #[api_status(
        http = 502,
        biz = 311013,
        code = "USER_CLIENT_RELAY_HTTP_RESPONSE_STREAM_READ_FAILED",
        message = "Relay HTTP response stream could not be read"
    )]
    RelayHttpResponseStreamReadFailed,
    #[api_status(
        http = 502,
        biz = 311014,
        code = "USER_CLIENT_RELAY_RESPONSE_JSON_INVALID",
        message = "Relay response is not valid JSON"
    )]
    RelayResponseJsonInvalid,
    #[api_status(
        http = 502,
        biz = 311015,
        code = "USER_CLIENT_RELAY_RESPONSE_PAYLOAD_INVALID",
        message = "Relay response payload is invalid"
    )]
    RelayResponsePayloadInvalid,
    #[api_status(
        http = 502,
        biz = 311016,
        code = "USER_CLIENT_RELAY_RESPONSE_ENVELOPE_INVALID",
        message = "Relay response envelope is invalid"
    )]
    RelayResponseEnvelopeInvalid,
    #[api_status(
        http = 502,
        biz = 311017,
        code = "USER_CLIENT_RELAY_RESPONSE_DATA_MISSING",
        message = "Relay response envelope did not include data"
    )]
    RelayResponseDataMissing,
    #[api_status(
        http = 500,
        biz = 311018,
        code = "USER_CLIENT_RELAY_RESPONSE_DATA_SERIALIZATION_FAILED",
        message = "Relay response data could not be serialized"
    )]
    RelayResponseDataSerializationFailed,
    #[api_status(
        http = 500,
        biz = 311019,
        code = "USER_CLIENT_RELAY_URL_INVALID",
        message = "Relay URL is invalid"
    )]
    RelayUrlInvalid,
    #[api_status(
        http = 500,
        biz = 311020,
        code = "USER_CLIENT_RELAY_URL_SCHEME_UNSUPPORTED",
        message = "Relay URL scheme is unsupported"
    )]
    RelayUrlSchemeUnsupported,
    #[api_status(
        http = 500,
        biz = 311021,
        code = "USER_CLIENT_RELAY_URL_HOST_MISSING",
        message = "Relay URL host is missing"
    )]
    RelayUrlHostMissing,
    #[api_status(
        http = 500,
        biz = 311022,
        code = "USER_CLIENT_RELAY_URL_PORT_MISSING",
        message = "Relay URL port is missing"
    )]
    RelayUrlPortMissing,
    #[api_status(
        http = 502,
        biz = 311023,
        code = "USER_CLIENT_RELAY_RESPONSE_HEADER_MISSING",
        message = "Relay HTTP response header is missing"
    )]
    RelayResponseHeaderMissing,
    #[api_status(
        http = 502,
        biz = 311140,
        code = "USER_CLIENT_UPDATE_CHECK_FAILED",
        message = "Client update check failed"
    )]
    UpdateCheckFailed,
    #[api_status(
        http = 409,
        biz = 311141,
        code = "USER_CLIENT_UPDATE_INSTALL_FAILED",
        message = "Client update could not be installed"
    )]
    UpdateInstallFailed,
    #[api_status(
        http = 426,
        biz = 311142,
        code = "USER_CLIENT_UPDATE_REQUIRED",
        message = "A required client update must be installed before routing requests"
    )]
    UpdateRequired,
    #[api_status(
        http = 503,
        biz = 311144,
        code = "USER_CLIENT_UPDATE_POLICY_PENDING",
        message = "Client update policy has not been verified yet. Retry shortly"
    )]
    UpdatePolicyPending,
    #[api_status(
        http = 502,
        biz = 311024,
        code = "USER_CLIENT_RELAY_RESPONSE_STATUS_MISSING",
        message = "Relay HTTP response status is missing"
    )]
    RelayResponseStatusMissing,
    #[api_status(
        http = 502,
        biz = 311025,
        code = "USER_CLIENT_RELAY_RESPONSE_STATUS_INVALID",
        message = "Relay HTTP response status is invalid"
    )]
    RelayResponseStatusInvalid,
    #[api_status(
        http = 502,
        biz = 311026,
        code = "USER_CLIENT_RELAY_CHUNK_SIZE_LINE_MISSING",
        message = "Relay chunked response size line is missing"
    )]
    RelayChunkSizeLineMissing,
    #[api_status(
        http = 502,
        biz = 311027,
        code = "USER_CLIENT_RELAY_CHUNK_SIZE_INVALID",
        message = "Relay chunked response size is invalid"
    )]
    RelayChunkSizeInvalid,
    #[api_status(
        http = 502,
        biz = 311028,
        code = "USER_CLIENT_RELAY_CHUNK_BODY_TRUNCATED",
        message = "Relay chunked response body is truncated"
    )]
    RelayChunkBodyTruncated,
    #[api_status(
        http = 504,
        biz = 311029,
        code = "USER_CLIENT_COMPLETION_INITIAL_FRAMES_TIMED_OUT",
        message = "Completion stream timed out before receiving its initial Relay frames"
    )]
    CompletionInitialFramesTimedOut,
    #[api_status(
        http = 502,
        biz = 311030,
        code = "USER_CLIENT_COMPLETION_INITIAL_STREAM_DISCONNECTED",
        message = "Completion stream disconnected before receiving its initial Relay frames"
    )]
    CompletionInitialStreamDisconnected,
    #[api_status(
        http = 502,
        biz = 311031,
        code = "USER_CLIENT_COMPLETION_FRAME_SEND_CHANNEL_CLOSED",
        message = "Completion frame could not be sent because the Relay stream channel is closed"
    )]
    CompletionFrameSendChannelClosed,
    #[api_status(
        http = 500,
        biz = 311032,
        code = "USER_CLIENT_COMPLETION_STREAM_CHANNEL_CAPACITY_INVALID",
        message = "Completion stream channel capacity is invalid"
    )]
    CompletionStreamChannelCapacityInvalid,
    #[api_status(
        http = 500,
        biz = 311033,
        code = "USER_CLIENT_COMPLETION_INITIAL_FRAME_SEND_CHANNEL_CLOSED",
        message = "Completion initial frame could not be queued because the stream channel closed"
    )]
    CompletionInitialFrameSendChannelClosed,
    #[api_status(
        http = 502,
        biz = 311034,
        code = "USER_CLIENT_REALTIME_FRAME_SEND_CHANNEL_CLOSED",
        message = "Realtime frame could not be sent because the Relay stream channel is closed"
    )]
    RealtimeFrameSendChannelClosed,
    #[api_status(
        http = 500,
        biz = 311035,
        code = "USER_CLIENT_REALTIME_STREAM_CHANNEL_CAPACITY_INVALID",
        message = "Realtime stream channel capacity is invalid"
    )]
    RealtimeStreamChannelCapacityInvalid,
    #[api_status(
        http = 500,
        biz = 311036,
        code = "USER_CLIENT_REALTIME_INITIAL_FRAME_SEND_CHANNEL_CLOSED",
        message = "Realtime initial frame could not be queued because the stream channel closed"
    )]
    RealtimeInitialFrameSendChannelClosed,
    #[api_status(
        http = 504,
        biz = 311037,
        code = "USER_CLIENT_REALTIME_INITIAL_FRAMES_TIMED_OUT",
        message = "Realtime stream timed out before receiving its initial Relay frames"
    )]
    RealtimeInitialFramesTimedOut,
    #[api_status(
        http = 502,
        biz = 311038,
        code = "USER_CLIENT_REALTIME_INITIAL_STREAM_DISCONNECTED",
        message = "Realtime stream disconnected before receiving its initial Relay frames"
    )]
    RealtimeInitialStreamDisconnected,
    #[api_status(
        http = 500,
        biz = 311039,
        code = "USER_CLIENT_SIDE_CHANNEL_EMPTY_RESPONSE_WRITE_FAILED",
        message = "Local side-channel empty response could not be written"
    )]
    SideChannelEmptyResponseWriteFailed,
    #[api_status(
        http = 500,
        biz = 311040,
        code = "USER_CLIENT_SIDE_CHANNEL_JSON_RESPONSE_WRITE_FAILED",
        message = "Local side-channel JSON response could not be written"
    )]
    SideChannelJsonResponseWriteFailed,
    #[api_status(
        http = 500,
        biz = 311041,
        code = "USER_CLIENT_COMPLETION_TRACEPARENT_CONSTRUCTION_FAILED",
        message = "Completion trace context could not be constructed from its request id"
    )]
    CompletionTraceparentConstructionFailed,
    #[api_status(
        http = 500,
        biz = 311042,
        code = "USER_CLIENT_REALTIME_TRACEPARENT_CONSTRUCTION_FAILED",
        message = "Realtime trace context could not be constructed from its request id"
    )]
    RealtimeTraceparentConstructionFailed,
    #[api_status(
        http = 502,
        biz = 311043,
        code = "USER_CLIENT_USAGE_RECEIPT_FAILURE_ERROR_CODE_MISSING",
        message = "Failed usage receipt is missing errorCode"
    )]
    UsageReceiptFailureErrorCodeMissing,
    #[api_status(
        http = 502,
        biz = 311044,
        code = "USER_CLIENT_USAGE_RECEIPT_FAILURE_BIZ_CODE_MISSING",
        message = "Failed usage receipt is missing bizCode"
    )]
    UsageReceiptFailureBizCodeMissing,
    #[api_status(
        http = 502,
        biz = 311045,
        code = "USER_CLIENT_USAGE_RECEIPT_FAILURE_HTTP_CODE_MISSING",
        message = "Failed usage receipt is missing httpCode"
    )]
    UsageReceiptFailureHttpCodeMissing,
    #[api_status(
        http = 502,
        biz = 311046,
        code = "USER_CLIENT_USAGE_RECEIPT_FAILURE_MESSAGE_MISSING",
        message = "Failed usage receipt is missing message"
    )]
    UsageReceiptFailureMessageMissing,
    #[api_status(
        http = 500,
        biz = 311051,
        code = "USER_CLIENT_USAGE_RECEIPT_FAILURE_IDENTITY_CONSTRUCTION_FAILED",
        message = "Validated usage receipt error identity could not be constructed"
    )]
    UsageReceiptFailureIdentityConstructionFailed,
    #[api_status(
        http = 500,
        biz = 311052,
        code = "USER_CLIENT_COMPLETION_OUTBOUND_FRAME_KIND_INVALID",
        message = "Completion outbound frame kind is invalid"
    )]
    CompletionOutboundFrameKindInvalid,
    #[api_status(
        http = 500,
        biz = 311053,
        code = "USER_CLIENT_COMPLETION_OUTBOUND_FRAME_PAYLOAD_MISSING",
        message = "Completion outbound frame payload is missing"
    )]
    CompletionOutboundFramePayloadMissing,
    #[api_status(
        http = 500,
        biz = 311054,
        code = "USER_CLIENT_REALTIME_OUTBOUND_FRAME_KIND_INVALID",
        message = "Realtime outbound frame kind is invalid"
    )]
    RealtimeOutboundFrameKindInvalid,
    #[api_status(
        http = 502,
        biz = 311055,
        code = "USER_CLIENT_RELAY_AUTHENTICATED_USER_ID_MISSING",
        message = "Relay did not return an authenticated User Client identity"
    )]
    RelayAuthenticatedUserIdMissing,
    #[api_status(
        http = 500,
        biz = 311056,
        code = "USER_CLIENT_WEB_SESSION_TOKEN_GENERATION_FAILED",
        message = "User Client browser session token could not be generated"
    )]
    WebSessionTokenGenerationFailed,
    #[api_status(
        http = 500,
        biz = 311057,
        code = "USER_CLIENT_DATABASE_INITIALIZATION_FAILED",
        message = "User Client database could not be initialized"
    )]
    UserDatabaseInitializationFailed,
    #[api_status(
        http = 500,
        biz = 311058,
        code = "USER_CLIENT_DATABASE_OPERATION_FAILED",
        message = "User Client database operation failed"
    )]
    UserDatabaseOperationFailed,
}

#[derive(Debug, Clone)]
pub struct UserClientError {
    request_id: Option<String>,
    status: UserClientApiStatus,
    message: Option<String>,
    local_identity: Option<FailureRecord>,
    remote_error: Option<Box<RemoteErrorIdentity>>,
    source: Option<Arc<dyn Error + Send + Sync>>,
    causes: Vec<FailureRecord>,
    response_write: Option<(u16, bool)>,
}

impl UserClientError {
    pub(crate) fn from_relay_error(
        remote_error: Option<RemoteErrorIdentity>,
        message: impl Into<String>,
    ) -> Self {
        let message = message.into();
        let Some(remote_error) = remote_error else {
            return Self::new(
                UserClientApiStatus::RelayRemoteErrorIdentityMissing,
                message,
            );
        };
        Self::new(UserClientApiStatus::RelayRemoteRequestRejected, message)
            .with_remote_error(Some(remote_error))
    }

    pub(crate) fn new(status: UserClientApiStatus, message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            request_id: None,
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
            response_write: None,
        }
    }

    pub(crate) fn with_request_id(mut self, request_id: &str) -> Self {
        self.request_id = Some(request_id.to_string());
        self
    }

    pub(crate) fn with_diagnostic_context(mut self, context: &str) -> Self {
        self.message = Some(format!("{context}: {}", self.diagnostic_message()));
        self
    }

    pub(crate) fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }

    pub(crate) fn with_remote_error(mut self, remote_error: Option<RemoteErrorIdentity>) -> Self {
        self.remote_error = remote_error.map(Box::new);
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

    pub(crate) fn with_response_write_failure(
        mut self,
        intended_status: u16,
        peer_disconnect: bool,
    ) -> Self {
        self.response_write = Some((intended_status, peer_disconnect));
        self
    }

    pub(crate) fn is_response_write_failure(&self) -> bool {
        self.response_write.is_some()
    }

    pub(crate) fn is_downstream_disconnect(&self) -> bool {
        self.response_write
            .is_some_and(|(_, disconnected)| disconnected)
    }

    pub(crate) fn diagnostic_evidence(&self) -> String {
        let mut evidence = self.diagnostic_message().to_string();
        if let Some((status, disconnected)) = self.response_write {
            evidence.push_str(&format!(
                "\nresponseDelivery={}; intendedHttpStatus={status}; deliveryConfirmed=false",
                if disconnected {
                    "peer_disconnected"
                } else {
                    "write_failed"
                }
            ));
        }
        evidence
    }

    pub(crate) fn has_remote_biz_code(&self, remote_biz_code: i32) -> bool {
        self.remote_error
            .as_deref()
            .map(RemoteErrorIdentity::biz_code)
            == Some(remote_biz_code)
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

impl Display for UserClientError {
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

impl Error for UserClientError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn Error + 'static))
    }
}

impl ErrorContract for UserClientError {
    fn identity(&self) -> RemoteErrorIdentity {
        if let Some(remote) = self.remote_error() {
            return remote.clone();
        }
        if let Some(local) = &self.local_identity {
            return local.identity.clone();
        }
        self.status.descriptor_value().identity()
    }

    fn parameters(&self) -> primerouter_error_contract::ErrorParameters {
        self.failure_record().params
    }

    fn failure_record(&self) -> FailureRecord {
        let mut record = if self.remote_error().is_some() {
            let mut remote = FailureRecord::new(self.identity());
            if let Some(local) = &self.local_identity {
                remote.causes.push(local.clone());
            }
            remote
        } else {
            self.local_identity
                .clone()
                .unwrap_or_else(|| FailureRecord::new(self.identity()))
        };
        for cause in &self.causes {
            if cause.identity == record.identity {
                record.params.extend(cause.params.clone());
            }
        }
        record.causes.extend(self.causes.clone());
        record.context(OperationContext::new(self.status.error_code()))
    }
}
