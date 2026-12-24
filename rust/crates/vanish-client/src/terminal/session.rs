//! A terminal of a server: its screen, kept up by its output stream.
//!
//! Output never passes the UI thread. The client thread takes it off the connection and hands it
//! on unread; one thread for all terminals decodes it and prints it on each [`Screen`]. Every
//! queue between is short, so a program that prints faster than that waits at the server.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use parking_lot::{Mutex, MutexGuard};
use tokio::sync::{mpsc, watch};
use vanish_contracts::{TerminalAttachStreamEvent, TerminalSessionSnapshot, TerminalSessionStatus};
use vanish_rpc::Json;

use super::frame::Theme;
use super::screen::{Screen, Size, pieces};
use super::wire::{self, Input};
use crate::errors::CommandError;
use crate::{Client, Id, ServerKey};

/// Chunks of output waiting to be printed.
const WAITING_CHUNKS: usize = 4;
/// Output printed before the view gets a turn to read the screen.
const SLICE: usize = 16 * 1024;
/// The view is woken at most this often.
const WAKE_EVERY: Duration = Duration::from_millis(16);

/// What a terminal is and how its shell starts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TerminalSpec {
    pub thread: Id,
    pub terminal: String,
    pub cwd: Option<String>,
    pub worktree_path: Option<String>,
    pub env: IndexMap<String, String>,
    pub stop_on_settle: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TerminalStatus {
    /// Nothing is known yet.
    #[default]
    Connecting,
    Starting,
    Running,
    /// The shell ended.
    Exited,
    /// Somebody closed the terminal.
    Closed,
    Failed,
}

/// Everything about a terminal but its screen.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TerminalState {
    pub status: TerminalStatus,
    pub exit_code: Option<i64>,
    /// The signal that ended the shell, not on Windows.
    pub exit_signal: Option<i64>,
    pub error: Option<String>,
}

pub(super) struct Inner {
    pub screen: Screen,
    pub state: TerminalState,
    theme: Theme,
    /// Pixels of a cell, for programs that ask.
    cell: (u16, u16),
    /// The size that fits the view.
    fitting: Option<Size>,
    /// The size the shell has: that of the smallest view of it anywhere.
    shared: Option<Size>,
    pub pid: Option<u64>,
    pub conditional_writes: bool,
    pub generation: Option<String>,
    pub sequence: Option<u64>,
    /// Counts subscriptions; chunks of older ones are dropped.
    pub attempt: u64,
    /// The server answered since the view opened: later subscriptions only resume.
    pub answered: bool,
}

type Wake = Arc<dyn Fn() + Send + Sync>;

pub(super) struct Shared {
    pub server: ServerKey,
    pub spec: TerminalSpec,
    inner: Mutex<Inner>,
    wake: Mutex<Option<Wake>>,
    /// The view was woken and has not looked yet.
    woken: AtomicBool,
}

/// What the client thread hands on.
pub(super) struct Message {
    pub attempt: u64,
    pub what: What,
}

pub(super) enum What {
    Chunk(Vec<Json>),
    Failed(CommandError),
}

/// A terminal. Dropping it forgets the screen; the shell goes on at the server.
pub struct Terminal {
    pub(super) shared: Arc<Shared>,
    client: wire::Handle,
    messages: mpsc::Sender<Message>,
    input: mpsc::UnboundedSender<Input>,
    sizes: watch::Sender<Option<Size>>,
    /// The subscription, while the terminal is shown.
    following: Mutex<Option<wire::Running>>,
    _writing: wire::Running,
}

impl Client {
    /// A terminal of a chat. Nothing is asked of the server until it is shown.
    #[must_use]
    pub fn terminal(&self, server: ServerKey, spec: TerminalSpec) -> Terminal {
        let shared = Arc::new(Shared::new(server, spec));
        let (messages, waiting) = mpsc::channel(WAITING_CHUNKS);
        let (input, typed) = mpsc::unbounded_channel();
        let (sizes, wanted) = watch::channel(None);
        let client = self.terminal_handle();
        client.printing(print(shared.clone(), waiting, input.clone()));
        let writing = client.writing(shared.clone(), typed, wanted);
        Terminal {
            shared,
            client,
            messages,
            input,
            sizes,
            following: Mutex::new(None),
            _writing: writing,
        }
    }
}

