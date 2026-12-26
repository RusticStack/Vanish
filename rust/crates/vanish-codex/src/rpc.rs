//! Line-delimited JSON-RPC, as the app-server speaks it (no `jsonrpc` member).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
};
use tokio::process::ChildStderr;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::timeout;
use vanish_terminal::process::OwnedChild;

use crate::error::Error;
use crate::stderr::StderrTail;

/// Largest line accepted from the server.
const MAX_LINE_BYTES: usize = 128 * 1024 * 1024;
/// Consecutive unroutable lines before the stream counts as broken.
const MAX_STRAY_LINES: u32 = 100;
/// Messages buffered for the event reader before reading stops.
const INCOMING_CAPACITY: usize = 256;
const WRITE_CAPACITY: usize = 64;
/// How long a closed stdout waits for the exit status.
const EXIT_STATUS_WAIT: Duration = Duration::from_millis(250);
/// How long a process gets to exit after stdin closes.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub(crate) enum Incoming {
    Notification {
        method: String,
        params: Value,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Closed(Error),
}

/// The process behind a connection. What it started, such as MCP servers, ends with it.
pub(crate) struct Process {
    program: OwnedChild,
    stderr: JoinHandle<Option<String>>,
}

impl Process {
    pub(crate) fn new(program: OwnedChild, stderr: ChildStderr) -> Self {
        Self {
            program,
            stderr: tokio::spawn(collect_stderr(stderr)),
        }
    }

    async fn exit_error(mut self) -> Error {
        let Ok(Ok(status)) = timeout(EXIT_STATUS_WAIT, self.program.child.wait()).await else {
            return Error::InputEnded;
        };
        let stderr = timeout(EXIT_STATUS_WAIT, self.stderr)
            .await
            .ok()
            .and_then(Result::ok)
            .flatten();
        Error::Exited {
            code: status.code(),
            signal: signal(status),
            stderr,
        }
    }
}

#[cfg(unix)]
fn signal(status: std::process::ExitStatus) -> Option<i32> {
    std::os::unix::process::ExitStatusExt::signal(&status)
}

#[cfg(not(unix))]
fn signal(_status: std::process::ExitStatus) -> Option<i32> {
    None
}

async fn collect_stderr(mut stderr: ChildStderr) -> Option<String> {
    let mut tail = StderrTail::default();
    let mut buffer = vec![0; 4096];
    loop {
        match stderr.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => tail.push(&String::from_utf8_lossy(&buffer[..read])),
        }
    }
    tail.excerpt()
}

#[derive(Default)]
struct Calls {
    last_id: u64,
    pending: HashMap<u64, (String, oneshot::Sender<Result<Value, Error>>)>,
    closed: Option<Error>,
}

fn lock(calls: &Mutex<Calls>) -> MutexGuard<'_, Calls> {
    // Every critical section leaves the map consistent.
    calls.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Removes a call whose future was dropped.
struct Forget<'a> {
    calls: &'a Mutex<Calls>,
    id: u64,
}

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        lock(self.calls).pending.remove(&self.id);
    }
}

/// The sending side of a connection.
pub(crate) struct Rpc {
    writer: mpsc::Sender<Value>,
    calls: Arc<Mutex<Calls>>,
    retired: AtomicBool,
    /// Dropping this closes the process.
    _shutdown: watch::Sender<()>,
}

