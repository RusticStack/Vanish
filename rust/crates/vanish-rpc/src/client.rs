//! The client side of one connection, matching Effect's `RpcClient` over a socket as
//! `packages/client-runtime/src/rpc/session.ts` sets it up: batched acks and pings only on an
//! idle socket. A `Client` is one socket; reconnecting is connecting again.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::envelope::{self, Cause, Exit, Json, Outgoing, PING, RequestId, ServerMessage};
use crate::parts::Joiner;
use crate::window::MAX_ACK_WINDOW;
use crate::ws::{
    self, Compression, HandshakeError, Message, ReadError, Reader, WebSocket, Writer, close_code,
};

/// Chunks of one stream that may wait for the consumer. The server's windows allow at most 64.
const STREAM_BUFFER: usize = 128;
/// Requests whose frames may wait for the socket before `call` and `subscribe` wait.
const QUEUED_REQUESTS: usize = 64;
/// How long a close frame may take before the socket is just dropped.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
/// The longest wait for the reply to a first ping that was itself sent late.
const MAX_PING_REPLY_GRACE: Duration = Duration::from_secs(5);
/// A connection that heard from the server this recently does not join another's ping.
const MIN_COALESCED_PING_IDLE: Duration = Duration::from_secs(1);

/// How to connect. The defaults are what the TypeScript client uses.
#[derive(Debug, Clone)]
pub struct ClientOptions {
    /// Headers of the upgrade request, such as `authorization`.
    pub headers: Vec<(String, String)>,
    /// How long connecting and upgrading may take.
    pub open_timeout: Duration,
    /// How long the socket is quiet before a ping.
    pub ping_interval: Duration,
    /// How long without any message, after a ping, before the socket is given up.
    pub ping_timeout: Duration,
    /// The `wsAckWindow` the server advertises in its descriptor, or 1. See
    /// [`Client::set_ack_window`].
    pub ack_window: u32,
    /// Whether to offer `permessage-deflate`.
    pub compression: Compression,
    /// The longest message, whole or in parts, to accept.
    pub max_message_bytes: usize,
    /// Connections that should ping together, so a phone's radio wakes once for all of them.
    pub ping_group: Option<PingGroup>,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            headers: Vec::new(),
            open_timeout: Duration::from_secs(15),
            ping_interval: Duration::from_secs(5),
            ping_timeout: Duration::from_secs(15),
            ack_window: 1,
            compression: Compression::Deflate,
            max_message_bytes: 256 * 1024 * 1024,
            ping_group: None,
        }
    }
}

/// When one connection's ping is due, the others of its group send theirs early.
#[derive(Debug, Clone)]
pub struct PingGroup(Arc<PingGroupState>);

#[derive(Debug)]
struct PingGroupState {
    /// Counts due pings and names who sent the last one.
    due: watch::Sender<(u64, u64)>,
    members: AtomicU64,
}

impl Default for PingGroup {
    fn default() -> Self {
        Self(Arc::new(PingGroupState {
            due: watch::Sender::new((0, 0)),
            members: AtomicU64::new(0),
        }))
    }
}

/// When the chunks of a stream are acknowledged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Acks {
    /// Once per `ack_window` chunks.
    #[default]
    Batched,
    /// Every chunk, which byte-windowed streams (`terminal.attach`, `terminal.observe`) need.
    Each,
}

/// Why the connection ended.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Disconnect {
    /// This side closed it.
    #[error("connection closed by this client")]
    ClosedByClient,
    /// The server closed it.
    #[error("server closed the connection (code {code:?}) {reason}")]
    Closed {
        /// The close code, if the server gave one.
        code: Option<u16>,
        /// The close reason, often empty.
        reason: String,
    },
    /// The server stopped answering.
    #[error("server stopped responding")]
    PingTimeout,
    /// The socket failed.
    #[error("connection lost: {0}")]
    Lost(String),
    /// The server broke the protocol.
    #[error("protocol error: {0}")]
    Protocol(String),
}

