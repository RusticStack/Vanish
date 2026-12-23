//! What belongs to one PTY rather than to its session: a write that outlives a restart must
//! still go to the process it was meant for.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::{Notify, watch};
use tokio::time::Instant;

use crate::pty::PtyProcess;

/// A split write in progress. Dropping it lets the writers that queued behind it go on.
pub(crate) struct Paste {
    pub id: u64,
    pub owner: String,
    pub bracketed: bool,
    pub last_write: Instant,
    /// The last bytes written, to see whether the closing bracket has arrived.
    pub trailing: String,
    pub finished: watch::Sender<()>,
}

/// An input line too long for the kernel to take while the shell still reads whole lines.
pub(crate) struct HeldLine {
    /// `Some(true)` once written; input typed after a failed line is dropped with it.
    pub written: watch::Sender<Option<bool>>,
    pub cancelled: watch::Sender<bool>,
}

#[derive(Default)]
pub(crate) enum RawInput {
    #[default]
    Unwatched,
    /// Sends `Some` once it knows whether the shell reads raw.
    Watching(watch::Receiver<Option<bool>>),
    /// The shell has been seen reading raw.
    Raw,
    /// The last watch gave up.
    GaveUp,
}

#[derive(Default)]
pub(crate) struct Input {
    pub paste: Option<Paste>,
    pub held: Option<Arc<HeldLine>>,
    pub raw: RawInput,
}

pub(crate) struct Terminal {
    pub pty: Arc<dyn PtyProcess>,
    /// Orders writers, so that none slips into another's paste.
    pub gate: tokio::sync::Mutex<()>,
    input: Mutex<Input>,
    pub exited: watch::Sender<bool>,
    /// Notified on every chunk of output.
    pub output: Notify,
}

impl Terminal {
    pub fn new(pty: Arc<dyn PtyProcess>) -> Self {
        Self {
            pty,
            gate: tokio::sync::Mutex::default(),
            input: Mutex::default(),
            exited: watch::Sender::new(false),
            output: Notify::new(),
        }
    }

    pub fn input(&self) -> MutexGuard<'_, Input> {
        self.input.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn release_paste(&self) {
        self.input().paste = None;
    }

    pub fn has_exited(&self) -> bool {
        *self.exited.borrow()
    }
}
