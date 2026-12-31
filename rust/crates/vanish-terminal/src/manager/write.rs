//! Input: who may write, what has to wait, and split writes that must arrive unmixed.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

use super::session::Key;
use super::terminal::{HeldLine, Paste, RawInput, Terminal};
use super::{HostFuture, Inner, State, TerminalManager, key_of};
use crate::error::TerminalError;
use crate::types::{Phase, Status, WriteInput};

const PASTE_START: &str = "\x1b[200~";
const PASTE_END: &str = "\x1b[201~";
/// A sender that goes away mid-paste must not hold up everyone else.
const PASTE_IDLE: Duration = Duration::from_secs(15);
/// The longest line Linux keeps while the terminal reads whole lines; the rest is dropped.
const CANONICAL_LINE_BYTES: usize = 4095;
const RAW_PROBE_SPACING: Duration = Duration::from_millis(250);
/// Long enough for slow startup files; a shell with no line editor never reads raw.
const RAW_WAIT: Duration = Duration::from_secs(60);

type CanWrite<'a> = &'a (dyn Fn() -> HostFuture<'a, bool> + Send + Sync);

impl State {
    /// The first attached viewer to answer a query keeps answering until it detaches or falls
    /// behind.
    fn accepts_query_reply(&mut self, key: &Key, viewer_id: Option<&str>) -> bool {
        let Some(viewers) = self.viewers.get_mut(key) else {
            return viewer_id.is_none();
        };
        if let Some(id) = viewer_id {
            match viewers.get(id) {
                Some(viewer) if viewer.behind_streams == 0 => {
                    if viewer.answers_queries {
                        return true;
                    }
                }
                _ => return false,
            }
        }
        if viewers
            .values()
            .any(|v| v.answers_queries && v.behind_streams == 0)
        {
            return false;
        }
        for (id, viewer) in viewers {
            viewer.answers_queries = Some(id.as_str()) == viewer_id;
        }
        true
    }
}

/// Removes a held line and tells those behind it how it went.
struct Holding<'a> {
    terminal: &'a Terminal,
    line: Option<Arc<HeldLine>>,
    written: bool,
}

impl Drop for Holding<'_> {
    fn drop(&mut self) {
        let Some(line) = &self.line else {
            return;
        };
        let mut input = self.terminal.input();
        if input.held.as_ref().is_some_and(|h| Arc::ptr_eq(h, line)) {
            input.held = None;
        }
        line.written.send_replace(Some(self.written));
    }
}

fn encode(data: &str, binary: bool) -> Vec<u8> {
    if binary {
        // One byte per UTF-16 unit, as legacy mouse reports are sent.
        data.encode_utf16().map(|unit| unit as u8).collect()
    } else {
        data.as_bytes().to_vec()
    }
}

fn keep_tail(text: &str) -> String {
    let keep = PASTE_END.len() - 1;
    let skip = text.chars().count().saturating_sub(keep);
    text.chars().skip(skip).collect()
}

/// Watches until the shell reads raw, which its line editor does before drawing a prompt.
fn watch_raw_input(terminal: &Arc<Terminal>) -> watch::Receiver<Option<bool>> {
    let (sender, receiver) = watch::channel(None);
    let terminal = Arc::clone(terminal);
    tokio::spawn(async move {
        let mut exited = terminal.exited.subscribe();
        let ready = tokio::time::timeout(RAW_WAIT, async {
            loop {
                let output = terminal.output.notified();
                if terminal.has_exited() || terminal.pty.canonical_input() != Some(true) {
                    return;
                }
                tokio::select! {
                    () = output => {}
                    _ = exited.wait_for(|&e| e) => {}
                    () = tokio::time::sleep(Duration::from_secs(1)) => {}
                }
                tokio::time::sleep(RAW_PROBE_SPACING).await;
            }
        })
        .await
        .is_ok();
        // A watch that gave up leaves the next overlong write to look again.
        terminal.input().raw = if ready {
            RawInput::Raw
        } else {
            RawInput::GaveUp
        };
        sender.send_replace(Some(ready));
    });
    receiver
}

