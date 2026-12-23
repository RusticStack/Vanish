//! The usage screen and the limits of the accounts.
//!
//! [`Usage`] adds up what Claude Code, Codex and Antigravity wrote on this computer, for the
//! accounts the user allowed, and [`limits`] holds the limits their own programs report. No
//! sign-in file is opened and no vendor is called.

mod aggregate;
mod antigravity;
mod cache;
mod claude;
mod codex;
mod http;
mod limit_sources;
pub mod limits;
mod pricing;
mod rates;
mod reader;
mod records;
mod sample;
mod service;
mod sources;
mod time;

pub use rates::RATE_SOURCES;
pub use sample::{Sample, SampleError};
pub use service::{CONTRACT_VERSION, CodexTurn, Config, Host, Usage};

/// Replaces a file in one step, so a reader never sees half of it.
fn write_atomically(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, path)
}
