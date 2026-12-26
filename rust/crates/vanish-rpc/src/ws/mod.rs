//! A WebSocket (RFC 6455) over any byte stream, with `permessage-deflate`. The maintained Rust
//! WebSocket crates lack that extension, which the server enables, so the framing lives here.

mod deflate;
mod frame;
mod handshake;
mod pictures;

use bytes::{Buf, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf};

use deflate::{Compressor, Decompressor, InflateError, Params};

pub use handshake::{HandshakeError, Upgrade, UpgradeRequest, accept, connect};
pub use pictures::PictureWindow;

/// The largest message a server accepts, the default of the `ws` package.
pub const MAX_MESSAGE_BYTES: usize = 100 * 1024 * 1024;
const READ_CHUNK: usize = 8 * 1024;
/// How much is reserved for a long frame before its bytes arrive.
const MAX_READ_AHEAD: usize = 1024 * 1024;
/// A control frame carries 125 bytes, two of them the code.
const MAX_CLOSE_REASON: usize = 123;
/// Buffers that grew past this are given back instead of kept for the connection's lifetime.
const KEPT_CAPACITY: usize = 64 * 1024;

/// Whether to negotiate `permessage-deflate`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Compression {
    /// Offer it as a client, accept it as a server.
    #[default]
    Deflate,
    /// Send and expect uncompressed messages. For a client on the same machine.
    Off,
}

/// Close codes this crate sends.
pub mod close_code {
    /// Nothing is wrong; the side that sends it is done.
    pub const NORMAL: u16 = 1000;
    /// The server is shutting down, or gave up on a confused client.
    pub const GOING_AWAY: u16 = 1001;
    /// The peer broke the protocol.
    pub const PROTOCOL: u16 = 1002;
    /// A text message was not UTF-8, or compressed data was corrupt.
    pub const INVALID_DATA: u16 = 1007;
    /// A message was longer than allowed.
    pub const TOO_LONG: u16 = 1009;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Client,
    Server,
}

/// An upgraded connection, ready to carry RPC.
#[derive(Debug)]
pub struct WebSocket<S> {
    io: S,
    role: Role,
    deflate: Option<Params>,
    /// Bytes read past the upgrade.
    pub(crate) read_ahead: BytesMut,
    max_message: usize,
}

impl<S> WebSocket<S> {
    /// The server's end of a stream an HTTP stack upgraded after answering with `upgrade`.
    #[must_use]
    pub fn server(io: S, upgrade: &Upgrade) -> Self {
        Self::new(io, Role::Server, upgrade.deflate, BytesMut::new())
    }

    pub(crate) fn new(io: S, role: Role, deflate: Option<Params>, read_ahead: BytesMut) -> Self {
        Self {
            io,
            role,
            deflate,
            read_ahead,
            max_message: MAX_MESSAGE_BYTES,
        }
    }

    /// Sets the longest message to accept. A longer one closes the connection with 1009.
    #[must_use]
    pub fn max_message_bytes(mut self, bytes: usize) -> Self {
        self.max_message = bytes;
        self
    }

