//! The server side of one connection: requests, output windows, heartbeat and frame parts.

use std::any::Any;
use std::collections::HashMap;
use std::future::{Future, poll_fn};
use std::panic::{self, AssertUnwindSafe};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use serde::Serialize;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::envelope::{self, ClientMessage, Exit, Json, Outgoing, PONG, Request, RequestId};
use crate::parts;
use crate::window::{Pacing, Window};
use crate::ws::{Compression, Message, ReadError, Reader, WebSocket, Writer, close_code};

/// How long after the last write the server says it is still there. Reverse proxies close a
/// socket after 60 seconds without upstream bytes.
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(20);
/// The longest heartbeat a client may ask for.
const MAX_HEARTBEAT: Duration = Duration::from_secs(30 * 60);
/// Frames waiting for the socket, beyond which request handlers wait.
const OUTBOUND_FRAMES: usize = 16;
/// Frames are written together up to about this size.
const WRITE_BATCH: usize = 64 * 1024;
/// How long closing may take before the connection is just dropped.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// Answers the requests of a connection.
pub trait Service: Send + Sync + 'static {
    /// How the stream of `tag` is paced. Calls that return one result ignore it.
    fn pacing(&self, tag: &str) -> Pacing {
        let _ = tag;
        Pacing::Standard
    }

    /// Whether requests of `tag` must take effect in the order they came, such as the letters typed
    /// into a terminal. Each runs up to its first wait before the next one is read, so its handler
    /// does its work, or queues for a fair lock, before it waits for anything else.
    fn keeps_order(&self, tag: &str) -> bool {
        let _ = tag;
        false
    }

    /// Runs one request. A stream sends its values through `sink` and then returns
    /// [`Exit::void`] or why it failed.
    ///
    /// The future is dropped when the client interrupts the request or the connection ends, so
    /// cleanup belongs in `Drop`. Work that must finish anyway has to be spawned. A panic
    /// fails this request only.
    fn call(self: Arc<Self>, request: Request, sink: Sink) -> impl Future<Output = Exit> + Send;
}

/// How a connection was opened.
#[derive(Debug, Clone)]
pub struct ServeOptions {
    /// How many chunks the client acknowledges with one `Ack`, from the `ackWindow` query
    /// parameter.
    pub ack_window: u32,
    /// Whether to split long messages, set by the `frameParts` query parameter.
    pub frame_parts: bool,
    /// See [`HEARTBEAT_INTERVAL`]; zero sends none. A quiet connection's compressor is freed
    /// after this long, or after [`HEARTBEAT_INTERVAL`] if that is shorter. Set by the
    /// `heartbeatSeconds` query parameter, up to 30 minutes, for a phone that must not be woken.
    pub heartbeat: Duration,
    /// Requests that may run at once. This only stops a broken client from using up memory.
    pub max_requests: usize,
}

impl Default for ServeOptions {
    fn default() -> Self {
        Self {
            ack_window: 1,
            frame_parts: false,
            heartbeat: HEARTBEAT_INTERVAL,
            max_requests: 4096,
        }
    }
}

impl ServeOptions {
    /// Reads the options a client asks for in the query of its `/ws` URL.
    #[must_use]
    pub fn from_query(query: &str) -> Self {
        let mut options = Self::default();
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            match key {
                "ackWindow" => options.ack_window = parse_ack_window(value),
                "frameParts" => options.frame_parts = true,
                "heartbeatSeconds" => {
                    if let Some(heartbeat) = parse_heartbeat(value) {
                        options.heartbeat = heartbeat;
                    }
                }
                _ => {}
            }
        }
        options
    }
}

fn parse_ack_window(value: &str) -> u32 {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return 1;
    }
    // Only a huge number fails to parse.
    value
        .parse()
        .unwrap_or(u32::MAX)
        .clamp(1, crate::window::MAX_ACK_WINDOW)
}

/// `None` for anything but whole seconds, which leaves the default.
fn parse_heartbeat(value: &str) -> Option<Duration> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    // Only a huge number fails to parse.
    let seconds = value.parse().unwrap_or(u64::MAX);
    Some(Duration::from_secs(seconds).min(MAX_HEARTBEAT))
}

/// Why a connection ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServeEnd {
    /// The client closed it, with this status if it gave one.
    Closed(Option<u16>),
    /// The `shutdown` future asked for it.
    Shutdown,
    /// The connection failed.
    Lost(String),
    /// The server closed it with this code, because of what the client sent.
    Refused {
        /// The close code sent.
        code: u16,
        /// What was wrong.
        reason: &'static str,
    },
}

/// The connection is gone; the request's future is about to be dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the connection closed")]
pub struct Disconnected;