async fn close_idle_paste(terminal: Arc<Terminal>, id: u64, bracketed: bool) {
    let same = |p: &&Paste| p.id == id;
    loop {
        let (due, mut finished) = {
            let input = terminal.input();
            let Some(paste) = input.paste.as_ref().filter(same) else {
                return;
            };
            (paste.last_write + PASTE_IDLE, paste.finished.subscribe())
        };
        if Instant::now() >= due {
            break;
        }
        tokio::select! {
            _ = finished.changed() => return,
            () = tokio::time::sleep_until(due) => {}
        }
    }
    // A disconnected sender cannot close its bracket, so close it before releasing others.
    let _gate = terminal.gate.lock().await;
    if terminal.input().paste.as_ref().filter(same).is_none() {
        return;
    }
    if bracketed && let Err(error) = terminal.pty.write(PASTE_END.into()).await {
        tracing::warn!(%error, "failed to close an abandoned paste");
    }
    terminal.release_paste();
}

struct Writer<'a> {
    inner: &'a Inner,
    key: Key,
    terminal: Arc<Terminal>,
}

impl Writer<'_> {
    fn failed(&self, source: std::io::Error) -> TerminalError {
        TerminalError::Write {
            thread_id: self.key.0.clone(),
            terminal_id: self.key.1.clone(),
            pid: self.terminal.pty.pid(),
            source,
        }
    }

    fn refuse(&self, reason: &str) -> TerminalError {
        self.failed(std::io::Error::other(reason.to_owned()))
    }

    fn still_running(&self) -> bool {
        self.inner
            .state()
            .sessions
            .get(&self.key)
            .and_then(|s| s.running())
            .is_some_and(|t| Arc::ptr_eq(t, &self.terminal))
    }

    fn not_running(&self) -> TerminalError {
        TerminalError::NotRunning {
            thread_id: self.key.0.clone(),
            terminal_id: self.key.1.clone(),
        }
    }

    async fn send(&self, data: Vec<u8>) -> Result<(), TerminalError> {
        if let Some(session) = self.inner.state().sessions.get_mut(&self.key) {
            session.wake_poll(&self.inner.poll_changed);
            session.input_count += 1;
        }
        match self.terminal.pty.write(data).await {
            // What was typed into a process that has just ended is dropped.
            Err(error) if !self.terminal.has_exited() && self.still_running() => {
                Err(self.failed(error))
            }
            _ => Ok(()),
        }
    }

    /// A later chunk of a split write.
    async fn resume_paste(
        &self,
        input: &WriteInput,
        viewer: &str,
        phase: Phase,
    ) -> Result<bool, TerminalError> {
        let bracketed = input.bracketed_paste.is_some();
        let _gate = self.terminal.gate.lock().await;
        {
            let mut state = self.terminal.input();
            let Some(paste) = state
                .paste
                .as_mut()
                .filter(|p| p.owner == viewer && p.bracketed == bracketed)
            else {
                if phase == Phase::Abort {
                    return Ok(false);
                }
                return Err(self.refuse("Split terminal write is no longer active"));
            };
            let tail = format!("{}{}", paste.trailing, input.data);
            if bracketed && phase == Phase::End && !tail.ends_with(PASTE_END) {
                return Err(self.refuse("Missing end of bracketed paste"));
            }
            paste.last_write = Instant::now();
            if phase == Phase::Continue {
                paste.trailing = keep_tail(&tail);
            }
        }
        if phase == Phase::Continue {
            self.send(encode(&input.data, false)).await?;
            return Ok(false);
        }
        if phase == Phase::End {
            self.send(encode(&input.data, false)).await?;
        } else if bracketed {
            self.send(PASTE_END.into()).await?;
        }
        self.terminal.release_paste();
        Ok(false)
    }

    /// Makes an input line the kernel would cut wait for the shell's line editor, so that a
    /// command sent to a new shell arrives whole. False when it is to be dropped.
    async fn wait_for_line_editor<'t>(
        &self,
        input: &WriteInput,
        holding: &mut Holding<'t>,
    ) -> Result<bool, TerminalError> {
        let terminal = &self.terminal;
        let cancels = input.data.contains(['\x03', '\x04']);
        loop {
            // Input after a held line continues that line, so it keeps its place.
            let mut written = {
                let mut state = terminal.input();
                let Some(held) = state.held.as_ref() else {
                    break;
                };
                // Ctrl+C or Ctrl+D cancels the held line and reaches the shell at once.
                if cancels {
                    held.cancelled.send_replace(true);
                    held.written.send_replace(Some(false));
                    state.held = None;
                    break;
                }
                held.written.subscribe()
            };
            let written = written.wait_for(Option::is_some).await.map(|w| *w);
            if !self.still_running() {
                return Err(self.not_running());
            }
            if written.ok().flatten() != Some(true) {
                return Ok(false);
            }
        }
        let overlong = input
            .data
            .split(['\r', '\n'])
            .any(|line| line.len() > CANONICAL_LINE_BYTES);
        let mut raw = {
            let mut state = terminal.input();
            match &state.raw {
                RawInput::Raw => return Ok(true),
                RawInput::Watching(receiver) => receiver.clone(),
                RawInput::GaveUp if !overlong => return Ok(true),
                RawInput::Unwatched | RawInput::GaveUp => {
                    let receiver = watch_raw_input(terminal);
                    state.raw = RawInput::Watching(receiver.clone());
                    receiver
                }
            }
        };
        if !overlong {
            return Ok(true);
        }
        // A split write's first chunk stays cancellable even when it happens to end a line.
        let start = input.bracketed_paste.or(input.plain_write) == Some(Phase::Start);
        let mut cancelled = None;
        if !input.data.ends_with(['\r', '\n']) || start {
            let line = Arc::new(HeldLine {
                written: watch::Sender::new(None),
                cancelled: watch::Sender::new(false),
            });
            cancelled = Some(line.cancelled.subscribe());
            terminal.input().held = Some(Arc::clone(&line));
            holding.line = Some(line);
        }
        let cancel = async {
            match cancelled.as_mut() {
                Some(cancelled) => {
                    let _ = cancelled.wait_for(|&c| c).await;
                }
                None => std::future::pending().await,
            }
        };
        let ready = tokio::select! {
            ready = raw.wait_for(Option::is_some) => ready.ok().and_then(|r| *r) == Some(true),
            () = cancel => {
                return Err(self.refuse("Input cancelled before the shell was ready"));
            }
        };
        if !self.still_running() {
            return Err(self.not_running());
        }
        if !ready {
            return Err(self.refuse("The shell reads whole lines and would cut this input"));
        }
        Ok(true)
    }
}

