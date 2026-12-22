use primerouter_error_contract::{ErrorContract, RemoteErrorIdentity};
// Transport-level errors.

use primerouter_error_contract::RemoteErrorIdentityError;
use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::sync::Arc;

pub type TransportResult<T> = Result<T, TransportError>;

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, primerouter_error_contract::ApiStatus)]
pub enum TransportErrorCode {
    #[api_status(
        http = 503,
        biz = 350001,
        code = "TRANSPORT_OPERATION_TIMED_OUT",
        message = "Operation Timed Out"
    )]
    OperationTimedOut = 350001,
    #[api_status(
        http = 503,
        biz = 350002,
        code = "TRANSPORT_HTTP_REQUEST_INITIAL_READ_FAILED",
        message = "Http Request Initial Read Failed"
    )]
    HttpRequestInitialReadFailed = 350002,
    #[api_status(
        http = 503,
        biz = 350003,
        code = "TRANSPORT_HTTP_REQUEST_BODY_READ_FAILED",
        message = "Http Request Body Read Failed"
    )]
    HttpRequestBodyReadFailed = 350003,
    #[api_status(
        http = 503,
        biz = 350004,
        code = "TRANSPORT_HTTP_REQUEST_HEADERS_TOO_LARGE",
        message = "Http Request Headers Too Large"
    )]
    HttpRequestHeadersTooLarge = 350004,
    #[api_status(
        http = 503,
        biz = 350005,
        code = "TRANSPORT_HTTP_REQUEST_BODY_TOO_LARGE",
        message = "Http Request Body Too Large"
    )]
    HttpRequestBodyTooLarge = 350005,
    #[api_status(
        http = 503,
        biz = 350006,
        code = "TRANSPORT_HTTP_REQUEST_EMPTY",
        message = "Http Request Empty"
    )]
    HttpRequestEmpty = 350006,
    #[api_status(
        http = 503,
        biz = 350007,
        code = "TRANSPORT_HTTP_REQUEST_LINE_MISSING",
        message = "Http Request Line Missing"
    )]
    HttpRequestLineMissing = 350007,
    #[api_status(
        http = 503,
        biz = 350008,
        code = "TRANSPORT_HTTP_REQUEST_METHOD_MISSING",
        message = "Http Request Method Missing"
    )]
    HttpRequestMethodMissing = 350008,
    #[api_status(
        http = 503,
        biz = 350009,
        code = "TRANSPORT_HTTP_REQUEST_PATH_MISSING",
        message = "Http Request Path Missing"
    )]
    HttpRequestPathMissing = 350009,
    #[api_status(
        http = 503,
        biz = 350010,
        code = "TRANSPORT_HTTP_RESPONSE_HEADER_WRITE_FAILED",
        message = "Http Response Header Write Failed"
    )]
    HttpResponseHeaderWriteFailed = 350010,
    #[api_status(
        http = 503,
        biz = 350011,
        code = "TRANSPORT_HTTP_RESPONSE_BODY_WRITE_FAILED",
        message = "Http Response Body Write Failed"
    )]
    HttpResponseBodyWriteFailed = 350011,
    #[api_status(
        http = 503,
        biz = 350012,
        code = "TRANSPORT_HTTP_RESPONSE_FLUSH_FAILED",
        message = "Http Response Flush Failed"
    )]
    HttpResponseFlushFailed = 350012,
    #[api_status(
        http = 503,
        biz = 350013,
        code = "TRANSPORT_SSE_RESPONSE_HEADER_WRITE_FAILED",
        message = "Sse Response Header Write Failed"
    )]
    SseResponseHeaderWriteFailed = 350013,
    #[api_status(
        http = 503,
        biz = 350014,
        code = "TRANSPORT_SSE_RESPONSE_BODY_WRITE_FAILED",
        message = "Sse Response Body Write Failed"
    )]
    SseResponseBodyWriteFailed = 350014,
    #[api_status(
        http = 503,
        biz = 350015,
        code = "TRANSPORT_SSE_RESPONSE_FLUSH_FAILED",
        message = "Sse Response Flush Failed"
    )]
    SseResponseFlushFailed = 350015,
    #[api_status(
        http = 503,
        biz = 350016,
        code = "TRANSPORT_CHUNKED_RESPONSE_START_WRITE_FAILED",
        message = "Chunked Response Start Write Failed"
    )]
    ChunkedResponseStartWriteFailed = 350016,
    #[api_status(
        http = 503,
        biz = 350017,
        code = "TRANSPORT_CHUNKED_RESPONSE_START_FLUSH_FAILED",
        message = "Chunked Response Start Flush Failed"
    )]
    ChunkedResponseStartFlushFailed = 350017,
    #[api_status(
        http = 503,
        biz = 350018,
        code = "TRANSPORT_CHUNKED_RESPONSE_SIZE_WRITE_FAILED",
        message = "Chunked Response Size Write Failed"
    )]
    ChunkedResponseSizeWriteFailed = 350018,
    #[api_status(
        http = 503,
        biz = 350019,
        code = "TRANSPORT_CHUNKED_RESPONSE_BODY_WRITE_FAILED",
        message = "Chunked Response Body Write Failed"
    )]
    ChunkedResponseBodyWriteFailed = 350019,
    #[api_status(
        http = 503,
        biz = 350020,
        code = "TRANSPORT_CHUNKED_RESPONSE_TERMINATOR_WRITE_FAILED",
        message = "Chunked Response Terminator Write Failed"
    )]
    ChunkedResponseTerminatorWriteFailed = 350020,
    #[api_status(
        http = 503,
        biz = 350021,
        code = "TRANSPORT_CHUNKED_RESPONSE_CHUNK_FLUSH_FAILED",
        message = "Chunked Response Chunk Flush Failed"
    )]
    ChunkedResponseChunkFlushFailed = 350021,
    #[api_status(
        http = 503,
        biz = 350022,
        code = "TRANSPORT_CHUNKED_RESPONSE_END_WRITE_FAILED",
        message = "Chunked Response End Write Failed"
    )]
    ChunkedResponseEndWriteFailed = 350022,
    #[api_status(
        http = 503,
        biz = 350023,
        code = "TRANSPORT_CHUNKED_RESPONSE_END_FLUSH_FAILED",
        message = "Chunked Response End Flush Failed"
    )]
    ChunkedResponseEndFlushFailed = 350023,
    #[api_status(
        http = 503,
        biz = 350024,
        code = "TRANSPORT_SSE_REQUEST_HEADER_NAME_INVALID",
        message = "Sse Request Header Name Invalid"
    )]
    SseRequestHeaderNameInvalid = 350024,
    #[api_status(
        http = 503,
        biz = 350025,
        code = "TRANSPORT_SSE_REQUEST_HEADER_VALUE_INVALID",
        message = "Sse Request Header Value Invalid"
    )]
    SseRequestHeaderValueInvalid = 350025,
    #[api_status(
        http = 503,
        biz = 350026,
        code = "TRANSPORT_SSE_CLIENT_BUILD_FAILED",
        message = "Sse Client Build Failed"
    )]
    SseClientBuildFailed = 350026,
    #[api_status(
        http = 503,
        biz = 350027,
        code = "TRANSPORT_SSE_REQUEST_SEND_FAILED",
        message = "Sse Request Send Failed"
    )]
    SseRequestSendFailed = 350027,
    #[api_status(
        http = 503,
        biz = 350028,
        code = "TRANSPORT_SSE_RESPONSE_STATUS_REJECTED",
        message = "Sse Response Status Rejected"
    )]
    SseResponseStatusRejected = 350028,
    #[api_status(
        http = 503,
        biz = 350029,
        code = "TRANSPORT_SSE_RESPONSE_LINE_READ_FAILED",
        message = "Sse Response Line Read Failed"
    )]
    SseResponseLineReadFailed = 350029,
    #[api_status(
        http = 503,
        biz = 350030,
        code = "TRANSPORT_SSE_EVENT_JSON_SERIALIZATION_FAILED",
        message = "Sse Event Json Serialization Failed"
    )]
    SseEventJsonSerializationFailed = 350030,
    #[api_status(
        http = 503,
        biz = 350031,
        code = "TRANSPORT_WEBSOCKET_VERSION_UNSUPPORTED",
        message = "Web Socket Version Unsupported"
    )]
    WebSocketVersionUnsupported = 350031,
    #[api_status(
        http = 503,
        biz = 350032,
        code = "TRANSPORT_WEBSOCKET_KEY_MISSING",
        message = "Web Socket Key Missing"
    )]
    WebSocketKeyMissing = 350032,
    #[api_status(
        http = 503,
        biz = 350033,
        code = "TRANSPORT_WEBSOCKET_UPGRADE_WRITE_FAILED",
        message = "Web Socket Upgrade Write Failed"
    )]
    WebSocketUpgradeWriteFailed = 350033,
    #[api_status(
        http = 503,
        biz = 350034,
        code = "TRANSPORT_WEBSOCKET_UPGRADE_FLUSH_FAILED",
        message = "Web Socket Upgrade Flush Failed"
    )]
    WebSocketUpgradeFlushFailed = 350034,
    #[api_status(
        http = 503,
        biz = 350035,
        code = "TRANSPORT_WEBSOCKET_READ_TIMEOUT_SET_FAILED",
        message = "Web Socket Read Timeout Set Failed"
    )]
    WebSocketReadTimeoutSetFailed = 350035,
    #[api_status(
        http = 503,
        biz = 350036,
        code = "TRANSPORT_WEBSOCKET_READ_TIMEOUT_RESET_FAILED",
        message = "Web Socket Read Timeout Reset Failed"
    )]
    WebSocketReadTimeoutResetFailed = 350036,
    #[api_status(
        http = 503,
        biz = 350037,
        code = "TRANSPORT_WEBSOCKET_FRAME_HEADER_READ_FAILED",
        message = "Web Socket Frame Header Read Failed"
    )]
    WebSocketFrameHeaderReadFailed = 350037,
    #[api_status(
        http = 503,
        biz = 350038,
        code = "TRANSPORT_WEBSOCKET_FRAGMENTED_FRAME_UNSUPPORTED",
        message = "Web Socket Fragmented Frame Unsupported"
    )]
    WebSocketFragmentedFrameUnsupported = 350038,
    #[api_status(
        http = 503,
        biz = 350039,
        code = "TRANSPORT_WEBSOCKET_EXTENDED_LENGTH_READ_FAILED",
        message = "Web Socket Extended Length Read Failed"
    )]
    WebSocketExtendedLengthReadFailed = 350039,
    #[api_status(
        http = 503,
        biz = 350040,
        code = "TRANSPORT_WEBSOCKET_FRAME_TOO_LARGE",
        message = "Web Socket Frame Too Large"
    )]
    WebSocketFrameTooLarge = 350040,
    #[api_status(
        http = 503,
        biz = 350041,
        code = "TRANSPORT_WEBSOCKET_MASK_READ_FAILED",
        message = "Web Socket Mask Read Failed"
    )]
    WebSocketMaskReadFailed = 350041,
    #[api_status(
        http = 503,
        biz = 350042,
        code = "TRANSPORT_WEBSOCKET_CLIENT_FRAME_UNMASKED",
        message = "Web Socket Client Frame Unmasked"
    )]
    WebSocketClientFrameUnmasked = 350042,
    #[api_status(
        http = 503,
        biz = 350043,
        code = "TRANSPORT_WEBSOCKET_PAYLOAD_READ_FAILED",
        message = "Web Socket Payload Read Failed"
    )]
    WebSocketPayloadReadFailed = 350043,
    #[api_status(
        http = 503,
        biz = 350044,
        code = "TRANSPORT_WEBSOCKET_TEXT_UTF8_INVALID",
        message = "Web Socket Text Utf8 Invalid"
    )]
    WebSocketTextUtf8Invalid = 350044,
    #[api_status(
        http = 503,
        biz = 350045,
        code = "TRANSPORT_WEBSOCKET_OPCODE_UNSUPPORTED",
        message = "Web Socket Opcode Unsupported"
    )]
    WebSocketOpcodeUnsupported = 350045,
    #[api_status(
        http = 503,
        biz = 350046,
        code = "TRANSPORT_WEBSOCKET_FRAME_WRITE_FAILED",
        message = "Web Socket Frame Write Failed"
    )]
    WebSocketFrameWriteFailed = 350046,
    #[api_status(
        http = 503,
        biz = 350047,
        code = "TRANSPORT_WEBSOCKET_FRAME_FLUSH_FAILED",
        message = "Web Socket Frame Flush Failed"
    )]
    WebSocketFrameFlushFailed = 350047,
    #[api_status(
        http = 503,
        biz = 350048,
        code = "TRANSPORT_WEBSOCKET_URL_INVALID",
        message = "Web Socket Url Invalid"
    )]
    WebSocketUrlInvalid = 350048,
    #[api_status(
        http = 503,
        biz = 350049,
        code = "TRANSPORT_WEBSOCKET_URL_HOST_MISSING",
        message = "Web Socket Url Host Missing"
    )]
    WebSocketUrlHostMissing = 350049,
    #[api_status(
        http = 503,
        biz = 350050,
        code = "TRANSPORT_WEBSOCKET_URL_PORT_MISSING",
        message = "Web Socket Url Port Missing"
    )]
    WebSocketUrlPortMissing = 350050,
    #[api_status(
        http = 503,
        biz = 350051,
        code = "TRANSPORT_TCP_TARGET_PORT_MISSING",
        message = "Tcp Target Port Missing"
    )]
    TcpTargetPortMissing = 350051,
    #[api_status(
        http = 503,
        biz = 350052,
        code = "TRANSPORT_TCP_TARGET_PORT_INVALID",
        message = "Tcp Target Port Invalid"
    )]
    TcpTargetPortInvalid = 350052,
    #[api_status(
        http = 503,
        biz = 350053,
        code = "TRANSPORT_TCP_CONNECT_FAILED",
        message = "Tcp Connect Failed"
    )]
    TcpConnectFailed = 350053,
    #[api_status(
        http = 503,
        biz = 350054,
        code = "TRANSPORT_TCP_INITIAL_FLUSH_FAILED",
        message = "Tcp Initial Flush Failed"
    )]
    TcpInitialFlushFailed = 350054,
    #[api_status(
        http = 503,
        biz = 350055,
        code = "TRANSPORT_SHARED_PIPE_WRITE_FAILED",
        message = "Shared Pipe Write Failed"
    )]
    SharedPipeWriteFailed = 350055,
    #[api_status(
        http = 503,
        biz = 350059,
        code = "TRANSPORT_REQUEST_AUTHORIZATION_HEADER_INVALID",
        message = "Request Authorization Header Invalid"
    )]
    RequestAuthorizationHeaderInvalid = 350059,
    #[api_status(
        http = 503,
        biz = 350060,
        code = "TRANSPORT_REQUEST_HEADER_VALUE_INVALID",
        message = "Request Header Value Invalid"
    )]
    RequestHeaderValueInvalid = 350060,
    #[api_status(
        http = 503,
        biz = 350061,
        code = "TRANSPORT_REQUEST_JSON_SERIALIZATION_FAILED",
        message = "Request Json Serialization Failed"
    )]
    RequestJsonSerializationFailed = 350061,
    #[api_status(
        http = 503,
        biz = 350062,
        code = "TRANSPORT_RESPONSE_BODY_UTF8_INVALID",
        message = "Response Body Utf8 Invalid"
    )]
    ResponseBodyUtf8Invalid = 350062,
    #[api_status(
        http = 503,
        biz = 350063,
        code = "TRANSPORT_HTTPS_SCHEME_REQUIRED",
        message = "Https Scheme Required"
    )]
    HttpsSchemeRequired = 350063,
    #[api_status(
        http = 503,
        biz = 350064,
        code = "TRANSPORT_HTTPS_URL_HOST_MISSING",
        message = "Https Url Host Missing"
    )]
    HttpsUrlHostMissing = 350064,
    #[api_status(
        http = 503,
        biz = 350065,
        code = "TRANSPORT_TLS_SERVER_NAME_INVALID",
        message = "Tls Server Name Invalid"
    )]
    TlsServerNameInvalid = 350065,
    #[api_status(
        http = 503,
        biz = 350066,
        code = "TRANSPORT_TLS_HANDSHAKE_FAILED",
        message = "Tls Handshake Failed"
    )]
    TlsHandshakeFailed = 350066,
    #[api_status(
        http = 503,
        biz = 350067,
        code = "TRANSPORT_HTTP_CLIENT_BUILD_FAILED",
        message = "Http Client Build Failed"
    )]
    HttpClientBuildFailed = 350067,
    #[api_status(
        http = 503,
        biz = 350068,
        code = "TRANSPORT_HTTP_REQUEST_SEND_FAILED",
        message = "Http Request Send Failed"
    )]
    HttpRequestSendFailed = 350068,
    #[api_status(
        http = 503,
        biz = 350069,
        code = "TRANSPORT_HTTP_RESPONSE_BODY_READ_FAILED",
        message = "Http Response Body Read Failed"
    )]
    HttpResponseBodyReadFailed = 350069,
    #[api_status(
        http = 503,
        biz = 350070,
        code = "TRANSPORT_HTTP_RESPONSE_STREAM_READ_FAILED",
        message = "Http Response Stream Read Failed"
    )]
    HttpResponseStreamReadFailed = 350070,
    #[api_status(
        http = 503,
        biz = 350071,
        code = "TRANSPORT_HYPER_REQUEST_BUILD_FAILED",
        message = "Hyper Request Build Failed"
    )]
    HyperRequestBuildFailed = 350071,
    #[api_status(
        http = 503,
        biz = 350072,
        code = "TRANSPORT_HTTP1_HANDSHAKE_FAILED",
        message = "Http1 Handshake Failed"
    )]
    Http1HandshakeFailed = 350072,
    #[api_status(
        http = 503,
        biz = 350073,
        code = "TRANSPORT_HTTP1_REQUEST_SEND_FAILED",
        message = "Http1 Request Send Failed"
    )]
    Http1RequestSendFailed = 350073,
    #[api_status(
        http = 503,
        biz = 350074,
        code = "TRANSPORT_HTTP2_HANDSHAKE_FAILED",
        message = "Http2 Handshake Failed"
    )]
    Http2HandshakeFailed = 350074,
    #[api_status(
        http = 503,
        biz = 350075,
        code = "TRANSPORT_HTTP2_REQUEST_SEND_FAILED",
        message = "Http2 Request Send Failed"
    )]
    Http2RequestSendFailed = 350075,
    #[api_status(
        http = 503,
        biz = 350076,
        code = "TRANSPORT_HYPER_RESPONSE_BODY_READ_FAILED",
        message = "Hyper Response Body Read Failed"
    )]
    HyperResponseBodyReadFailed = 350076,
    #[api_status(
        http = 503,
        biz = 350077,
        code = "TRANSPORT_FINGERPRINT_HTTP2_URL_INVALID",
        message = "Fingerprint Http2 Url Invalid"
    )]
    FingerprintHttp2UrlInvalid = 350077,
    #[api_status(
        http = 503,
        biz = 350078,
        code = "TRANSPORT_FINGERPRINT_HTTP2_URL_HOST_MISSING",
        message = "Fingerprint Http2 Url Host Missing"
    )]
    FingerprintHttp2UrlHostMissing = 350078,
    #[api_status(
        http = 503,
        biz = 350079,
        code = "TRANSPORT_FINGERPRINT_HTTP2_URL_PORT_MISSING",
        message = "Fingerprint Http2 Url Port Missing"
    )]
    FingerprintHttp2UrlPortMissing = 350079,
    #[api_status(
        http = 503,
        biz = 350080,
        code = "TRANSPORT_RAW_HTTP1_REQUEST_BUILD_FAILED",
        message = "Raw Http1 Request Build Failed"
    )]
    RawHttp1RequestBuildFailed = 350080,
    #[api_status(
        http = 503,
        biz = 350081,
        code = "TRANSPORT_RAW_HTTP1_REQUEST_WRITE_FAILED",
        message = "Raw Http1 Request Write Failed"
    )]
    RawHttp1RequestWriteFailed = 350081,
    #[api_status(
        http = 503,
        biz = 350082,
        code = "TRANSPORT_RAW_HTTP1_REQUEST_FLUSH_FAILED",
        message = "Raw Http1 Request Flush Failed"
    )]
    RawHttp1RequestFlushFailed = 350082,
    #[api_status(
        http = 503,
        biz = 350083,
        code = "TRANSPORT_RAW_HTTP1_RESPONSE_HEAD_READ_FAILED",
        message = "Raw Http1 Response Head Read Failed"
    )]
    RawHttp1ResponseHeadReadFailed = 350083,
    #[api_status(
        http = 503,
        biz = 350084,
        code = "TRANSPORT_RAW_HTTP1_RESPONSE_HEADERS_TOO_LARGE",
        message = "Raw Http1 Response Headers Too Large"
    )]
    RawHttp1ResponseHeadersTooLarge = 350084,
    #[api_status(
        http = 503,
        biz = 350085,
        code = "TRANSPORT_RAW_HTTP1_RESPONSE_CLOSED_BEFORE_HEADERS",
        message = "Raw Http1 Response Closed Before Headers"
    )]
    RawHttp1ResponseClosedBeforeHeaders = 350085,
    #[api_status(
        http = 503,
        biz = 350086,
        code = "TRANSPORT_RAW_HTTP1_WEBSOCKET_HOST_MISSING",
        message = "Raw Http1 Web Socket Host Missing"
    )]
    RawHttp1WebSocketHostMissing = 350086,
    #[api_status(
        http = 503,
        biz = 350087,
        code = "TRANSPORT_RAW_HTTP1_RESPONSE_HEAD_UTF8_INVALID",
        message = "Raw Http1 Response Head Utf8 Invalid"
    )]
    RawHttp1ResponseHeadUtf8Invalid = 350087,
    #[api_status(
        http = 503,
        biz = 350088,
        code = "TRANSPORT_RAW_HTTP1_RESPONSE_STATUS_LINE_MISSING",
        message = "Raw Http1 Response Status Line Missing"
    )]
    RawHttp1ResponseStatusLineMissing = 350088,
    #[api_status(
        http = 503,
        biz = 350089,
        code = "TRANSPORT_RAW_HTTP1_RESPONSE_STATUS_CODE_MISSING",
        message = "Raw Http1 Response Status Code Missing"
    )]
    RawHttp1ResponseStatusCodeMissing = 350089,
    #[api_status(
        http = 503,
        biz = 350090,
        code = "TRANSPORT_RAW_HTTP1_RESPONSE_STATUS_CODE_INVALID",
        message = "Raw Http1 Response Status Code Invalid"
    )]
    RawHttp1ResponseStatusCodeInvalid = 350090,
    #[api_status(
        http = 503,
        biz = 350091,
        code = "TRANSPORT_RAW_HTTP1_RESPONSE_HEADER_NAME_INVALID",
        message = "Raw Http1 Response Header Name Invalid"
    )]
    RawHttp1ResponseHeaderNameInvalid = 350091,
    #[api_status(
        http = 503,
        biz = 350092,
        code = "TRANSPORT_RAW_HTTP1_RESPONSE_HEADER_VALUE_INVALID",
        message = "Raw Http1 Response Header Value Invalid"
    )]
    RawHttp1ResponseHeaderValueInvalid = 350092,
    #[api_status(
        http = 503,
        biz = 350093,
        code = "TRANSPORT_RAW_HTTP1_HEADER_NAME_INVALID",
        message = "Raw Http1 Header Name Invalid"
    )]
    RawHttp1HeaderNameInvalid = 350093,
    #[api_status(
        http = 503,
        biz = 350094,
        code = "TRANSPORT_RAW_HTTP1_HEADER_TEXT_INVALID",
        message = "Raw Http1 Header Text Invalid"
    )]
    RawHttp1HeaderTextInvalid = 350094,
    #[api_status(
        http = 503,
        biz = 350095,
        code = "TRANSPORT_RAW_HTTP1_CONTENT_LENGTH_INVALID",
        message = "Raw Http1 Content Length Invalid"
    )]
    RawHttp1ContentLengthInvalid = 350095,
    #[api_status(
        http = 503,
        biz = 350096,
        code = "TRANSPORT_RAW_HTTP1_CONTENT_LENGTH_CONFLICTING",
        message = "Raw Http1 Content Length Conflicting"
    )]
    RawHttp1ContentLengthConflicting = 350096,
    #[api_status(
        http = 503,
        biz = 350097,
        code = "TRANSPORT_RAW_HTTP1_BODY_READ_FAILED",
        message = "Raw Http1 Body Read Failed"
    )]
    RawHttp1BodyReadFailed = 350097,
    #[api_status(
        http = 503,
        biz = 350098,
        code = "TRANSPORT_RAW_HTTP1_BODY_CLOSED_EARLY",
        message = "Raw Http1 Body Closed Early"
    )]
    RawHttp1BodyClosedEarly = 350098,
    #[api_status(
        http = 503,
        biz = 350099,
        code = "TRANSPORT_RAW_HTTP1_CHUNK_SIZE_UTF8_INVALID",
        message = "Raw Http1 Chunk Size Utf8 Invalid"
    )]
    RawHttp1ChunkSizeUtf8Invalid = 350099,
    #[api_status(
        http = 503,
        biz = 350100,
        code = "TRANSPORT_RAW_HTTP1_CHUNK_SIZE_INVALID",
        message = "Raw Http1 Chunk Size Invalid"
    )]
    RawHttp1ChunkSizeInvalid = 350100,
    #[api_status(
        http = 503,
        biz = 350101,
        code = "TRANSPORT_RAW_HTTP1_CHUNK_TERMINATOR_MALFORMED",
        message = "Raw Http1 Chunk Terminator Malformed"
    )]
    RawHttp1ChunkTerminatorMalformed = 350101,
    #[api_status(
        http = 503,
        biz = 350102,
        code = "TRANSPORT_RAW_HTTP1_CHUNKED_BODY_INVALID",
        message = "Raw Http1 Chunked Body Invalid"
    )]
    RawHttp1ChunkedBodyInvalid = 350102,
    #[api_status(
        http = 503,
        biz = 350103,
        code = "TRANSPORT_RAW_HTTP1_CONTENT_ENCODING_UNSUPPORTED",
        message = "Raw Http1 Content Encoding Unsupported"
    )]
    RawHttp1ContentEncodingUnsupported = 350103,
    #[api_status(
        http = 503,
        biz = 350104,
        code = "TRANSPORT_RAW_HTTP1_CONTENT_DECODING_FAILED",
        message = "Raw Http1 Content Decoding Failed"
    )]
    RawHttp1ContentDecodingFailed = 350104,
    #[api_status(
        http = 503,
        biz = 350105,
        code = "TRANSPORT_FINGERPRINT_URL_INVALID",
        message = "Fingerprint Url Invalid"
    )]
    FingerprintUrlInvalid = 350105,
    #[api_status(
        http = 503,
        biz = 350106,
        code = "TRANSPORT_FINGERPRINT_HTTPS_SCHEME_REQUIRED",
        message = "Fingerprint Https Scheme Required"
    )]
    FingerprintHttpsSchemeRequired = 350106,
    #[api_status(
        http = 503,
        biz = 350107,
        code = "TRANSPORT_FINGERPRINT_URL_HOST_MISSING",
        message = "Fingerprint Url Host Missing"
    )]
    FingerprintUrlHostMissing = 350107,
    #[api_status(
        http = 503,
        biz = 350108,
        code = "TRANSPORT_FINGERPRINT_URL_PORT_MISSING",
        message = "Fingerprint Url Port Missing"
    )]
    FingerprintUrlPortMissing = 350108,
    #[api_status(
        http = 503,
        biz = 350109,
        code = "TRANSPORT_FINGERPRINT_TLS_PROFILE_UNSUPPORTED",
        message = "Fingerprint Tls Profile Unsupported"
    )]
    FingerprintTlsProfileUnsupported = 350109,
    #[api_status(
        http = 503,
        biz = 350110,
        code = "TRANSPORT_FINGERPRINT_TLS_CONNECTOR_BUILD_FAILED",
        message = "Fingerprint Tls Connector Build Failed"
    )]
    FingerprintTlsConnectorBuildFailed = 350110,
    #[api_status(
        http = 503,
        biz = 350111,
        code = "TRANSPORT_FINGERPRINT_TLS_CONFIGURATION_FAILED",
        message = "Fingerprint Tls Configuration Failed"
    )]
    FingerprintTlsConfigurationFailed = 350111,
    #[api_status(
        http = 503,
        biz = 350112,
        code = "TRANSPORT_FINGERPRINT_TLS_STREAM_CREATE_FAILED",
        message = "Fingerprint Tls Stream Create Failed"
    )]
    FingerprintTlsStreamCreateFailed = 350112,
    #[api_status(
        http = 503,
        biz = 350113,
        code = "TRANSPORT_FINGERPRINT_TLS_HANDSHAKE_FAILED",
        message = "Fingerprint Tls Handshake Failed"
    )]
    FingerprintTlsHandshakeFailed = 350113,
    #[api_status(
        http = 503,
        biz = 350114,
        code = "TRANSPORT_TLS_HANDSHAKE_TIMED_OUT",
        message = "Tls Handshake Timed Out"
    )]
    TlsHandshakeTimedOut = 350114,
    #[api_status(
        http = 503,
        biz = 350115,
        code = "TRANSPORT_HTTP1_HANDSHAKE_TIMED_OUT",
        message = "Http1 Handshake Timed Out"
    )]
    Http1HandshakeTimedOut = 350115,
    #[api_status(
        http = 503,
        biz = 350116,
        code = "TRANSPORT_HTTP1_REQUEST_TIMED_OUT",
        message = "Http1 Request Timed Out"
    )]
    Http1RequestTimedOut = 350116,
    #[api_status(
        http = 503,
        biz = 350117,
        code = "TRANSPORT_HTTP2_HANDSHAKE_TIMED_OUT",
        message = "Http2 Handshake Timed Out"
    )]
    Http2HandshakeTimedOut = 350117,
    #[api_status(
        http = 503,
        biz = 350118,
        code = "TRANSPORT_HTTP2_REQUEST_TIMED_OUT",
        message = "Http2 Request Timed Out"
    )]
    Http2RequestTimedOut = 350118,
    #[api_status(
        http = 503,
        biz = 350119,
        code = "TRANSPORT_RAW_HTTP1_REQUEST_WRITE_TIMED_OUT",
        message = "Raw Http1 Request Write Timed Out"
    )]
    RawHttp1RequestWriteTimedOut = 350119,
    #[api_status(
        http = 503,
        biz = 350120,
        code = "TRANSPORT_RAW_HTTP1_REQUEST_FLUSH_TIMED_OUT",
        message = "Raw Http1 Request Flush Timed Out"
    )]
    RawHttp1RequestFlushTimedOut = 350120,
    #[api_status(
        http = 503,
        biz = 350121,
        code = "TRANSPORT_RAW_HTTP1_RESPONSE_HEAD_READ_TIMED_OUT",
        message = "Raw Http1 Response Head Read Timed Out"
    )]
    RawHttp1ResponseHeadReadTimedOut = 350121,
    #[api_status(
        http = 503,
        biz = 350122,
        code = "TRANSPORT_RAW_HTTP1_BODY_READ_TIMED_OUT",
        message = "Raw Http1 Body Read Timed Out"
    )]
    RawHttp1BodyReadTimedOut = 350122,
    #[api_status(
        http = 503,
        biz = 350123,
        code = "TRANSPORT_FINGERPRINT_TCP_CONNECT_TIMED_OUT",
        message = "Fingerprint Tcp Connect Timed Out"
    )]
    FingerprintTcpConnectTimedOut = 350123,
    #[api_status(
        http = 503,
        biz = 350124,
        code = "TRANSPORT_FINGERPRINT_TLS_HANDSHAKE_TIMED_OUT",
        message = "Fingerprint Tls Handshake Timed Out"
    )]
    FingerprintTlsHandshakeTimedOut = 350124,
    #[api_status(
        http = 503,
        biz = 350125,
        code = "TRANSPORT_FINGERPRINT_TLS_CONFIGURE_FAILED",
        message = "Fingerprint Tls Configure Failed"
    )]
    FingerprintTlsConfigureFailed = 350125,
    #[api_status(
        http = 503,
        biz = 350126,
        code = "TRANSPORT_FINGERPRINT_TLS_HOST_CONFIGURATION_FAILED",
        message = "Fingerprint Tls Host Configuration Failed"
    )]
    FingerprintTlsHostConfigurationFailed = 350126,
    #[api_status(
        http = 503,
        biz = 350127,
        code = "TRANSPORT_FINGERPRINT_TLS_CONNECTOR_BUILDER_FAILED",
        message = "Fingerprint Tls Connector Builder Failed"
    )]
    FingerprintTlsConnectorBuilderFailed = 350127,
    #[api_status(
        http = 503,
        biz = 350128,
        code = "TRANSPORT_FINGERPRINT_TLS_MINIMUM_VERSION_SET_FAILED",
        message = "Fingerprint Tls Minimum Version Set Failed"
    )]
    FingerprintTlsMinimumVersionSetFailed = 350128,
    #[api_status(
        http = 503,
        biz = 350129,
        code = "TRANSPORT_FINGERPRINT_TLS_MAXIMUM_VERSION_SET_FAILED",
        message = "Fingerprint Tls Maximum Version Set Failed"
    )]
    FingerprintTlsMaximumVersionSetFailed = 350129,
    #[api_status(
        http = 503,
        biz = 350130,
        code = "TRANSPORT_FINGERPRINT_TLS_CURVES_SET_FAILED",
        message = "Fingerprint Tls Curves Set Failed"
    )]
    FingerprintTlsCurvesSetFailed = 350130,
    #[api_status(
        http = 503,
        biz = 350131,
        code = "TRANSPORT_FINGERPRINT_TLS_SIGNATURE_ALGORITHMS_SET_FAILED",
        message = "Fingerprint Tls Signature Algorithms Set Failed"
    )]
    FingerprintTlsSignatureAlgorithmsSetFailed = 350131,
    #[api_status(
        http = 503,
        biz = 350132,
        code = "TRANSPORT_FINGERPRINT_TLS_CIPHER_LIST_SET_FAILED",
        message = "Fingerprint Tls Cipher List Set Failed"
    )]
    FingerprintTlsCipherListSetFailed = 350132,
    #[api_status(
        http = 503,
        biz = 350133,
        code = "TRANSPORT_FINGERPRINT_TLS_EXTENSION_PERMUTATION_SET_FAILED",
        message = "Fingerprint Tls Extension Permutation Set Failed"
    )]
    FingerprintTlsExtensionPermutationSetFailed = 350133,
    #[api_status(
        http = 503,
        biz = 350134,
        code = "TRANSPORT_FINGERPRINT_TLS_KEY_SHARES_SET_FAILED",
        message = "Fingerprint Tls Key Shares Set Failed"
    )]
    FingerprintTlsKeySharesSetFailed = 350134,
    #[api_status(
        http = 503,
        biz = 350135,
        code = "TRANSPORT_FINGERPRINT_TLS_ALPN_SET_FAILED",
        message = "Fingerprint Tls Alpn Set Failed"
    )]
    FingerprintTlsAlpnSetFailed = 350135,
    #[api_status(
        http = 503,
        biz = 350136,
        code = "TRANSPORT_WEBSOCKET_REQUEST_BUILD_FAILED",
        message = "Web Socket Request Build Failed"
    )]
    WebSocketRequestBuildFailed = 350136,
    #[api_status(
        http = 503,
        biz = 350137,
        code = "TRANSPORT_WEBSOCKET_HANDSHAKE_FAILED",
        message = "Web Socket Handshake Failed"
    )]
    WebSocketHandshakeFailed = 350137,
    #[api_status(
        http = 503,
        biz = 350138,
        code = "TRANSPORT_WEBSOCKET_HANDSHAKE_REJECTED",
        message = "Web Socket Handshake Rejected"
    )]
    WebSocketHandshakeRejected = 350138,
    #[api_status(
        http = 503,
        biz = 350139,
        code = "TRANSPORT_WEBSOCKET_ACCEPT_HEADER_MISSING",
        message = "Web Socket Accept Header Missing"
    )]
    WebSocketAcceptHeaderMissing = 350139,
    #[api_status(
        http = 503,
        biz = 350140,
        code = "TRANSPORT_WEBSOCKET_ACCEPT_HEADER_INVALID",
        message = "Web Socket Accept Header Invalid"
    )]
    WebSocketAcceptHeaderInvalid = 350140,
    #[api_status(
        http = 503,
        biz = 350141,
        code = "TRANSPORT_WEBSOCKET_SCHEME_UNSUPPORTED",
        message = "Web Socket Scheme Unsupported"
    )]
    WebSocketSchemeUnsupported = 350141,
    #[api_status(
        http = 503,
        biz = 350142,
        code = "TRANSPORT_TCP_CONNECT_TIMED_OUT",
        message = "Tcp Connect Timed Out"
    )]
    TcpConnectTimedOut = 350142,
    #[api_status(
        http = 503,
        biz = 350143,
        code = "TRANSPORT_SHARED_PIPE_READ_FAILED",
        message = "Shared Pipe Read Failed"
    )]
    SharedPipeReadFailed = 350143,
    #[api_status(
        http = 503,
        biz = 350144,
        code = "TRANSPORT_WEBSOCKET_MESSAGE_READ_FAILED",
        message = "WebSocket Message Read Failed"
    )]
    WebSocketMessageReadFailed = 350144,
    #[api_status(
        http = 403,
        biz = 350145,
        code = "TRANSPORT_UPSTREAM_SSRF_ADDRESS_BLOCKED",
        message = "Upstream SSRF Address Blocked"
    )]
    UpstreamSsrfAddressBlocked = 350145,
    #[api_status(
        http = 400,
        biz = 350146,
        code = "TRANSPORT_UPSTREAM_INSECURE_HTTP_FORBIDDEN",
        message = "Upstream Insecure HTTP Forbidden"
    )]
    UpstreamInsecureHttpForbidden = 350146,
    #[api_status(
        http = 403,
        biz = 350147,
        code = "TRANSPORT_UPSTREAM_REDIRECT_BLOCKED",
        message = "Upstream Redirect Blocked"
    )]
    UpstreamRedirectBlocked = 350147,
}
impl TransportErrorCode {
    pub const fn as_str(self) -> &'static str {
        self.descriptor_value().error_code
    }
    pub const fn biz_code(self) -> i32 {
        self as i32
    }
}