impl Terminal {
    #[must_use]
    pub fn spec(&self) -> &TerminalSpec {
        &self.shared.spec
    }

    #[must_use]
    pub fn server(&self) -> &ServerKey {
        &self.shared.server
    }

    /// Follows the output. A shell that is not running is started. `wake` is called from another
    /// thread when there is something new to read, and then not again before [`Terminal::read`].
    pub fn show(
        &self,
        size: Size,
        cell: (u16, u16),
        theme: Theme,
        wake: impl Fn() + Send + Sync + 'static,
    ) {
        {
            let mut inner = self.shared.lock();
            inner.theme = theme;
            inner.cell = cell;
            inner.answered = false;
            inner.fit(size);
        }
        *self.shared.wake.lock() = Some(Arc::new(wake));
        self.shared.woken.store(false, Ordering::Release);
        self.sizes.send_replace(None);
        let running = self
            .client
            .following(self.shared.clone(), self.messages.clone());
        *self.following.lock() = Some(running);
    }

    /// Stops following. The screen stays as it is, and showing it again brings what was missed.
    pub fn hide(&self) {
        *self.following.lock() = None;
        *self.shared.wake.lock() = None;
        self.shared.lock().screen.rest();
    }

    #[must_use]
    pub fn is_shown(&self) -> bool {
        self.following.lock().is_some()
    }

    /// The view has a new size. The shell hears of it once it stays.
    pub fn resize(&self, size: Size) {
        self.shared.lock().fit(size);
        self.sizes.send_replace(Some(size));
    }

    /// Sends what was typed or pasted.
    pub fn write(&self, text: String) {
        self.send(text, false);
    }

    /// Sends bytes, one per character: the old mouse reports.
    pub fn write_bytes(&self, bytes: String) {
        self.send(bytes, true);
    }

    fn send(&self, text: String, binary: bool) {
        if text.is_empty() {
            return;
        }
        // Fails only when the client has stopped, and then nobody is there to read it.
        let _ = self.input.send(Input {
            text,
            binary,
            reply: false,
        });
    }

    /// Reads or changes the screen. Output waits meanwhile, so be brief.
    pub fn read<R>(&self, read: impl FnOnce(&mut Screen) -> R) -> R {
        self.shared.woken.store(false, Ordering::Release);
        read(&mut self.shared.lock().screen)
    }

    #[must_use]
    pub fn state(&self) -> TerminalState {
        self.shared.lock().state.clone()
    }
}

impl Shared {
    fn new(server: ServerKey, spec: TerminalSpec) -> Self {
        Self {
            server,
            spec,
            inner: Mutex::new(Inner::new()),
            wake: Mutex::new(None),
            woken: AtomicBool::new(false),
        }
    }

    pub fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock()
    }

    fn wake(&self) {
        if self.woken.swap(true, Ordering::AcqRel) {
            return;
        }
        let wake = self.wake.lock().clone();
        if let Some(wake) = wake {
            wake();
        }
    }
}

impl Inner {
    fn new() -> Self {
        Self {
            screen: Screen::new(Size { cols: 80, rows: 24 }),
            state: TerminalState::default(),
            theme: Theme::default(),
            cell: (8, 16),
            fitting: None,
            shared: None,
            pid: None,
            conditional_writes: false,
            generation: None,
            sequence: None,
            attempt: 0,
            answered: false,
        }
    }

    pub fn fitting(&self) -> Size {
        self.fitting.unwrap_or_else(|| self.screen.size())
    }

    fn fit(&mut self, size: Size) {
        self.fitting = Some(size);
        self.apply_size();
    }

    fn share(&mut self, cols: Option<u64>, rows: Option<u64>) {
        let (Some(cols), Some(rows)) = (cols, rows) else {
            return;
        };
        if let (Ok(cols), Ok(rows)) = (u16::try_from(cols), u16::try_from(rows)) {
            self.shared = Some(Size { cols, rows });
            self.apply_size();
        }
    }