impl Inner {
    /// True when the input reached the process.
    async fn write<'a>(
        &self,
        input: &WriteInput,
        viewer_id: Option<&str>,
        can_write: Option<CanWrite<'a>>,
    ) -> Result<bool, TerminalError> {
        let key = key_of(&input.thread_id, &input.terminal_id);
        let terminal = {
            let mut state = self.state();
            let Some(session) = state.sessions.get(&key) else {
                return Err(match input.expected_pid {
                    Some(_) => TerminalError::ProcessChanged,
                    None => TerminalError::SessionLookup {
                        thread_id: key.0,
                        terminal_id: key.1,
                    },
                });
            };
            if let Some(expected) = input.expected_pid
                && (session.pid() != Some(expected) || session.status != Status::Running)
            {
                return Err(TerminalError::ProcessChanged);
            }
            let exited = session.status == Status::Exited;
            let Some(terminal) = session.running().cloned() else {
                if exited {
                    return Ok(false);
                }
                return Err(TerminalError::NotRunning {
                    thread_id: key.0,
                    terminal_id: key.1,
                });
            };
            if input.reply && !state.accepts_query_reply(&key, viewer_id) {
                return Ok(false);
            }
            // Every viewer's emulator answers the queries it was handed, and some send replies
            // unmarked, so any write retires them.
            let delivered =
                viewer_id.and_then(|id| state.viewers.get(&key)?.get(id)?.delivered.clone());
            if let Some(delivered) = delivered
                && let Some(session) = state.sessions.get_mut(&key)
                && delivered.generation.is_none_or(|g| g == session.generation)
            {
                session
                    .omitted
                    .retain(|(sequence, _)| *sequence > delivered.sequence);
            }
            terminal
        };
        let writer = Writer {
            inner: self,
            key,
            terminal: Arc::clone(&terminal),
        };
        let phase = input.bracketed_paste.or(input.plain_write);
        let bracketed = input.bracketed_paste.is_some();
        if phase.is_some()
            && (viewer_id.is_none()
                || input.binary
                || input.reply
                || bracketed && input.plain_write.is_some())
        {
            return Err(writer.refuse("Invalid split terminal write"));
        }
        if let (Some(phase @ (Phase::Continue | Phase::End | Phase::Abort)), Some(viewer)) =
            (phase, viewer_id)
        {
            return writer.resume_paste(input, viewer, phase).await;
        }

        let mut holding = Holding {
            terminal: &terminal,
            line: None,
            written: false,
        };
        // Only a terminal that can say how it reads is ever held.
        if !input.reply
            && terminal.pty.canonical_input().is_some()
            && !writer.wait_for_line_editor(input, &mut holding).await?
        {
            return Ok(false);
        }
        // A write that waits for a paste belongs to the same process even if the session
        // restarts.
        let gate = loop {
            let gate = terminal.gate.lock().await;
            let active = terminal
                .input()
                .paste
                .as_ref()
                .map(|p| (p.owner.clone(), p.finished.subscribe()));
            if let Some((owner, mut finished)) = active {
                if phase == Some(Phase::Start) && viewer_id == Some(owner.as_str()) {
                    return Err(writer.refuse("Split terminal write already active"));
                }
                drop(gate);
                let _ = finished.changed().await;
                if !writer.still_running() {
                    return Err(writer.not_running());
                }
                continue;
            }
            if let Some(can_write) = can_write {
                if !can_write().await {
                    return Ok(false);
                }
                if !writer.still_running() {
                    return Err(TerminalError::ProcessChanged);
                }
            }
            break gate;
        };
        if holding.line.as_ref().is_some_and(|l| *l.cancelled.borrow()) {
            return Err(writer.refuse("Input cancelled before the shell was ready"));
        }
        let data = encode(&input.data, input.binary);
        match (phase, viewer_id) {
            (Some(Phase::Start), Some(viewer)) => {
                if bracketed && !input.data.starts_with(PASTE_START) {
                    return Err(writer.refuse("Missing start of bracketed paste"));
                }
                writer.send(data).await?;
                let id = self.state().id();
                terminal.input().paste = Some(Paste {
                    id,
                    owner: viewer.to_owned(),
                    bracketed,
                    last_write: Instant::now(),
                    trailing: keep_tail(&input.data),
                    finished: watch::Sender::new(()),
                });
                // The session may have let go of the process while this was writing.
                if !writer.still_running() {
                    terminal.release_paste();
                }
                tokio::spawn(close_idle_paste(Arc::clone(&terminal), id, bracketed));
                holding.written = true;
                drop(gate);
                Ok(false)
            }
            _ => {
                writer.send(data).await?;
                holding.written = true;
                drop(gate);
                Ok(true)
            }
        }
    }
}

impl TerminalManager {
    /// Sends input to the terminal. A viewer is needed for split writes; waits while the
    /// program is not reading.
    pub async fn write(
        &self,
        input: WriteInput,
        viewer_id: Option<&str>,
    ) -> Result<(), TerminalError> {
        self.inner.write(&input, viewer_id, None).await.map(drop)
    }

    /// Writes only if `can_write` still says so after any wait. True when the input was sent.
    pub async fn write_authorized<'a>(
        &self,
        input: WriteInput,
        can_write: CanWrite<'a>,
    ) -> Result<bool, TerminalError> {
        self.inner.write(&input, None, Some(can_write)).await
    }
}