impl Rpc {
    pub(crate) fn start<R, W>(
        reader: R,
        writer: W,
        process: Option<Process>,
    ) -> (Self, mpsc::Receiver<Incoming>)
    where
        R: tokio::io::AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        let (incoming_tx, incoming) = mpsc::channel(INCOMING_CAPACITY);
        let (writer_tx, writer_rx) = mpsc::channel(WRITE_CAPACITY);
        let (shutdown, shutdown_rx) = watch::channel(());
        let calls = Arc::new(Mutex::new(Calls::default()));
        tokio::spawn(write_lines(writer, writer_rx));
        tokio::spawn(read_lines(Reader {
            input: BufReader::new(reader),
            calls: Arc::clone(&calls),
            incoming: incoming_tx,
            writer: writer_tx.downgrade(),
            process,
            shutdown: shutdown_rx,
        }));
        let rpc = Self {
            writer: writer_tx,
            calls,
            retired: AtomicBool::new(false),
            _shutdown: shutdown,
        };
        (rpc, incoming)
    }

    /// Stops this connection from taking more calls.
    pub(crate) fn retire(&self) {
        self.retired.store(true, Ordering::Release);
    }

    fn closed_error(&self) -> Error {
        lock(&self.calls)
            .closed
            .clone()
            .unwrap_or(Error::InputEnded)
    }

    async fn send(&self, message: Value) -> Result<(), Error> {
        self.writer
            .send(message)
            .await
            .map_err(|_| self.closed_error())
    }

    pub(crate) async fn call(&self, method: &str, params: Option<Value>) -> Result<Value, Error> {
        if self.retired.load(Ordering::Acquire) {
            return Err(Error::Retired);
        }
        let (reply, response) = oneshot::channel();
        let id = {
            let mut calls = lock(&self.calls);
            if let Some(error) = &calls.closed {
                return Err(error.clone());
            }
            calls.last_id += 1;
            let id = calls.last_id;
            calls.pending.insert(id, (method.to_owned(), reply));
            id
        };
        let _forget = Forget {
            calls: &self.calls,
            id,
        };
        let mut message = Map::new();
        message.insert("id".to_owned(), id.into());
        message.insert("method".to_owned(), method.into());
        if let Some(params) = params {
            message.insert("params".to_owned(), params);
        }
        self.send(message.into()).await?;
        response.await.map_err(|_| self.closed_error())?
    }

    pub(crate) async fn notify(&self, method: &str) -> Result<(), Error> {
        self.send(json!({ "method": method })).await
    }

    pub(crate) async fn respond(&self, id: Value, result: Value) -> Result<(), Error> {
        self.send(json!({ "id": id, "result": result })).await
    }

    pub(crate) async fn respond_error(
        &self,
        id: Value,
        code: i64,
        message: String,
    ) -> Result<(), Error> {
        self.send(error_response(id, code, message)).await
    }
}

