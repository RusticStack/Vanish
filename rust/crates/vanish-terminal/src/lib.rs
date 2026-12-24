//! Terminals and the process trees behind them: sessions on ConPTY or a Unix PTY, bounded
//! history, viewer streams, and running, watching and ending child processes.

pub mod env;
mod error;
mod history;
mod inspect;
mod manager;
#[cfg(test)]
mod parity;
pub mod process;
pub mod pty;
mod sanitize;
#[cfg(windows)]
mod sys;
pub mod types;
mod utf8;

pub use env::Shell;
pub use error::TerminalError;
pub use manager::{
    Host, HostFuture, MetadataStream, Options, OutputStream, ProviderEnvironment, Subscription,
    TerminalManager,
};
pub use sanitize::MAX_CLIENT_BUFFER_BYTES;
