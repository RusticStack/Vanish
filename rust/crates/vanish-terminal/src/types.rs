//! The shapes that go over the wire. Local stand-ins for `vanish-contracts`: same field names
//! and JSON as `packages/contracts/src/terminal.ts`. Input limits (lengths, ranges, env key
//! pattern) are the decoder's job and are not checked here.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize};

pub type Env = BTreeMap<String, String>;

/// Tells an absent field (keep what there is) from `null` (no worktree).
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Option::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInput {
    pub thread_id: String,
    pub terminal_id: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenInput {
    pub thread_id: String,
    pub terminal_id: String,
    pub cwd: String,
    #[serde(default, deserialize_with = "present")]
    pub worktree_path: Option<Option<String>>,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
    pub env: Option<Env>,
    pub provider_instance_id: Option<String>,
    pub stop_on_settle: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObserveInput {
    pub thread_id: String,
    pub terminal_id: String,
    #[serde(default)]
    pub supports_snapshot_sequence_state: bool,
    pub max_history_bytes: Option<usize>,
    pub after_sequence: Option<u64>,
    pub session_generation: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachInput {
    #[serde(flatten)]
    pub observe: ObserveInput,
    pub cwd: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub worktree_path: Option<Option<String>>,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
    pub env: Option<Env>,
    pub provider_instance_id: Option<String>,
    pub stop_on_settle: Option<bool>,
    #[serde(default)]
    pub restart_if_not_running: bool,
    #[serde(default)]
    pub resume: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Start,
    Continue,
    End,
    Abort,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteInput {
    pub thread_id: String,
    pub terminal_id: String,
    pub data: String,
    pub bracketed_paste: Option<Phase>,
    pub plain_write: Option<Phase>,
    #[serde(default)]
    pub binary: bool,
    #[serde(default)]
    pub reply: bool,
    pub expected_pid: Option<u32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResizeInput {
    pub thread_id: String,
    pub terminal_id: String,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseInput {
    pub thread_id: String,
    /// Omit to close all sessions of the thread.
    pub terminal_id: Option<String>,
    #[serde(default)]
    pub delete_history: bool,
    /// Server-side only: close only while the terminal still runs this process.
    #[serde(skip)]
    pub expected_pid: Option<u32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Starting,
    Running,
    Exited,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub thread_id: String,
    pub terminal_id: String,
    pub cwd: String,
    pub worktree_path: Option<String>,
    pub status: Status,
    pub pid: Option<u32>,
    pub supports_conditional_writes: bool,
    pub history: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history_sequence_state: Option<u32>,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<i32>,
    pub label: String,
    pub updated_at: String,
    pub sequence: u64,
    pub session_generation: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub incremental: bool,
    pub cols: u16,
    pub rows: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub thread_id: String,
    pub terminal_id: String,
    pub cwd: String,
    pub worktree_path: Option<String>,
    pub status: Status,
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<i32>,
    pub has_running_subprocess: bool,
    pub label: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum EventBody {
    Started {
        snapshot: Box<Snapshot>,
    },
    Output {
        data: Arc<str>,
    },
    Exited {
        exit_code: Option<i32>,
        exit_signal: Option<i32>,
    },
    Closed,
    Error {
        message: String,
    },
    Cleared {
        #[serde(skip_serializing_if = "Option::is_none")]
        pending_control_sequence: Option<String>,
    },
    Activity {
        has_running_subprocess: bool,
        label: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        cols: Option<u16>,
        #[serde(skip_serializing_if = "Option::is_none")]
        rows: Option<u16>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub thread_id: String,
    pub terminal_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u64>,
    #[serde(flatten)]
    pub body: EventBody,
}

/// What an attached or observing viewer receives.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum AttachEvent {
    Snapshot {
        #[serde(rename = "type")]
        kind: SnapshotTag,
        snapshot: Box<Snapshot>,
    },
    Event(Event),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub enum SnapshotTag {
    #[default]
    #[serde(rename = "snapshot")]
    Snapshot,
}

impl AttachEvent {
    pub(crate) fn snapshot(snapshot: Snapshot) -> Self {
        Self::Snapshot {
            kind: SnapshotTag::Snapshot,
            snapshot: Box::new(snapshot),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum MetadataEvent {
    Snapshot {
        terminals: Vec<Summary>,
        manager_id: String,
    },
    Upsert {
        terminal: Box<Summary>,
    },
    Remove {
        thread_id: String,
        terminal_id: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_attach_request_as_the_clients_send_it() {
        let input: AttachInput = serde_json::from_str(
            r#"{"threadId":"t","terminalId":"term-1","worktreePath":null,"cols":80,"rows":24,
                "afterSequence":3,"sessionGeneration":"g","restartIfNotRunning":true}"#,
        )
        .unwrap();
        assert_eq!(input.observe.after_sequence, Some(3));
        assert_eq!(input.worktree_path, Some(None));
        assert!(input.restart_if_not_running && !input.resume && input.cwd.is_none());
        let absent: OpenInput =
            serde_json::from_str(r#"{"threadId":"t","terminalId":"x","cwd":"/"}"#).unwrap();
        assert_eq!(absent.worktree_path, None);
        let write: WriteInput = serde_json::from_str(
            r#"{"threadId":"t","terminalId":"x","data":"d","bracketedPaste":"start","expectedPid":4}"#,
        )
        .unwrap();
        assert_eq!(write.bracketed_paste, Some(Phase::Start));
        assert_eq!(write.expected_pid, Some(4));
    }
}
