//! Consumer-facing errors are independent of supplier and transport identities.
//! Public messages omit terminal punctuation so clients can append their own context.

use crate::domain::error_codes as codes;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) struct ProviderError {
    pub(crate) http_code: u16,
    pub(crate) code: &'static str,
    pub(crate) message: &'static str,
    pub(crate) openai_type: &'static str,
    pub(crate) anthropic_type: &'static str,
}

impl ProviderError {
    pub(crate) fn internal(biz_code: i32, http_code: u16) -> Self {
        match biz_code {
            codes::USER_CLIENT_REQUEST_PROVIDER_AMBIGUOUS => Self::new(
                409,
                "provider_ambiguous",
                "This model belongs to multiple providers. Select a provider through the API key's channels or /providers/{code}/v1",
            ),
            codes::USER_CLIENT_API_KEY_MISSING
            | codes::USER_CLIENT_LOCAL_KEY_NOT_FOUND
            | codes::CLIENT_API_KEY_NOT_FOUND
            | codes::CLIENT_API_KEY_INACTIVE
            | codes::API_KEY_NOT_FOUND
            | codes::API_KEY_INACTIVE
            | codes::API_KEY_EXPIRED
            | codes::UNAUTHORIZED => Self::new(
                401,
                "invalid_api_key",
                "The API key is missing, invalid or inactive",
            ),
            codes::USER_CLIENT_LOCAL_KEY_POLICY_SCOPE_MISSING
            | codes::CLIENT_API_KEY_ROUTING_SELECTIONS_MISSING
            | codes::CLIENT_API_KEY_POLICY_NOT_FOUND => Self::new(
                409,
                "route_not_configured",
                "No channels are configured for this API key. Configure a channel before sending requests",
            ),
            codes::USER_CLIENT_LOCAL_KEY_REQUEST_SCOPE_DENIED
            | codes::CLIENT_API_KEY_FORBIDDEN
            | codes::CLIENT_ROUTE_SCOPE_MODEL_NOT_ALLOWED
            | codes::CLIENT_API_KEY_PROVIDER_NOT_ALLOWED
            | codes::CLIENT_API_KEY_POLICY_INACTIVE => Self::new(
                403,
                "permission_denied",
                "This API key does not allow the requested model, speed tier or route",
            ),
            codes::USER_CLIENT_TEE_TRUST_POLICY_DENIED => Self::new(
                403,
                "trust_policy_denied",
                "The selected execution service is not trusted by this client. Review the trust settings",
            ),
            codes::REQUEST_MODEL_NOT_SUPPORTED | codes::MODEL_PRICE_NOT_FOUND => Self::new(
                http_code,
                "model_not_found",
                "The requested model is not supported. Select a model from /v1/models",
            ),
            codes::USER_CLIENT_ROUTE_NOT_FOUND => {
                Self::new(404, "not_found", "The requested API endpoint was not found")
            }
            codes::USER_CLIENT_WEBSOCKET_UPGRADE_REQUIRED => Self::new(
                426,
                "websocket_upgrade_required",
                "This endpoint requires a WebSocket connection",
            ),
            codes::USER_CLIENT_UPDATE_POLICY_PENDING => Self::new(
                503,
                "client_initializing",
                "Client update policy has not been verified yet. Retry shortly",
            ),
            codes::USER_CLIENT_UPDATE_REQUIRED
            | codes::ATTESTED_WORKER_UPSTREAM_CLIENT_UPGRADE_REQUIRED => Self::new(
                503,
                "update_required",
                "A client update is required before this request can be completed",
            ),
            codes::USER_CLIENT_LOCAL_KEY_MODEL_CAPACITY_CONFLICT
            | codes::USER_CLIENT_LOCAL_KEY_MODEL_CAPACITY_UNAVAILABLE
            | codes::USER_CLIENT_LOCAL_KEY_POLICY_SCOPE_UNAVAILABLE => Self::new(
                409,
                "route_unavailable",
                "The API key's selected routes are no longer available. Update its configuration",
            ),
            codes::ATTESTED_WORKER_UPSTREAM_CONTEXT_LENGTH_EXCEEDED => Self::context_length(),
            codes::ATTESTED_WORKER_UPSTREAM_PREVIOUS_RESPONSE_NOT_FOUND => {
                Self::previous_response()
            }
            codes::ATTESTED_WORKER_UPSTREAM_CONTINUATION_CONTENT_INVALID => {
                Self::encrypted_content()
            }
            codes::ATTESTED_WORKER_UPSTREAM_CONTENT_POLICY_VIOLATION
            | codes::ATTESTED_WORKER_MODERATION_CONTENT_BLOCKED => Self::policy(),
            codes::MODERATION_USER_SUSPENDED => Self::new(
                403,
                "routing_suspended",
                "Model routing is suspended pending a usage-policy review",
            ),
            codes::ATTESTED_WORKER_UPSTREAM_MISALIGNMENT_POLICY_VIOLATION => Self::new(
                403,
                "misalignment_policy_violation",
                "This request was blocked by the model's usage policy",
            ),
            codes::ATTESTED_WORKER_UPSTREAM_RATE_LIMITED
            | codes::ATTESTED_WORKER_UPSTREAM_CONCURRENCY_LIMITED => Self::new(
                429,
                "rate_limit_exceeded",
                "Model capacity is temporarily limited. Please retry later",
            ),
            codes::ATTESTED_WORKER_UPSTREAM_SERVER_OVERLOADED => Self::new(
                503,
                "server_is_overloaded",
                "The model is temporarily overloaded. Please retry later",
            ),
            codes::NO_ROUTABLE_PARTNER_LLM_ACCOUNT => Self::new(
                503,
                "service_unavailable",
                "No accounts are currently available for the requested model. Please retry later or select another model",
            ),
            codes::ATTESTED_WORKER_UPSTREAM_AUTH_FAILED
            | codes::ATTESTED_WORKER_UPSTREAM_ACCESS_TOKEN_REFRESH_REQUIRED
            | codes::ATTESTED_WORKER_UPSTREAM_CREDENTIAL_INVALID
            | codes::ATTESTED_WORKER_UPSTREAM_CREDENTIAL_EXPIRED
            | codes::ATTESTED_WORKER_UPSTREAM_CREDENTIAL_REVOKED
            | codes::ATTESTED_WORKER_UPSTREAM_CREDENTIAL_INVALIDATED
            | codes::ATTESTED_WORKER_CREDENTIAL_REFRESH_REQUIRED
            | codes::ATTESTED_WORKER_UPSTREAM_QUOTA_EXCEEDED
            | codes::ATTESTED_WORKER_UPSTREAM_MODEL_CREDITS_REQUIRED
            | codes::ATTESTED_WORKER_UPSTREAM_MODEL_UNSUPPORTED
            | codes::ATTESTED_WORKER_UPSTREAM_MODEL_NOT_FOUND
            | codes::ATTESTED_WORKER_UPSTREAM_PERMISSION_DENIED
            | codes::ATTESTED_WORKER_UPSTREAM_MODEL_ACCESS_DENIED
            | codes::ATTESTED_WORKER_UPSTREAM_OAUTH_ORGANIZATION_NOT_ALLOWED
            | codes::ATTESTED_WORKER_UPSTREAM_API_KEY_AUTHENTICATION_DISABLED
            | codes::ATTESTED_WORKER_UPSTREAM_CLAUDE_SUBSCRIPTION_ACCESS_DISABLED
            | codes::ATTESTED_WORKER_UPSTREAM_REGION_UNAVAILABLE
            | codes::USER_CLIENT_RELAY_FRESH_ROUTE_RETRY_FAILED => Self::unavailable(),
            codes::ATTESTED_WORKER_UPSTREAM_REQUEST_MALFORMED
            | codes::ATTESTED_WORKER_UPSTREAM_REQUIRED_PARAMETER_MISSING
            | codes::ATTESTED_WORKER_UPSTREAM_PARAMETER_INVALID
            | codes::ATTESTED_WORKER_UPSTREAM_PARAMETER_UNSUPPORTED
            | codes::ATTESTED_WORKER_UPSTREAM_TOOL_CONFIGURATION_INVALID => Self::new(
                400,
                "invalid_request_error",
                "The request contains a missing, invalid or unsupported parameter",
            ),
            codes::ATTESTED_WORKER_CANONICAL_COMPLETION_REQUEST_INVALID
            | codes::USER_CLIENT_COMPLETION_ROUTE_HINT_INVALID
            | codes::USER_CLIENT_REQUEST_BODY_REQUIRED
            | codes::USER_CLIENT_REQUEST_BODY_OBJECT_REQUIRED
            | codes::ATTESTED_WORKER_COMPLETION_INGRESS_JSON_REQUIRED => Self::new(
                400,
                "invalid_request_error",
                "The request is invalid. Check the model, messages and parameters",
            ),
            codes::ATTESTED_WORKER_UPSTREAM_OUTPUT_TOKEN_LIMIT_REACHED => Self::new(
                400,
                "max_output_tokens_exceeded",
                "The response reached the output token limit. Increase the limit or shorten the task",
            ),
            codes::USER_CLIENT_COMPLETION_REQUEST_TOO_LARGE
            | codes::ATTESTED_WORKER_UPSTREAM_REQUEST_PAYLOAD_TOO_LARGE => Self::input_limit(),
            codes::ATTESTED_WORKER_COMPLETION_INPUT_TOKEN_LIMIT_EXCEEDED => Self::new(
                400,
                "input_token_limit_exceeded",
                "The input exceeds the configured token limit for the selected route. Shorten the conversation and retry",
            ),
            codes::CLIENT_API_KEY_SPEND_LIMIT_EXHAUSTED
            | codes::WALLET_BALANCE_INSUFFICIENT
            | codes::LLM_USAGE_WALLET_BALANCE_NOT_POSITIVE => Self::new(
                429,
                "insufficient_quota",
                "The API key's spending limit or account balance is exhausted",
            ),
            codes::COMPLETION_REQUEST_BODY_START_TIMEOUT
            | codes::COMPLETION_REQUEST_BODY_IDLE_TIMEOUT => Self::new(
                408,
                "request_timeout",
                "The request body upload timed out. Please retry",
            ),
            codes::COMPLETION_RECOVERY_EXPIRED => Self::new(
                408,
                "request_timeout",
                "The request timed out. Check the original request status before starting another request",
            ),
            codes::COMPLETION_RECOVERY_SESSION_LOST => Self::new(
                410,
                "request_recovery_unavailable",
                "The original request can no longer be resumed. Check its status before starting another request",
            ),
            codes::USER_CLIENT_COMPLETION_RECOVERY_EXPIRED => Self::new(
                504,
                "request_timeout",
                "The connection recovery window expired. Check the original request status before starting another request",
            ),
            codes::COMPLETION_ROUTE_TOKEN_ALREADY_USED => Self::new(
                400,
                "request_conflict",
                "The request's routing state has already been consumed. Check the original request's status before deciding whether to retry",
            ),
            _ => match http_code {
                400 | 422 => Self::new(
                    http_code,
                    "invalid_request_error",
                    "The request is invalid. Check the model, messages and parameters",
                ),
                404 => Self::new(404, "not_found", "The requested resource was not found"),
                405 => Self::new(
                    405,
                    "method_not_allowed",
                    "This endpoint does not support the requested HTTP method",
                ),
                409 => Self::new(
                    409,
                    "request_conflict",
                    "The request conflicts with the current session state",
                ),
                413 => Self::input_limit(),
                429 => Self::new(
                    429,
                    "rate_limit_exceeded",
                    "Too many requests. Please retry later",
                ),
                504 => Self::new(
                    504,
                    "request_timeout",
                    "The request timed out. Please retry",
                ),
                401 | 403 => Self::unavailable(),
                _ => Self::new(
                    if http_code >= 500 { http_code } else { 502 },
                    "server_error",
                    "The request could not be completed. Please retry later",
                ),
            },
        }
    }

