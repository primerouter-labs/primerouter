pub(super) mod recovery;

use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::domain::provider_api::{RelayCompletionFrame, RelayCompletionFrameKind};
use crate::ports::provider_api::{ProviderApiRelay, RelayCompletionStream};
use primerouter_proto::relay_user::{
    NoisePayload, PrimeRouterError, UserCompletionClientFrame, UserCompletionRelayFrame,
    UserCompletionRequestBodyEnd, UserCompletionSessionStart, user_completion_client_frame,
    user_completion_relay_frame,
};

#[derive(Debug, Clone, Copy)]
pub(crate) struct HttpProviderApiRelay;

impl ProviderApiRelay for HttpProviderApiRelay {
    fn open_completion_stream(
        &self,
        config: &ClientServiceConfig,
        start_frame: RelayCompletionFrame,
        cancellation: Option<
            std::sync::Arc<dyn crate::ports::provider_api::CompletionCancellation>,
        >,
    ) -> UserClientResult<(RelayCompletionStream, Vec<RelayCompletionFrame>)> {
        recovery::open(config, start_frame, cancellation)
    }
}

impl RelayCompletionFrame {
    fn validate_outbound(&self) -> UserClientResult<()> {
        match self.kind {
            RelayCompletionFrameKind::SessionStart | RelayCompletionFrameKind::RequestBodyEnd => {
                Ok(())
            }
            RelayCompletionFrameKind::RequestStart
            | RelayCompletionFrameKind::RequestStartChunk
            | RelayCompletionFrameKind::RequestBodyChunk => self.payload.as_ref().map_or_else(
                || {
                    Err(UserClientError::new(
                        UserClientApiStatus::CompletionOutboundFramePayloadMissing,
                        "completion request frame requires an encrypted payload",
                    ))
                },
                |_| Ok(()),
            ),
            RelayCompletionFrameKind::AccountRetry
            | RelayCompletionFrameKind::ResponseHandshake
            | RelayCompletionFrameKind::ResponseChunk
            | RelayCompletionFrameKind::Error => Err(UserClientError::new(
                UserClientApiStatus::CompletionOutboundFrameKindInvalid,
                "completion response frame cannot be sent on the client request stream",
            )),
        }
    }

    fn into_grpc(self) -> UserCompletionClientFrame {
        let frame = match self.kind {
            RelayCompletionFrameKind::SessionStart => {
                user_completion_client_frame::Frame::SessionStart(UserCompletionSessionStart {
                    provider_code: self.provider_code,
                    model: self.model,
                    route_token: self.route_token,
                    noise_handshake_b64: self.noise_handshake_b64,
                    cache_session_key: self.cache_session_key,
                    user_id: self.user_id,
                    inbound_operation: self.inbound_operation,
                    operation_path: self.operation_path,
                    request_characteristics: self.request_characteristics,
                    request_type: self.request_type,
                    client_request_source: self.client_request_source,
                    client_request_source_version: self.client_request_source_version,
                    user_client_json: self.user_client_json,
                    ..Default::default()
                })
            }
            RelayCompletionFrameKind::RequestStart => {
                let payload = self.payload.expect("validated completion request payload");
                user_completion_client_frame::Frame::RequestStart(NoisePayload {
                    message: payload.message,
                })
            }
            RelayCompletionFrameKind::RequestStartChunk => {
                let payload = self.payload.expect("validated completion request payload");
                user_completion_client_frame::Frame::RequestStartChunk(NoisePayload {
                    message: payload.message,
                })
            }
            RelayCompletionFrameKind::RequestBodyChunk => {
                let payload = self.payload.expect("validated completion request payload");
                user_completion_client_frame::Frame::RequestBodyChunk(NoisePayload {
                    message: payload.message,
                })
            }
            RelayCompletionFrameKind::RequestBodyEnd => {
                user_completion_client_frame::Frame::RequestBodyEnd(UserCompletionRequestBodyEnd {})
            }
            RelayCompletionFrameKind::AccountRetry
            | RelayCompletionFrameKind::ResponseHandshake
            | RelayCompletionFrameKind::ResponseChunk
            | RelayCompletionFrameKind::Error => {
                unreachable!("completion outbound frame was validated before serialization")
            }
        };
        UserCompletionClientFrame {
            request_id: self.request_id,
            sequence: self.sequence,
            frame: Some(frame),
            connection_epoch: 0,
        }
    }

    fn from_grpc(frame: UserCompletionRelayFrame) -> Self {
        let error = match frame.frame.as_ref() {
            Some(user_completion_relay_frame::Frame::Error(error)) => Some(error.clone()),
            _ => None,
        };
        let (remote_error, remote_error_validation_error) = error
            .map(remote_error_from_frame)
            .map_or((None, None), |result| match result {
                Ok(identity) => (Some(identity), None),
                Err(error) => (None, Some(error)),
            });
        let (kind, noise_handshake_b64, payload, usage_receipt_json) = match frame.frame {
            Some(user_completion_relay_frame::Frame::ResponseHandshake(response)) => (
                RelayCompletionFrameKind::ResponseHandshake,
                response.noise_handshake_b64,
                response
                    .payload
                    .map(|payload| primerouter_trust::WireNoisePayload {
                        message: payload.message,
                    }),
                None,
            ),
            Some(user_completion_relay_frame::Frame::ResponseChunk(response)) => (
                RelayCompletionFrameKind::ResponseChunk,
                String::new(),
                response
                    .payload
                    .map(|payload| primerouter_trust::WireNoisePayload {
                        message: payload.message,
                    }),
                (!response.usage_receipt_json.is_empty()).then_some(response.usage_receipt_json),
            ),
            _ => (RelayCompletionFrameKind::Error, String::new(), None, None),
        };
        Self {
            request_id: frame.request_id,
            sequence: frame.sequence,
            kind,
            provider_code: String::new(),
            model: String::new(),
            route_token: String::new(),
            noise_handshake_b64,
            payload,
            cache_session_key: String::new(),
            user_id: String::new(),
            inbound_operation: String::new(),
            operation_path: String::new(),
            request_characteristics: Vec::new(),
            request_type: String::new(),
            client_request_source: String::new(),
            client_request_source_version: String::new(),
            user_client_json: String::new(),
            usage_receipt_json,
            remote_error,
            remote_error_validation_error,
            transport_diagnostic: None,
        }
    }
}

fn remote_error_from_frame(
    error: PrimeRouterError,
) -> Result<
    primerouter_error_contract::RemoteErrorIdentity,
    primerouter_error_contract::RemoteErrorIdentityError,
> {
    primerouter_error_contract::RemoteErrorIdentity::from_wire(
        error.error_code,
        error.biz_code,
        error.http_code,
        optional_wire_text(error.protocol_code),
        error.message,
    )
}

fn optional_wire_text(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}
