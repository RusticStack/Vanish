//! The server program: puts the other crates together into one running server.
// Checking that the WebSocket task is Send traverses the nested RPC futures.
#![recursion_limit = "256"]
#![allow(
    clippy::result_large_err,
    reason = "the errors are those of the contracts, made once for a failed request"
)]

mod awake;
mod background;
pub mod cli;
mod clock;
mod commands;
mod core;
mod database;
mod device;
mod diffs;
mod disk;
mod environment;
mod errors;
mod files_door;
mod host;
mod ids;
mod intake;
#[cfg(unix)]
mod login;
mod logs;
mod mcp_starts;
mod methods;
mod ports;
mod preview;
mod replay;
mod repositories;
mod routes;
mod rpc;
mod self_update;
mod server;
#[cfg(windows)]
mod session_end;
mod signals;
mod stopping;
mod updates;
mod wrong_tokens;

pub use server::{Options, Running, StartError, start};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
