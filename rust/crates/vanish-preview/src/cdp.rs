//! A small client for the Chrome DevTools Protocol over the browser's debugging pipe.
//!
//! One thread reads the pipe. It hands every event to its session's handler and completes every
//! answer in the order the browser sent them, so whoever waits for an answer finds the state that
//! the events before it left.

use std::collections::HashMap;
use std::future::Future;
use std::io::{Read, Write};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use tokio::sync::{oneshot, watch};

/// Safe SWAR search for NUL (0), avoiding byte-by-byte scanning on large CDP screenshots/events.
#[optimize(speed)]
fn find_nul(bytes: &[u8]) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let (chunks, tail) = bytes.as_chunks::<8>();
    let mut offset = 0usize;
    for chunk in chunks {
        let word = u64::from_ne_bytes(*chunk);
        if word.wrapping_sub(LO) & !word & HI != 0 {
            for (i, &b) in chunk.iter().enumerate() {
                if b == 0 {
                    return Some(offset + i);
                }
            }
        }
        offset += 8;
    }
    for (i, &b) in tail.iter().enumerate() {
        if b == 0 {
            return Some(offset + i);
        }
    }
    None
}

/// Commands the browser has not read yet. It reads at once unless it hangs.
const QUEUED_COMMANDS: usize = 8192;
/// An answer is at most a picture of a whole page or a recording.
const MAX_ANSWER_BYTES: usize = 256 * 1024 * 1024;
/// How long an event is can be the page's choice: it has addresses, titles and what a page logs.
const MAX_EVENT_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum CdpError {
    #[error("{message}")]
    Refused {
        method: &'static str,
        message: String,
    },
    #[error("Target page, context or browser has been closed")]
    Closed,
    #[error("Target crashed")]
    Crashed,
    #[error("the browser answered {method} in an unknown form: {detail}")]
    Unreadable {
        method: &'static str,
        detail: String,
    },
}

impl CdpError {
    #[must_use]
    pub fn is_closed(&self) -> bool {
        matches!(self, Self::Closed | Self::Crashed)
    }
}

/// What a session does with its events. Called on the reading thread, in order: it must not block.
pub trait Events: Send + Sync {
    fn event(&self, method: &str, params: &RawValue);
}

type Callback = Box<dyn FnOnce(Result<&RawValue, CdpError>) + Send>;

struct Pending {
    method: &'static str,
    session: Option<Arc<str>>,
    done: Callback,
}

#[derive(Default)]
struct Table {
    pending: HashMap<u64, Pending>,
    handlers: HashMap<Arc<str>, Arc<dyn Events>>,
    root: Option<Arc<dyn Events>>,
    crashed: Vec<Arc<str>>,
    closed: bool,
}

struct Shared {
    next: AtomicU64,
    commands: Mutex<Option<SyncSender<Vec<u8>>>>,
    table: Mutex<Table>,
    closed: watch::Sender<bool>,
}

#[derive(Clone)]
pub struct Connection(Arc<Shared>);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Incoming<'a> {
    id: Option<u64>,
    #[serde(borrow)]
    session_id: Option<std::borrow::Cow<'a, str>>,
    #[serde(borrow)]
    method: Option<std::borrow::Cow<'a, str>>,
    #[serde(borrow)]
    params: Option<&'a RawValue>,
    #[serde(borrow)]
    result: Option<&'a RawValue>,
    #[serde(borrow)]
    error: Option<Refusal<'a>>,
}

#[derive(Deserialize)]
struct Refusal<'a> {
    #[serde(borrow)]
    message: std::borrow::Cow<'a, str>,
    #[serde(borrow)]
    data: Option<&'a RawValue>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Outgoing<'a, P> {
    id: u64,
    method: &'a str,
    params: P,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_id: Option<&'a str>,
}

/// For commands without parameters.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Nothing {}

/// For answers nobody reads.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Ignored {}