#[derive(Debug)]
pub struct TransportError {
    code: TransportErrorCode,
    detail: String,
    io_kind: Option<std::io::ErrorKind>,
    source: Option<Arc<dyn Error + Send + Sync>>,
    remote_http_api: Option<Box<RemoteHttpApiError>>,
    route_unavailable: Option<Box<RemoteErrorIdentity>>,
}

impl TransportError {
    pub fn new(code: TransportErrorCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
            io_kind: None,
            source: None,
            remote_http_api: None,
            route_unavailable: None,
        }
    }

    pub fn with_source(
        code: TransportErrorCode,
        detail: impl Into<String>,
        source: impl Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            code,
            detail: detail.into(),
            io_kind: None,
            source: Some(Arc::new(source)),
            remote_http_api: None,
            route_unavailable: None,
        }
    }

    pub fn io(code: TransportErrorCode, detail: impl Into<String>, source: std::io::Error) -> Self {
        Self {
            code,
            detail: detail.into(),
            io_kind: Some(source.kind()),
            source: Some(Arc::new(source)),
            remote_http_api: None,
            route_unavailable: None,
        }
    }

    pub fn code(&self) -> TransportErrorCode {
        self.code
    }

    pub fn remote_http_api(error: RemoteHttpApiError) -> Self {
        let detail = error.to_string();
        Self {
            code: TransportErrorCode::HttpRequestSendFailed,
            detail,
            io_kind: None,
            source: None,
            remote_http_api: Some(Box::new(error)),
            route_unavailable: None,
        }
    }

    pub fn route_unavailable(identity: RemoteErrorIdentity) -> Self {
        let detail = format!(
            "route unavailable ({}): {}",
            identity.error_code(),
            identity.message()
        );
        Self {
            code: TransportErrorCode::HttpRequestSendFailed,
            detail,
            io_kind: None,
            source: None,
            remote_http_api: None,
            route_unavailable: Some(Box::new(identity)),
        }
    }

    pub fn route_unavailable_identity(&self) -> Option<&RemoteErrorIdentity> {
        self.route_unavailable.as_deref()
    }

    pub fn remote_http_api_error(&self) -> Option<&RemoteHttpApiError> {
        self.remote_http_api.as_deref()
    }

    pub fn is_io_timeout(&self) -> bool {
        self.code == TransportErrorCode::OperationTimedOut
            || matches!(
                self.io_kind,
                Some(std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
            )
    }

    pub fn is_peer_disconnect(&self) -> bool {
        matches!(
            self.io_kind,
            Some(
                std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::NotConnected
            )
        )
    }
}