    pub(crate) fn upstream(code: Option<&str>, error_type: Option<&str>) -> Self {
        match code {
            Some("context_length_exceeded") => Self::context_length(),
            Some("previous_response_not_found") => Self::previous_response(),
            Some("invalid_encrypted_content") => Self::encrypted_content(),
            Some("websocket_connection_limit_reached") => Self::new(
                400,
                "websocket_connection_limit_reached",
                "The connection limit was reached. Open a new WebSocket connection",
            ),
            Some("invalid_prompt") => Self::new(
                400,
                "invalid_prompt",
                "The model rejected the request input. Check the messages and retry",
            ),
            Some("cyber_policy") => Self::new(
                400,
                "cyber_policy",
                "This request was blocked by the model's cybersecurity policy",
            ),
            Some("bio_policy") => Self::new(
                400,
                "bio_policy",
                "This request was blocked by the model's biological safety policy",
            ),
            Some("misalignment_policy_violation") => Self::new(
                403,
                "misalignment_policy_violation",
                "This request was blocked by the model's usage policy",
            ),
            Some("content_policy_violation") => Self::policy(),
            Some("rate_limit_exceeded" | "slow_down") => Self::new(
                429,
                "rate_limit_exceeded",
                "Model capacity is temporarily limited. Please retry later",
            ),
            Some("server_is_overloaded") => Self::new(
                503,
                "server_is_overloaded",
                "The model is temporarily overloaded. Please retry later",
            ),
            Some(
                "invalid_api_key"
                | "authentication_failed"
                | "insufficient_quota"
                | "credit_balance_exhausted"
                | "organization_spend_limit_exceeded"
                | "project_spend_limit_exceeded"
                | "organization_usage_limit_exceeded",
            ) => Self::unavailable(),
            _ => match error_type {
                Some("invalid_request_error") => Self::new(
                    400,
                    "invalid_request_error",
                    "The request is invalid. Check the model, messages and parameters",
                ),
                Some("rate_limit_error") => {
                    Self::internal(codes::ATTESTED_WORKER_UPSTREAM_RATE_LIMITED, 429)
                }
                Some("authentication_error" | "permission_error" | "insufficient_quota") => {
                    Self::unavailable()
                }
                Some("overloaded_error") => {
                    Self::internal(codes::ATTESTED_WORKER_UPSTREAM_SERVER_OVERLOADED, 503)
                }
                _ => Self::unavailable(),
            },
        }
    }

