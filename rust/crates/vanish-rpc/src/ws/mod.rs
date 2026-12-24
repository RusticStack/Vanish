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
    /// The session is over, such as after its access was revoked.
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

    /// Whether `permessage-deflate` was agreed.
    #[must_use]
    pub fn is_compressed(&self) -> bool {
        self.deflate.is_some()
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
            if self.buf.len() < head + len {
                // Not the whole length at once: the peer only claims it so far.
                let missing = head + len - self.buf.len();
                self.buf.reserve(missing.min(MAX_READ_AHEAD));
                return Ok(None);
            }
            self.buf.advance(head);
            let mut payload = self.buf.split_to(len);
            if let Some(key) = header.mask {
                frame::apply_mask(&mut payload, key);
            }
            let data = payload.to_vec();
            drop(payload);
            if len > KEPT_CAPACITY {
                self.buf = BytesMut::from(&self.buf[..]);
            }

            let (opcode, compressed, data) = match header.opcode {
                frame::PING => return Ok(Some(Message::Ping(data))),
                frame::PONG => return Ok(Some(Message::Pong)),
                frame::CLOSE => return parse_close(&data).map(Some),
                frame::CONTINUATION => {
                    let mut partial = self
                        .partial
                        .take()
                        .ok_or_else(|| violation("nothing to continue"))?;
                    if header.compressed {
                        return Err(violation("compressed continuation"));
                    }
                    partial.data.extend_from_slice(&data);
                    if !header.fin {
                        self.partial = Some(partial);
                        continue;
                    }
                    (partial.opcode, partial.compressed, partial.data)
                }
                opcode => {
                    if self.partial.is_some() {
                        return Err(violation("message interrupted"));
                    }
                    if header.compressed && self.decompressor.is_none() {
                        return Err(violation("compression was not negotiated"));
                    }
                    if !header.fin {
                        self.partial = Some(Partial {
                            opcode,
                            compressed: header.compressed,
                            data,
                        });
                        continue;
                    }
                    (opcode, header.compressed, data)
                }
            };
            return self.complete(opcode, compressed, data).map(Some);
        }
    }

    fn complete(
        &mut self,
        opcode: u8,
        compressed: bool,
        data: Vec<u8>,
    ) -> Result<Message, ReadError> {
        let data = match &mut self.decompressor {
            Some(decompressor) if compressed => decompressor
                .decompress(&data, self.max_message)
                .map_err(|error| match error {
                    InflateError::TooLong => ReadError::Protocol {
                        code: close_code::TOO_LONG,
                        reason: "message too long",
                    },
                    InflateError::Corrupt => ReadError::Protocol {
                        code: close_code::INVALID_DATA,
                        reason: "corrupt compressed data",
                    },
                })?,
            _ => data,
        };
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

/// Buffers messages until [`Writer::flush`].
pub struct Writer<W> {
    io: W,
    /// Frames not yet written.
    out: BytesMut,
    role: Role,
    compressor: Option<Compressor>,
    scratch: Vec<u8>,
}

impl<W: AsyncWrite + Unpin> Writer<W> {
    fn push(&mut self, opcode: u8, compressed: bool, payload: &[u8]) -> std::io::Result<()> {
        let mask = if self.role == Role::Client {
            let mut key = [0u8; 4];
            getrandom::fill(&mut key).map_err(|error| std::io::Error::other(error.to_string()))?;
            Some(key)
        } else {
            None
        };
        frame::write(&mut self.out, opcode, compressed, payload, mask);
        Ok(())
    }

    /// Buffers a text message. With `Compression::Off`, or without the extension, it goes as is.
    pub fn push_text(
        &mut self,
        text: &str,
        compression: Compression,
    ) -> std::io::Result<()> {
        match &mut self.compressor {
            // An empty message has no deflate form worth sending.
            Some(compressor) if compression == Compression::Deflate && !text.is_empty() => {
                let mut scratch = std::mem::take(&mut self.scratch);
                scratch.clear();
                compressor.compress(text.as_bytes(), &mut scratch)?;
                self.push(frame::TEXT, true, &scratch)?;
                if scratch.capacity() <= KEPT_CAPACITY {
                    self.scratch = scratch;
                }
                Ok(())
            }
            _ => self.push(frame::TEXT, false, text.as_bytes()),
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
