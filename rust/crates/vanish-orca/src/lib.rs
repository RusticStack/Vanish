//! Moving over from Orca ADE: `scan` says what is there, `apply` hands the chosen items to the
//! [`Host`]. Everything of Orca's and of the vendors' is only read; databases are read from
//! private copies. No login file, key or token file is opened.
//!
//! `scan_programs` does the same for who has only Claude Code and Codex, without Orca.
//!
//! Tested against Orca 1.4.320. See the README for what to check after Orca updates.

mod antigravity;
mod apply;
mod claude;
mod codex;
mod files;
mod folders;
mod models;
mod orca;
mod scan;
mod transcript;
mod types;
mod wire;

pub use apply::{
    Existing, Host, HostError, Known, KnownChat, Lookup, NewChat, apply, known, total,
};
pub use models::Models;
pub use orca::{TESTED_ORCA_VERSION, clean_environment};
pub use scan::{ScanOptions, scan, scan_programs};
pub use transcript::{History, Message, Role, read_history};
pub use types::*;
pub use wire::MAX_TITLE;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("No Orca data was found in {0}.")]
    NoOrca(std::path::PathBuf),
    #[error("The import stopped unexpectedly: {0}")]
    Task(String),
}
