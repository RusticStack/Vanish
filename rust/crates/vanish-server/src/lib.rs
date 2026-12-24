//! The server program: puts the other crates together into one running server.

pub mod cli;
mod awake;
mod background;
mod core;
mod database;
mod diffs;
mod disk;
mod environment;
mod errors;
mod host;
mod ids;
mod intake;
mod lifecycle;
#[cfg(unix)]
mod login;
mod logs;
mod methods;
mod preview;
mod replay;
mod repositories;
mod routes;
mod rpc;
mod stopping;
mod server;
#[cfg(target_os = "linux")]
mod service;
#[cfg(windows)]
mod session_end;
mod signals;
mod wrong_tokens;

pub use server::{Options, Running, StartError, start};

/// The version of the server program.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