#[derive(Debug)]
struct Gate {
    window: Mutex<Window>,
    opened: Notify,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing panics while holding these locks, and their data stays consistent.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where a stream's values go.
#[derive(Debug)]
pub struct Sink {
    id: RequestId,
    frames: mpsc::Sender<Outbound>,
    gate: Arc<Gate>,
}

impl Sink {
    /// Sends `values` as one chunk, then waits while the client has too many unacknowledged.
    /// Sending nothing does nothing.
    ///
    /// # Errors
    ///
    /// [`Disconnected`] when the connection is closing.
    pub async fn send(&mut self, values: &[Json]) -> Result<(), Disconnected> {
        if values.is_empty() {
            return Ok(());
        }
        let frame = Outgoing::Chunk {
            request_id: &self.id,
            values,
        }
        .encode();
        lock(&self.gate.window).record_send(frame.len(), Instant::now());
        self.frames
            .send(Outbound::Message(frame))
            .await
            .map_err(|_| Disconnected)?;
        loop {
            // A wake-up between the check and the wait is kept by `Notify`.
            if !lock(&self.gate.window).is_full() {
                return Ok(());
            }
            self.gate.opened.notified().await;
        }
    }

    /// Sends one value as a chunk.
    ///
    /// # Errors
    ///
    /// As [`Sink::send`]. A value that cannot be encoded is reported as [`SendError::Encode`].
    pub async fn send_item<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), SendError> {
        let value = serde_json::value::to_raw_value(value)?;
        Ok(self.send(std::slice::from_ref(&value)).await?)
    }
}

/// Why [`Sink::send_item`] failed.
#[derive(Debug, thiserror::Error)]
pub enum SendError {
    /// The value cannot be written as JSON.
    #[error("failed to encode response: {0}")]
    Encode(#[from] serde_json::Error),
    /// The connection is closing.
    #[error(transparent)]
    Disconnected(#[from] Disconnected),
}

#[derive(Debug)]
enum Outbound {
    Message(String),
    Pong,
    WsPong(Vec<u8>),
    Close(Option<u16>),
}

struct Running {
    cancel: Option<oneshot::Sender<()>>,
    gate: Arc<Gate>,
}

type Requests = Arc<Mutex<HashMap<RequestId, Running>>>;

/// Serves `socket` until it closes. `shutdown` resolves to the close code to end it with:
/// [`close_code::GOING_AWAY`] when the server stops, [`close_code::NORMAL`] when the session is
/// revoked. All request futures are dropped before this returns.
pub async fn serve<IO, S>(
    socket: WebSocket<IO>,
    service: Arc<S>,
    options: ServeOptions,
    shutdown: impl Future<Output = u16>,
) -> ServeEnd
where
    IO: AsyncRead + AsyncWrite + Send,
    S: Service,
{
    let (mut reader, writer) = socket.split();
    let (frames, queued) = mpsc::channel(OUTBOUND_FRAMES);
    let mut connection = Connection {
        service,
        options,
        frames,
        requests: Requests::default(),
        tasks: JoinSet::new(),
    };
    let mut writing = std::pin::pin!(write_loop(
        writer,
        queued,
        connection.options.frame_parts,
        connection.options.heartbeat,
    ));

    let (end, close) = tokio::select! {
        ended = connection.read_loop(&mut reader) => ended,
        code = shutdown => (ServeEnd::Shutdown, Some(Some(code))),
        result = &mut writing => {
            let reason = result.err().map_or_else(|| "writer stopped".to_owned(), |e| e.to_string());
            (ServeEnd::Lost(reason), None)
        }
    };
    connection.tasks.shutdown().await;

    if let Some(code) = close {
        let finish = async {
            let (written, _) =
                tokio::join!(&mut writing, connection.frames.send(Outbound::Close(code)));
            // Read on until the client answers, so that closing the stream does not reset it
            // before the close frame is delivered.
            if written.is_ok() && !matches!(end, ServeEnd::Closed(_)) {
                while !matches!(reader.next().await, Ok(Message::Close(_)) | Err(_)) {}
            }
        };
        // A client that reads nothing is simply dropped.
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, finish).await;
    }
    end
}

async fn write_loop<W: AsyncWrite + Unpin>(
    mut writer: Writer<W>,
    mut queued: mpsc::Receiver<Outbound>,
    frame_parts: bool,
    heartbeat: Duration,
) -> std::io::Result<()> {
    let mut last_write = Instant::now();
    let mut last_data = last_write;
    let compressor_idle = match heartbeat.min(HEARTBEAT_INTERVAL) {
        Duration::ZERO => HEARTBEAT_INTERVAL,
        idle => idle,
    };
    let mut timer = std::pin::pin!(tokio::time::sleep(heartbeat));
    loop {
        let next = tokio::select! {
            next = queued.recv() => next,
            () = &mut timer, if !heartbeat.is_zero() => {
                let due = last_write + heartbeat;
                if Instant::now() < due {
                    timer.as_mut().reset(due);
                    continue;
                }
                // Sent uncompressed, so an idle connection needs no compressor.
                Some(Outbound::Pong)
            }
        };
        let Some(mut next) = next else {
            return Ok(());
        };
        loop {
            match next {
                Outbound::Message(text) => {
                    last_data = Instant::now();
                    if frame_parts {
                        for part in parts::split(&text) {
                            writer.push_text(&part, Compression::Deflate)?;
                            if writer.buffered() >= WRITE_BATCH {
                                writer.flush().await?;
                            }
                        }
                    } else {
                        writer.push_text(&text, Compression::Deflate)?;
                    }
                }
                Outbound::Pong => writer.push_text(PONG, Compression::Off)?,
                Outbound::WsPong(payload) => writer.push_pong(&payload)?,
                Outbound::Close(code) => {
                    writer.push_close(code)?;
                    writer.flush().await?;
                    writer.shutdown().await?;
                    return Ok(());
                }
            }
            if writer.buffered() >= WRITE_BATCH {
                break;
            }
            match queued.try_recv() {
                Ok(more) => next = more,
                Err(_) => break,
            }
        }
        writer.flush().await?;
        last_write = Instant::now();
        if writer.holds_compressor() && last_write.duration_since(last_data) >= compressor_idle {
            writer.release_compressor();
        }
    }
}

/// How to end the connection: `None` when nothing can be sent anymore, otherwise the status of
/// the close frame.
type Ending = (ServeEnd, Option<Option<u16>>);

struct Connection<S> {
    service: Arc<S>,
    options: ServeOptions,
    frames: mpsc::Sender<Outbound>,
    requests: Requests,
    tasks: JoinSet<()>,
}

impl<S: Service> Connection<S> {
    async fn read_loop<R: AsyncRead + Unpin>(&mut self, reader: &mut Reader<R>) -> Ending {
        loop {
            let message = reader.next().await;
            while self.tasks.try_join_next().is_some() {}
            let handled = match message {
                Ok(Message::Text(text)) => self.frame(&text).await,
                Ok(Message::Binary(data)) => self.frame(&String::from_utf8_lossy(&data)).await,
                Ok(Message::Ping(payload)) => self.queue(Outbound::WsPong(payload)).await,
                Ok(Message::Pong) => Ok(()),
                Ok(Message::Close(frame)) => {
                    let code = frame.map(|(code, _)| code);
                    return (ServeEnd::Closed(code), Some(code));
                }
                Err(ReadError::Lost(reason)) => return (ServeEnd::Lost(reason), None),
                Err(ReadError::Protocol { code, reason }) => Err((code, reason)),
            };
            if let Err((code, reason)) = handled {
                return (ServeEnd::Refused { code, reason }, Some(Some(code)));
            }
        }
    }