impl Connection {
    /// Speaks the protocol over these ends of the browser's pipes until either closes.
    ///
    /// # Errors
    /// When the system gives no thread.
    pub fn open(
        from_browser: impl Read + Send + 'static,
        mut to_browser: impl Write + Send + 'static,
    ) -> std::io::Result<Self> {
        let (commands, queue) = sync_channel::<Vec<u8>>(QUEUED_COMMANDS);
        let connection = Self(Arc::new(Shared {
            next: AtomicU64::new(1),
            commands: Mutex::new(Some(commands)),
            table: Mutex::default(),
            closed: watch::Sender::new(false),
        }));
        let writing = connection.clone();
        std::thread::Builder::new()
            .name("browser-write".to_owned())
            .spawn(move || {
                while let Ok(command) = queue.recv() {
                    if to_browser.write_all(&command).is_err() {
                        writing.close();
                        return;
                    }
                }
            })?;
        let reading = connection.clone();
        std::thread::Builder::new()
            .name("browser-read".to_owned())
            .spawn(move || {
                reading.read(from_browser, MAX_EVENT_BYTES, MAX_ANSWER_BYTES);
                reading.close();
            })?;
        Ok(connection)
    }

    fn table(&self) -> MutexGuard<'_, Table> {
        self.0.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read(&self, mut from: impl Read, longest_event: usize, longest_answer: usize) {
        let mut buffer: Vec<u8> = Vec::with_capacity(64 * 1024);
        let mut chunk = vec![0; 256 * 1024];
        let mut searched = 0;
        // The rest of a message that is too long is still coming.
        let mut skipping = false;
        loop {
            let read = match from.read(&mut chunk) {
                Ok(0) => return,
                Ok(read) => read,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            };
            let mut new = chunk.get(..read).unwrap_or_default();
            if skipping {
                let Some(end) = find_nul(new) else {
                    continue;
                };
                new = new.get(end + 1..).unwrap_or_default();
                skipping = false;
            }
            buffer.extend_from_slice(new);
            let mut start = 0;
            while let Some(end) = buffer.get(searched..).and_then(find_nul) {
                let end = searched + end;
                self.incoming(buffer.get(start..end).unwrap_or_default());
                start = end + 1;
                searched = start;
            }
            buffer.drain(..start);
            searched = buffer.len();
            if buffer.len() > longest_event {
                let answered = answered(&buffer);
                if answered.is_none() || buffer.len() > longest_answer {
                    self.too_long(answered);
                    buffer = Vec::with_capacity(64 * 1024);
                    searched = 0;
                    skipping = true;
                }
            }
            if buffer.is_empty() && buffer.capacity() > 4 * 1024 * 1024 {
                buffer = Vec::with_capacity(64 * 1024);
            }
        }
    }

    /// Gives up a message, not the browser: a page alone can make one that is too long.
    fn too_long(&self, answered: Option<u64>) {
        let pending = answered.and_then(|id| self.table().pending.remove(&id));
        match pending {
            Some(pending) => (pending.done)(Err(CdpError::Unreadable {
                method: pending.method,
                detail: "it is too long".to_owned(),
            })),
            None => tracing::warn!("the preview browser sent a message that is too long"),
        }
    }

