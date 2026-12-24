//! SSH servers as machines where projects and agents run.
//!
//! Everything goes through the system's own `ssh` program with the user's config, keys, agent and
//! known hosts. No key file is read and no password is written anywhere. The server this crate starts
//! on the other machine listens on a Unix socket that only its account can open, and is reached
//! through an SSH tunnel to it. See API.md.

pub mod askpass;
mod discover;
mod error;
#[cfg(test)]
mod parity;
mod process;
mod remote;
mod servers;
mod ssh;
mod target;
mod tunnel;

pub use askpass::{Askpass, PasswordPrompt};
pub use discover::{DiscoveryError, default_home, discover_hosts};
pub use error::SshError;
pub use remote::{
    ClaudeFiles, Endpoint, Platform, Probe, RemoteServer, ServerBinaries, ServerInstall, Stopped,
};
pub use servers::SshServers;
pub use ssh::{SshOptions, Timeouts};
pub use target::{DiscoveredHost, HostSource, SshTarget, TargetError};
pub use tunnel::{Connection, TunnelState};
