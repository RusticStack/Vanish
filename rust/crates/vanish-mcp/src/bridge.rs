//! The program `vanish mcp-bridge`: MCP over stdin and stdout for a server that listens on a Unix
//! socket only, as on a computer reached over SSH. Every message goes to `/mcp` as it is.

use std::io;
use std::sync::Arc;

use bytes::Bytes;
use http::{Request, StatusCode, header};
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader};
use tokio::sync::Mutex;
use tokio::task::JoinSet;
use vanish_core::sessions::mcp::{DIRECT, PROXY};

use crate::ids::uuid;
use crate::protocol::{DIRECT_HEADER, EXPOSURE_HEADER, SESSION_HEADER};

/// What a session is told in one answer stays far below this.
const MAX_ANSWER_BYTES: usize = 64 * 1024 * 1024;

/// What every message carries.
pub struct Letterhead {
    /// The token of the chat.
    pub token: String,
    /// The value of `VANISH_MCP_EXPOSURE`.
    pub exposure: Option<String>,
    /// Tells this program's requests from those of another one in the same chat.
    session: String,
}

impl Letterhead {
    #[must_use]
    pub fn new(token: String, exposure: Option<String>) -> Self {
        Self {
            token,
            exposure,
            session: uuid(),
        }
    }
}

type Failed = Box<dyn std::error::Error + Send + Sync>;

/// Safe SWAR search for LF (`\n`).
#[optimize(speed)]
fn find_newline(bytes: &[u8]) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    const MASK: u64 = (b'\n' as u64) * LO;
    let (chunks, tail) = bytes.as_chunks::<8>();
    let mut offset = 0usize;
    for chunk in chunks {
        let word = u64::from_ne_bytes(*chunk);
        let x = word ^ MASK;
        if x.wrapping_sub(LO) & !x & HI != 0 {
            for (i, &b) in chunk.iter().enumerate() {
                if b == b'\n' {
                    return Some(offset + i);
                }
            }
        }
        offset += 8;
    }
    for (i, &b) in tail.iter().enumerate() {
        if b == b'\n' {
            return Some(offset + i);
        }
    }
    None
}

struct Output<W>(Mutex<W>);

impl<W: AsyncWrite + Unpin> Output<W> {
    async fn message(&self, message: &[u8]) -> io::Result<()> {
        let mut output = self.0.lock().await;
        output.write_all(message).await?;
        output.write_all(b"\n").await?;
        output.flush().await
    }

    /// The events of a stream, each as soon as it is there.
    async fn events(
        &self,
        body: impl hyper::body::Body<Data = Bytes, Error = hyper::Error>,
    ) -> Result<(), Failed> {
        let mut body = std::pin::pin!(body);
        let mut rest: Vec<u8> = Vec::new();
        let mut searched = 0usize;
        while let Some(frame) = body.frame().await {
            let Ok(data) = frame?.into_data() else {
                continue;
            };
            rest.extend_from_slice(&data);
            let mut start = 0;
            while let Some(rel) = rest.get(searched..).and_then(find_newline) {
                let end = searched + rel;
                if let Some(event) = rest[start..end].strip_prefix(b"data:") {
                    self.message(event.trim_ascii()).await?;
                }
                start = end + 1;
                searched = start;
            }
            if start > 0 {
                rest.drain(..start);
            }
            searched = rest.len();
        }
        Ok(())
    }
}