    fn incoming(&self, message: &[u8]) {
        let message: Incoming<'_> = match serde_json::from_slice(message) {
            Ok(message) => message,
            Err(error) => {
                tracing::warn!(%error, "the preview browser sent something unreadable");
                return;
            }
        };
        if let Some(id) = message.id {
            let Some(pending) = self.table().pending.remove(&id) else {
                return;
            };
            let answer = match (message.result, message.error) {
                (Some(result), _) => Ok(result),
                (None, Some(error)) => Err(CdpError::Refused {
                    method: pending.method,
                    message: match error.data {
                        Some(data) => format!(
                            "Protocol error ({}): {} {}",
                            pending.method, error.message, data
                        ),
                        None => format!("Protocol error ({}): {}", pending.method, error.message),
                    },
                }),
                (None, None) => Err(CdpError::Closed),
            };
            (pending.done)(answer);
            return;
        }
        let (Some(method), Some(params)) = (message.method, message.params) else {
            return;
        };
        let handler = {
            let table = self.table();
            match &message.session_id {
                Some(session) => table.handlers.get(session.as_ref()).cloned(),
                None => table.root.clone(),
            }
        };
        if let Some(handler) = handler {
            handler.event(&method, params);
        }
    }

    /// The browser's own session.
    #[must_use]
    pub fn root(&self) -> Session {
        Session {
            connection: self.clone(),
            id: None,
        }
    }

    #[must_use]
    pub fn session(&self, id: &str) -> Session {
        Session {
            connection: self.clone(),
            id: Some(id.into()),
        }
    }

    /// Ends the conversation: every waiting command fails, and the browser ends itself once its
    /// pipe is closed.
    pub fn close(&self) {
        self.0
            .commands
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let (pending, handlers) = {
            let mut table = self.table();
            table.closed = true;
            table.crashed.clear();
            (
                std::mem::take(&mut table.pending),
                (std::mem::take(&mut table.handlers), table.root.take()),
            )
        };
        for (_, pending) in pending {
            (pending.done)(Err(CdpError::Closed));
        }
        drop(handlers);
        self.0.closed.send_replace(true);
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        *self.0.closed.borrow()
    }

    /// Resolves when the browser is gone.
    pub async fn closed(&self) {
        let mut closed = self.0.closed.subscribe();
        // The sender lives as long as `self`.
        let _ = closed.wait_for(|closed| *closed).await;
    }
}

#[derive(Clone)]
pub struct Session {
    connection: Connection,
    id: Option<Arc<str>>,
}

impl Session {
    #[must_use]
    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    #[must_use]
    pub fn id(&self) -> &str {
        self.id.as_deref().unwrap_or_default()
    }

    #[must_use]
    pub fn is(&self, other: &Self) -> bool {
        self.id == other.id
    }

    /// Takes this session's events from now on.
    pub fn listen(&self, handler: Arc<dyn Events>) {
        let mut table = self.connection.table();
        if table.closed {
            return;
        }
        match &self.id {
            Some(id) => {
                table.handlers.insert(Arc::clone(id), handler);
            }
            None => table.root = Some(handler),
        }
    }

    /// Fails what the session still waits for. Its target is gone or crashed.
    pub fn end(&self, why: &CdpError) {
        let Some(id) = &self.id else { return };
        let (pending, handler) = {
            let mut table = self.connection.table();
            let handler = if *why == CdpError::Crashed {
                table.crashed.push(Arc::clone(id));
                None
            } else {
                table.crashed.retain(|crashed| crashed != id);
                table.handlers.remove(id)
            };
            let waiting: Vec<u64> = table
                .pending
                .iter()
                .filter(|(_, pending)| pending.session.as_ref() == Some(id))
                .map(|(id, _)| *id)
                .collect();
            let pending: Vec<Pending> = waiting
                .iter()
                .filter_map(|id| table.pending.remove(id))
                .collect();
            (pending, handler)
        };
        for pending in pending {
            (pending.done)(Err(why.clone()));
        }
        drop(handler);
    }

    /// Sends a command now; `done` runs on the reading thread, before the events after the answer.
    pub fn send(&self, method: &'static str, params: impl Serialize, done: Callback) {
        let shared = &self.connection.0;
        let id = shared.next.fetch_add(1, Ordering::Relaxed);
        let command = serde_json::to_vec(&Outgoing {
            id,
            method,
            params,
            session_id: self.id.as_deref(),
        });
        let mut command = match command {
            Ok(command) => command,
            Err(error) => {
                return done(Err(CdpError::Unreadable {
                    method,
                    detail: error.to_string(),
                }));
            }
        };
        command.push(0);
        let refused = {
            let mut table = self.connection.table();
            if table.closed {
                Some(CdpError::Closed)
            } else if self
                .id
                .as_ref()
                .is_some_and(|id| table.crashed.contains(id))
            {
                Some(CdpError::Crashed)
            } else {
                table.pending.insert(
                    id,
                    Pending {
                        method,
                        session: self.id.clone(),
                        done,
                    },
                );
                let commands = shared
                    .commands
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                match commands.as_ref().map(|commands| commands.try_send(command)) {
                    Some(Ok(())) => return,
                    Some(Err(TrySendError::Full(_))) => {
                        tracing::warn!("the preview browser stopped reading its commands");
                    }
                    Some(Err(TrySendError::Disconnected(_))) | None => {}
                }
                drop(commands);
                drop(table);
                self.connection.close();
                return;
            }
        };
        if let Some(error) = refused {
            done(Err(error));
        }
    }