impl fmt::Display for TransportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code.as_str(), self.detail)
    }
}

impl Error for TransportError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn Error + 'static))
            .or_else(|| {
                self.remote_http_api
                    .as_deref()
                    .map(|source| source as &(dyn Error + 'static))
            })
    }
}

pub fn error_with_sources(error: &(dyn Error + 'static)) -> String {
    let mut messages = vec![error.to_string()];
    let mut source = error.source();
    while let Some(current) = source {
        let message = current.to_string();
        if !message.is_empty() && messages.last() != Some(&message) {
            messages.push(message);
        }
        source = current.source();
    }
    messages.join(": ")
}

impl TransportError {
    pub fn hyper(code: TransportErrorCode, detail: impl Into<String>, error: hyper::Error) -> Self {
        if let Some(route_error) = find_route_unavailable(&error) {
            let mut result = Self::route_unavailable(route_error.identity.clone());
            result.source = Some(Arc::new(error));
            return result;
        }
        Self::with_source(code, detail, error)
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct RouteUnavailableIoError {
    pub identity: RemoteErrorIdentity,
}

impl Display for RouteUnavailableIoError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}: {}",
            self.identity.error_code(),
            self.identity.message()
        )
    }
}

impl Error for RouteUnavailableIoError {}

fn find_route_unavailable<'a>(
    error: &'a (dyn Error + 'static),
) -> Option<&'a RouteUnavailableIoError> {
    let mut current = Some(error);
    while let Some(source) = current {
        if let Some(route_error) = source.downcast_ref::<RouteUnavailableIoError>() {
            return Some(route_error);
        }
        current = source.source();
    }
    None
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct RemoteHttpApiError {
    operation: String,
    http_status: Option<u16>,
    biz_code: Option<i32>,
    error_code: Option<String>,
    message: Option<String>,
    remote_error: Option<RemoteErrorIdentity>,
}

