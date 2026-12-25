//! What a scan finds, with everything an import needs. The screen gets
//! [`vanish_contracts::OrcaScan`].

use std::path::PathBuf;

pub use vanish_contracts::{OrcaLeftOut as LeftOut, OrcaProvider as Provider};

#[derive(Debug, Clone, Default)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// The account's folder is used where it is.
    InPlace,
    /// The sign-in is in Orca's own vault: sign in once through the vendor's program.
    NeedsSignIn,
}

#[derive(Debug, Clone)]
pub struct Account {
    pub key: String,
    pub provider: Provider,
    /// The address Orca shows, or "Default".
    pub label: String,
    pub organization: Option<String>,
    /// `None` is the program's own default: its folder variable must then be unset.
    pub folder: Option<PathBuf>,
    pub access: Access,
    /// The folder lies in Orca's data.
    pub in_orca_folder: bool,
    pub selected: bool,
}

/// An SSH server. Vanish reaches it with the system's `ssh`; no key or password is read.
#[derive(Debug, Clone)]
pub struct Server {
    pub key: String,
    pub label: String,
    /// The `Host` entry of the user's ssh config, when there is one.
    pub config_host: Option<String>,
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Worktree {
    pub path: PathBuf,
    pub name: String,
    pub branch: Option<String>,
}

#[derive(Debug, Clone)]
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Continuation {
    /// Claude Agent SDK `resume` in the chat's folder.
    Claude {
        /// `None`: the transcript is in the shared `~/.claude/projects`, so any account can
        /// resume it. `Some`: it exists only in this `CLAUDE_CONFIG_DIR`.
        only_config_dir: Option<PathBuf>,
    },
    /// Codex `thread/resume` with the same `CODEX_HOME` (or a shadow home of it).
    Codex {
        /// `None` is `~/.codex`.
        only_codex_home: Option<PathBuf>,
    },
    /// ACP `session/resume` (copy: `session/fork`) from `agy acp --gemini-dir <gemini_dir> --app-data-dir <app_data_dir>`.
    Antigravity {
        gemini_dir: PathBuf,
        app_data_dir: String,
    },
    /// Can only be shown.
    HistoryOnly { reason: String },
}

#[derive(Debug, Clone)]
pub struct Chat {
    pub key: String,
    pub provider: Provider,
    /// The vendor's session, thread or conversation id.
    pub session_id: String,
    pub title: String,
    /// [`Account::key`], when the chat is bound to one and that one's folder holds the session.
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
