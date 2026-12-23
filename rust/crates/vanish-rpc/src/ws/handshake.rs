//! The HTTP/1.1 upgrade, for both sides.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::BytesMut;
use sha1::{Digest, Sha1};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use super::deflate::{CLIENT_OFFER, Params};
use super::{Compression, Role, WebSocket};

/// Longest request or response head accepted.
const MAX_HEAD: usize = 16 * 1024;

/// Why a connection could not be upgraded.
#[derive(Debug, thiserror::Error)]
pub enum HandshakeError {
    /// The connection failed.
    #[error("websocket upgrade failed: {0}")]
    Io(#[from] std::io::Error),
    /// The server answered with something other than `101`.
    #[error("server refused the websocket upgrade with status {status}")]
    Refused {
        /// The HTTP status, such as 401 or 426.
        status: u16,
    },
    /// The request or response is not a WebSocket upgrade.
    #[error("invalid websocket upgrade: {0}")]
    Invalid(&'static str),
}

impl From<getrandom::Error> for HandshakeError {
    fn from(error: getrandom::Error) -> Self {
        Self::Io(std::io::Error::other(error.to_string()))
    }
}

fn accept_key(key: &str) -> String {
    let mut hash = Sha1::new();
    hash.update(key.as_bytes());
    hash.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    STANDARD.encode(hash.finalize())
}

/// What a server adds to its `101 Switching Protocols` answer.
#[derive(Debug)]
pub struct Upgrade {
    /// Every header of the answer, including `upgrade` and `connection`.
    pub headers: Vec<(&'static str, String)>,
    pub(super) deflate: Option<Params>,
}

impl Upgrade {
    /// Answers a client's upgrade request, for a server that has its own HTTP stack. Pass the
    /// upgraded stream and this to [`WebSocket::server`].
    ///
    /// `key` is `Sec-WebSocket-Key` and `extensions` is `Sec-WebSocket-Extensions`, joined with
    /// commas if it was repeated. The caller checks the method, `Upgrade`, `Connection` and
    /// version headers, as its HTTP stack does for any upgrade.
    ///
    /// # Errors
    ///
    /// [`HandshakeError::Invalid`] when the key or the extension header is malformed; answer 400.
    pub fn accept(
        key: &str,
        extensions: Option<&str>,
        compression: Compression,
    ) -> Result<Self, HandshakeError> {
        if STANDARD.decode(key).map_or(true, |bytes| bytes.len() != 16) {
            return Err(HandshakeError::Invalid("bad Sec-WebSocket-Key"));
        }
        let agreed = match extensions {
            Some(header) if compression == Compression::Deflate => Params::accept_offer(header)
                .map_err(|_| HandshakeError::Invalid("bad Sec-WebSocket-Extensions"))?,
            _ => None,
        };
        let mut headers = vec![
            ("upgrade", "websocket".to_owned()),
            ("connection", "Upgrade".to_owned()),
            ("sec-websocket-accept", accept_key(key)),
        ];
        let deflate = agreed.map(|(params, header)| {
            headers.push(("sec-websocket-extensions", header));
            params
        });
        Ok(Self { headers, deflate })
    }
}

/// The request that asked for the upgrade.
#[derive(Debug)]
pub struct UpgradeRequest {
    /// The request target, such as `/ws?frameParts=1`.
    pub target: String,
    /// Header names in lower case with their values.
    pub headers: Vec<(String, String)>,
}

impl UpgradeRequest {
    /// The first value of the header named `name`, given in lower case.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find_map(|(key, value)| (key == name).then_some(value.as_str()))
    }

    /// The query of the target, without the `?`.
    #[must_use]
    pub fn query(&self) -> &str {
        self.target.split_once('?').map_or("", |(_, query)| query)
    }
}

/// Reads up to the blank line that ends an HTTP head. Returns the head's size; what follows it
/// stays in the buffer.
async fn read_head<S: AsyncRead + Unpin>(
    io: &mut S,
    buf: &mut BytesMut,
) -> Result<usize, HandshakeError> {
    loop {
        if let Some(end) = buf.windows(4).position(|window| window == b"\r\n\r\n") {
            return Ok(end + 4);
        }
        if buf.len() > MAX_HEAD {
            return Err(HandshakeError::Invalid("headers too long"));
        }
        buf.reserve(1024);
        if io.read_buf(buf).await? == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
        }
    }
}

fn owned_headers(headers: &[httparse::Header<'_>]) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|header| {
            (
                header.name.to_ascii_lowercase(),
                String::from_utf8_lossy(header.value).into_owned(),
            )
        })
        .collect()
}