    async fn queue(&self, frame: Outbound) -> Result<(), (u16, &'static str)> {
        // The writer only goes away with the connection, which `serve` notices by itself.
        let _ = self.frames.send(frame).await;
        Ok(())
    }

    async fn defect(&self, defect: Json) -> Result<(), (u16, &'static str)> {
        self.queue(Outbound::Message(Outgoing::Defect { defect }.encode()))
            .await
    }

    /// Handles one WebSocket message. `Err` closes the connection.
    async fn frame(&mut self, text: &str) -> Result<(), (u16, &'static str)> {
        let messages = match envelope::decode_client(text) {
            Ok(messages) => messages,
            Err(error) => {
                let defect =
                    serde_json::json!({ "name": "SyntaxError", "message": error.to_string() });
                return self.defect(envelope::string_or_value(&defect)).await;
            }
        };
        for message in messages {
            match message {
                ClientMessage::Request(request) => self.start(request).await?,
                ClientMessage::Ack(id) => {
                    let gate = lock(&self.requests)
                        .get(&id)
                        .map(|running| Arc::clone(&running.gate));
                    if let Some(gate) = gate {
                        lock(&gate.window).record_ack(Instant::now());
                        gate.opened.notify_one();
                    }
                }
                ClientMessage::Interrupt(id) => {
                    let cancel = lock(&self.requests)
                        .get_mut(&id)
                        .and_then(|running| running.cancel.take());
                    if let Some(cancel) = cancel {
                        // It may have just finished, and then its result is already on the way.
                        let _ = cancel.send(());
                    }
                }
                ClientMessage::Ping => self.queue(Outbound::Pong).await?,
                ClientMessage::Eof => {}
                ClientMessage::Invalid(reason) => {
                    self.defect(envelope::string(&reason)).await?;
                }
            }
        }
        Ok(())
    }

