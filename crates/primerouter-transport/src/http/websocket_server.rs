use super::request::HttpRequest;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sha1::{Digest, Sha1};
use std::io::Write;
use std::net::TcpStream;
use std::time::Duration;
use tokio_tungstenite::tungstenite::{
    Error as WebSocketError, Message, WebSocket,
    protocol::{Role, WebSocketConfig},
    error::ProtocolError,
};

use crate::error::{TransportError, TransportErrorCode, TransportResult};

pub fn is_websocket_upgrade(request: &HttpRequest) -> bool {
    let upgrade = request
        .headers
        .get("upgrade")
        .map(|value| value.eq_ignore_ascii_case("websocket"))
        .unwrap_or(false);
    let connection = request
        .headers
        .get("connection")
        .map(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("upgrade"))
        })
        .unwrap_or(false);
    upgrade && connection
}

pub fn websocket_accept_from_request(request: &HttpRequest) -> TransportResult<String> {
    if request
        .headers
        .get("sec-websocket-version")
        .map(String::as_str)
        != Some("13")
    {
        return Err(TransportError::new(
            TransportErrorCode::WebSocketVersionUnsupported,
            "unsupported websocket version",
        ));
    }
    let key = request
        .headers
        .get("sec-websocket-key")
        .map(String::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::WebSocketKeyMissing,
                "missing Sec-WebSocket-Key",
            )
        })?;
    let mut hasher = Sha1::new();
    hasher.update(key.as_bytes());
    hasher.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    Ok(STANDARD.encode(hasher.finalize()))
}

pub fn write_websocket_upgrade_response(
    stream: &mut TcpStream,
    accept_key: &str,
) -> TransportResult<()> {
    let header = format!(
        "HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-accept: {accept_key}\r\n\r\n"
    );
    stream.write_all(header.as_bytes()).map_err(|error| {
        TransportError::io(
            TransportErrorCode::WebSocketUpgradeWriteFailed,
            "write websocket upgrade response",
            error,
        )
    })?;
    stream.flush().map_err(|error| {
        TransportError::io(
            TransportErrorCode::WebSocketUpgradeFlushFailed,
            "flush websocket upgrade response",
            error,
        )
    })?;
    Ok(())
}

/// A connection owns the standard parser across polling timeouts, including
/// partially received frame headers, UTF-8 sequences and continuation frames.
pub struct WebSocketReader(WebSocket<TcpStream>);

impl WebSocketReader {
    pub fn new(stream: TcpStream) -> Self {
        Self(WebSocket::from_raw_socket(
            stream,
            Role::Server,
            Some(WebSocketConfig {
                max_message_size: None,
                max_frame_size: None,
                ..WebSocketConfig::default()
            }),
        ))
    }

    pub fn read_with_timeout(
        &mut self,
        timeout: Duration,
    ) -> TransportResult<Option<WebSocketFrame>> {
        if let Err(error) = self.0.get_mut().set_read_timeout(Some(timeout)) {
            if self.0.get_ref().peer_addr().is_err() {
                return Err(TransportError::io(
                    TransportErrorCode::WebSocketMessageReadFailed,
                    "peer disconnected before setting websocket read timeout",
                    std::io::Error::new(std::io::ErrorKind::UnexpectedEof, error),
                ));
            }
            return Err(TransportError::io(
                TransportErrorCode::WebSocketReadTimeoutSetFailed,
                "set websocket read timeout",
                error,
            ));
        }
        let result = loop {
            match self.0.read() {
                Ok(Message::Text(text)) => break Ok(Some(WebSocketFrame::Text(text))),
                Ok(Message::Binary(_)) => break Ok(Some(WebSocketFrame::Binary)),
                Ok(Message::Close(_)) => break Ok(Some(WebSocketFrame::Close)),
                // Tungstenite sends the protocol's Pong before the next read.
                Ok(Message::Ping(_)) => continue,
                Ok(Message::Pong(_)) => break Ok(Some(WebSocketFrame::Pong)),
                Ok(Message::Frame(_)) => unreachable!("read returns complete messages"),
                Err(WebSocketError::ConnectionClosed) => break Ok(Some(WebSocketFrame::Close)),
                Err(WebSocketError::Io(error)) => {
                    let error = TransportError::io(
                        TransportErrorCode::WebSocketMessageReadFailed,
                        "read websocket message",
                        error,
                    );
                    break if error.is_io_timeout() {
                        Ok(None)
                    } else {
                        Err(error)
                    };
                }
                Err(error @ WebSocketError::Protocol(
                    ProtocolError::ResetWithoutClosingHandshake,
                )) => {
                    break Err(TransportError::io(
                        TransportErrorCode::WebSocketMessageReadFailed,
                        "peer disconnected while reading websocket message",
                        std::io::Error::new(std::io::ErrorKind::UnexpectedEof, error),
                    ));
                }
                Err(error) => {
                    break Err(TransportError::with_source(
                        TransportErrorCode::WebSocketMessageReadFailed,
                        "read websocket message",
                        error,
                    ));
                }
            }
        };
        if let Err(reset_error) = self.0.get_mut().set_read_timeout(None) {
            if result.is_err() || matches!(result, Ok(Some(WebSocketFrame::Close))) {
                return result;
            }
            if self.0.get_ref().peer_addr().is_err() {
                return Err(TransportError::io(
                    TransportErrorCode::WebSocketMessageReadFailed,
                    "peer disconnected while resetting websocket read timeout",
                    std::io::Error::new(std::io::ErrorKind::UnexpectedEof, reset_error),
                ));
            }
            return Err(TransportError::io(
                TransportErrorCode::WebSocketReadTimeoutResetFailed,
                "reset websocket read timeout",
                reset_error,
            ));
        }
        result
    }
}

pub fn write_websocket_text_frame(stream: &mut TcpStream, message: &str) -> TransportResult<()> {
    write_websocket_frame(stream, 0x1, message.as_bytes())
}

pub fn write_websocket_close_frame(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
) -> TransportResult<()> {
    let mut payload = code.to_be_bytes().to_vec();
    payload.extend_from_slice(&websocket_close_reason_bytes(reason));
    write_websocket_frame(stream, 0x8, &payload)
}

#[derive(Debug)]
pub enum WebSocketFrame {
    Text(String),
    Binary,
    Close,
    Pong,
}

fn websocket_close_reason_bytes(reason: &str) -> Vec<u8> {
    let mut output = Vec::new();
    for character in reason.chars() {
        let mut buffer = [0_u8; 4];
        let encoded = character.encode_utf8(&mut buffer).as_bytes();
        if output.len() + encoded.len() > 123 {
            break;
        }
        output.extend_from_slice(encoded);
    }
    output
}

pub fn write_websocket_frame(
    stream: &mut TcpStream,
    opcode: u8,
    payload: &[u8],
) -> TransportResult<()> {
    let mut frame = Vec::with_capacity(payload.len() + 10);
    frame.push(0x80 | (opcode & 0x0f));
    if payload.len() < 126 {
        frame.push(payload.len() as u8);
    } else if payload.len() <= u16::MAX as usize {
        frame.push(126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    stream.write_all(&frame).map_err(|error| {
        TransportError::io(
            TransportErrorCode::WebSocketFrameWriteFailed,
            "write websocket frame",
            error,
        )
    })?;
    stream.flush().map_err(|error| {
        TransportError::io(
            TransportErrorCode::WebSocketFrameFlushFailed,
            "flush websocket frame",
            error,
        )
    })?;
    Ok(())
}