/// Upgrades a freshly accepted connection, for a server without an HTTP stack of its own. A
/// request that is not a WebSocket upgrade is answered with 400.
///
/// # Errors
///
/// When the connection fails or the request is not an upgrade.
pub async fn accept<S: AsyncRead + AsyncWrite + Unpin>(
    mut io: S,
    compression: Compression,
) -> Result<(UpgradeRequest, WebSocket<S>), HandshakeError> {
    let mut buf = BytesMut::new();
    let head = read_head(&mut io, &mut buf).await?;
    let head = buf.split_to(head);
    let parsed = parse_request(&head).and_then(|request| {
        let is = |name: &str, token: &str| {
            request.header(name).is_some_and(|value| {
                value
                    .split(',')
                    .any(|part| part.trim().eq_ignore_ascii_case(token))
            })
        };
        if !is("upgrade", "websocket") || !is("connection", "upgrade") {
            return Err(HandshakeError::Invalid("not a websocket upgrade"));
        }
        if !matches!(request.header("sec-websocket-version"), Some("13" | "8")) {
            return Err(HandshakeError::Invalid("unsupported websocket version"));
        }
        let extensions: Vec<&str> = request
            .headers
            .iter()
            .filter_map(|(name, value)| {
                (name == "sec-websocket-extensions").then_some(value.as_str())
            })
            .collect();
        let upgrade = Upgrade::accept(
            request.header("sec-websocket-key").unwrap_or_default(),
            (!extensions.is_empty())
                .then(|| extensions.join(", "))
                .as_deref(),
            compression,
        )?;
        Ok((request, upgrade))
    });
    let (request, upgrade) = match parsed {
        Ok(parsed) => parsed,
        Err(error) => {
            io.write_all(
                b"HTTP/1.1 400 Bad Request\r\nconnection: close\r\ncontent-length: 0\r\n\r\n",
            )
            .await?;
            return Err(error);
        }
    };
    let mut response = "HTTP/1.1 101 Switching Protocols\r\n".to_owned();
    for (name, value) in &upgrade.headers {
        response.push_str(&format!("{name}: {value}\r\n"));
    }
    response.push_str("\r\n");
    io.write_all(response.as_bytes()).await?;
    let mut socket = WebSocket::server(io, &upgrade);
    socket.read_ahead = buf;
    Ok((request, socket))
}

fn parse_request(head: &[u8]) -> Result<UpgradeRequest, HandshakeError> {
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut request = httparse::Request::new(&mut headers);
    let complete = request
        .parse(head)
        .map_err(|_| HandshakeError::Invalid("malformed request"))?
        .is_complete();
    match (complete, request.method, request.path) {
        (true, Some("GET"), Some(target)) => Ok(UpgradeRequest {
            target: target.to_owned(),
            headers: owned_headers(request.headers),
        }),
        _ => Err(HandshakeError::Invalid("not a GET request")),
    }
}

/// Upgrades a connection as a client. `authority` is the `Host` value and `target` the path and
/// query.
///
/// # Errors
///
/// When the connection fails, the server refuses, or its answer is not a valid upgrade.
pub(crate) async fn connect<S: AsyncRead + AsyncWrite + Unpin>(
    mut io: S,
    authority: &str,
    target: &str,
    headers: &[(String, String)],
    compression: Compression,
) -> Result<WebSocket<S>, HandshakeError> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce)?;
    let key = STANDARD.encode(nonce);
    let mut request = format!(
        "GET {target} HTTP/1.1\r\nHost: {authority}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\n"
    );
    if compression == Compression::Deflate {
        request.push_str(&format!("Sec-WebSocket-Extensions: {CLIENT_OFFER}\r\n"));
    }
    for (name, value) in headers {
        let breaks = |text: &str| text.contains(['\r', '\n']);
        if breaks(name) || breaks(value) {
            return Err(HandshakeError::Invalid("line break in a header"));
        }
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    io.write_all(request.as_bytes()).await?;
    io.flush().await?;

    let mut buf = BytesMut::new();
    let head = read_head(&mut io, &mut buf).await?;
    let head = buf.split_to(head);
    let mut parsed = [httparse::EMPTY_HEADER; 64];
    let mut response = httparse::Response::new(&mut parsed);
    response
        .parse(&head)
        .map_err(|_| HandshakeError::Invalid("malformed response"))?;
    let status = response.code.unwrap_or(0);
    if status != 101 {
        return Err(HandshakeError::Refused { status });
    }
    let answered = owned_headers(response.headers);
    let header = |name: &str| {
        answered
            .iter()
            .find_map(|(key, value)| (key == name).then_some(value.as_str()))
    };
    if header("sec-websocket-accept") != Some(accept_key(&key).as_str()) {
        return Err(HandshakeError::Invalid("wrong Sec-WebSocket-Accept"));
    }
    let deflate = match header("sec-websocket-extensions") {
        Some(value) if compression == Compression::Deflate => Params::accept_response(value)
            .map_err(|_| HandshakeError::Invalid("bad Sec-WebSocket-Extensions"))?,
        Some(_) => return Err(HandshakeError::Invalid("extension that was not offered")),
        None => None,
    };
    Ok(WebSocket::new(io, Role::Client, deflate, buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_the_sample_key_of_the_rfc() {
        assert_eq!(
            accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }
}