    /// Both ends, for a protocol other than the RPC of this crate.
    pub fn split(self) -> (Reader<ReadHalf<S>>, Writer<WriteHalf<S>>)
    where
        S: AsyncRead + AsyncWrite,
    {
        let (read, write) = tokio::io::split(self.io);
        let (compressor, decompressor) = self
            .deflate
            .map(|params| params.codecs(self.role == Role::Server))
            .unzip();
        (
            Reader {
                io: read,
                buf: self.read_ahead,
                role: self.role,
                decompressor,
                partial: None,
                max_message: self.max_message,
            },
            Writer {
                io: write,
                out: BytesMut::new(),
                role: self.role,
                compressor,
                scratch: Vec::new(),
                mask_rng: None,
            },
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong,
    Close(Option<(u16, String)>),
}

#[derive(Debug)]
pub enum ReadError {
    /// The stream ended or failed without a close frame.
    Lost(String),
    /// The peer broke the protocol; close with `code`.
    Protocol { code: u16, reason: &'static str },
}

fn violation(reason: &'static str) -> ReadError {
    ReadError::Protocol {
        code: close_code::PROTOCOL,
        reason,
    }
}

#[derive(Debug)]
struct Partial {
    opcode: u8,
    compressed: bool,
    data: Vec<u8>,
}

/// Reads messages. Answering a ping is up to whoever reads it.
pub struct Reader<R> {
    io: R,
    buf: BytesMut,
    role: Role,
    decompressor: Option<Decompressor>,
    /// The fragments of a message that is not complete yet.
    partial: Option<Partial>,
    max_message: usize,
}

impl<R: AsyncRead + Unpin> Reader<R> {
    /// The next message. Safe to cancel: everything read so far is kept.
    pub async fn next(&mut self) -> Result<Message, ReadError> {
        loop {
            if let Some(message) = self.parse()? {
                return Ok(message);
            }
            if self.buf.capacity() - self.buf.len() < 1024 {
                self.buf.reserve(READ_CHUNK);
            }
            match self.io.read_buf(&mut self.buf).await {
                Ok(0) => return Err(ReadError::Lost("connection closed".to_owned())),
                Ok(_) => {}
                Err(error) => return Err(ReadError::Lost(error.to_string())),
            }
        }
    }

    /// A message from what is buffered.
    fn parse(&mut self) -> Result<Option<Message>, ReadError> {
        loop {
            let Some((header, head)) = frame::parse(&self.buf).map_err(violation)? else {
                return Ok(None);
            };
            if header.mask.is_some() != (self.role == Role::Server) {
                return Err(violation("wrong masking"));
            }
            let held = self
                .partial
                .as_ref()
                .map_or(0, |partial| partial.data.len());
            let len = usize::try_from(header.len)
                .ok()
                .filter(|len| *len <= self.max_message.saturating_sub(held))
                .ok_or(ReadError::Protocol {
                    code: close_code::TOO_LONG,
                    reason: "message too long",
                })?;
            let end = head + len;
            if self.buf.len() < end {
                // Not the whole length at once: the peer only claims it so far.
                let missing = end - self.buf.len();
                self.buf.reserve(missing.min(MAX_READ_AHEAD));
                return Ok(None);
            }
            if let Some(key) = header.mask {
                frame::apply_mask(&mut self.buf[head..end], key);
            }
            let result = match header.opcode {
                frame::PING => Ok(Some(Message::Ping(self.buf[head..end].to_vec()))),
                frame::PONG => Ok(Some(Message::Pong)),
                frame::CLOSE => parse_close(&self.buf[head..end]).map(Some),
                frame::CONTINUATION => {
                    let Some(mut partial) = self.partial.take() else {
                        return Err(violation("nothing to continue"));
                    };
                    if header.compressed {
                        return Err(violation("compressed continuation"));
                    }
                    partial.data.extend_from_slice(&self.buf[head..end]);
                    self.advance_frame(end, len);
                    if !header.fin {
                        self.partial = Some(partial);
                        continue;
                    }
                    return self
                        .complete_owned(partial.opcode, partial.compressed, partial.data)
                        .map(Some);
                }
                opcode => {
                    if self.partial.is_some() {
                        return Err(violation("message interrupted"));
                    }
                    if header.compressed && self.decompressor.is_none() {
                        return Err(violation("compression was not negotiated"));
                    }
                    if !header.fin {
                        let data = self.buf[head..end].to_vec();
                        self.advance_frame(end, len);
                        self.partial = Some(Partial {
                            opcode,
                            compressed: header.compressed,
                            data,
                        });
                        continue;
                    }
                    complete_slice(
                        &mut self.decompressor,
                        self.max_message,
                        opcode,
                        header.compressed,
                        &self.buf[head..end],
                    )
                    .map(Some)
                }
            };
            self.advance_frame(end, len);
            return result;
        }
    }

    fn advance_frame(&mut self, consumed: usize, len: usize) {
        self.buf.advance(consumed);
        if len > KEPT_CAPACITY {
            self.buf = if self.buf.is_empty() {
                BytesMut::new()
            } else {
                BytesMut::from(&self.buf[..])
            };
        }
    }

    fn complete_owned(
        &mut self,
        opcode: u8,
        compressed: bool,
        data: Vec<u8>,
    ) -> Result<Message, ReadError> {
        let data = match &mut self.decompressor {
            Some(decompressor) if compressed => decompressor
                .decompress(&data, self.max_message)
                .map_err(inflate_error)?,
            _ => data,
        };
        finish_message(opcode, data)
    }
}

fn inflate_error(error: InflateError) -> ReadError {
    match error {
        InflateError::TooLong => ReadError::Protocol {
            code: close_code::TOO_LONG,
            reason: "message too long",
        },
        InflateError::Corrupt => ReadError::Protocol {
            code: close_code::INVALID_DATA,
            reason: "corrupt compressed data",
        },
    }
}

fn finish_message(opcode: u8, data: Vec<u8>) -> Result<Message, ReadError> {
    if opcode == frame::BINARY {
        return Ok(Message::Binary(data));
    }
    String::from_utf8(data)
        .map(Message::Text)
        .map_err(|_| ReadError::Protocol {
            code: close_code::INVALID_DATA,
            reason: "text is not UTF-8",
        })
}

fn complete_slice(
    decompressor: &mut Option<Decompressor>,
    max_message: usize,
    opcode: u8,
    compressed: bool,
    payload: &[u8],
) -> Result<Message, ReadError> {
    if let Some(decompressor) = decompressor.as_mut()
        && compressed
    {
        let data = decompressor
            .decompress(payload, max_message)
            .map_err(inflate_error)?;
        return finish_message(opcode, data);
    }
    if opcode == frame::BINARY {
        return Ok(Message::Binary(payload.to_vec()));
    }
    std::str::from_utf8(payload)
        .map(|text| Message::Text(text.to_owned()))
        .map_err(|_| ReadError::Protocol {
            code: close_code::INVALID_DATA,
            reason: "text is not UTF-8",
        })
}

fn parse_close(data: &[u8]) -> Result<Message, ReadError> {
    if data.is_empty() {
        return Ok(Message::Close(None));
    }
    let (code, reason) = data
        .split_first_chunk::<2>()
        .ok_or_else(|| violation("short close frame"))?;
    let code = u16::from_be_bytes(*code);
    if !matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999) {
        return Err(violation("invalid close code"));
    }
    let reason = String::from_utf8_lossy(reason).into_owned();
    Ok(Message::Close(Some((code, reason))))
}

const MASK_RNG_BYTES: usize = 256;

struct MaskRng {
    buf: [u8; MASK_RNG_BYTES],
    pos: usize,
}

impl MaskRng {
    fn new() -> Self {
        Self {
            buf: [0; MASK_RNG_BYTES],
            pos: MASK_RNG_BYTES,
        }
    }

    fn next(&mut self) -> std::io::Result<[u8; 4]> {
        if self.pos + 4 > MASK_RNG_BYTES {
            getrandom::fill(&mut self.buf)
                .map_err(|error| std::io::Error::other(error.to_string()))?;
            self.pos = 0;
        }
        let key = [
            self.buf[self.pos],
            self.buf[self.pos + 1],
            self.buf[self.pos + 2],
            self.buf[self.pos + 3],
        ];
        self.pos += 4;
        Ok(key)
    }
}

/// Buffers messages until [`Writer::flush`].
pub struct Writer<W> {
    io: W,
    /// Frames not yet written.
    out: BytesMut,
    role: Role,
    compressor: Option<Compressor>,
    scratch: Vec<u8>,
    /// Batched random masking keys, allocated only for client writers.
    mask_rng: Option<Box<MaskRng>>,
}

impl<W: AsyncWrite + Unpin> Writer<W> {
    fn next_mask(&mut self) -> std::io::Result<Option<[u8; 4]>> {
        if self.role == Role::Client {
            let rng = self
                .mask_rng
                .get_or_insert_with(|| Box::new(MaskRng::new()));
            rng.next().map(Some)
        } else {
            Ok(None)
        }
    }

    fn push(&mut self, opcode: u8, compressed: bool, payload: &[u8]) -> std::io::Result<()> {
        let mask = self.next_mask()?;
        frame::write(&mut self.out, opcode, compressed, payload, mask);
        Ok(())
    }

    /// Buffers a text message. With `Compression::Off`, or without the extension, it goes as is.
    pub fn push_text(&mut self, text: &str, compression: Compression) -> std::io::Result<()> {
        self.push_text_parts("", text, compression)
    }

    /// Buffers a text message consisting of `prefix` followed by `text`, avoiding concatenation.
    pub(crate) fn push_text_parts(
        &mut self,
        prefix: &str,
        text: &str,
        compression: Compression,
    ) -> std::io::Result<()> {
        let empty = prefix.is_empty() && text.is_empty();
        match &mut self.compressor {
            // An empty message has no deflate form worth sending.
            Some(compressor) if compression == Compression::Deflate && !empty => {
                let mut scratch = std::mem::take(&mut self.scratch);
                scratch.clear();
                compressor.compress_parts(prefix.as_bytes(), text.as_bytes(), &mut scratch)?;
                let mask = self.next_mask()?;
                frame::write(&mut self.out, frame::TEXT, true, &scratch, mask);
                if scratch.capacity() <= KEPT_CAPACITY {
                    self.scratch = scratch;
                }
                Ok(())
            }
            _ => {
                let mask = self.next_mask()?;
                frame::write_parts(
                    &mut self.out,
                    frame::TEXT,
                    false,
                    prefix.as_bytes(),
                    text.as_bytes(),
                    mask,
                );
                Ok(())
            }
        }
    }

    /// Buffers a binary message, never compressed.
    pub fn push_binary(&mut self, data: &[u8]) -> std::io::Result<()> {
        self.push(frame::BINARY, false, data)
    }

    pub fn push_ping(&mut self) -> std::io::Result<()> {
        self.push(frame::PING, false, &[])
    }

    pub fn push_pong(&mut self, payload: &[u8]) -> std::io::Result<()> {
        self.push(frame::PONG, false, payload)
    }

    /// Buffers a close frame. `None` sends no status.
    pub fn push_close(&mut self, code: Option<u16>) -> std::io::Result<()> {
        match code {
            Some(code) => self.push(frame::CLOSE, false, &code.to_be_bytes()),
            None => self.push(frame::CLOSE, false, &[]),
        }
    }

    /// Buffers a close frame that says why. A reason that does not fit is left out.
    pub fn push_close_reason(&mut self, code: u16, reason: &str) -> std::io::Result<()> {
        let mut payload = code.to_be_bytes().to_vec();
        if reason.len() <= MAX_CLOSE_REASON {
            payload.extend_from_slice(reason.as_bytes());
        }
        self.push(frame::CLOSE, false, &payload)
    }

    pub(crate) fn buffered(&self) -> usize {
        self.out.len()
    }

    /// Writes what is buffered. Safe to cancel: the rest goes out with the next call.
    pub async fn flush(&mut self) -> std::io::Result<()> {
        self.io.write_all_buf(&mut self.out).await?;
        self.io.flush().await?;
        if self.out.capacity() > KEPT_CAPACITY {
            self.out = BytesMut::new();
        }
        Ok(())
    }

    /// Frees the compressor of an idle connection.
    pub(crate) fn release_compressor(&mut self) {
        if let Some(compressor) = &mut self.compressor {
            compressor.release();
            self.scratch = Vec::new();
            self.out = BytesMut::new();
        }
    }

    pub(crate) fn holds_compressor(&self) -> bool {
        self.compressor
            .as_ref()
            .is_some_and(Compressor::is_allocated)
    }

    pub async fn shutdown(&mut self) -> std::io::Result<()> {
        self.io.shutdown().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes captured between a `ws` client and a `ws` server with the server's settings,
    /// which keep the compression context across messages.
    #[tokio::test]
    async fn reads_what_the_ws_package_compresses() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/deflate.json")).unwrap();
        let messages = fixture["messages"].as_array().unwrap();
        for (from, role) in [("client", Role::Server), ("server", Role::Client)] {
            use base64::Engine as _;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(fixture[from].as_str().unwrap())
                .unwrap();
            let head = bytes.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
            let socket = WebSocket::new(
                tokio::io::join(&bytes[head..], tokio::io::sink()),
                role,
                Some(Params::default()),
                BytesMut::new(),
            );
            let (mut reader, _) = socket.split();
            for expected in messages {
                let got = reader.next().await.unwrap();
                assert_eq!(
                    got,
                    Message::Text(expected.as_str().unwrap().to_owned()),
                    "{from}"
                );
            }
            let close = reader.next().await.unwrap();
            assert!(
                matches!(close, Message::Close(Some((1000, _)))),
                "{close:?}"
            );
        }
    }
}