    async fn start(&mut self, request: Request) -> Result<(), (u16, &'static str)> {
        let id = request.id.clone();
        let gate = Arc::new(Gate {
            window: Mutex::new(Window::new(
                self.service.pacing(&request.tag),
                self.options.ack_window,
            )),
            opened: Notify::new(),
        });
        let (cancel, cancelled) = oneshot::channel();
        let full = {
            let mut requests = lock(&self.requests);
            if requests.contains_key(&id) {
                // The protocol ends the whole connection here.
                return Err((close_code::GOING_AWAY, "request id already in use"));
            }
            let full = requests.len() >= self.options.max_requests;
            if !full {
                requests.insert(
                    id.clone(),
                    Running {
                        cancel: Some(cancel),
                        gate: Arc::clone(&gate),
                    },
                );
            }
            full
        };
        if full {
            let exit = Exit::die("Too many concurrent requests");
            let frame = Outgoing::Exit {
                request_id: &id,
                exit: &exit,
            }
            .encode();
            return self.queue(Outbound::Message(frame)).await;
        }
        let sink = Sink {
            id: id.clone(),
            frames: self.frames.clone(),
            gate,
        };
        let keeps_order = self.service.keeps_order(&request.tag);
        let mut work = Box::pin(run(
            Arc::clone(&self.service),
            request,
            sink,
            cancelled,
            Arc::clone(&self.requests),
        ));
        if keeps_order {
            // Unconstrained: a lock asked for with tokio's budget used up gives no place in its queue.
            let first = poll_fn(|cx| Poll::Ready(work.as_mut().poll(cx)));
            if tokio::task::unconstrained(first).await.is_ready() {
                return Ok(());
            }
        }
        self.tasks.spawn(work);
        Ok(())
    }
}

async fn run<S: Service>(
    service: Arc<S>,
    request: Request,
    sink: Sink,
    mut cancelled: oneshot::Receiver<()>,
    requests: Requests,
) {
    let id = sink.id.clone();
    let frames = sink.frames.clone();
    let exit = {
        let call = CatchPanic(Box::pin(async move { service.call(request, sink).await }));
        // The handler future is dropped, with its cleanup, before the exit is sent.
        tokio::select! {
            biased;
            Ok(()) = &mut cancelled => Exit::interrupted(),
            result = call => result.unwrap_or_else(|panic| Exit::die(panic_message(&*panic))),
        }
    };
    lock(&requests).remove(&id);
    let frame = Outgoing::Exit {
        request_id: &id,
        exit: &exit,
    }
    .encode();
    // Fails only when the connection is gone.
    let _ = frames.send(Outbound::Message(frame)).await;
}

fn panic_message(panic: &(dyn Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("request handler panicked")
}

/// Turns a panic of the inner future into a result, so one request cannot take down others.
struct CatchPanic<F>(Pin<Box<F>>);

impl<F: Future> Future for CatchPanic<F> {
    type Output = Result<F::Output, Box<dyn Any + Send>>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // The future is not polled again after a panic.
        match panic::catch_unwind(AssertUnwindSafe(|| self.0.as_mut().poll(cx))) {
            Ok(poll) => poll.map(Ok),
            Err(payload) => Poll::Ready(Err(payload)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_ack_window_of_a_client() {
        let cases = [
            ("", 1),
            ("0", 1),
            ("-4", 1),
            ("abc", 1),
            ("4abc", 1),
            ("1", 1),
            ("2", 2),
            ("4", 4),
            ("99", 4),
            ("99999999999999999999", 4),
        ];
        for (value, window) in cases {
            let options = ServeOptions::from_query(&format!("ackWindow={value}"));
            assert_eq!(options.ack_window, window, "{value}");
        }
        assert!(ServeOptions::from_query("a=1&frameParts=1").frame_parts);
        assert_eq!(ServeOptions::from_query("").ack_window, 1);
    }

    #[test]
    fn reads_the_heartbeat_a_client_asks_for() {
        let cases = [
            ("", 20),
            ("x", 20),
            ("-1", 20),
            ("1.5", 20),
            ("0", 0),
            ("600", 600),
            ("1800", 1800),
            ("1801", 1800),
            ("99999999999999999999", 1800),
        ];
        for (value, seconds) in cases {
            let options = ServeOptions::from_query(&format!("heartbeatSeconds={value}"));
            assert_eq!(options.heartbeat, Duration::from_secs(seconds), "{value}");
        }
    }
}