impl RemoteHttpApiError {
    pub fn new(
        operation: impl Into<String>,
        http_status: Option<u16>,
        biz_code: Option<i32>,
        message: Option<String>,
    ) -> Self {
        Self {
            operation: operation.into(),
            http_status,
            biz_code,
            error_code: None,
            message,
            remote_error: None,
        }
    }

    pub fn with_error_code(mut self, error_code: Option<String>) -> Self {
        self.error_code = error_code;
        self
    }

    pub fn with_remote_error(mut self, remote_error: Option<RemoteErrorIdentity>) -> Self {
        self.remote_error = remote_error;
        self
    }

    pub fn remote_error_identity(&self) -> Option<&RemoteErrorIdentity> {
        self.remote_error.as_ref()
    }

    pub fn preferred_identity(
        &self,
    ) -> Result<Option<RemoteErrorIdentity>, RemoteErrorIdentityError> {
        if let Some(identity) = self.remote_error.as_ref() {
            return Ok(Some(identity.clone()));
        }
        self.identity()
    }

    pub fn operation(&self) -> &str {
        &self.operation
    }

    pub fn http_status(&self) -> Option<u16> {
        self.http_status
    }

    pub fn biz_code(&self) -> Option<i32> {
        self.biz_code
    }

    pub fn error_code(&self) -> Option<&str> {
        self.error_code.as_deref()
    }

    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    pub fn safe_message(&self) -> String {
        self.message.clone().unwrap_or_else(|| self.to_string())
    }