    fn apply_size(&mut self) {
        let fitting = self.fitting();
        let size = self.shared.map_or(fitting, |shared| Size {
            cols: shared.cols.min(fitting.cols),
            rows: shared.rows.min(fitting.rows),
        });
        self.screen.resize(size);
    }

    fn set_status(&mut self, status: TerminalStatus) {
        if matches!(status, TerminalStatus::Exited | TerminalStatus::Closed) {
            self.pid = None;
        }
        self.state = TerminalState {
            status,
            ..TerminalState::default()
        };
    }

    fn take_snapshot(&mut self, snapshot: TerminalSessionSnapshot, restarted: bool) {
        self.share(snapshot.cols, snapshot.rows);
        let goes_on = !restarted
            && snapshot.incremental == Some(true)
            && snapshot.session_generation.is_some()
            && snapshot.session_generation == self.generation;
        if goes_on {
            let known =
                matches!((snapshot.sequence, self.sequence), (Some(new), Some(old)) if new <= old);
            if !known {
                self.screen.feed(&snapshot.history);
            }
        } else {
            self.screen.reset();
            self.screen.feed(&snapshot.history);
            self.sequence = None;
        }
        self.screen
            .feed(unfinished(snapshot.history_sequence_state));
        // Questions in old output were answered when it was new.
        self.screen.take_replies(&self.theme, self.cell);
        self.generation = snapshot.session_generation;
        self.sequence = self.sequence.max(snapshot.sequence);
        self.conditional_writes = snapshot.supports_conditional_writes == Some(true);
        self.set_status(match snapshot.status {
            TerminalSessionStatus::Starting => TerminalStatus::Starting,
            TerminalSessionStatus::Running => TerminalStatus::Running,
            TerminalSessionStatus::Exited => TerminalStatus::Exited,
            _ => TerminalStatus::Failed,
        });
        self.pid = snapshot.pid;
        self.state.exit_code = snapshot.exit_code;
        self.state.exit_signal = snapshot.exit_signal;
        self.state.error = snapshot.error;
        self.answered = true;
    }

    /// Takes everything but output.
    fn take_event(&mut self, event: TerminalAttachStreamEvent) {
        match event {
            TerminalAttachStreamEvent::Snapshot(event) => self.take_snapshot(event.snapshot, false),
            TerminalAttachStreamEvent::Restarted(event) => self.take_snapshot(event.snapshot, true),
            TerminalAttachStreamEvent::Exited(event) => {
                self.set_status(TerminalStatus::Exited);
                self.state.exit_code = event.exit_code;
                self.state.exit_signal = event.exit_signal;
            }
            TerminalAttachStreamEvent::Closed(_) => {
                self.set_status(TerminalStatus::Closed);
                self.generation = None;
                self.sequence = None;
            }
            TerminalAttachStreamEvent::Error(event) => {
                self.set_status(TerminalStatus::Failed);
                self.state.error = Some(event.message);
            }
            TerminalAttachStreamEvent::Cleared(event) => {
                self.screen.reset();
                if let Some(pending) = event.pending_control_sequence {
                    self.screen.feed(&pending);
                }
                self.generation = None;
                self.sequence = None;
            }
            TerminalAttachStreamEvent::Activity(event) => self.share(event.cols, event.rows),
            _ => {}
        }
    }

    /// Whether output with this number is new.
    fn advance(&mut self, sequence: Option<u64>) -> bool {
        if let (Some(new), Some(old)) = (sequence, self.sequence)
            && new <= old
        {
            return false;
        }
        self.sequence = sequence.or(self.sequence);
        if self.state.status == TerminalStatus::Closed {
            self.state.status = TerminalStatus::Running;
        }
        self.state.error = None;
        true
    }
}

/// A start for the rest of a sequence whose own start was cut from the history, that makes a
/// terminal pass over it. The states are those of `packages/contracts/src/terminal.ts`.
fn unfinished(state: Option<u64>) -> &'static str {
    match state.unwrap_or(0) & 7 {
        1 => "\x1b",
        2 => "\x1b ",
        3 => "\x1b[ 0",
        4 | 5 => "\x1b_",
        6 => "\x1b]99999;",
        _ => "",
    }
}