/// Why a connection could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    /// The address is not a usable `ws://` or `wss://` URL.
    #[error("invalid websocket url: {0}")]
    Url(&'static str),
    /// TCP or the upgrade failed.
    #[error(transparent)]
    Handshake(#[from] HandshakeError),
    /// Opening took longer than `open_timeout`.
    #[error("timed out opening the connection")]
    Timeout,
}

impl From<std::io::Error> for ConnectError {
    fn from(error: std::io::Error) -> Self {
        Self::Handshake(error.into())
    }
}

/// Why a request produced no result.
#[derive(Debug, Clone, thiserror::Error)]
pub enum CallError {
    /// The server ended it with these causes.
    #[error("request failed: {}", describe(.0))]
    Failed(Vec<Cause>),
    /// The server reported a failure of the whole connection, which ends every request.
    #[error("server defect: {0}")]
    Defect(Json),
    /// The connection ended. The request may or may not have run.
    #[error(transparent)]
    Disconnected(#[from] Disconnect),
    /// A response could not be read.
    #[error("invalid response: {0}")]
    Protocol(String),
    /// The arguments cannot be written as JSON.
    #[error("failed to encode request: {0}")]
    Encode(Arc<serde_json::Error>),
}

fn describe(causes: &[Cause]) -> String {
    let each: Vec<String> = causes
        .iter()
        .map(|cause| match cause {
            Cause::Fail { error } => error.get().to_owned(),
            Cause::Die { defect } => defect.get().to_owned(),
            Cause::Interrupt { .. } => "interrupted".to_owned(),
        })
        .collect();
    each.join(", ")
}

enum Pending {
    Call(oneshot::Sender<Result<Json, CallError>>),
    Stream {
        chunks: mpsc::Sender<Vec<Json>>,
        end: oneshot::Sender<Result<(), CallError>>,
    },
}

impl Pending {
    fn fail(self, error: CallError) {
        // A receiver that is gone no longer cares.
        match self {
            Self::Call(result) => drop(result.send(Err(error))),
            Self::Stream { end, .. } => drop(end.send(Err(error))),
        }
    }
}

#[derive(Default)]
struct Requests {
    next_id: u64,
    pending: HashMap<u64, Pending>,
    closed: Option<Disconnect>,
}

struct Liveness {
    last_inbound: Instant,
    /// The first and the latest ping since something was last heard.
    first_ping: Option<Instant>,
    last_ping: Option<Instant>,
}

struct Shared {
    requests: Mutex<Requests>,
    liveness: Mutex<Liveness>,
    ack_window: AtomicU32,
    inbound: AtomicU64,
    awaiting_reply: watch::Sender<bool>,
    closed: watch::Sender<Option<Disconnect>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing panics while holding these locks, and their data stays consistent.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

enum Outbound {
    Request(String, OwnedSemaphorePermit),
    Control(String),
    Ping,
    Close,
}

/// A connection to a server. Clones share it; it closes when the last clone and the last
/// [`Subscription`] are dropped.
#[derive(Clone)]
pub struct Client {
    shared: Arc<Shared>,
    frames: mpsc::UnboundedSender<Outbound>,
    /// Bounds the request frames in `frames`; acks and interrupts are bounded by the protocol.
    queue: Arc<Semaphore>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client").finish_non_exhaustive()
    }
}

/// The parts of a `ws://` URL.
struct Target<'a> {
    authority: &'a str,
    address: String,
    target: String,
}

/// Splits the URL and asks the server for frame parts and batched acks.
fn parse_url(url: &str) -> Result<Target<'_>, ConnectError> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or(ConnectError::Url("no scheme"))?;
    let port = match scheme {
        "ws" => 80,
        "wss" => 443,
        _ => return Err(ConnectError::Url("scheme must be ws or wss")),
    };
    let rest = rest.split('#').next().unwrap_or(rest);
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    if authority.is_empty() || authority.contains(['@', ' ', '\r', '\n']) {
        return Err(ConnectError::Url("bad host"));
    }
    if path.contains([' ', '\r', '\n']) {
        return Err(ConnectError::Url("bad path"));
    }
    let has_port = authority
        .rsplit_once(':')
        .is_some_and(|(_, port)| !port.contains(']'));
    let address = if has_port {
        authority.to_owned()
    } else {
        format!("{authority}:{port}")
    };

    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let mut pairs: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            let key = pair.split('=').next().unwrap_or_default();
            !pair.is_empty() && key != "frameParts" && key != "ackWindow"
        })
        .collect();
    let window = format!("ackWindow={MAX_ACK_WINDOW}");
    pairs.extend(["frameParts=1", &window]);
    let path = if path.is_empty() { "/" } else { path };
    Ok(Target {
        authority,
        address,
        target: format!("{path}?{}", pairs.join("&")),
    })
}

