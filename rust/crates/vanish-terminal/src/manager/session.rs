//! One terminal session and what clients see of it.

use std::collections::VecDeque;
use std::sync::Arc;

use jiff::Timestamp;

use super::persist::HistoryFile;
use super::terminal::Terminal;
use crate::inspect::truncate_label;
use crate::sanitize::Pending;
use crate::types::{Env, ObserveInput, Snapshot, Status, Summary};

const MAX_DELTA_ENTRIES: usize = 4096;
const MAX_OMITTED_QUERY_UNITS: usize = 4096;

pub(crate) type Key = (String, String);

pub(crate) fn now() -> String {
    format!("{:.3}", Timestamp::now())
}

/// `term-2` and `terminal-2-<uuid>` read as "Terminal 2"; anything else is its own name.
pub(crate) fn terminal_label(terminal_id: &str) -> String {
    let number = || {
        let lower = terminal_id.to_ascii_lowercase();
        let rest = lower.strip_prefix("term")?;
        let rest = rest
            .strip_prefix("inal")
            .unwrap_or(rest)
            .strip_prefix('-')?;
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (number, suffix) = rest.split_at(digits);
        if number.is_empty() {
            return None;
        }
        let uuid = |s: &str| {
            s.len() == 36
                && s.bytes().enumerate().all(|(i, b)| match i {
                    8 | 13 | 18 | 23 => b == b'-',
                    _ => b.is_ascii_hexdigit(),
                })
        };
        (suffix.is_empty() || suffix.strip_prefix('-').is_some_and(uuid)).then(|| number.to_owned())
    };
    number().map_or_else(|| terminal_id.to_owned(), |n| format!("Terminal {n}"))
}

/// Output kept to bring a reattaching client up to date without the whole history.
struct Delta {
    sequence: u64,
    data: Arc<str>,
    pending_after: bool,
}

#[derive(Default)]
pub(crate) struct Deltas {
    entries: VecDeque<Delta>,
    bytes: usize,
    base_sequence: u64,
    evicted_through: u64,
    base_pending: bool,
}

/// What the last subprocess checks saw, to check an unchanged terminal less often.
pub(crate) struct Quiet {
    pub pids: Vec<u32>,
    pub unchanged: bool,
}

pub(crate) struct Session {
    pub uid: u64,
    pub thread_id: String,
    pub terminal_id: String,
    pub cwd: String,
    pub worktree_path: Option<String>,
    pub status: Status,
    pub history: Arc<HistoryFile>,
    pub generation: String,
    pub deltas: Deltas,
    pub pending: Pending,
    /// Queries left out of the history, by the sequence of the output that carried them.
    pub omitted: VecDeque<(u64, String)>,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<i32>,
    pub updated_at: String,
    pub sequence: u64,
    pub input_count: u64,
    pub cols: u16,
    pub rows: u16,
    pub terminal: Option<Arc<Terminal>>,
    /// The configured shell of the running process.
    pub shell: Option<String>,
    pub has_running_subprocess: bool,
    pub child_label: Option<String>,
    pub runtime_env: Option<Env>,
    pub stop_on_settle: bool,
    pub startup_error: Option<String>,
    pub quiet: Option<Quiet>,
}

impl Session {
    pub fn pid(&self) -> Option<u32> {
        self.terminal.as_ref().map(|t| t.pty.pid())
    }

    /// The process, only while the session counts as running.
    pub fn running(&self) -> Option<&Arc<Terminal>> {
        self.terminal
            .as_ref()
            .filter(|_| self.status == Status::Running)
    }

    pub fn advance(&mut self) -> u64 {
        self.sequence += 1;
        self.updated_at = now();
        self.sequence
    }

    /// Only the first input or output after two matching snapshots shortens the wait.
    pub fn wake_poll(&mut self, changed: &tokio::sync::Notify) {
        if self.quiet.take().is_some_and(|last| last.unchanged) {
            changed.notify_one();
        }
    }

    pub fn activity_mark(&self) -> u64 {
        self.sequence + self.input_count
    }

    /// Starts a new generation: a client that names an older one gets the whole history.
    pub fn reset_generation(&mut self, generation: String) {
        self.generation = generation;
        self.deltas = Deltas {
            base_sequence: self.sequence,
            evicted_through: self.sequence,
            base_pending: !self.pending.is_empty(),
            ..Deltas::default()
        };
        self.omitted = VecDeque::new();
    }

