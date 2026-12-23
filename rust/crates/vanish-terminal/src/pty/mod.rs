//! The pseudo terminal behind a session: ConPTY on Windows, a Unix PTY elsewhere.

use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use tokio::sync::mpsc;

use crate::types::Env;

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

/// Messages of output in flight per terminal, each at most [`READ_BYTES`].
const OUTPUT_QUEUE: usize = 16;
const READ_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct PtySpawn {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub cols: u16,
    pub rows: u16,
    pub env: Env,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PtyOutput {
    Data(Vec<u8>),
    /// Sent once, after the last data.
    Exit {
        code: Option<i32>,
        signal: Option<i32>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PtySignal {
    Hangup,
    Terminate,
    Kill,
}

pub type WriteFuture<'a> = Pin<Box<dyn Future<Output = io::Result<()>> + Send + 'a>>;

pub trait PtyProcess: Send + Sync + std::fmt::Debug {
    fn pid(&self) -> u32;
    /// Waits while the program is not reading its input.
    fn write(&self, data: Vec<u8>) -> WriteFuture<'_>;
    fn resize(&self, cols: u16, rows: u16) -> io::Result<()>;
    /// On Windows every signal ends the shell, and with it what is on its console.
    fn signal(&self, signal: PtySignal) -> io::Result<()>;
    /// Whether the kernel still line-buffers the input, where that can be told.
    fn canonical_input(&self) -> Option<bool> {
        None
    }
}

#[derive(Debug)]
pub struct Spawned {
    pub process: Arc<dyn PtyProcess>,
    pub output: mpsc::Receiver<PtyOutput>,
}

pub trait PtySpawner: Send + Sync + 'static {
    /// An `io::ErrorKind::NotFound` error means the next candidate shell may be tried.
    fn spawn(&self, request: PtySpawn) -> io::Result<Spawned>;
}

/// The pseudo terminals of this system. Must be used inside a Tokio runtime.
#[derive(Debug, Default, Clone, Copy)]
pub struct NativePty;

impl PtySpawner for NativePty {
    fn spawn(&self, request: PtySpawn) -> io::Result<Spawned> {
        #[cfg(windows)]
        {
            windows::spawn(request)
        }
        #[cfg(unix)]
        {
            unix::spawn(request)
        }
    }
}
