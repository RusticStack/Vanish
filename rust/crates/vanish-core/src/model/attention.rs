//! `orchestration.subscribeAttention` (DESIGN.md): what a client in the background is told.
//! `vanish-contracts` does not have these types yet.

use serde::{Deserialize, Serialize};
use vanish_contracts::{DateTimeUtc, EnvironmentId, ThreadId};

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

/// One row of the `attention` table.
#[derive(Debug, Clone, PartialEq)]
pub struct AttentionRow {
    /// The sequence of the event that made it.
    pub seq: u64,
    pub thread_id: ThreadId,
    pub kind: AttentionKind,
    /// The run or request id; unique together with `kind`.
    pub ref_id: String,
    pub title: String,
    pub text: String,
    pub at: DateTimeUtc,
}
