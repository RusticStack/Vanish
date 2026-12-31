//! Moving over from Orca ADE, or from Claude Code and Codex themselves (`programs.*`).
//!
//! A scan stays small with hundreds of chats: no transcript paths, a session id only inside its
//! key, a folder only where it differs from the project's, and titles cut.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::{Read, lit};

string_enum! {
    pub enum OrcaProvider {
        Claude = "claude",
        Codex = "codex",
        Antigravity = "antigravity",
    }
}

string_enum! {
    pub enum OrcaChoice {
        Take = "take",
        // For a chat: continue a fork.
        Copy = "copy",
        // Keep only the history, even without a usable project. Never resume its native session.
        History = "history",
        Skip = "skip",
    }
}

string_enum! {
    pub enum OrcaKind {
        Account = "account",
        // The app keeps the SSH servers itself: an import never reports one.
        Server = "server",
        Project = "project",
        Chat = "chat",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct OrcaScanResult {
    /// Absent when Orca is not on this computer, or when neither program holds a chat.
    pub scan: Option<OrcaScan>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct OrcaScan {
    /// The server can keep a history without a working folder.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recover_history: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orca_version: Option<String>,
    pub accounts: Vec<OrcaAccount>,
    pub servers: Vec<OrcaServer>,
    pub projects: Vec<OrcaProject>,
    pub chats: Vec<OrcaChat>,
    /// Why chats can only be shown, once each; see [`OrcaChat::history_only`].
    pub reasons: Vec<String>,
    pub left_out: Vec<OrcaLeftOut>,
    pub warnings: Vec<String>,
    /// Keys of the items Vanish has already.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub present: Vec<String>,
    /// Keys of the items the user removed in Vanish. They stay out unless chosen by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct OrcaAccount {
    pub key: String,
    pub provider: OrcaProvider,
    /// The address Orca shows, or "Default".
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
    /// Its sign-in is in Orca's own vault: sign in once through the vendor's program.
    pub needs_sign_in: bool,
    /// Its folder lies in Orca's data: the account is lost when that folder is deleted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_orca_folder: bool,
    pub selected: bool,
}

/// An SSH server. The app adds it to its own list; an import leaves it alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct OrcaServer {
    pub key: String,
    pub label: String,
    /// The `Host` entry of the user's ssh config, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_host: Option<String>,
    pub host: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct OrcaProject {
    pub key: String,
    pub name: String,
    pub path: String,
    pub git: bool,
    /// Hidden in Orca's sidebar.
    pub hidden: bool,
    /// Not a project in Orca: listed because chats were held in this folder.
    pub from_chats: bool,
    pub missing: bool,
    /// Names of its worktrees.
    pub worktrees: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct OrcaChat {
    pub key: String,
    pub provider: OrcaProvider,
    pub title: String,
    /// [`OrcaAccount::key`], when the chat is bound to one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// [`OrcaProject::key`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Only when it is not the project's own folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub updated_at: String,
    /// Another program has it open: it can only be taken as a copy.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// Set when the chat cannot be continued: an index into [`OrcaScan::reasons`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_only: Option<u64>,
}

/// Something that was seen and cannot be listed as an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct OrcaLeftOut {
    pub what: String,
    pub reason: String,
}

/// What to take. An item without a choice follows the defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct OrcaChoices {
    /// A rescan must not import anything the user has not seen. Older clients omit this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<Vec<String>>,
    /// By item key.
    #[serde(default)]
    pub items: IndexMap<String, OrcaChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type", content = "detail")]
pub enum OrcaOutcome {
    Added,
    /// Imported before, and now brought up to date.
    Refreshed,
    AlreadyThere,
    Skipped(String),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct OrcaReportItem {
    pub kind: OrcaKind,
    pub key: String,
    pub outcome: OrcaOutcome,
}

/// The first event has nothing done yet and says the total.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct OrcaImportProgress {
    pub done: u64,
    pub total: u64,
    /// What was finished since the event before.
    pub items: Vec<OrcaReportItem>,
}

/// Why nothing could be looked up or moved, in plain words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct OrcaError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrcaError,
    pub message: String,
}