    /// Sends a command now, not when the result is awaited, so that commands keep their order.
    pub fn call<R: DeserializeOwned + Send + 'static>(
        &self,
        method: &'static str,
        params: impl Serialize,
    ) -> Answer<R> {
        let (sender, receiver) = oneshot::channel();
        self.send(
            method,
            params,
            Box::new(move |answer| {
                let answer = answer.and_then(|result| read(method, result));
                // Nobody waits any more.
                let _ = sender.send(answer);
            }),
        );
        Answer(receiver)
    }

    /// Sends a command whose outcome changes nothing.
    pub fn post(&self, method: &'static str, params: impl Serialize) {
        self.send(method, params, Box::new(|_| {}));
    }
}

/// The answer of a command that was sent already.
pub struct Answer<R>(oneshot::Receiver<Result<R, CdpError>>);

impl<R> Future for Answer<R> {
    type Output = Result<R, CdpError>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.0)
            .poll(context)
            .map(|answer| answer.unwrap_or(Err(CdpError::Closed)))
    }
}

/// The command that a message answers, by its first bytes. An event has none.
fn answered(message: &[u8]) -> Option<u64> {
    let rest = message.strip_prefix(br#"{"id":"#)?;
    let end = rest.iter().position(|byte| !byte.is_ascii_digit())?;
    std::str::from_utf8(rest.get(..end)?).ok()?.parse().ok()
}

pub(crate) fn read<R: DeserializeOwned>(
    method: &'static str,
    value: &RawValue,
) -> Result<R, CdpError> {
    serde_json::from_str(value.get()).map_err(|error| CdpError::Unreadable {
        method,
        detail: error.to_string(),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::Value;

    use super::*;

    /// Gives a few bytes at a time, as a pipe does with a long message.
    struct Pieces<'a>(&'a [u8]);

    impl Read for Pieces<'_> {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            let most = into.len().min(50);
            self.0.read(into.get_mut(..most).unwrap_or_default())
        }
    }

    #[tokio::test]
    async fn a_message_that_is_too_long_fails_alone() {
        let (from_browser, _open) = std::io::pipe().unwrap();
        let connection = Connection::open(from_browser, std::io::sink()).unwrap();
        let ask = || {
            connection
                .root()
                .call::<Value>("Page.captureScreenshot", Nothing {})
        };
        let (first, second, third) = (ask(), ask(), ask());
        let event = format!(
            r#"{{"method":"Log.entryAdded","params":"{}"}}"#,
            "x".repeat(300)
        );
        let picture =
            |id: u64, length: usize| format!(r#"{{"id":{id},"result":"{}"}}"#, "y".repeat(length));
        let said = [
            event,
            picture(1, 900),
            picture(2, 5_000),
            picture(3, 1),
            String::new(),
        ];
        connection.read(Pieces(said.join("\0").as_bytes()), 100, 1_000);
        assert_eq!(first.await, Ok("y".repeat(900).into()));
        assert_eq!(
            second.await,
            Err(CdpError::Unreadable {
                method: "Page.captureScreenshot",
                detail: "it is too long".to_owned(),
            })
        );
        assert_eq!(third.await, Ok("y".into()));
        assert!(!connection.is_closed());
    }
}
