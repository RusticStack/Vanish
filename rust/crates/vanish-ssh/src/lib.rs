//! SSH servers as machines where projects and agents run.
//!
//! Everything goes through the system's own `ssh` program with the user's config, keys, agent and
//! known hosts. No key file is read and no password is written anywhere. The server this crate starts
//! on the other machine listens on a Unix socket that only its account can open, and is reached
//! through an SSH tunnel to it.
//!
//! A WSL distribution of this computer is a second way to the same: `wsl.exe` runs the scripts that
//! `ssh` runs elsewhere, and one more of it carries the connections, see `relay`.

pub mod askpass;
mod deployment;
mod discover;
mod error;
#[cfg(test)]
mod parity;
mod process;
mod relay;
mod remote;
mod servers;
mod ssh;
mod target;
mod tunnel;
mod wsl;

pub use askpass::{Askpass, PasswordPrompt};
pub use deployment::Deployment;
pub use discover::{DiscoveryError, discover_hosts};
pub use error::SshError;
#[cfg(unix)]
pub use relay::serve as relay;
pub use remote::{
    ClaudeFiles, Endpoint, Platform, Probe, RemoteServer, ServerBinaries, ServerInstall, Stopped,
};
pub use servers::SshServers;
pub use ssh::{SshOptions, Timeouts};
pub use target::{DiscoveredHost, HostSource, SshTarget, TargetError};
pub use tunnel::{Connection, TunnelState};
pub use wsl::distributions;