    pub fn record_delta(&mut self, data: Arc<str>, limit: usize) {
        let pending_after = !self.pending.is_empty();
        let deltas = &mut self.deltas;
        if data.len() > limit {
            deltas.entries = VecDeque::new();
            deltas.bytes = 0;
            deltas.evicted_through = self.sequence;
            deltas.base_pending = pending_after;
            return;
        }
        deltas.bytes += data.len();
        deltas.entries.push_back(Delta {
            sequence: self.sequence,
            data,
            pending_after,
        });
        while deltas.bytes > limit || deltas.entries.len() > MAX_DELTA_ENTRIES {
            let Some(evicted) = deltas.entries.pop_front() else {
                break;
            };
            deltas.bytes -= evicted.data.len();
            deltas.evicted_through = evicted.sequence;
            deltas.base_pending = evicted.pending_after;
        }
    }

    pub fn record_omitted(&mut self, data: String) {
        self.omitted.push_back((self.sequence, data));
        let mut length: usize = self
            .omitted
            .iter()
            .map(|(_, q)| q.encode_utf16().count())
            .sum();
        while length > MAX_OMITTED_QUERY_UNITS {
            let Some((_, dropped)) = self.omitted.pop_front() else {
                break;
            };
            length -= dropped.encode_utf16().count();
        }
    }

    pub fn label(&self) -> String {
        let child = self
            .child_label
            .as_deref()
            .map(str::trim)
            .filter(|l| self.has_running_subprocess && !l.is_empty());
        match child {
            Some(child) => truncate_label(child).to_owned(),
            None => truncate_label(&terminal_label(&self.terminal_id)).to_owned(),
        }
    }

    fn snapshot_with(&self, history: String, state: Option<u32>, incremental: bool) -> Snapshot {
        Snapshot {
            thread_id: self.thread_id.clone(),
            terminal_id: self.terminal_id.clone(),
            cwd: self.cwd.clone(),
            worktree_path: self.worktree_path.clone(),
            status: self.status,
            pid: self.pid(),
            supports_conditional_writes: true,
            history,
            history_sequence_state: state,
            exit_code: self.exit_code,
            exit_signal: self.exit_signal,
            label: self.label(),
            updated_at: self.updated_at.clone(),
            sequence: self.sequence,
            session_generation: self.generation.clone(),
            incremental,
            cols: self.cols,
            rows: self.rows,
            error: self.startup_error.clone(),
        }
    }

    pub fn snapshot(&self, with_state: bool) -> Snapshot {
        let (history, state) = self.pending.snapshot(self.history.value(), with_state);
        self.snapshot_with(history, state, false)
    }

    /// The output after the client's cursor, when that is all it is missing.
    fn output_since(&self, input: &ObserveInput) -> Option<String> {
        let after = input.after_sequence?;
        let deltas = &self.deltas;
        if input.session_generation.as_ref() != Some(&self.generation)
            || after < deltas.base_sequence
            || after < deltas.evicted_through
            || after > self.sequence
            || !self.pending.is_empty()
        {
            return None;
        }
        if after == self.sequence {
            return Some(String::new());
        }
        let max = input.max_history_bytes.unwrap_or(usize::MAX);
        let mut pending_at_boundary = deltas.base_pending;
        let mut pending_at_tail = pending_at_boundary;
        let mut out = String::new();
        for delta in &deltas.entries {
            if delta.sequence <= after {
                pending_at_boundary = delta.pending_after;
                pending_at_tail = delta.pending_after;
                continue;
            }
            if pending_at_boundary || out.len() + delta.data.len() > max {
                return None;
            }
            pending_at_tail = delta.pending_after;
            out.push_str(&delta.data);
        }
        (!pending_at_tail).then_some(out)
    }

    pub fn snapshot_for_attach(&self, input: &ObserveInput) -> Snapshot {
        match self.output_since(input) {
            Some(delta) => self.snapshot_with(delta, None, true),
            None => self.snapshot(input.supports_snapshot_sequence_state),
        }
    }

    pub fn summary(&self) -> Summary {
        Summary {
            thread_id: self.thread_id.clone(),
            terminal_id: self.terminal_id.clone(),
            cwd: self.cwd.clone(),
            worktree_path: self.worktree_path.clone(),
            status: self.status,
            pid: self.pid(),
            exit_code: self.exit_code,
            exit_signal: self.exit_signal,
            has_running_subprocess: self.has_running_subprocess,
            label: self.label(),
            updated_at: self.updated_at.clone(),
        }
    }

    /// Forgets the process, keeping the history; returns it for the caller to end.
    pub fn detach(&mut self) -> Option<Arc<Terminal>> {
        let terminal = self.terminal.take()?;
        terminal.release_paste();
        self.quiet = None;
        self.status = Status::Exited;
        self.has_running_subprocess = false;
        self.child_label = None;
        self.pending = Pending::default();
        self.omitted = VecDeque::new();
        self.updated_at = now();
        Some(terminal)
    }
}
