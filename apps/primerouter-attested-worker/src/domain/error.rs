use super::error_classifier::{
    ClassifiedFailure, QuotaWindowSnapshot, UpstreamFailureDecision, classify_api_status,
};
use primerouter_error_contract::{
    ApiStatus, ErrorCause, ErrorContract, FailureRecord, OperationContext, RemoteErrorIdentity,
};
use primerouter_transport::error::{TransportError, TransportErrorCode};
use primerouter_trust::UsageReceiptTransport;
use std::fmt;

mod fingerprint_diagnostic;

pub type AttestedWorkerResult<T> = Result<T, AttestedWorkerError>;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum AttestedWorkerErrorKind {
    InvalidArgument,
    NotFound,
    FailedPrecondition,
    Unauthenticated,
    PermissionDenied,
    ResourceExhausted,
    Unavailable,
    Internal,
}

impl AttestedWorkerErrorKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::InvalidArgument => "INVALID_ARGUMENT",
            Self::NotFound => "NOT_FOUND",
            Self::FailedPrecondition => "FAILED_PRECONDITION",
            Self::Unauthenticated => "UNAUTHENTICATED",
            Self::PermissionDenied => "PERMISSION_DENIED",
            Self::ResourceExhausted => "RESOURCE_EXHAUSTED",
            Self::Unavailable => "UNAVAILABLE",
            Self::Internal => "INTERNAL",
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, ApiStatus)]
pub enum AttestedWorkerRuntimeStatus {
    #[api_status(
        http = 500,
        biz = 331001,
        code = "ATTESTED_WORKER_TEE_PROFILE_PARSE_FAILED",
        message = "Worker TEE profile could not be parsed"
    )]
    TeeProfileParseFailed,
    #[api_status(
        http = 500,
        biz = 331003,
        code = "ATTESTED_WORKER_SYSTEM_TIME_READ_FAILED",
        message = "Worker system time could not be read"
    )]
    SystemTimeReadFailed,
    #[api_status(
        http = 503,
        biz = 331005,
        code = "ATTESTED_WORKER_INTERNAL_GRPC_SERVER_OPEN_FAILED",
        message = "Worker internal gRPC server could not be opened"
    )]
    InternalGrpcServerOpenFailed,
    #[api_status(
        http = 503,
        biz = 331007,
        code = "ATTESTED_WORKER_PARTNER_ACCOUNT_IDENTITY_RESOLUTION_FAILED",
        message = "Partner account identity could not be resolved"
    )]
    PartnerAccountIdentityResolutionFailed,
    #[api_status(
        http = 500,
        biz = 331008,
        code = "ATTESTED_WORKER_ACCOUNT_PROBE_CLOCK_READ_FAILED",
        message = "Account probe start time could not be read"
    )]
    AccountProbeClockReadFailed,
    #[api_status(
        http = 500,
        biz = 331009,
        code = "ATTESTED_WORKER_CREDENTIAL_BINDING_SERIALIZATION_FAILED",
        message = "Credential binding could not be serialized"
    )]
    CredentialBindingSerializationFailed,
    #[api_status(
        http = 500,
        biz = 331010,
        code = "ATTESTED_WORKER_UPSTREAM_AUTHORIZATION_HEADER_INVALID",
        message = "Upstream authorization header is invalid"
    )]
    UpstreamAuthorizationHeaderInvalid,
    #[api_status(
        http = 500,
        biz = 331011,
        code = "ATTESTED_WORKER_UPSTREAM_HEADER_INVALID",
        message = "Upstream request header is invalid"
    )]
    UpstreamHeaderInvalid,
    #[api_status(
        http = 500,
        biz = 331012,
        code = "ATTESTED_WORKER_UPSTREAM_JSON_REQUEST_SERIALIZATION_FAILED",
        message = "Upstream JSON request could not be serialized"
    )]
    UpstreamJsonRequestSerializationFailed,
    #[api_status(
        http = 500,
        biz = 331017,
        code = "ATTESTED_WORKER_ATTESTATION_SERIALIZATION_FAILED",
        message = "Worker attestation document could not be serialized"
    )]
    WorkerAttestationSerializationFailed,
    #[api_status(
        http = 500,
        biz = 331018,
        code = "ATTESTED_WORKER_PARTNER_E2EE_ATTESTATION_DOCUMENT_SERIALIZATION_FAILED",
        message = "Partner E2EE attestation document could not be serialized"
    )]
    PartnerE2eeAttestationDocumentSerializationFailed,
    #[api_status(
        http = 500,
        biz = 331019,
        code = "ATTESTED_WORKER_PARTNER_E2EE_ATTESTATION_TRANSCRIPT_SERIALIZATION_FAILED",
        message = "Partner E2EE attestation transcript could not be serialized"
    )]
    PartnerE2eeAttestationTranscriptSerializationFailed,

    #[api_status(
        http = 503,
        biz = 331022,
        code = "ATTESTED_WORKER_COMPLETION_GRPC_STREAM_READ_FAILED",
        message = "Completion gRPC request stream could not be read"
    )]
    CompletionGrpcStreamReadFailed,
    #[api_status(
        http = 503,
        biz = 331023,
        code = "ATTESTED_WORKER_COMPLETION_SESSION_OPEN_FAILED",
        message = "Encrypted completion session could not be opened"
    )]
    CompletionSessionOpenFailed,
    #[api_status(
        http = 503,
        biz = 331024,
        code = "ATTESTED_WORKER_COMPLETION_RESPONSE_CHANNEL_CLOSED",
        message = "Completion response channel closed before startup"
    )]
    CompletionResponseChannelClosed,
    #[api_status(
        http = 503,
        biz = 331026,
        code = "ATTESTED_WORKER_COMPLETION_RETRY_REQUEST_WRITE_FAILED",
        message = "Completion account retry request could not be sent"
    )]
    CompletionRetryRequestWriteFailed,
    #[api_status(
        http = 503,
        biz = 331027,
        code = "ATTESTED_WORKER_COMPLETION_RETRY_SELECTION_TIMED_OUT",
        message = "Relay did not select a retry account before the deadline"
    )]
    CompletionRetrySelectionTimedOut,
    #[api_status(
        http = 503,
        biz = 331028,
        code = "ATTESTED_WORKER_COMPLETION_RETRY_SELECTION_CLOSED",
        message = "Relay closed the completion request before selecting a retry account"
    )]
    CompletionRetrySelectionClosed,
    #[api_status(
        http = 500,
        biz = 331029,
        code = "ATTESTED_WORKER_COMPLETION_RESPONSE_FRAGMENT_TOO_LARGE",
        message = "Completion response fragment exceeds the encrypted payload limit"
    )]
    CompletionResponseFragmentTooLarge,
    #[api_status(
        http = 500,
        biz = 331030,
        code = "ATTESTED_WORKER_COMPLETION_PAYLOAD_SERIALIZATION_FAILED",
        message = "Completion payload could not be serialized"
    )]
    CompletionPayloadSerializationFailed,
    #[api_status(
        http = 500,
        biz = 331031,
        code = "ATTESTED_WORKER_COMPLETION_PAYLOAD_ENCRYPTION_FAILED",
        message = "Completion payload encryption failed"
    )]
    CompletionPayloadEncryptionFailed,
    #[api_status(
        http = 500,
        biz = 331032,
        code = "ATTESTED_WORKER_COMPLETION_RESPONSE_MEASUREMENT_FAILED",
        message = "Completion response size measurement failed"
    )]
    CompletionResponseMeasurementFailed,
    #[api_status(
        http = 500,
        biz = 331033,
        code = "ATTESTED_WORKER_COMPLETION_USAGE_RECEIPT_SERIALIZATION_FAILED",
        message = "Completion usage receipt could not be serialized"
    )]
    CompletionUsageReceiptSerializationFailed,
    #[api_status(
        http = 503,
        biz = 331034,
        code = "ATTESTED_WORKER_REALTIME_GRPC_FRAME_READ_FAILED",
        message = "Realtime gRPC frame could not be read"
    )]
    RealtimeGrpcFrameReadFailed,
    #[api_status(
        http = 503,
        biz = 331035,
        code = "ATTESTED_WORKER_REALTIME_GRPC_FRAME_WRITE_FAILED",
        message = "Realtime gRPC frame could not be written"
    )]
    RealtimeGrpcFrameWriteFailed,
    #[api_status(
        http = 503,
        biz = 331036,
        code = "ATTESTED_WORKER_REALTIME_START_FRAME_READ_FAILED",
        message = "Realtime start frame could not be read"
    )]
    RealtimeStartFrameReadFailed,
    #[api_status(
        http = 503,
        biz = 331037,
        code = "ATTESTED_WORKER_REALTIME_SESSION_START_FRAME_WRITE_FAILED",
        message = "Realtime session-start frame could not be sent"
    )]
    RealtimeSessionStartFrameWriteFailed,
    #[api_status(
        http = 503,
        biz = 331038,
        code = "ATTESTED_WORKER_REALTIME_START_METADATA_READ_FAILED",
        message = "Realtime start metadata frame could not be read"
    )]
    RealtimeStartMetadataReadFailed,
    #[api_status(
        http = 500,
        biz = 331039,
        code = "ATTESTED_WORKER_REALTIME_START_METADATA_DECRYPT_FAILED",
        message = "Realtime start metadata could not be decrypted"
    )]
    RealtimeStartMetadataDecryptFailed,
    #[api_status(
        http = 503,
        biz = 331040,
        code = "ATTESTED_WORKER_REALTIME_CLIENT_FRAME_READ_FAILED",
        message = "Realtime client frame could not be read"
    )]
    RealtimeClientFrameReadFailed,
    #[api_status(
        http = 500,
        biz = 331041,
        code = "ATTESTED_WORKER_REALTIME_CLIENT_FRAME_DECRYPT_FAILED",
        message = "Realtime client frame could not be decrypted"
    )]
    RealtimeClientFrameDecryptFailed,
    #[api_status(
        http = 503,
        biz = 331042,
        code = "ATTESTED_WORKER_REALTIME_PING_CLOSE_FRAME_WRITE_FAILED",
        message = "Realtime ping failure close frame could not be sent"
    )]
    RealtimePingCloseFrameWriteFailed,
    #[api_status(
        http = 503,
        biz = 331043,
        code = "ATTESTED_WORKER_REALTIME_CLOSE_FRAME_WRITE_FAILED",
        message = "Realtime close frame could not be sent"
    )]
    RealtimeCloseFrameWriteFailed,
    #[api_status(
        http = 503,
        biz = 331044,
        code = "ATTESTED_WORKER_REALTIME_INVALID_QUEUED_MESSAGE_CLOSE_FRAME_WRITE_FAILED",
        message = "Invalid queued realtime message close frame could not be sent"
    )]
    RealtimeInvalidQueuedMessageCloseFrameWriteFailed,
    #[api_status(
        http = 503,
        biz = 331045,
        code = "ATTESTED_WORKER_REALTIME_QUEUED_PREFLIGHT_CLOSE_FRAME_WRITE_FAILED",
        message = "Queued realtime preflight close frame could not be sent"
    )]
    RealtimeQueuedPreflightCloseFrameWriteFailed,
    #[api_status(
        http = 503,
        biz = 331046,
        code = "ATTESTED_WORKER_REALTIME_UPSTREAM_ERROR_CLOSE_FRAME_WRITE_FAILED",
        message = "Realtime upstream error close frame could not be sent"
    )]
    RealtimeUpstreamErrorCloseFrameWriteFailed,
    #[api_status(
        http = 500,
        biz = 331047,
        code = "ATTESTED_WORKER_REALTIME_WORKER_FRAME_ENCRYPT_FAILED",
        message = "Realtime worker frame encryption failed"
    )]
    RealtimeWorkerFrameEncryptFailed,
    #[api_status(
        http = 503,
        biz = 331048,
        code = "ATTESTED_WORKER_REALTIME_WORKER_FRAME_WRITE_FAILED",
        message = "Realtime worker frame could not be sent"
    )]
    RealtimeWorkerFrameWriteFailed,
    #[api_status(
        http = 503,
        biz = 331049,
        code = "ATTESTED_WORKER_REALTIME_FAILURE_RECEIPT_WRITE_FAILED",
        message = "Realtime failure receipt could not be sent"
    )]
    RealtimeFailureReceiptWriteFailed,

    #[api_status(
        http = 500,
        biz = 331056,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_AUTHORIZATION_HEADER_INVALID",
        message = "OpenAI Responses WebSocket authorization header is invalid"
    )]
    OpenAiResponsesWebSocketAuthorizationHeaderInvalid,
    #[api_status(
        http = 500,
        biz = 331057,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_TURN_STATE_HEADER_INVALID",
        message = "OpenAI Responses WebSocket turn-state header is invalid"
    )]
    OpenAiResponsesWebSocketTurnStateHeaderInvalid,
    #[api_status(
        http = 500,
        biz = 331058,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_FORWARDED_HEADER_INVALID",
        message = "OpenAI Responses WebSocket forwarded header is invalid"
    )]
    OpenAiResponsesWebSocketForwardedHeaderInvalid,
    #[api_status(
        http = 500,
        biz = 331059,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_FINGERPRINT_HEADER_INVALID",
        message = "OpenAI Responses WebSocket fingerprint header is invalid"
    )]
    OpenAiResponsesWebSocketFingerprintHeaderInvalid,
    #[api_status(
        http = 500,
        biz = 331064,
        code = "ATTESTED_WORKER_EXECUTED_OPERATION_SERIALIZATION_FAILED",
        message = "Executed upstream operation could not be serialized"
    )]
    ExecutedOperationSerializationFailed,
    #[api_status(
        http = 500,
        biz = 331065,
        code = "ATTESTED_WORKER_COMPLETION_HEADER_COUNT_OVERFLOW",
        message = "Completion response header count exceeds the supported range"
    )]
    CompletionHeaderCountOverflow,
    #[api_status(
        http = 500,
        biz = 331066,
        code = "ATTESTED_WORKER_NOISE_KEYPAIR_INITIALIZATION_FAILED",
        message = "Worker Noise keypair could not be initialized"
    )]
    WorkerNoiseKeypairInitializationFailed,
    #[api_status(
        http = 500,
        biz = 331067,
        code = "ATTESTED_WORKER_USAGE_SIGNING_PUBLIC_KEY_DERIVATION_FAILED",
        message = "Usage signing public key could not be derived"
    )]
    UsageSigningPublicKeyDerivationFailed,
    #[api_status(
        http = 400,
        biz = 331068,
        code = "ATTESTED_WORKER_COMPLETION_NOISE_SESSION_HANDSHAKE_FAILED",
        message = "Completion Noise session handshake failed"
    )]
    CompletionNoiseSessionHandshakeFailed,
    #[api_status(
        http = 400,
        biz = 331069,
        code = "ATTESTED_WORKER_REALTIME_NOISE_SESSION_HANDSHAKE_FAILED",
        message = "Realtime Noise session handshake failed"
    )]
    RealtimeNoiseSessionHandshakeFailed,
    #[api_status(
        http = 400,
        biz = 331070,
        code = "ATTESTED_WORKER_COMPLETION_START_METADATA_DECRYPTION_FAILED",
        message = "Completion start metadata could not be decrypted"
    )]
    CompletionStartMetadataDecryptionFailed,
    #[api_status(
        http = 400,
        biz = 331071,
        code = "ATTESTED_WORKER_COMPLETION_START_CHUNK_DECRYPTION_FAILED",
        message = "Completion start chunk could not be decrypted"
    )]
    CompletionStartChunkDecryptionFailed,
    #[api_status(
        http = 400,
        biz = 331072,
        code = "ATTESTED_WORKER_COMPLETION_START_METADATA_JSON_INVALID",
        message = "Completion start metadata JSON is invalid"
    )]
    CompletionStartMetadataJsonInvalid,
    #[api_status(
        http = 400,
        biz = 331073,
        code = "ATTESTED_WORKER_COMPLETION_REQUEST_BODY_UTF8_INVALID",
        message = "Completion JSON request body is not valid UTF-8"
    )]
    CompletionRequestBodyUtf8Invalid,
    #[api_status(
        http = 400,
        biz = 331074,
        code = "ATTESTED_WORKER_SEALED_PAYLOAD_OPEN_FAILED",
        message = "Sealed worker payload could not be opened"
    )]
    SealedWorkerPayloadOpenFailed,
    #[api_status(
        http = 500,
        biz = 331075,
        code = "ATTESTED_WORKER_COMPLETION_PARTS_ENCRYPTION_FAILED",
        message = "Completion response parts could not be encrypted"
    )]
    CompletionPartsEncryptionFailed,
    #[api_status(
        http = 500,
        biz = 331076,
        code = "ATTESTED_WORKER_USAGE_RECEIPT_JSON_SERIALIZATION_FAILED",
        message = "Signed usage receipt JSON could not be serialized"
    )]
    UsageReceiptJsonSerializationFailed,
    #[api_status(
        http = 500,
        biz = 331077,
        code = "ATTESTED_WORKER_USAGE_RECEIPT_SIGNING_FAILED",
        message = "Usage receipt could not be signed"
    )]
    UsageReceiptSigningFailed,
    #[api_status(
        http = 400,
        biz = 331078,
        code = "ATTESTED_WORKER_COMPLETION_BODY_CHUNK_DECRYPTION_FAILED",
        message = "Completion request body chunk could not be decrypted"
    )]
    CompletionBodyChunkDecryptionFailed,
    #[api_status(
        http = 400,
        biz = 331093,
        code = "ATTESTED_WORKER_SNP_REPORT_DATA_BUILD_FAILED",
        message = "SEV-SNP worker report data could not be built"
    )]
    SevSnpWorkerReportDataBuildFailed,
    #[api_status(
        http = 500,
        biz = 331094,
        code = "ATTESTED_WORKER_SNP_ATTESTATION_DOCUMENT_BUILD_FAILED",
        message = "SEV-SNP worker attestation document could not be built"
    )]
    SevSnpWorkerDocumentBuildFailed,
    #[api_status(
        http = 500,
        biz = 331095,
        code = "ATTESTED_WORKER_SNP_PARTNER_PUBLIC_KEY_ENCODING_INVALID",
        message = "SEV-SNP partner E2EE public-key encoding is invalid"
    )]
    SevSnpPartnerPublicKeyEncodingInvalid,
    #[api_status(
        http = 400,
        biz = 331096,
        code = "ATTESTED_WORKER_SNP_PARTNER_REPORT_DATA_BUILD_FAILED",
        message = "SEV-SNP partner E2EE report data could not be built"
    )]
    SevSnpPartnerReportDataBuildFailed,
    #[api_status(
        http = 500,
        biz = 331097,
        code = "ATTESTED_WORKER_SNP_PARTNER_ATTESTATION_DOCUMENT_BUILD_FAILED",
        message = "SEV-SNP partner E2EE attestation document could not be built"
    )]
    SevSnpPartnerDocumentBuildFailed,

    #[api_status(
        http = 500,
        biz = 331101,
        code = "ATTESTED_WORKER_PARTNER_ATTESTATION_PUBLIC_KEY_ENCODING_INVALID",
        message = "Partner E2EE attestation public-key encoding is invalid"
    )]
    PartnerAttestationPublicKeyEncodingInvalid,

    #[api_status(
        http = 500,
        biz = 331103,
        code = "ATTESTED_WORKER_CLAUDE_REQUEST_WIRE_SERIALIZATION_FAILED",
        message = "Claude request wire body could not be serialized"
    )]
    ClaudeRequestWireSerializationFailed,
    #[api_status(
        http = 500,
        biz = 331104,
        code = "ATTESTED_WORKER_CLAUDE_SIGNATURE_RETRY_WIRE_SERIALIZATION_FAILED",
        message = "Claude signature-retry wire body could not be serialized"
    )]
    ClaudeSignatureRetryWireSerializationFailed,
    #[api_status(
        http = 500,
        biz = 331105,
        code = "ATTESTED_WORKER_CLAUDE_TOOL_SIGNATURE_RETRY_WIRE_SERIALIZATION_FAILED",
        message = "Claude tool-signature retry wire body could not be serialized"
    )]
    ClaudeToolSignatureRetryWireSerializationFailed,
    #[api_status(
        http = 400,
        biz = 331106,
        code = "ATTESTED_WORKER_CLAUDE_REQUEST_JSON_INVALID",
        message = "Claude request JSON is invalid"
    )]
    ClaudeRequestJsonInvalid,
    #[api_status(
        http = 400,
        biz = 331107,
        code = "ATTESTED_WORKER_COMPLETION_ADAPTER_SOURCE_BODY_JSON_INVALID",
        message = "Completion adapter source request JSON is invalid"
    )]
    CompletionAdapterSourceBodyJsonInvalid,
    #[api_status(
        http = 500,
        biz = 331108,
        code = "ATTESTED_WORKER_COMPLETION_ADAPTER_UPSTREAM_BODY_SERIALIZATION_FAILED",
        message = "Adapted upstream request body could not be serialized"
    )]
    CompletionAdapterUpstreamBodySerializationFailed,
    #[api_status(
        http = 400,
        biz = 331109,
        code = "ATTESTED_WORKER_COMPLETION_REASONING_BODY_JSON_INVALID",
        message = "Completion reasoning request JSON is invalid"
    )]
    CompletionReasoningBodyJsonInvalid,
    #[api_status(
        http = 502,
        biz = 331112,
        code = "ATTESTED_WORKER_COMPLETION_ADAPTER_RESPONSE_UTF8_INVALID",
        message = "Adapted completion response is not valid UTF-8"
    )]
    CompletionAdapterResponseUtf8Invalid,
    #[api_status(
        http = 502,
        biz = 331620,
        code = "ATTESTED_WORKER_COMPLETION_ADAPTER_RESPONSE_SHAPE_INVALID",
        message = "Upstream completion response does not match its selected protocol"
    )]
    CompletionAdapterResponseShapeInvalid,
    #[api_status(
        http = 400,
        biz = 331113,
        code = "ATTESTED_WORKER_COMPLETION_HISTORY_BODY_JSON_INVALID",
        message = "Completion history request JSON is invalid"
    )]
    CompletionHistoryBodyJsonInvalid,
    #[api_status(
        http = 500,
        biz = 331114,
        code = "ATTESTED_WORKER_COMPLETION_HISTORY_BODY_SERIALIZATION_FAILED",
        message = "Completion request with response history could not be serialized"
    )]
    CompletionHistoryBodySerializationFailed,
    #[api_status(
        http = 502,
        biz = 331115,
        code = "ATTESTED_WORKER_COMPLETION_ADAPTER_SSE_DATA_SERIALIZATION_FAILED",
        message = "Adapted completion SSE data could not be serialized"
    )]
    CompletionAdapterSseDataSerializationFailed,
    #[api_status(
        http = 502,
        biz = 331116,
        code = "ATTESTED_WORKER_RESPONSES_TO_ANTHROPIC_SERIALIZATION_FAILED",
        message = "OpenAI Responses output could not be serialized as Anthropic Messages"
    )]
    ResponsesToAnthropicSerializationFailed,
    #[api_status(
        http = 502,
        biz = 331117,
        code = "ATTESTED_WORKER_RESPONSES_TO_CHAT_SERIALIZATION_FAILED",
        message = "OpenAI Responses output could not be serialized as Chat Completions"
    )]
    ResponsesToChatSerializationFailed,
    #[api_status(
        http = 502,
        biz = 331118,
        code = "ATTESTED_WORKER_ANTHROPIC_TO_RESPONSES_SERIALIZATION_FAILED",
        message = "Anthropic Messages output could not be serialized as OpenAI Responses"
    )]
    AnthropicToResponsesSerializationFailed,
    #[api_status(
        http = 502,
        biz = 331119,
        code = "ATTESTED_WORKER_COMPLETION_ADAPTER_SSE_EVENT_UTF8_INVALID",
        message = "Upstream completion SSE event is not valid UTF-8"
    )]
    CompletionAdapterSseEventUtf8Invalid,
    #[api_status(
        http = 502,
        biz = 331120,
        code = "ATTESTED_WORKER_COMPLETION_ADAPTER_PENDING_SSE_UTF8_INVALID",
        message = "Pending upstream completion SSE data is not valid UTF-8"
    )]
    CompletionAdapterPendingSseUtf8Invalid,
    #[api_status(
        http = 502,
        biz = 331121,
        code = "ATTESTED_WORKER_OPENAI_MODELS_RESPONSE_SERIALIZATION_FAILED",
        message = "OpenAI models response could not be serialized"
    )]
    OpenAiModelsResponseSerializationFailed,
    #[api_status(
        http = 502,
        biz = 331122,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_BINARY_UTF8_INVALID",
        message = "OpenAI Responses WebSocket binary message is not valid UTF-8"
    )]
    OpenAiResponsesWebSocketBinaryUtf8Invalid,
    #[api_status(
        http = 400,
        biz = 331123,
        code = "ATTESTED_WORKER_OPENAI_MULTIPART_HEADERS_UTF8_INVALID",
        message = "OpenAI multipart part headers are not valid UTF-8"
    )]
    OpenAiMultipartHeadersUtf8Invalid,
    #[api_status(
        http = 400,
        biz = 331124,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_REQUEST_JSON_INVALID",
        message = "OpenAI Responses request JSON is invalid"
    )]
    OpenAiResponsesRequestJsonInvalid,
    #[api_status(
        http = 400,
        biz = 331125,
        code = "ATTESTED_WORKER_OPENAI_RAW_BODY_BASE64_INVALID",
        message = "OpenAI raw request body Base64 encoding is invalid"
    )]
    OpenAiRawBodyBase64Invalid,
    #[api_status(
        http = 502,
        biz = 331127,
        code = "ATTESTED_WORKER_UPSTREAM_RESPONSE_BODY_TEXT_DECODE_FAILED",
        message = "Upstream response body text could not be decoded"
    )]
    UpstreamResponseBodyTextDecodeFailed,
    #[api_status(
        http = 500,
        biz = 331128,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_REQUEST_SERIALIZATION_FAILED",
        message = "OpenAI Responses WebSocket request could not be serialized"
    )]
    OpenAiResponsesWebSocketRequestSerializationFailed,
    #[api_status(
        http = 502,
        biz = 331129,
        code = "ATTESTED_WORKER_OPENAI_RESPONSE_ADAPTATION_FAILED",
        message = "OpenAI response could not be adapted to the requested protocol"
    )]
    OpenAiResponseAdaptationFailed,
    #[api_status(
        http = 502,
        biz = 331130,
        code = "ATTESTED_WORKER_CLAUDE_RESPONSE_ADAPTATION_FAILED",
        message = "Claude response could not be adapted to the requested protocol"
    )]
    ClaudeResponseAdaptationFailed,
    #[api_status(
        http = 502,
        biz = 331131,
        code = "ATTESTED_WORKER_OPENAI_STREAM_ADAPTATION_FAILED",
        message = "OpenAI response stream could not be adapted to the requested protocol"
    )]
    OpenAiStreamAdaptationFailed,
    #[api_status(
        http = 502,
        biz = 331132,
        code = "ATTESTED_WORKER_CLAUDE_STREAM_ADAPTATION_FAILED",
        message = "Claude response stream could not be adapted to the requested protocol"
    )]
    ClaudeStreamAdaptationFailed,
    #[api_status(
        http = 502,
        biz = 331133,
        code = "ATTESTED_WORKER_EGRESS_PRIMARY_ENDPOINT_REJECTED",
        message = "Primary egress observation endpoint rejected the request"
    )]
    EgressPrimaryEndpointRejected,
    #[api_status(
        http = 502,
        biz = 331134,
        code = "ATTESTED_WORKER_EGRESS_PRIMARY_REQUEST_FAILED",
        message = "Primary egress observation request failed"
    )]
    EgressPrimaryRequestFailed,
    #[api_status(
        http = 502,
        biz = 331135,
        code = "ATTESTED_WORKER_EGRESS_FALLBACK_ENDPOINT_REJECTED",
        message = "Fallback egress observation endpoint rejected the request"
    )]
    EgressFallbackEndpointRejected,
    #[api_status(
        http = 502,
        biz = 331136,
        code = "ATTESTED_WORKER_EGRESS_FALLBACK_REQUEST_FAILED",
        message = "Fallback egress observation request failed"
    )]
    EgressFallbackRequestFailed,
    #[api_status(
        http = 502,
        biz = 331137,
        code = "ATTESTED_WORKER_OPENAI_MODELS_RESPONSE_JSON_INVALID",
        message = "OpenAI models response is not valid JSON"
    )]
    OpenAiModelsResponseJsonInvalid,
    #[api_status(
        http = 502,
        biz = 331138,
        code = "ATTESTED_WORKER_OPENAI_MODELS_RESPONSE_SHAPE_INVALID",
        message = "OpenAI models response has an invalid shape"
    )]
    OpenAiModelsResponseShapeInvalid,
    #[api_status(
        http = 502,
        biz = 331139,
        code = "ATTESTED_WORKER_OPENAI_MODELS_RESPONSE_EMPTY",
        message = "OpenAI models response contains no usable models"
    )]
    OpenAiModelsResponseEmpty,
    #[api_status(
        http = 502,
        biz = 331140,
        code = "ATTESTED_WORKER_UPSTREAM_STREAM_INCOMPLETE",
        message = "Upstream stream ended before a terminal event"
    )]
    UpstreamStreamIncomplete,
    #[api_status(
        http = 500,
        biz = 331141,
        code = "ATTESTED_WORKER_USAGE_OUTCOME_MISSING",
        message = "Completion ended without a recorded usage outcome"
    )]
    UsageOutcomeMissing,
    #[api_status(
        http = 502,
        biz = 331142,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_RESULT_FRAME_INVALID",
        message = "Partner upstream connect result frame is invalid"
    )]
    PartnerUpstreamConnectResultFrameInvalid,
    #[api_status(
        http = 502,
        biz = 331144,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FAILURE_IDENTITY_MISSING",
        message = "Partner upstream connect failure identity is missing"
    )]
    PartnerUpstreamConnectFailureIdentityMissing,
    #[api_status(
        http = 502,
        biz = 331145,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FAILURE_MESSAGE_MISSING",
        message = "Partner upstream connect failure message is missing"
    )]
    PartnerUpstreamConnectFailureMessageMissing,
    #[api_status(
        http = 502,
        biz = 331146,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_SUCCESS_PIPE_ID_MISSING",
        message = "Partner upstream successful connect result is missing pipe id"
    )]
    PartnerUpstreamConnectSuccessPipeIdMissing,
    #[api_status(
        http = 502,
        biz = 331147,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FAILURE_ERROR_CODE_INVALID",
        message = "Partner upstream connect failure errorCode is invalid"
    )]
    PartnerUpstreamConnectFailureErrorCodeInvalid,
    #[api_status(
        http = 502,
        biz = 331148,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FAILURE_MESSAGE_INVALID",
        message = "Partner upstream connect failure message is invalid"
    )]
    PartnerUpstreamConnectFailureMessageInvalid,
    #[api_status(
        http = 502,
        biz = 331149,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_SUCCESS_PIPE_ID_INVALID",
        message = "Partner upstream successful connect result pipe id is invalid"
    )]
    PartnerUpstreamConnectSuccessPipeIdInvalid,
    #[api_status(
        http = 502,
        biz = 331152,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CLOSE_ERROR_CODE_INVALID",
        message = "Partner upstream close frame errorCode is invalid"
    )]
    PartnerUpstreamCloseErrorCodeInvalid,
    #[api_status(
        http = 502,
        biz = 331153,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CLOSE_ERROR_MESSAGE_MISSING",
        message = "Partner upstream close frame error message is missing"
    )]
    PartnerUpstreamCloseErrorMessageMissing,
    #[api_status(
        http = 502,
        biz = 331154,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CLOSE_ERROR_MESSAGE_INVALID",
        message = "Partner upstream close frame error message is invalid"
    )]
    PartnerUpstreamCloseErrorMessageInvalid,
    #[api_status(
        http = 502,
        biz = 331156,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_ERROR_CODE_MISSING",
        message = "Partner upstream error frame errorCode is missing"
    )]
    PartnerUpstreamErrorCodeMissing,
    #[api_status(
        http = 502,
        biz = 331157,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_ERROR_CODE_INVALID",
        message = "Partner upstream error frame errorCode is invalid"
    )]
    PartnerUpstreamErrorCodeInvalid,
    #[api_status(
        http = 502,
        biz = 331158,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_ERROR_MESSAGE_MISSING",
        message = "Partner upstream error frame message is missing"
    )]
    PartnerUpstreamErrorMessageMissing,
    #[api_status(
        http = 502,
        biz = 331159,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_ERROR_MESSAGE_INVALID",
        message = "Partner upstream error frame message is invalid"
    )]
    PartnerUpstreamErrorMessageInvalid,
    #[api_status(
        http = 502,
        biz = 331160,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_INBOUND_FRAME_KIND_INVALID",
        message = "Partner upstream inbound frame kind is invalid"
    )]
    PartnerUpstreamInboundFrameKindInvalid,
    #[api_status(
        http = 502,
        biz = 331164,
        code = "ATTESTED_WORKER_CLAUDE_OAUTH_PROFILE_RESPONSE_JSON_INVALID",
        message = "Claude OAuth profile response is not valid JSON"
    )]
    ClaudeOAuthProfileResponseJsonInvalid,
    #[api_status(
        http = 502,
        biz = 331165,
        code = "ATTESTED_WORKER_OPENAI_COMPLETION_TERMINAL_PAYLOAD_INVALID",
        message = "OpenAI completion terminal payload is invalid"
    )]
    OpenAiCompletionTerminalPayloadInvalid,
    #[api_status(
        http = 502,
        biz = 331170,
        code = "ATTESTED_WORKER_CLAUDE_OAUTH_PROFILE_RESPONSE_READ_FAILED",
        message = "Claude OAuth profile response could not be read"
    )]
    ClaudeOAuthProfileResponseReadFailed,
    #[api_status(
        http = 500,
        biz = 331171,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_CONTEXT_MISSING",
        message = "Codex request fingerprint context is missing"
    )]
    CodexFingerprintContextMissing,
    #[api_status(
        http = 503,
        biz = 331174,
        code = "ATTESTED_WORKER_REALTIME_PREFLIGHT_FAILURE_CLOSE_FRAME_WRITE_FAILED",
        message = "Realtime preflight failure close frame could not be sent"
    )]
    RealtimePreflightFailureCloseFrameWriteFailed,
    #[api_status(
        http = 503,
        biz = 331175,
        code = "ATTESTED_WORKER_REALTIME_UPSTREAM_ENDED_CLOSE_FRAME_WRITE_FAILED",
        message = "Realtime upstream-ended close frame could not be sent"
    )]
    RealtimeUpstreamEndedCloseFrameWriteFailed,
    #[api_status(
        http = 503,
        biz = 331176,
        code = "ATTESTED_WORKER_REALTIME_UPSTREAM_CLOSE_MESSAGE_FRAME_WRITE_FAILED",
        message = "Realtime upstream close-message frame could not be sent"
    )]
    RealtimeUpstreamCloseMessageFrameWriteFailed,
    #[api_status(
        http = 500,
        biz = 331177,
        code = "ATTESTED_WORKER_CONFIG_INTERNAL_GRPC_ADDRESS_INVALID",
        message = "Worker internal gRPC address is invalid"
    )]
    ConfigInternalGrpcAddressInvalid,
    #[api_status(
        http = 500,
        biz = 331178,
        code = "ATTESTED_WORKER_CONFIG_WORKER_ID_MISSING",
        message = "Worker id is missing"
    )]
    ConfigWorkerIdMissing,
    #[api_status(
        http = 500,
        biz = 331179,
        code = "ATTESTED_WORKER_CONFIG_WORKER_INCARNATION_ID_INVALID",
        message = "Worker incarnation id is not a UUIDv7"
    )]
    ConfigWorkerIncarnationIdInvalid,
    #[api_status(
        http = 500,
        biz = 331180,
        code = "ATTESTED_WORKER_CONFIG_WORKER_VERSION_MISSING",
        message = "Worker version is missing"
    )]
    ConfigWorkerVersionMissing,
    #[api_status(
        http = 500,
        biz = 331182,
        code = "ATTESTED_WORKER_CONFIG_SEV_SNP_VMPL_INVALID",
        message = "Worker SEV-SNP VMPL is invalid"
    )]
    ConfigSevSnpVmplInvalid,
    #[api_status(
        http = 500,
        biz = 331183,
        code = "ATTESTED_WORKER_CONFIG_INTERNAL_GRPC_BIND_ADDRESS_INVALID",
        message = "Worker internal gRPC bind address is invalid"
    )]
    ConfigInternalGrpcBindAddressInvalid,
    #[api_status(
        http = 500,
        biz = 331184,
        code = "ATTESTED_WORKER_CONFIG_RELAY_GRPC_TARGET_MISSING",
        message = "Worker Relay gRPC target is missing"
    )]
    ConfigRelayGrpcTargetMissing,
    #[api_status(
        http = 500,
        biz = 331185,
        code = "ATTESTED_WORKER_CONFIG_WORKER_API_KEY_MISSING",
        message = "Worker API key is missing"
    )]
    ConfigWorkerApiKeyMissing,
    #[api_status(
        http = 400,
        biz = 331186,
        code = "ATTESTED_WORKER_MODEL_CAPABILITY_INPUT_JSON_INVALID",
        message = "Model capability snapshot input is not valid JSON"
    )]
    ModelCapabilityInputJsonInvalid,
    #[api_status(
        http = 400,
        biz = 331187,
        code = "ATTESTED_WORKER_MODEL_CAPABILITY_MODEL_LIST_EMPTY",
        message = "Model capability snapshot contains no models"
    )]
    ModelCapabilityModelListEmpty,
    #[api_status(
        http = 500,
        biz = 331188,
        code = "ATTESTED_WORKER_MODEL_CAPABILITY_SERIALIZATION_FAILED",
        message = "Model capability snapshot could not be serialized"
    )]
    ModelCapabilitySerializationFailed,
    #[api_status(
        http = 503,
        biz = 331189,
        code = "ATTESTED_WORKER_ACCOUNT_STATUS_RELAY_CONNECT_FAILED",
        message = "Relay connection for account status reporting failed"
    )]
    AccountStatusRelayConnectFailed,
    #[api_status(
        http = 500,
        biz = 331190,
        code = "ATTESTED_WORKER_ACCOUNT_STATUS_WORKER_API_KEY_MISSING",
        message = "Worker API key for account status reporting is missing"
    )]
    AccountStatusWorkerApiKeyMissing,
    #[api_status(
        http = 500,
        biz = 331191,
        code = "ATTESTED_WORKER_ACCOUNT_STATUS_METADATA_INVALID",
        message = "Account status report metadata is invalid"
    )]
    AccountStatusMetadataInvalid,
    #[api_status(
        http = 503,
        biz = 331192,
        code = "ATTESTED_WORKER_ACCOUNT_STATUS_RPC_FAILED",
        message = "Relay account status report RPC failed"
    )]
    AccountStatusRpcFailed,
    #[api_status(
        http = 400,
        biz = 331193,
        code = "ATTESTED_WORKER_COMPLETION_REQUEST_METADATA_FRAME_MISSING",
        message = "Completion request metadata frame is missing"
    )]
    CompletionRequestMetadataFrameMissing,
    #[api_status(
        http = 400,
        biz = 331194,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_INITIAL_SEQUENCE_INVALID",
        message = "Completion metadata chunk sequence must start at one"
    )]
    CompletionMetadataChunkInitialSequenceInvalid,
    #[api_status(
        http = 400,
        biz = 331195,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_SEQUENCE_MISMATCH",
        message = "Completion metadata chunk sequence does not match"
    )]
    CompletionMetadataChunkSequenceMismatch,
    #[api_status(
        http = 400,
        biz = 331196,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_INDEX_MISMATCH",
        message = "Completion metadata chunk index does not match"
    )]
    CompletionMetadataChunkIndexMismatch,
    #[api_status(
        http = 400,
        biz = 331197,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_COUNT_INVALID",
        message = "Completion metadata chunk count is invalid"
    )]
    CompletionMetadataChunkCountInvalid,
    #[api_status(
        http = 400,
        biz = 331198,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_BASE64_INVALID",
        message = "Completion metadata chunk is not valid base64"
    )]
    CompletionMetadataChunkBase64Invalid,
    #[api_status(
        http = 400,
        biz = 331199,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_SIZE_EXCEEDED",
        message = "Completion metadata exceeds the maximum size"
    )]
    CompletionMetadataSizeExceeded,
    #[api_status(
        http = 400,
        biz = 331200,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_FINAL_FLAG_INVALID",
        message = "Completion metadata final chunk flag is invalid"
    )]
    CompletionMetadataFinalFlagInvalid,
    #[api_status(
        http = 400,
        biz = 331201,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_MISSING",
        message = "Completion metadata chunk is missing"
    )]
    CompletionMetadataChunkMissing,
    #[api_status(
        http = 400,
        biz = 331202,
        code = "ATTESTED_WORKER_COMPLETION_BODY_BEFORE_METADATA_COMPLETE",
        message = "Completion body arrived before metadata was complete"
    )]
    CompletionBodyBeforeMetadataComplete,
    #[api_status(
        http = 400,
        biz = 331203,
        code = "ATTESTED_WORKER_COMPLETION_BODY_FRAME_REQUEST_ID_MISMATCH",
        message = "Completion body frame request id does not match"
    )]
    CompletionBodyFrameRequestIdMismatch,
    #[api_status(
        http = 400,
        biz = 331204,
        code = "ATTESTED_WORKER_COMPLETION_BODY_FRAME_SEQUENCE_MISMATCH",
        message = "Completion body frame sequence does not match"
    )]
    CompletionBodyFrameSequenceMismatch,
    #[api_status(
        http = 400,
        biz = 331205,
        code = "ATTESTED_WORKER_COMPLETION_BODY_CHUNK_DATA_MISSING",
        message = "Completion body chunk data is missing"
    )]
    CompletionBodyChunkDataMissing,
    #[api_status(
        http = 400,
        biz = 331206,
        code = "ATTESTED_WORKER_COMPLETION_REQUEST_BODY_SIZE_EXCEEDED",
        message = "Completion request body exceeds the maximum size"
    )]
    CompletionRequestBodySizeExceeded,
    #[api_status(
        http = 400,
        biz = 331207,
        code = "ATTESTED_WORKER_COMPLETION_BODY_END_PAYLOAD_PRESENT",
        message = "Completion body end frame contains an unexpected payload"
    )]
    CompletionBodyEndPayloadPresent,
    #[api_status(
        http = 400,
        biz = 331208,
        code = "ATTESTED_WORKER_COMPLETION_BODY_FRAME_KIND_INVALID",
        message = "Completion body frame kind is invalid"
    )]
    CompletionBodyFrameKindInvalid,
    #[api_status(
        http = 400,
        biz = 331209,
        code = "ATTESTED_WORKER_COMPLETION_BODY_END_FRAME_MISSING",
        message = "Completion body end frame is missing"
    )]
    CompletionBodyEndFrameMissing,
    #[api_status(
        http = 400,
        biz = 331210,
        code = "ATTESTED_WORKER_COMPLETION_RETRY_METADATA_INVALID",
        message = "Completion retry account metadata is invalid"
    )]
    CompletionRetryMetadataInvalid,
    #[api_status(
        http = 400,
        biz = 331211,
        code = "ATTESTED_WORKER_PROVISION_CREDENTIAL_FIELDS_MISSING",
        message = "Credential provision fields are missing"
    )]
    ProvisionCredentialFieldsMissing,
    #[api_status(
        http = 500,
        biz = 331212,
        code = "ATTESTED_WORKER_USAGE_SIGNING_PUBLIC_KEY_MISMATCH",
        message = "Usage signing public key does not match the signing key"
    )]
    UsageSigningPublicKeyMismatch,
    #[api_status(
        http = 400,
        biz = 331213,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_FRAME_KIND_INVALID",
        message = "Completion metadata frame kind is invalid"
    )]
    CompletionMetadataFrameKindInvalid,
    #[api_status(
        http = 400,
        biz = 331214,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_FRAME_REQUEST_ID_MISMATCH",
        message = "Completion metadata frame request id does not match"
    )]
    CompletionMetadataFrameRequestIdMismatch,
    #[api_status(
        http = 400,
        biz = 331215,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_FRAME_SEQUENCE_INVALID",
        message = "Completion metadata frame sequence is invalid"
    )]
    CompletionMetadataFrameSequenceInvalid,
    #[api_status(
        http = 400,
        biz = 331216,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_FRAME_PAYLOAD_MISSING",
        message = "Completion metadata frame payload is missing"
    )]
    CompletionMetadataFramePayloadMissing,
    #[api_status(
        http = 400,
        biz = 331217,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_FRAME_KIND_INVALID",
        message = "Completion metadata chunk frame kind is invalid"
    )]
    CompletionMetadataChunkFrameKindInvalid,
    #[api_status(
        http = 400,
        biz = 331218,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_FRAME_REQUEST_ID_MISMATCH",
        message = "Completion metadata chunk frame request id does not match"
    )]
    CompletionMetadataChunkFrameRequestIdMismatch,
    #[api_status(
        http = 400,
        biz = 331219,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_FRAME_PAYLOAD_MISSING",
        message = "Completion metadata chunk frame payload is missing"
    )]
    CompletionMetadataChunkFramePayloadMissing,
    #[api_status(
        http = 400,
        biz = 331220,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_PAYLOAD_REQUEST_ID_MISMATCH",
        message = "Completion metadata chunk payload request id does not match"
    )]
    CompletionMetadataChunkPayloadRequestIdMismatch,
    #[api_status(
        http = 400,
        biz = 331221,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_REQUEST_ID_MISMATCH",
        message = "Completion metadata request id does not match"
    )]
    CompletionMetadataRequestIdMismatch,
    #[api_status(
        http = 400,
        biz = 331222,
        code = "ATTESTED_WORKER_COMPLETION_METADATA_MODEL_MISMATCH",
        message = "Completion metadata model does not match"
    )]
    CompletionMetadataModelMismatch,
    #[api_status(
        http = 400,
        biz = 331223,
        code = "ATTESTED_WORKER_COMPLETION_BODY_LENGTH_MISMATCH",
        message = "Completion body length does not match metadata"
    )]
    CompletionBodyLengthMismatch,
    #[api_status(
        http = 400,
        biz = 331224,
        code = "ATTESTED_WORKER_COMPLETION_BODY_DIGEST_MISMATCH",
        message = "Completion body digest does not match metadata"
    )]
    CompletionBodyDigestMismatch,
    #[api_status(
        http = 400,
        biz = 331225,
        code = "ATTESTED_WORKER_COMPLETION_BODY_ENCODING_UNSUPPORTED",
        message = "Completion body encoding is unsupported"
    )]
    CompletionBodyEncodingUnsupported,
    #[api_status(
        http = 400,
        biz = 331618,
        code = "ATTESTED_WORKER_CANONICAL_COMPLETION_REQUEST_INVALID",
        message = "Canonical completion request is invalid"
    )]
    CanonicalCompletionRequestInvalid,
    #[api_status(
        http = 400,
        biz = 331619,
        code = "ATTESTED_WORKER_COMPLETION_INGRESS_JSON_REQUIRED",
        message = "Ordinary completion requires its original JSON request body"
    )]
    CompletionIngressJsonRequired,
    #[api_status(
        http = 500,
        biz = 331226,
        code = "ATTESTED_WORKER_USAGE_EXECUTED_OPERATION_MISSING",
        message = "Executed upstream operation is missing from usage receipt"
    )]
    UsageExecutedOperationMissing,
    #[api_status(
        http = 400,
        biz = 331227,
        code = "ATTESTED_WORKER_COMPLETION_BODY_CHUNK_PAYLOAD_MISSING",
        message = "Completion body chunk payload is missing"
    )]
    CompletionBodyChunkPayloadMissing,
    #[api_status(
        http = 400,
        biz = 331228,
        code = "ATTESTED_WORKER_PARTNER_ROUTE_OWNER_USER_ID_MISSING",
        message = "Partner route owner user id is missing"
    )]
    PartnerRouteOwnerUserIdMissing,
    #[api_status(
        http = 400,
        biz = 331229,
        code = "ATTESTED_WORKER_PARTNER_ROUTE_INSTANCE_ID_MISSING",
        message = "Partner route instance id is missing"
    )]
    PartnerRouteInstanceIdMissing,
    #[api_status(
        http = 400,
        biz = 331230,
        code = "ATTESTED_WORKER_COMPLETION_SESSION_START_FRAME_MISSING",
        message = "Completion session start frame is missing"
    )]
    CompletionSessionStartFrameMissing,
    #[api_status(
        http = 400,
        biz = 331231,
        code = "ATTESTED_WORKER_COMPLETION_SESSION_START_FRAME_KIND_INVALID",
        message = "Completion first frame is not a session start frame"
    )]
    CompletionSessionStartFrameKindInvalid,
    #[api_status(
        http = 400,
        biz = 331232,
        code = "ATTESTED_WORKER_COMPLETION_SESSION_START_FRAME_SEQUENCE_INVALID",
        message = "Completion session start frame sequence is invalid"
    )]
    CompletionSessionStartFrameSequenceInvalid,
    #[api_status(
        http = 400,
        biz = 331233,
        code = "ATTESTED_WORKER_PROVISION_SEALED_PAYLOAD_MISSING",
        message = "Credential provision sealed payload is missing"
    )]
    ProvisionSealedPayloadMissing,
    #[api_status(
        http = 400,
        biz = 331235,
        code = "ATTESTED_WORKER_ACCOUNT_MAINTENANCE_OPERATION_MISSING",
        message = "Partner account maintenance operation is missing"
    )]
    AccountMaintenanceOperationMissing,
    #[api_status(
        http = 502,
        biz = 331800,
        code = "ATTESTED_WORKER_ACCOUNT_BENEFITS_FAILED",
        message = "Account reset credits or points could not be queried"
    )]
    AccountBenefitsFailed,
    #[api_status(
        http = 400,
        biz = 331237,
        code = "ATTESTED_WORKER_UPSTREAM_ROUTE_MODE_MISSING",
        message = "Worker upstream route mode is missing"
    )]
    UpstreamRouteModeMissing,
    #[api_status(
        http = 400,
        biz = 331238,
        code = "ATTESTED_WORKER_UPSTREAM_ROUTE_MODE_UNSUPPORTED",
        message = "Worker upstream route mode is unsupported"
    )]
    UpstreamRouteModeUnsupported,
    #[api_status(
        http = 500,
        biz = 331239,
        code = "ATTESTED_WORKER_UPSTREAM_HEADER_VALUE_INVALID",
        message = "Upstream request header value is invalid"
    )]
    UpstreamHeaderValueInvalid,
    #[api_status(
        http = 500,
        biz = 331240,
        code = "ATTESTED_WORKER_UPSTREAM_HEADER_NAME_INVALID",
        message = "Upstream request header name is invalid"
    )]
    UpstreamHeaderNameInvalid,
    #[api_status(
        http = 400,
        biz = 331241,
        code = "ATTESTED_WORKER_CLAUDE_ENDPOINT_UNSUPPORTED",
        message = "Claude endpoint is unsupported"
    )]
    ClaudeEndpointUnsupported,
    #[api_status(
        http = 400,
        biz = 331242,
        code = "ATTESTED_WORKER_COMPLETION_REASONING_EFFORT_MISMATCH",
        message = "Request reasoning effort does not match the selected route"
    )]
    CompletionReasoningEffortMismatch,
    #[api_status(
        http = 400,
        biz = 331243,
        code = "ATTESTED_WORKER_COMPLETION_REASONING_EFFORT_UNSUPPORTED",
        message = "Request reasoning effort is unsupported"
    )]
    CompletionReasoningEffortUnsupported,
    #[api_status(
        http = 500,
        biz = 331244,
        code = "ATTESTED_WORKER_COMPLETION_UPSTREAM_OPERATION_MISSING",
        message = "Resolved completion upstream operation is missing"
    )]
    CompletionUpstreamOperationMissing,
    #[api_status(
        http = 400,
        biz = 331245,
        code = "ATTESTED_WORKER_RESPONSES_REQUEST_BODY_OBJECT_REQUIRED",
        message = "Responses request body must be a JSON object"
    )]
    ResponsesRequestBodyObjectRequired,
    #[api_status(
        http = 400,
        biz = 331246,
        code = "ATTESTED_WORKER_CHAT_COMPLETIONS_REQUEST_BODY_OBJECT_REQUIRED",
        message = "Chat Completions request body must be a JSON object"
    )]
    ChatCompletionsRequestBodyObjectRequired,
    #[api_status(
        http = 400,
        biz = 331247,
        code = "ATTESTED_WORKER_CHAT_COMPLETIONS_MESSAGES_ARRAY_REQUIRED",
        message = "Chat Completions messages must be an array"
    )]
    ChatCompletionsMessagesArrayRequired,
    #[api_status(
        http = 400,
        biz = 331248,
        code = "ATTESTED_WORKER_CHAT_COMPLETIONS_MESSAGES_MISSING",
        message = "Chat Completions request contains no usable messages"
    )]
    ChatCompletionsMessagesMissing,
    #[api_status(
        http = 400,
        biz = 331249,
        code = "ATTESTED_WORKER_CLAUDE_MESSAGES_REQUEST_BODY_OBJECT_REQUIRED",
        message = "Claude Messages request body must be a JSON object"
    )]
    ClaudeMessagesRequestBodyObjectRequired,
    #[api_status(
        http = 400,
        biz = 331250,
        code = "ATTESTED_WORKER_CLAUDE_MESSAGES_ARRAY_REQUIRED",
        message = "Claude Messages messages must be an array"
    )]
    ClaudeMessagesArrayRequired,
    #[api_status(
        http = 400,
        biz = 331251,
        code = "ATTESTED_WORKER_CLAUDE_MESSAGES_MISSING",
        message = "Claude Messages request contains no usable messages"
    )]
    ClaudeMessagesMissing,
    #[api_status(
        http = 400,
        biz = 331252,
        code = "ATTESTED_WORKER_RESPONSES_INPUT_MISSING",
        message = "Responses request input is missing"
    )]
    ResponsesInputMissing,
    #[api_status(
        http = 400,
        biz = 331253,
        code = "ATTESTED_WORKER_RESPONSES_MESSAGES_MISSING",
        message = "Responses request contains no usable messages"
    )]
    ResponsesMessagesMissing,
    #[api_status(
        http = 400,
        biz = 331254,
        code = "ATTESTED_WORKER_CHATGPT_ACCOUNT_ID_MISSING",
        message = "ChatGPT account id is missing"
    )]
    ChatGptAccountIdMissing,
    #[api_status(
        http = 400,
        biz = 331256,
        code = "ATTESTED_WORKER_CHATGPT_USAGE_ACCOUNT_ID_MISSING",
        message = "ChatGPT usage account id is missing"
    )]
    ChatGptUsageAccountIdMissing,
    #[api_status(
        http = 502,
        biz = 331257,
        code = "ATTESTED_WORKER_OPENAI_INPUT_TOKEN_COUNT_MISSING",
        message = "OpenAI input token count response is missing input_tokens"
    )]
    OpenAiInputTokenCountMissing,
    #[api_status(
        http = 400,
        biz = 331258,
        code = "ATTESTED_WORKER_OPENAI_ENDPOINT_UNSUPPORTED",
        message = "OpenAI endpoint is unsupported"
    )]
    OpenAiEndpointUnsupported,
    #[api_status(
        http = 400,
        biz = 331259,
        code = "ATTESTED_WORKER_CODEX_ENDPOINT_UNSUPPORTED",
        message = "Codex OAuth endpoint is unsupported"
    )]
    CodexEndpointUnsupported,
    #[api_status(
        http = 400,
        biz = 331262,
        code = "ATTESTED_WORKER_OPENAI_IMAGE_REQUEST_BODY_OBJECT_REQUIRED",
        message = "OpenAI image request body must be a JSON object"
    )]
    OpenAiImageRequestBodyObjectRequired,
    #[api_status(
        http = 400,
        biz = 331263,
        code = "ATTESTED_WORKER_OPENAI_IMAGE_PROMPT_MISSING",
        message = "OpenAI image prompt is missing"
    )]
    OpenAiImagePromptMissing,
    #[api_status(
        http = 400,
        biz = 331264,
        code = "ATTESTED_WORKER_OPENAI_IMAGE_EDIT_INPUT_MISSING",
        message = "OpenAI image edit input image is missing"
    )]
    OpenAiImageEditInputMissing,
    #[api_status(
        http = 400,
        biz = 331265,
        code = "ATTESTED_WORKER_CODEX_IMAGE_COUNT_UNSUPPORTED",
        message = "Codex image requests support exactly one output image"
    )]
    CodexImageCountUnsupported,
    #[api_status(
        http = 502,
        biz = 331268,
        code = "ATTESTED_WORKER_CODEX_IMAGE_RESPONSE_DATA_MISSING",
        message = "Codex image response contains no image data"
    )]
    CodexImageResponseDataMissing,
    #[api_status(
        http = 400,
        biz = 331269,
        code = "ATTESTED_WORKER_OPENAI_IMAGE_EDIT_MULTIPART_PROMPT_MISSING",
        message = "OpenAI image edit multipart prompt is missing"
    )]
    OpenAiImageEditMultipartPromptMissing,
    #[api_status(
        http = 400,
        biz = 331270,
        code = "ATTESTED_WORKER_OPENAI_IMAGE_EDIT_MULTIPART_FILE_MISSING",
        message = "OpenAI image edit multipart file is missing"
    )]
    OpenAiImageEditMultipartFileMissing,
    #[api_status(
        http = 400,
        biz = 331272,
        code = "ATTESTED_WORKER_MULTIPART_BOUNDARY_PARAMETER_MISSING",
        message = "Multipart boundary parameter is missing"
    )]
    MultipartBoundaryParameterMissing,
    #[api_status(
        http = 400,
        biz = 331273,
        code = "ATTESTED_WORKER_MULTIPART_BOUNDARY_VALUE_MISSING",
        message = "Multipart boundary value is missing"
    )]
    MultipartBoundaryValueMissing,
    #[api_status(
        http = 400,
        biz = 331274,
        code = "ATTESTED_WORKER_MULTIPART_PART_INVALID",
        message = "Multipart request contains an invalid part"
    )]
    MultipartPartInvalid,
    #[api_status(
        http = 400,
        biz = 331275,
        code = "ATTESTED_WORKER_OPENAI_IMAGE_EDIT_MULTIPART_FILE_EMPTY",
        message = "OpenAI image edit multipart file is empty"
    )]
    OpenAiImageEditMultipartFileEmpty,
    #[api_status(
        http = 400,
        biz = 331276,
        code = "ATTESTED_WORKER_RAW_UPSTREAM_BODY_MISSING",
        message = "Raw upstream request body is missing"
    )]
    RawUpstreamBodyMissing,
    #[api_status(
        http = 400,
        biz = 331277,
        code = "ATTESTED_WORKER_RAW_UPSTREAM_CONTENT_TYPE_MISSING",
        message = "Raw upstream request content type is missing"
    )]
    RawUpstreamContentTypeMissing,
    #[api_status(
        http = 500,
        biz = 331278,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_URL_SCHEME_INVALID",
        message = "OpenAI Responses WebSocket URL has an invalid scheme"
    )]
    OpenAiResponsesWebSocketUrlSchemeInvalid,
    #[api_status(
        http = 400,
        biz = 331279,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_PATH_PREFIX_INVALID",
        message = "OpenAI Responses upstream path must start with a slash"
    )]
    OpenAiResponsesPathPrefixInvalid,
    #[api_status(
        http = 400,
        biz = 331280,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_PATH_INVALID",
        message = "OpenAI Responses upstream path is invalid"
    )]
    OpenAiResponsesPathInvalid,
    #[api_status(
        http = 400,
        biz = 331281,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_PATH_EMPTY",
        message = "OpenAI Responses upstream path is empty"
    )]
    OpenAiResponsesPathEmpty,
    #[api_status(
        http = 400,
        biz = 331284,
        code = "ATTESTED_WORKER_UPSTREAM_PATH_PREFIX_INVALID",
        message = "Upstream path must start with a slash"
    )]
    UpstreamPathPrefixInvalid,
    #[api_status(
        http = 400,
        biz = 331285,
        code = "ATTESTED_WORKER_UPSTREAM_PATH_INVALID",
        message = "Upstream path is invalid"
    )]
    UpstreamPathInvalid,
    #[api_status(
        http = 400,
        biz = 331286,
        code = "ATTESTED_WORKER_UPSTREAM_PATH_SEGMENT_COUNT_INVALID",
        message = "Upstream path must contain exactly one segment"
    )]
    UpstreamPathSegmentCountInvalid,
    #[api_status(
        http = 400,
        biz = 331549,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_FIELDS_MISSING",
        message = "OAuth refresh control fields are missing"
    )]
    OAuthRefreshFieldsMissing,
    #[api_status(
        http = 409,
        biz = 331550,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_OPERATION_CONFLICT",
        message = "OAuth refresh operation conflicts with an earlier operation"
    )]
    OAuthRefreshOperationConflict,
    #[api_status(
        http = 409,
        biz = 331551,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_CREDENTIAL_UNAVAILABLE",
        message = "OAuth credential is not loaded in the selected Worker"
    )]
    OAuthRefreshCredentialUnavailable,
    #[api_status(
        http = 409,
        biz = 331552,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_REVISION_MISMATCH",
        message = "OAuth token revision does not match"
    )]
    OAuthRefreshTokenRevisionMismatch,
    #[api_status(
        http = 409,
        biz = 331553,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_SYNC_KEY_MISMATCH",
        message = "Partner Client sync key does not match"
    )]
    OAuthRefreshSyncKeyMismatch,
    #[api_status(
        http = 400,
        biz = 331554,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_MODE_UNSUPPORTED",
        message = "Credential authentication mode does not support refresh"
    )]
    OAuthRefreshModeUnsupported,
    #[api_status(
        http = 409,
        biz = 331555,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_MISSING",
        message = "OAuth refresh token is missing"
    )]
    OAuthRefreshTokenMissing,
    #[api_status(
        http = 500,
        biz = 331556,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_REQUEST_BUILD_FAILED",
        message = "OAuth refresh request could not be built"
    )]
    OAuthRefreshRequestBuildFailed,
    #[api_status(
        http = 502,
        biz = 331557,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_RESPONSE_READ_FAILED",
        message = "OAuth refresh response could not be read"
    )]
    OAuthRefreshResponseReadFailed,
    #[api_status(
        http = 502,
        biz = 331558,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_RESPONSE_INVALID",
        message = "OAuth refresh response is invalid"
    )]
    OAuthRefreshResponseInvalid,
    #[api_status(
        http = 401,
        biz = 331559,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_GRANT_INVALID",
        message = "OAuth refresh grant is invalid"
    )]
    OAuthRefreshGrantInvalid,
    #[api_status(
        http = 401,
        biz = 331560,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_INVALID",
        message = "OAuth refresh token is invalid"
    )]
    OAuthRefreshTokenInvalid,
    #[api_status(
        http = 401,
        biz = 331561,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_EXPIRED",
        message = "OAuth refresh token has expired"
    )]
    OAuthRefreshTokenExpired,
    #[api_status(
        http = 401,
        biz = 331562,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_REVOKED",
        message = "OAuth refresh token has been revoked"
    )]
    OAuthRefreshTokenRevoked,
    #[api_status(
        http = 401,
        biz = 331563,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_INVALIDATED",
        message = "OAuth refresh token has been invalidated"
    )]
    OAuthRefreshTokenInvalidated,
    #[api_status(
        http = 401,
        biz = 331564,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_REUSED",
        message = "OAuth refresh token has already been used"
    )]
    OAuthRefreshTokenReused,
    #[api_status(
        http = 403,
        biz = 331565,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_ACCOUNT_ON_HOLD",
        message = "OAuth account is restricted by the provider"
    )]
    OAuthRefreshAccountOnHold,
    #[api_status(
        http = 401,
        biz = 331566,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_REJECTED",
        message = "OAuth refresh endpoint rejected the refresh-token exchange"
    )]
    OAuthRefreshTokenRejected,
    #[api_status(
        http = 500,
        biz = 331567,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_RESULT_SEAL_FAILED",
        message = "OAuth refresh result could not be sealed to Partner Client"
    )]
    OAuthRefreshResultSealFailed,
    #[api_status(
        http = 503,
        biz = 331568,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_CONTROL_STREAM_FAILED",
        message = "Relay Worker control stream failed"
    )]
    OAuthRefreshControlStreamFailed,
    #[api_status(
        http = 500,
        biz = 331569,
        code = "ATTESTED_WORKER_COMPLETION_REASONING_EFFORT_MISSING",
        message = "Resolved route reasoning effort is missing"
    )]
    CompletionReasoningEffortMissing,
    #[api_status(
        http = 400,
        biz = 331595,
        code = "ATTESTED_WORKER_MODERATION_RUNTIME_METADATA_INVALID",
        message = "Moderation account runtime metadata is invalid"
    )]
    ModerationRuntimeMetadataInvalid,
    #[api_status(
        http = 400,
        biz = 331571,
        code = "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_PROFILE_MISSING",
        message = "Target route has no cross-provider compaction profile"
    )]
    CrossProviderCompactionProfileMissing,
    #[api_status(
        http = 400,
        biz = 331572,
        code = "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_FOREIGN_CAPSULE_UNSUPPORTED",
        message = "The target provider cannot replay another provider's compaction state"
    )]
    CrossProviderCompactionForeignCapsuleUnsupported,
    #[api_status(
        http = 400,
        biz = 331573,
        code = "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_CAPSULE_INVALID",
        message = "The PrimeRouter compaction capsule is invalid"
    )]
    CrossProviderCompactionCapsuleInvalid,
    #[api_status(
        http = 400,
        biz = 331574,
        code = "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_CAPSULE_VERSION_UNSUPPORTED",
        message = "The PrimeRouter compaction capsule version is unsupported"
    )]
    CrossProviderCompactionCapsuleVersionUnsupported,
    #[api_status(
        http = 502,
        biz = 331575,
        code = "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_SUMMARY_EMPTY",
        message = "The upstream model returned an empty compaction summary"
    )]
    CrossProviderCompactionSummaryEmpty,
    #[api_status(
        http = 502,
        biz = 331576,
        code = "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_SUMMARY_TOO_LARGE",
        message = "The upstream model returned an oversized compaction summary"
    )]
    CrossProviderCompactionSummaryTooLarge,
    #[api_status(
        http = 502,
        biz = 331577,
        code = "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_RESPONSE_INVALID",
        message = "The upstream compaction response is invalid"
    )]
    CrossProviderCompactionResponseInvalid,
    #[api_status(
        http = 500,
        biz = 331578,
        code = "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_RESPONSE_SERIALIZATION_FAILED",
        message = "The compaction response could not be serialized"
    )]
    CrossProviderCompactionResponseSerializationFailed,
    #[api_status(
        http = 400,
        biz = 331287,
        code = "ATTESTED_WORKER_CLAUDE_FINGERPRINT_CONTEXT_INVALID",
        message = "Claude request fingerprint context is invalid"
    )]
    ClaudeFingerprintContextInvalid,
    #[api_status(
        http = 400,
        biz = 331289,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_CONTEXT_INVALID",
        message = "Codex request fingerprint context is invalid"
    )]
    CodexFingerprintContextInvalid,
    #[api_status(
        http = 400,
        biz = 331290,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_PROFILE_MISMATCH",
        message = "Request fingerprint is not a Codex profile"
    )]
    CodexFingerprintProfileMismatch,
    #[api_status(
        http = 400,
        biz = 331291,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_VERSION_MISMATCH",
        message = "Codex fingerprint client version does not match"
    )]
    CodexFingerprintVersionMismatch,
    #[api_status(
        http = 400,
        biz = 331292,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_ORIGINATOR_MISMATCH",
        message = "Codex fingerprint originator does not match"
    )]
    CodexFingerprintOriginatorMismatch,
    #[api_status(
        http = 400,
        biz = 331293,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_INSTALLATION_ID_INVALID",
        message = "Codex fingerprint installation id is invalid"
    )]
    CodexFingerprintInstallationIdInvalid,
    #[api_status(
        http = 400,
        biz = 331294,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_SESSION_ID_INVALID",
        message = "Codex fingerprint session id is invalid"
    )]
    CodexFingerprintSessionIdInvalid,
    #[api_status(
        http = 400,
        biz = 331295,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_THREAD_ID_INVALID",
        message = "Codex fingerprint thread id is invalid"
    )]
    CodexFingerprintThreadIdInvalid,
    #[api_status(
        http = 400,
        biz = 331296,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_ROOT_SESSION_THREAD_MISMATCH",
        message = "Codex root session id does not match thread id"
    )]
    CodexFingerprintRootSessionThreadMismatch,
    #[api_status(
        http = 400,
        biz = 331297,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_AGENT_NAME_INVALID",
        message = "Codex fingerprint agent name is invalid"
    )]
    CodexFingerprintAgentNameInvalid,
    #[api_status(
        http = 400,
        biz = 331298,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_SANDBOX_MODE_MISMATCH",
        message = "Codex fingerprint sandbox mode does not match"
    )]
    CodexFingerprintSandboxModeMismatch,
    #[api_status(
        http = 400,
        biz = 331299,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_REVIEW_FLAGS_MISMATCH",
        message = "Codex fingerprint review flags do not match"
    )]
    CodexFingerprintReviewFlagsMismatch,
    #[api_status(
        http = 400,
        biz = 331300,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_TURN_ID_INVALID",
        message = "Codex fingerprint turn id is invalid"
    )]
    CodexFingerprintTurnIdInvalid,
    #[api_status(
        http = 400,
        biz = 331301,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_WINDOW_ID_INVALID",
        message = "Codex fingerprint window id is invalid"
    )]
    CodexFingerprintWindowIdInvalid,
    #[api_status(
        http = 500,
        biz = 331302,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_TURN_METADATA_BUILD_FAILED",
        message = "Codex fingerprint turn metadata could not be built"
    )]
    CodexFingerprintTurnMetadataBuildFailed,
    #[api_status(
        http = 400,
        biz = 331303,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_HTTP_HEADER_MISMATCH",
        message = "Codex HTTP fingerprint header does not match"
    )]
    CodexFingerprintHttpHeaderMismatch,
    #[api_status(
        http = 400,
        biz = 331304,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_WEBSOCKET_HEADER_MISMATCH",
        message = "Codex WebSocket fingerprint header does not match"
    )]
    CodexFingerprintWebSocketHeaderMismatch,
    #[api_status(
        http = 400,
        biz = 331305,
        code = "ATTESTED_WORKER_CODEX_FINGERPRINT_OAUTH_HEADER_MISMATCH",
        message = "Codex OAuth fingerprint header does not match"
    )]
    CodexFingerprintOAuthHeaderMismatch,
    #[api_status(
        http = 500,
        biz = 331306,
        code = "ATTESTED_WORKER_CODEX_METADATA_BUILD_FAILED",
        message = "Codex turn metadata could not be built"
    )]
    CodexMetadataBuildFailed,
    #[api_status(
        http = 400,
        biz = 331307,
        code = "ATTESTED_WORKER_CODEX_METADATA_SIZE_EXCEEDED",
        message = "Codex turn metadata exceeds the maximum size"
    )]
    CodexMetadataSizeExceeded,
    #[api_status(
        http = 400,
        biz = 331308,
        code = "ATTESTED_WORKER_CODEX_METADATA_JSON_INVALID",
        message = "Codex turn metadata is not valid JSON"
    )]
    CodexMetadataJsonInvalid,
    #[api_status(
        http = 400,
        biz = 331309,
        code = "ATTESTED_WORKER_CODEX_METADATA_OBJECT_REQUIRED",
        message = "Codex turn metadata must be a JSON object"
    )]
    CodexMetadataObjectRequired,
    #[api_status(
        http = 400,
        biz = 331310,
        code = "ATTESTED_WORKER_CODEX_METADATA_INSTALLATION_ID_INVALID",
        message = "Codex turn metadata installation id is invalid"
    )]
    CodexMetadataInstallationIdInvalid,
    #[api_status(
        http = 400,
        biz = 331311,
        code = "ATTESTED_WORKER_CODEX_METADATA_SESSION_ID_INVALID",
        message = "Codex turn metadata session id is invalid"
    )]
    CodexMetadataSessionIdInvalid,
    #[api_status(
        http = 400,
        biz = 331312,
        code = "ATTESTED_WORKER_CODEX_METADATA_THREAD_ID_INVALID",
        message = "Codex turn metadata thread id is invalid"
    )]
    CodexMetadataThreadIdInvalid,
    #[api_status(
        http = 400,
        biz = 331313,
        code = "ATTESTED_WORKER_CODEX_METADATA_AGENT_NAME_FIELD_INVALID",
        message = "Codex turn metadata agent_name field is invalid"
    )]
    CodexMetadataAgentNameFieldInvalid,
    #[api_status(
        http = 400,
        biz = 331314,
        code = "ATTESTED_WORKER_CODEX_METADATA_REQUEST_KIND_FIELD_INVALID",
        message = "Codex turn metadata request_kind field is invalid"
    )]
    CodexMetadataRequestKindFieldInvalid,
    #[api_status(
        http = 400,
        biz = 331315,
        code = "ATTESTED_WORKER_CODEX_METADATA_REQUEST_KIND_UNSUPPORTED",
        message = "Codex turn metadata request kind is unsupported"
    )]
    CodexMetadataRequestKindUnsupported,
    #[api_status(
        http = 400,
        biz = 331316,
        code = "ATTESTED_WORKER_CODEX_METADATA_TURN_ID_FIELD_INVALID",
        message = "Codex turn metadata turn id field is invalid"
    )]
    CodexMetadataTurnIdFieldInvalid,
    #[api_status(
        http = 400,
        biz = 331317,
        code = "ATTESTED_WORKER_CODEX_METADATA_TURN_ID_INVALID",
        message = "Codex turn metadata turn id is invalid"
    )]
    CodexMetadataTurnIdInvalid,
    #[api_status(
        http = 400,
        biz = 331318,
        code = "ATTESTED_WORKER_CODEX_METADATA_WINDOW_ID_FIELD_INVALID",
        message = "Codex turn metadata window id field is invalid"
    )]
    CodexMetadataWindowIdFieldInvalid,
    #[api_status(
        http = 400,
        biz = 331319,
        code = "ATTESTED_WORKER_CODEX_METADATA_WINDOW_ID_INVALID",
        message = "Codex turn metadata window id is invalid"
    )]
    CodexMetadataWindowIdInvalid,
    #[api_status(
        http = 400,
        biz = 331320,
        code = "ATTESTED_WORKER_CODEX_METADATA_SANDBOX_MODE_FIELD_INVALID",
        message = "Codex turn metadata sandbox mode field is invalid"
    )]
    CodexMetadataSandboxModeFieldInvalid,
    #[api_status(
        http = 400,
        biz = 331321,
        code = "ATTESTED_WORKER_CODEX_METADATA_SANDBOX_FIELD_INVALID",
        message = "Codex turn metadata sandbox field is invalid"
    )]
    CodexMetadataSandboxFieldInvalid,
    #[api_status(
        http = 400,
        biz = 331322,
        code = "ATTESTED_WORKER_CODEX_METADATA_SANDBOX_TOKEN_INVALID",
        message = "Codex turn metadata sandbox token is invalid"
    )]
    CodexMetadataSandboxTokenInvalid,
    #[api_status(
        http = 400,
        biz = 331323,
        code = "ATTESTED_WORKER_CODEX_METADATA_SANDBOX_MODE_UNSUPPORTED",
        message = "Codex turn metadata sandbox mode is unsupported"
    )]
    CodexMetadataSandboxModeUnsupported,
    #[api_status(
        http = 400,
        biz = 331324,
        code = "ATTESTED_WORKER_CODEX_METADATA_REVIEW_FLAG_INVALID",
        message = "Codex turn metadata review flag is invalid"
    )]
    CodexMetadataReviewFlagInvalid,
    #[api_status(
        http = 400,
        biz = 331325,
        code = "ATTESTED_WORKER_CODEX_METADATA_OPTIONAL_UUID_INVALID",
        message = "Codex optional lineage UUID is invalid"
    )]
    CodexMetadataOptionalUuidInvalid,
    #[api_status(
        http = 400,
        biz = 331326,
        code = "ATTESTED_WORKER_CODEX_METADATA_SUBAGENT_KIND_INVALID",
        message = "Codex subagent kind is invalid"
    )]
    CodexMetadataSubagentKindInvalid,
    #[api_status(
        http = 400,
        biz = 331327,
        code = "ATTESTED_WORKER_CODEX_METADATA_EXTRA_ENTRY_COUNT_EXCEEDED",
        message = "Codex turn metadata has too many extra entries"
    )]
    CodexMetadataExtraEntryCountExceeded,
    #[api_status(
        http = 400,
        biz = 331328,
        code = "ATTESTED_WORKER_CODEX_METADATA_EXTRA_KEY_INVALID",
        message = "Codex turn metadata extra key is invalid"
    )]
    CodexMetadataExtraKeyInvalid,
    #[api_status(
        http = 400,
        biz = 331329,
        code = "ATTESTED_WORKER_CODEX_METADATA_EXTRA_VALUE_TYPE_INVALID",
        message = "Codex turn metadata extra value must be a string"
    )]
    CodexMetadataExtraValueTypeInvalid,
    #[api_status(
        http = 400,
        biz = 331330,
        code = "ATTESTED_WORKER_CODEX_METADATA_EXTRA_VALUE_SIZE_EXCEEDED",
        message = "Codex turn metadata extra value exceeds the maximum size"
    )]
    CodexMetadataExtraValueSizeExceeded,
    #[api_status(
        http = 400,
        biz = 331331,
        code = "ATTESTED_WORKER_CODEX_METADATA_AGENT_PATH_INVALID",
        message = "Codex agent path is invalid"
    )]
    CodexMetadataAgentPathInvalid,
    #[api_status(
        http = 400,
        biz = 331332,
        code = "ATTESTED_WORKER_CODEX_METADATA_AGENT_PATH_ROOT_INVALID",
        message = "Codex agent path root is invalid"
    )]
    CodexMetadataAgentPathRootInvalid,
    #[api_status(
        http = 400,
        biz = 331333,
        code = "ATTESTED_WORKER_CODEX_METADATA_AGENT_PATH_EMPTY_SEGMENT",
        message = "Codex agent path contains an empty segment"
    )]
    CodexMetadataAgentPathEmptySegment,
    #[api_status(
        http = 400,
        biz = 331334,
        code = "ATTESTED_WORKER_CODEX_METADATA_AGENT_PATH_SEGMENT_INVALID",
        message = "Codex agent path segment is invalid"
    )]
    CodexMetadataAgentPathSegmentInvalid,
    #[api_status(
        http = 400,
        biz = 331335,
        code = "ATTESTED_WORKER_CODEX_METADATA_SUBAGENT_HEADER_MISMATCH",
        message = "Codex subagent header does not match subagent kind"
    )]
    CodexMetadataSubagentHeaderMismatch,
    #[api_status(
        http = 400,
        biz = 331336,
        code = "ATTESTED_WORKER_CODEX_METADATA_SUBAGENT_LINEAGE_INCOMPLETE",
        message = "Codex subagent lineage metadata is incomplete"
    )]
    CodexMetadataSubagentLineageIncomplete,
    #[api_status(
        http = 400,
        biz = 331337,
        code = "ATTESTED_WORKER_CODEX_METADATA_HEADER_MISMATCH",
        message = "Codex transport header does not match turn metadata"
    )]
    CodexMetadataHeaderMismatch,
    #[api_status(
        http = 500,
        biz = 331338,
        code = "ATTESTED_WORKER_CODEX_METADATA_SERIALIZATION_FAILED",
        message = "Codex turn metadata could not be serialized"
    )]
    CodexMetadataSerializationFailed,
    #[api_status(
        http = 500,
        biz = 331339,
        code = "ATTESTED_WORKER_PROXIED_UPSTREAM_URL_INVALID",
        message = "Proxied upstream URL is invalid"
    )]
    ProxiedUpstreamUrlInvalid,
    #[api_status(
        http = 500,
        biz = 331340,
        code = "ATTESTED_WORKER_PROXIED_UPSTREAM_SCHEME_INVALID",
        message = "Proxied upstream URL scheme is invalid"
    )]
    ProxiedUpstreamSchemeInvalid,
    #[api_status(
        http = 500,
        biz = 331341,
        code = "ATTESTED_WORKER_PROXIED_UPSTREAM_HOST_MISSING",
        message = "Proxied upstream URL host is missing"
    )]
    ProxiedUpstreamHostMissing,
    #[api_status(
        http = 500,
        biz = 331342,
        code = "ATTESTED_WORKER_PROXIED_UPSTREAM_PORT_MISSING",
        message = "Proxied upstream URL port is missing"
    )]
    ProxiedUpstreamPortMissing,
    #[api_status(
        http = 500,
        biz = 331343,
        code = "ATTESTED_WORKER_PROXIED_UPSTREAM_PROXY_CONFIG_MISSING",
        message = "Proxied upstream proxy configuration is missing"
    )]
    ProxiedUpstreamProxyConfigMissing,
    #[api_status(
        http = 500,
        biz = 331344,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_URL_INVALID",
        message = "Partner upstream URL is invalid"
    )]
    PartnerUpstreamUrlInvalid,
    #[api_status(
        http = 500,
        biz = 331345,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_SCHEME_INVALID",
        message = "Partner upstream URL scheme is invalid"
    )]
    PartnerUpstreamSchemeInvalid,
    #[api_status(
        http = 500,
        biz = 331346,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_HOST_MISSING",
        message = "Partner upstream URL host is missing"
    )]
    PartnerUpstreamHostMissing,
    #[api_status(
        http = 500,
        biz = 331347,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_PORT_MISSING",
        message = "Partner upstream URL port is missing"
    )]
    PartnerUpstreamPortMissing,
    #[api_status(
        http = 400,
        biz = 331348,
        code = "ATTESTED_WORKER_ALLOWED_UPSTREAM_URL_INVALID",
        message = "Upstream URL is invalid"
    )]
    AllowedUpstreamUrlInvalid,
    #[api_status(
        http = 400,
        biz = 331349,
        code = "ATTESTED_WORKER_ALLOWED_UPSTREAM_SCHEME_INVALID",
        message = "Upstream URL scheme is not allowed"
    )]
    AllowedUpstreamSchemeInvalid,
    #[api_status(
        http = 400,
        biz = 331350,
        code = "ATTESTED_WORKER_ALLOWED_UPSTREAM_HOST_MISSING",
        message = "Upstream URL host is missing"
    )]
    AllowedUpstreamHostMissing,
    #[api_status(
        http = 400,
        biz = 331351,
        code = "ATTESTED_WORKER_ALLOWED_UPSTREAM_HOST_REJECTED",
        message = "Upstream URL host is not allowed"
    )]
    AllowedUpstreamHostRejected,
    #[api_status(
        http = 500,
        biz = 331352,
        code = "ATTESTED_WORKER_CODEX_MODELS_URL_INVALID",
        message = "ChatGPT Codex models URL is invalid"
    )]
    CodexModelsUrlInvalid,
    #[api_status(
        http = 400,
        biz = 331354,
        code = "ATTESTED_WORKER_CODEX_UPSTREAM_ROUTE_MISSING",
        message = "Codex upstream route is missing"
    )]
    CodexUpstreamRouteMissing,
    #[api_status(
        http = 400,
        biz = 331355,
        code = "ATTESTED_WORKER_CODEX_IMAGE_UPSTREAM_ROUTE_MISSING",
        message = "Codex image upstream route is missing"
    )]
    CodexImageUpstreamRouteMissing,
    #[api_status(
        http = 500,
        biz = 331356,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_URL_INVALID",
        message = "OpenAI Responses WebSocket URL is invalid"
    )]
    OpenAiResponsesWebSocketUrlInvalid,
    #[api_status(
        http = 500,
        biz = 331357,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_SCHEME_CONVERSION_FAILED",
        message = "OpenAI Responses URL could not be converted to a WebSocket scheme"
    )]
    OpenAiResponsesWebSocketSchemeConversionFailed,
    #[api_status(
        http = 400,
        biz = 331359,
        code = "ATTESTED_WORKER_REALTIME_UPSTREAM_ROUTE_MISSING",
        message = "Realtime upstream route is missing"
    )]
    RealtimeUpstreamRouteMissing,
    #[api_status(
        http = 500,
        biz = 331360,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_BASE_URL_INVALID",
        message = "OpenAI Responses WebSocket base URL is invalid"
    )]
    OpenAiResponsesWebSocketBaseUrlInvalid,
    #[api_status(
        http = 500,
        biz = 331361,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_BASE_SCHEME_INVALID",
        message = "OpenAI Responses WebSocket base URL scheme is invalid"
    )]
    OpenAiResponsesWebSocketBaseSchemeInvalid,
    #[api_status(
        http = 500,
        biz = 331363,
        code = "ATTESTED_WORKER_REALTIME_WEBSOCKET_URL_INVALID",
        message = "Realtime WebSocket URL is invalid"
    )]
    RealtimeWebSocketUrlInvalid,
    #[api_status(
        http = 500,
        biz = 331364,
        code = "ATTESTED_WORKER_REALTIME_UPSTREAM_TARGET_INVALID",
        message = "Realtime upstream target is invalid"
    )]
    RealtimeUpstreamTargetInvalid,

    #[api_status(
        http = 400,
        biz = 331366,
        code = "ATTESTED_WORKER_REALTIME_RESUME_STATE_MISSING",
        message = "Realtime resume state is missing"
    )]
    RealtimeResumeStateMissing,
    #[api_status(
        http = 400,
        biz = 331367,
        code = "ATTESTED_WORKER_REALTIME_START_METADATA_FRAME_MISSING",
        message = "Realtime start metadata frame is missing"
    )]
    RealtimeStartMetadataFrameMissing,
    #[api_status(
        http = 400,
        biz = 331368,
        code = "ATTESTED_WORKER_REALTIME_START_METADATA_FRAME_KIND_INVALID",
        message = "Realtime start metadata frame kind is invalid"
    )]
    RealtimeStartMetadataFrameKindInvalid,
    #[api_status(
        http = 400,
        biz = 331369,
        code = "ATTESTED_WORKER_REALTIME_START_METADATA_FRAME_SESSION_MISMATCH",
        message = "Realtime start metadata frame does not match the session"
    )]
    RealtimeStartMetadataFrameSessionMismatch,

    #[api_status(
        http = 400,
        biz = 331371,
        code = "ATTESTED_WORKER_REALTIME_START_METADATA_FRAME_SEQUENCE_INVALID",
        message = "Realtime start metadata frame sequence is invalid"
    )]
    RealtimeStartMetadataFrameSequenceInvalid,
    #[api_status(
        http = 400,
        biz = 331372,
        code = "ATTESTED_WORKER_REALTIME_START_METADATA_FRAME_PAYLOAD_MISSING",
        message = "Realtime start metadata frame payload is missing"
    )]
    RealtimeStartMetadataFramePayloadMissing,
    #[api_status(
        http = 400,
        biz = 331373,
        code = "ATTESTED_WORKER_REALTIME_INBOUND_OPERATION_UNSUPPORTED",
        message = "Realtime inbound operation is unsupported"
    )]
    RealtimeInboundOperationUnsupported,

    #[api_status(
        http = 400,
        biz = 331377,
        code = "ATTESTED_WORKER_REALTIME_SESSION_START_FRAME_KIND_INVALID",
        message = "Realtime first frame is not a session start frame"
    )]
    RealtimeSessionStartFrameKindInvalid,
    #[api_status(
        http = 400,
        biz = 331378,
        code = "ATTESTED_WORKER_REALTIME_SESSION_ID_MISSING",
        message = "Realtime session id is missing"
    )]
    RealtimeSessionIdMissing,
    #[api_status(
        http = 400,
        biz = 331379,
        code = "ATTESTED_WORKER_REALTIME_REQUEST_ID_MISSING",
        message = "Realtime request id is missing"
    )]
    RealtimeRequestIdMissing,
    #[api_status(
        http = 400,
        biz = 331380,
        code = "ATTESTED_WORKER_REALTIME_NOISE_HANDSHAKE_MISSING",
        message = "Realtime Noise handshake is missing"
    )]
    RealtimeNoiseHandshakeMissing,
    #[api_status(
        http = 400,
        biz = 331381,
        code = "ATTESTED_WORKER_REALTIME_INBOUND_OPERATION_MISSING",
        message = "Realtime inbound operation is missing"
    )]
    RealtimeInboundOperationMissing,

    #[api_status(
        http = 400,
        biz = 331397,
        code = "ATTESTED_WORKER_REALTIME_WEBSOCKET_PAYLOAD_EMPTY",
        message = "Realtime WebSocket request payload is empty"
    )]
    RealtimeWebSocketPayloadEmpty,
    #[api_status(
        http = 400,
        biz = 331398,
        code = "ATTESTED_WORKER_REALTIME_WEBSOCKET_PAYLOAD_JSON_INVALID",
        message = "Realtime WebSocket request payload is not valid JSON"
    )]
    RealtimeWebSocketPayloadJsonInvalid,
    #[api_status(
        http = 400,
        biz = 331399,
        code = "ATTESTED_WORKER_REALTIME_WEBSOCKET_MESSAGE_TYPE_MISSING",
        message = "Realtime WebSocket message type is missing"
    )]
    RealtimeWebSocketMessageTypeMissing,
    #[api_status(
        http = 400,
        biz = 331400,
        code = "ATTESTED_WORKER_REALTIME_RESPONSE_APPEND_UNSUPPORTED",
        message = "Realtime response.append is unsupported"
    )]
    RealtimeResponseAppendUnsupported,
    #[api_status(
        http = 400,
        biz = 331401,
        code = "ATTESTED_WORKER_REALTIME_WEBSOCKET_REQUEST_TYPE_UNSUPPORTED",
        message = "Realtime WebSocket request type is unsupported"
    )]
    RealtimeWebSocketRequestTypeUnsupported,
    #[api_status(
        http = 400,
        biz = 331402,
        code = "ATTESTED_WORKER_REALTIME_SESSION_START_FRAME_MISSING",
        message = "Realtime session start frame is missing"
    )]
    RealtimeSessionStartFrameMissing,
    #[api_status(
        http = 400,
        biz = 331403,
        code = "ATTESTED_WORKER_REALTIME_TURN_QUEUE_RESTORE_FAILED",
        message = "Realtime turn queue could not be restored"
    )]
    RealtimeTurnQueueRestoreFailed,
    #[api_status(
        http = 400,
        biz = 331404,
        code = "ATTESTED_WORKER_REALTIME_CLIENT_MESSAGE_PAYLOAD_MISSING",
        message = "Realtime client message payload is missing"
    )]
    RealtimeClientMessagePayloadMissing,
    #[api_status(
        http = 400,
        biz = 331405,
        code = "ATTESTED_WORKER_REALTIME_TURN_REQUEST_ID_INVALID",
        message = "Realtime turn request id is invalid"
    )]
    RealtimeTurnRequestIdInvalid,
    #[api_status(
        http = 400,
        biz = 331406,
        code = "ATTESTED_WORKER_REALTIME_CLIENT_FRAME_KIND_UNEXPECTED",
        message = "Realtime client frame kind is unexpected"
    )]
    RealtimeClientFrameKindUnexpected,
    #[api_status(
        http = 502,
        biz = 331407,
        code = "ATTESTED_WORKER_REALTIME_UPSTREAM_MESSAGE_TYPE_UNSUPPORTED",
        message = "Realtime upstream message type is unsupported"
    )]
    RealtimeUpstreamMessageTypeUnsupported,
    #[api_status(
        http = 400,
        biz = 331408,
        code = "ATTESTED_WORKER_REALTIME_CODEX_FINGERPRINT_MISSING",
        message = "Realtime Codex fingerprint context is missing"
    )]
    RealtimeCodexFingerprintMissing,
    #[api_status(
        http = 400,
        biz = 331409,
        code = "ATTESTED_WORKER_REALTIME_CODEX_FINGERPRINT_INVALID",
        message = "Realtime Codex fingerprint context is invalid"
    )]
    RealtimeCodexFingerprintInvalid,

    #[api_status(
        http = 400,
        biz = 331411,
        code = "ATTESTED_WORKER_ACCOUNT_PROBE_CREDENTIAL_IDENTITY_MISMATCH",
        message = "Account probe credential identity does not match the request"
    )]
    AccountProbeCredentialIdentityMismatch,
    #[api_status(
        http = 400,
        biz = 331412,
        code = "ATTESTED_WORKER_COMPLETION_ROUTE_CREDENTIAL_IDENTITY_MISMATCH",
        message = "Completion route credential identity does not match the request"
    )]
    CompletionRouteCredentialIdentityMismatch,
    #[api_status(
        http = 400,
        biz = 331413,
        code = "ATTESTED_WORKER_COMPLETION_START_REQUEST_ID_MISMATCH",
        message = "Completion start request id does not match the decrypted request"
    )]
    CompletionStartRequestIdMismatch,
    #[api_status(
        http = 400,
        biz = 331414,
        code = "ATTESTED_WORKER_COMPLETION_START_PROVIDER_MISMATCH",
        message = "Completion start provider does not match the decrypted request"
    )]
    CompletionStartProviderMismatch,
    #[api_status(
        http = 400,
        biz = 331415,
        code = "ATTESTED_WORKER_COMPLETION_START_MODEL_MISMATCH",
        message = "Completion start model does not match the decrypted request"
    )]
    CompletionStartModelMismatch,
    #[api_status(
        http = 400,
        biz = 331416,
        code = "ATTESTED_WORKER_PROVISION_ACCOUNT_KEY_MISMATCH",
        message = "Provisioned account key does not match the prepared identity"
    )]
    ProvisionAccountKeyMismatch,
    #[api_status(
        http = 400,
        biz = 331417,
        code = "ATTESTED_WORKER_PROVISION_ACCOUNT_KEY_TYPE_MISMATCH",
        message = "Provisioned account key type does not match the prepared identity"
    )]
    ProvisionAccountKeyTypeMismatch,
    #[api_status(
        http = 400,
        biz = 331418,
        code = "ATTESTED_WORKER_PROVISION_CREDENTIAL_REGISTRATION_ID_MISMATCH",
        message = "Provisioned credential registration id does not match the request fence"
    )]
    ProvisionCredentialRegistrationIdMismatch,
    #[api_status(
        http = 400,
        biz = 331419,
        code = "ATTESTED_WORKER_PROVISION_CREDENTIAL_BINDING_ID_MISMATCH",
        message = "Provisioned credential binding id does not match the request fence"
    )]
    ProvisionCredentialBindingIdMismatch,
    #[api_status(
        http = 400,
        biz = 331420,
        code = "ATTESTED_WORKER_PROVISION_CREDENTIAL_RUNTIME_REVISION_MISMATCH",
        message = "Provisioned credential runtime revision does not match the request fence"
    )]
    ProvisionCredentialRuntimeRevisionMismatch,
    #[api_status(
        http = 400,
        biz = 331421,
        code = "ATTESTED_WORKER_PROVISION_CREDENTIAL_WORKER_GENERATION_MISMATCH",
        message = "Provisioned credential Worker generation does not match the request fence"
    )]
    ProvisionCredentialWorkerGenerationMismatch,
    #[api_status(
        http = 502,
        biz = 331598,
        code = "ATTESTED_WORKER_PARTNER_ACCOUNT_TIER_MISSING",
        message = "Partner LLM account probe did not return an account tier"
    )]
    PartnerAccountTierMissing,
    #[api_status(
        http = 400,
        biz = 331422,
        code = "ATTESTED_WORKER_ROUTE_MONITOR_CREDENTIAL_IDENTITY_MISMATCH",
        message = "Route monitor credential identity does not match the request"
    )]
    RouteMonitorCredentialIdentityMismatch,
    #[api_status(
        http = 400,
        biz = 331423,
        code = "ATTESTED_WORKER_REALTIME_FRAME_REQUEST_ID_MISMATCH",
        message = "Realtime frame request id does not match the session"
    )]
    RealtimeFrameRequestIdMismatch,
    #[api_status(
        http = 400,
        biz = 331424,
        code = "ATTESTED_WORKER_REALTIME_FRAME_PROVIDER_MISMATCH",
        message = "Realtime frame provider does not match the session"
    )]
    RealtimeFrameProviderMismatch,
    #[api_status(
        http = 400,
        biz = 331425,
        code = "ATTESTED_WORKER_REALTIME_FRAME_MODEL_MISMATCH",
        message = "Realtime frame model does not match the session"
    )]
    RealtimeFrameModelMismatch,
    #[api_status(
        http = 400,
        biz = 331426,
        code = "ATTESTED_WORKER_REALTIME_FRAME_INBOUND_OPERATION_MISMATCH",
        message = "Realtime frame inbound operation does not match the session"
    )]
    RealtimeFrameInboundOperationMismatch,
    #[api_status(
        http = 400,
        biz = 331427,
        code = "ATTESTED_WORKER_REALTIME_ROUTE_CREDENTIAL_IDENTITY_MISMATCH",
        message = "Realtime route credential identity does not match the request"
    )]
    RealtimeRouteCredentialIdentityMismatch,
    #[api_status(
        http = 503,
        biz = 331436,
        code = "ATTESTED_WORKER_SEV_SNP_GUEST_DEVICE_UNAVAILABLE",
        message = "SEV-SNP guest device is unavailable"
    )]
    SevSnpGuestDeviceUnavailable,
    #[api_status(
        http = 500,
        biz = 331437,
        code = "ATTESTED_WORKER_SEV_SNP_REPORT_REQUEST_FAILED",
        message = "SEV-SNP extended report request failed"
    )]
    SevSnpReportRequestFailed,
    #[api_status(
        http = 500,
        biz = 331438,
        code = "ATTESTED_WORKER_SEV_SNP_CERTIFICATE_CHAIN_MISSING",
        message = "SEV-SNP extended report certificate chain is missing"
    )]
    SevSnpCertificateChainMissing,
    #[api_status(
        http = 500,
        biz = 331439,
        code = "ATTESTED_WORKER_SEV_SNP_ARK_CERTIFICATE_MISSING",
        message = "SEV-SNP ARK certificate is missing"
    )]
    SevSnpArkCertificateMissing,
    #[api_status(
        http = 500,
        biz = 331440,
        code = "ATTESTED_WORKER_SEV_SNP_ARK_CERTIFICATE_PARSE_FAILED",
        message = "SEV-SNP ARK certificate could not be parsed"
    )]
    SevSnpArkCertificateParseFailed,
    #[api_status(
        http = 500,
        biz = 331441,
        code = "ATTESTED_WORKER_SEV_SNP_ARK_CERTIFICATE_PEM_ENCODING_FAILED",
        message = "SEV-SNP ARK certificate could not be encoded as PEM"
    )]
    SevSnpArkCertificatePemEncodingFailed,
    #[api_status(
        http = 500,
        biz = 331442,
        code = "ATTESTED_WORKER_SEV_SNP_ARK_CERTIFICATE_PEM_UTF8_INVALID",
        message = "SEV-SNP ARK certificate PEM is not valid UTF-8"
    )]
    SevSnpArkCertificatePemUtf8Invalid,
    #[api_status(
        http = 500,
        biz = 331443,
        code = "ATTESTED_WORKER_SEV_SNP_ASK_CERTIFICATE_MISSING",
        message = "SEV-SNP ASK certificate is missing"
    )]
    SevSnpAskCertificateMissing,
    #[api_status(
        http = 500,
        biz = 331444,
        code = "ATTESTED_WORKER_SEV_SNP_ASK_CERTIFICATE_PARSE_FAILED",
        message = "SEV-SNP ASK certificate could not be parsed"
    )]
    SevSnpAskCertificateParseFailed,
    #[api_status(
        http = 500,
        biz = 331445,
        code = "ATTESTED_WORKER_SEV_SNP_ASK_CERTIFICATE_PEM_ENCODING_FAILED",
        message = "SEV-SNP ASK certificate could not be encoded as PEM"
    )]
    SevSnpAskCertificatePemEncodingFailed,
    #[api_status(
        http = 500,
        biz = 331446,
        code = "ATTESTED_WORKER_SEV_SNP_ASK_CERTIFICATE_PEM_UTF8_INVALID",
        message = "SEV-SNP ASK certificate PEM is not valid UTF-8"
    )]
    SevSnpAskCertificatePemUtf8Invalid,
    #[api_status(
        http = 500,
        biz = 331447,
        code = "ATTESTED_WORKER_SEV_SNP_VEK_CERTIFICATE_MISSING",
        message = "SEV-SNP VCEK or VLEK certificate is missing"
    )]
    SevSnpVekCertificateMissing,
    #[api_status(
        http = 500,
        biz = 331448,
        code = "ATTESTED_WORKER_SEV_SNP_VEK_CERTIFICATE_PARSE_FAILED",
        message = "SEV-SNP VEK certificate could not be parsed"
    )]
    SevSnpVekCertificateParseFailed,
    #[api_status(
        http = 500,
        biz = 331449,
        code = "ATTESTED_WORKER_SEV_SNP_VEK_CERTIFICATE_PEM_ENCODING_FAILED",
        message = "SEV-SNP VEK certificate could not be encoded as PEM"
    )]
    SevSnpVekCertificatePemEncodingFailed,
    #[api_status(
        http = 500,
        biz = 331450,
        code = "ATTESTED_WORKER_SEV_SNP_VEK_CERTIFICATE_PEM_UTF8_INVALID",
        message = "SEV-SNP VEK certificate PEM is not valid UTF-8"
    )]
    SevSnpVekCertificatePemUtf8Invalid,
    #[api_status(
        http = 503,
        biz = 331451,
        code = "ATTESTED_WORKER_SEV_SNP_PLATFORM_UNSUPPORTED",
        message = "SEV-SNP attestation is not supported on this platform"
    )]
    SevSnpPlatformUnsupported,
    #[api_status(
        http = 502,
        biz = 331452,
        code = "ATTESTED_WORKER_EGRESS_PRIMARY_RESPONSE_JSON_INVALID",
        message = "Primary egress observation response is not valid JSON"
    )]
    EgressPrimaryResponseJsonInvalid,
    #[api_status(
        http = 502,
        biz = 331453,
        code = "ATTESTED_WORKER_EGRESS_PRIMARY_SERVICE_REJECTED",
        message = "Primary egress observation service reported failure"
    )]
    EgressPrimaryServiceRejected,
    #[api_status(
        http = 500,
        biz = 331454,
        code = "ATTESTED_WORKER_EGRESS_PRIMARY_CLOCK_READ_FAILED",
        message = "Primary egress observation system time could not be read"
    )]
    EgressPrimaryClockReadFailed,
    #[api_status(
        http = 500,
        biz = 331455,
        code = "ATTESTED_WORKER_EGRESS_PRIMARY_TIMESTAMP_OVERFLOW",
        message = "Primary egress observation timestamp exceeds the supported range"
    )]
    EgressPrimaryTimestampOverflow,
    #[api_status(
        http = 502,
        biz = 331456,
        code = "ATTESTED_WORKER_EGRESS_PRIMARY_OBSERVATION_INVALID",
        message = "Primary egress observation data is invalid"
    )]
    EgressPrimaryObservationInvalid,
    #[api_status(
        http = 502,
        biz = 331457,
        code = "ATTESTED_WORKER_EGRESS_FALLBACK_RESPONSE_JSON_INVALID",
        message = "Fallback egress observation response is not valid JSON"
    )]
    EgressFallbackResponseJsonInvalid,
    #[api_status(
        http = 502,
        biz = 331458,
        code = "ATTESTED_WORKER_EGRESS_FALLBACK_OBSERVATION_INVALID",
        message = "Fallback egress observation data is invalid"
    )]
    EgressFallbackObservationInvalid,
    #[api_status(
        http = 500,
        biz = 331459,
        code = "ATTESTED_WORKER_EGRESS_FALLBACK_CLOCK_READ_FAILED",
        message = "Fallback egress observation system time could not be read"
    )]
    EgressFallbackClockReadFailed,
    #[api_status(
        http = 500,
        biz = 331460,
        code = "ATTESTED_WORKER_EGRESS_FALLBACK_TIMESTAMP_OVERFLOW",
        message = "Fallback egress observation timestamp exceeds the supported range"
    )]
    EgressFallbackTimestampOverflow,
    #[api_status(
        http = 504,
        biz = 331461,
        code = "ATTESTED_WORKER_COMPLETION_UPSTREAM_STREAM_IDLE_TIMED_OUT",
        message = "Upstream completion stream remained idle beyond the allowed interval"
    )]
    CompletionUpstreamStreamIdleTimedOut,
    #[api_status(
        http = 503,
        biz = 331462,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_LEASE_CONNECTION_MISSING",
        message = "OpenAI Responses WebSocket lease has no active connection"
    )]
    OpenAiResponsesWebSocketLeaseConnectionMissing,
    #[api_status(
        http = 503,
        biz = 331463,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_CONNECTION_CLOSED",
        message = "OpenAI Responses WebSocket connection is closed"
    )]
    OpenAiResponsesWebSocketConnectionClosed,
    #[api_status(
        http = 504,
        biz = 331464,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_WRITE_TIMED_OUT",
        message = "OpenAI Responses WebSocket write timed out"
    )]
    OpenAiResponsesWebSocketWriteTimedOut,
    #[api_status(
        http = 503,
        biz = 331465,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_WRITE_FAILED",
        message = "OpenAI Responses WebSocket write failed"
    )]
    OpenAiResponsesWebSocketWriteFailed,
    #[api_status(
        http = 504,
        biz = 331466,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_READ_TIMED_OUT",
        message = "OpenAI Responses WebSocket read timed out"
    )]
    OpenAiResponsesWebSocketReadTimedOut,
    #[api_status(
        http = 503,
        biz = 331467,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_STREAM_CLOSED",
        message = "OpenAI Responses WebSocket stream closed"
    )]
    OpenAiResponsesWebSocketStreamClosed,
    #[api_status(
        http = 503,
        biz = 331468,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_READ_FAILED",
        message = "OpenAI Responses WebSocket read failed"
    )]
    OpenAiResponsesWebSocketReadFailed,
    #[api_status(
        http = 503,
        biz = 331469,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_HEALTH_CHECK_FAILED",
        message = "OpenAI Responses WebSocket health check failed"
    )]
    OpenAiResponsesWebSocketHealthCheckFailed,
    #[api_status(
        http = 503,
        biz = 331471,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_CONNECT_FAILED",
        message = "OpenAI Responses WebSocket connection failed"
    )]
    OpenAiResponsesWebSocketConnectFailed,
    #[api_status(
        http = 504,
        biz = 331473,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_PING_TIMED_OUT",
        message = "OpenAI Responses WebSocket ping timed out"
    )]
    OpenAiResponsesWebSocketPingTimedOut,
    #[api_status(
        http = 503,
        biz = 331474,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_PING_FAILED",
        message = "OpenAI Responses WebSocket ping failed"
    )]
    OpenAiResponsesWebSocketPingFailed,
    #[api_status(
        http = 503,
        biz = 331477,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_PONG_WRITE_FAILED",
        message = "OpenAI Responses WebSocket pong write failed"
    )]
    OpenAiResponsesWebSocketPongWriteFailed,
    #[api_status(
        http = 503,
        biz = 331478,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_BOUND_CONNECTION_UNAVAILABLE",
        message = "The bound OpenAI Responses WebSocket connection is unavailable"
    )]
    OpenAiResponsesWebSocketBoundConnectionUnavailable,
    #[api_status(
        http = 504,
        biz = 331479,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_POOL_ACQUIRE_TIMED_OUT",
        message = "OpenAI Responses WebSocket pool acquisition timed out"
    )]
    OpenAiResponsesWebSocketPoolAcquireTimedOut,
    #[api_status(
        http = 504,
        biz = 331480,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_CONNECT_TIMED_OUT",
        message = "OpenAI Responses WebSocket connection timed out"
    )]
    OpenAiResponsesWebSocketConnectTimedOut,
    #[api_status(
        http = 502,
        biz = 331481,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_EVENT_JSON_INVALID",
        message = "OpenAI Responses WebSocket returned invalid event JSON"
    )]
    OpenAiResponsesWebSocketEventJsonInvalid,
    #[api_status(
        http = 502,
        biz = 331482,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_FINAL_RESPONSE_SERIALIZATION_FAILED",
        message = "OpenAI Responses WebSocket final response could not be serialized"
    )]
    OpenAiResponsesWebSocketFinalResponseSerializationFailed,
    #[api_status(
        http = 502,
        biz = 331483,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_TERMINAL_RESPONSE_MISSING",
        message = "OpenAI Responses WebSocket ended without a terminal response"
    )]
    OpenAiResponsesWebSocketTerminalResponseMissing,
    #[api_status(
        http = 502,
        biz = 331484,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FAILURE_BIZ_CODE_INVALID",
        message = "Partner upstream connect failure bizCode is invalid"
    )]
    PartnerUpstreamConnectFailureBizCodeInvalid,
    #[api_status(
        http = 502,
        biz = 331485,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FAILURE_HTTP_CODE_INVALID",
        message = "Partner upstream connect failure httpCode is invalid"
    )]
    PartnerUpstreamConnectFailureHttpCodeInvalid,
    #[api_status(
        http = 502,
        biz = 331488,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CLOSE_BIZ_CODE_INVALID",
        message = "Partner upstream close frame bizCode is invalid"
    )]
    PartnerUpstreamCloseBizCodeInvalid,
    #[api_status(
        http = 502,
        biz = 331489,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CLOSE_HTTP_CODE_INVALID",
        message = "Partner upstream close frame httpCode is invalid"
    )]
    PartnerUpstreamCloseHttpCodeInvalid,
    #[api_status(
        http = 502,
        biz = 331492,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_ERROR_BIZ_CODE_INVALID",
        message = "Partner upstream error frame bizCode is invalid"
    )]
    PartnerUpstreamErrorBizCodeInvalid,
    #[api_status(
        http = 502,
        biz = 331493,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_ERROR_HTTP_CODE_INVALID",
        message = "Partner upstream error frame httpCode is invalid"
    )]
    PartnerUpstreamErrorHttpCodeInvalid,
    #[api_status(
        http = 502,
        biz = 331496,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FAILURE_IDENTITY_INVALID",
        message = "Partner upstream connect failure identity is invalid"
    )]
    PartnerUpstreamConnectFailureIdentityInvalid,
    #[api_status(
        http = 503,
        biz = 331497,
        code = "ATTESTED_WORKER_PARTNER_COORDINATOR_CONNECT_FAILED",
        message = "Partner upstream coordinator connection failed"
    )]
    PartnerCoordinatorConnectFailed,
    #[api_status(
        http = 503,
        biz = 331621,
        code = "ATTESTED_WORKER_PARTNER_COORDINATOR_REQUEST_FAILED",
        message = "Partner upstream coordinator RPC failed"
    )]
    PartnerCoordinatorRequestFailed,
    #[api_status(
        http = 502,
        biz = 331498,
        code = "ATTESTED_WORKER_PARTNER_COORDINATOR_REMOTE_ERROR_IDENTITY_MISSING",
        message = "Partner upstream coordinator error identity is missing"
    )]
    PartnerCoordinatorRemoteErrorIdentityMissing,
    #[api_status(
        http = 502,
        biz = 331499,
        code = "ATTESTED_WORKER_PARTNER_COORDINATOR_REMOTE_ERROR_IDENTITY_INCOMPLETE",
        message = "Partner upstream coordinator error identity is incomplete"
    )]
    PartnerCoordinatorRemoteErrorIdentityIncomplete,
    #[api_status(
        http = 502,
        biz = 331500,
        code = "ATTESTED_WORKER_PARTNER_COORDINATOR_REMOTE_ERROR_IDENTITY_INVALID",
        message = "Partner upstream coordinator error identity is invalid"
    )]
    PartnerCoordinatorRemoteErrorIdentityInvalid,
    #[api_status(
        http = 500,
        biz = 331501,
        code = "ATTESTED_WORKER_PARTNER_COORDINATOR_METADATA_INVALID",
        message = "Partner upstream coordinator request metadata is invalid"
    )]
    PartnerCoordinatorMetadataInvalid,
    #[api_status(
        http = 503,
        biz = 331502,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FRAME_SEND_FAILED",
        message = "Partner upstream connect frame could not be sent"
    )]
    PartnerUpstreamConnectFrameSendFailed,
    #[api_status(
        http = 504,
        biz = 331503,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_RESULT_TIMED_OUT",
        message = "Partner upstream connect result timed out"
    )]
    PartnerUpstreamConnectResultTimedOut,
    #[api_status(
        http = 503,
        biz = 331504,
        code = "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_RESULT_STREAM_CLOSED",
        message = "Partner upstream stream closed before the connect result"
    )]
    PartnerUpstreamConnectResultStreamClosed,
    #[api_status(
        http = 502,
        biz = 331505,
        code = "ATTESTED_WORKER_COMPLETION_RETRY_TERMINAL_ERROR_IDENTITY_MISSING",
        message = "Relay completion retry terminal error identity is missing"
    )]
    CompletionRetryTerminalErrorIdentityMissing,
    #[api_status(
        http = 502,
        biz = 331506,
        code = "ATTESTED_WORKER_COMPLETION_RETRY_TERMINAL_ERROR_IDENTITY_INCOMPLETE",
        message = "Relay completion retry terminal error identity is incomplete"
    )]
    CompletionRetryTerminalErrorIdentityIncomplete,
    #[api_status(
        http = 502,
        biz = 331507,
        code = "ATTESTED_WORKER_COMPLETION_RETRY_TERMINAL_ERROR_IDENTITY_INVALID",
        message = "Relay completion retry terminal error identity is invalid"
    )]
    CompletionRetryTerminalErrorIdentityInvalid,
    #[api_status(
        http = 500,
        biz = 331511,
        code = "ATTESTED_WORKER_FINGERPRINT_REGISTRY_REQUIRED",
        message = "Relay fingerprint registry is required"
    )]
    FingerprintRegistryRequired,
    #[api_status(
        http = 503,
        biz = 331512,
        code = "ATTESTED_WORKER_FINGERPRINT_INITIAL_BUNDLE_UNAVAILABLE",
        message = "Initial fingerprint bundle is unavailable"
    )]
    FingerprintInitialBundleUnavailable,
    #[api_status(
        http = 500,
        biz = 331513,
        code = "ATTESTED_WORKER_FINGERPRINT_BUNDLE_HASH_MISMATCH",
        message = "Fingerprint bundle hash does not match its payload"
    )]
    FingerprintBundleHashMismatch,
    #[api_status(
        http = 500,
        biz = 331514,
        code = "ATTESTED_WORKER_FINGERPRINT_BUNDLE_JSON_INVALID",
        message = "Fingerprint bundle JSON is invalid"
    )]
    FingerprintBundleJsonInvalid,
    #[api_status(
        http = 500,
        biz = 331515,
        code = "ATTESTED_WORKER_FINGERPRINT_BUNDLE_SCHEMA_UNSUPPORTED",
        message = "Fingerprint bundle schema is unsupported"
    )]
    FingerprintBundleSchemaUnsupported,
    #[api_status(
        http = 500,
        biz = 331516,
        code = "ATTESTED_WORKER_FINGERPRINT_BUNDLE_PROFILES_MISSING",
        message = "Fingerprint bundle has no profiles"
    )]
    FingerprintBundleProfilesMissing,
    #[api_status(
        http = 500,
        biz = 331517,
        code = "ATTESTED_WORKER_FINGERPRINT_BUNDLE_CAPABILITY_UNSUPPORTED",
        message = "Fingerprint bundle requires an unsupported Worker capability"
    )]
    FingerprintBundleCapabilityUnsupported,
    #[api_status(
        http = 409,
        biz = 331518,
        code = "ATTESTED_WORKER_FINGERPRINT_BUNDLE_REVISION_STALE",
        message = "Fingerprint bundle revision is stale"
    )]
    FingerprintBundleRevisionStale,
    #[api_status(
        http = 503,
        biz = 331519,
        code = "ATTESTED_WORKER_FINGERPRINT_BUNDLE_NOT_LOADED",
        message = "Fingerprint bundle is not loaded"
    )]
    FingerprintBundleNotLoaded,
    #[api_status(
        http = 503,
        biz = 331520,
        code = "ATTESTED_WORKER_FINGERPRINT_CONTROL_STREAM_OPEN_FAILED",
        message = "Fingerprint control stream could not be opened"
    )]
    FingerprintControlStreamOpenFailed,
    #[api_status(
        http = 503,
        biz = 331521,
        code = "ATTESTED_WORKER_FINGERPRINT_CONTROL_EVENT_SEND_FAILED",
        message = "Fingerprint control event could not be sent"
    )]
    FingerprintControlEventSendFailed,
    #[api_status(
        http = 502,
        biz = 331522,
        code = "ATTESTED_WORKER_FINGERPRINT_CONTROL_COMMAND_INVALID",
        message = "Relay fingerprint control command is invalid"
    )]
    FingerprintControlCommandInvalid,
    #[api_status(
        http = 500,
        biz = 331523,
        code = "ATTESTED_WORKER_OPENAI_PROFILE_ACCESS_TOKEN_MISSING",
        message = "OpenAI account profile access token is missing"
    )]
    OpenAiProfileAccessTokenMissing,
    #[api_status(
        http = 500,
        biz = 331524,
        code = "ATTESTED_WORKER_CLAUDE_OAUTH_PROFILE_AUTHORIZATION_HEADER_INVALID",
        message = "Claude OAuth profile authorization header is invalid"
    )]
    ClaudeOAuthProfileAuthorizationHeaderInvalid,
    #[api_status(
        http = 400,
        biz = 331525,
        code = "ATTESTED_WORKER_ACCOUNT_USAGE_PROBE_UNSUPPORTED",
        message = "The account credential does not support usage probing"
    )]
    AccountUsageProbeUnsupported,
    #[api_status(
        http = 500,
        biz = 331526,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_REGISTRY_REQUIRED",
        message = "Relay protocol schema registry is required"
    )]
    ProtocolSchemaRegistryRequired,
    #[api_status(
        http = 503,
        biz = 331527,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_INITIAL_BUNDLE_UNAVAILABLE",
        message = "Initial protocol schema bundle is unavailable"
    )]
    ProtocolSchemaInitialBundleUnavailable,
    #[api_status(
        http = 500,
        biz = 331528,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_BUNDLE_HASH_MISMATCH",
        message = "Protocol schema bundle hash does not match its payload"
    )]
    ProtocolSchemaBundleHashMismatch,
    #[api_status(
        http = 500,
        biz = 331529,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_BUNDLE_JSON_INVALID",
        message = "Protocol schema bundle JSON is invalid"
    )]
    ProtocolSchemaBundleJsonInvalid,
    #[api_status(
        http = 500,
        biz = 331530,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_BUNDLE_SCHEMA_UNSUPPORTED",
        message = "Protocol schema bundle schema is unsupported"
    )]
    ProtocolSchemaBundleSchemaUnsupported,
    #[api_status(
        http = 500,
        biz = 331531,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_BUNDLE_PROFILES_MISSING",
        message = "Protocol schema bundle has no profiles"
    )]
    ProtocolSchemaBundleProfilesMissing,
    #[api_status(
        http = 500,
        biz = 331532,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_BUNDLE_CAPABILITY_UNSUPPORTED",
        message = "Protocol schema bundle requires an unsupported Worker capability"
    )]
    ProtocolSchemaBundleCapabilityUnsupported,
    #[api_status(
        http = 409,
        biz = 331533,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_BUNDLE_REVISION_STALE",
        message = "Protocol schema bundle revision is stale"
    )]
    ProtocolSchemaBundleRevisionStale,
    #[api_status(
        http = 503,
        biz = 331534,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_BUNDLE_NOT_LOADED",
        message = "Protocol schema bundle is not loaded"
    )]
    ProtocolSchemaBundleNotLoaded,
    #[api_status(
        http = 500,
        biz = 331535,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_PROFILE_MISSING",
        message = "No protocol schema profile matches the upstream operation"
    )]
    ProtocolSchemaProfileMissing,
    #[api_status(
        http = 400,
        biz = 331536,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_REQUEST_JSON_INVALID",
        message = "Upstream request JSON is invalid for the protocol schema"
    )]
    ProtocolSchemaRequestJsonInvalid,
    #[api_status(
        http = 500,
        biz = 331537,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_REQUEST_JSON_SERIALIZATION_FAILED",
        message = "Projected upstream request could not be serialized"
    )]
    ProtocolSchemaRequestJsonSerializationFailed,
    #[api_status(
        http = 400,
        biz = 331538,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_REQUIRED_FIELD_MISSING",
        message = "A required upstream request field is missing"
    )]
    ProtocolSchemaRequiredFieldMissing,
    #[api_status(
        http = 503,
        biz = 331539,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_CONTROL_STREAM_OPEN_FAILED",
        message = "Protocol schema control stream could not be opened"
    )]
    ProtocolSchemaControlStreamOpenFailed,
    #[api_status(
        http = 503,
        biz = 331540,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_CONTROL_EVENT_SEND_FAILED",
        message = "Protocol schema control event could not be sent"
    )]
    ProtocolSchemaControlEventSendFailed,
    #[api_status(
        http = 502,
        biz = 331541,
        code = "ATTESTED_WORKER_PROTOCOL_SCHEMA_CONTROL_COMMAND_INVALID",
        message = "Relay protocol schema control command is invalid"
    )]
    ProtocolSchemaControlCommandInvalid,
    #[api_status(
        http = 400,
        biz = 331542,
        code = "ATTESTED_WORKER_RESPONSES_TOOL_DECLARATION_CONFLICT",
        message = "Responses tool declarations contain an ambiguous name"
    )]
    ResponsesToolDeclarationConflict,
    #[api_status(
        http = 400,
        biz = 331543,
        code = "ATTESTED_WORKER_RESPONSES_TOOL_CHOICE_INVALID",
        message = "Responses tool choice does not identify a declared callable tool"
    )]
    ResponsesToolChoiceInvalid,
    #[api_status(
        http = 502,
        biz = 331544,
        code = "ATTESTED_WORKER_CHAT_TO_RESPONSES_SERIALIZATION_FAILED",
        message = "Chat Completions output could not be serialized as OpenAI Responses"
    )]
    ChatToResponsesSerializationFailed,
    #[api_status(
        http = 502,
        biz = 331545,
        code = "ATTESTED_WORKER_COMPLETION_ADAPTER_TOOL_CALL_ARGUMENTS_INVALID",
        message = "Upstream completion tool-call arguments are invalid JSON"
    )]
    CompletionAdapterToolCallArgumentsInvalid,
    #[api_status(
        http = 400,
        biz = 331579,
        code = "ATTESTED_WORKER_COMPLETION_FRAME_VARIANT_MISSING",
        message = "Completion frame variant is missing"
    )]
    CompletionFrameVariantMissing,
    #[api_status(
        http = 400,
        biz = 331580,
        code = "ATTESTED_WORKER_REALTIME_FRAME_VARIANT_MISSING",
        message = "Realtime frame variant is missing"
    )]
    RealtimeFrameVariantMissing,
    #[api_status(
        http = 500,
        biz = 331581,
        code = "ATTESTED_WORKER_REALTIME_OUTBOUND_FRAME_KIND_INVALID",
        message = "Realtime outbound frame kind is invalid"
    )]
    RealtimeOutboundFrameKindInvalid,
    #[api_status(
        http = 500,
        biz = 331582,
        code = "ATTESTED_WORKER_CODEX_HTTP_REQUEST_COMPRESSION_FAILED",
        message = "Codex HTTP request body could not be compressed"
    )]
    CodexHttpRequestCompressionFailed,
    #[api_status(
        http = 503,
        biz = 331583,
        code = "ATTESTED_WORKER_MODERATION_CONFIG_UNAVAILABLE",
        message = "Moderation config is unavailable"
    )]
    ModerationConfigUnavailable,
    #[api_status(
        http = 500,
        biz = 331584,
        code = "ATTESTED_WORKER_MODERATION_CONFIG_HASH_MISMATCH",
        message = "Moderation config hash does not match its payload"
    )]
    ModerationConfigHashMismatch,
    #[api_status(
        http = 500,
        biz = 331585,
        code = "ATTESTED_WORKER_MODERATION_CONFIG_JSON_INVALID",
        message = "Moderation config JSON is invalid"
    )]
    ModerationConfigJsonInvalid,
    #[api_status(
        http = 503,
        biz = 331586,
        code = "ATTESTED_WORKER_MODERATION_EXECUTION_UNAVAILABLE",
        message = "Content moderation is temporarily unavailable"
    )]
    ModerationExecutionUnavailable,
    #[api_status(
        http = 502,
        biz = 331587,
        code = "ATTESTED_WORKER_MODERATION_RESULT_INVALID",
        message = "Content moderation returned an invalid structured result"
    )]
    ModerationResultInvalid,
    #[api_status(
        http = 503,
        biz = 331588,
        code = "ATTESTED_WORKER_MODERATION_RESULT_REPORT_FAILED",
        message = "Content moderation result could not be committed"
    )]
    ModerationResultReportFailed,
    #[api_status(
        http = 504,
        biz = 331594,
        code = "ATTESTED_WORKER_MODERATION_UPSTREAM_TIMED_OUT",
        message = "Content moderation upstream request timed out"
    )]
    ModerationUpstreamTimedOut,
    #[api_status(
        http = 403,
        biz = 331589,
        code = "ATTESTED_WORKER_MODERATION_CONTENT_BLOCKED",
        message = "The request was blocked by the content policy"
    )]
    ModerationContentBlocked,
    #[api_status(
        http = 500,
        biz = 331590,
        code = "ATTESTED_WORKER_COMPLETION_INPUT_TOKEN_LIMIT_MISSING",
        message = "Relay did not provide a model input token limit"
    )]
    CompletionInputTokenLimitMissing,
    #[api_status(
        http = 400,
        biz = 331591,
        code = "ATTESTED_WORKER_COMPLETION_INPUT_TOKEN_LIMIT_EXCEEDED",
        message = "The request exceeds the configured channel-model input token limit"
    )]
    CompletionInputTokenLimitExceeded,
    #[api_status(
        http = 400,
        biz = 331592,
        code = "ATTESTED_WORKER_MODERATION_SESSION_KEY_INVALID",
        message = "Moderation session key must be an empty value or a lowercase SHA-256 digest"
    )]
    ModerationSessionKeyInvalid,
    #[api_status(
        http = 504,
        biz = 331593,
        code = "ATTESTED_WORKER_ACCOUNT_MAINTENANCE_PROBE_TIMED_OUT",
        message = "Partner account maintenance probe timed out"
    )]
    AccountMaintenanceProbeTimedOut,
    #[api_status(
        http = 502,
        biz = 331596,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_UPSTREAM_REJECTION_UNCONFIRMED",
        message = "OAuth refresh endpoint rejected the request without a terminal token result"
    )]
    OAuthRefreshUpstreamRejectionUnconfirmed,
    #[api_status(
        http = 502,
        biz = 331597,
        code = "ATTESTED_WORKER_OAUTH_REFRESH_SCOPE_INVALID",
        message = "OAuth refresh request scope was rejected by the provider"
    )]
    OAuthRefreshScopeInvalid,
    #[api_status(
        http = 500,
        biz = 331601,
        code = "ATTESTED_WORKER_OPENAI_USAGE_PROFILE_REQUEST_BUILD_FAILED",
        message = "OpenAI usage profile request could not be built"
    )]
    OpenAiUsageProfileRequestBuildFailed,
    #[api_status(
        http = 502,
        biz = 331602,
        code = "ATTESTED_WORKER_OPENAI_USAGE_PROFILE_RESPONSE_READ_FAILED",
        message = "OpenAI usage profile response could not be read"
    )]
    OpenAiUsageProfileResponseReadFailed,
    #[api_status(
        http = 502,
        biz = 331603,
        code = "ATTESTED_WORKER_OPENAI_USAGE_PROFILE_RESPONSE_JSON_INVALID",
        message = "OpenAI usage profile response is not valid JSON"
    )]
    OpenAiUsageProfileResponseJsonInvalid,
    #[api_status(
        http = 502,
        biz = 331604,
        code = "ATTESTED_WORKER_OPENAI_USAGE_PROFILE_TIER_MISSING",
        message = "OpenAI usage profile response does not include a current account tier"
    )]
    OpenAiUsageProfileTierMissing,
    #[api_status(
        http = 503,
        biz = 331570,
        code = "ATTESTED_WORKER_UPSTREAM_BUNDLE_SET_MISMATCH",
        message = "Fingerprint and protocol schema bundles do not belong to the same release set"
    )]
    UpstreamBundleSetMismatch,
    #[api_status(
        http = 503,
        biz = 331610,
        code = "ATTESTED_WORKER_RUNTIME_POLICY_INITIAL_UNAVAILABLE",
        message = "Initial Worker runtime policy is unavailable"
    )]
    WorkerRuntimePolicyInitialUnavailable,
    #[api_status(
        http = 500,
        biz = 331611,
        code = "ATTESTED_WORKER_RUNTIME_POLICY_HASH_MISMATCH",
        message = "Worker runtime policy hash does not match its payload"
    )]
    WorkerRuntimePolicyHashMismatch,
    #[api_status(
        http = 500,
        biz = 331612,
        code = "ATTESTED_WORKER_RUNTIME_POLICY_JSON_INVALID",
        message = "Worker runtime policy JSON is invalid"
    )]
    WorkerRuntimePolicyJsonInvalid,
    #[api_status(
        http = 500,
        biz = 331613,
        code = "ATTESTED_WORKER_RUNTIME_POLICY_SCHEMA_UNSUPPORTED",
        message = "Worker runtime policy schema is unsupported"
    )]
    WorkerRuntimePolicySchemaUnsupported,
    #[api_status(
        http = 500,
        biz = 331614,
        code = "ATTESTED_WORKER_RUNTIME_POLICY_CAPABILITY_UNSUPPORTED",
        message = "Worker runtime policy requires an unsupported capability"
    )]
    WorkerRuntimePolicyCapabilityUnsupported,
    #[api_status(
        http = 409,
        biz = 331615,
        code = "ATTESTED_WORKER_RUNTIME_POLICY_REVISION_STALE",
        message = "Worker runtime policy revision is stale"
    )]
    WorkerRuntimePolicyRevisionStale,
    #[api_status(
        http = 503,
        biz = 331616,
        code = "ATTESTED_WORKER_RUNTIME_POLICY_NOT_LOADED",
        message = "Worker runtime policy is not loaded"
    )]
    WorkerRuntimePolicyNotLoaded,
    #[api_status(
        http = 503,
        biz = 331617,
        code = "ATTESTED_WORKER_RUNTIME_POLICY_CONTROL_UNAVAILABLE",
        message = "Worker runtime policy control stream is unavailable"
    )]
    WorkerRuntimePolicyControlUnavailable,
    #[api_status(
        http = 500,
        biz = 331546,
        code = "ATTESTED_WORKER_SEV_SNP_EVIDENCE_SERIALIZATION_FAILED",
        message = "SEV-SNP evidence could not be serialized"
    )]
    SevSnpEvidenceSerializationFailed,
    #[api_status(
        http = 500,
        biz = 331622,
        code = "ATTESTED_WORKER_CRITICAL_TASK_EXITED",
        message = "Worker critical background task exited unexpectedly"
    )]
    CriticalTaskExited,
    #[api_status(
        http = 500,
        biz = 331623,
        code = "ATTESTED_WORKER_RUNTIME_EXITED",
        message = "Worker runtime exited without lifecycle STOP"
    )]
    RuntimeExited,
    #[api_status(
        http = 500,
        biz = 331624,
        code = "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_AGGREGATION_STATE_INVALID",
        message = "OpenAI Responses WebSocket aggregation state is invalid"
    )]
    OpenAiResponsesWebSocketAggregationStateInvalid,
    #[api_status(
        http = 503,
        biz = 331625,
        code = "ATTESTED_WORKER_UPSTREAM_ERROR_RULES_INITIAL_FETCH_FAILED",
        message = "Initial upstream error rules could not be fetched from Relay"
    )]
    UpstreamErrorRulesInitialFetchFailed,
    #[api_status(
        http = 503,
        biz = 331626,
        code = "ATTESTED_WORKER_UPSTREAM_ERROR_RULES_NOT_LOADED",
        message = "Upstream error rules are not loaded"
    )]
    UpstreamErrorRulesNotLoaded,
    #[api_status(
        http = 500,
        biz = 331627,
        code = "ATTESTED_WORKER_UPSTREAM_ERROR_RULES_INVALID",
        message = "Upstream error rules payload is invalid"
    )]
    UpstreamErrorRulesInvalid,
    #[api_status(
        http = 500,
        biz = 331628,
        code = "ATTESTED_WORKER_UPSTREAM_ERROR_RULES_HASH_MISMATCH",
        message = "Upstream error rules hash does not match its payload"
    )]
    UpstreamErrorRulesHashMismatch,
    #[api_status(
        http = 500,
        biz = 331629,
        code = "ATTESTED_WORKER_UPSTREAM_ERROR_RULES_CAPABILITY_UNSUPPORTED",
        message = "Upstream error rules require an unsupported capability"
    )]
    UpstreamErrorRulesCapabilityUnsupported,
    #[api_status(
        http = 503,
        biz = 331630,
        code = "ATTESTED_WORKER_UPSTREAM_ERROR_RULES_CONTROL_STREAM_FAILED",
        message = "Upstream error rules control stream failed"
    )]
    UpstreamErrorRulesControlStreamFailed,
}
impl AttestedWorkerRuntimeStatus {
    pub(crate) fn from_compatibility_code(code: &str) -> Option<Self> {
        match code {
            "OpenAiResponsesWebSocketAggregationStateInvalid"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_AGGREGATION_STATE_INVALID" => {
                Some(Self::OpenAiResponsesWebSocketAggregationStateInvalid)
            }
            "TeeProfileParseFailed" | "ATTESTED_WORKER_TEE_PROFILE_PARSE_FAILED" => {
                Some(Self::TeeProfileParseFailed)
            }
            "SystemTimeReadFailed" | "ATTESTED_WORKER_SYSTEM_TIME_READ_FAILED" => {
                Some(Self::SystemTimeReadFailed)
            }
            "InternalGrpcServerOpenFailed" | "ATTESTED_WORKER_INTERNAL_GRPC_SERVER_OPEN_FAILED" => {
                Some(Self::InternalGrpcServerOpenFailed)
            }
            "PartnerAccountIdentityResolutionFailed"
            | "ATTESTED_WORKER_PARTNER_ACCOUNT_IDENTITY_RESOLUTION_FAILED" => {
                Some(Self::PartnerAccountIdentityResolutionFailed)
            }
            "AccountProbeClockReadFailed" | "ATTESTED_WORKER_ACCOUNT_PROBE_CLOCK_READ_FAILED" => {
                Some(Self::AccountProbeClockReadFailed)
            }
            "CredentialBindingSerializationFailed"
            | "ATTESTED_WORKER_CREDENTIAL_BINDING_SERIALIZATION_FAILED" => {
                Some(Self::CredentialBindingSerializationFailed)
            }
            "UpstreamAuthorizationHeaderInvalid"
            | "ATTESTED_WORKER_UPSTREAM_AUTHORIZATION_HEADER_INVALID" => {
                Some(Self::UpstreamAuthorizationHeaderInvalid)
            }
            "UpstreamHeaderInvalid" | "ATTESTED_WORKER_UPSTREAM_HEADER_INVALID" => {
                Some(Self::UpstreamHeaderInvalid)
            }
            "UpstreamJsonRequestSerializationFailed"
            | "ATTESTED_WORKER_UPSTREAM_JSON_REQUEST_SERIALIZATION_FAILED" => {
                Some(Self::UpstreamJsonRequestSerializationFailed)
            }
            "WorkerAttestationSerializationFailed"
            | "ATTESTED_WORKER_ATTESTATION_SERIALIZATION_FAILED" => {
                Some(Self::WorkerAttestationSerializationFailed)
            }
            "PartnerE2eeAttestationDocumentSerializationFailed"
            | "ATTESTED_WORKER_PARTNER_E2EE_ATTESTATION_DOCUMENT_SERIALIZATION_FAILED" => {
                Some(Self::PartnerE2eeAttestationDocumentSerializationFailed)
            }
            "PartnerE2eeAttestationTranscriptSerializationFailed"
            | "ATTESTED_WORKER_PARTNER_E2EE_ATTESTATION_TRANSCRIPT_SERIALIZATION_FAILED" => {
                Some(Self::PartnerE2eeAttestationTranscriptSerializationFailed)
            }
            "CompletionGrpcStreamReadFailed"
            | "ATTESTED_WORKER_COMPLETION_GRPC_STREAM_READ_FAILED" => {
                Some(Self::CompletionGrpcStreamReadFailed)
            }
            "CompletionSessionOpenFailed" | "ATTESTED_WORKER_COMPLETION_SESSION_OPEN_FAILED" => {
                Some(Self::CompletionSessionOpenFailed)
            }
            "CompletionResponseChannelClosed"
            | "ATTESTED_WORKER_COMPLETION_RESPONSE_CHANNEL_CLOSED" => {
                Some(Self::CompletionResponseChannelClosed)
            }
            "CompletionRetryRequestWriteFailed"
            | "ATTESTED_WORKER_COMPLETION_RETRY_REQUEST_WRITE_FAILED" => {
                Some(Self::CompletionRetryRequestWriteFailed)
            }
            "CompletionRetrySelectionTimedOut"
            | "ATTESTED_WORKER_COMPLETION_RETRY_SELECTION_TIMED_OUT" => {
                Some(Self::CompletionRetrySelectionTimedOut)
            }
            "CompletionRetrySelectionClosed"
            | "ATTESTED_WORKER_COMPLETION_RETRY_SELECTION_CLOSED" => {
                Some(Self::CompletionRetrySelectionClosed)
            }
            "CompletionResponseFragmentTooLarge"
            | "ATTESTED_WORKER_COMPLETION_RESPONSE_FRAGMENT_TOO_LARGE" => {
                Some(Self::CompletionResponseFragmentTooLarge)
            }
            "CompletionPayloadSerializationFailed"
            | "ATTESTED_WORKER_COMPLETION_PAYLOAD_SERIALIZATION_FAILED" => {
                Some(Self::CompletionPayloadSerializationFailed)
            }
            "CompletionPayloadEncryptionFailed"
            | "ATTESTED_WORKER_COMPLETION_PAYLOAD_ENCRYPTION_FAILED" => {
                Some(Self::CompletionPayloadEncryptionFailed)
            }
            "CompletionResponseMeasurementFailed"
            | "ATTESTED_WORKER_COMPLETION_RESPONSE_MEASUREMENT_FAILED" => {
                Some(Self::CompletionResponseMeasurementFailed)
            }
            "CompletionUsageReceiptSerializationFailed"
            | "ATTESTED_WORKER_COMPLETION_USAGE_RECEIPT_SERIALIZATION_FAILED" => {
                Some(Self::CompletionUsageReceiptSerializationFailed)
            }
            "RealtimeGrpcFrameReadFailed" | "ATTESTED_WORKER_REALTIME_GRPC_FRAME_READ_FAILED" => {
                Some(Self::RealtimeGrpcFrameReadFailed)
            }
            "RealtimeGrpcFrameWriteFailed" | "ATTESTED_WORKER_REALTIME_GRPC_FRAME_WRITE_FAILED" => {
                Some(Self::RealtimeGrpcFrameWriteFailed)
            }
            "RealtimeStartFrameReadFailed" | "ATTESTED_WORKER_REALTIME_START_FRAME_READ_FAILED" => {
                Some(Self::RealtimeStartFrameReadFailed)
            }
            "RealtimeSessionStartFrameWriteFailed"
            | "ATTESTED_WORKER_REALTIME_SESSION_START_FRAME_WRITE_FAILED" => {
                Some(Self::RealtimeSessionStartFrameWriteFailed)
            }
            "RealtimeStartMetadataReadFailed"
            | "ATTESTED_WORKER_REALTIME_START_METADATA_READ_FAILED" => {
                Some(Self::RealtimeStartMetadataReadFailed)
            }
            "RealtimeStartMetadataDecryptFailed"
            | "ATTESTED_WORKER_REALTIME_START_METADATA_DECRYPT_FAILED" => {
                Some(Self::RealtimeStartMetadataDecryptFailed)
            }
            "RealtimeClientFrameReadFailed"
            | "ATTESTED_WORKER_REALTIME_CLIENT_FRAME_READ_FAILED" => {
                Some(Self::RealtimeClientFrameReadFailed)
            }
            "RealtimeClientFrameDecryptFailed"
            | "ATTESTED_WORKER_REALTIME_CLIENT_FRAME_DECRYPT_FAILED" => {
                Some(Self::RealtimeClientFrameDecryptFailed)
            }
            "RealtimePingCloseFrameWriteFailed"
            | "ATTESTED_WORKER_REALTIME_PING_CLOSE_FRAME_WRITE_FAILED" => {
                Some(Self::RealtimePingCloseFrameWriteFailed)
            }
            "RealtimeCloseFrameWriteFailed"
            | "ATTESTED_WORKER_REALTIME_CLOSE_FRAME_WRITE_FAILED" => {
                Some(Self::RealtimeCloseFrameWriteFailed)
            }
            "RealtimeInvalidQueuedMessageCloseFrameWriteFailed"
            | "ATTESTED_WORKER_REALTIME_INVALID_QUEUED_MESSAGE_CLOSE_FRAME_WRITE_FAILED" => {
                Some(Self::RealtimeInvalidQueuedMessageCloseFrameWriteFailed)
            }
            "RealtimeQueuedPreflightCloseFrameWriteFailed"
            | "ATTESTED_WORKER_REALTIME_QUEUED_PREFLIGHT_CLOSE_FRAME_WRITE_FAILED" => {
                Some(Self::RealtimeQueuedPreflightCloseFrameWriteFailed)
            }
            "RealtimeUpstreamErrorCloseFrameWriteFailed"
            | "ATTESTED_WORKER_REALTIME_UPSTREAM_ERROR_CLOSE_FRAME_WRITE_FAILED" => {
                Some(Self::RealtimeUpstreamErrorCloseFrameWriteFailed)
            }
            "RealtimeWorkerFrameEncryptFailed"
            | "ATTESTED_WORKER_REALTIME_WORKER_FRAME_ENCRYPT_FAILED" => {
                Some(Self::RealtimeWorkerFrameEncryptFailed)
            }
            "RealtimeWorkerFrameWriteFailed"
            | "ATTESTED_WORKER_REALTIME_WORKER_FRAME_WRITE_FAILED" => {
                Some(Self::RealtimeWorkerFrameWriteFailed)
            }
            "RealtimeFailureReceiptWriteFailed"
            | "ATTESTED_WORKER_REALTIME_FAILURE_RECEIPT_WRITE_FAILED" => {
                Some(Self::RealtimeFailureReceiptWriteFailed)
            }
            "OpenAiResponsesWebSocketAuthorizationHeaderInvalid"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_AUTHORIZATION_HEADER_INVALID" => {
                Some(Self::OpenAiResponsesWebSocketAuthorizationHeaderInvalid)
            }
            "OpenAiResponsesWebSocketTurnStateHeaderInvalid"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_TURN_STATE_HEADER_INVALID" => {
                Some(Self::OpenAiResponsesWebSocketTurnStateHeaderInvalid)
            }
            "OpenAiResponsesWebSocketForwardedHeaderInvalid"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_FORWARDED_HEADER_INVALID" => {
                Some(Self::OpenAiResponsesWebSocketForwardedHeaderInvalid)
            }
            "OpenAiResponsesWebSocketFingerprintHeaderInvalid"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_FINGERPRINT_HEADER_INVALID" => {
                Some(Self::OpenAiResponsesWebSocketFingerprintHeaderInvalid)
            }
            "ExecutedOperationSerializationFailed"
            | "ATTESTED_WORKER_EXECUTED_OPERATION_SERIALIZATION_FAILED" => {
                Some(Self::ExecutedOperationSerializationFailed)
            }
            "CompletionHeaderCountOverflow"
            | "ATTESTED_WORKER_COMPLETION_HEADER_COUNT_OVERFLOW" => {
                Some(Self::CompletionHeaderCountOverflow)
            }
            "WorkerNoiseKeypairInitializationFailed"
            | "ATTESTED_WORKER_NOISE_KEYPAIR_INITIALIZATION_FAILED" => {
                Some(Self::WorkerNoiseKeypairInitializationFailed)
            }
            "UsageSigningPublicKeyDerivationFailed"
            | "ATTESTED_WORKER_USAGE_SIGNING_PUBLIC_KEY_DERIVATION_FAILED" => {
                Some(Self::UsageSigningPublicKeyDerivationFailed)
            }
            "CompletionNoiseSessionHandshakeFailed"
            | "ATTESTED_WORKER_COMPLETION_NOISE_SESSION_HANDSHAKE_FAILED" => {
                Some(Self::CompletionNoiseSessionHandshakeFailed)
            }
            "RealtimeNoiseSessionHandshakeFailed"
            | "ATTESTED_WORKER_REALTIME_NOISE_SESSION_HANDSHAKE_FAILED" => {
                Some(Self::RealtimeNoiseSessionHandshakeFailed)
            }
            "CompletionStartMetadataDecryptionFailed"
            | "ATTESTED_WORKER_COMPLETION_START_METADATA_DECRYPTION_FAILED" => {
                Some(Self::CompletionStartMetadataDecryptionFailed)
            }
            "CompletionStartChunkDecryptionFailed"
            | "ATTESTED_WORKER_COMPLETION_START_CHUNK_DECRYPTION_FAILED" => {
                Some(Self::CompletionStartChunkDecryptionFailed)
            }
            "CompletionStartMetadataJsonInvalid"
            | "ATTESTED_WORKER_COMPLETION_START_METADATA_JSON_INVALID" => {
                Some(Self::CompletionStartMetadataJsonInvalid)
            }
            "CompletionRequestBodyUtf8Invalid"
            | "ATTESTED_WORKER_COMPLETION_REQUEST_BODY_UTF8_INVALID" => {
                Some(Self::CompletionRequestBodyUtf8Invalid)
            }
            "SealedWorkerPayloadOpenFailed" | "ATTESTED_WORKER_SEALED_PAYLOAD_OPEN_FAILED" => {
                Some(Self::SealedWorkerPayloadOpenFailed)
            }
            "CompletionPartsEncryptionFailed"
            | "ATTESTED_WORKER_COMPLETION_PARTS_ENCRYPTION_FAILED" => {
                Some(Self::CompletionPartsEncryptionFailed)
            }
            "UsageReceiptJsonSerializationFailed"
            | "ATTESTED_WORKER_USAGE_RECEIPT_JSON_SERIALIZATION_FAILED" => {
                Some(Self::UsageReceiptJsonSerializationFailed)
            }
            "UsageReceiptSigningFailed" | "ATTESTED_WORKER_USAGE_RECEIPT_SIGNING_FAILED" => {
                Some(Self::UsageReceiptSigningFailed)
            }
            "CompletionBodyChunkDecryptionFailed"
            | "ATTESTED_WORKER_COMPLETION_BODY_CHUNK_DECRYPTION_FAILED" => {
                Some(Self::CompletionBodyChunkDecryptionFailed)
            }
            "SevSnpWorkerReportDataBuildFailed"
            | "ATTESTED_WORKER_SNP_REPORT_DATA_BUILD_FAILED" => {
                Some(Self::SevSnpWorkerReportDataBuildFailed)
            }
            "SevSnpWorkerDocumentBuildFailed"
            | "ATTESTED_WORKER_SNP_ATTESTATION_DOCUMENT_BUILD_FAILED" => {
                Some(Self::SevSnpWorkerDocumentBuildFailed)
            }
            "SevSnpPartnerPublicKeyEncodingInvalid"
            | "ATTESTED_WORKER_SNP_PARTNER_PUBLIC_KEY_ENCODING_INVALID" => {
                Some(Self::SevSnpPartnerPublicKeyEncodingInvalid)
            }
            "SevSnpPartnerReportDataBuildFailed"
            | "ATTESTED_WORKER_SNP_PARTNER_REPORT_DATA_BUILD_FAILED" => {
                Some(Self::SevSnpPartnerReportDataBuildFailed)
            }
            "SevSnpPartnerDocumentBuildFailed"
            | "ATTESTED_WORKER_SNP_PARTNER_ATTESTATION_DOCUMENT_BUILD_FAILED" => {
                Some(Self::SevSnpPartnerDocumentBuildFailed)
            }
            "PartnerAttestationPublicKeyEncodingInvalid"
            | "ATTESTED_WORKER_PARTNER_ATTESTATION_PUBLIC_KEY_ENCODING_INVALID" => {
                Some(Self::PartnerAttestationPublicKeyEncodingInvalid)
            }
            "ClaudeRequestWireSerializationFailed"
            | "ATTESTED_WORKER_CLAUDE_REQUEST_WIRE_SERIALIZATION_FAILED" => {
                Some(Self::ClaudeRequestWireSerializationFailed)
            }
            "ClaudeSignatureRetryWireSerializationFailed"
            | "ATTESTED_WORKER_CLAUDE_SIGNATURE_RETRY_WIRE_SERIALIZATION_FAILED" => {
                Some(Self::ClaudeSignatureRetryWireSerializationFailed)
            }
            "ClaudeToolSignatureRetryWireSerializationFailed"
            | "ATTESTED_WORKER_CLAUDE_TOOL_SIGNATURE_RETRY_WIRE_SERIALIZATION_FAILED" => {
                Some(Self::ClaudeToolSignatureRetryWireSerializationFailed)
            }
            "ClaudeRequestJsonInvalid" | "ATTESTED_WORKER_CLAUDE_REQUEST_JSON_INVALID" => {
                Some(Self::ClaudeRequestJsonInvalid)
            }
            "CompletionAdapterSourceBodyJsonInvalid"
            | "ATTESTED_WORKER_COMPLETION_ADAPTER_SOURCE_BODY_JSON_INVALID" => {
                Some(Self::CompletionAdapterSourceBodyJsonInvalid)
            }
            "CompletionAdapterUpstreamBodySerializationFailed"
            | "ATTESTED_WORKER_COMPLETION_ADAPTER_UPSTREAM_BODY_SERIALIZATION_FAILED" => {
                Some(Self::CompletionAdapterUpstreamBodySerializationFailed)
            }
            "CompletionReasoningBodyJsonInvalid"
            | "ATTESTED_WORKER_COMPLETION_REASONING_BODY_JSON_INVALID" => {
                Some(Self::CompletionReasoningBodyJsonInvalid)
            }
            "CompletionAdapterResponseUtf8Invalid"
            | "ATTESTED_WORKER_COMPLETION_ADAPTER_RESPONSE_UTF8_INVALID" => {
                Some(Self::CompletionAdapterResponseUtf8Invalid)
            }
            "CompletionAdapterResponseShapeInvalid"
            | "ATTESTED_WORKER_COMPLETION_ADAPTER_RESPONSE_SHAPE_INVALID" => {
                Some(Self::CompletionAdapterResponseShapeInvalid)
            }
            "CompletionHistoryBodyJsonInvalid"
            | "ATTESTED_WORKER_COMPLETION_HISTORY_BODY_JSON_INVALID" => {
                Some(Self::CompletionHistoryBodyJsonInvalid)
            }
            "CompletionHistoryBodySerializationFailed"
            | "ATTESTED_WORKER_COMPLETION_HISTORY_BODY_SERIALIZATION_FAILED" => {
                Some(Self::CompletionHistoryBodySerializationFailed)
            }
            "CompletionAdapterSseDataSerializationFailed"
            | "ATTESTED_WORKER_COMPLETION_ADAPTER_SSE_DATA_SERIALIZATION_FAILED" => {
                Some(Self::CompletionAdapterSseDataSerializationFailed)
            }
            "ResponsesToAnthropicSerializationFailed"
            | "ATTESTED_WORKER_RESPONSES_TO_ANTHROPIC_SERIALIZATION_FAILED" => {
                Some(Self::ResponsesToAnthropicSerializationFailed)
            }
            "ResponsesToChatSerializationFailed"
            | "ATTESTED_WORKER_RESPONSES_TO_CHAT_SERIALIZATION_FAILED" => {
                Some(Self::ResponsesToChatSerializationFailed)
            }
            "AnthropicToResponsesSerializationFailed"
            | "ATTESTED_WORKER_ANTHROPIC_TO_RESPONSES_SERIALIZATION_FAILED" => {
                Some(Self::AnthropicToResponsesSerializationFailed)
            }
            "CompletionAdapterSseEventUtf8Invalid"
            | "ATTESTED_WORKER_COMPLETION_ADAPTER_SSE_EVENT_UTF8_INVALID" => {
                Some(Self::CompletionAdapterSseEventUtf8Invalid)
            }
            "CompletionAdapterPendingSseUtf8Invalid"
            | "ATTESTED_WORKER_COMPLETION_ADAPTER_PENDING_SSE_UTF8_INVALID" => {
                Some(Self::CompletionAdapterPendingSseUtf8Invalid)
            }
            "OpenAiModelsResponseSerializationFailed"
            | "ATTESTED_WORKER_OPENAI_MODELS_RESPONSE_SERIALIZATION_FAILED" => {
                Some(Self::OpenAiModelsResponseSerializationFailed)
            }
            "OpenAiResponsesWebSocketBinaryUtf8Invalid"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_BINARY_UTF8_INVALID" => {
                Some(Self::OpenAiResponsesWebSocketBinaryUtf8Invalid)
            }
            "OpenAiMultipartHeadersUtf8Invalid"
            | "ATTESTED_WORKER_OPENAI_MULTIPART_HEADERS_UTF8_INVALID" => {
                Some(Self::OpenAiMultipartHeadersUtf8Invalid)
            }
            "OpenAiResponsesRequestJsonInvalid"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_REQUEST_JSON_INVALID" => {
                Some(Self::OpenAiResponsesRequestJsonInvalid)
            }
            "OpenAiRawBodyBase64Invalid" | "ATTESTED_WORKER_OPENAI_RAW_BODY_BASE64_INVALID" => {
                Some(Self::OpenAiRawBodyBase64Invalid)
            }
            "UpstreamResponseBodyTextDecodeFailed"
            | "ATTESTED_WORKER_UPSTREAM_RESPONSE_BODY_TEXT_DECODE_FAILED" => {
                Some(Self::UpstreamResponseBodyTextDecodeFailed)
            }
            "OpenAiResponsesWebSocketRequestSerializationFailed"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_REQUEST_SERIALIZATION_FAILED" => {
                Some(Self::OpenAiResponsesWebSocketRequestSerializationFailed)
            }
            "OpenAiResponseAdaptationFailed"
            | "ATTESTED_WORKER_OPENAI_RESPONSE_ADAPTATION_FAILED" => {
                Some(Self::OpenAiResponseAdaptationFailed)
            }
            "ClaudeResponseAdaptationFailed"
            | "ATTESTED_WORKER_CLAUDE_RESPONSE_ADAPTATION_FAILED" => {
                Some(Self::ClaudeResponseAdaptationFailed)
            }
            "OpenAiStreamAdaptationFailed" | "ATTESTED_WORKER_OPENAI_STREAM_ADAPTATION_FAILED" => {
                Some(Self::OpenAiStreamAdaptationFailed)
            }
            "ClaudeStreamAdaptationFailed" | "ATTESTED_WORKER_CLAUDE_STREAM_ADAPTATION_FAILED" => {
                Some(Self::ClaudeStreamAdaptationFailed)
            }
            "EgressPrimaryEndpointRejected"
            | "ATTESTED_WORKER_EGRESS_PRIMARY_ENDPOINT_REJECTED" => {
                Some(Self::EgressPrimaryEndpointRejected)
            }
            "EgressPrimaryRequestFailed" | "ATTESTED_WORKER_EGRESS_PRIMARY_REQUEST_FAILED" => {
                Some(Self::EgressPrimaryRequestFailed)
            }
            "EgressFallbackEndpointRejected"
            | "ATTESTED_WORKER_EGRESS_FALLBACK_ENDPOINT_REJECTED" => {
                Some(Self::EgressFallbackEndpointRejected)
            }
            "EgressFallbackRequestFailed" | "ATTESTED_WORKER_EGRESS_FALLBACK_REQUEST_FAILED" => {
                Some(Self::EgressFallbackRequestFailed)
            }
            "OpenAiModelsResponseJsonInvalid"
            | "ATTESTED_WORKER_OPENAI_MODELS_RESPONSE_JSON_INVALID" => {
                Some(Self::OpenAiModelsResponseJsonInvalid)
            }
            "OpenAiModelsResponseShapeInvalid"
            | "ATTESTED_WORKER_OPENAI_MODELS_RESPONSE_SHAPE_INVALID" => {
                Some(Self::OpenAiModelsResponseShapeInvalid)
            }
            "OpenAiModelsResponseEmpty" | "ATTESTED_WORKER_OPENAI_MODELS_RESPONSE_EMPTY" => {
                Some(Self::OpenAiModelsResponseEmpty)
            }
            "UpstreamStreamIncomplete" | "ATTESTED_WORKER_UPSTREAM_STREAM_INCOMPLETE" => {
                Some(Self::UpstreamStreamIncomplete)
            }
            "UsageOutcomeMissing" | "ATTESTED_WORKER_USAGE_OUTCOME_MISSING" => {
                Some(Self::UsageOutcomeMissing)
            }
            "PartnerUpstreamConnectResultFrameInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_RESULT_FRAME_INVALID" => {
                Some(Self::PartnerUpstreamConnectResultFrameInvalid)
            }
            "PartnerUpstreamConnectFailureIdentityMissing"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FAILURE_IDENTITY_MISSING" => {
                Some(Self::PartnerUpstreamConnectFailureIdentityMissing)
            }
            "PartnerUpstreamConnectFailureMessageMissing"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FAILURE_MESSAGE_MISSING" => {
                Some(Self::PartnerUpstreamConnectFailureMessageMissing)
            }
            "PartnerUpstreamConnectSuccessPipeIdMissing"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_SUCCESS_PIPE_ID_MISSING" => {
                Some(Self::PartnerUpstreamConnectSuccessPipeIdMissing)
            }
            "PartnerUpstreamConnectFailureErrorCodeInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FAILURE_ERROR_CODE_INVALID" => {
                Some(Self::PartnerUpstreamConnectFailureErrorCodeInvalid)
            }
            "PartnerUpstreamConnectFailureMessageInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FAILURE_MESSAGE_INVALID" => {
                Some(Self::PartnerUpstreamConnectFailureMessageInvalid)
            }
            "PartnerUpstreamConnectSuccessPipeIdInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_SUCCESS_PIPE_ID_INVALID" => {
                Some(Self::PartnerUpstreamConnectSuccessPipeIdInvalid)
            }
            "PartnerUpstreamCloseErrorCodeInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CLOSE_ERROR_CODE_INVALID" => {
                Some(Self::PartnerUpstreamCloseErrorCodeInvalid)
            }
            "PartnerUpstreamCloseErrorMessageMissing"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CLOSE_ERROR_MESSAGE_MISSING" => {
                Some(Self::PartnerUpstreamCloseErrorMessageMissing)
            }
            "PartnerUpstreamCloseErrorMessageInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CLOSE_ERROR_MESSAGE_INVALID" => {
                Some(Self::PartnerUpstreamCloseErrorMessageInvalid)
            }
            "PartnerUpstreamErrorCodeMissing"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_ERROR_CODE_MISSING" => {
                Some(Self::PartnerUpstreamErrorCodeMissing)
            }
            "PartnerUpstreamErrorCodeInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_ERROR_CODE_INVALID" => {
                Some(Self::PartnerUpstreamErrorCodeInvalid)
            }
            "PartnerUpstreamErrorMessageMissing"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_ERROR_MESSAGE_MISSING" => {
                Some(Self::PartnerUpstreamErrorMessageMissing)
            }
            "PartnerUpstreamErrorMessageInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_ERROR_MESSAGE_INVALID" => {
                Some(Self::PartnerUpstreamErrorMessageInvalid)
            }
            "PartnerUpstreamInboundFrameKindInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_INBOUND_FRAME_KIND_INVALID" => {
                Some(Self::PartnerUpstreamInboundFrameKindInvalid)
            }
            "ClaudeOAuthProfileResponseJsonInvalid"
            | "ATTESTED_WORKER_CLAUDE_OAUTH_PROFILE_RESPONSE_JSON_INVALID" => {
                Some(Self::ClaudeOAuthProfileResponseJsonInvalid)
            }
            "OpenAiCompletionTerminalPayloadInvalid"
            | "ATTESTED_WORKER_OPENAI_COMPLETION_TERMINAL_PAYLOAD_INVALID" => {
                Some(Self::OpenAiCompletionTerminalPayloadInvalid)
            }
            "ClaudeOAuthProfileResponseReadFailed"
            | "ATTESTED_WORKER_CLAUDE_OAUTH_PROFILE_RESPONSE_READ_FAILED" => {
                Some(Self::ClaudeOAuthProfileResponseReadFailed)
            }
            "CodexFingerprintContextMissing"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_CONTEXT_MISSING" => {
                Some(Self::CodexFingerprintContextMissing)
            }
            "RealtimePreflightFailureCloseFrameWriteFailed"
            | "ATTESTED_WORKER_REALTIME_PREFLIGHT_FAILURE_CLOSE_FRAME_WRITE_FAILED" => {
                Some(Self::RealtimePreflightFailureCloseFrameWriteFailed)
            }
            "RealtimeUpstreamEndedCloseFrameWriteFailed"
            | "ATTESTED_WORKER_REALTIME_UPSTREAM_ENDED_CLOSE_FRAME_WRITE_FAILED" => {
                Some(Self::RealtimeUpstreamEndedCloseFrameWriteFailed)
            }
            "RealtimeUpstreamCloseMessageFrameWriteFailed"
            | "ATTESTED_WORKER_REALTIME_UPSTREAM_CLOSE_MESSAGE_FRAME_WRITE_FAILED" => {
                Some(Self::RealtimeUpstreamCloseMessageFrameWriteFailed)
            }
            "ConfigInternalGrpcAddressInvalid"
            | "ATTESTED_WORKER_CONFIG_INTERNAL_GRPC_ADDRESS_INVALID" => {
                Some(Self::ConfigInternalGrpcAddressInvalid)
            }
            "ConfigWorkerIdMissing" | "ATTESTED_WORKER_CONFIG_WORKER_ID_MISSING" => {
                Some(Self::ConfigWorkerIdMissing)
            }
            "ConfigWorkerIncarnationIdInvalid"
            | "ATTESTED_WORKER_CONFIG_WORKER_INCARNATION_ID_INVALID" => {
                Some(Self::ConfigWorkerIncarnationIdInvalid)
            }
            "ConfigWorkerVersionMissing" | "ATTESTED_WORKER_CONFIG_WORKER_VERSION_MISSING" => {
                Some(Self::ConfigWorkerVersionMissing)
            }
            "ConfigSevSnpVmplInvalid" | "ATTESTED_WORKER_CONFIG_SEV_SNP_VMPL_INVALID" => {
                Some(Self::ConfigSevSnpVmplInvalid)
            }
            "ConfigInternalGrpcBindAddressInvalid"
            | "ATTESTED_WORKER_CONFIG_INTERNAL_GRPC_BIND_ADDRESS_INVALID" => {
                Some(Self::ConfigInternalGrpcBindAddressInvalid)
            }
            "ConfigRelayGrpcTargetMissing" | "ATTESTED_WORKER_CONFIG_RELAY_GRPC_TARGET_MISSING" => {
                Some(Self::ConfigRelayGrpcTargetMissing)
            }
            "ConfigWorkerApiKeyMissing" | "ATTESTED_WORKER_CONFIG_WORKER_API_KEY_MISSING" => {
                Some(Self::ConfigWorkerApiKeyMissing)
            }
            "ModelCapabilityInputJsonInvalid"
            | "ATTESTED_WORKER_MODEL_CAPABILITY_INPUT_JSON_INVALID" => {
                Some(Self::ModelCapabilityInputJsonInvalid)
            }
            "ModelCapabilityModelListEmpty"
            | "ATTESTED_WORKER_MODEL_CAPABILITY_MODEL_LIST_EMPTY" => {
                Some(Self::ModelCapabilityModelListEmpty)
            }
            "ModelCapabilitySerializationFailed"
            | "ATTESTED_WORKER_MODEL_CAPABILITY_SERIALIZATION_FAILED" => {
                Some(Self::ModelCapabilitySerializationFailed)
            }
            "AccountStatusRelayConnectFailed"
            | "ATTESTED_WORKER_ACCOUNT_STATUS_RELAY_CONNECT_FAILED" => {
                Some(Self::AccountStatusRelayConnectFailed)
            }
            "AccountStatusWorkerApiKeyMissing"
            | "ATTESTED_WORKER_ACCOUNT_STATUS_WORKER_API_KEY_MISSING" => {
                Some(Self::AccountStatusWorkerApiKeyMissing)
            }
            "AccountStatusMetadataInvalid" | "ATTESTED_WORKER_ACCOUNT_STATUS_METADATA_INVALID" => {
                Some(Self::AccountStatusMetadataInvalid)
            }
            "AccountStatusRpcFailed" | "ATTESTED_WORKER_ACCOUNT_STATUS_RPC_FAILED" => {
                Some(Self::AccountStatusRpcFailed)
            }
            "CompletionRequestMetadataFrameMissing"
            | "ATTESTED_WORKER_COMPLETION_REQUEST_METADATA_FRAME_MISSING" => {
                Some(Self::CompletionRequestMetadataFrameMissing)
            }
            "CompletionMetadataChunkInitialSequenceInvalid"
            | "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_INITIAL_SEQUENCE_INVALID" => {
                Some(Self::CompletionMetadataChunkInitialSequenceInvalid)
            }
            "CompletionMetadataChunkSequenceMismatch"
            | "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_SEQUENCE_MISMATCH" => {
                Some(Self::CompletionMetadataChunkSequenceMismatch)
            }
            "CompletionMetadataChunkIndexMismatch"
            | "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_INDEX_MISMATCH" => {
                Some(Self::CompletionMetadataChunkIndexMismatch)
            }
            "CompletionMetadataChunkCountInvalid"
            | "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_COUNT_INVALID" => {
                Some(Self::CompletionMetadataChunkCountInvalid)
            }
            "CompletionMetadataChunkBase64Invalid"
            | "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_BASE64_INVALID" => {
                Some(Self::CompletionMetadataChunkBase64Invalid)
            }
            "CompletionMetadataSizeExceeded"
            | "ATTESTED_WORKER_COMPLETION_METADATA_SIZE_EXCEEDED" => {
                Some(Self::CompletionMetadataSizeExceeded)
            }
            "CompletionMetadataFinalFlagInvalid"
            | "ATTESTED_WORKER_COMPLETION_METADATA_FINAL_FLAG_INVALID" => {
                Some(Self::CompletionMetadataFinalFlagInvalid)
            }
            "CompletionMetadataChunkMissing"
            | "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_MISSING" => {
                Some(Self::CompletionMetadataChunkMissing)
            }
            "CompletionBodyBeforeMetadataComplete"
            | "ATTESTED_WORKER_COMPLETION_BODY_BEFORE_METADATA_COMPLETE" => {
                Some(Self::CompletionBodyBeforeMetadataComplete)
            }
            "CompletionBodyFrameRequestIdMismatch"
            | "ATTESTED_WORKER_COMPLETION_BODY_FRAME_REQUEST_ID_MISMATCH" => {
                Some(Self::CompletionBodyFrameRequestIdMismatch)
            }
            "CompletionBodyFrameSequenceMismatch"
            | "ATTESTED_WORKER_COMPLETION_BODY_FRAME_SEQUENCE_MISMATCH" => {
                Some(Self::CompletionBodyFrameSequenceMismatch)
            }
            "CompletionBodyChunkDataMissing"
            | "ATTESTED_WORKER_COMPLETION_BODY_CHUNK_DATA_MISSING" => {
                Some(Self::CompletionBodyChunkDataMissing)
            }
            "CompletionRequestBodySizeExceeded"
            | "ATTESTED_WORKER_COMPLETION_REQUEST_BODY_SIZE_EXCEEDED" => {
                Some(Self::CompletionRequestBodySizeExceeded)
            }
            "CompletionBodyEndPayloadPresent"
            | "ATTESTED_WORKER_COMPLETION_BODY_END_PAYLOAD_PRESENT" => {
                Some(Self::CompletionBodyEndPayloadPresent)
            }
            "CompletionBodyFrameKindInvalid"
            | "ATTESTED_WORKER_COMPLETION_BODY_FRAME_KIND_INVALID" => {
                Some(Self::CompletionBodyFrameKindInvalid)
            }
            "CompletionBodyEndFrameMissing"
            | "ATTESTED_WORKER_COMPLETION_BODY_END_FRAME_MISSING" => {
                Some(Self::CompletionBodyEndFrameMissing)
            }
            "CompletionRetryMetadataInvalid"
            | "ATTESTED_WORKER_COMPLETION_RETRY_METADATA_INVALID" => {
                Some(Self::CompletionRetryMetadataInvalid)
            }
            "ProvisionCredentialFieldsMissing"
            | "ATTESTED_WORKER_PROVISION_CREDENTIAL_FIELDS_MISSING" => {
                Some(Self::ProvisionCredentialFieldsMissing)
            }
            "UsageSigningPublicKeyMismatch"
            | "ATTESTED_WORKER_USAGE_SIGNING_PUBLIC_KEY_MISMATCH" => {
                Some(Self::UsageSigningPublicKeyMismatch)
            }
            "CompletionMetadataFrameKindInvalid"
            | "ATTESTED_WORKER_COMPLETION_METADATA_FRAME_KIND_INVALID" => {
                Some(Self::CompletionMetadataFrameKindInvalid)
            }
            "CompletionMetadataFrameRequestIdMismatch"
            | "ATTESTED_WORKER_COMPLETION_METADATA_FRAME_REQUEST_ID_MISMATCH" => {
                Some(Self::CompletionMetadataFrameRequestIdMismatch)
            }
            "CompletionMetadataFrameSequenceInvalid"
            | "ATTESTED_WORKER_COMPLETION_METADATA_FRAME_SEQUENCE_INVALID" => {
                Some(Self::CompletionMetadataFrameSequenceInvalid)
            }
            "CompletionMetadataFramePayloadMissing"
            | "ATTESTED_WORKER_COMPLETION_METADATA_FRAME_PAYLOAD_MISSING" => {
                Some(Self::CompletionMetadataFramePayloadMissing)
            }
            "CompletionMetadataChunkFrameKindInvalid"
            | "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_FRAME_KIND_INVALID" => {
                Some(Self::CompletionMetadataChunkFrameKindInvalid)
            }
            "CompletionMetadataChunkFrameRequestIdMismatch"
            | "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_FRAME_REQUEST_ID_MISMATCH" => {
                Some(Self::CompletionMetadataChunkFrameRequestIdMismatch)
            }
            "CompletionMetadataChunkFramePayloadMissing"
            | "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_FRAME_PAYLOAD_MISSING" => {
                Some(Self::CompletionMetadataChunkFramePayloadMissing)
            }
            "CompletionMetadataChunkPayloadRequestIdMismatch"
            | "ATTESTED_WORKER_COMPLETION_METADATA_CHUNK_PAYLOAD_REQUEST_ID_MISMATCH" => {
                Some(Self::CompletionMetadataChunkPayloadRequestIdMismatch)
            }
            "CompletionMetadataRequestIdMismatch"
            | "ATTESTED_WORKER_COMPLETION_METADATA_REQUEST_ID_MISMATCH" => {
                Some(Self::CompletionMetadataRequestIdMismatch)
            }
            "CompletionMetadataModelMismatch"
            | "ATTESTED_WORKER_COMPLETION_METADATA_MODEL_MISMATCH" => {
                Some(Self::CompletionMetadataModelMismatch)
            }
            "CompletionBodyLengthMismatch" | "ATTESTED_WORKER_COMPLETION_BODY_LENGTH_MISMATCH" => {
                Some(Self::CompletionBodyLengthMismatch)
            }
            "CompletionBodyDigestMismatch" | "ATTESTED_WORKER_COMPLETION_BODY_DIGEST_MISMATCH" => {
                Some(Self::CompletionBodyDigestMismatch)
            }
            "CompletionBodyEncodingUnsupported"
            | "ATTESTED_WORKER_COMPLETION_BODY_ENCODING_UNSUPPORTED" => {
                Some(Self::CompletionBodyEncodingUnsupported)
            }
            "CanonicalCompletionRequestInvalid"
            | "ATTESTED_WORKER_CANONICAL_COMPLETION_REQUEST_INVALID" => {
                Some(Self::CanonicalCompletionRequestInvalid)
            }
            "CompletionIngressJsonRequired"
            | "ATTESTED_WORKER_COMPLETION_INGRESS_JSON_REQUIRED" => {
                Some(Self::CompletionIngressJsonRequired)
            }
            "UsageExecutedOperationMissing"
            | "ATTESTED_WORKER_USAGE_EXECUTED_OPERATION_MISSING" => {
                Some(Self::UsageExecutedOperationMissing)
            }
            "CompletionBodyChunkPayloadMissing"
            | "ATTESTED_WORKER_COMPLETION_BODY_CHUNK_PAYLOAD_MISSING" => {
                Some(Self::CompletionBodyChunkPayloadMissing)
            }
            "PartnerRouteOwnerUserIdMissing"
            | "ATTESTED_WORKER_PARTNER_ROUTE_OWNER_USER_ID_MISSING" => {
                Some(Self::PartnerRouteOwnerUserIdMissing)
            }
            "PartnerRouteInstanceIdMissing"
            | "ATTESTED_WORKER_PARTNER_ROUTE_INSTANCE_ID_MISSING" => {
                Some(Self::PartnerRouteInstanceIdMissing)
            }
            "CompletionSessionStartFrameMissing"
            | "ATTESTED_WORKER_COMPLETION_SESSION_START_FRAME_MISSING" => {
                Some(Self::CompletionSessionStartFrameMissing)
            }
            "CompletionSessionStartFrameKindInvalid"
            | "ATTESTED_WORKER_COMPLETION_SESSION_START_FRAME_KIND_INVALID" => {
                Some(Self::CompletionSessionStartFrameKindInvalid)
            }
            "CompletionSessionStartFrameSequenceInvalid"
            | "ATTESTED_WORKER_COMPLETION_SESSION_START_FRAME_SEQUENCE_INVALID" => {
                Some(Self::CompletionSessionStartFrameSequenceInvalid)
            }
            "ProvisionSealedPayloadMissing"
            | "ATTESTED_WORKER_PROVISION_SEALED_PAYLOAD_MISSING" => {
                Some(Self::ProvisionSealedPayloadMissing)
            }
            "AccountMaintenanceOperationMissing"
            | "ATTESTED_WORKER_ACCOUNT_MAINTENANCE_OPERATION_MISSING" => {
                Some(Self::AccountMaintenanceOperationMissing)
            }
            "AccountBenefitsFailed" | "ATTESTED_WORKER_ACCOUNT_BENEFITS_FAILED" => {
                Some(Self::AccountBenefitsFailed)
            }
            "UpstreamRouteModeMissing" | "ATTESTED_WORKER_UPSTREAM_ROUTE_MODE_MISSING" => {
                Some(Self::UpstreamRouteModeMissing)
            }
            "UpstreamRouteModeUnsupported" | "ATTESTED_WORKER_UPSTREAM_ROUTE_MODE_UNSUPPORTED" => {
                Some(Self::UpstreamRouteModeUnsupported)
            }
            "UpstreamHeaderValueInvalid" | "ATTESTED_WORKER_UPSTREAM_HEADER_VALUE_INVALID" => {
                Some(Self::UpstreamHeaderValueInvalid)
            }
            "UpstreamHeaderNameInvalid" | "ATTESTED_WORKER_UPSTREAM_HEADER_NAME_INVALID" => {
                Some(Self::UpstreamHeaderNameInvalid)
            }
            "ClaudeEndpointUnsupported" | "ATTESTED_WORKER_CLAUDE_ENDPOINT_UNSUPPORTED" => {
                Some(Self::ClaudeEndpointUnsupported)
            }
            "CompletionReasoningEffortMismatch"
            | "ATTESTED_WORKER_COMPLETION_REASONING_EFFORT_MISMATCH" => {
                Some(Self::CompletionReasoningEffortMismatch)
            }
            "CompletionReasoningEffortUnsupported"
            | "ATTESTED_WORKER_COMPLETION_REASONING_EFFORT_UNSUPPORTED" => {
                Some(Self::CompletionReasoningEffortUnsupported)
            }
            "CompletionUpstreamOperationMissing"
            | "ATTESTED_WORKER_COMPLETION_UPSTREAM_OPERATION_MISSING" => {
                Some(Self::CompletionUpstreamOperationMissing)
            }
            "ResponsesRequestBodyObjectRequired"
            | "ATTESTED_WORKER_RESPONSES_REQUEST_BODY_OBJECT_REQUIRED" => {
                Some(Self::ResponsesRequestBodyObjectRequired)
            }
            "ChatCompletionsRequestBodyObjectRequired"
            | "ATTESTED_WORKER_CHAT_COMPLETIONS_REQUEST_BODY_OBJECT_REQUIRED" => {
                Some(Self::ChatCompletionsRequestBodyObjectRequired)
            }
            "ChatCompletionsMessagesArrayRequired"
            | "ATTESTED_WORKER_CHAT_COMPLETIONS_MESSAGES_ARRAY_REQUIRED" => {
                Some(Self::ChatCompletionsMessagesArrayRequired)
            }
            "ChatCompletionsMessagesMissing"
            | "ATTESTED_WORKER_CHAT_COMPLETIONS_MESSAGES_MISSING" => {
                Some(Self::ChatCompletionsMessagesMissing)
            }
            "ClaudeMessagesRequestBodyObjectRequired"
            | "ATTESTED_WORKER_CLAUDE_MESSAGES_REQUEST_BODY_OBJECT_REQUIRED" => {
                Some(Self::ClaudeMessagesRequestBodyObjectRequired)
            }
            "ClaudeMessagesArrayRequired" | "ATTESTED_WORKER_CLAUDE_MESSAGES_ARRAY_REQUIRED" => {
                Some(Self::ClaudeMessagesArrayRequired)
            }
            "ClaudeMessagesMissing" | "ATTESTED_WORKER_CLAUDE_MESSAGES_MISSING" => {
                Some(Self::ClaudeMessagesMissing)
            }
            "ResponsesInputMissing" | "ATTESTED_WORKER_RESPONSES_INPUT_MISSING" => {
                Some(Self::ResponsesInputMissing)
            }
            "ResponsesMessagesMissing" | "ATTESTED_WORKER_RESPONSES_MESSAGES_MISSING" => {
                Some(Self::ResponsesMessagesMissing)
            }
            "ChatGptAccountIdMissing" | "ATTESTED_WORKER_CHATGPT_ACCOUNT_ID_MISSING" => {
                Some(Self::ChatGptAccountIdMissing)
            }
            "ChatGptUsageAccountIdMissing" | "ATTESTED_WORKER_CHATGPT_USAGE_ACCOUNT_ID_MISSING" => {
                Some(Self::ChatGptUsageAccountIdMissing)
            }
            "OpenAiInputTokenCountMissing" | "ATTESTED_WORKER_OPENAI_INPUT_TOKEN_COUNT_MISSING" => {
                Some(Self::OpenAiInputTokenCountMissing)
            }
            "OpenAiEndpointUnsupported" | "ATTESTED_WORKER_OPENAI_ENDPOINT_UNSUPPORTED" => {
                Some(Self::OpenAiEndpointUnsupported)
            }
            "CodexEndpointUnsupported" | "ATTESTED_WORKER_CODEX_ENDPOINT_UNSUPPORTED" => {
                Some(Self::CodexEndpointUnsupported)
            }
            "OpenAiImageRequestBodyObjectRequired"
            | "ATTESTED_WORKER_OPENAI_IMAGE_REQUEST_BODY_OBJECT_REQUIRED" => {
                Some(Self::OpenAiImageRequestBodyObjectRequired)
            }
            "OpenAiImagePromptMissing" | "ATTESTED_WORKER_OPENAI_IMAGE_PROMPT_MISSING" => {
                Some(Self::OpenAiImagePromptMissing)
            }
            "OpenAiImageEditInputMissing" | "ATTESTED_WORKER_OPENAI_IMAGE_EDIT_INPUT_MISSING" => {
                Some(Self::OpenAiImageEditInputMissing)
            }
            "CodexImageCountUnsupported" | "ATTESTED_WORKER_CODEX_IMAGE_COUNT_UNSUPPORTED" => {
                Some(Self::CodexImageCountUnsupported)
            }
            "CodexImageResponseDataMissing"
            | "ATTESTED_WORKER_CODEX_IMAGE_RESPONSE_DATA_MISSING" => {
                Some(Self::CodexImageResponseDataMissing)
            }
            "OpenAiImageEditMultipartPromptMissing"
            | "ATTESTED_WORKER_OPENAI_IMAGE_EDIT_MULTIPART_PROMPT_MISSING" => {
                Some(Self::OpenAiImageEditMultipartPromptMissing)
            }
            "OpenAiImageEditMultipartFileMissing"
            | "ATTESTED_WORKER_OPENAI_IMAGE_EDIT_MULTIPART_FILE_MISSING" => {
                Some(Self::OpenAiImageEditMultipartFileMissing)
            }
            "MultipartBoundaryParameterMissing"
            | "ATTESTED_WORKER_MULTIPART_BOUNDARY_PARAMETER_MISSING" => {
                Some(Self::MultipartBoundaryParameterMissing)
            }
            "MultipartBoundaryValueMissing"
            | "ATTESTED_WORKER_MULTIPART_BOUNDARY_VALUE_MISSING" => {
                Some(Self::MultipartBoundaryValueMissing)
            }
            "MultipartPartInvalid" | "ATTESTED_WORKER_MULTIPART_PART_INVALID" => {
                Some(Self::MultipartPartInvalid)
            }
            "OpenAiImageEditMultipartFileEmpty"
            | "ATTESTED_WORKER_OPENAI_IMAGE_EDIT_MULTIPART_FILE_EMPTY" => {
                Some(Self::OpenAiImageEditMultipartFileEmpty)
            }
            "RawUpstreamBodyMissing" | "ATTESTED_WORKER_RAW_UPSTREAM_BODY_MISSING" => {
                Some(Self::RawUpstreamBodyMissing)
            }
            "RawUpstreamContentTypeMissing"
            | "ATTESTED_WORKER_RAW_UPSTREAM_CONTENT_TYPE_MISSING" => {
                Some(Self::RawUpstreamContentTypeMissing)
            }
            "OpenAiResponsesWebSocketUrlSchemeInvalid"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_URL_SCHEME_INVALID" => {
                Some(Self::OpenAiResponsesWebSocketUrlSchemeInvalid)
            }
            "OpenAiResponsesPathPrefixInvalid"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_PATH_PREFIX_INVALID" => {
                Some(Self::OpenAiResponsesPathPrefixInvalid)
            }
            "OpenAiResponsesPathInvalid" | "ATTESTED_WORKER_OPENAI_RESPONSES_PATH_INVALID" => {
                Some(Self::OpenAiResponsesPathInvalid)
            }
            "OpenAiResponsesPathEmpty" | "ATTESTED_WORKER_OPENAI_RESPONSES_PATH_EMPTY" => {
                Some(Self::OpenAiResponsesPathEmpty)
            }
            "UpstreamPathPrefixInvalid" | "ATTESTED_WORKER_UPSTREAM_PATH_PREFIX_INVALID" => {
                Some(Self::UpstreamPathPrefixInvalid)
            }
            "UpstreamPathInvalid" | "ATTESTED_WORKER_UPSTREAM_PATH_INVALID" => {
                Some(Self::UpstreamPathInvalid)
            }
            "UpstreamPathSegmentCountInvalid"
            | "ATTESTED_WORKER_UPSTREAM_PATH_SEGMENT_COUNT_INVALID" => {
                Some(Self::UpstreamPathSegmentCountInvalid)
            }
            "OAuthRefreshFieldsMissing" | "ATTESTED_WORKER_OAUTH_REFRESH_FIELDS_MISSING" => {
                Some(Self::OAuthRefreshFieldsMissing)
            }
            "OAuthRefreshOperationConflict"
            | "ATTESTED_WORKER_OAUTH_REFRESH_OPERATION_CONFLICT" => {
                Some(Self::OAuthRefreshOperationConflict)
            }
            "OAuthRefreshCredentialUnavailable"
            | "ATTESTED_WORKER_OAUTH_REFRESH_CREDENTIAL_UNAVAILABLE" => {
                Some(Self::OAuthRefreshCredentialUnavailable)
            }
            "OAuthRefreshTokenRevisionMismatch"
            | "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_REVISION_MISMATCH" => {
                Some(Self::OAuthRefreshTokenRevisionMismatch)
            }
            "OAuthRefreshSyncKeyMismatch" | "ATTESTED_WORKER_OAUTH_REFRESH_SYNC_KEY_MISMATCH" => {
                Some(Self::OAuthRefreshSyncKeyMismatch)
            }
            "OAuthRefreshModeUnsupported" | "ATTESTED_WORKER_OAUTH_REFRESH_MODE_UNSUPPORTED" => {
                Some(Self::OAuthRefreshModeUnsupported)
            }
            "OAuthRefreshTokenMissing" | "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_MISSING" => {
                Some(Self::OAuthRefreshTokenMissing)
            }
            "OAuthRefreshRequestBuildFailed"
            | "ATTESTED_WORKER_OAUTH_REFRESH_REQUEST_BUILD_FAILED" => {
                Some(Self::OAuthRefreshRequestBuildFailed)
            }
            "OAuthRefreshResponseReadFailed"
            | "ATTESTED_WORKER_OAUTH_REFRESH_RESPONSE_READ_FAILED" => {
                Some(Self::OAuthRefreshResponseReadFailed)
            }
            "OAuthRefreshResponseInvalid" | "ATTESTED_WORKER_OAUTH_REFRESH_RESPONSE_INVALID" => {
                Some(Self::OAuthRefreshResponseInvalid)
            }
            "OAuthRefreshGrantInvalid" | "ATTESTED_WORKER_OAUTH_REFRESH_GRANT_INVALID" => {
                Some(Self::OAuthRefreshGrantInvalid)
            }
            "OAuthRefreshTokenInvalid" | "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_INVALID" => {
                Some(Self::OAuthRefreshTokenInvalid)
            }
            "OAuthRefreshTokenExpired" | "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_EXPIRED" => {
                Some(Self::OAuthRefreshTokenExpired)
            }
            "OAuthRefreshTokenRevoked" | "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_REVOKED" => {
                Some(Self::OAuthRefreshTokenRevoked)
            }
            "OAuthRefreshTokenInvalidated" | "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_INVALIDATED" => {
                Some(Self::OAuthRefreshTokenInvalidated)
            }
            "OAuthRefreshTokenReused" | "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_REUSED" => {
                Some(Self::OAuthRefreshTokenReused)
            }
            "OAuthRefreshAccountOnHold" | "ATTESTED_WORKER_OAUTH_REFRESH_ACCOUNT_ON_HOLD" => {
                Some(Self::OAuthRefreshAccountOnHold)
            }
            "OAuthRefreshTokenRejected" | "ATTESTED_WORKER_OAUTH_REFRESH_TOKEN_REJECTED" => {
                Some(Self::OAuthRefreshTokenRejected)
            }
            "OAuthRefreshResultSealFailed" | "ATTESTED_WORKER_OAUTH_REFRESH_RESULT_SEAL_FAILED" => {
                Some(Self::OAuthRefreshResultSealFailed)
            }
            "OAuthRefreshControlStreamFailed"
            | "ATTESTED_WORKER_OAUTH_REFRESH_CONTROL_STREAM_FAILED" => {
                Some(Self::OAuthRefreshControlStreamFailed)
            }
            "CompletionReasoningEffortMissing"
            | "ATTESTED_WORKER_COMPLETION_REASONING_EFFORT_MISSING" => {
                Some(Self::CompletionReasoningEffortMissing)
            }
            "ModerationRuntimeMetadataInvalid"
            | "ATTESTED_WORKER_MODERATION_RUNTIME_METADATA_INVALID" => {
                Some(Self::ModerationRuntimeMetadataInvalid)
            }
            "CrossProviderCompactionProfileMissing"
            | "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_PROFILE_MISSING" => {
                Some(Self::CrossProviderCompactionProfileMissing)
            }
            "CrossProviderCompactionForeignCapsuleUnsupported"
            | "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_FOREIGN_CAPSULE_UNSUPPORTED" => {
                Some(Self::CrossProviderCompactionForeignCapsuleUnsupported)
            }
            "CrossProviderCompactionCapsuleInvalid"
            | "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_CAPSULE_INVALID" => {
                Some(Self::CrossProviderCompactionCapsuleInvalid)
            }
            "CrossProviderCompactionCapsuleVersionUnsupported"
            | "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_CAPSULE_VERSION_UNSUPPORTED" => {
                Some(Self::CrossProviderCompactionCapsuleVersionUnsupported)
            }
            "CrossProviderCompactionSummaryEmpty"
            | "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_SUMMARY_EMPTY" => {
                Some(Self::CrossProviderCompactionSummaryEmpty)
            }
            "CrossProviderCompactionSummaryTooLarge"
            | "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_SUMMARY_TOO_LARGE" => {
                Some(Self::CrossProviderCompactionSummaryTooLarge)
            }
            "CrossProviderCompactionResponseInvalid"
            | "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_RESPONSE_INVALID" => {
                Some(Self::CrossProviderCompactionResponseInvalid)
            }
            "CrossProviderCompactionResponseSerializationFailed"
            | "ATTESTED_WORKER_CROSS_PROVIDER_COMPACTION_RESPONSE_SERIALIZATION_FAILED" => {
                Some(Self::CrossProviderCompactionResponseSerializationFailed)
            }
            "ClaudeFingerprintContextInvalid"
            | "ATTESTED_WORKER_CLAUDE_FINGERPRINT_CONTEXT_INVALID" => {
                Some(Self::ClaudeFingerprintContextInvalid)
            }
            "CodexFingerprintContextInvalid"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_CONTEXT_INVALID" => {
                Some(Self::CodexFingerprintContextInvalid)
            }
            "CodexFingerprintProfileMismatch"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_PROFILE_MISMATCH" => {
                Some(Self::CodexFingerprintProfileMismatch)
            }
            "CodexFingerprintVersionMismatch"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_VERSION_MISMATCH" => {
                Some(Self::CodexFingerprintVersionMismatch)
            }
            "CodexFingerprintOriginatorMismatch"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_ORIGINATOR_MISMATCH" => {
                Some(Self::CodexFingerprintOriginatorMismatch)
            }
            "CodexFingerprintInstallationIdInvalid"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_INSTALLATION_ID_INVALID" => {
                Some(Self::CodexFingerprintInstallationIdInvalid)
            }
            "CodexFingerprintSessionIdInvalid"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_SESSION_ID_INVALID" => {
                Some(Self::CodexFingerprintSessionIdInvalid)
            }
            "CodexFingerprintThreadIdInvalid"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_THREAD_ID_INVALID" => {
                Some(Self::CodexFingerprintThreadIdInvalid)
            }
            "CodexFingerprintRootSessionThreadMismatch"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_ROOT_SESSION_THREAD_MISMATCH" => {
                Some(Self::CodexFingerprintRootSessionThreadMismatch)
            }
            "CodexFingerprintAgentNameInvalid"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_AGENT_NAME_INVALID" => {
                Some(Self::CodexFingerprintAgentNameInvalid)
            }
            "CodexFingerprintSandboxModeMismatch"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_SANDBOX_MODE_MISMATCH" => {
                Some(Self::CodexFingerprintSandboxModeMismatch)
            }
            "CodexFingerprintReviewFlagsMismatch"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_REVIEW_FLAGS_MISMATCH" => {
                Some(Self::CodexFingerprintReviewFlagsMismatch)
            }
            "CodexFingerprintTurnIdInvalid"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_TURN_ID_INVALID" => {
                Some(Self::CodexFingerprintTurnIdInvalid)
            }
            "CodexFingerprintWindowIdInvalid"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_WINDOW_ID_INVALID" => {
                Some(Self::CodexFingerprintWindowIdInvalid)
            }
            "CodexFingerprintTurnMetadataBuildFailed"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_TURN_METADATA_BUILD_FAILED" => {
                Some(Self::CodexFingerprintTurnMetadataBuildFailed)
            }
            "CodexFingerprintHttpHeaderMismatch"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_HTTP_HEADER_MISMATCH" => {
                Some(Self::CodexFingerprintHttpHeaderMismatch)
            }
            "CodexFingerprintWebSocketHeaderMismatch"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_WEBSOCKET_HEADER_MISMATCH" => {
                Some(Self::CodexFingerprintWebSocketHeaderMismatch)
            }
            "CodexFingerprintOAuthHeaderMismatch"
            | "ATTESTED_WORKER_CODEX_FINGERPRINT_OAUTH_HEADER_MISMATCH" => {
                Some(Self::CodexFingerprintOAuthHeaderMismatch)
            }
            "CodexMetadataBuildFailed" | "ATTESTED_WORKER_CODEX_METADATA_BUILD_FAILED" => {
                Some(Self::CodexMetadataBuildFailed)
            }
            "CodexMetadataSizeExceeded" | "ATTESTED_WORKER_CODEX_METADATA_SIZE_EXCEEDED" => {
                Some(Self::CodexMetadataSizeExceeded)
            }
            "CodexMetadataJsonInvalid" | "ATTESTED_WORKER_CODEX_METADATA_JSON_INVALID" => {
                Some(Self::CodexMetadataJsonInvalid)
            }
            "CodexMetadataObjectRequired" | "ATTESTED_WORKER_CODEX_METADATA_OBJECT_REQUIRED" => {
                Some(Self::CodexMetadataObjectRequired)
            }
            "CodexMetadataInstallationIdInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_INSTALLATION_ID_INVALID" => {
                Some(Self::CodexMetadataInstallationIdInvalid)
            }
            "CodexMetadataSessionIdInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_SESSION_ID_INVALID" => {
                Some(Self::CodexMetadataSessionIdInvalid)
            }
            "CodexMetadataThreadIdInvalid" | "ATTESTED_WORKER_CODEX_METADATA_THREAD_ID_INVALID" => {
                Some(Self::CodexMetadataThreadIdInvalid)
            }
            "CodexMetadataAgentNameFieldInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_AGENT_NAME_FIELD_INVALID" => {
                Some(Self::CodexMetadataAgentNameFieldInvalid)
            }
            "CodexMetadataRequestKindFieldInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_REQUEST_KIND_FIELD_INVALID" => {
                Some(Self::CodexMetadataRequestKindFieldInvalid)
            }
            "CodexMetadataRequestKindUnsupported"
            | "ATTESTED_WORKER_CODEX_METADATA_REQUEST_KIND_UNSUPPORTED" => {
                Some(Self::CodexMetadataRequestKindUnsupported)
            }
            "CodexMetadataTurnIdFieldInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_TURN_ID_FIELD_INVALID" => {
                Some(Self::CodexMetadataTurnIdFieldInvalid)
            }
            "CodexMetadataTurnIdInvalid" | "ATTESTED_WORKER_CODEX_METADATA_TURN_ID_INVALID" => {
                Some(Self::CodexMetadataTurnIdInvalid)
            }
            "CodexMetadataWindowIdFieldInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_WINDOW_ID_FIELD_INVALID" => {
                Some(Self::CodexMetadataWindowIdFieldInvalid)
            }
            "CodexMetadataWindowIdInvalid" | "ATTESTED_WORKER_CODEX_METADATA_WINDOW_ID_INVALID" => {
                Some(Self::CodexMetadataWindowIdInvalid)
            }
            "CodexMetadataSandboxModeFieldInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_SANDBOX_MODE_FIELD_INVALID" => {
                Some(Self::CodexMetadataSandboxModeFieldInvalid)
            }
            "CodexMetadataSandboxFieldInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_SANDBOX_FIELD_INVALID" => {
                Some(Self::CodexMetadataSandboxFieldInvalid)
            }
            "CodexMetadataSandboxTokenInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_SANDBOX_TOKEN_INVALID" => {
                Some(Self::CodexMetadataSandboxTokenInvalid)
            }
            "CodexMetadataSandboxModeUnsupported"
            | "ATTESTED_WORKER_CODEX_METADATA_SANDBOX_MODE_UNSUPPORTED" => {
                Some(Self::CodexMetadataSandboxModeUnsupported)
            }
            "CodexMetadataReviewFlagInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_REVIEW_FLAG_INVALID" => {
                Some(Self::CodexMetadataReviewFlagInvalid)
            }
            "CodexMetadataOptionalUuidInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_OPTIONAL_UUID_INVALID" => {
                Some(Self::CodexMetadataOptionalUuidInvalid)
            }
            "CodexMetadataSubagentKindInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_SUBAGENT_KIND_INVALID" => {
                Some(Self::CodexMetadataSubagentKindInvalid)
            }
            "CodexMetadataExtraEntryCountExceeded"
            | "ATTESTED_WORKER_CODEX_METADATA_EXTRA_ENTRY_COUNT_EXCEEDED" => {
                Some(Self::CodexMetadataExtraEntryCountExceeded)
            }
            "CodexMetadataExtraKeyInvalid" | "ATTESTED_WORKER_CODEX_METADATA_EXTRA_KEY_INVALID" => {
                Some(Self::CodexMetadataExtraKeyInvalid)
            }
            "CodexMetadataExtraValueTypeInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_EXTRA_VALUE_TYPE_INVALID" => {
                Some(Self::CodexMetadataExtraValueTypeInvalid)
            }
            "CodexMetadataExtraValueSizeExceeded"
            | "ATTESTED_WORKER_CODEX_METADATA_EXTRA_VALUE_SIZE_EXCEEDED" => {
                Some(Self::CodexMetadataExtraValueSizeExceeded)
            }
            "CodexMetadataAgentPathInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_AGENT_PATH_INVALID" => {
                Some(Self::CodexMetadataAgentPathInvalid)
            }
            "CodexMetadataAgentPathRootInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_AGENT_PATH_ROOT_INVALID" => {
                Some(Self::CodexMetadataAgentPathRootInvalid)
            }
            "CodexMetadataAgentPathEmptySegment"
            | "ATTESTED_WORKER_CODEX_METADATA_AGENT_PATH_EMPTY_SEGMENT" => {
                Some(Self::CodexMetadataAgentPathEmptySegment)
            }
            "CodexMetadataAgentPathSegmentInvalid"
            | "ATTESTED_WORKER_CODEX_METADATA_AGENT_PATH_SEGMENT_INVALID" => {
                Some(Self::CodexMetadataAgentPathSegmentInvalid)
            }
            "CodexMetadataSubagentHeaderMismatch"
            | "ATTESTED_WORKER_CODEX_METADATA_SUBAGENT_HEADER_MISMATCH" => {
                Some(Self::CodexMetadataSubagentHeaderMismatch)
            }
            "CodexMetadataSubagentLineageIncomplete"
            | "ATTESTED_WORKER_CODEX_METADATA_SUBAGENT_LINEAGE_INCOMPLETE" => {
                Some(Self::CodexMetadataSubagentLineageIncomplete)
            }
            "CodexMetadataHeaderMismatch" | "ATTESTED_WORKER_CODEX_METADATA_HEADER_MISMATCH" => {
                Some(Self::CodexMetadataHeaderMismatch)
            }
            "CodexMetadataSerializationFailed"
            | "ATTESTED_WORKER_CODEX_METADATA_SERIALIZATION_FAILED" => {
                Some(Self::CodexMetadataSerializationFailed)
            }
            "ProxiedUpstreamUrlInvalid" | "ATTESTED_WORKER_PROXIED_UPSTREAM_URL_INVALID" => {
                Some(Self::ProxiedUpstreamUrlInvalid)
            }
            "ProxiedUpstreamSchemeInvalid" | "ATTESTED_WORKER_PROXIED_UPSTREAM_SCHEME_INVALID" => {
                Some(Self::ProxiedUpstreamSchemeInvalid)
            }
            "ProxiedUpstreamHostMissing" | "ATTESTED_WORKER_PROXIED_UPSTREAM_HOST_MISSING" => {
                Some(Self::ProxiedUpstreamHostMissing)
            }
            "ProxiedUpstreamPortMissing" | "ATTESTED_WORKER_PROXIED_UPSTREAM_PORT_MISSING" => {
                Some(Self::ProxiedUpstreamPortMissing)
            }
            "ProxiedUpstreamProxyConfigMissing"
            | "ATTESTED_WORKER_PROXIED_UPSTREAM_PROXY_CONFIG_MISSING" => {
                Some(Self::ProxiedUpstreamProxyConfigMissing)
            }
            "PartnerUpstreamUrlInvalid" | "ATTESTED_WORKER_PARTNER_UPSTREAM_URL_INVALID" => {
                Some(Self::PartnerUpstreamUrlInvalid)
            }
            "PartnerUpstreamSchemeInvalid" | "ATTESTED_WORKER_PARTNER_UPSTREAM_SCHEME_INVALID" => {
                Some(Self::PartnerUpstreamSchemeInvalid)
            }
            "PartnerUpstreamHostMissing" | "ATTESTED_WORKER_PARTNER_UPSTREAM_HOST_MISSING" => {
                Some(Self::PartnerUpstreamHostMissing)
            }
            "PartnerUpstreamPortMissing" | "ATTESTED_WORKER_PARTNER_UPSTREAM_PORT_MISSING" => {
                Some(Self::PartnerUpstreamPortMissing)
            }
            "AllowedUpstreamUrlInvalid" | "ATTESTED_WORKER_ALLOWED_UPSTREAM_URL_INVALID" => {
                Some(Self::AllowedUpstreamUrlInvalid)
            }
            "AllowedUpstreamSchemeInvalid" | "ATTESTED_WORKER_ALLOWED_UPSTREAM_SCHEME_INVALID" => {
                Some(Self::AllowedUpstreamSchemeInvalid)
            }
            "AllowedUpstreamHostMissing" | "ATTESTED_WORKER_ALLOWED_UPSTREAM_HOST_MISSING" => {
                Some(Self::AllowedUpstreamHostMissing)
            }
            "AllowedUpstreamHostRejected" | "ATTESTED_WORKER_ALLOWED_UPSTREAM_HOST_REJECTED" => {
                Some(Self::AllowedUpstreamHostRejected)
            }
            "CodexModelsUrlInvalid" | "ATTESTED_WORKER_CODEX_MODELS_URL_INVALID" => {
                Some(Self::CodexModelsUrlInvalid)
            }
            "CodexUpstreamRouteMissing" | "ATTESTED_WORKER_CODEX_UPSTREAM_ROUTE_MISSING" => {
                Some(Self::CodexUpstreamRouteMissing)
            }
            "CodexImageUpstreamRouteMissing"
            | "ATTESTED_WORKER_CODEX_IMAGE_UPSTREAM_ROUTE_MISSING" => {
                Some(Self::CodexImageUpstreamRouteMissing)
            }
            "OpenAiResponsesWebSocketUrlInvalid"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_URL_INVALID" => {
                Some(Self::OpenAiResponsesWebSocketUrlInvalid)
            }
            "OpenAiResponsesWebSocketSchemeConversionFailed"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_SCHEME_CONVERSION_FAILED" => {
                Some(Self::OpenAiResponsesWebSocketSchemeConversionFailed)
            }
            "RealtimeUpstreamRouteMissing" | "ATTESTED_WORKER_REALTIME_UPSTREAM_ROUTE_MISSING" => {
                Some(Self::RealtimeUpstreamRouteMissing)
            }
            "OpenAiResponsesWebSocketBaseUrlInvalid"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_BASE_URL_INVALID" => {
                Some(Self::OpenAiResponsesWebSocketBaseUrlInvalid)
            }
            "OpenAiResponsesWebSocketBaseSchemeInvalid"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_BASE_SCHEME_INVALID" => {
                Some(Self::OpenAiResponsesWebSocketBaseSchemeInvalid)
            }
            "RealtimeWebSocketUrlInvalid" | "ATTESTED_WORKER_REALTIME_WEBSOCKET_URL_INVALID" => {
                Some(Self::RealtimeWebSocketUrlInvalid)
            }
            "RealtimeUpstreamTargetInvalid"
            | "ATTESTED_WORKER_REALTIME_UPSTREAM_TARGET_INVALID" => {
                Some(Self::RealtimeUpstreamTargetInvalid)
            }
            "RealtimeResumeStateMissing" | "ATTESTED_WORKER_REALTIME_RESUME_STATE_MISSING" => {
                Some(Self::RealtimeResumeStateMissing)
            }
            "RealtimeStartMetadataFrameMissing"
            | "ATTESTED_WORKER_REALTIME_START_METADATA_FRAME_MISSING" => {
                Some(Self::RealtimeStartMetadataFrameMissing)
            }
            "RealtimeStartMetadataFrameKindInvalid"
            | "ATTESTED_WORKER_REALTIME_START_METADATA_FRAME_KIND_INVALID" => {
                Some(Self::RealtimeStartMetadataFrameKindInvalid)
            }
            "RealtimeStartMetadataFrameSessionMismatch"
            | "ATTESTED_WORKER_REALTIME_START_METADATA_FRAME_SESSION_MISMATCH" => {
                Some(Self::RealtimeStartMetadataFrameSessionMismatch)
            }
            "RealtimeStartMetadataFrameSequenceInvalid"
            | "ATTESTED_WORKER_REALTIME_START_METADATA_FRAME_SEQUENCE_INVALID" => {
                Some(Self::RealtimeStartMetadataFrameSequenceInvalid)
            }
            "RealtimeStartMetadataFramePayloadMissing"
            | "ATTESTED_WORKER_REALTIME_START_METADATA_FRAME_PAYLOAD_MISSING" => {
                Some(Self::RealtimeStartMetadataFramePayloadMissing)
            }
            "RealtimeInboundOperationUnsupported"
            | "ATTESTED_WORKER_REALTIME_INBOUND_OPERATION_UNSUPPORTED" => {
                Some(Self::RealtimeInboundOperationUnsupported)
            }
            "RealtimeSessionStartFrameKindInvalid"
            | "ATTESTED_WORKER_REALTIME_SESSION_START_FRAME_KIND_INVALID" => {
                Some(Self::RealtimeSessionStartFrameKindInvalid)
            }
            "RealtimeSessionIdMissing" | "ATTESTED_WORKER_REALTIME_SESSION_ID_MISSING" => {
                Some(Self::RealtimeSessionIdMissing)
            }
            "RealtimeRequestIdMissing" | "ATTESTED_WORKER_REALTIME_REQUEST_ID_MISSING" => {
                Some(Self::RealtimeRequestIdMissing)
            }
            "RealtimeNoiseHandshakeMissing"
            | "ATTESTED_WORKER_REALTIME_NOISE_HANDSHAKE_MISSING" => {
                Some(Self::RealtimeNoiseHandshakeMissing)
            }
            "RealtimeInboundOperationMissing"
            | "ATTESTED_WORKER_REALTIME_INBOUND_OPERATION_MISSING" => {
                Some(Self::RealtimeInboundOperationMissing)
            }
            "RealtimeWebSocketPayloadEmpty"
            | "ATTESTED_WORKER_REALTIME_WEBSOCKET_PAYLOAD_EMPTY" => {
                Some(Self::RealtimeWebSocketPayloadEmpty)
            }
            "RealtimeWebSocketPayloadJsonInvalid"
            | "ATTESTED_WORKER_REALTIME_WEBSOCKET_PAYLOAD_JSON_INVALID" => {
                Some(Self::RealtimeWebSocketPayloadJsonInvalid)
            }
            "RealtimeWebSocketMessageTypeMissing"
            | "ATTESTED_WORKER_REALTIME_WEBSOCKET_MESSAGE_TYPE_MISSING" => {
                Some(Self::RealtimeWebSocketMessageTypeMissing)
            }
            "RealtimeResponseAppendUnsupported"
            | "ATTESTED_WORKER_REALTIME_RESPONSE_APPEND_UNSUPPORTED" => {
                Some(Self::RealtimeResponseAppendUnsupported)
            }
            "RealtimeWebSocketRequestTypeUnsupported"
            | "ATTESTED_WORKER_REALTIME_WEBSOCKET_REQUEST_TYPE_UNSUPPORTED" => {
                Some(Self::RealtimeWebSocketRequestTypeUnsupported)
            }
            "RealtimeSessionStartFrameMissing"
            | "ATTESTED_WORKER_REALTIME_SESSION_START_FRAME_MISSING" => {
                Some(Self::RealtimeSessionStartFrameMissing)
            }
            "RealtimeTurnQueueRestoreFailed"
            | "ATTESTED_WORKER_REALTIME_TURN_QUEUE_RESTORE_FAILED" => {
                Some(Self::RealtimeTurnQueueRestoreFailed)
            }
            "RealtimeClientMessagePayloadMissing"
            | "ATTESTED_WORKER_REALTIME_CLIENT_MESSAGE_PAYLOAD_MISSING" => {
                Some(Self::RealtimeClientMessagePayloadMissing)
            }
            "RealtimeTurnRequestIdInvalid" | "ATTESTED_WORKER_REALTIME_TURN_REQUEST_ID_INVALID" => {
                Some(Self::RealtimeTurnRequestIdInvalid)
            }
            "RealtimeClientFrameKindUnexpected"
            | "ATTESTED_WORKER_REALTIME_CLIENT_FRAME_KIND_UNEXPECTED" => {
                Some(Self::RealtimeClientFrameKindUnexpected)
            }
            "RealtimeUpstreamMessageTypeUnsupported"
            | "ATTESTED_WORKER_REALTIME_UPSTREAM_MESSAGE_TYPE_UNSUPPORTED" => {
                Some(Self::RealtimeUpstreamMessageTypeUnsupported)
            }
            "RealtimeCodexFingerprintMissing"
            | "ATTESTED_WORKER_REALTIME_CODEX_FINGERPRINT_MISSING" => {
                Some(Self::RealtimeCodexFingerprintMissing)
            }
            "RealtimeCodexFingerprintInvalid"
            | "ATTESTED_WORKER_REALTIME_CODEX_FINGERPRINT_INVALID" => {
                Some(Self::RealtimeCodexFingerprintInvalid)
            }
            "AccountProbeCredentialIdentityMismatch"
            | "ATTESTED_WORKER_ACCOUNT_PROBE_CREDENTIAL_IDENTITY_MISMATCH" => {
                Some(Self::AccountProbeCredentialIdentityMismatch)
            }
            "CompletionRouteCredentialIdentityMismatch"
            | "ATTESTED_WORKER_COMPLETION_ROUTE_CREDENTIAL_IDENTITY_MISMATCH" => {
                Some(Self::CompletionRouteCredentialIdentityMismatch)
            }
            "CompletionStartRequestIdMismatch"
            | "ATTESTED_WORKER_COMPLETION_START_REQUEST_ID_MISMATCH" => {
                Some(Self::CompletionStartRequestIdMismatch)
            }
            "CompletionStartProviderMismatch"
            | "ATTESTED_WORKER_COMPLETION_START_PROVIDER_MISMATCH" => {
                Some(Self::CompletionStartProviderMismatch)
            }
            "CompletionStartModelMismatch" | "ATTESTED_WORKER_COMPLETION_START_MODEL_MISMATCH" => {
                Some(Self::CompletionStartModelMismatch)
            }
            "ProvisionAccountKeyMismatch" | "ATTESTED_WORKER_PROVISION_ACCOUNT_KEY_MISMATCH" => {
                Some(Self::ProvisionAccountKeyMismatch)
            }
            "ProvisionAccountKeyTypeMismatch"
            | "ATTESTED_WORKER_PROVISION_ACCOUNT_KEY_TYPE_MISMATCH" => {
                Some(Self::ProvisionAccountKeyTypeMismatch)
            }
            "ProvisionCredentialRegistrationIdMismatch"
            | "ATTESTED_WORKER_PROVISION_CREDENTIAL_REGISTRATION_ID_MISMATCH" => {
                Some(Self::ProvisionCredentialRegistrationIdMismatch)
            }
            "ProvisionCredentialBindingIdMismatch"
            | "ATTESTED_WORKER_PROVISION_CREDENTIAL_BINDING_ID_MISMATCH" => {
                Some(Self::ProvisionCredentialBindingIdMismatch)
            }
            "ProvisionCredentialRuntimeRevisionMismatch"
            | "ATTESTED_WORKER_PROVISION_CREDENTIAL_RUNTIME_REVISION_MISMATCH" => {
                Some(Self::ProvisionCredentialRuntimeRevisionMismatch)
            }
            "ProvisionCredentialWorkerGenerationMismatch"
            | "ATTESTED_WORKER_PROVISION_CREDENTIAL_WORKER_GENERATION_MISMATCH" => {
                Some(Self::ProvisionCredentialWorkerGenerationMismatch)
            }
            "PartnerAccountTierMissing" | "ATTESTED_WORKER_PARTNER_ACCOUNT_TIER_MISSING" => {
                Some(Self::PartnerAccountTierMissing)
            }
            "RouteMonitorCredentialIdentityMismatch"
            | "ATTESTED_WORKER_ROUTE_MONITOR_CREDENTIAL_IDENTITY_MISMATCH" => {
                Some(Self::RouteMonitorCredentialIdentityMismatch)
            }
            "RealtimeFrameRequestIdMismatch"
            | "ATTESTED_WORKER_REALTIME_FRAME_REQUEST_ID_MISMATCH" => {
                Some(Self::RealtimeFrameRequestIdMismatch)
            }
            "RealtimeFrameProviderMismatch"
            | "ATTESTED_WORKER_REALTIME_FRAME_PROVIDER_MISMATCH" => {
                Some(Self::RealtimeFrameProviderMismatch)
            }
            "RealtimeFrameModelMismatch" | "ATTESTED_WORKER_REALTIME_FRAME_MODEL_MISMATCH" => {
                Some(Self::RealtimeFrameModelMismatch)
            }
            "RealtimeFrameInboundOperationMismatch"
            | "ATTESTED_WORKER_REALTIME_FRAME_INBOUND_OPERATION_MISMATCH" => {
                Some(Self::RealtimeFrameInboundOperationMismatch)
            }
            "RealtimeRouteCredentialIdentityMismatch"
            | "ATTESTED_WORKER_REALTIME_ROUTE_CREDENTIAL_IDENTITY_MISMATCH" => {
                Some(Self::RealtimeRouteCredentialIdentityMismatch)
            }
            "SevSnpGuestDeviceUnavailable" | "ATTESTED_WORKER_SEV_SNP_GUEST_DEVICE_UNAVAILABLE" => {
                Some(Self::SevSnpGuestDeviceUnavailable)
            }
            "SevSnpReportRequestFailed" | "ATTESTED_WORKER_SEV_SNP_REPORT_REQUEST_FAILED" => {
                Some(Self::SevSnpReportRequestFailed)
            }
            "SevSnpCertificateChainMissing"
            | "ATTESTED_WORKER_SEV_SNP_CERTIFICATE_CHAIN_MISSING" => {
                Some(Self::SevSnpCertificateChainMissing)
            }
            "SevSnpArkCertificateMissing" | "ATTESTED_WORKER_SEV_SNP_ARK_CERTIFICATE_MISSING" => {
                Some(Self::SevSnpArkCertificateMissing)
            }
            "SevSnpArkCertificateParseFailed"
            | "ATTESTED_WORKER_SEV_SNP_ARK_CERTIFICATE_PARSE_FAILED" => {
                Some(Self::SevSnpArkCertificateParseFailed)
            }
            "SevSnpArkCertificatePemEncodingFailed"
            | "ATTESTED_WORKER_SEV_SNP_ARK_CERTIFICATE_PEM_ENCODING_FAILED" => {
                Some(Self::SevSnpArkCertificatePemEncodingFailed)
            }
            "SevSnpArkCertificatePemUtf8Invalid"
            | "ATTESTED_WORKER_SEV_SNP_ARK_CERTIFICATE_PEM_UTF8_INVALID" => {
                Some(Self::SevSnpArkCertificatePemUtf8Invalid)
            }
            "SevSnpAskCertificateMissing" | "ATTESTED_WORKER_SEV_SNP_ASK_CERTIFICATE_MISSING" => {
                Some(Self::SevSnpAskCertificateMissing)
            }
            "SevSnpAskCertificateParseFailed"
            | "ATTESTED_WORKER_SEV_SNP_ASK_CERTIFICATE_PARSE_FAILED" => {
                Some(Self::SevSnpAskCertificateParseFailed)
            }
            "SevSnpAskCertificatePemEncodingFailed"
            | "ATTESTED_WORKER_SEV_SNP_ASK_CERTIFICATE_PEM_ENCODING_FAILED" => {
                Some(Self::SevSnpAskCertificatePemEncodingFailed)
            }
            "SevSnpAskCertificatePemUtf8Invalid"
            | "ATTESTED_WORKER_SEV_SNP_ASK_CERTIFICATE_PEM_UTF8_INVALID" => {
                Some(Self::SevSnpAskCertificatePemUtf8Invalid)
            }
            "SevSnpVekCertificateMissing" | "ATTESTED_WORKER_SEV_SNP_VEK_CERTIFICATE_MISSING" => {
                Some(Self::SevSnpVekCertificateMissing)
            }
            "SevSnpVekCertificateParseFailed"
            | "ATTESTED_WORKER_SEV_SNP_VEK_CERTIFICATE_PARSE_FAILED" => {
                Some(Self::SevSnpVekCertificateParseFailed)
            }
            "SevSnpVekCertificatePemEncodingFailed"
            | "ATTESTED_WORKER_SEV_SNP_VEK_CERTIFICATE_PEM_ENCODING_FAILED" => {
                Some(Self::SevSnpVekCertificatePemEncodingFailed)
            }
            "SevSnpVekCertificatePemUtf8Invalid"
            | "ATTESTED_WORKER_SEV_SNP_VEK_CERTIFICATE_PEM_UTF8_INVALID" => {
                Some(Self::SevSnpVekCertificatePemUtf8Invalid)
            }
            "SevSnpPlatformUnsupported" | "ATTESTED_WORKER_SEV_SNP_PLATFORM_UNSUPPORTED" => {
                Some(Self::SevSnpPlatformUnsupported)
            }
            "EgressPrimaryResponseJsonInvalid"
            | "ATTESTED_WORKER_EGRESS_PRIMARY_RESPONSE_JSON_INVALID" => {
                Some(Self::EgressPrimaryResponseJsonInvalid)
            }
            "EgressPrimaryServiceRejected" | "ATTESTED_WORKER_EGRESS_PRIMARY_SERVICE_REJECTED" => {
                Some(Self::EgressPrimaryServiceRejected)
            }
            "EgressPrimaryClockReadFailed" | "ATTESTED_WORKER_EGRESS_PRIMARY_CLOCK_READ_FAILED" => {
                Some(Self::EgressPrimaryClockReadFailed)
            }
            "EgressPrimaryTimestampOverflow"
            | "ATTESTED_WORKER_EGRESS_PRIMARY_TIMESTAMP_OVERFLOW" => {
                Some(Self::EgressPrimaryTimestampOverflow)
            }
            "EgressPrimaryObservationInvalid"
            | "ATTESTED_WORKER_EGRESS_PRIMARY_OBSERVATION_INVALID" => {
                Some(Self::EgressPrimaryObservationInvalid)
            }
            "EgressFallbackResponseJsonInvalid"
            | "ATTESTED_WORKER_EGRESS_FALLBACK_RESPONSE_JSON_INVALID" => {
                Some(Self::EgressFallbackResponseJsonInvalid)
            }
            "EgressFallbackObservationInvalid"
            | "ATTESTED_WORKER_EGRESS_FALLBACK_OBSERVATION_INVALID" => {
                Some(Self::EgressFallbackObservationInvalid)
            }
            "EgressFallbackClockReadFailed"
            | "ATTESTED_WORKER_EGRESS_FALLBACK_CLOCK_READ_FAILED" => {
                Some(Self::EgressFallbackClockReadFailed)
            }
            "EgressFallbackTimestampOverflow"
            | "ATTESTED_WORKER_EGRESS_FALLBACK_TIMESTAMP_OVERFLOW" => {
                Some(Self::EgressFallbackTimestampOverflow)
            }
            "CompletionUpstreamStreamIdleTimedOut"
            | "ATTESTED_WORKER_COMPLETION_UPSTREAM_STREAM_IDLE_TIMED_OUT" => {
                Some(Self::CompletionUpstreamStreamIdleTimedOut)
            }
            "OpenAiResponsesWebSocketLeaseConnectionMissing"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_LEASE_CONNECTION_MISSING" => {
                Some(Self::OpenAiResponsesWebSocketLeaseConnectionMissing)
            }
            "OpenAiResponsesWebSocketConnectionClosed"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_CONNECTION_CLOSED" => {
                Some(Self::OpenAiResponsesWebSocketConnectionClosed)
            }
            "OpenAiResponsesWebSocketWriteTimedOut"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_WRITE_TIMED_OUT" => {
                Some(Self::OpenAiResponsesWebSocketWriteTimedOut)
            }
            "OpenAiResponsesWebSocketWriteFailed"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_WRITE_FAILED" => {
                Some(Self::OpenAiResponsesWebSocketWriteFailed)
            }
            "OpenAiResponsesWebSocketReadTimedOut"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_READ_TIMED_OUT" => {
                Some(Self::OpenAiResponsesWebSocketReadTimedOut)
            }
            "OpenAiResponsesWebSocketStreamClosed"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_STREAM_CLOSED" => {
                Some(Self::OpenAiResponsesWebSocketStreamClosed)
            }
            "OpenAiResponsesWebSocketReadFailed"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_READ_FAILED" => {
                Some(Self::OpenAiResponsesWebSocketReadFailed)
            }
            "OpenAiResponsesWebSocketHealthCheckFailed"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_HEALTH_CHECK_FAILED" => {
                Some(Self::OpenAiResponsesWebSocketHealthCheckFailed)
            }
            "OpenAiResponsesWebSocketConnectFailed"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_CONNECT_FAILED" => {
                Some(Self::OpenAiResponsesWebSocketConnectFailed)
            }
            "OpenAiResponsesWebSocketPingTimedOut"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_PING_TIMED_OUT" => {
                Some(Self::OpenAiResponsesWebSocketPingTimedOut)
            }
            "OpenAiResponsesWebSocketPingFailed"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_PING_FAILED" => {
                Some(Self::OpenAiResponsesWebSocketPingFailed)
            }
            "OpenAiResponsesWebSocketPongWriteFailed"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_PONG_WRITE_FAILED" => {
                Some(Self::OpenAiResponsesWebSocketPongWriteFailed)
            }
            "OpenAiResponsesWebSocketBoundConnectionUnavailable"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_BOUND_CONNECTION_UNAVAILABLE" => {
                Some(Self::OpenAiResponsesWebSocketBoundConnectionUnavailable)
            }
            "OpenAiResponsesWebSocketPoolAcquireTimedOut"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_POOL_ACQUIRE_TIMED_OUT" => {
                Some(Self::OpenAiResponsesWebSocketPoolAcquireTimedOut)
            }
            "OpenAiResponsesWebSocketConnectTimedOut"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_CONNECT_TIMED_OUT" => {
                Some(Self::OpenAiResponsesWebSocketConnectTimedOut)
            }
            "OpenAiResponsesWebSocketEventJsonInvalid"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_EVENT_JSON_INVALID" => {
                Some(Self::OpenAiResponsesWebSocketEventJsonInvalid)
            }
            "OpenAiResponsesWebSocketFinalResponseSerializationFailed"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_FINAL_RESPONSE_SERIALIZATION_FAILED" => {
                Some(Self::OpenAiResponsesWebSocketFinalResponseSerializationFailed)
            }
            "OpenAiResponsesWebSocketTerminalResponseMissing"
            | "ATTESTED_WORKER_OPENAI_RESPONSES_WEBSOCKET_TERMINAL_RESPONSE_MISSING" => {
                Some(Self::OpenAiResponsesWebSocketTerminalResponseMissing)
            }
            "PartnerUpstreamConnectFailureBizCodeInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FAILURE_BIZ_CODE_INVALID" => {
                Some(Self::PartnerUpstreamConnectFailureBizCodeInvalid)
            }
            "PartnerUpstreamConnectFailureHttpCodeInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FAILURE_HTTP_CODE_INVALID" => {
                Some(Self::PartnerUpstreamConnectFailureHttpCodeInvalid)
            }
            "PartnerUpstreamCloseBizCodeInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CLOSE_BIZ_CODE_INVALID" => {
                Some(Self::PartnerUpstreamCloseBizCodeInvalid)
            }
            "PartnerUpstreamCloseHttpCodeInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CLOSE_HTTP_CODE_INVALID" => {
                Some(Self::PartnerUpstreamCloseHttpCodeInvalid)
            }
            "PartnerUpstreamErrorBizCodeInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_ERROR_BIZ_CODE_INVALID" => {
                Some(Self::PartnerUpstreamErrorBizCodeInvalid)
            }
            "PartnerUpstreamErrorHttpCodeInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_ERROR_HTTP_CODE_INVALID" => {
                Some(Self::PartnerUpstreamErrorHttpCodeInvalid)
            }
            "PartnerUpstreamConnectFailureIdentityInvalid"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FAILURE_IDENTITY_INVALID" => {
                Some(Self::PartnerUpstreamConnectFailureIdentityInvalid)
            }
            "PartnerCoordinatorConnectFailed"
            | "ATTESTED_WORKER_PARTNER_COORDINATOR_CONNECT_FAILED" => {
                Some(Self::PartnerCoordinatorConnectFailed)
            }
            "PartnerCoordinatorRequestFailed"
            | "ATTESTED_WORKER_PARTNER_COORDINATOR_REQUEST_FAILED" => {
                Some(Self::PartnerCoordinatorRequestFailed)
            }
            "PartnerCoordinatorRemoteErrorIdentityMissing"
            | "ATTESTED_WORKER_PARTNER_COORDINATOR_REMOTE_ERROR_IDENTITY_MISSING" => {
                Some(Self::PartnerCoordinatorRemoteErrorIdentityMissing)
            }
            "PartnerCoordinatorRemoteErrorIdentityIncomplete"
            | "ATTESTED_WORKER_PARTNER_COORDINATOR_REMOTE_ERROR_IDENTITY_INCOMPLETE" => {
                Some(Self::PartnerCoordinatorRemoteErrorIdentityIncomplete)
            }
            "PartnerCoordinatorRemoteErrorIdentityInvalid"
            | "ATTESTED_WORKER_PARTNER_COORDINATOR_REMOTE_ERROR_IDENTITY_INVALID" => {
                Some(Self::PartnerCoordinatorRemoteErrorIdentityInvalid)
            }
            "PartnerCoordinatorMetadataInvalid"
            | "ATTESTED_WORKER_PARTNER_COORDINATOR_METADATA_INVALID" => {
                Some(Self::PartnerCoordinatorMetadataInvalid)
            }
            "PartnerUpstreamConnectFrameSendFailed"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_FRAME_SEND_FAILED" => {
                Some(Self::PartnerUpstreamConnectFrameSendFailed)
            }
            "PartnerUpstreamConnectResultTimedOut"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_RESULT_TIMED_OUT" => {
                Some(Self::PartnerUpstreamConnectResultTimedOut)
            }
            "PartnerUpstreamConnectResultStreamClosed"
            | "ATTESTED_WORKER_PARTNER_UPSTREAM_CONNECT_RESULT_STREAM_CLOSED" => {
                Some(Self::PartnerUpstreamConnectResultStreamClosed)
            }
            "CompletionRetryTerminalErrorIdentityMissing"
            | "ATTESTED_WORKER_COMPLETION_RETRY_TERMINAL_ERROR_IDENTITY_MISSING" => {
                Some(Self::CompletionRetryTerminalErrorIdentityMissing)
            }
            "CompletionRetryTerminalErrorIdentityIncomplete"
            | "ATTESTED_WORKER_COMPLETION_RETRY_TERMINAL_ERROR_IDENTITY_INCOMPLETE" => {
                Some(Self::CompletionRetryTerminalErrorIdentityIncomplete)
            }
            "CompletionRetryTerminalErrorIdentityInvalid"
            | "ATTESTED_WORKER_COMPLETION_RETRY_TERMINAL_ERROR_IDENTITY_INVALID" => {
                Some(Self::CompletionRetryTerminalErrorIdentityInvalid)
            }
            "FingerprintRegistryRequired" | "ATTESTED_WORKER_FINGERPRINT_REGISTRY_REQUIRED" => {
                Some(Self::FingerprintRegistryRequired)
            }
            "FingerprintInitialBundleUnavailable"
            | "ATTESTED_WORKER_FINGERPRINT_INITIAL_BUNDLE_UNAVAILABLE" => {
                Some(Self::FingerprintInitialBundleUnavailable)
            }
            "FingerprintBundleHashMismatch"
            | "ATTESTED_WORKER_FINGERPRINT_BUNDLE_HASH_MISMATCH" => {
                Some(Self::FingerprintBundleHashMismatch)
            }
            "FingerprintBundleJsonInvalid" | "ATTESTED_WORKER_FINGERPRINT_BUNDLE_JSON_INVALID" => {
                Some(Self::FingerprintBundleJsonInvalid)
            }
            "FingerprintBundleSchemaUnsupported"
            | "ATTESTED_WORKER_FINGERPRINT_BUNDLE_SCHEMA_UNSUPPORTED" => {
                Some(Self::FingerprintBundleSchemaUnsupported)
            }
            "FingerprintBundleProfilesMissing"
            | "ATTESTED_WORKER_FINGERPRINT_BUNDLE_PROFILES_MISSING" => {
                Some(Self::FingerprintBundleProfilesMissing)
            }
            "FingerprintBundleCapabilityUnsupported"
            | "ATTESTED_WORKER_FINGERPRINT_BUNDLE_CAPABILITY_UNSUPPORTED" => {
                Some(Self::FingerprintBundleCapabilityUnsupported)
            }
            "FingerprintBundleRevisionStale"
            | "ATTESTED_WORKER_FINGERPRINT_BUNDLE_REVISION_STALE" => {
                Some(Self::FingerprintBundleRevisionStale)
            }
            "FingerprintBundleNotLoaded" | "ATTESTED_WORKER_FINGERPRINT_BUNDLE_NOT_LOADED" => {
                Some(Self::FingerprintBundleNotLoaded)
            }
            "FingerprintControlStreamOpenFailed"
            | "ATTESTED_WORKER_FINGERPRINT_CONTROL_STREAM_OPEN_FAILED" => {
                Some(Self::FingerprintControlStreamOpenFailed)
            }
            "FingerprintControlEventSendFailed"
            | "ATTESTED_WORKER_FINGERPRINT_CONTROL_EVENT_SEND_FAILED" => {
                Some(Self::FingerprintControlEventSendFailed)
            }
            "FingerprintControlCommandInvalid"
            | "ATTESTED_WORKER_FINGERPRINT_CONTROL_COMMAND_INVALID" => {
                Some(Self::FingerprintControlCommandInvalid)
            }
            "OpenAiProfileAccessTokenMissing"
            | "ATTESTED_WORKER_OPENAI_PROFILE_ACCESS_TOKEN_MISSING" => {
                Some(Self::OpenAiProfileAccessTokenMissing)
            }
            "ClaudeOAuthProfileAuthorizationHeaderInvalid"
            | "ATTESTED_WORKER_CLAUDE_OAUTH_PROFILE_AUTHORIZATION_HEADER_INVALID" => {
                Some(Self::ClaudeOAuthProfileAuthorizationHeaderInvalid)
            }
            "AccountUsageProbeUnsupported" | "ATTESTED_WORKER_ACCOUNT_USAGE_PROBE_UNSUPPORTED" => {
                Some(Self::AccountUsageProbeUnsupported)
            }
            "ProtocolSchemaRegistryRequired"
            | "ATTESTED_WORKER_PROTOCOL_SCHEMA_REGISTRY_REQUIRED" => {
                Some(Self::ProtocolSchemaRegistryRequired)
            }
            "ProtocolSchemaInitialBundleUnavailable"
            | "ATTESTED_WORKER_PROTOCOL_SCHEMA_INITIAL_BUNDLE_UNAVAILABLE" => {
                Some(Self::ProtocolSchemaInitialBundleUnavailable)
            }
            "ProtocolSchemaBundleHashMismatch"
            | "ATTESTED_WORKER_PROTOCOL_SCHEMA_BUNDLE_HASH_MISMATCH" => {
                Some(Self::ProtocolSchemaBundleHashMismatch)
            }
            "ProtocolSchemaBundleJsonInvalid"
            | "ATTESTED_WORKER_PROTOCOL_SCHEMA_BUNDLE_JSON_INVALID" => {
                Some(Self::ProtocolSchemaBundleJsonInvalid)
            }
            "ProtocolSchemaBundleSchemaUnsupported"
            | "ATTESTED_WORKER_PROTOCOL_SCHEMA_BUNDLE_SCHEMA_UNSUPPORTED" => {
                Some(Self::ProtocolSchemaBundleSchemaUnsupported)
            }
            "ProtocolSchemaBundleProfilesMissing"
            | "ATTESTED_WORKER_PROTOCOL_SCHEMA_BUNDLE_PROFILES_MISSING" => {
                Some(Self::ProtocolSchemaBundleProfilesMissing)
            }
            "ProtocolSchemaBundleCapabilityUnsupported"
            | "ATTESTED_WORKER_PROTOCOL_SCHEMA_BUNDLE_CAPABILITY_UNSUPPORTED" => {
                Some(Self::ProtocolSchemaBundleCapabilityUnsupported)
            }
            "ProtocolSchemaBundleRevisionStale"
            | "ATTESTED_WORKER_PROTOCOL_SCHEMA_BUNDLE_REVISION_STALE" => {
                Some(Self::ProtocolSchemaBundleRevisionStale)
            }
            "ProtocolSchemaBundleNotLoaded"
            | "ATTESTED_WORKER_PROTOCOL_SCHEMA_BUNDLE_NOT_LOADED" => {
                Some(Self::ProtocolSchemaBundleNotLoaded)
            }
            "ProtocolSchemaProfileMissing" | "ATTESTED_WORKER_PROTOCOL_SCHEMA_PROFILE_MISSING" => {
                Some(Self::ProtocolSchemaProfileMissing)
            }
            "ProtocolSchemaRequestJsonInvalid"
            | "ATTESTED_WORKER_PROTOCOL_SCHEMA_REQUEST_JSON_INVALID" => {
                Some(Self::ProtocolSchemaRequestJsonInvalid)
            }
            "ProtocolSchemaRequestJsonSerializationFailed"
            | "ATTESTED_WORKER_PROTOCOL_SCHEMA_REQUEST_JSON_SERIALIZATION_FAILED" => {
                Some(Self::ProtocolSchemaRequestJsonSerializationFailed)
            }
            "ProtocolSchemaRequiredFieldMissing"
            | "ATTESTED_WORKER_PROTOCOL_SCHEMA_REQUIRED_FIELD_MISSING" => {
                Some(Self::ProtocolSchemaRequiredFieldMissing)
            }
            "ProtocolSchemaControlStreamOpenFailed"
            | "ATTESTED_WORKER_PROTOCOL_SCHEMA_CONTROL_STREAM_OPEN_FAILED" => {
                Some(Self::ProtocolSchemaControlStreamOpenFailed)
            }
            "ProtocolSchemaControlEventSendFailed"
            | "ATTESTED_WORKER_PROTOCOL_SCHEMA_CONTROL_EVENT_SEND_FAILED" => {
                Some(Self::ProtocolSchemaControlEventSendFailed)
            }
            "ProtocolSchemaControlCommandInvalid"
            | "ATTESTED_WORKER_PROTOCOL_SCHEMA_CONTROL_COMMAND_INVALID" => {
                Some(Self::ProtocolSchemaControlCommandInvalid)
            }
            "ResponsesToolDeclarationConflict"
            | "ATTESTED_WORKER_RESPONSES_TOOL_DECLARATION_CONFLICT" => {
                Some(Self::ResponsesToolDeclarationConflict)
            }
            "ResponsesToolChoiceInvalid" | "ATTESTED_WORKER_RESPONSES_TOOL_CHOICE_INVALID" => {
                Some(Self::ResponsesToolChoiceInvalid)
            }
            "ChatToResponsesSerializationFailed"
            | "ATTESTED_WORKER_CHAT_TO_RESPONSES_SERIALIZATION_FAILED" => {
                Some(Self::ChatToResponsesSerializationFailed)
            }
            "CompletionAdapterToolCallArgumentsInvalid"
            | "ATTESTED_WORKER_COMPLETION_ADAPTER_TOOL_CALL_ARGUMENTS_INVALID" => {
                Some(Self::CompletionAdapterToolCallArgumentsInvalid)
            }
            "CompletionFrameVariantMissing"
            | "ATTESTED_WORKER_COMPLETION_FRAME_VARIANT_MISSING" => {
                Some(Self::CompletionFrameVariantMissing)
            }
            "RealtimeFrameVariantMissing" | "ATTESTED_WORKER_REALTIME_FRAME_VARIANT_MISSING" => {
                Some(Self::RealtimeFrameVariantMissing)
            }
            "RealtimeOutboundFrameKindInvalid"
            | "ATTESTED_WORKER_REALTIME_OUTBOUND_FRAME_KIND_INVALID" => {
                Some(Self::RealtimeOutboundFrameKindInvalid)
            }
            "CodexHttpRequestCompressionFailed"
            | "ATTESTED_WORKER_CODEX_HTTP_REQUEST_COMPRESSION_FAILED" => {
                Some(Self::CodexHttpRequestCompressionFailed)
            }
            "ModerationConfigUnavailable" | "ATTESTED_WORKER_MODERATION_CONFIG_UNAVAILABLE" => {
                Some(Self::ModerationConfigUnavailable)
            }
            "ModerationConfigHashMismatch" | "ATTESTED_WORKER_MODERATION_CONFIG_HASH_MISMATCH" => {
                Some(Self::ModerationConfigHashMismatch)
            }
            "ModerationConfigJsonInvalid" | "ATTESTED_WORKER_MODERATION_CONFIG_JSON_INVALID" => {
                Some(Self::ModerationConfigJsonInvalid)
            }
            "ModerationExecutionUnavailable"
            | "ATTESTED_WORKER_MODERATION_EXECUTION_UNAVAILABLE" => {
                Some(Self::ModerationExecutionUnavailable)
            }
            "ModerationResultInvalid" | "ATTESTED_WORKER_MODERATION_RESULT_INVALID" => {
                Some(Self::ModerationResultInvalid)
            }
            "ModerationResultReportFailed" | "ATTESTED_WORKER_MODERATION_RESULT_REPORT_FAILED" => {
                Some(Self::ModerationResultReportFailed)
            }
            "ModerationUpstreamTimedOut" | "ATTESTED_WORKER_MODERATION_UPSTREAM_TIMED_OUT" => {
                Some(Self::ModerationUpstreamTimedOut)
            }
            "ModerationContentBlocked" | "ATTESTED_WORKER_MODERATION_CONTENT_BLOCKED" => {
                Some(Self::ModerationContentBlocked)
            }
            "CompletionInputTokenLimitMissing"
            | "ATTESTED_WORKER_COMPLETION_INPUT_TOKEN_LIMIT_MISSING" => {
                Some(Self::CompletionInputTokenLimitMissing)
            }
            "CompletionInputTokenLimitExceeded"
            | "ATTESTED_WORKER_COMPLETION_INPUT_TOKEN_LIMIT_EXCEEDED" => {
                Some(Self::CompletionInputTokenLimitExceeded)
            }
            "ModerationSessionKeyInvalid" | "ATTESTED_WORKER_MODERATION_SESSION_KEY_INVALID" => {
                Some(Self::ModerationSessionKeyInvalid)
            }
            "AccountMaintenanceProbeTimedOut"
            | "ATTESTED_WORKER_ACCOUNT_MAINTENANCE_PROBE_TIMED_OUT" => {
                Some(Self::AccountMaintenanceProbeTimedOut)
            }
            "OAuthRefreshUpstreamRejectionUnconfirmed"
            | "ATTESTED_WORKER_OAUTH_REFRESH_UPSTREAM_REJECTION_UNCONFIRMED" => {
                Some(Self::OAuthRefreshUpstreamRejectionUnconfirmed)
            }
            "OAuthRefreshScopeInvalid" | "ATTESTED_WORKER_OAUTH_REFRESH_SCOPE_INVALID" => {
                Some(Self::OAuthRefreshScopeInvalid)
            }
            "OpenAiUsageProfileRequestBuildFailed"
            | "ATTESTED_WORKER_OPENAI_USAGE_PROFILE_REQUEST_BUILD_FAILED" => {
                Some(Self::OpenAiUsageProfileRequestBuildFailed)
            }
            "OpenAiUsageProfileResponseReadFailed"
            | "ATTESTED_WORKER_OPENAI_USAGE_PROFILE_RESPONSE_READ_FAILED" => {
                Some(Self::OpenAiUsageProfileResponseReadFailed)
            }
            "OpenAiUsageProfileResponseJsonInvalid"
            | "ATTESTED_WORKER_OPENAI_USAGE_PROFILE_RESPONSE_JSON_INVALID" => {
                Some(Self::OpenAiUsageProfileResponseJsonInvalid)
            }
            "OpenAiUsageProfileTierMissing"
            | "ATTESTED_WORKER_OPENAI_USAGE_PROFILE_TIER_MISSING" => {
                Some(Self::OpenAiUsageProfileTierMissing)
            }
            "UpstreamBundleSetMismatch" | "ATTESTED_WORKER_UPSTREAM_BUNDLE_SET_MISMATCH" => {
                Some(Self::UpstreamBundleSetMismatch)
            }
            "WorkerRuntimePolicyInitialUnavailable"
            | "ATTESTED_WORKER_RUNTIME_POLICY_INITIAL_UNAVAILABLE" => {
                Some(Self::WorkerRuntimePolicyInitialUnavailable)
            }
            "WorkerRuntimePolicyHashMismatch" | "ATTESTED_WORKER_RUNTIME_POLICY_HASH_MISMATCH" => {
                Some(Self::WorkerRuntimePolicyHashMismatch)
            }
            "WorkerRuntimePolicyJsonInvalid" | "ATTESTED_WORKER_RUNTIME_POLICY_JSON_INVALID" => {
                Some(Self::WorkerRuntimePolicyJsonInvalid)
            }
            "WorkerRuntimePolicySchemaUnsupported"
            | "ATTESTED_WORKER_RUNTIME_POLICY_SCHEMA_UNSUPPORTED" => {
                Some(Self::WorkerRuntimePolicySchemaUnsupported)
            }
            "WorkerRuntimePolicyCapabilityUnsupported"
            | "ATTESTED_WORKER_RUNTIME_POLICY_CAPABILITY_UNSUPPORTED" => {
                Some(Self::WorkerRuntimePolicyCapabilityUnsupported)
            }
            "WorkerRuntimePolicyRevisionStale"
            | "ATTESTED_WORKER_RUNTIME_POLICY_REVISION_STALE" => {
                Some(Self::WorkerRuntimePolicyRevisionStale)
            }
            "WorkerRuntimePolicyNotLoaded" | "ATTESTED_WORKER_RUNTIME_POLICY_NOT_LOADED" => {
                Some(Self::WorkerRuntimePolicyNotLoaded)
            }
            "WorkerRuntimePolicyControlUnavailable"
            | "ATTESTED_WORKER_RUNTIME_POLICY_CONTROL_UNAVAILABLE" => {
                Some(Self::WorkerRuntimePolicyControlUnavailable)
            }
            "SevSnpEvidenceSerializationFailed"
            | "ATTESTED_WORKER_SEV_SNP_EVIDENCE_SERIALIZATION_FAILED" => {
                Some(Self::SevSnpEvidenceSerializationFailed)
            }
            "UpstreamErrorRulesInitialFetchFailed"
            | "ATTESTED_WORKER_UPSTREAM_ERROR_RULES_INITIAL_FETCH_FAILED" => {
                Some(Self::UpstreamErrorRulesInitialFetchFailed)
            }
            "UpstreamErrorRulesNotLoaded" | "ATTESTED_WORKER_UPSTREAM_ERROR_RULES_NOT_LOADED" => {
                Some(Self::UpstreamErrorRulesNotLoaded)
            }
            "UpstreamErrorRulesInvalid" | "ATTESTED_WORKER_UPSTREAM_ERROR_RULES_INVALID" => {
                Some(Self::UpstreamErrorRulesInvalid)
            }
            "UpstreamErrorRulesHashMismatch"
            | "ATTESTED_WORKER_UPSTREAM_ERROR_RULES_HASH_MISMATCH" => {
                Some(Self::UpstreamErrorRulesHashMismatch)
            }
            "UpstreamErrorRulesCapabilityUnsupported"
            | "ATTESTED_WORKER_UPSTREAM_ERROR_RULES_CAPABILITY_UNSUPPORTED" => {
                Some(Self::UpstreamErrorRulesCapabilityUnsupported)
            }
            "UpstreamErrorRulesControlStreamFailed"
            | "ATTESTED_WORKER_UPSTREAM_ERROR_RULES_CONTROL_STREAM_FAILED" => {
                Some(Self::UpstreamErrorRulesControlStreamFailed)
            }
            _ => None,
        }
    }
    fn kind(self) -> AttestedWorkerErrorKind {
        match self {
            Self::TeeProfileParseFailed => AttestedWorkerErrorKind::Internal,
            Self::SystemTimeReadFailed => AttestedWorkerErrorKind::Internal,
            Self::InternalGrpcServerOpenFailed => AttestedWorkerErrorKind::Unavailable,
            Self::PartnerAccountIdentityResolutionFailed => AttestedWorkerErrorKind::Unavailable,
            Self::AccountProbeClockReadFailed => AttestedWorkerErrorKind::Internal,
            Self::CredentialBindingSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::UpstreamAuthorizationHeaderInvalid => AttestedWorkerErrorKind::Internal,
            Self::UpstreamHeaderInvalid => AttestedWorkerErrorKind::Internal,
            Self::UpstreamJsonRequestSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::WorkerAttestationSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::PartnerE2eeAttestationDocumentSerializationFailed => {
                AttestedWorkerErrorKind::Internal
            }
            Self::PartnerE2eeAttestationTranscriptSerializationFailed => {
                AttestedWorkerErrorKind::Internal
            }
            Self::CompletionGrpcStreamReadFailed => AttestedWorkerErrorKind::Unavailable,
            Self::CompletionSessionOpenFailed => AttestedWorkerErrorKind::Unavailable,
            Self::CompletionResponseChannelClosed => AttestedWorkerErrorKind::Unavailable,
            Self::CompletionRetryRequestWriteFailed => AttestedWorkerErrorKind::Unavailable,
            Self::CompletionRetrySelectionTimedOut => AttestedWorkerErrorKind::Unavailable,
            Self::CompletionRetrySelectionClosed => AttestedWorkerErrorKind::Unavailable,
            Self::CompletionResponseFragmentTooLarge => AttestedWorkerErrorKind::Internal,
            Self::CompletionPayloadSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::CompletionPayloadEncryptionFailed => AttestedWorkerErrorKind::Internal,
            Self::CompletionResponseMeasurementFailed => AttestedWorkerErrorKind::Internal,
            Self::CompletionUsageReceiptSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::RealtimeGrpcFrameReadFailed => AttestedWorkerErrorKind::Unavailable,
            Self::RealtimeGrpcFrameWriteFailed => AttestedWorkerErrorKind::Unavailable,
            Self::RealtimeStartFrameReadFailed => AttestedWorkerErrorKind::Unavailable,
            Self::RealtimeSessionStartFrameWriteFailed => AttestedWorkerErrorKind::Unavailable,
            Self::RealtimeStartMetadataReadFailed => AttestedWorkerErrorKind::Unavailable,
            Self::RealtimeStartMetadataDecryptFailed => AttestedWorkerErrorKind::Internal,
            Self::RealtimeClientFrameReadFailed => AttestedWorkerErrorKind::Unavailable,
            Self::RealtimeClientFrameDecryptFailed => AttestedWorkerErrorKind::Internal,
            Self::RealtimePingCloseFrameWriteFailed => AttestedWorkerErrorKind::Unavailable,
            Self::RealtimeCloseFrameWriteFailed => AttestedWorkerErrorKind::Unavailable,
            Self::RealtimeInvalidQueuedMessageCloseFrameWriteFailed => {
                AttestedWorkerErrorKind::Unavailable
            }
            Self::RealtimeQueuedPreflightCloseFrameWriteFailed => {
                AttestedWorkerErrorKind::Unavailable
            }
            Self::RealtimeUpstreamErrorCloseFrameWriteFailed => {
                AttestedWorkerErrorKind::Unavailable
            }
            Self::RealtimeWorkerFrameEncryptFailed => AttestedWorkerErrorKind::Internal,
            Self::RealtimeWorkerFrameWriteFailed => AttestedWorkerErrorKind::Unavailable,
            Self::RealtimeFailureReceiptWriteFailed => AttestedWorkerErrorKind::Unavailable,
            Self::OpenAiResponsesWebSocketAuthorizationHeaderInvalid => {
                AttestedWorkerErrorKind::Internal
            }
            Self::OpenAiResponsesWebSocketTurnStateHeaderInvalid => {
                AttestedWorkerErrorKind::Internal
            }
            Self::OpenAiResponsesWebSocketForwardedHeaderInvalid => {
                AttestedWorkerErrorKind::Internal
            }
            Self::OpenAiResponsesWebSocketFingerprintHeaderInvalid => {
                AttestedWorkerErrorKind::Internal
            }
            Self::ExecutedOperationSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::CompletionHeaderCountOverflow => AttestedWorkerErrorKind::Internal,
            Self::WorkerNoiseKeypairInitializationFailed => AttestedWorkerErrorKind::Internal,
            Self::UsageSigningPublicKeyDerivationFailed => AttestedWorkerErrorKind::Internal,
            Self::CompletionNoiseSessionHandshakeFailed => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeNoiseSessionHandshakeFailed => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionStartMetadataDecryptionFailed => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CompletionStartChunkDecryptionFailed => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionStartMetadataJsonInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionRequestBodyUtf8Invalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::SealedWorkerPayloadOpenFailed => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionPartsEncryptionFailed => AttestedWorkerErrorKind::Internal,
            Self::UsageReceiptJsonSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::UsageReceiptSigningFailed => AttestedWorkerErrorKind::Internal,
            Self::CompletionBodyChunkDecryptionFailed => AttestedWorkerErrorKind::InvalidArgument,
            Self::SevSnpWorkerReportDataBuildFailed => AttestedWorkerErrorKind::InvalidArgument,
            Self::SevSnpWorkerDocumentBuildFailed => AttestedWorkerErrorKind::Internal,
            Self::SevSnpPartnerPublicKeyEncodingInvalid => AttestedWorkerErrorKind::Internal,
            Self::SevSnpPartnerReportDataBuildFailed => AttestedWorkerErrorKind::InvalidArgument,
            Self::SevSnpPartnerDocumentBuildFailed => AttestedWorkerErrorKind::Internal,
            Self::PartnerAttestationPublicKeyEncodingInvalid => AttestedWorkerErrorKind::Internal,
            Self::ClaudeRequestWireSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::ClaudeSignatureRetryWireSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::ClaudeToolSignatureRetryWireSerializationFailed => {
                AttestedWorkerErrorKind::Internal
            }
            Self::ClaudeRequestJsonInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionAdapterSourceBodyJsonInvalid => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CompletionAdapterUpstreamBodySerializationFailed => {
                AttestedWorkerErrorKind::Internal
            }
            Self::CompletionReasoningBodyJsonInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionAdapterResponseUtf8Invalid => AttestedWorkerErrorKind::Internal,
            Self::CompletionAdapterResponseShapeInvalid => AttestedWorkerErrorKind::Internal,
            Self::CompletionHistoryBodyJsonInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionHistoryBodySerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::CompletionAdapterSseDataSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::ResponsesToAnthropicSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::ResponsesToChatSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::AnthropicToResponsesSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::CompletionAdapterSseEventUtf8Invalid => AttestedWorkerErrorKind::Internal,
            Self::CompletionAdapterPendingSseUtf8Invalid => AttestedWorkerErrorKind::Internal,
            Self::OpenAiModelsResponseSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::OpenAiResponsesWebSocketBinaryUtf8Invalid => AttestedWorkerErrorKind::Internal,
            Self::OpenAiMultipartHeadersUtf8Invalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::OpenAiResponsesRequestJsonInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::OpenAiRawBodyBase64Invalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::UpstreamResponseBodyTextDecodeFailed => AttestedWorkerErrorKind::Internal,
            Self::OpenAiResponsesWebSocketRequestSerializationFailed => {
                AttestedWorkerErrorKind::Internal
            }
            Self::OpenAiResponseAdaptationFailed => AttestedWorkerErrorKind::Internal,
            Self::ClaudeResponseAdaptationFailed => AttestedWorkerErrorKind::Internal,
            Self::OpenAiStreamAdaptationFailed => AttestedWorkerErrorKind::Internal,
            Self::ClaudeStreamAdaptationFailed => AttestedWorkerErrorKind::Internal,
            Self::EgressPrimaryEndpointRejected => AttestedWorkerErrorKind::Unavailable,
            Self::EgressPrimaryRequestFailed => AttestedWorkerErrorKind::Unavailable,
            Self::EgressFallbackEndpointRejected => AttestedWorkerErrorKind::Unavailable,
            Self::EgressFallbackRequestFailed => AttestedWorkerErrorKind::Unavailable,
            Self::OpenAiModelsResponseJsonInvalid => AttestedWorkerErrorKind::Internal,
            Self::OpenAiModelsResponseShapeInvalid => AttestedWorkerErrorKind::Internal,
            Self::OpenAiModelsResponseEmpty => AttestedWorkerErrorKind::Internal,
            Self::UpstreamStreamIncomplete => AttestedWorkerErrorKind::Internal,
            Self::UsageOutcomeMissing => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamConnectResultFrameInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamConnectFailureIdentityMissing => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamConnectFailureMessageMissing => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamConnectSuccessPipeIdMissing => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamConnectFailureErrorCodeInvalid => {
                AttestedWorkerErrorKind::Internal
            }
            Self::PartnerUpstreamConnectFailureMessageInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamConnectSuccessPipeIdInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamCloseErrorCodeInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamCloseErrorMessageMissing => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamCloseErrorMessageInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamErrorCodeMissing => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamErrorCodeInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamErrorMessageMissing => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamErrorMessageInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamInboundFrameKindInvalid => AttestedWorkerErrorKind::Internal,
            Self::ClaudeOAuthProfileResponseJsonInvalid => AttestedWorkerErrorKind::Internal,
            Self::OpenAiCompletionTerminalPayloadInvalid => AttestedWorkerErrorKind::Internal,
            Self::ClaudeOAuthProfileResponseReadFailed => AttestedWorkerErrorKind::Internal,
            Self::CodexFingerprintContextMissing => AttestedWorkerErrorKind::Internal,
            Self::RealtimePreflightFailureCloseFrameWriteFailed => {
                AttestedWorkerErrorKind::Unavailable
            }
            Self::RealtimeUpstreamEndedCloseFrameWriteFailed => {
                AttestedWorkerErrorKind::Unavailable
            }
            Self::RealtimeUpstreamCloseMessageFrameWriteFailed => {
                AttestedWorkerErrorKind::Unavailable
            }
            Self::ConfigInternalGrpcAddressInvalid => AttestedWorkerErrorKind::Internal,
            Self::ConfigWorkerIdMissing => AttestedWorkerErrorKind::Internal,
            Self::ConfigWorkerIncarnationIdInvalid => AttestedWorkerErrorKind::Internal,
            Self::ConfigWorkerVersionMissing => AttestedWorkerErrorKind::Internal,
            Self::ConfigSevSnpVmplInvalid => AttestedWorkerErrorKind::Internal,
            Self::ConfigInternalGrpcBindAddressInvalid => AttestedWorkerErrorKind::Internal,
            Self::ConfigRelayGrpcTargetMissing => AttestedWorkerErrorKind::Internal,
            Self::ConfigWorkerApiKeyMissing => AttestedWorkerErrorKind::Internal,
            Self::CriticalTaskExited
            | Self::RuntimeExited
            | Self::OpenAiResponsesWebSocketAggregationStateInvalid => {
                AttestedWorkerErrorKind::Internal
            }
            Self::ModelCapabilityInputJsonInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::ModelCapabilityModelListEmpty => AttestedWorkerErrorKind::InvalidArgument,
            Self::ModelCapabilitySerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::AccountStatusRelayConnectFailed => AttestedWorkerErrorKind::Unavailable,
            Self::AccountStatusWorkerApiKeyMissing => AttestedWorkerErrorKind::Internal,
            Self::AccountStatusMetadataInvalid => AttestedWorkerErrorKind::Internal,
            Self::AccountStatusRpcFailed => AttestedWorkerErrorKind::Unavailable,
            Self::CompletionRequestMetadataFrameMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionMetadataChunkInitialSequenceInvalid => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CompletionMetadataChunkSequenceMismatch => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CompletionMetadataChunkIndexMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionMetadataChunkCountInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionMetadataChunkBase64Invalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionMetadataSizeExceeded => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionMetadataFinalFlagInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionMetadataChunkMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionBodyBeforeMetadataComplete => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionBodyFrameRequestIdMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionBodyFrameSequenceMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionBodyChunkDataMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionRequestBodySizeExceeded => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionBodyEndPayloadPresent => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionBodyFrameKindInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionBodyEndFrameMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionRetryMetadataInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::ProvisionCredentialFieldsMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::UsageSigningPublicKeyMismatch => AttestedWorkerErrorKind::Internal,
            Self::CompletionMetadataFrameKindInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionMetadataFrameRequestIdMismatch => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CompletionMetadataFrameSequenceInvalid => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CompletionMetadataFramePayloadMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionMetadataChunkFrameKindInvalid => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CompletionMetadataChunkFrameRequestIdMismatch => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CompletionMetadataChunkFramePayloadMissing => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CompletionMetadataChunkPayloadRequestIdMismatch => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CompletionMetadataRequestIdMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionMetadataModelMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionBodyLengthMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionBodyDigestMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionBodyEncodingUnsupported => AttestedWorkerErrorKind::InvalidArgument,
            Self::CanonicalCompletionRequestInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionIngressJsonRequired => AttestedWorkerErrorKind::InvalidArgument,
            Self::UsageExecutedOperationMissing => AttestedWorkerErrorKind::Internal,
            Self::CompletionBodyChunkPayloadMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::PartnerRouteOwnerUserIdMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::PartnerRouteInstanceIdMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionSessionStartFrameMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionSessionStartFrameKindInvalid => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CompletionSessionStartFrameSequenceInvalid => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::ProvisionSealedPayloadMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::AccountMaintenanceOperationMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::AccountBenefitsFailed => AttestedWorkerErrorKind::Unavailable,
            Self::UpstreamRouteModeMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::UpstreamRouteModeUnsupported => AttestedWorkerErrorKind::InvalidArgument,
            Self::UpstreamHeaderValueInvalid => AttestedWorkerErrorKind::Internal,
            Self::UpstreamHeaderNameInvalid => AttestedWorkerErrorKind::Internal,
            Self::ClaudeEndpointUnsupported => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionReasoningEffortMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionReasoningEffortUnsupported => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionUpstreamOperationMissing => AttestedWorkerErrorKind::Internal,
            Self::ResponsesRequestBodyObjectRequired => AttestedWorkerErrorKind::InvalidArgument,
            Self::ChatCompletionsRequestBodyObjectRequired => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::ChatCompletionsMessagesArrayRequired => AttestedWorkerErrorKind::InvalidArgument,
            Self::ChatCompletionsMessagesMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::ClaudeMessagesRequestBodyObjectRequired => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::ClaudeMessagesArrayRequired => AttestedWorkerErrorKind::InvalidArgument,
            Self::ClaudeMessagesMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::ResponsesInputMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::ResponsesMessagesMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::ChatGptAccountIdMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::ChatGptUsageAccountIdMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::OpenAiInputTokenCountMissing => AttestedWorkerErrorKind::Internal,
            Self::OpenAiEndpointUnsupported => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexEndpointUnsupported => AttestedWorkerErrorKind::InvalidArgument,
            Self::OpenAiImageRequestBodyObjectRequired => AttestedWorkerErrorKind::InvalidArgument,
            Self::OpenAiImagePromptMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::OpenAiImageEditInputMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexImageCountUnsupported => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexImageResponseDataMissing => AttestedWorkerErrorKind::Internal,
            Self::OpenAiImageEditMultipartPromptMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::OpenAiImageEditMultipartFileMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::MultipartBoundaryParameterMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::MultipartBoundaryValueMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::MultipartPartInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::OpenAiImageEditMultipartFileEmpty => AttestedWorkerErrorKind::InvalidArgument,
            Self::RawUpstreamBodyMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::RawUpstreamContentTypeMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::OpenAiResponsesWebSocketUrlSchemeInvalid => AttestedWorkerErrorKind::Internal,
            Self::OpenAiResponsesPathPrefixInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::OpenAiResponsesPathInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::OpenAiResponsesPathEmpty => AttestedWorkerErrorKind::InvalidArgument,
            Self::UpstreamPathPrefixInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::UpstreamPathInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::UpstreamPathSegmentCountInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::OAuthRefreshFieldsMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::OAuthRefreshOperationConflict => AttestedWorkerErrorKind::FailedPrecondition,
            Self::OAuthRefreshCredentialUnavailable => AttestedWorkerErrorKind::FailedPrecondition,
            Self::OAuthRefreshTokenRevisionMismatch => AttestedWorkerErrorKind::FailedPrecondition,
            Self::OAuthRefreshSyncKeyMismatch => AttestedWorkerErrorKind::FailedPrecondition,
            Self::OAuthRefreshModeUnsupported => AttestedWorkerErrorKind::InvalidArgument,
            Self::OAuthRefreshTokenMissing => AttestedWorkerErrorKind::FailedPrecondition,
            Self::OAuthRefreshRequestBuildFailed => AttestedWorkerErrorKind::Internal,
            Self::OAuthRefreshResponseReadFailed => AttestedWorkerErrorKind::Internal,
            Self::OAuthRefreshResponseInvalid => AttestedWorkerErrorKind::Internal,
            Self::OAuthRefreshGrantInvalid => AttestedWorkerErrorKind::Unauthenticated,
            Self::OAuthRefreshTokenInvalid => AttestedWorkerErrorKind::Unauthenticated,
            Self::OAuthRefreshTokenExpired => AttestedWorkerErrorKind::Unauthenticated,
            Self::OAuthRefreshTokenRevoked => AttestedWorkerErrorKind::Unauthenticated,
            Self::OAuthRefreshTokenInvalidated => AttestedWorkerErrorKind::Unauthenticated,
            Self::OAuthRefreshTokenReused => AttestedWorkerErrorKind::Unauthenticated,
            Self::OAuthRefreshAccountOnHold => AttestedWorkerErrorKind::Unauthenticated,
            Self::OAuthRefreshTokenRejected => AttestedWorkerErrorKind::Unauthenticated,
            Self::OAuthRefreshResultSealFailed => AttestedWorkerErrorKind::Internal,
            Self::OAuthRefreshControlStreamFailed => AttestedWorkerErrorKind::Unavailable,
            Self::CompletionReasoningEffortMissing => AttestedWorkerErrorKind::Internal,
            Self::ModerationRuntimeMetadataInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CrossProviderCompactionProfileMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::CrossProviderCompactionForeignCapsuleUnsupported => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CrossProviderCompactionCapsuleInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CrossProviderCompactionCapsuleVersionUnsupported => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CrossProviderCompactionSummaryEmpty => AttestedWorkerErrorKind::Unavailable,
            Self::CrossProviderCompactionSummaryTooLarge => AttestedWorkerErrorKind::Unavailable,
            Self::CrossProviderCompactionResponseInvalid => AttestedWorkerErrorKind::Unavailable,
            Self::CrossProviderCompactionResponseSerializationFailed => {
                AttestedWorkerErrorKind::Internal
            }
            Self::ClaudeFingerprintContextInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexFingerprintContextInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexFingerprintProfileMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexFingerprintVersionMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexFingerprintOriginatorMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexFingerprintInstallationIdInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexFingerprintSessionIdInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexFingerprintThreadIdInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexFingerprintRootSessionThreadMismatch => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CodexFingerprintAgentNameInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexFingerprintSandboxModeMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexFingerprintReviewFlagsMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexFingerprintTurnIdInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexFingerprintWindowIdInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexFingerprintTurnMetadataBuildFailed => AttestedWorkerErrorKind::Internal,
            Self::CodexFingerprintHttpHeaderMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexFingerprintWebSocketHeaderMismatch => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CodexFingerprintOAuthHeaderMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataBuildFailed => AttestedWorkerErrorKind::Internal,
            Self::CodexMetadataSizeExceeded => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataJsonInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataObjectRequired => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataInstallationIdInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataSessionIdInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataThreadIdInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataAgentNameFieldInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataRequestKindFieldInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataRequestKindUnsupported => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataTurnIdFieldInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataTurnIdInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataWindowIdFieldInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataWindowIdInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataSandboxModeFieldInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataSandboxFieldInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataSandboxTokenInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataSandboxModeUnsupported => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataReviewFlagInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataOptionalUuidInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataSubagentKindInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataExtraEntryCountExceeded => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataExtraKeyInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataExtraValueTypeInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataExtraValueSizeExceeded => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataAgentPathInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataAgentPathRootInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataAgentPathEmptySegment => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataAgentPathSegmentInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataSubagentHeaderMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataSubagentLineageIncomplete => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CodexMetadataHeaderMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexMetadataSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::ProxiedUpstreamUrlInvalid => AttestedWorkerErrorKind::Internal,
            Self::ProxiedUpstreamSchemeInvalid => AttestedWorkerErrorKind::Internal,
            Self::ProxiedUpstreamHostMissing => AttestedWorkerErrorKind::Internal,
            Self::ProxiedUpstreamPortMissing => AttestedWorkerErrorKind::Internal,
            Self::ProxiedUpstreamProxyConfigMissing => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamUrlInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamSchemeInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamHostMissing => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamPortMissing => AttestedWorkerErrorKind::Internal,
            Self::AllowedUpstreamUrlInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::AllowedUpstreamSchemeInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::AllowedUpstreamHostMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::AllowedUpstreamHostRejected => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexModelsUrlInvalid => AttestedWorkerErrorKind::Internal,
            Self::CodexUpstreamRouteMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::CodexImageUpstreamRouteMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::OpenAiResponsesWebSocketUrlInvalid => AttestedWorkerErrorKind::Internal,
            Self::OpenAiResponsesWebSocketSchemeConversionFailed => {
                AttestedWorkerErrorKind::Internal
            }
            Self::RealtimeUpstreamRouteMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::OpenAiResponsesWebSocketBaseUrlInvalid => AttestedWorkerErrorKind::Internal,
            Self::OpenAiResponsesWebSocketBaseSchemeInvalid => AttestedWorkerErrorKind::Internal,
            Self::RealtimeWebSocketUrlInvalid => AttestedWorkerErrorKind::Internal,
            Self::RealtimeUpstreamTargetInvalid => AttestedWorkerErrorKind::Internal,
            Self::RealtimeResumeStateMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeStartMetadataFrameMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeStartMetadataFrameKindInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeStartMetadataFrameSessionMismatch => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::RealtimeStartMetadataFrameSequenceInvalid => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::RealtimeStartMetadataFramePayloadMissing => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::RealtimeInboundOperationUnsupported => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeSessionStartFrameKindInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeSessionIdMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeRequestIdMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeNoiseHandshakeMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeInboundOperationMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeWebSocketPayloadEmpty => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeWebSocketPayloadJsonInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeWebSocketMessageTypeMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeResponseAppendUnsupported => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeWebSocketRequestTypeUnsupported => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::RealtimeSessionStartFrameMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeTurnQueueRestoreFailed => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeClientMessagePayloadMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeTurnRequestIdInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeClientFrameKindUnexpected => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeUpstreamMessageTypeUnsupported => AttestedWorkerErrorKind::Internal,
            Self::RealtimeCodexFingerprintMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeCodexFingerprintInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::AccountProbeCredentialIdentityMismatch => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CompletionRouteCredentialIdentityMismatch => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::CompletionStartRequestIdMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionStartProviderMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::CompletionStartModelMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::ProvisionAccountKeyMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::ProvisionAccountKeyTypeMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::ProvisionCredentialRegistrationIdMismatch => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::ProvisionCredentialBindingIdMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::ProvisionCredentialRuntimeRevisionMismatch => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::ProvisionCredentialWorkerGenerationMismatch => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::PartnerAccountTierMissing => AttestedWorkerErrorKind::FailedPrecondition,
            Self::RouteMonitorCredentialIdentityMismatch => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::RealtimeFrameRequestIdMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeFrameProviderMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeFrameModelMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeFrameInboundOperationMismatch => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeRouteCredentialIdentityMismatch => {
                AttestedWorkerErrorKind::InvalidArgument
            }
            Self::SevSnpGuestDeviceUnavailable => AttestedWorkerErrorKind::Unavailable,
            Self::SevSnpReportRequestFailed => AttestedWorkerErrorKind::Internal,
            Self::SevSnpCertificateChainMissing => AttestedWorkerErrorKind::Internal,
            Self::SevSnpArkCertificateMissing => AttestedWorkerErrorKind::Internal,
            Self::SevSnpArkCertificateParseFailed => AttestedWorkerErrorKind::Internal,
            Self::SevSnpArkCertificatePemEncodingFailed => AttestedWorkerErrorKind::Internal,
            Self::SevSnpArkCertificatePemUtf8Invalid => AttestedWorkerErrorKind::Internal,
            Self::SevSnpAskCertificateMissing => AttestedWorkerErrorKind::Internal,
            Self::SevSnpAskCertificateParseFailed => AttestedWorkerErrorKind::Internal,
            Self::SevSnpAskCertificatePemEncodingFailed => AttestedWorkerErrorKind::Internal,
            Self::SevSnpAskCertificatePemUtf8Invalid => AttestedWorkerErrorKind::Internal,
            Self::SevSnpVekCertificateMissing => AttestedWorkerErrorKind::Internal,
            Self::SevSnpVekCertificateParseFailed => AttestedWorkerErrorKind::Internal,
            Self::SevSnpVekCertificatePemEncodingFailed => AttestedWorkerErrorKind::Internal,
            Self::SevSnpVekCertificatePemUtf8Invalid => AttestedWorkerErrorKind::Internal,
            Self::SevSnpPlatformUnsupported => AttestedWorkerErrorKind::Unavailable,
            Self::EgressPrimaryResponseJsonInvalid => AttestedWorkerErrorKind::Internal,
            Self::EgressPrimaryServiceRejected => AttestedWorkerErrorKind::Unavailable,
            Self::EgressPrimaryClockReadFailed => AttestedWorkerErrorKind::Internal,
            Self::EgressPrimaryTimestampOverflow => AttestedWorkerErrorKind::Internal,
            Self::EgressPrimaryObservationInvalid => AttestedWorkerErrorKind::Internal,
            Self::EgressFallbackResponseJsonInvalid => AttestedWorkerErrorKind::Internal,
            Self::EgressFallbackObservationInvalid => AttestedWorkerErrorKind::Internal,
            Self::EgressFallbackClockReadFailed => AttestedWorkerErrorKind::Internal,
            Self::EgressFallbackTimestampOverflow => AttestedWorkerErrorKind::Internal,
            Self::CompletionUpstreamStreamIdleTimedOut => AttestedWorkerErrorKind::Unavailable,
            Self::OpenAiResponsesWebSocketLeaseConnectionMissing => {
                AttestedWorkerErrorKind::Unavailable
            }
            Self::OpenAiResponsesWebSocketConnectionClosed => AttestedWorkerErrorKind::Unavailable,
            Self::OpenAiResponsesWebSocketWriteTimedOut => AttestedWorkerErrorKind::Unavailable,
            Self::OpenAiResponsesWebSocketWriteFailed => AttestedWorkerErrorKind::Unavailable,
            Self::OpenAiResponsesWebSocketReadTimedOut => AttestedWorkerErrorKind::Unavailable,
            Self::OpenAiResponsesWebSocketStreamClosed => AttestedWorkerErrorKind::Unavailable,
            Self::OpenAiResponsesWebSocketReadFailed => AttestedWorkerErrorKind::Unavailable,
            Self::OpenAiResponsesWebSocketHealthCheckFailed => AttestedWorkerErrorKind::Unavailable,
            Self::OpenAiResponsesWebSocketConnectFailed => AttestedWorkerErrorKind::Unavailable,
            Self::OpenAiResponsesWebSocketPingTimedOut => AttestedWorkerErrorKind::Unavailable,
            Self::OpenAiResponsesWebSocketPingFailed => AttestedWorkerErrorKind::Unavailable,
            Self::OpenAiResponsesWebSocketPongWriteFailed => AttestedWorkerErrorKind::Unavailable,
            Self::OpenAiResponsesWebSocketBoundConnectionUnavailable => {
                AttestedWorkerErrorKind::Unavailable
            }
            Self::OpenAiResponsesWebSocketPoolAcquireTimedOut => {
                AttestedWorkerErrorKind::Unavailable
            }
            Self::OpenAiResponsesWebSocketConnectTimedOut => AttestedWorkerErrorKind::Unavailable,
            Self::OpenAiResponsesWebSocketEventJsonInvalid => AttestedWorkerErrorKind::Internal,
            Self::OpenAiResponsesWebSocketFinalResponseSerializationFailed => {
                AttestedWorkerErrorKind::Internal
            }
            Self::OpenAiResponsesWebSocketTerminalResponseMissing => {
                AttestedWorkerErrorKind::Internal
            }
            Self::PartnerUpstreamConnectFailureBizCodeInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamConnectFailureHttpCodeInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamCloseBizCodeInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamCloseHttpCodeInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamErrorBizCodeInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamErrorHttpCodeInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamConnectFailureIdentityInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerCoordinatorConnectFailed => AttestedWorkerErrorKind::Unavailable,
            Self::PartnerCoordinatorRequestFailed => AttestedWorkerErrorKind::Unavailable,
            Self::PartnerCoordinatorRemoteErrorIdentityMissing => AttestedWorkerErrorKind::Internal,
            Self::PartnerCoordinatorRemoteErrorIdentityIncomplete => {
                AttestedWorkerErrorKind::Internal
            }
            Self::PartnerCoordinatorRemoteErrorIdentityInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerCoordinatorMetadataInvalid => AttestedWorkerErrorKind::Internal,
            Self::PartnerUpstreamConnectFrameSendFailed => AttestedWorkerErrorKind::Unavailable,
            Self::PartnerUpstreamConnectResultTimedOut => AttestedWorkerErrorKind::Unavailable,
            Self::PartnerUpstreamConnectResultStreamClosed => AttestedWorkerErrorKind::Unavailable,
            Self::CompletionRetryTerminalErrorIdentityMissing => AttestedWorkerErrorKind::Internal,
            Self::CompletionRetryTerminalErrorIdentityIncomplete => {
                AttestedWorkerErrorKind::Internal
            }
            Self::CompletionRetryTerminalErrorIdentityInvalid => AttestedWorkerErrorKind::Internal,
            Self::FingerprintRegistryRequired => AttestedWorkerErrorKind::FailedPrecondition,
            Self::FingerprintInitialBundleUnavailable => AttestedWorkerErrorKind::Unavailable,
            Self::FingerprintBundleHashMismatch => AttestedWorkerErrorKind::FailedPrecondition,
            Self::FingerprintBundleJsonInvalid => AttestedWorkerErrorKind::FailedPrecondition,
            Self::FingerprintBundleSchemaUnsupported => AttestedWorkerErrorKind::FailedPrecondition,
            Self::FingerprintBundleProfilesMissing => AttestedWorkerErrorKind::FailedPrecondition,
            Self::FingerprintBundleCapabilityUnsupported => {
                AttestedWorkerErrorKind::FailedPrecondition
            }
            Self::FingerprintBundleRevisionStale => AttestedWorkerErrorKind::FailedPrecondition,
            Self::FingerprintBundleNotLoaded => AttestedWorkerErrorKind::Unavailable,
            Self::FingerprintControlStreamOpenFailed => AttestedWorkerErrorKind::Unavailable,
            Self::FingerprintControlEventSendFailed => AttestedWorkerErrorKind::Unavailable,
            Self::FingerprintControlCommandInvalid => AttestedWorkerErrorKind::Internal,
            Self::OpenAiProfileAccessTokenMissing => AttestedWorkerErrorKind::FailedPrecondition,
            Self::ClaudeOAuthProfileAuthorizationHeaderInvalid => AttestedWorkerErrorKind::Internal,
            Self::AccountUsageProbeUnsupported => AttestedWorkerErrorKind::FailedPrecondition,
            Self::ProtocolSchemaRegistryRequired => AttestedWorkerErrorKind::FailedPrecondition,
            Self::ProtocolSchemaInitialBundleUnavailable => AttestedWorkerErrorKind::Unavailable,
            Self::ProtocolSchemaBundleHashMismatch => AttestedWorkerErrorKind::FailedPrecondition,
            Self::ProtocolSchemaBundleJsonInvalid => AttestedWorkerErrorKind::FailedPrecondition,
            Self::ProtocolSchemaBundleSchemaUnsupported => {
                AttestedWorkerErrorKind::FailedPrecondition
            }
            Self::ProtocolSchemaBundleProfilesMissing => {
                AttestedWorkerErrorKind::FailedPrecondition
            }
            Self::ProtocolSchemaBundleCapabilityUnsupported => {
                AttestedWorkerErrorKind::FailedPrecondition
            }
            Self::ProtocolSchemaBundleRevisionStale => AttestedWorkerErrorKind::FailedPrecondition,
            Self::ProtocolSchemaBundleNotLoaded => AttestedWorkerErrorKind::Unavailable,
            Self::ProtocolSchemaProfileMissing => AttestedWorkerErrorKind::FailedPrecondition,
            Self::ProtocolSchemaRequestJsonInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::ProtocolSchemaRequestJsonSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::ProtocolSchemaRequiredFieldMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::ProtocolSchemaControlStreamOpenFailed => AttestedWorkerErrorKind::Unavailable,
            Self::ProtocolSchemaControlEventSendFailed => AttestedWorkerErrorKind::Unavailable,
            Self::ProtocolSchemaControlCommandInvalid => AttestedWorkerErrorKind::Internal,
            Self::ResponsesToolDeclarationConflict => AttestedWorkerErrorKind::InvalidArgument,
            Self::ResponsesToolChoiceInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::ChatToResponsesSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::CompletionAdapterToolCallArgumentsInvalid => AttestedWorkerErrorKind::Internal,
            Self::CompletionFrameVariantMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeFrameVariantMissing => AttestedWorkerErrorKind::InvalidArgument,
            Self::RealtimeOutboundFrameKindInvalid => AttestedWorkerErrorKind::Internal,
            Self::CodexHttpRequestCompressionFailed => AttestedWorkerErrorKind::Internal,
            Self::ModerationConfigUnavailable => AttestedWorkerErrorKind::Unavailable,
            Self::ModerationConfigHashMismatch => AttestedWorkerErrorKind::FailedPrecondition,
            Self::ModerationConfigJsonInvalid => AttestedWorkerErrorKind::FailedPrecondition,
            Self::ModerationExecutionUnavailable => AttestedWorkerErrorKind::Unavailable,
            Self::ModerationResultInvalid => AttestedWorkerErrorKind::Internal,
            Self::ModerationResultReportFailed => AttestedWorkerErrorKind::Unavailable,
            Self::ModerationUpstreamTimedOut => AttestedWorkerErrorKind::Unavailable,
            Self::ModerationContentBlocked => AttestedWorkerErrorKind::PermissionDenied,
            Self::CompletionInputTokenLimitMissing => AttestedWorkerErrorKind::FailedPrecondition,
            Self::CompletionInputTokenLimitExceeded => AttestedWorkerErrorKind::InvalidArgument,
            Self::ModerationSessionKeyInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::AccountMaintenanceProbeTimedOut => AttestedWorkerErrorKind::Unavailable,
            Self::OAuthRefreshUpstreamRejectionUnconfirmed => AttestedWorkerErrorKind::Unavailable,
            Self::OAuthRefreshScopeInvalid => AttestedWorkerErrorKind::FailedPrecondition,
            Self::OpenAiUsageProfileRequestBuildFailed => AttestedWorkerErrorKind::Internal,
            Self::OpenAiUsageProfileResponseReadFailed => AttestedWorkerErrorKind::Internal,
            Self::OpenAiUsageProfileResponseJsonInvalid => AttestedWorkerErrorKind::Internal,
            Self::OpenAiUsageProfileTierMissing => AttestedWorkerErrorKind::FailedPrecondition,
            Self::UpstreamBundleSetMismatch => AttestedWorkerErrorKind::FailedPrecondition,
            Self::WorkerRuntimePolicyInitialUnavailable => AttestedWorkerErrorKind::Unavailable,
            Self::WorkerRuntimePolicyHashMismatch => AttestedWorkerErrorKind::FailedPrecondition,
            Self::WorkerRuntimePolicyJsonInvalid => AttestedWorkerErrorKind::FailedPrecondition,
            Self::WorkerRuntimePolicySchemaUnsupported => {
                AttestedWorkerErrorKind::FailedPrecondition
            }
            Self::WorkerRuntimePolicyCapabilityUnsupported => {
                AttestedWorkerErrorKind::FailedPrecondition
            }
            Self::WorkerRuntimePolicyRevisionStale => AttestedWorkerErrorKind::FailedPrecondition,
            Self::WorkerRuntimePolicyNotLoaded => AttestedWorkerErrorKind::Unavailable,
            Self::WorkerRuntimePolicyControlUnavailable => AttestedWorkerErrorKind::Unavailable,
            Self::SevSnpEvidenceSerializationFailed => AttestedWorkerErrorKind::Internal,
            Self::UpstreamErrorRulesInitialFetchFailed => AttestedWorkerErrorKind::Unavailable,
            Self::UpstreamErrorRulesNotLoaded => AttestedWorkerErrorKind::Unavailable,
            Self::UpstreamErrorRulesInvalid => AttestedWorkerErrorKind::FailedPrecondition,
            Self::UpstreamErrorRulesHashMismatch => AttestedWorkerErrorKind::FailedPrecondition,
            Self::UpstreamErrorRulesCapabilityUnsupported => {
                AttestedWorkerErrorKind::FailedPrecondition
            }
            Self::UpstreamErrorRulesControlStreamFailed => AttestedWorkerErrorKind::Unavailable,
        }
    }
    pub(crate) fn http_code(self) -> u16 {
        self.descriptor_value().http_code
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, ApiStatus)]
pub enum AttestedWorkerApiStatus {
    #[api_status(
        http = 400,
        biz = 330101,
        code = "ATTESTED_WORKER_ID_MISMATCH",
        message = "AttestedWorker identity does not match the request"
    )]
    AttestedWorkerIdMismatch,
    #[api_status(
        http = 400,
        biz = 330110,
        code = "ATTESTED_WORKER_CLAUDE_FINGERPRINT_UNSUPPORTED",
        message = "Claude request fingerprint is unsupported"
    )]
    ClaudeFingerprintUnsupported,
    #[api_status(
        http = 400,
        biz = 330103,
        code = "ATTESTED_WORKER_ENVELOPE_USER_ID_MISSING",
        message = "Encrypted envelope is missing the user identity"
    )]
    MissingEnvelopeUserId,
    #[api_status(
        http = 400,
        biz = 330106,
        code = "ATTESTED_WORKER_REMOVE_CREDENTIAL_FIELDS_MISSING",
        message = "Credential removal request is incomplete"
    )]
    MissingRemoveCredentialFields,
    #[api_status(
        http = 400,
        biz = 330107,
        code = "ATTESTED_WORKER_MAINTENANCE_FIELDS_MISSING",
        message = "Account maintenance request is incomplete"
    )]
    MissingMaintenanceFields,
    #[api_status(
        http = 400,
        biz = 330108,
        code = "ATTESTED_WORKER_CREDENTIAL_FENCE_INVALID",
        message = "Credential fence is incomplete"
    )]
    InvalidCredentialFence,
    #[api_status(
        http = 400,
        biz = 330201,
        code = "ATTESTED_WORKER_SELECTED_CREDENTIAL_MISSING",
        message = "Relay did not select a credential"
    )]
    MissingSelectedCredential,
    #[api_status(
        http = 404,
        biz = 330202,
        code = "ATTESTED_WORKER_SELECTED_CREDENTIAL_UNAVAILABLE",
        message = "Selected credential is unavailable"
    )]
    CredentialUnavailable,
    #[api_status(
        http = 409,
        biz = 330203,
        code = "ATTESTED_WORKER_RUNTIME_CONFIG_REVISION_MISMATCH",
        message = "Selected runtime config revision is stale"
    )]
    RuntimeConfigRevisionMismatch,
    #[api_status(
        http = 409,
        biz = 330205,
        code = "ATTESTED_WORKER_GENERATION_MISMATCH",
        message = "Credential targets a different Attested Worker runtime"
    )]
    AttestedWorkerGenerationMismatch,
    #[api_status(
        http = 409,
        biz = 330206,
        code = "ATTESTED_WORKER_CREDENTIAL_BINDING_CONFLICT",
        message = "Credential binding conflicts with an existing runtime copy"
    )]
    CredentialBindingConflict,
    #[api_status(
        http = 409,
        biz = 330207,
        code = "ATTESTED_WORKER_CREDENTIAL_PROVISION_STALE",
        message = "Runtime config provision revision is stale"
    )]
    StaleCredentialProvision,
    #[api_status(
        http = 409,
        biz = 330208,
        code = "ATTESTED_WORKER_RUNTIME_CONFIG_REVISION_CONFLICT",
        message = "Runtime config payload changed without incrementing its revision"
    )]
    RuntimeConfigRevisionConflict,
    #[api_status(
        http = 409,
        biz = 330210,
        code = "ATTESTED_WORKER_CREDENTIAL_TOKEN_PROVISION_STALE",
        message = "Credential token revision is stale"
    )]
    StaleCredentialTokenProvision,
    #[api_status(
        http = 409,
        biz = 330209,
        code = "ATTESTED_WORKER_CREDENTIAL_REFRESH_REQUIRED",
        message = "Partner access token must be refreshed before routing"
    )]
    CredentialRefreshRequired,
    #[api_status(
        http = 400,
        biz = 330301,
        code = "ATTESTED_WORKER_LLM_PROVIDER_UNSUPPORTED",
        message = "LLM provider is unsupported"
    )]
    UnsupportedLlmProvider,
    #[api_status(
        http = 401,
        biz = 330401,
        code = "ATTESTED_WORKER_UPSTREAM_AUTH_FAILED",
        message = "Upstream authentication failed"
    )]
    UpstreamAuthFailed,
    #[api_status(
        http = 401,
        biz = 330445,
        code = "ATTESTED_WORKER_UPSTREAM_ACCESS_TOKEN_REFRESH_REQUIRED",
        message = "Upstream rejected the OAuth access token; refresh is required"
    )]
    UpstreamAccessTokenRefreshRequired,
    #[api_status(
        http = 401,
        biz = 330441,
        code = "ATTESTED_WORKER_UPSTREAM_CREDENTIAL_INVALID",
        message = "Upstream credential is invalid"
    )]
    UpstreamCredentialInvalid,
    #[api_status(
        http = 401,
        biz = 330442,
        code = "ATTESTED_WORKER_UPSTREAM_CREDENTIAL_EXPIRED",
        message = "Upstream credential has expired"
    )]
    UpstreamCredentialExpired,
    #[api_status(
        http = 401,
        biz = 330443,
        code = "ATTESTED_WORKER_UPSTREAM_CREDENTIAL_REVOKED",
        message = "Upstream credential has been revoked"
    )]
    UpstreamCredentialRevoked,
    #[api_status(
        http = 401,
        biz = 330444,
        code = "ATTESTED_WORKER_UPSTREAM_CREDENTIAL_INVALIDATED",
        message = "Upstream credential has been invalidated"
    )]
    UpstreamCredentialInvalidated,
    #[api_status(
        http = 429,
        biz = 330402,
        code = "ATTESTED_WORKER_UPSTREAM_QUOTA_EXCEEDED",
        message = "Upstream account quota is exhausted"
    )]
    UpstreamQuotaExceeded,
    #[api_status(
        http = 429,
        biz = 330403,
        code = "ATTESTED_WORKER_UPSTREAM_RATE_LIMITED",
        message = "Upstream model rate limit was exceeded"
    )]
    UpstreamRateLimited,
    #[api_status(
        http = 422,
        biz = 330404,
        code = "ATTESTED_WORKER_UPSTREAM_MODEL_UNSUPPORTED",
        message = "Upstream account does not support the model"
    )]
    UpstreamModelUnsupported,
    #[api_status(
        http = 402,
        biz = 330440,
        code = "ATTESTED_WORKER_UPSTREAM_MODEL_CREDITS_REQUIRED",
        message = "Upstream model requires paid usage credits"
    )]
    UpstreamModelCreditsRequired,
    #[api_status(
        http = 404,
        biz = 330405,
        code = "ATTESTED_WORKER_UPSTREAM_MODEL_NOT_FOUND",
        message = "Upstream model was not found"
    )]
    UpstreamModelNotFound,
    #[api_status(
        http = 429,
        biz = 330406,
        code = "ATTESTED_WORKER_UPSTREAM_CONCURRENCY_LIMITED",
        message = "Upstream account concurrency limit was exceeded"
    )]
    UpstreamConcurrencyLimited,
    #[api_status(
        http = 503,
        biz = 330453,
        code = "ATTESTED_WORKER_UPSTREAM_WEBSOCKET_CONNECTION_EXPIRED",
        message = "Upstream WebSocket connection reached its lifetime limit; open a new connection"
    )]
    UpstreamWebSocketConnectionExpired,
    #[api_status(
        http = 503,
        biz = 330454,
        code = "ATTESTED_WORKER_UPSTREAM_WEBSOCKET_SERVICE_RESTARTED",
        message = "Upstream WebSocket service restarted; the interrupted request did not complete"
    )]
    UpstreamWebSocketServiceRestarted,
    #[api_status(
        http = 502,
        biz = 330407,
        code = "ATTESTED_WORKER_UPSTREAM_ERROR_IDENTITY_MISSING",
        message = "Upstream error response is missing a structured error identity"
    )]
    UpstreamErrorIdentityMissing,
    #[api_status(
        http = 502,
        biz = 330438,
        code = "ATTESTED_WORKER_UPSTREAM_ERROR_CODE_UNSUPPORTED",
        message = "Upstream returned an unsupported structured error code"
    )]
    UpstreamErrorCodeUnsupported,
    #[api_status(
        http = 503,
        biz = 330451,
        code = "ATTESTED_WORKER_UPSTREAM_SERVER_OVERLOADED",
        message = "Upstream server is temporarily overloaded"
    )]
    UpstreamServerOverloaded,
    #[api_status(
        http = 502,
        biz = 330439,
        code = "ATTESTED_WORKER_UPSTREAM_SERVER_FAILED",
        message = "Upstream server failed to process the request"
    )]
    UpstreamServerFailed,
    #[api_status(
        http = 400,
        biz = 330410,
        code = "ATTESTED_WORKER_UPSTREAM_REQUEST_MALFORMED",
        message = "The upstream could not parse the request"
    )]
    UpstreamRequestMalformed,
    #[api_status(
        http = 400,
        biz = 330413,
        code = "ATTESTED_WORKER_UPSTREAM_REQUIRED_PARAMETER_MISSING",
        message = "The upstream request is missing a required parameter"
    )]
    UpstreamRequiredParameterMissing,
    #[api_status(
        http = 400,
        biz = 330414,
        code = "ATTESTED_WORKER_UPSTREAM_PARAMETER_INVALID",
        message = "The upstream request contains an invalid parameter value"
    )]
    UpstreamParameterInvalid,
    #[api_status(
        http = 400,
        biz = 330415,
        code = "ATTESTED_WORKER_UPSTREAM_PARAMETER_UNSUPPORTED",
        message = "The upstream does not support a request parameter"
    )]
    UpstreamParameterUnsupported,
    #[api_status(
        http = 400,
        biz = 330416,
        code = "ATTESTED_WORKER_UPSTREAM_CONTEXT_LENGTH_EXCEEDED",
        message = "The request exceeds the upstream model context length"
    )]
    UpstreamContextLengthExceeded,
    #[api_status(
        http = 413,
        biz = 330417,
        code = "ATTESTED_WORKER_UPSTREAM_REQUEST_PAYLOAD_TOO_LARGE",
        message = "The request payload exceeds the upstream size limit"
    )]
    UpstreamRequestPayloadTooLarge,
    #[api_status(
        http = 400,
        biz = 330418,
        code = "ATTESTED_WORKER_UPSTREAM_OUTPUT_TOKEN_LIMIT_REACHED",
        message = "The upstream response reached the configured output token limit"
    )]
    UpstreamOutputTokenLimitReached,
    #[api_status(
        http = 400,
        biz = 330419,
        code = "ATTESTED_WORKER_UPSTREAM_TOOL_CONFIGURATION_INVALID",
        message = "The upstream rejected the tool configuration"
    )]
    UpstreamToolConfigurationInvalid,
    #[api_status(
        http = 400,
        biz = 330420,
        code = "ATTESTED_WORKER_UPSTREAM_CONTENT_POLICY_VIOLATION",
        message = "The upstream rejected the request under its content policy"
    )]
    UpstreamContentPolicyViolation,
    #[api_status(
        http = 403,
        biz = 330421,
        code = "ATTESTED_WORKER_UPSTREAM_PERMISSION_DENIED",
        message = "The upstream denied this request (HTTP 403); the response does not establish that the credential is invalid"
    )]
    UpstreamPermissionDenied,
    #[api_status(
        http = 403,
        biz = 330446,
        code = "ATTESTED_WORKER_UPSTREAM_OAUTH_ORGANIZATION_NOT_ALLOWED",
        message = "The upstream organization does not allow OAuth authentication for this account"
    )]
    UpstreamOAuthOrganizationNotAllowed,
    #[api_status(
        http = 403,
        biz = 330447,
        code = "ATTESTED_WORKER_UPSTREAM_API_KEY_AUTHENTICATION_DISABLED",
        message = "The upstream organization has disabled API key authentication"
    )]
    UpstreamApiKeyAuthenticationDisabled,
    #[api_status(
        http = 403,
        biz = 330448,
        code = "ATTESTED_WORKER_UPSTREAM_CLAUDE_SUBSCRIPTION_ACCESS_DISABLED",
        message = "The upstream organization has disabled Claude subscription access"
    )]
    UpstreamClaudeSubscriptionAccessDisabled,
    #[api_status(
        http = 403,
        biz = 330455,
        code = "ATTESTED_WORKER_UPSTREAM_CLAUDE_IDENTITY_VERIFICATION_REQUIRED",
        message = "Claude requires identity verification for this account"
    )]
    UpstreamClaudeIdentityVerificationRequired,
    #[api_status(
        http = 403,
        biz = 330456,
        code = "ATTESTED_WORKER_UPSTREAM_IDENTITY_VERIFICATION_REQUIRED",
        message = "The upstream provider requires identity verification for this account"
    )]
    UpstreamIdentityVerificationRequired,
    #[api_status(
        http = 502,
        biz = 330457,
        code = "ATTESTED_WORKER_UPSTREAM_ERROR_UNCLASSIFIED",
        message = "The upstream returned an unclassified error"
    )]
    UpstreamErrorUnclassified,
    #[api_status(
        http = 403,
        biz = 330449,
        code = "ATTESTED_WORKER_UPSTREAM_MODEL_ACCESS_DENIED",
        message = "The upstream denied access to the requested model"
    )]
    UpstreamModelAccessDenied,
    #[api_status(
        http = 403,
        biz = 330450,
        code = "ATTESTED_WORKER_UPSTREAM_MISALIGNMENT_POLICY_VIOLATION",
        message = "The upstream blocked this request under its misalignment policy"
    )]
    UpstreamMisalignmentPolicyViolation,
    #[api_status(
        http = 404,
        biz = 330422,
        code = "ATTESTED_WORKER_UPSTREAM_ENDPOINT_NOT_FOUND",
        message = "The requested upstream endpoint was not found"
    )]
    UpstreamEndpointNotFound,
    #[api_status(
        http = 405,
        biz = 330423,
        code = "ATTESTED_WORKER_UPSTREAM_METHOD_NOT_ALLOWED",
        message = "The upstream endpoint does not allow this request method"
    )]
    UpstreamMethodNotAllowed,
    #[api_status(
        http = 409,
        biz = 330424,
        code = "ATTESTED_WORKER_UPSTREAM_REQUEST_CONFLICT",
        message = "The upstream request conflicts with the current resource state"
    )]
    UpstreamRequestConflict,
    #[api_status(
        http = 426,
        biz = 330425,
        code = "ATTESTED_WORKER_UPSTREAM_CLIENT_UPGRADE_REQUIRED",
        message = "The upstream requires a newer client protocol"
    )]
    UpstreamClientUpgradeRequired,
    #[api_status(
        http = 400,
        biz = 330426,
        code = "ATTESTED_WORKER_UPSTREAM_WEBSOCKET_UNSUPPORTED",
        message = "The upstream does not support Responses WebSocket transport"
    )]
    UpstreamWebSocketUnsupported,
    #[api_status(
        http = 400,
        biz = 330427,
        code = "ATTESTED_WORKER_UPSTREAM_CONTINUATION_CONTENT_INVALID",
        message = "The upstream rejected encrypted continuation content"
    )]
    UpstreamContinuationContentInvalid,
    #[api_status(
        http = 404,
        biz = 330428,
        code = "ATTESTED_WORKER_UPSTREAM_PREVIOUS_RESPONSE_NOT_FOUND",
        message = "The upstream previous response could not be found"
    )]
    UpstreamPreviousResponseNotFound,
    #[api_status(
        http = 500,
        biz = 330429,
        code = "ATTESTED_WORKER_UPSTREAM_HOST_NOT_ALLOWED",
        message = "The configured upstream host is not allowed by Worker policy"
    )]
    UpstreamHostNotAllowed,
    #[api_status(
        http = 500,
        biz = 330430,
        code = "ATTESTED_WORKER_UPSTREAM_URL_INVALID",
        message = "The configured upstream URL is invalid"
    )]
    UpstreamUrlInvalid,
    #[api_status(
        http = 403,
        biz = 330431,
        code = "ATTESTED_WORKER_UPSTREAM_REGION_UNAVAILABLE",
        message = "The current egress region is not supported by the upstream provider"
    )]
    UpstreamRegionUnavailable,
    #[api_status(
        http = 422,
        biz = 330432,
        code = "ATTESTED_WORKER_UPSTREAM_USAGE_ENDPOINT_UNSUPPORTED",
        message = "The upstream provider does not expose a queryable usage endpoint"
    )]
    UpstreamUsageEndpointUnsupported,
    #[api_status(
        http = 504,
        biz = 330434,
        code = "ATTESTED_WORKER_ROUTE_MONITOR_TIMED_OUT",
        message = "The account route monitor request timed out"
    )]
    RouteMonitorTimedOut,
    #[api_status(
        http = 502,
        biz = 330435,
        code = "ATTESTED_WORKER_ROUTE_MONITOR_CHALLENGE_MISMATCH",
        message = "The upstream response did not contain the expected monitor challenge answer"
    )]
    RouteMonitorChallengeMismatch,
    #[api_status(
        http = 502,
        biz = 330452,
        code = "ATTESTED_WORKER_ROUTE_MONITOR_RESPONSE_TEXT_MISSING",
        message = "The upstream response did not contain assistant text"
    )]
    RouteMonitorResponseTextMissing,
    #[api_status(
        http = 402,
        biz = 330436,
        code = "ATTESTED_WORKER_UPSTREAM_PAYMENT_REQUIRED",
        message = "The upstream account requires a billing payment"
    )]
    UpstreamPaymentRequired,
    #[api_status(
        http = 402,
        biz = 330437,
        code = "ATTESTED_WORKER_UPSTREAM_WORKSPACE_DEACTIVATED",
        message = "The upstream workspace has been deactivated"
    )]
    UpstreamWorkspaceDeactivated,
    #[api_status(
        http = 403,
        biz = 330458,
        code = "ATTESTED_WORKER_UPSTREAM_TOS_VIOLATION",
        message = "The upstream account has been suspended for violating Terms of Service"
    )]
    UpstreamTosViolation,
    #[api_status(
        http = 503,
        biz = 330411,
        code = "ATTESTED_WORKER_PROXY_UNAVAILABLE",
        message = "Configured account proxy is unavailable"
    )]
    ProxyUnavailable,
    #[api_status(delegate)]
    Transport(TransportErrorCode),
    #[api_status(delegate)]
    Runtime(AttestedWorkerRuntimeStatus),
    #[api_status(delegate)]
    Compatibility(primerouter_compat_runtime::RuntimeStatus),
}

impl AttestedWorkerApiStatus {
    pub fn error_code(self) -> &'static str {
        ApiStatus::error_code(self)
    }

    pub fn biz_code(self) -> i32 {
        ApiStatus::biz_code(self)
    }

    pub fn http_code(self) -> u16 {
        ApiStatus::http_code(self)
    }

    pub fn message(self) -> &'static str {
        ApiStatus::message(self)
    }

    /// Total, panic-free gRPC status kind mapping for every `AttestedWorkerApiStatus` variant.
    pub(crate) fn grpc_kind(self) -> AttestedWorkerErrorKind {
        match self {
            Self::UpstreamAuthFailed
            | Self::UpstreamCredentialInvalid
            | Self::UpstreamCredentialExpired
            | Self::UpstreamCredentialRevoked
            | Self::UpstreamCredentialInvalidated => AttestedWorkerErrorKind::Unauthenticated,
            Self::UpstreamAccessTokenRefreshRequired
            | Self::UpstreamClaudeIdentityVerificationRequired
            | Self::UpstreamIdentityVerificationRequired
            | Self::UpstreamModelUnsupported
            | Self::UpstreamModelCreditsRequired
            | Self::ClaudeFingerprintUnsupported
            | Self::UpstreamUsageEndpointUnsupported
            | Self::RuntimeConfigRevisionMismatch
            | Self::AttestedWorkerGenerationMismatch
            | Self::CredentialBindingConflict
            | Self::StaleCredentialProvision
            | Self::RuntimeConfigRevisionConflict
            | Self::StaleCredentialTokenProvision
            | Self::CredentialRefreshRequired => AttestedWorkerErrorKind::FailedPrecondition,
            Self::UpstreamQuotaExceeded
            | Self::UpstreamRateLimited
            | Self::UpstreamConcurrencyLimited => AttestedWorkerErrorKind::ResourceExhausted,
            Self::CredentialUnavailable
            | Self::UpstreamModelNotFound
            | Self::UpstreamEndpointNotFound
            | Self::UpstreamPreviousResponseNotFound => AttestedWorkerErrorKind::NotFound,
            Self::UpstreamErrorIdentityMissing
            | Self::UpstreamErrorCodeUnsupported
            | Self::UpstreamErrorUnclassified
            | Self::UpstreamServerOverloaded
            | Self::UpstreamServerFailed
            | Self::UpstreamWebSocketConnectionExpired
            | Self::UpstreamWebSocketServiceRestarted
            | Self::Transport(_)
            | Self::UpstreamRegionUnavailable
            | Self::UpstreamPaymentRequired
            | Self::UpstreamWorkspaceDeactivated
            | Self::UpstreamTosViolation
            | Self::ProxyUnavailable
            | Self::RouteMonitorTimedOut
            | Self::RouteMonitorChallengeMismatch
            | Self::RouteMonitorResponseTextMissing => AttestedWorkerErrorKind::Unavailable,
            Self::UpstreamHostNotAllowed
            | Self::UpstreamUrlInvalid
            | Self::Compatibility(_) => AttestedWorkerErrorKind::Internal,
            Self::AttestedWorkerIdMismatch
            | Self::MissingEnvelopeUserId
            | Self::MissingRemoveCredentialFields
            | Self::MissingMaintenanceFields
            | Self::InvalidCredentialFence
            | Self::MissingSelectedCredential
            | Self::UnsupportedLlmProvider
            | Self::UpstreamRequestMalformed
            | Self::UpstreamRequiredParameterMissing
            | Self::UpstreamParameterInvalid
            | Self::UpstreamParameterUnsupported
            | Self::UpstreamContextLengthExceeded
            | Self::UpstreamRequestPayloadTooLarge
            | Self::UpstreamOutputTokenLimitReached
            | Self::UpstreamToolConfigurationInvalid
            | Self::UpstreamContentPolicyViolation
            | Self::UpstreamPermissionDenied
            | Self::UpstreamOAuthOrganizationNotAllowed
            | Self::UpstreamApiKeyAuthenticationDisabled
            | Self::UpstreamClaudeSubscriptionAccessDisabled
            | Self::UpstreamModelAccessDenied
            | Self::UpstreamMisalignmentPolicyViolation
            | Self::UpstreamMethodNotAllowed
            | Self::UpstreamRequestConflict
            | Self::UpstreamClientUpgradeRequired
            | Self::UpstreamWebSocketUnsupported
            | Self::UpstreamContinuationContentInvalid => AttestedWorkerErrorKind::InvalidArgument,
            Self::Runtime(status) => status.kind(),
        }
    }
}

#[derive(Debug)]
pub enum AttestedWorkerError {
    AttestedWorkerIdMismatch {
        operation: &'static str,
    },
    ClaudeFingerprintUnsupported {
        client_version: String,
        reason: String,
    },
    MissingEnvelopeUserId {
        envelope: &'static str,
    },
    InvalidCredentialFence {
        field: &'static str,
    },
    AttestedWorkerGenerationMismatch {
        expected_generation: u64,
        actual_generation: u64,
    },
    CredentialBindingConflict {
        binding_id: String,
    },
    StaleCredentialProvision {
        credential_registration_id: String,
        incoming_revision: u64,
        current_revision: u64,
    },
    RuntimeConfigRevisionConflict {
        credential_registration_id: String,
        runtime_config_revision: u64,
    },
    StaleCredentialTokenProvision {
        credential_registration_id: String,
        incoming_token_revision: u64,
        current_token_revision: u64,
    },
    MissingSelectedPartnerCredential {
        llm_provider_code: String,
        model: String,
        realtime: bool,
    },
    SelectedPartnerCredentialUnavailable {
        llm_provider_code: String,
        model: String,
        partner_llm_account_key: String,
        realtime: bool,
    },
    SelectedPartnerRuntimeConfigRevisionMismatch {
        llm_provider_code: String,
        model: String,
        partner_llm_account_key: String,
        expected_revision: u64,
        actual_revision: u64,
        realtime: bool,
    },
    CredentialRefreshRequired {
        partner_llm_account_key: String,
        expires_at_unix: u64,
    },
    UnsupportedLlmProvider {
        llm_provider_code: String,
        realtime: bool,
    },
    UpstreamHttp {
        provider: String,
        status: u16,
        failure: AttestedWorkerApiStatus,
        reason: String,
        details: Option<Box<AttestedWorkerUpstreamErrorDetails>>,
    },
    UpstreamEvent {
        upstream_status_code: Option<u16>,
        provider: String,
        failure: AttestedWorkerApiStatus,
        reason: String,
        details: Option<Box<AttestedWorkerUpstreamErrorDetails>>,
    },
    UpstreamTransport {
        provider: String,
        reason: String,
        source: Box<ErrorCause>,
        transport_code: TransportErrorCode,
    },
    UpstreamResponseFailure {
        status: AttestedWorkerRuntimeStatus,
        provider: String,
        reason: ErrorCause,
    },
    ProxyUnavailable {
        proxy: String,
        reason: ErrorCause,
    },
    RemoteRejected {
        provider: String,
        reason: String,
        source: Option<Box<ErrorCause>>,
        identity: Box<RemoteErrorIdentity>,
        upstream_status_code: Option<u16>,
        details: Option<Box<AttestedWorkerUpstreamErrorDetails>>,
        failure_record: Option<Box<FailureRecord>>,
    },
    MissingRemovePartnerCredentialFields,
    MissingPartnerLlmAccountMaintenanceFields,
    Runtime {
        status: AttestedWorkerApiStatus,
        operation: &'static str,
        reason: String,
        source: Option<Box<ErrorCause>>,
        fingerprint_diagnostic: Option<Box<fingerprint_diagnostic::FingerprintDiagnostic>>,
    },
    ObservedTransport {
        source: Box<AttestedWorkerError>,
        transport: Box<UsageReceiptTransport>,
    },
}

#[derive(Debug)]
pub struct AttestedWorkerUpstreamErrorDetails {
    code: Option<String>,
    body: Option<String>,
    retry_at_unix_millis: Option<u64>,
    decision: Option<UpstreamFailureDecision>,
    quota_windows: Vec<QuotaWindowSnapshot>,
}

impl AttestedWorkerUpstreamErrorDetails {
    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    pub fn body(&self) -> Option<&str> {
        self.body.as_deref()
    }

    pub fn retry_at_unix_millis(&self) -> Option<u64> {
        self.retry_at_unix_millis
    }

    pub(crate) fn decision(&self) -> Option<&UpstreamFailureDecision> {
        self.decision.as_ref()
    }

    pub(crate) fn quota_windows(&self) -> &[QuotaWindowSnapshot] {
        &self.quota_windows
    }
}

impl AttestedWorkerError {
    pub(crate) fn status(&self) -> AttestedWorkerApiStatus {
        match self {
            Self::AttestedWorkerIdMismatch { .. } => {
                AttestedWorkerApiStatus::AttestedWorkerIdMismatch
            }
            Self::ClaudeFingerprintUnsupported { .. } => {
                AttestedWorkerApiStatus::ClaudeFingerprintUnsupported
            }
            Self::MissingEnvelopeUserId { .. } => AttestedWorkerApiStatus::MissingEnvelopeUserId,
            Self::MissingRemovePartnerCredentialFields => {
                AttestedWorkerApiStatus::MissingRemoveCredentialFields
            }
            Self::MissingPartnerLlmAccountMaintenanceFields => {
                AttestedWorkerApiStatus::MissingMaintenanceFields
            }
            Self::InvalidCredentialFence { .. } => AttestedWorkerApiStatus::InvalidCredentialFence,
            Self::AttestedWorkerGenerationMismatch { .. } => {
                AttestedWorkerApiStatus::AttestedWorkerGenerationMismatch
            }
            Self::CredentialBindingConflict { .. } => {
                AttestedWorkerApiStatus::CredentialBindingConflict
            }
            Self::StaleCredentialProvision { .. } => {
                AttestedWorkerApiStatus::StaleCredentialProvision
            }
            Self::RuntimeConfigRevisionConflict { .. } => {
                AttestedWorkerApiStatus::RuntimeConfigRevisionConflict
            }
            Self::StaleCredentialTokenProvision { .. } => {
                AttestedWorkerApiStatus::StaleCredentialTokenProvision
            }
            Self::MissingSelectedPartnerCredential { .. } => {
                AttestedWorkerApiStatus::MissingSelectedCredential
            }
            Self::SelectedPartnerCredentialUnavailable { .. } => {
                AttestedWorkerApiStatus::CredentialUnavailable
            }
            Self::SelectedPartnerRuntimeConfigRevisionMismatch { .. } => {
                AttestedWorkerApiStatus::RuntimeConfigRevisionMismatch
            }
            Self::CredentialRefreshRequired { .. } => {
                AttestedWorkerApiStatus::CredentialRefreshRequired
            }
            Self::UnsupportedLlmProvider { .. } => AttestedWorkerApiStatus::UnsupportedLlmProvider,
            Self::UpstreamHttp { failure, .. } => *failure,
            Self::UpstreamEvent { failure, .. } => *failure,
            Self::UpstreamTransport { transport_code, .. } => {
                AttestedWorkerApiStatus::Transport(*transport_code)
            }
            Self::UpstreamResponseFailure { status, .. } => {
                AttestedWorkerApiStatus::Runtime(*status)
            }
            Self::ProxyUnavailable { .. } => AttestedWorkerApiStatus::ProxyUnavailable,
            Self::RemoteRejected { .. } => AttestedWorkerApiStatus::Runtime(
                AttestedWorkerRuntimeStatus::PartnerCoordinatorRemoteErrorIdentityMissing,
            ),
            Self::Runtime { status, .. } => *status,
            Self::ObservedTransport { source, .. } => source.status(),
        }
    }

    #[track_caller]
    pub fn runtime(
        status: AttestedWorkerRuntimeStatus,
        operation: &'static str,
        error: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self::runtime_cause(status, operation, ErrorCause::source(error))
    }

    #[track_caller]
    pub fn runtime_message(
        status: AttestedWorkerRuntimeStatus,
        operation: &'static str,
        message: impl Into<String>,
    ) -> Self {
        Self::runtime_cause(status, operation, ErrorCause::message(message))
    }

    #[track_caller]
    pub fn runtime_cause(
        status: AttestedWorkerRuntimeStatus,
        operation: &'static str,
        cause: ErrorCause,
    ) -> Self {
        let origin = std::panic::Location::caller();
        let fingerprint_diagnostic =
            (status == AttestedWorkerRuntimeStatus::FingerprintBundleJsonInvalid).then(|| {
                Box::new(fingerprint_diagnostic::FingerprintDiagnostic::new(
                    operation,
                    origin,
                    &cause.to_string(),
                ))
            });
        Self::Runtime {
            status: AttestedWorkerApiStatus::Runtime(status),
            operation,
            reason: cause.to_string(),
            source: Some(Box::new(cause)),
            fingerprint_diagnostic,
        }
    }

    #[track_caller]
    pub(crate) fn compatibility(
        operation: &'static str,
        error: primerouter_compat_runtime::RuntimeError,
    ) -> Self {
        let origin = std::panic::Location::caller();
        let status = AttestedWorkerApiStatus::Compatibility(error.status());
        let cause = ErrorCause::typed(error);
        Self::Runtime {
            status,
            operation,
            reason: cause.to_string(),
            fingerprint_diagnostic: Some(Box::new(
                fingerprint_diagnostic::FingerprintDiagnostic::new(
                    operation,
                    origin,
                    &cause.to_string(),
                ),
            )),
            source: Some(Box::new(cause)),
        }
    }

    pub(crate) fn claude_fingerprint_unsupported(
        client_version: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self::ClaudeFingerprintUnsupported {
            client_version: client_version.into(),
            reason: reason.into(),
        }
    }

    pub(crate) fn from_classified_http(
        provider: impl Into<String>,
        reason: impl Into<String>,
        classified: ClassifiedFailure,
    ) -> Self {
        let status = classified.upstream_status_code.unwrap_or(0);
        let failure = classified.api_status;
        Self::UpstreamHttp {
            provider: provider.into(),
            status,
            failure,
            reason: reason.into(),
            details: Some(Box::new(AttestedWorkerUpstreamErrorDetails {
                code: classified.upstream_error_code,
                body: classified.audit_upstream_body,
                retry_at_unix_millis: classified.retry_at_unix_millis,
                decision: Some(classified.decision),
                quota_windows: classified.quota_windows,
            })),
        }
    }

    pub(crate) fn from_classified_event(
        provider: impl Into<String>,
        reason: impl Into<String>,
        classified: ClassifiedFailure,
    ) -> Self {
        let failure = classified.api_status;
        Self::UpstreamEvent {
            upstream_status_code: classified.upstream_status_code,
            provider: provider.into(),
            failure,
            reason: reason.into(),
            details: Some(Box::new(AttestedWorkerUpstreamErrorDetails {
                code: classified.upstream_error_code,
                body: classified.audit_upstream_body,
                retry_at_unix_millis: classified.retry_at_unix_millis,
                decision: Some(classified.decision),
                quota_windows: classified.quota_windows,
            })),
        }
    }

    pub(crate) fn from_decision_http(
        provider: impl Into<String>,
        failure: AttestedWorkerApiStatus,
        reason: impl Into<String>,
        decision: UpstreamFailureDecision,
        quota_windows: Vec<QuotaWindowSnapshot>,
    ) -> Self {
        let status = decision.upstream_status_code;
        let code = (!decision.upstream_error_code.is_empty())
            .then(|| decision.upstream_error_code.clone());
        let body = (!decision.audit_upstream_body.is_empty())
            .then(|| decision.audit_upstream_body.clone());
        let retry_at = (decision.retry_at_unix_millis > 0).then_some(decision.retry_at_unix_millis);
        if status > 0 {
            Self::UpstreamHttp {
                provider: provider.into(),
                status,
                failure,
                reason: reason.into(),
                details: Some(Box::new(AttestedWorkerUpstreamErrorDetails {
                    code,
                    body,
                    retry_at_unix_millis: retry_at,
                    decision: Some(decision),
                    quota_windows,
                })),
            }
        } else {
            Self::UpstreamEvent {
                upstream_status_code: None,
                provider: provider.into(),
                failure,
                reason: reason.into(),
                details: Some(Box::new(AttestedWorkerUpstreamErrorDetails {
                    code,
                    body,
                    retry_at_unix_millis: retry_at,
                    decision: Some(decision),
                    quota_windows,
                })),
            }
        }
    }

    pub(crate) fn from_decision(
        provider: impl Into<String>,
        reason: impl Into<String>,
        decision: UpstreamFailureDecision,
        quota_windows: Vec<QuotaWindowSnapshot>,
    ) -> Self {
        Self::from_decision_http(
            provider,
            AttestedWorkerApiStatus::UpstreamServerFailed,
            reason,
            decision,
            quota_windows,
        )
    }

    pub(crate) fn upstream_transport(provider: impl Into<String>, error: TransportError) -> Self {
        Self::upstream_transport_failure(provider, error.code(), error)
    }

    pub(crate) fn upstream_transport_failure(
        provider: impl Into<String>,
        transport_code: TransportErrorCode,
        error: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        // Route exhaustion is authoritative. A previous supplier 429 cannot replace the routing conclusion.
        if let Some(identity) = routing_identity_in_sources(&error) {
            let mut result = Self::partner_route_rejected(provider, identity);
            if let Self::RemoteRejected { source, .. } = &mut result {
                *source = Some(Box::new(ErrorCause::source(error)));
            }
            return result;
        }
        Self::UpstreamTransport {
            provider: provider.into(),
            reason: error.to_string(),
            transport_code,
            source: Box::new(ErrorCause::source(error)),
        }
    }

    pub(crate) fn error_code(&self) -> &str {
        if let Some(decision) = self.failure_decision()
            && !decision.canonical_error_code.is_empty()
        {
            return decision.canonical_error_code.as_str();
        }
        match self {
            Self::UpstreamTransport { transport_code, .. } => transport_code.as_str(),
            Self::RemoteRejected { identity, .. } => identity.error_code(),
            Self::ObservedTransport { source, .. } => source.error_code(),
            _ => self.status().error_code(),
        }
    }

    pub(crate) fn biz_code(&self) -> i32 {
        if let Some(decision) = self.failure_decision()
            && decision.canonical_biz_code != 0
        {
            return decision.canonical_biz_code;
        }
        match self {
            Self::UpstreamTransport { transport_code, .. } => transport_code.biz_code(),
            Self::RemoteRejected { identity, .. } => identity.biz_code(),
            Self::ObservedTransport { source, .. } => source.biz_code(),
            _ => self.status().biz_code(),
        }
    }

    pub(crate) fn http_code(&self) -> u16 {
        if let Some(decision) = self.failure_decision()
            && decision.canonical_http_code != 0
        {
            return decision.canonical_http_code;
        }
        match self {
            Self::RemoteRejected { identity, .. } => identity.http_code(),
            Self::ObservedTransport { source, .. } => source.http_code(),
            _ => self.status().http_code(),
        }
    }

    pub(crate) fn safe_message(&self) -> &str {
        if let Some(decision) = self.failure_decision()
            && !decision.safe_message.is_empty()
        {
            return decision.safe_message.as_str();
        }
        match self {
            Self::RemoteRejected { identity, .. } => identity.message(),
            Self::ObservedTransport { source, .. } => source.safe_message(),
            _ => self.status().message(),
        }
    }

    pub(crate) fn upstream_event_with_details(
        provider: impl Into<String>,
        failure: AttestedWorkerApiStatus,
        reason: impl Into<String>,
        upstream_code: Option<String>,
        upstream_body: Option<String>,
        retry_at_unix_millis: Option<u64>,
    ) -> Self {
        let details = (upstream_code.is_some()
            || upstream_body.is_some()
            || retry_at_unix_millis.is_some())
        .then(|| {
            Box::new(AttestedWorkerUpstreamErrorDetails {
                code: upstream_code,
                body: upstream_body,
                retry_at_unix_millis,
                decision: None,
                quota_windows: Vec::new(),
            })
        });
        Self::UpstreamEvent {
            upstream_status_code: None,
            provider: provider.into(),
            failure,
            reason: reason.into(),
            details,
        }
    }

    pub(crate) fn with_upstream_event_status(mut self, status: Option<u16>) -> Self {
        if let Self::UpstreamEvent {
            upstream_status_code,
            ..
        } = &mut self
        {
            *upstream_status_code = status;
        }
        self
    }

    pub(crate) fn upstream_response_failure(
        status: AttestedWorkerRuntimeStatus,
        provider: impl Into<String>,
        reason: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self::upstream_response_failure_cause(status, provider, ErrorCause::source(reason))
    }
    pub(crate) fn upstream_response_failure_message(
        status: AttestedWorkerRuntimeStatus,
        provider: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self::upstream_response_failure_cause(status, provider, ErrorCause::message(reason))
    }
    pub(crate) fn upstream_response_failure_cause(
        status: AttestedWorkerRuntimeStatus,
        provider: impl Into<String>,
        reason: ErrorCause,
    ) -> Self {
        Self::UpstreamResponseFailure {
            status,
            provider: provider.into(),
            reason,
        }
    }

    pub(crate) fn proxy_unavailable(
        proxy: impl Into<String>,
        reason: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self::proxy_unavailable_cause(proxy, ErrorCause::source(reason))
    }
    pub(crate) fn proxy_unavailable_message(
        proxy: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self::proxy_unavailable_cause(proxy, ErrorCause::message(reason))
    }
    pub(crate) fn proxy_unavailable_cause(proxy: impl Into<String>, reason: ErrorCause) -> Self {
        Self::ProxyUnavailable {
            proxy: proxy.into(),
            reason,
        }
    }

    pub(crate) fn partner_route_rejected(
        provider: impl Into<String>,
        identity: RemoteErrorIdentity,
    ) -> Self {
        Self::partner_route_rejected_with_details(provider, identity, None, None, None, None)
    }

    pub(crate) fn partner_route_rejected_with_source(
        provider: impl Into<String>,
        identity: RemoteErrorIdentity,
        error: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        let mut result = Self::partner_route_rejected(provider, identity);
        if let Self::RemoteRejected { source, .. } = &mut result {
            *source = Some(Box::new(ErrorCause::source(error)));
        }
        result
    }

    pub(crate) fn partner_route_failure(
        provider: impl Into<String>,
        failure: FailureRecord,
    ) -> Self {
        let mut error = Self::partner_route_rejected(provider, failure.identity.clone());
        if let Self::RemoteRejected { failure_record, .. } = &mut error {
            *failure_record = Some(Box::new(failure));
        }
        error
    }

    pub(crate) fn partner_route_rejected_with_details(
        provider: impl Into<String>,
        identity: RemoteErrorIdentity,
        upstream_status_code: Option<u16>,
        upstream_code: Option<String>,
        upstream_body: Option<String>,
        retry_at_unix_millis: Option<u64>,
    ) -> Self {
        let reason = identity.message().to_string();
        let details = (upstream_code.is_some()
            || upstream_body.is_some()
            || retry_at_unix_millis.is_some())
        .then(|| {
            Box::new(AttestedWorkerUpstreamErrorDetails {
                code: upstream_code,
                body: upstream_body,
                retry_at_unix_millis,
                decision: None,
                quota_windows: Vec::new(),
            })
        });
        Self::RemoteRejected {
            provider: provider.into(),
            reason,
            source: None,
            failure_record: None,
            identity: Box::new(identity),
            upstream_status_code,
            details,
        }
    }

    pub(crate) fn with_observed_transport(self, transport: UsageReceiptTransport) -> Self {
        match self {
            Self::ObservedTransport { source, .. } => Self::ObservedTransport {
                source,
                transport: Box::new(transport),
            },
            source => Self::ObservedTransport {
                source: Box::new(source),
                transport: Box::new(transport),
            },
        }
    }

    pub(crate) fn with_upstream_failure(self, failure: AttestedWorkerApiStatus) -> Self {
        fn rewrite_decision(
            details: &mut Option<Box<AttestedWorkerUpstreamErrorDetails>>,
            failure: AttestedWorkerApiStatus,
        ) {
            if let Some(details) = details.as_deref_mut()
                && let Some(decision) = details.decision.as_mut()
            {
                let policy = classify_api_status(failure);
                decision.disposition = policy.disposition;
                decision.account_effect = policy.account_effect;
                decision.canonical_error_code = failure.error_code().to_string();
                decision.canonical_biz_code = failure.biz_code();
                decision.canonical_http_code = failure.http_code();
                decision.safe_message = failure.message().to_string();
                decision.affects_account_health = policy.affects_account_health;
                decision.record_account_error_event = policy.record_account_error_event;
                decision.transient_rate_limit = false;
                decision.limit_targets.clear();
                decision.retry_at_unix_millis = 0;
            }
        }

        match self {
            Self::UpstreamHttp {
                provider,
                status,
                reason,
                mut details,
                ..
            } => {
                rewrite_decision(&mut details, failure);
                Self::UpstreamHttp {
                    provider,
                    status,
                    failure,
                    reason,
                    details,
                }
            }
            Self::UpstreamEvent {
                upstream_status_code,
                provider,
                reason,
                mut details,
                ..
            } => {
                rewrite_decision(&mut details, failure);
                Self::UpstreamEvent {
                    upstream_status_code,
                    provider,
                    failure,
                    reason,
                    details,
                }
            }
            Self::ObservedTransport { source, transport } => Self::ObservedTransport {
                source: Box::new(source.with_upstream_failure(failure)),
                transport,
            },
            error => error,
        }
    }

    pub(crate) fn observed_transport(&self) -> Option<&UsageReceiptTransport> {
        match self {
            Self::ObservedTransport { transport, .. } => Some(transport.as_ref()),
            _ => None,
        }
    }

    pub(crate) fn upstream_error_status(&self) -> Option<AttestedWorkerApiStatus> {
        match self {
            Self::UpstreamHttp { failure, .. } | Self::UpstreamEvent { failure, .. } => {
                Some(*failure)
            }
            Self::UpstreamTransport { transport_code, .. } => {
                Some(AttestedWorkerApiStatus::Transport(*transport_code))
            }
            Self::UpstreamResponseFailure { status, .. } => {
                Some(AttestedWorkerApiStatus::Runtime(*status))
            }
            Self::ProxyUnavailable { .. } => Some(AttestedWorkerApiStatus::ProxyUnavailable),
            Self::RemoteRejected { .. } => None,
            Self::ObservedTransport { source, .. } => source.upstream_error_status(),
            _ => None,
        }
    }

    pub(crate) fn upstream_status_code(&self) -> Option<u16> {
        match self {
            Self::UpstreamHttp { status, .. } => Some(*status),
            Self::UpstreamEvent {
                upstream_status_code,
                ..
            } => *upstream_status_code,
            Self::RemoteRejected {
                upstream_status_code,
                ..
            } => *upstream_status_code,
            Self::ObservedTransport { source, .. } => source.upstream_status_code(),
            _ => None,
        }
    }

    pub(crate) fn upstream_code(&self) -> Option<&str> {
        match self {
            Self::UpstreamHttp { details, .. }
            | Self::UpstreamEvent { details, .. }
            | Self::RemoteRejected { details, .. } => details
                .as_deref()
                .and_then(AttestedWorkerUpstreamErrorDetails::code),
            Self::ObservedTransport { source, .. } => source.upstream_code(),
            _ => None,
        }
    }

    pub(crate) fn upstream_body(&self) -> Option<&str> {
        match self {
            Self::UpstreamHttp { details, .. }
            | Self::UpstreamEvent { details, .. }
            | Self::RemoteRejected { details, .. } => details
                .as_deref()
                .and_then(AttestedWorkerUpstreamErrorDetails::body),
            Self::ObservedTransport { source, .. } => source.upstream_body(),
            _ => None,
        }
    }

    pub(crate) fn failure_decision(&self) -> Option<&UpstreamFailureDecision> {
        match self {
            Self::UpstreamHttp { details, .. }
            | Self::UpstreamEvent { details, .. }
            | Self::RemoteRejected { details, .. } => details
                .as_deref()
                .and_then(AttestedWorkerUpstreamErrorDetails::decision),
            Self::ObservedTransport { source, .. } => source.failure_decision(),
            _ => None,
        }
    }

    pub(crate) fn quota_windows(&self) -> &[QuotaWindowSnapshot] {
        match self {
            Self::UpstreamHttp { details, .. }
            | Self::UpstreamEvent { details, .. }
            | Self::RemoteRejected { details, .. } => details
                .as_deref()
                .map(AttestedWorkerUpstreamErrorDetails::quota_windows)
                .unwrap_or(&[]),
            Self::ObservedTransport { source, .. } => source.quota_windows(),
            _ => &[],
        }
    }

    pub(crate) fn retry_at_unix_millis(&self) -> Option<u64> {
        match self {
            Self::UpstreamHttp { details, .. }
            | Self::UpstreamEvent { details, .. }
            | Self::RemoteRejected { details, .. } => details
                .as_deref()
                .and_then(AttestedWorkerUpstreamErrorDetails::retry_at_unix_millis),
            Self::ObservedTransport { source, .. } => source.retry_at_unix_millis(),
            _ => None,
        }
    }

    pub(crate) fn kind(&self) -> AttestedWorkerErrorKind {
        match self {
            Self::AttestedWorkerIdMismatch { .. }
            | Self::ClaudeFingerprintUnsupported { .. }
            | Self::MissingEnvelopeUserId { .. }
            | Self::MissingSelectedPartnerCredential { .. }
            | Self::MissingRemovePartnerCredentialFields
            | Self::MissingPartnerLlmAccountMaintenanceFields
            | Self::InvalidCredentialFence { .. }
            | Self::UnsupportedLlmProvider { .. } => AttestedWorkerErrorKind::InvalidArgument,
            Self::SelectedPartnerCredentialUnavailable { .. } => AttestedWorkerErrorKind::NotFound,
            Self::SelectedPartnerRuntimeConfigRevisionMismatch { .. }
            | Self::CredentialRefreshRequired { .. }
            | Self::AttestedWorkerGenerationMismatch { .. }
            | Self::CredentialBindingConflict { .. }
            | Self::StaleCredentialProvision { .. }
            | Self::RuntimeConfigRevisionConflict { .. }
            | Self::StaleCredentialTokenProvision { .. } => {
                AttestedWorkerErrorKind::FailedPrecondition
            }
            Self::UpstreamHttp { failure, .. } => failure.grpc_kind(),
            Self::UpstreamEvent { failure, .. } => failure.grpc_kind(),
            Self::UpstreamTransport { .. } => AttestedWorkerErrorKind::Unavailable,
            Self::UpstreamResponseFailure { status, .. } => status.kind(),
            Self::ProxyUnavailable { .. } => AttestedWorkerErrorKind::Unavailable,
            Self::RemoteRejected { .. } => AttestedWorkerErrorKind::Unavailable,
            Self::Runtime { status, .. } => status.grpc_kind(),
            Self::ObservedTransport { source, .. } => source.kind(),
        }
    }
}

impl fmt::Display for AttestedWorkerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AttestedWorkerIdMismatch { operation } => {
                write!(
                    formatter,
                    "{operation} attested_worker_id does not match this worker"
                )
            }
            Self::ClaudeFingerprintUnsupported {
                client_version,
                reason,
            } => write!(
                formatter,
                "Claude request fingerprint {client_version} is unsupported: {reason}"
            ),
            Self::MissingEnvelopeUserId { envelope } => {
                write!(formatter, "{envelope} is missing user_id")
            }
            Self::InvalidCredentialFence { field } => {
                write!(formatter, "credential fence field {field} is required")
            }
            Self::AttestedWorkerGenerationMismatch {
                expected_generation,
                actual_generation,
            } => write!(
                formatter,
                "credential targets Attested Worker generation {actual_generation}, but this runtime is generation {expected_generation}"
            ),
            Self::CredentialBindingConflict { binding_id } => write!(
                formatter,
                "credential binding {binding_id} conflicts with an existing runtime copy"
            ),
            Self::StaleCredentialProvision {
                credential_registration_id,
                incoming_revision,
                current_revision,
            } => write!(
                formatter,
                "credential registration {credential_registration_id} runtime config provision revision {incoming_revision} is older than runtime revision {current_revision}"
            ),
            Self::RuntimeConfigRevisionConflict {
                credential_registration_id,
                runtime_config_revision,
            } => write!(
                formatter,
                "credential registration {credential_registration_id} changed runtime config payload without incrementing revision {runtime_config_revision}"
            ),
            Self::StaleCredentialTokenProvision {
                credential_registration_id,
                incoming_token_revision,
                current_token_revision,
            } => write!(
                formatter,
                "credential registration {credential_registration_id} token revision {incoming_token_revision} is older than loaded token revision {current_token_revision}"
            ),
            Self::MissingSelectedPartnerCredential {
                llm_provider_code,
                model,
                realtime,
            } => {
                if *realtime {
                    write!(
                        formatter,
                        "relay did not provide a selected realtime partner LLM account for LLM provider code {llm_provider_code} and model {model}"
                    )
                } else {
                    write!(
                        formatter,
                        "relay did not provide a selected partner LLM account for LLM provider code {llm_provider_code} and model {model}"
                    )
                }
            }
            Self::SelectedPartnerCredentialUnavailable {
                llm_provider_code,
                model,
                partner_llm_account_key,
                realtime,
            } => {
                if *realtime {
                    write!(
                        formatter,
                        "selected realtime partner LLM account is not available for LLM provider code {llm_provider_code} model {model} account {partner_llm_account_key}"
                    )
                } else {
                    write!(
                        formatter,
                        "selected partner LLM account is not available for LLM provider code {llm_provider_code} model {model} account {partner_llm_account_key}"
                    )
                }
            }
            Self::SelectedPartnerRuntimeConfigRevisionMismatch {
                llm_provider_code,
                model,
                partner_llm_account_key,
                expected_revision,
                actual_revision,
                realtime,
            } => {
                if *realtime {
                    write!(
                        formatter,
                        "selected realtime partner LLM account revision mismatch for LLM provider code {llm_provider_code} model {model} account {partner_llm_account_key}: relay selected revision {expected_revision}, worker has revision {actual_revision}"
                    )
                } else {
                    write!(
                        formatter,
                        "selected partner LLM account revision mismatch for LLM provider code {llm_provider_code} model {model} account {partner_llm_account_key}: relay selected revision {expected_revision}, worker has revision {actual_revision}"
                    )
                }
            }
            Self::CredentialRefreshRequired {
                partner_llm_account_key,
                expires_at_unix,
            } => write!(
                formatter,
                "partner LLM account {partner_llm_account_key} access token expires at {expires_at_unix} and must be refreshed"
            ),
            Self::UnsupportedLlmProvider {
                llm_provider_code,
                realtime,
            } => {
                if *realtime {
                    write!(
                        formatter,
                        "realtime currently supports OpenAI only, got LLM provider code {llm_provider_code}"
                    )
                } else {
                    write!(
                        formatter,
                        "unsupported upstream LLM provider code {llm_provider_code}"
                    )
                }
            }
            Self::UpstreamHttp {
                provider,
                status,
                reason,
                ..
            } => {
                write!(
                    formatter,
                    "upstream {provider} request failed with status {status}: {reason}"
                )
            }
            Self::UpstreamEvent {
                provider, reason, ..
            } => {
                write!(formatter, "upstream {provider} event failed: {reason}")
            }
            Self::UpstreamTransport {
                provider, reason, ..
            } => {
                write!(formatter, "upstream {provider} transport failed: {reason}")
            }
            Self::UpstreamResponseFailure {
                provider, reason, ..
            } => {
                write!(formatter, "upstream {provider} protocol error: {reason}")
            }
            Self::ProxyUnavailable { proxy, reason } => {
                write!(formatter, "account proxy {proxy} is unavailable: {reason}")
            }
            Self::RemoteRejected {
                provider, reason, ..
            } => {
                write!(
                    formatter,
                    "partner route for {provider} is unavailable: {reason}"
                )
            }
            Self::MissingRemovePartnerCredentialFields => {
                write!(
                    formatter,
                    "credential_registration_id, binding_id, runtime_config_revision and attested_worker_generation are required"
                )
            }
            Self::MissingPartnerLlmAccountMaintenanceFields => {
                write!(
                    formatter,
                    "request identity, credential identity and the complete credential fence are required"
                )
            }
            Self::Runtime {
                operation, reason, ..
            } => {
                write!(formatter, "{operation}: {reason}")
            }
            Self::ObservedTransport { source, .. } => source.fmt(formatter),
        }
    }
}

impl std::error::Error for AttestedWorkerError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::ObservedTransport { source, .. } => Some(source.as_ref()),
            Self::Runtime { source, .. } | Self::RemoteRejected { source, .. } => source
                .as_deref()
                .map(|source| source as &(dyn std::error::Error + 'static)),
            Self::UpstreamTransport { source, .. } => Some(source.as_ref()),
            Self::ProxyUnavailable { reason, .. }
            | Self::UpstreamResponseFailure { reason, .. } => Some(reason),
            _ => None,
        }
    }
}

impl ErrorContract for AttestedWorkerError {
    fn identity(&self) -> RemoteErrorIdentity {
        match self {
            Self::RemoteRejected { identity, .. } => (**identity).clone(),
            Self::ObservedTransport { source, .. } => source.identity(),
            _ => self.status().descriptor_value().identity(),
        }
    }
    fn parameters(&self) -> primerouter_error_contract::ErrorParameters {
        self.failure_record().params
    }
    fn failure_record(&self) -> FailureRecord {
        if let Self::RemoteRejected {
            failure_record: Some(record),
            ..
        } = self
        {
            return record.as_ref().clone();
        }
        if let Self::ObservedTransport { source, .. } = self {
            return source.failure_record();
        }
        let mut record = FailureRecord::new(self.identity());
        if let Self::Runtime { operation, .. } = self {
            record.contexts.push(OperationContext::new(*operation));
        }
        if let Some(source) = std::error::Error::source(self) {
            if let Some(cause) = structured_cause(source) {
                if cause.identity == record.identity {
                    record.params.extend(cause.params.clone());
                }
                record.causes.push(cause);
            }
        }
        record
    }
}

fn structured_cause(error: &(dyn std::error::Error + 'static)) -> Option<FailureRecord> {
    let mut current = Some(error);
    for _ in 0..32 {
        let source = current?;
        if let Some(cause) = source
            .downcast_ref::<ErrorCause>()
            .and_then(ErrorCause::record)
        {
            return Some(cause.clone());
        }
        if let Some(cause) = source.downcast_ref::<AttestedWorkerError>() {
            return Some(cause.failure_record());
        }
        if let Some(cause) = source.downcast_ref::<TransportError>() {
            return Some(cause.failure_record());
        }
        if let Some(cause) = source.downcast_ref::<primerouter_trust::TrustError>() {
            return Some(cause.failure_record());
        }
        current = source.source();
    }
    None
}

/// Preserve trusted routing conclusions through HTTP/WebSocket/IO wrappers. Never inspect Display text.
fn routing_identity_in_sources(
    error: &(dyn std::error::Error + 'static),
) -> Option<RemoteErrorIdentity> {
    let mut current = Some(error);
    for _ in 0..32 {
        let source = current?;
        if let Some(identity) = source
            .downcast_ref::<TransportError>()
            .and_then(TransportError::route_unavailable_identity)
        {
            return Some(identity.clone());
        }
        if let Some(route) =
            source.downcast_ref::<primerouter_transport::error::RouteUnavailableIoError>()
        {
            return Some(route.identity.clone());
        }
        if let Some(worker) = source.downcast_ref::<AttestedWorkerError>() {
            if worker.error_code() == "NO_ROUTABLE_PARTNER_LLM_ACCOUNT" {
                return Some(worker.identity());
            }
        }
        if let Some(record) = source
            .downcast_ref::<ErrorCause>()
            .and_then(ErrorCause::record)
        {
            if record.identity.error_code() == "NO_ROUTABLE_PARTNER_LLM_ACCOUNT" {
                return Some(record.identity.clone());
            }
        }
        current = source.source();
    }
    None
}
