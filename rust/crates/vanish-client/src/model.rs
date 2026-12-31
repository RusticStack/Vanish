//! The names and states a screen reads about servers.

use std::fmt;
use std::sync::Arc;
use std::time::SystemTime;

use crate::Reach;

/// A thread, message, item or project id.
pub type Id = Arc<str>;

/// The app's own name for a saved server. It stays the same across restarts.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ServerKey(pub Arc<str>);

impl ServerKey {
    pub fn new(key: impl AsRef<str>) -> Self {
        Self(key.as_ref().into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ServerKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChatKey {
    pub server: ServerKey,
    pub thread: Id,
}

impl ChatKey {
    pub fn new(server: ServerKey, thread: impl AsRef<str>) -> Self {
        Self {
            server,
            thread: thread.as_ref().into(),
        }
    }
}

/// A server to stay connected to.
#[derive(Debug, Clone)]
pub struct ServerTarget {
    pub key: ServerKey,
    /// The name shown in messages such as "{label} disconnected.".
    pub label: String,
    /// `ws://host:port`; empty until `Client::move_server` gives one.
    pub url: String,
    /// True for the server on this computer: it is tried even without a network.
    pub this_machine: bool,
    /// Refuse a host that is a different server than the one saved.
    pub environment_id: Option<String>,
    /// The tunnel now at this address. A replacement can use the same local port.
    pub link_generation: u64,
    /// Where its address may lead.
    pub reach: Reach,
}

impl ServerTarget {
    pub(crate) fn same_route(&self, other: &Self) -> bool {
        self.url == other.url
            && self.link_generation == other.link_generation
            && self.reach == other.reach
    }

    pub fn new(key: ServerKey, label: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            key,
            label: label.into(),
            url: url.into(),
            this_machine: false,
            environment_id: None,
            link_generation: 0,
            reach: Reach::default(),
        }
    }
}

/// What happened around the app that should be acted on at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    /// The app or window came to the front.
    Foreground,
    /// The machine or app slept long enough that the socket is suspect.
    Resumed,
    NetworkChanged,
    Online,
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Saved but not asked to connect.
    Available,
    Offline,
    Connecting,
    Reconnecting,
    Connected,
    /// Waiting does not help; see the failure.
    Error,
    /// This client and the server do not speak the same protocol.
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Opening,
    Synchronizing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureReason {
    Network,
    Timeout,
    Transport,
    RemoteUnavailable,
    Authentication,
    Configuration,
    Permission,
    Unsupported,
}

impl FailureReason {
    /// Whether a retry without a change can succeed.
    #[must_use]
    pub const fn is_blocking(self) -> bool {
        matches!(
            self,
            Self::Authentication | Self::Configuration | Self::Permission | Self::Unsupported
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub reason: FailureReason,
    pub message: String,
    /// The different server that answered, before any work was sent.
    pub replacement: Option<String>,
}

impl Failure {
    pub(crate) fn new(reason: FailureReason, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
            replacement: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionStatus {
    pub phase: Phase,
    pub stage: Option<Stage>,
    pub attempt: u32,
    /// Counts the sessions that reached `Connected`.
    pub generation: u64,
    pub failure: Option<Failure>,
    pub retry_at: Option<SystemTime>,
}

impl Default for ConnectionStatus {
    fn default() -> Self {
        Self {
            phase: Phase::Available,
            stage: None,
            attempt: 0,
            generation: 0,
            failure: None,
            retry_at: None,
        }
    }
}

impl ConnectionStatus {
    /// The line shown for this state.
    #[must_use]
    pub fn text(&self) -> String {
        let error = self
            .failure
            .as_ref()
            .map(|failure| failure.message.as_str());
        match (self.phase, error) {
            (Phase::Available, _) => "Available".to_owned(),
            (Phase::Offline, _) => "Offline".to_owned(),
            (Phase::Connecting, _) => "Connecting...".to_owned(),
            (Phase::Reconnecting, Some(error)) => {
                format!("Failed to connect. Reconnecting... Reason: {error}")
            }
            (Phase::Reconnecting, None) => "Reconnecting...".to_owned(),
            (Phase::Connected, _) => "Connected".to_owned(),
            (Phase::Unsupported, _) => "Client not supported".to_owned(),
            (Phase::Error, Some(error)) => format!("Connection failed. Reason: {error}"),
            (Phase::Error, None) => "Connection failed".to_owned(),
        }
    }
}

/// How current a list or a chat is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncStatus {
    #[default]
    Empty,
    /// From the last run, not yet confirmed by the server.
    Cached,
    Synchronizing,
    Live,
    /// The chat no longer exists on its server.
    Deleted,
}
