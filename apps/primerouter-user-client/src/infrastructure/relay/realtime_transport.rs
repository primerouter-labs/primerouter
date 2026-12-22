use crate::domain::client_config::ClientServiceConfig;
use crate::domain::error::{UserClientApiStatus, UserClientError, UserClientResult};
use crate::infrastructure::provider_api::recovery::{RecoveryStream, open_wire};
use crate::ports::realtime::{
    ClientRealtimeRelay, RealtimeRelayStream, RelayErrorIdentityDefect, RelayInboundFrame,
    RelayOutboundFrame, RelayRealtimePayload, RelayRealtimeStream, RelaySessionStart,
    RelayStreamRead,
};
use primerouter_proto::relay_user::{
    NoisePayload, PrimeRouterError, UserCompletionClientFrame, UserCompletionRelayFrame,
    UserCompletionSessionStart, UserRealtimeClientFrame, UserRealtimeClientMessage,
    UserRealtimeClose, UserRealtimeRelayFrame, UserRealtimeSessionStart,
    user_completion_client_frame, user_completion_relay_frame, user_realtime_client_frame,
    user_realtime_relay_frame,
};
use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub(crate) struct GrpcClientRealtimeRelay;

impl ClientRealtimeRelay for GrpcClientRealtimeRelay {
    fn open_realtime_stream(
        &self,
        config: &ClientServiceConfig,
        start: RelaySessionStart,
    ) -> UserClientResult<(RelayRealtimeStream, Vec<RelayInboundFrame>)> {
        let start = encode_outbound(RelayOutboundFrame::SessionStart(start));
        let stream = RealtimeAttachment(open_wire(
            config,
            UserCompletionClientFrame {
                request_id: start.request_id.clone(),
                frame: Some(user_completion_client_frame::Frame::SessionStart(
                    UserCompletionSessionStart {
                        realtime_start: Some(start),
                        ..Default::default()
                    },
                )),
                ..Default::default()
            },
            None,
        )?);
        let first = match stream.recv_frame(Duration::from_secs(30))? {
            RelayStreamRead::Frame(frame) => frame,
            RelayStreamRead::Timeout => {
                return Err(UserClientError::new(
                    UserClientApiStatus::RealtimeInitialFramesTimedOut,
                    "timed out waiting for Relay realtime initial response",
                ));
            }
            RelayStreamRead::CleanEof => {
                return Err(UserClientError::new(
                    UserClientApiStatus::RealtimeInitialFramesTimedOut,
                    "Relay ended the realtime attachment before the initial response",
                ));
            }
        };
        let mut frames = vec![first];
        frames.extend(stream.drain_available_frames()?);
        Ok((RelayRealtimeStream::new(Box::new(stream)), frames))
    }
}

struct RealtimeAttachment(RecoveryStream);

impl RealtimeRelayStream for RealtimeAttachment {
    fn send_frame(&self, frame: RelayOutboundFrame) -> UserClientResult<()> {
        let wire = encode_outbound(frame);
        self.0.send_wire(UserCompletionClientFrame {
            request_id: wire.request_id.clone(),
            sequence: wire.sequence,
            frame: Some(user_completion_client_frame::Frame::Realtime(wire)),
            ..Default::default()
        })
    }

    fn drain_available_frames(&self) -> UserClientResult<Vec<RelayInboundFrame>> {
        let mut frames = Vec::new();
        loop {
            match self.0.try_recv_wire() {
                Ok(frame) => frames.push(decode_completion_wire(frame)),
                Err(TryRecvError::Empty) => return Ok(frames),
                Err(TryRecvError::Disconnected) if frames.is_empty() => {
                    return self.0.terminal_error().map_or(Ok(frames), Err);
                }
                Err(TryRecvError::Disconnected) => return Ok(frames),
            }
        }
    }

    fn recv_frame(&self, timeout: Duration) -> UserClientResult<RelayStreamRead> {
        match self.0.recv_wire(timeout) {
            Ok(frame) => Ok(RelayStreamRead::Frame(decode_completion_wire(frame))),
            Err(RecvTimeoutError::Timeout) => Ok(RelayStreamRead::Timeout),
            Err(RecvTimeoutError::Disconnected) => self
                .0
                .terminal_error()
                .map_or(Ok(RelayStreamRead::CleanEof), Err),
        }
    }