impl Client {
    /// Connects to a `ws://` URL. For `wss://`, open the TLS stream and use
    /// [`Client::connect_over`].
    ///
    /// # Errors
    ///
    /// When the URL is unusable, or connecting or upgrading fails or times out.
    pub async fn connect(url: &str, options: ClientOptions) -> Result<Self, ConnectError> {
        if !url.starts_with("ws://") {
            return Err(ConnectError::Url("connect takes ws:// only"));
        }
        let parsed = parse_url(url)?;
        let open = async {
            let stream = TcpStream::connect(&parsed.address).await?;
            stream.set_nodelay(true)?;
            Self::upgrade(stream, &parsed, &options).await
        };
        let socket = tokio::time::timeout(options.open_timeout, open)
            .await
            .map_err(|_| ConnectError::Timeout)??;
        Ok(Self::start(socket, options))
    }

    /// Upgrades a stream that is already connected to the host of `url`, such as a TLS stream.
    ///
    /// # Errors
    ///
    /// As [`Client::connect`].
    pub async fn connect_over<IO>(
        stream: IO,
        url: &str,
        options: ClientOptions,
    ) -> Result<Self, ConnectError>
    where
        IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let parsed = parse_url(url)?;
        let socket = tokio::time::timeout(
            options.open_timeout,
            Self::upgrade(stream, &parsed, &options),
        )
        .await
        .map_err(|_| ConnectError::Timeout)??;
        Ok(Self::start(socket, options))
    }

    async fn upgrade<IO: AsyncRead + AsyncWrite + Unpin>(
        stream: IO,
        url: &Target<'_>,
        options: &ClientOptions,
    ) -> Result<WebSocket<IO>, ConnectError> {
        let socket = ws::connect(
            stream,
            url.authority,
            &url.target,
            &options.headers,
            options.compression,
        )
        .await?;
        Ok(socket.max_message_bytes(options.max_message_bytes))
    }

    fn start<IO>(socket: WebSocket<IO>, options: ClientOptions) -> Self
    where
        IO: AsyncRead + AsyncWrite + Send + 'static,
    {
        let shared = Arc::new(Shared {
            requests: Mutex::default(),
            liveness: Mutex::new(Liveness {
                last_inbound: Instant::now(),
                first_ping: None,
                last_ping: None,
            }),
            ack_window: AtomicU32::new(options.ack_window.clamp(1, MAX_ACK_WINDOW)),
            inbound: AtomicU64::new(0),
            awaiting_reply: watch::Sender::new(false),
            closed: watch::Sender::new(None),
        });
        let (frames, queued) = mpsc::unbounded_channel();
        // Pings go through the same queue but must not keep the connection open.
        let pings = frames.downgrade();
        tokio::spawn(drive(socket, Arc::clone(&shared), queued, pings, options));
        Self {
            shared,
            frames,
            queue: Arc::new(Semaphore::new(QUEUED_REQUESTS)),
        }
    }

    /// Calls a method that returns one result. Dropping the future interrupts the request.
    ///
    /// # Errors
    ///
    /// See [`CallError`].
    pub async fn call<T: Serialize + ?Sized>(
        &self,
        tag: &str,
        payload: &T,
    ) -> Result<Json, CallError> {
        let (sender, result) = oneshot::channel();
        let mut interrupt = self
            .send_request(tag, payload, Pending::Call(sender))
            .await?;
        let result = result.await;
        interrupt.armed = false;
        result.unwrap_or_else(|_| Err(self.disconnected().into()))
    }

    /// Calls a streaming method. Dropping the subscription interrupts it.
    ///
    /// # Errors
    ///
    /// When the request cannot be sent. Failures of the stream come from the subscription.
    pub async fn subscribe<T: Serialize + ?Sized>(
        &self,
        tag: &str,
        payload: &T,
        acks: Acks,
    ) -> Result<Subscription, CallError> {
        let (chunks, received) = mpsc::channel(STREAM_BUFFER);
        let (end, ended) = oneshot::channel();
        let interrupt = self
            .send_request(tag, payload, Pending::Stream { chunks, end })
            .await?;
        Ok(Subscription {
            chunks: received,
            end: Some(ended),
            buffered: VecDeque::new(),
            unacked: 0,
            acks,
            interrupt,
        })
    }

    async fn send_request<T: Serialize + ?Sized>(
        &self,
        tag: &str,
        payload: &T,
        pending: Pending,
    ) -> Result<Interrupt, CallError> {
        let payload = serde_json::value::to_raw_value(payload)
            .map_err(|error| CallError::Encode(Arc::new(error)))?;
        let permit = Arc::clone(&self.queue)
            .acquire_owned()
            .await
            .map_err(|_| self.disconnected())?;
        // Registering and queueing under one lock keeps the ids in order on the wire.
        let mut requests = lock(&self.shared.requests);
        if let Some(reason) = &requests.closed {
            return Err(reason.clone().into());
        }
        let id = requests.next_id;
        requests.next_id += 1;
        let frame = Outgoing::Request {
            id: &RequestId::number(id),
            tag,
            payload: &payload,
            headers: &[],
        }
        .encode();
        requests.pending.insert(id, pending);
        self.shared.awaiting_reply.send_replace(true);
        // Fails only when the connection is ending, and then the request is failed with it.
        let _ = self.frames.send(Outbound::Request(frame, permit));
        Ok(Interrupt {
            client: self.clone(),
            id,
            armed: true,
        })
    }

    fn disconnected(&self) -> Disconnect {
        self.shared
            .closed
            .borrow()
            .clone()
            .unwrap_or(Disconnect::ClosedByClient)
    }

    /// Updates how many chunks are acknowledged at once, for a server whose descriptor changed.
    pub fn set_ack_window(&self, window: u32) {
        self.shared
            .ack_window
            .store(window.clamp(1, MAX_ACK_WINDOW), Ordering::Relaxed);
    }

    /// Messages received so far: proof the server is alive that needs no request.
    #[must_use]
    pub fn inbound_messages(&self) -> u64 {
        self.shared.inbound.load(Ordering::Relaxed)
    }

    /// Whether a request went out after the last message came in. Watch it to probe the
    /// connection as soon as something waits on it.
    #[must_use]
    pub fn awaiting_reply(&self) -> watch::Receiver<bool> {
        self.shared.awaiting_reply.subscribe()
    }

    /// Closes the connection. Pending requests fail with [`Disconnect::ClosedByClient`].
    pub fn close(&self) {
        let _ = self.frames.send(Outbound::Close);
    }

    /// Resolves when the connection has ended, with the reason.
    pub async fn closed(&self) -> Disconnect {
        let mut closed = self.shared.closed.subscribe();
        match closed.wait_for(Option::is_some).await {
            Ok(reason) => reason.clone().unwrap_or(Disconnect::ClosedByClient),
            // The sender lives in `self.shared`.
            Err(_) => Disconnect::ClosedByClient,
        }
    }
}