fn error_response(id: Value, code: i64, message: String) -> Value {
    json!({ "id": id, "error": { "code": code, "message": message } })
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

async fn write_lines<W: AsyncWrite + Unpin>(mut writer: W, mut lines: mpsc::Receiver<Value>) {
    let mut line = Vec::with_capacity(4096);
    while let Some(message) = lines.recv().await {
        line.clear();
        if serde_json::to_writer(&mut line, &message).is_err() {
            break;
        }
        line.push(b'\n');
        // A failed write means the peer is gone; the reader reports why.
        if writer.write_all(&line).await.is_err() || writer.flush().await.is_err() {
            break;
        }
        if line.capacity() > 256 * 1024 {
            line.shrink_to(64 * 1024);
        }
    }
}

struct Reader<R> {
    input: BufReader<R>,
    calls: Arc<Mutex<Calls>>,
    incoming: mpsc::Sender<Incoming>,
    writer: mpsc::WeakSender<Value>,
    process: Option<Process>,
    shutdown: watch::Receiver<()>,
}

async fn read_lines<R: tokio::io::AsyncRead + Unpin>(mut reader: Reader<R>) {
    let mut line = Vec::new();
    let mut stray = 0;
    let error = loop {
        let read = tokio::select! {
            read = read_line(&mut reader.input, &mut line) => read,
            _ = reader.shutdown.changed() => {
                // Every handle is gone: closing stdin asks the server to exit.
                if let Some(mut process) = reader.process.take()
                    && timeout(SHUTDOWN_WAIT, process.program.child.wait())
                        .await
                        .is_err()
                {
                    process.program.kill().await;
                }
                return;
            }
        };
        match read {
            Ok(true) => {}
            Ok(false) => break None,
            Err(error) => break Some(error),
        }
        let trimmed = line.trim_ascii();
        if trimmed.is_empty() {
            continue;
        }
        let routed = match serde_json::from_slice::<Value>(trimmed) {
            Ok(Value::Object(message)) => route(&mut reader, message).await,
            _ => false,
        };
        if routed {
            stray = 0;
            continue;
        }
        stray += 1;
        if stray > MAX_STRAY_LINES {
            break Some(Error::Protocol {
                operation: "decode-wire-message",
                method: String::new(),
            });
        }
    };
    let error = match (error, reader.process.take()) {
        (Some(error), _) => error,
        (None, Some(process)) => process.exit_error().await,
        (None, None) => Error::InputEnded,
    };
    let pending = {
        let mut calls = lock(&reader.calls);
        calls.closed = Some(error.clone());
        std::mem::take(&mut calls.pending)
    };
    for (_, reply) in pending.into_values() {
        let _ = reply.send(Err(error.clone()));
    }
    let _ = reader.incoming.send(Incoming::Closed(error)).await;
}

/// Delivers one message. Returns false for an object that is not JSON-RPC.
async fn route<R>(reader: &mut Reader<R>, mut message: Map<String, Value>) -> bool {
    let id = message.remove("id");
    let params = message.remove("params").unwrap_or_default();
    if let Some(Value::String(method)) = message.remove("method") {
        let incoming = match id {
            Some(id) => Incoming::Request { id, method, params },
            None => Incoming::Notification { method, params },
        };
        let delivery = tokio::select! {
            delivery = reader.incoming.send(incoming) => delivery,
            _ = reader.shutdown.changed() => return true,
        };
        // Nobody reads events any more, so nobody can answer the server.
        if let Err(mpsc::error::SendError(Incoming::Request { id, method, .. })) = delivery
            && let Some(writer) = reader.writer.upgrade()
        {
            let message = format!("Codex App Server request handler failed for method '{method}'");
            let _ = writer.send(error_response(id, -32603, message)).await;
        }
        return true;
    }
    let Some(id) = id else { return false };
    let error = message.remove("error");
    let result = message.remove("result");
    if error.is_none() && result.is_none() {
        return false;
    }
    let call = id
        .as_u64()
        .and_then(|id| lock(&reader.calls).pending.remove(&id));
    if let Some((method, reply)) = call {
        let outcome = match error {
            Some(error) => Err(Error::Request {
                method,
                code: error["code"].as_i64().unwrap_or(-32603),
                message: error["message"].as_str().unwrap_or_default().to_owned(),
            }),
            None => Ok(result.unwrap_or_default()),
        };
        let _ = reply.send(outcome);
    }
    true
}

/// Reads one line into `line`, without its terminator. False at the end of input.
///
/// Partial input stays in `line`, so a cancelled read loses nothing.
async fn read_line<R: AsyncBufRead + Unpin>(
    input: &mut R,
    line: &mut Vec<u8>,
) -> Result<bool, Error> {
    if line.last() == Some(&b'\n') {
        line.clear();
        // A large message must not pin its buffer.
        line.shrink_to(64 * 1024);
    }
    loop {
        let available = input
            .fill_buf()
            .await
            .map_err(|error| Error::transport("read-input-stream", error))?;
        if available.is_empty() {
            return Ok(false);
        }
        let end = find_newline(available);
        let take = end.map_or(available.len(), |end| end + 1);
        if line.len() + take > MAX_LINE_BYTES {
            return Err(Error::Protocol {
                operation: "decode-wire-message",
                method: String::new(),
            });
        }
        line.extend_from_slice(&available[..take]);
        input.consume(take);
        if end.is_some() {
            return Ok(true);
        }
    }
}
