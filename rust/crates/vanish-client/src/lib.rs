//! The client side of Vanish: connections to its servers and the live state, kept once.
//!
//! Start a [`Client`], add servers, open chats, and read snapshots when [`Options::on_changes`]
//! says something changed. See API.md.

pub mod accounts;
mod activity;
pub mod adding;
mod attention;
mod backoff;
mod cache;
mod changes;
pub mod chat;
mod chat_sync;
mod client;
mod commands;
pub mod composer;
mod config;
mod connection;
mod core;
pub mod device;
mod errors;
mod feed;
pub mod files;
pub mod git;
mod http;
mod later;
mod lend;
mod mode;
mod model;
mod optimistic;
pub mod panel;
mod pictures;
mod ports;
pub mod preview;
pub mod prompt_links;
pub mod pull_requests;
mod reach;
mod rewind;
pub mod settings;
mod shell;
mod shell_sync;
pub mod sidebar;
mod snapshot;
pub mod terminal;
#[cfg(test)]
mod tests;
mod time;
mod transfers;
pub mod usage;
mod viewing;
pub mod workflows;

pub use attention::{Attention, Notification};
pub use changes::{Appended, Changes, ChatChanges, ServerChanges, TextTarget};
pub use chat_sync::History;
pub use client::{Client, Feed, Options, Pending, StartError};
pub use commands::{Attachment, Delivery, NewChat, Receipt, SendMessage, ThreadCommand, Workspace};
pub use errors::CommandError;
pub use feed::FeedEvent;
pub use mode::{Mode, Quiet};
pub use model::{
    ChatKey, ConnectionStatus, Failure, FailureReason, Id, Phase, ServerKey, ServerTarget, Stage,
    SyncStatus, Wake,
};
pub use ports::ForwardedPort;
pub use reach::{Found, Reach, Trouble, is_tailnet};
pub use shell::{ChatList, ProjectShell, Projects, ThreadShell, Threads};
pub use snapshot::{ChatSnapshot, PendingMessage, ServerSnapshot};
pub use transfers::{AssetAddress, Piece, SaveStep};
/// The protocol's types, as this crate's snapshots use them.
pub use vanish_contracts as contracts;
pub use vanish_contracts::ServerConfig;

/// The version of Vanish this belongs to. A server beside it has the same.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A new thread, message or command id.
///
/// Falls back to the clock only if the system has no randomness.
#[must_use]
pub fn new_id() -> Id {
    time::uuid()
        .unwrap_or_else(|_| format!("local-{}", time::now().epoch_millis()))
        .into()
}