/// Sends `Interrupt` for a request that is dropped before it finished.
struct Interrupt {
    client: Client,
    id: u64,
    armed: bool,
}

impl Drop for Interrupt {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut requests = lock(&self.client.shared.requests);
        if requests.pending.remove(&self.id).is_some() {
            let frame = Outgoing::Interrupt {
                request_id: &RequestId::number(self.id),
            }
            .encode();
            let _ = self.client.frames.send(Outbound::Control(frame));
        }
    }
}

/// The values of one stream, in order.
///
/// The server sends no more than its window until the chunks are taken from here, so a slow
/// consumer slows the source down instead of filling memory.
pub struct Subscription {
    chunks: mpsc::Receiver<Vec<Json>>,
    end: Option<oneshot::Receiver<Result<(), CallError>>>,
    buffered: VecDeque<Json>,
    unacked: u32,
    acks: Acks,
    interrupt: Interrupt,
}

impl std::fmt::Debug for Subscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Subscription")
            .field("id", &self.interrupt.id)
            .finish_non_exhaustive()
    }
}

impl Subscription {
    /// The next value, `None` once the stream ended successfully. Safe to cancel.
    pub async fn next(&mut self) -> Option<Result<Json, CallError>> {
        loop {
            if let Some(value) = self.buffered.pop_front() {
                return Some(Ok(value));
            }
            match self.next_chunk().await? {
                Ok(chunk) => self.buffered = chunk.into(),
                Err(error) => return Some(Err(error)),
            }
        }
    }