/// Prints what arrives until the terminal is dropped.
async fn print(
    shared: Arc<Shared>,
    mut messages: mpsc::Receiver<Message>,
    replies: mpsc::UnboundedSender<Input>,
) {
    let mut woke = Instant::now();
    let mut due: Option<Instant> = None;
    loop {
        let (held, search) = {
            let inner = shared.lock();
            (inner.screen.held_until(), inner.screen.find_due())
        };
        tokio::select! {
            message = messages.recv() => {
                let Some(message) = message else {
                    return;
                };
                take(&shared, message, &replies).await;
            }
            () = until(due), if due.is_some() => {}
            () = until(held), if held.is_some() => {
                let mut inner = shared.lock();
                if inner.screen.held_until().is_some_and(|held| held <= Instant::now()) {
                    inner.screen.release();
                }
            }
            // The last output can come right after a search, and then nothing wakes the view again.
            () = until(search), if search.is_some() => shared.lock().screen.repeat_find(),
        }
        // The first change shows at once; a stream of them at the pace of the screen.
        let next = woke + WAKE_EVERY;
        let now = Instant::now();
        if now >= next {
            shared.wake();
            woke = now;
            due = None;
        } else {
            due = Some(next);
        }
        tokio::task::yield_now().await;
    }
}

async fn until(time: Option<Instant>) {
    if let Some(time) = time {
        tokio::time::sleep_until(time.into()).await;
    }
}

async fn take(shared: &Shared, message: Message, replies: &mpsc::UnboundedSender<Input>) {
    let chunk = match message.what {
        What::Chunk(chunk) => chunk,
        What::Failed(error) => {
            let mut inner = shared.lock();
            if inner.attempt == message.attempt {
                inner.set_status(TerminalStatus::Failed);
                inner.state.error = Some(error.to_string());
            }
            return;
        }
    };
    for value in chunk {
        let event = match vanish_contracts::json::from_str(value.get()) {
            Ok(event) => event,
            Err(error) => {
                let mut inner = shared.lock();
                inner.state.error = Some(format!("The server sent something unreadable: {error}"));
                continue;
            }
        };
        let TerminalAttachStreamEvent::Output(output) = event else {
            let mut inner = shared.lock();
            if inner.attempt == message.attempt {
                inner.take_event(event);
            }
            continue;
        };
        let mut first = true;
        for slice in pieces(&output.data, SLICE) {
            let answer = {
                let mut inner = shared.lock();
                if inner.attempt != message.attempt || (first && !inner.advance(output.sequence)) {
                    break;
                }
                first = false;
                let Inner {
                    screen,
                    theme,
                    cell,
                    ..
                } = &mut *inner;
                screen.feed(slice);
                let answer = screen.take_replies(theme, *cell);
                // The view may be waiting to read; without this it could wait for long.
                MutexGuard::unlock_fair(inner);
                answer
            };
            if !answer.is_empty() {
                let _ = replies.send(Input {
                    text: answer,
                    binary: false,
                    reply: true,
                });
            }
        }
        // Other terminals print on this thread too.
        tokio::task::yield_now().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_search_sees_the_last_output_with_nobody_reading() {
        let spec = TerminalSpec {
            thread: Id::from("chat"),
            terminal: "term-1".to_owned(),
            ..TerminalSpec::default()
        };
        let shared = Arc::new(Shared::new(ServerKey::new("server"), spec));
        let (messages, waiting) = mpsc::channel(WAITING_CHUNKS);
        let (replies, _answers) = mpsc::unbounded_channel();
        let printing = tokio::spawn(print(shared.clone(), waiting, replies));
        shared.lock().screen.find("q");
        // The second one comes too soon after the search of the first.
        for text in ["q", "q"] {
            let event = format!(
                r#"{{"type":"output","threadId":"chat","terminalId":"term-1","data":"{text}"}}"#
            );
            let chunk = vec![serde_json::value::RawValue::from_string(event).unwrap()];
            messages
                .send(Message {
                    attempt: 0,
                    what: What::Chunk(chunk),
                })
                .await
                .unwrap();
        }
        let found = async {
            while shared.lock().screen.find_state().count < 2 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(60), found)
            .await
            .unwrap();
        assert_eq!(shared.lock().screen.find_due(), None);
        printing.abort();
    }
}
