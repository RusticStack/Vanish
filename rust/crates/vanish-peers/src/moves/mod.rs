//! A chat moves to another computer: its conversation, its files and what is not committed. The one
//! it leaves keeps everything and becomes read-only once the other has it; when a move fails or is
//! cancelled it goes on where it was.
//!
//! The computer it leaves packs everything ([`depart`]), sends it in one upload, writes down that
//! it may have arrived, and then asks the other one to land it. That one keeps the state of each
//! move in its own table, written together with the chat itself ([`arrive`]), so an answer lost on
//! the way is asked for again and never makes a second chat.

mod arrive;
mod depart;
mod history;
mod preview;
mod scratch;
mod service;
mod space;
mod targets;

use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use tokio_util::task::TaskTracker;
use vanish_contracts::{
    EnvironmentId, ModelSelection, ProjectId, ProviderDriverKind, ProviderInteractionMode,
    RuntimeMode, ThreadGroup, ThreadHandoffOptionsOutputOptionsItemProjectChoicesItem as Choice,
    ThreadHandoffTarget as Target, ThreadId,
};
use vanish_core::store::moved::MovedMessage;

pub use service::{Moves, Proposal};

/// Every path of a move starts with this.
pub(crate) const PATH: &str = "/api/peer/moves/";
// An older peer can substitute its first account, even after a successful check.
const CHECK: &str = "check-target";
/// How long the other computer holds an answer back while it still works.
const HOLD_SECONDS: u64 = 25;
/// The conversation has at most 4 MiB, the rest is small.
const MAX_MANIFEST: u32 = 16 * 1024 * 1024;
/// Files of messages, all together. The newest go along.
const MAX_ATTACHMENTS: u64 = 200 * 1024 * 1024;
/// Leave space on either machine for directory entries, receipts and the database.
const MOVE_RESERVE: u64 = 8 * 1024 * 1024;
const MAX_FILES: usize = 20_000;

/// Only private, never reused generation names can be retired this way. Startup reaps
/// anything interrupted or still busy when the tracker closed.
fn retire(tasks: &TaskTracker, path: PathBuf) {
    tasks.spawn(async move {
        if let Err(error) = tokio::fs::remove_dir_all(path).await
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "could not remove a retired transfer");
        }
    });
}

/// Asked before anything is packed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Question {
    driver: ProviderDriverKind,
    model: String,
    runtime_mode: RuntimeMode,
    interaction_mode: ProviderInteractionMode,
    /// Used only here to suggest a matching sign-in. Never send the source account.
    #[serde(skip)]
    source_identity: Option<String>,
    /// `None` for a chat without a project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repository: Option<String>,
    /// The project it goes to, once that is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project_id: Option<ProjectId>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Prospect {
    /// The projects with the repository asked for.
    projects: Vec<Choice>,
    targets: Vec<Target>,
    /// Why the chat cannot come. For the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refusal: Option<String>,
}

/// Which chat moves, and from where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    environment_id: EnvironmentId,
    label: String,
    thread_id: ThreadId,
}

/// A former tunnel address can have been reassigned. Only the intended computer can settle a move.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Ownership {
    destination: EnvironmentId,
    source: Source,
}

/// Everything about a moving chat but its files, which follow in the order of `files`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    source: Source,
    /// `None` for a chat without a project.
    project_id: Option<ProjectId>,
    title: String,
    /// Absent on uploads from older versions. They can recover a landed chat only.
    #[serde(default)]
    target: Option<Box<Target>>,
    model_selection: ModelSelection,
    runtime_mode: RuntimeMode,
    interaction_mode: ProviderInteractionMode,
    group: Option<ThreadGroup>,
    /// Oldest first. Their attachments still have the ids of the computer they come from.
    messages: Vec<MovedMessage>,
    /// What its agent is told first.
    continuation: String,
    work: Option<GitWork>,
    files: Vec<Entry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GitWork {
    branch: Option<String>,
    tip: String,
    snapshot: String,
    subagents: Vec<Branch>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Branch {
    name: String,
    commit: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    #[serde(flatten)]
    what: What,
    #[serde(default)]
    size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum What {
    /// The git bundle of [`GitWork`].
    Bundle,
    /// A file of a chat without a project, by its path in the chat's folder.
    File {
        path: String,
        #[serde(default)]
        executable: bool,
    },
    Folder {
        path: String,
    },
    Attachment {
        id: String,
    },
}

/// Where a move is on the computer it goes to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
enum Status {
    /// Nothing is known of it there.
    Unknown,
    Received,
    Landing,
    #[serde(rename_all = "camelCase")]
    Landed {
        thread_id: ThreadId,
    },
    Failed {
        message: String,
    },
    Cancelled,
}

/// The id a chat has on the computer it moved to: the same each time this move is tried.
fn moved_thread_id(source: &Source, move_id: &str) -> Option<ThreadId> {
    let text = format!("{}\n{}\n{move_id}", source.environment_id, source.thread_id);
    let digest = Sha256::digest(text.as_bytes());
    let hex: String = digest
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    ThreadId::new(format!("thread:import:{hex}")).ok()
}

/// A name for a folder, so nothing else that comes from the network.
fn is_move_id(text: &str) -> bool {
    text.len() == 32
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
