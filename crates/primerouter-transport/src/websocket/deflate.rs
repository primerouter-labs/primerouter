use super::TransportWebSocketIo;
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use futures_util::{Sink, Stream};
use hyper::HeaderMap;
use rand::RngCore;
use std::collections::VecDeque;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_tungstenite::tungstenite;
use tokio_tungstenite::tungstenite::Message;

const DEFLATE_TAIL: &[u8; 4] = b"\x00\x00\xff\xff";
const READ_BUFFER_BYTES: usize = 16 * 1024;
const MAX_WEBSOCKET_MESSAGE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(super) struct PerMessageDeflateConfig {
    client_no_context_takeover: bool,
    server_no_context_takeover: bool,
}

pub(super) fn permessage_deflate_config(headers: &HeaderMap) -> Option<PerMessageDeflateConfig> {
    for value in headers.get_all("sec-websocket-extensions").iter() {
        let Ok(value) = value.to_str() else {
            continue;
        };
        for extension in value.split(',') {
            let mut parts = extension.split(';').map(str::trim);
            let Some(name) = parts.next() else {
                continue;
            };
            if !name.eq_ignore_ascii_case("permessage-deflate") {
                continue;
            }
            let mut config = PerMessageDeflateConfig {
                client_no_context_takeover: false,
                server_no_context_takeover: false,
            };
            for part in parts {
                let name = part
                    .split_once('=')
                    .map(|(name, _)| name)
                    .unwrap_or(part)
                    .trim();
                if name.eq_ignore_ascii_case("client_no_context_takeover") {
                    config.client_no_context_takeover = true;
                } else if name.eq_ignore_ascii_case("server_no_context_takeover") {
                    config.server_no_context_takeover = true;
                }
            }
            return Some(config);
        }
    }
    None
}

pub(super) struct PerMessageDeflateWebSocketStream<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    io: TransportWebSocketIo<S>,
    config: PerMessageDeflateConfig,
    read_buffer: Vec<u8>,
    write_buffer: Vec<u8>,
    write_position: usize,
    incoming_messages: VecDeque<Message>,
    partial_message: Option<PartialMessage>,
    client_compress: Compress,
    server_decompress: Decompress,
    closed: bool,
}