    /// The values the server sent together, `None` once the stream ended. Do not mix with
    /// [`Subscription::next`]. Safe to cancel.
    pub async fn next_chunk(&mut self) -> Option<Result<Vec<Json>, CallError>> {
        if let Some(chunk) = self.chunks.recv().await {
            self.ack();
            return Some(Ok(chunk));
        }
        let result = self.end.as_mut()?.await;
        self.end = None;
        self.interrupt.armed = false;
        match result {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(Err(error)),
            Err(_) => Some(Err(self.interrupt.client.disconnected().into())),
        }
    }

    fn ack(&mut self) {
        let client = &self.interrupt.client;
        let window = match self.acks {
            Acks::Batched => client.shared.ack_window.load(Ordering::Relaxed),
            Acks::Each => 1,
        };
        self.unacked += 1;
        if self.unacked < window {
            return;
        }
        self.unacked = 0;
        // A finished request needs no more acks.
        if lock(&client.shared.requests)
            .pending
            .contains_key(&self.interrupt.id)
        {
            let frame = Outgoing::Ack {
                request_id: &RequestId::number(self.interrupt.id),
            }
            .encode();
            let _ = client.frames.send(Outbound::Control(frame));
        }
    }
}

async fn drive<IO>(
    socket: WebSocket<IO>,
    shared: Arc<Shared>,
    mut queued: mpsc::UnboundedReceiver<Outbound>,
    pings: mpsc::WeakUnboundedSender<Outbound>,
    options: ClientOptions,
) where
    IO: AsyncRead + AsyncWrite + Send,
{
    let (mut reader, mut writer) = socket.split();
    let reason = tokio::select! {
        reason = read_loop(&mut reader, &shared, &pings, options.max_message_bytes) => reason,
        reason = write_loop(&mut writer, &mut queued, options.ping_interval) => reason,
        reason = ping_loop(&shared, &pings, &options) => reason,
    };

    let failed = {
        let mut requests = lock(&shared.requests);
        requests.closed = Some(reason.clone());
        std::mem::take(&mut requests.pending)
    };
    shared.closed.send_replace(Some(reason.clone()));
    for pending in failed.into_values() {
        pending.fail(reason.clone().into());
    }

    let close = match reason {
        Disconnect::ClosedByClient | Disconnect::PingTimeout => Some(Some(close_code::NORMAL)),
        // Echo the server's close.
        Disconnect::Closed { code, .. } => Some(code),
        Disconnect::Lost(_) | Disconnect::Protocol(_) => None,
    };
    if let Some(code) = close {
        let finish = async {
            writer.push_close(code)?;
            writer.flush().await?;
            writer.shutdown().await?;
            if matches!(reason, Disconnect::ClosedByClient) {
                while !matches!(reader.next().await, Ok(Message::Close(_)) | Err(_)) {}
            }
            Ok::<_, std::io::Error>(())
        };
        // Best effort: the server may be gone.
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, finish).await;
    }
}

