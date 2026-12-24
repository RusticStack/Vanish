//! What a scan finds, with everything an import needs. The screen gets [`crate::wire`].

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Provider {
    Claude,
    Codex,
    Antigravity,
}

impl Provider {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scan {
    pub orca_version: Option<String>,
    pub accounts: Vec<Account>,
    pub servers: Vec<Server>,
    pub projects: Vec<Project>,
    pub chats: Vec<Chat>,
    /// Things that were seen and cannot be listed as items.
    pub left_out: Vec<LeftOut>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeftOut {
    pub what: String,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    /// The account's folder is used where it is.
    InPlace,
    /// The sign-in is in Orca's own vault: sign in once through the vendor's program.
    NeedsSignIn,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub key: String,
    pub provider: Provider,
    /// The address Orca shows, or "Default".
    pub label: String,
    pub organization: Option<String>,
    /// `None` is the program's own default: its folder variable must then be unset.
    pub folder: Option<PathBuf>,
    pub access: Access,
    pub selected: bool,
}

/// An SSH server. Vanish reaches it with the system's `ssh`; no key or password is read.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub key: String,
    pub label: String,
    /// The `Host` entry of the user's ssh config, when there is one.
    pub config_host: Option<String>,
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    /// A path only; the file is never opened.
    pub identity_file: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Worktree {
    pub path: PathBuf,
    pub name: String,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub key: String,
    pub name: String,
    pub path: PathBuf,
    pub git: bool,
    /// Hidden in Orca's sidebar.
    pub hidden: bool,
    /// Not a project in Orca: listed because chats were held in this folder.
    pub from_chats: bool,
    pub missing: bool,
    pub worktrees: Vec<Worktree>,
}

/// How the vendor's own program continues the conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum Continuation {
    /// Claude Agent SDK `resume` in the chat's folder.
    #[serde(rename_all = "camelCase")]
    Claude {
        /// `None`: the transcript is in the shared `~/.claude/projects`, so any account can
        /// resume it. `Some`: it exists only in this `CLAUDE_CONFIG_DIR`.
        only_config_dir: Option<PathBuf>,
    },
    /// Codex `thread/resume` with the same `CODEX_HOME` (or a shadow home of it).
    #[serde(rename_all = "camelCase")]
    Codex {
        /// `None` is `~/.codex`.
        only_codex_home: Option<PathBuf>,
    },
    /// ACP `session/resume` from `agy acp --gemini-dir <gemini_dir> --app-data-dir <app_data_dir>`.
    #[serde(rename_all = "camelCase")]
    Antigravity {
        gemini_dir: PathBuf,
        app_data_dir: String,
    },
    /// Can only be shown.
    #[serde(rename_all = "camelCase")]
    HistoryOnly { reason: String },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub key: String,
    pub provider: Provider,
    /// The vendor's session, thread or conversation id.
    pub session_id: String,
    pub title: String,
    /// [`Account::key`], when the chat is bound to one.
    pub account: Option<String>,
    /// The folder the session runs in. Resuming needs the same one.
    pub cwd: Option<PathBuf>,
    /// [`Project::key`].
    pub project: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: String,
    pub continuation: Continuation,
    /// A program still has the session open: it must not be written by two.
    pub open: bool,
    /// The vendor's transcript, read for the history.
    pub transcript: PathBuf,
}