impl<S> PerMessageDeflateWebSocketStream<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    pub(super) fn new(
        io: TransportWebSocketIo<S>,
        tail: Vec<u8>,
        config: PerMessageDeflateConfig,
    ) -> Self {
        Self {
            io,
            config,
            read_buffer: tail,
            write_buffer: Vec::new(),
            write_position: 0,
            incoming_messages: VecDeque::new(),
            partial_message: None,
            client_compress: Compress::new(Compression::default(), false),
            server_decompress: Decompress::new(false),
            closed: false,
        }
    }

    fn poll_drain_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Result<(), tungstenite::Error>> {
        let this = self.get_mut();
        while this.write_position < this.write_buffer.len() {
            let written = ready!(
                Pin::new(&mut this.io)
                    .poll_write(context, &this.write_buffer[this.write_position..])
            )?;
            if written == 0 {
                return Poll::Ready(Err(io_error("websocket write returned zero bytes")));
            }
            this.write_position += written;
        }
        this.write_buffer = Vec::new();
        this.write_position = 0;
        ready!(Pin::new(&mut this.io).poll_flush(context))?;
        Poll::Ready(Ok(()))
    }

    fn read_next_message(&mut self) -> Result<Option<Message>, tungstenite::Error> {
        loop {
            let Some(frame) = self.read_next_frame()? else {
                return Ok(None);
            };
            if let Some(message) = self.message_from_frame(frame)? {
                return Ok(Some(message));
            }
        }
    }

    fn read_next_frame(&mut self) -> Result<Option<WebSocketFrame>, tungstenite::Error> {
        if self.read_buffer.len() < 2 {
            return Ok(None);
        }
        let first = self.read_buffer[0];
        let second = self.read_buffer[1];
        let masked = second & 0x80 != 0;
        let mut header_len = 2_usize;
        let mut payload_len = usize::from(second & 0x7f);
        if payload_len == 126 {
            if self.read_buffer.len() < header_len + 2 {
                return Ok(None);
            }
            payload_len = usize::from(u16::from_be_bytes([
                self.read_buffer[header_len],
                self.read_buffer[header_len + 1],
            ]));
            header_len += 2;
        } else if payload_len == 127 {
            if self.read_buffer.len() < header_len + 8 {
                return Ok(None);
            }
            let value = u64::from_be_bytes([
                self.read_buffer[header_len],
                self.read_buffer[header_len + 1],
                self.read_buffer[header_len + 2],
                self.read_buffer[header_len + 3],
                self.read_buffer[header_len + 4],
                self.read_buffer[header_len + 5],
                self.read_buffer[header_len + 6],
                self.read_buffer[header_len + 7],
            ]);
            payload_len = usize::try_from(value)
                .map_err(|_| io_error("websocket frame length exceeds platform size"))?;
            header_len += 8;
        }
        let mask_key = if masked {
            if self.read_buffer.len() < header_len + 4 {
                return Ok(None);
            }
            let mask = [
                self.read_buffer[header_len],
                self.read_buffer[header_len + 1],
                self.read_buffer[header_len + 2],
                self.read_buffer[header_len + 3],
            ];
            header_len += 4;
            Some(mask)
        } else {
            None
        };
        if payload_len > MAX_WEBSOCKET_MESSAGE_BYTES {
            return Err(tungstenite::Error::Capacity(
                tungstenite::error::CapacityError::MessageTooLong {
                    size: payload_len,
                    max_size: MAX_WEBSOCKET_MESSAGE_BYTES,
                },
            ));
        }
        let frame_len = header_len
            .checked_add(payload_len)
            .ok_or_else(|| io_error("websocket frame length overflow"))?;
        if self.read_buffer.len() < frame_len {
            return Ok(None);
        }
        let mut payload = self.read_buffer[header_len..frame_len].to_vec();
        if let Some(mask_key) = mask_key {
            apply_mask(&mut payload, mask_key);
        }
        self.read_buffer.drain(..frame_len);
        Ok(Some(WebSocketFrame {
            fin: first & 0x80 != 0,
            rsv1: first & 0x40 != 0,
            rsv2: first & 0x20 != 0,
            rsv3: first & 0x10 != 0,
            opcode: first & 0x0f,
            payload,
        }))
    }

    fn message_from_frame(
        &mut self,
        frame: WebSocketFrame,
    ) -> Result<Option<Message>, tungstenite::Error> {
        if frame.rsv2 || frame.rsv3 {
            return Err(io_error("websocket frame used unsupported RSV bits"));
        }
        match frame.opcode {
            0x0 => self.continuation_message(frame),
            0x1 | 0x2 => self.data_message(frame),
            0x8 => {
                validate_control_frame(&frame)?;
                let close = match frame.payload.len() {
                    0 => None,
                    1 => {
                        return Err(tungstenite::Error::Protocol(
                            tungstenite::error::ProtocolError::InvalidCloseSequence,
                        ));
                    }
                    _ => Some(tungstenite::protocol::CloseFrame {
                        code: u16::from_be_bytes([frame.payload[0], frame.payload[1]]).into(),
                        reason: String::from_utf8(frame.payload[2..].to_vec())
                            .map_err(|_| tungstenite::Error::Utf8)?
                            .into(),
                    }),
                };
                self.closed = true;
                Ok(Some(Message::Close(close)))
            }
            0x9 => {
                validate_control_frame(&frame)?;
                Ok(Some(Message::Ping(frame.payload)))
            }
            0xA => {
                validate_control_frame(&frame)?;
                Ok(Some(Message::Pong(frame.payload)))
            }
            _ => Err(io_error("websocket frame used unsupported opcode")),
        }
    }

    fn data_message(
        &mut self,
        frame: WebSocketFrame,
    ) -> Result<Option<Message>, tungstenite::Error> {
        if self.partial_message.is_some() {
            return Err(io_error(
                "websocket received new data frame before continuation ended",
            ));
        }
        let compressed = frame.rsv1;
        if frame.fin {
            return self.decode_data_message(frame.opcode, compressed, frame.payload);
        }
        self.partial_message = Some(PartialMessage {
            opcode: frame.opcode,
            compressed,
            payload: frame.payload,
        });
        Ok(None)
    }

    fn continuation_message(
        &mut self,
        frame: WebSocketFrame,
    ) -> Result<Option<Message>, tungstenite::Error> {
        if frame.rsv1 {
            return Err(io_error("websocket continuation frame must not set RSV1"));
        }
        let mut partial = self
            .partial_message
            .take()
            .ok_or_else(|| io_error("websocket continuation without initial frame"))?;
        let new_len = partial
            .payload
            .len()
            .checked_add(frame.payload.len())
            .ok_or_else(|| io_error("websocket continuation length overflow"))?;
        if new_len > MAX_WEBSOCKET_MESSAGE_BYTES {
            return Err(tungstenite::Error::Capacity(
                tungstenite::error::CapacityError::MessageTooLong {
                    size: new_len,
                    max_size: MAX_WEBSOCKET_MESSAGE_BYTES,
                },
            ));
        }
        partial
            .payload
            .try_reserve(frame.payload.len())
            .map_err(|_| io_error("websocket continuation exceeded memory limit"))?;
        partial.payload.extend_from_slice(&frame.payload);
        if frame.fin {
            self.decode_data_message(partial.opcode, partial.compressed, partial.payload)
        } else {
            self.partial_message = Some(partial);
            Ok(None)
        }
    }

    fn decode_data_message(
        &mut self,
        opcode: u8,
        compressed: bool,
        payload: Vec<u8>,
    ) -> Result<Option<Message>, tungstenite::Error> {
        let payload = if compressed {
            self.inflate_message(&payload)?
        } else {
            payload
        };
        match opcode {
            0x1 => String::from_utf8(payload)
                .map(Message::Text)
                .map(Some)
                .map_err(|_| tungstenite::Error::Utf8),
            0x2 => Ok(Some(Message::Binary(payload))),
            _ => Err(io_error("websocket data message used unsupported opcode")),
        }
    }

    fn inflate_message(&mut self, payload: &[u8]) -> Result<Vec<u8>, tungstenite::Error> {
        let mut input = Vec::with_capacity(payload.len() + DEFLATE_TAIL.len());
        input.extend_from_slice(payload);
        input.extend_from_slice(DEFLATE_TAIL);
        let base_in = self.server_decompress.total_in();
        let initial_cap = payload
            .len()
            .saturating_mul(4)
            .clamp(READ_BUFFER_BYTES, MAX_WEBSOCKET_MESSAGE_BYTES);
        let mut output = Vec::with_capacity(initial_cap);
        let mut chunk = [0_u8; READ_BUFFER_BYTES];
        loop {
            let input_offset = usize::try_from(self.server_decompress.total_in() - base_in)
                .map_err(|_| io_error("websocket deflate input counter overflow"))?;
            let before_in = self.server_decompress.total_in();
            let before_out = self.server_decompress.total_out();
            let status = self
                .server_decompress
                .decompress(&input[input_offset..], &mut chunk, FlushDecompress::Sync)
                .map_err(|error| {
                    io_error(format!(
                        "websocket permessage-deflate decode failed: {error}"
                    ))
                })?;
            let consumed = usize::try_from(self.server_decompress.total_in() - base_in)
                .map_err(|_| io_error("websocket deflate input counter overflow"))?;
            let produced = usize::try_from(self.server_decompress.total_out() - before_out)
                .map_err(|_| io_error("websocket deflate output counter overflow"))?;
            if produced > 0 {
                let new_len = output
                    .len()
                    .checked_add(produced)
                    .ok_or_else(|| io_error("websocket inflated message length overflow"))?;
                if new_len > MAX_WEBSOCKET_MESSAGE_BYTES {
                    return Err(tungstenite::Error::Capacity(
                        tungstenite::error::CapacityError::MessageTooLong {
                            size: new_len,
                            max_size: MAX_WEBSOCKET_MESSAGE_BYTES,
                        },
                    ));
                }
                output
                    .try_reserve(produced)
                    .map_err(|_| io_error("websocket inflated message exceeded memory limit"))?;
                output.extend_from_slice(&chunk[..produced]);
            }
            let all_input_consumed = consumed >= input.len();

            if status == Status::StreamEnd || (all_input_consumed && produced < chunk.len()) {
                break;
            }
            if self.server_decompress.total_in() == before_in && produced == 0 {
                if all_input_consumed && status == Status::BufError {
                    break;
                }
                return Err(io_error(
                    "websocket permessage-deflate decode made no progress",
                ));
            }
        }
        if self.config.server_no_context_takeover {
            self.server_decompress.reset(false);
        }
        Ok(output)
    }

    fn deflate_message(&mut self, payload: &[u8]) -> Result<Vec<u8>, tungstenite::Error> {
        if payload.is_empty() {
            // RFC 7692's empty uncompressed block with the four-byte tail elided.
            if self.config.client_no_context_takeover {
                self.client_compress.reset();
            }
            return Ok(vec![0x00]);
        }
        self.deflate_fragment(payload, true)
    }

    fn deflate_fragment(
        &mut self,
        payload: &[u8],
        finished: bool,
    ) -> Result<Vec<u8>, tungstenite::Error> {
        // Feed without flushing across fragments, then Sync only at the end of the message.
        const REQUIRED_OUTPUT_SPACE: usize = 4096;
        let base_in = self.client_compress.total_in();
        let mut output = Vec::new();
        loop {
            output.reserve(REQUIRED_OUTPUT_SPACE);
            let input_offset = self
                .client_compress
                .total_in()
                .checked_sub(base_in)
                .ok_or_else(|| io_error("websocket deflate input counter regressed"))?;
            let input_offset = usize::try_from(input_offset)
                .map_err(|_| io_error("websocket deflate input counter overflow"))?;
            let remaining = payload
                .get(input_offset..)
                .ok_or_else(|| io_error("websocket deflate consumed beyond message input"))?;
            let before_in = self.client_compress.total_in();
            let before_out = self.client_compress.total_out();
            let status = self
                .client_compress
                .compress_vec(remaining, &mut output, FlushCompress::None)
                .map_err(|error| {
                    io_error(format!(
                        "websocket permessage-deflate encode failed: {error}"
                    ))
                })?;
            match status {
                Status::BufError if self.client_compress.total_in() == before_in => break,
                Status::StreamEnd => break,
                _ => {
                    if self.client_compress.total_in() == before_in
                        && self.client_compress.total_out() == before_out
                    {
                        return Err(io_error(
                            "websocket permessage-deflate encode made no progress",
                        ));
                    }
                }
            }
        }
        let consumed = self
            .client_compress
            .total_in()
            .checked_sub(base_in)
            .ok_or_else(|| io_error("websocket deflate input counter regressed"))?;
        let consumed = usize::try_from(consumed)
            .map_err(|_| io_error("websocket deflate input counter overflow"))?;
        if consumed != payload.len() {
            return Err(io_error(
                "websocket deflate did not consume the complete message",
            ));
        }
        if !finished {
            return Ok(output);
        }
        loop {
            output.reserve(REQUIRED_OUTPUT_SPACE);
            let before_in = self.client_compress.total_in();
            let before_out = self.client_compress.total_out();
            self.client_compress
                .compress_vec(&[], &mut output, FlushCompress::Sync)
                .map_err(|error| {
                    io_error(format!(
                        "websocket permessage-deflate encode failed: {error}"
                    ))
                })?;
            if self.client_compress.total_in() != before_in {
                return Err(io_error(
                    "websocket deflate flush changed the input counter",
                ));
            }
            // Z_SYNC_FLUSH is complete once output space remains. Repeating a
            // completed flush can emit another empty block on some backends.
            if self.client_compress.total_out() == before_out || output.len() < output.capacity() {
                break;
            }
        }
        if !output.ends_with(DEFLATE_TAIL) {
            return Err(io_error(
                "websocket deflate flush is missing the RFC 7692 tail",
            ));
        }
        output.truncate(output.len() - DEFLATE_TAIL.len());
        if self.config.client_no_context_takeover {
            self.client_compress.reset();
        }
        Ok(output)
    }

    fn queue_message(&mut self, message: Message) -> Result<(), tungstenite::Error> {
        if self.closed {
            return Err(tungstenite::Error::AlreadyClosed);
        }
        let frame = match message {
            Message::Text(text) => {
                let payload = self.deflate_message(text.as_bytes())?;
                encode_frame(0x1, payload, true, true, true)?
            }
            Message::Binary(bytes) => {
                let payload = self.deflate_message(&bytes)?;
                encode_frame(0x2, payload, true, true, true)?
            }
            Message::Ping(bytes) => encode_control_frame(0x9, bytes)?,
            Message::Pong(bytes) => encode_control_frame(0xA, bytes)?,
            Message::Close(frame) => {
                self.closed = true;
                let payload = close_payload(frame);
                encode_control_frame(0x8, payload)?
            }
            Message::Frame(frame) => {
                let header = frame.header();
                let opcode = u8::from(header.opcode);
                let finished = header.is_final;
                let first = opcode != 0;
                let payload = frame.into_data();
                if opcode & 0x8 != 0 {
                    if opcode == 0x8 {
                        self.closed = true;
                    }
                    encode_control_frame(opcode, payload)?
                } else {
                    let payload = if first && finished {
                        self.deflate_message(&payload)?
                    } else {
                        self.deflate_fragment(&payload, finished)?
                    };
                    encode_frame(opcode, payload, finished, first, true)?
                }
            }
        };
        self.write_buffer = frame;
        Ok(())
    }
}

