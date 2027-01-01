//! Newline-delimited JSON-RPC 2.0 over the agent's pipes.

use std::io;

use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use crate::error::Error;

/// Longest protocol line the client will buffer.
pub const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;
const INCOMING: usize = 64;
/// Lines waiting for an agent that does not read. More means it is stuck.
const OUTGOING: usize = 1024;

#[derive(Debug)]
pub enum Incoming {
    /// The answer to the request with this id.
    Response {
        id: i64,
        result: Result<Value, RpcError>,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    /// Nothing more will be read. `None` means the agent closed its output.
    Closed(Option<String>),
}

#[derive(Debug, Clone)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    #[must_use]
    pub fn needs_login(&self) -> bool {
        self.code == -32000
    }
}

impl From<RpcError> for Error {
    fn from(error: RpcError) -> Self {
        Self::Rpc {
            code: error.code,
            message: error.message,
        }
    }
}

/// Safe SWAR search for LF (`\n`), avoiding byte-by-byte scanning on large JSON-RPC lines.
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

/// Sends messages to the agent and numbers requests.
#[derive(Debug)]
pub(crate) struct Writer {
    lines: mpsc::Sender<Vec<u8>>,
    next_id: i64,
}

impl Writer {
    fn send(&self, message: &Value) -> Result<(), Error> {
        let mut line = serde_json::to_vec(message)
            .map_err(|error| Error::Transport(format!("could not encode message: {error}")))?;
        line.push(b'\n');
        self.lines
            .try_send(line)
            .map_err(|_| Error::Transport("the agent no longer accepts input".into()))
    }

    /// Sends a request and returns the id its response will carry.
    pub(crate) fn request(&mut self, method: &str, params: Value) -> Result<i64, Error> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        Ok(id)
    }

    pub(crate) fn notify(&self, method: &str, params: Value) -> Result<(), Error> {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    pub(crate) fn respond(&self, id: &Value, result: Value) -> Result<(), Error> {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    pub(crate) fn respond_error(&self, id: &Value, code: i64, message: &str) -> Result<(), Error> {
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": code, "message": message},
        }))
    }
}

/// Starts the reading and writing tasks. Both queues are bounded.
pub(crate) fn connect(
    output: impl AsyncRead + Unpin + Send + 'static,
    input: impl AsyncWrite + Unpin + Send + 'static,
) -> (Writer, mpsc::Receiver<Incoming>) {
    let (incoming_tx, incoming_rx) = mpsc::channel(INCOMING);
    let (lines_tx, mut lines_rx) = mpsc::channel::<Vec<u8>>(OUTGOING);
    tokio::spawn(async move {
        let mut input = input;
        while let Some(line) = lines_rx.recv().await {
            if input.write_all(&line).await.is_err() || input.flush().await.is_err() {
                break;
            }
        }
        // An agent in this process keeps the other direction open; the end has to be said.
        let _ = input.shutdown().await;
    });
    tokio::spawn(async move {
        let mut output = BufReader::new(output);
        let mut line = Vec::new();
        loop {
            let message = match read_line(&mut output, &mut line, MAX_LINE_BYTES).await {
                Ok(true) => match parse(&line) {
                    Ok(Some(message)) => message,
                    Ok(None) => continue,
                    Err(detail) => Incoming::Closed(Some(detail)),
                },
                Ok(false) => Incoming::Closed(None),
                Err(error) => Incoming::Closed(Some(error.to_string())),
            };
            let closed = matches!(message, Incoming::Closed(_));
            if incoming_tx.send(message).await.is_err() || closed {
                break;
            }
        }
    });
    (
        Writer {
            lines: lines_tx,
            next_id: 0,
        },
        incoming_rx,
    )
}

/// Reads one line without its newline into `line`; `false` at the end of the stream.
async fn read_line(
    reader: &mut (impl AsyncBufRead + Unpin),
    line: &mut Vec<u8>,
    limit: usize,
) -> io::Result<bool> {
    line.clear();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(!line.is_empty());
        }
        let newline = find_newline(available);
        let take = newline.unwrap_or(available.len());
        if line.len() + take > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Antigravity sent a protocol line that is too large.",
            ));
        }
        line.extend_from_slice(&available[..take]);
        reader.consume(take + usize::from(newline.is_some()));
        if newline.is_some() {
            return Ok(true);
        }
    }
}

fn parse(line: &[u8]) -> Result<Option<Incoming>, String> {
    let line = line.trim_ascii();
    if line.is_empty() {
        return Ok(None);
    }
    let mut value: Value = serde_json::from_slice(line)
        .map_err(|error| format!("The agent sent a line that is not JSON: {error}"))?;
    let Some(object) = value.as_object_mut() else {
        return Err("The agent sent a message that is not an object.".into());
    };
    let id = object.remove("id").filter(|id| !id.is_null());
    let params = object.remove("params").unwrap_or(Value::Null);
    if let Some(Value::String(method)) = object.remove("method") {
        return Ok(Some(match id {
            Some(id) => Incoming::Request { id, method, params },
            None => Incoming::Notification { method, params },
        }));
    }
    // Every request this client sends has a number as its id.
    let Some(id) = id.and_then(|id| id.as_i64().or_else(|| id.as_str()?.parse().ok())) else {
        return Ok(None);
    };
    let result = match object.remove("error") {
        Some(error) if !error.is_null() => Err(RpcError {
            code: error["code"].as_i64().unwrap_or(-32603),
            message: error["message"]
                .as_str()
                .unwrap_or("Internal error")
                .to_owned(),
        }),
        _ => Ok(object.remove("result").unwrap_or(Value::Null)),
    };
    Ok(Some(Incoming::Response { id, result }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn refuses_a_line_over_the_limit() {
        let mut reader = BufReader::with_capacity(4, &b"short\nfar too long for this\n"[..]);
        let mut line = Vec::new();
        assert!(read_line(&mut reader, &mut line, 10).await.unwrap());
        assert_eq!(line, b"short");
        assert!(read_line(&mut reader, &mut line, 10).await.is_err());
    }

    #[test]
    fn a_malformed_line_ends_the_connection() {
        assert!(parse(b"{nope").is_err());
        assert!(parse(b"  ").unwrap().is_none());
    }
}
