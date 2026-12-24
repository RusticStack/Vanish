//! What the screen reads. Cloning or holding a snapshot copies no record.

use std::sync::Arc;

use crate::chat::ChatData;
use crate::ports::ForwardedPort;
use crate::shell::ChatList;
use crate::{ChatKey, ConnectionStatus, Id, ServerConfig, ServerKey, SyncStatus};

#[derive(Debug, Clone)]
pub struct ServerSnapshot {
    pub key: ServerKey,
    pub label: String,
    pub this_machine: bool,
    /// Empty while nothing says where it is.
    pub url: String,
    pub connection: ConnectionStatus,
    /// Server config and settings, once a connection or the cache delivered them.
    pub config: Option<Arc<ServerConfig>>,
    /// How many milliseconds its clock is ahead of this computer's. 0 while both agree.
    pub clock_ahead: i64,
    pub chats: ChatList,
    /// Why notifications cannot come from this server.
    pub notifications_error: Option<String>,
    /// Ports of its computer that are open here.
    pub ports: Vec<ForwardedPort>,
}

#[derive(Debug, Clone)]
pub struct ChatSnapshot {
    pub key: ChatKey,
    pub status: SyncStatus,
    pub error: Option<String>,
    pub data: Option<Arc<ChatData>>,
    pub has_more_history: bool,
    pub loading_history: bool,
    pub history_error: Option<String>,
    /// Messages sent from here that the chat does not show yet, oldest first.
    pub pending: Arc<Vec<PendingMessage>>,
}

/// A message shown before the server echoes it.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingMessage {
    pub message_id: Id,
    pub text: String,
    /// The attachments as they were given to send.
    pub attachments: Arc<Vec<serde_json::Value>>,
    /// What else the message carries, as it was given to send.
    pub context: Option<Arc<serde_json::Value>>,
    pub created_at: vanish_contracts::DateTimeUtc,
}