impl<S> Stream for PerMessageDeflateWebSocketStream<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    type Item = Result<Message, tungstenite::Error>;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        loop {
            if let Some(message) = this.incoming_messages.pop_front() {
                return Poll::Ready(Some(Ok(message)));
            }
            match this.read_next_message() {
                Ok(Some(message)) => return Poll::Ready(Some(Ok(message))),
                Ok(None) => {}
                Err(error) => return Poll::Ready(Some(Err(error))),
            }
            let mut chunk = [0_u8; READ_BUFFER_BYTES];
            let mut read_buffer = ReadBuf::new(&mut chunk);
            match ready!(Pin::new(&mut this.io).poll_read(context, &mut read_buffer)) {
                Ok(()) => {
                    let filled = read_buffer.filled();
                    if filled.is_empty() {
                        return Poll::Ready(None);
                    }
                    this.read_buffer.extend_from_slice(filled);
                }
                Err(error) => return Poll::Ready(Some(Err(error.into()))),
            }
        }
    }
}

impl<S> Sink<Message> for PerMessageDeflateWebSocketStream<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    type Error = tungstenite::Error;

    fn poll_ready(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Result<(), Self::Error>> {
        self.poll_drain_write(context)
    }

    fn start_send(self: Pin<&mut Self>, item: Message) -> Result<(), Self::Error> {
        let this = self.get_mut();
        if this.write_position < this.write_buffer.len() {
            return Err(io_error("websocket write buffer is not ready"));
        }
        this.queue_message(item)
    }

    fn poll_flush(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Result<(), Self::Error>> {
        self.poll_drain_write(context)
    }

    fn poll_close(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Result<(), Self::Error>> {
        if !self.closed && self.write_buffer.is_empty() {
            self.as_mut().queue_message(Message::Close(None))?;
        }
        ready!(self.as_mut().poll_drain_write(context))?;
        ready!(Pin::new(&mut self.get_mut().io).poll_shutdown(context))?;
        Poll::Ready(Ok(()))
    }
}

struct WebSocketFrame {
    fin: bool,
    rsv1: bool,
    rsv2: bool,
    rsv3: bool,
    opcode: u8,
    payload: Vec<u8>,
}

struct PartialMessage {
    opcode: u8,
    compressed: bool,
    payload: Vec<u8>,
}

fn validate_control_frame(frame: &WebSocketFrame) -> Result<(), tungstenite::Error> {
    if !frame.fin {
        return Err(io_error("websocket control frame must not be fragmented"));
    }
    if frame.rsv1 {
        return Err(io_error("websocket control frame must not set RSV1"));
    }
    if frame.payload.len() > 125 {
        return Err(io_error(
            "websocket control frame payload exceeded 125 bytes",
        ));
    }
    Ok(())
}

fn encode_control_frame(opcode: u8, payload: Vec<u8>) -> Result<Vec<u8>, tungstenite::Error> {
    if payload.len() > 125 {
        return Err(io_error(
            "websocket control frame payload exceeded 125 bytes",
        ));
    }
    encode_frame(opcode, payload, true, false, true)
}

fn encode_frame(
    opcode: u8,
    mut payload: Vec<u8>,
    fin: bool,
    rsv1: bool,
    masked: bool,
) -> Result<Vec<u8>, tungstenite::Error> {
    let mut first = opcode & 0x0f;
    if fin {
        first |= 0x80;
    }
    if rsv1 {
        first |= 0x40;
    }
    let mut frame = Vec::with_capacity(14);
    frame.push(first);
    let mask_bit = if masked { 0x80 } else { 0 };
    if payload.len() < 126 {
        frame.push(mask_bit | payload.len() as u8);
    } else if payload.len() <= usize::from(u16::MAX) {
        frame.push(mask_bit | 126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        let length = u64::try_from(payload.len())
            .map_err(|_| io_error("websocket frame payload length overflow"))?;
        frame.push(mask_bit | 127);
        frame.extend_from_slice(&length.to_be_bytes());
    }
    if masked {
        let mut mask_key = [0_u8; 4];
        rand::thread_rng().fill_bytes(&mut mask_key);
        frame.extend_from_slice(&mask_key);
    }
    let header_len = frame.len();
    let payload_len = payload.len();
    payload.resize(payload_len + header_len, 0);
    payload.copy_within(..payload_len, header_len);
    payload[..header_len].copy_from_slice(&frame);
    if masked {
        let mask_key: [u8; 4] = frame[header_len - 4..].try_into().expect("frame mask");
        apply_mask(&mut payload[header_len..], mask_key);
    }
    Ok(payload)
}

fn close_payload(frame: Option<tungstenite::protocol::CloseFrame<'static>>) -> Vec<u8> {
    let Some(frame) = frame else {
        return Vec::new();
    };
    let code = u16::from(frame.code);
    let mut payload = Vec::with_capacity(2 + frame.reason.len());
    payload.extend_from_slice(&code.to_be_bytes());
    payload.extend_from_slice(frame.reason.as_bytes());
    payload
}

fn apply_mask(payload: &mut [u8], mask_key: [u8; 4]) {
    for (index, byte) in payload.iter_mut().enumerate() {
        *byte ^= mask_key[index % 4];
    }
}

fn io_error(reason: impl Into<String>) -> tungstenite::Error {
    tungstenite::Error::Io(io::Error::new(io::ErrorKind::InvalidData, reason.into()))
}