    fn new(http_code: u16, code: &'static str, message: &'static str) -> Self {
        Self {
            http_code,
            code,
            message,
            openai_type: match http_code {
                400 | 404 | 405 | 409 | 413 | 422 | 426 => "invalid_request_error",
                401 => "authentication_error",
                403 => "permission_error",
                429 => "rate_limit_error",
                _ => "server_error",
            },
            anthropic_type: match http_code {
                400 | 405 | 409 | 422 | 426 => "invalid_request_error",
                401 => "authentication_error",
                403 => "permission_error",
                404 => "not_found_error",
                413 => "request_too_large",
                429 => "rate_limit_error",
                _ if code == "server_is_overloaded" => "overloaded_error",
                _ => "api_error",
            },
        }
    }

    fn unavailable() -> Self {
        Self::new(
            503,
            "service_unavailable",
            "The requested model is temporarily unavailable. Please retry later or select another model",
        )
    }
    fn context_length() -> Self {
        Self::new(
            400,
            "context_length_exceeded",
            "The input exceeds the model's context window. Shorten the conversation and retry",
        )
    }
    fn previous_response() -> Self {
        Self::new(
            400,
            "previous_response_not_found",
            "The previous response is no longer available. Retry with the full conversation",
        )
    }
    fn encrypted_content() -> Self {
        Self::new(
            400,
            "invalid_encrypted_content",
            "The previous reasoning state could not be reused. Retry with the full conversation",
        )
    }
    fn policy() -> Self {
        Self::new(
            400,
            "content_policy_violation",
            "This request was blocked by the applicable usage policy",
        )
    }
    fn input_limit() -> Self {
        Self::new(
            413,
            "request_too_large",
            "The request payload is too large. Reduce its size and retry",
        )
    }
}