    pub fn identity(&self) -> Result<Option<RemoteErrorIdentity>, RemoteErrorIdentityError> {
        if self.error_code.is_none()
            && self.biz_code.is_none()
            && self.http_status.is_none()
            && self.message.is_none()
        {
            return Ok(None);
        }
        RemoteErrorIdentity::from_optional(
            self.error_code.clone(),
            self.biz_code,
            self.http_status,
            None,
            self.message.clone(),
        )
        .map(Some)
    }
}

impl Display for RemoteHttpApiError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} failed", self.operation)?;
        if let Some(status) = self.http_status {
            write!(formatter, " with status {status}")?;
        }
        if let Some(code) = self.biz_code {
            write!(formatter, " and code {code}")?;
        }
        if let Some(message) = self.message.as_deref() {
            write!(formatter, ": {message}")?;
        }
        Ok(())
    }
}

impl Error for RemoteHttpApiError {}

impl ErrorContract for TransportError {
    fn identity(&self) -> RemoteErrorIdentity {
        if let Some(identity) = self.route_unavailable_identity() {
            return identity.clone();
        }
        if let Some(remote) = self
            .remote_http_api_error()
            .and_then(|error| error.remote_error_identity())
        {
            return remote.clone();
        }
        self.code.descriptor_value().identity()
    }
}