async fn read_loop<R: AsyncRead + Unpin>(
    reader: &mut Reader<R>,
    shared: &Shared,
    frames: &mpsc::WeakUnboundedSender<Outbound>,
    max_message: usize,
) -> Disconnect {
    let mut joiner = Joiner::new(max_message);
    loop {
        let text = match reader.next().await {
            Ok(Message::Text(text)) => text,
            Ok(Message::Binary(data)) => String::from_utf8_lossy(&data).into_owned(),
            // The server does not send WebSocket pings; browsers answer them without telling
            // the client, so they do not count as liveness here either.
            Ok(Message::Ping(_) | Message::Pong) => continue,
            Ok(Message::Close(frame)) => {
                let (code, reason) = frame.map_or((None, String::new()), |(c, r)| (Some(c), r));
                return Disconnect::Closed { code, reason };
            }
            Err(ReadError::Lost(reason)) => return Disconnect::Lost(reason),
            Err(ReadError::Protocol { reason, .. }) => {
                return Disconnect::Protocol(reason.to_owned());
            }
        };
        shared.inbound.fetch_add(1, Ordering::Relaxed);
        {
            let mut liveness = lock(&shared.liveness);
            liveness.last_inbound = Instant::now();
            liveness.first_ping = None;
            liveness.last_ping = None;
        }
        shared
            .awaiting_reply
            .send_if_modified(|waiting| std::mem::replace(waiting, false));
        match joiner.push(text) {
            Ok(Some(frame)) => dispatch(&frame, shared, frames),
            Ok(None) => {}
            Err(_) => return Disconnect::Protocol("message too long".to_owned()),
        }
    }
}

fn fail_all(shared: &Shared, error: &CallError) {
    let failed = std::mem::take(&mut lock(&shared.requests).pending);
    for pending in failed.into_values() {
        pending.fail(error.clone());
    }
}

fn dispatch(frame: &str, shared: &Shared, frames: &mpsc::WeakUnboundedSender<Outbound>) {
    let messages = match envelope::decode_server(frame) {
        Ok(messages) => messages,
        Err(reason) => return fail_all(shared, &CallError::Protocol(reason)),
    };
    for message in messages {
        match message {
            ServerMessage::Chunk { id, values } => {
                let Some(id) = id.as_u64() else { continue };
                let mut requests = lock(&shared.requests);
                let Some(Pending::Stream { chunks, .. }) = requests.pending.get(&id) else {
                    continue;
                };
                if chunks.try_send(values).is_ok() {
                    continue;
                }
                // Full: the server is not waiting for acks, and memory must stay bounded.
                if let Some(pending) = requests.pending.remove(&id) {
                    pending.fail(CallError::Protocol(
                        "server ignored the ack window".to_owned(),
                    ));
                    if let Some(frames) = frames.upgrade() {
                        let frame = Outgoing::Interrupt {
                            request_id: &RequestId::number(id),
                        }
                        .encode();
                        let _ = frames.send(Outbound::Control(frame));
                    }
                }
            }
            ServerMessage::Exit { id, exit } => {
                let Some(pending) = id
                    .as_u64()
                    .and_then(|id| lock(&shared.requests).pending.remove(&id))
                else {
                    continue;
                };
                match (pending, exit) {
                    (Pending::Call(result), Exit::Success { value }) => {
                        drop(result.send(Ok(value)));
                    }
                    (Pending::Stream { end, .. }, Exit::Success { .. }) => drop(end.send(Ok(()))),
                    (pending, Exit::Failure { cause }) => pending.fail(CallError::Failed(cause)),
                }
            }
            ServerMessage::Defect(defect) => fail_all(shared, &CallError::Defect(defect)),
            ServerMessage::Pong => {}
        }
    }
}

async fn write_loop<W: AsyncWrite + Unpin>(
    writer: &mut Writer<W>,
    queued: &mut mpsc::UnboundedReceiver<Outbound>,
    idle: Duration,
) -> Disconnect {
    let mut last_data = Instant::now();
    loop {
        let Some(mut next) = queued.recv().await else {
            return Disconnect::ClosedByClient;
        };
        loop {
            let pushed = match next {
                Outbound::Request(frame, permit) => {
                    last_data = Instant::now();
                    let pushed = writer.push_text(&frame, Compression::Deflate);
                    drop(permit);
                    pushed
                }
                Outbound::Control(frame) => {
                    last_data = Instant::now();
                    writer.push_text(&frame, Compression::Deflate)
                }
                // Uncompressed, so an idle connection needs no compressor.
                Outbound::Ping => writer.push_text(PING, Compression::Off),
                Outbound::Close => return Disconnect::ClosedByClient,
            };
            if let Err(error) = pushed {
                return Disconnect::Lost(error.to_string());
            }
            match queued.try_recv() {
                Ok(more) if writer.buffered() < 64 * 1024 => next = more,
                Ok(more) => {
                    if let Err(error) = writer.flush().await {
                        return Disconnect::Lost(error.to_string());
                    }
                    next = more;
                }
                Err(_) => break,
            }
        }
        if let Err(error) = writer.flush().await {
            return Disconnect::Lost(error.to_string());
        }
        // A connection that only pings frees its compressor at the next ping.
        if writer.holds_compressor() && last_data.elapsed() >= idle {
            writer.release_compressor();
        }
    }
}

