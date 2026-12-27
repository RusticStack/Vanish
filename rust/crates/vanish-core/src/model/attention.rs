//! `orchestration.subscribeAttention`: what a client in the background is told. `vanish-contracts`
//! does not have these types.

use serde::{Deserialize, Serialize};
use tokio::time::Instant;
use vanish_contracts::{EnvironmentId, ThreadId};

pub const SUBSCRIBE_ATTENTION_METHOD: &str = "orchestration.subscribeAttention";
/// Longest `text`, in characters.
pub const ATTENTION_TEXT_LIMIT: usize = 200;
/// The table keeps the newest rows up to this many and this old.
pub const ATTENTION_KEEP_ROWS: u32 = 1000;
pub const ATTENTION_KEEP_DAYS: u32 = 30;
/// Rows queued for one subscriber before it reads the table again.
pub const ATTENTION_QUEUE: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AttentionKind {
    Finished,
    Failed,
    /// A run ended at a usage limit.
    Limited,
    Approval,
    Question,
    /// A request this subscriber was told about is answered elsewhere, or the thread was opened
    /// elsewhere. Sent only for items it received and that are not yet cleared.
    Cleared,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttentionInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_sequence: Option<u64>,
    /// For a phone in the pocket: what happens while the user is at a computer waits until they
    /// left it, and is not said at all when they dealt with it there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub while_away: bool,
}

/// What is known of the user at a computer with Vanish in front.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AtComputer {
    /// They count as there until then, unless a window says something new.
    pub until: Option<Instant>,
    /// When they last used a window, in milliseconds of this server's clock.
    pub used: i64,
}

impl AtComputer {
    #[must_use]
    pub fn is_there(&self) -> bool {
        self.until.is_some_and(|until| until > Instant::now())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AttentionItem {
    Attention {
        sequence: u64,
        #[serde(rename = "threadId")]
        thread_id: ThreadId,
        title: String,
        attention: AttentionKind,
        text: String,
        /// The server the item comes from, when another server's items are passed on. Absent
        /// for this one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<String>,
        /// The id of that server. `threadId` is a chat there.
        #[serde(rename = "originId", default, skip_serializing_if = "Option::is_none")]
        origin_id: Option<EnvironmentId>,
        /// On `cleared`: the sequence of the item it withdraws.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clears: Option<u64>,
    },
    /// Rows after the client's cursor were already dropped.
    Gap { sequence: u64 },
    /// The replay is over; live rows follow.
    Synchronized { sequence: u64 },
}