    fn is_remote_ended(&self) -> bool {
        self.0.is_remote_ended()
    }
}

fn encode_outbound(frame: RelayOutboundFrame) -> UserRealtimeClientFrame {
    match frame {
        RelayOutboundFrame::SessionStart(start) => UserRealtimeClientFrame {
            session_id: start.session_id,
            request_id: start.request_id,
            sequence: 0,
            frame: Some(user_realtime_client_frame::Frame::SessionStart(
                UserRealtimeSessionStart {
                    provider_code: start.provider_code,
                    model: start.model,
                    route_token: start.route_token,
                    noise_handshake_b64: start.noise_handshake_b64,
                    cache_session_key: start.cache_session_key.unwrap_or_default(),
                    inbound_operation: start.inbound_operation.as_wire_name().to_string(),
                    client_request_source: start.client_request_source,
                    client_request_source_version: start.client_request_source_version,
                    user_client_json: start.user_client_json,
                },
            )),
        },
        RelayOutboundFrame::ClientMessage {
            session_id,
            request_id,
            turn_request_id,
            sequence,
            payload,
        } => UserRealtimeClientFrame {
            session_id,
            request_id,
            sequence,
            frame: Some(user_realtime_client_frame::Frame::ClientMessage(
                UserRealtimeClientMessage {
                    turn_request_id,
                    payload: Some(NoisePayload {
                        message: payload.message,
                    }),
                },
            )),
        },
        RelayOutboundFrame::Close {
            session_id,
            request_id,
            sequence,
            code,
            reason,
        } => UserRealtimeClientFrame {
            session_id,
            request_id,
            sequence,
            frame: Some(user_realtime_client_frame::Frame::Close(
                UserRealtimeClose {
                    code: code.into(),
                    reason,
                },
            )),
        },
    }
}

fn decode_completion_wire(wire: UserCompletionRelayFrame) -> RelayInboundFrame {
    match wire.frame {
        Some(user_completion_relay_frame::Frame::Realtime(frame)) => decode_inbound(frame),
        Some(user_completion_relay_frame::Frame::Error(error)) => {
            decode_error_frame(wire.request_id, error)
        }
        _ => RelayInboundFrame::Error {
            request_id: wire.request_id,
            identity: Err(RelayErrorIdentityDefect::Missing),
        },
    }
}

fn decode_inbound(frame: UserRealtimeRelayFrame) -> RelayInboundFrame {
    let request_id = frame.request_id;
    match frame.frame {
        Some(user_realtime_relay_frame::Frame::SessionStart(start)) => {
            RelayInboundFrame::SessionReady {
                noise_handshake_b64: start.noise_handshake_b64,
            }
        }
        Some(user_realtime_relay_frame::Frame::AttestedWorkerMessage(message)) => {
            RelayInboundFrame::WorkerMessage {
                request_id,
                turn_request_id: message.turn_request_id,
                payload: message.payload.map(|payload| RelayRealtimePayload {
                    message: payload.message,
                }),
                usage_receipt_json: optional_wire_text(message.usage_receipt_json),
                codex_turn_state: optional_wire_text(message.codex_turn_state),
            }
        }
        Some(user_realtime_relay_frame::Frame::Close(close)) => RelayInboundFrame::Close {
            request_id,
            code: u16::try_from(close.code).ok().filter(|&code| code != 0),
            reason: optional_wire_text(close.reason),
        },
        Some(user_realtime_relay_frame::Frame::Error(error)) => {
            decode_error_frame(request_id, error)
        }
        Some(user_realtime_relay_frame::Frame::HttpBridgeRequired(_)) => {
            RelayInboundFrame::HttpBridgeRequired
        }
        None => RelayInboundFrame::Error {
            request_id,
            identity: Err(RelayErrorIdentityDefect::Missing),
        },
    }
}

fn decode_error_frame(request_id: String, error: PrimeRouterError) -> RelayInboundFrame {
    RelayInboundFrame::Error {
        request_id,
        identity: remote_error_from_frame(error).map_err(|err| {
            if err.is_missing() {
                RelayErrorIdentityDefect::Incomplete(err)
            } else {
                RelayErrorIdentityDefect::Invalid(err)
            }
        }),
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