/// Pings a quiet socket and gives it up when nothing answers. A timeout only starts once a ping
/// was really sent, so a suspended process never drops a socket it did not probe.
async fn ping_loop(
    shared: &Shared,
    frames: &mpsc::WeakUnboundedSender<Outbound>,
    options: &ClientOptions,
) -> Disconnect {
    let interval = options.ping_interval;
    let reply_window = interval.min(MAX_PING_REPLY_GRACE);
    let coalesced_idle = (interval / 4).min(MIN_COALESCED_PING_IDLE);
    let mut group = options.ping_group.as_ref().map(|group| {
        let member = group.0.members.fetch_add(1, Ordering::Relaxed) + 1;
        (group, group.0.due.subscribe(), member)
    });
    let mut joined = false;
    loop {
        let now = Instant::now();
        let coalesced = std::mem::take(&mut joined);
        let (send, wake) = {
            let mut liveness = lock(&shared.liveness);
            match liveness.first_ping {
                Some(first) => {
                    let timeout =
                        (liveness.last_inbound + options.ping_timeout).max(first + reply_window);
                    if now >= timeout {
                        return Disconnect::PingTimeout;
                    }
                    let last = liveness.last_ping.unwrap_or(first);
                    let due = now >= last + interval;
                    if due || (coalesced && now >= last + coalesced_idle) {
                        liveness.last_ping = Some(now);
                        (Some(due), now)
                    } else {
                        (None, timeout.min(last + interval))
                    }
                }
                None => {
                    let next = liveness.last_inbound + interval;
                    let due = now >= next;
                    if due || (coalesced && now >= liveness.last_inbound + coalesced_idle) {
                        liveness.first_ping = Some(now);
                        liveness.last_ping = Some(now);
                        (Some(due), now)
                    } else {
                        (None, next)
                    }
                }
            }
        };
        if let Some(due) = send {
            match frames.upgrade() {
                Some(frames) => drop(frames.send(Outbound::Ping)),
                None => return Disconnect::ClosedByClient,
            }
            // Only a due ping wakes the others, so early pings never cascade.
            if let (true, Some((group, _, member))) = (due, &group) {
                group
                    .0
                    .due
                    .send_modify(|last| *last = (last.0 + 1, *member));
            }
            continue;
        }
        let sleep = tokio::time::sleep_until(wake);
        match &mut group {
            Some((_, due, member)) => {
                tokio::select! {
                    () = sleep => {}
                    // The group outlives this loop, so the channel cannot close.
                    Ok(()) = due.changed() => joined = due.borrow_and_update().1 != *member,
                }
            }
            None => sleep.await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_for_parts_and_batched_acks() {
        let cases = [
            ("ws://host/ws", "host:80", "/ws?frameParts=1&ackWindow=4"),
            (
                "ws://127.0.0.1:3773/ws?wsTicket=a&ackWindow=9",
                "127.0.0.1:3773",
                "/ws?wsTicket=a&frameParts=1&ackWindow=4",
            ),
            ("wss://[::1]", "[::1]:443", "/?frameParts=1&ackWindow=4"),
            (
                "ws://[::1]:9/ws#x",
                "[::1]:9",
                "/ws?frameParts=1&ackWindow=4",
            ),
        ];
        for (url, address, target) in cases {
            let parsed = parse_url(url).unwrap();
            assert_eq!(
                (parsed.address.as_str(), parsed.target.as_str()),
                (address, target)
            );
        }
        for bad in ["http://host", "host", "ws://", "ws://a@b", "ws://h /x"] {
            assert!(parse_url(bad).is_err(), "{bad}");
        }
    }
}