async fn pass<W: AsyncWrite + Unpin>(
    socket: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    letterhead: &Letterhead,
    message: Bytes,
    output: &Output<W>,
) -> Result<(), Failed> {
    let (mut sender, connection) = http1::handshake(TokioIo::new(socket)).await?;
    let mut request = Request::post("/mcp")
        .header(header::HOST, "localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", letterhead.token),
        )
        .header(vanish_http::APP_HEADER, "agent")
        .header(SESSION_HEADER, &letterhead.session);
    request = match letterhead.exposure.as_deref() {
        Some(DIRECT) => request.header(DIRECT_HEADER, "1"),
        Some(PROXY) => request.header(EXPOSURE_HEADER, "deferred-proxy"),
        _ => request,
    };
    let request = request.body(Full::new(message))?;
    let answer = async {
        let response = sender.send_request(request).await?;
        let (parts, body) = response.into_parts();
        let kind = parts.headers.get(header::CONTENT_TYPE);
        if kind.is_some_and(|kind| kind.as_bytes().starts_with(b"text/event-stream")) {
            return output.events(body).await;
        }
        let body = Limited::new(body, MAX_ANSWER_BYTES)
            .collect()
            .await?
            .to_bytes();
        if serde_json::from_slice::<Value>(&body)
            .is_ok_and(|answer| answer.get("jsonrpc").is_some())
        {
            return Ok(output.message(&body).await?);
        }
        match parts.status {
            StatusCode::ACCEPTED => Ok(()),
            StatusCode::UNAUTHORIZED => {
                Err("Vanish was started again since; this session ends with the turn.".into())
            }
            status => Err(format!("Vanish answered with status {status}.").into()),
        }
    };
    // Its end shows in the answer, which may still have a part to read.
    let connected = async {
        let _ = connection.await;
        std::future::pending::<()>().await;
    };
    // Dropping the connection tells the server that nobody waits any more.
    tokio::select! {
        answer = answer => answer,
        () = connected => Ok(()),
    }
}

/// Passes messages on until the input ends. Whoever still waits for an answer then is gone.
///
/// # Errors
/// When the input or the output breaks.
pub async fn pass_on<S, C, F>(
    connect: C,
    letterhead: Letterhead,
    input: impl AsyncRead + Unpin,
    output: impl AsyncWrite + Unpin + Send + 'static,
) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    C: Fn() -> F,
    F: Future<Output = io::Result<S>>,
{
    let (letterhead, output) = (Arc::new(letterhead), Arc::new(Output(Mutex::new(output))));
    let mut lines = BufReader::new(input).lines();
    let mut calls = JoinSet::new();
    while let Some(line) = lines.next_line().await? {
        while calls.try_join_next().is_some() {}
        if line.trim().is_empty() {
            continue;
        }
        let socket = connect().await;
        let (letterhead, output) = (Arc::clone(&letterhead), Arc::clone(&output));
        calls.spawn(async move {
            let id = serde_json::from_str::<Value>(&line)
                .ok()
                .and_then(|message| message.get("id").cloned());
            let passed = match socket {
                Ok(socket) => pass(socket, &letterhead, line.into(), &output).await,
                Err(error) => Err(format!("Vanish cannot be reached: {error}").into()),
            };
            if let (Err(error), Some(id)) = (passed, id) {
                let error = json!({ "code": -32000, "message": error.to_string() });
                let answer = json!({ "jsonrpc": "2.0", "id": id, "error": error });
                let _ = output.message(answer.to_string().as_bytes()).await;
            }
        });
    }
    Ok(())
}

/// The whole program, on the socket and with the token its environment names.
///
/// # Errors
/// When the environment names none, or the input or the output breaks.
#[cfg(unix)]
pub async fn run() -> io::Result<()> {
    use vanish_core::sessions::mcp::{EXPOSURE_VARIABLE, SOCKET_VARIABLE, TOKEN_VARIABLE};

    let named = |name: &str| {
        std::env::var(name).map_err(|_| io::Error::other(format!("{name} is not set")))
    };
    let (socket, token) = (named(SOCKET_VARIABLE)?, named(TOKEN_VARIABLE)?);
    let letterhead = Letterhead::new(token, std::env::var(EXPOSURE_VARIABLE).ok());
    let connect = || tokio::net::UnixStream::connect(&socket);
    pass_on(connect, letterhead, tokio::io::stdin(), tokio::io::stdout()).await
}
