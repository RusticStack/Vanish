//! Errors of the terminal service, with the tags and messages the clients know.

use std::io;

use crate::types::SessionInput;

#[derive(Debug, thiserror::Error)]
pub enum TerminalError {
    #[error(
        "Terminal folder does not exist: {cwd}. Restore the folder at this path before retrying."
    )]
    CwdNotFound { cwd: String },
    #[error("Terminal cwd is not a directory: {cwd}")]
    CwdNotDirectory { cwd: String },
    #[error("Failed to access terminal cwd: {cwd}")]
    CwdStat { cwd: String, source: io::Error },
    #[error("Failed to read terminal history for thread: {thread_id}, terminal: {terminal_id}")]
    History {
        thread_id: String,
        terminal_id: String,
        source: io::Error,
    },
    #[error("Unknown terminal thread: {thread_id}, terminal: {terminal_id}")]
    SessionLookup {
        thread_id: String,
        terminal_id: String,
    },
    #[error("Terminal is not running for thread: {thread_id}, terminal: {terminal_id}")]
    NotRunning {
        thread_id: String,
        terminal_id: String,
    },
    /// The process a conditional write was meant for has gone.
    #[error("")]
    ProcessChanged,
    #[error(
        "Failed to write to terminal for thread: {thread_id}, terminal: {terminal_id}, PID: {pid}"
    )]
    Write {
        thread_id: String,
        terminal_id: String,
        pid: u32,
        source: io::Error,
    },
    #[error(
        "Failed to resize terminal for thread: {thread_id}, terminal: {terminal_id}, PID: {pid} to {cols}x{rows}"
    )]
    Resize {
        thread_id: String,
        terminal_id: String,
        pid: u32,
        cols: u16,
        rows: u16,
        source: io::Error,
    },
}

impl TerminalError {
    pub(crate) fn lookup(input: &SessionInput) -> Self {
        Self::SessionLookup {
            thread_id: input.thread_id.clone(),
            terminal_id: input.terminal_id.clone(),
        }
    }

    pub(crate) fn not_running(input: &SessionInput) -> Self {
        Self::NotRunning {
            thread_id: input.thread_id.clone(),
            terminal_id: input.terminal_id.clone(),
        }
    }
}
