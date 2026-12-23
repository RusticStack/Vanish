//! What the import screen gets and sends. It stays small with hundreds of chats: no transcript
//! paths, a session id only inside its key, a folder only where it differs from the project's, and
//! titles cut. To move into `vanish-contracts`.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

pub use crate::apply::{Choice, Choices, Kind, Outcome, Report, ReportItem};
use crate::types::{self, Access, Continuation};
pub use crate::types::{LeftOut, Provider};
use crate::{folders, transcript};

/// In UTF-16 units, as a JavaScript client counts.
pub const MAX_TITLE: usize = 120;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orca_version: Option<String>,
    pub accounts: Vec<Account>,
    pub servers: Vec<Server>,
    pub projects: Vec<Project>,
    pub chats: Vec<Chat>,
    /// Why chats can only be shown, once each; see [`Chat::history_only`].
    pub reasons: Vec<String>,
    pub left_out: Vec<LeftOut>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub key: String,
    pub provider: Provider,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
    pub needs_sign_in: bool,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub key: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_host: Option<String>,
    pub host: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub key: String,
    pub name: String,
    pub path: String,
    pub git: bool,
    pub hidden: bool,
    pub from_chats: bool,
    pub missing: bool,
    /// Names of its worktrees.
    pub worktrees: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub key: String,
    pub provider: Provider,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Only when it is not the project's own folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// Set when the chat cannot be continued: an index into [`Scan::reasons`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_only: Option<usize>,
}

impl From<&types::Scan> for Scan {
    fn from(scan: &types::Scan) -> Self {
        let roots: HashMap<&str, String> = scan
            .projects
            .iter()
            .map(|p| (p.key.as_str(), folders::key(&p.path)))
            .collect();
        let mut reasons: Vec<String> = Vec::new();
        let chats = scan
            .chats
            .iter()
            .map(|chat| {
                let history_only = match &chat.continuation {
                    Continuation::HistoryOnly { reason } => {
                        Some(reasons.iter().position(|r| r == reason).unwrap_or_else(|| {
                            reasons.push(reason.clone());
                            reasons.len() - 1
                        }))
                    }
                    _ => None,
                };
                let root = chat.project.as_deref().and_then(|key| roots.get(key));
                Chat {
                    key: chat.key.clone(),
                    provider: chat.provider,
                    title: transcript::cut(&chat.title, MAX_TITLE),
                    account: chat.account.clone(),
                    project: chat.project.clone(),
                    cwd: chat
                        .cwd
                        .as_ref()
                        .filter(|cwd| root != Some(&folders::key(cwd)))
                        .map(|cwd| cwd.to_string_lossy().into_owned()),
                    updated_at: chat.updated_at.clone(),
                    open: chat.open,
                    history_only,
                }
            })
            .collect();
        Self {
            orca_version: scan.orca_version.clone(),
            accounts: scan
                .accounts
                .iter()
                .map(|a| Account {
                    key: a.key.clone(),
                    provider: a.provider,
                    label: a.label.clone(),
                    organization: a.organization.clone(),
                    needs_sign_in: a.access == Access::NeedsSignIn,
                    selected: a.selected,
                })
                .collect(),
            servers: scan
                .servers
                .iter()
                .map(|s| Server {
                    key: s.key.clone(),
                    label: s.label.clone(),
                    config_host: s.config_host.clone(),
                    host: s.host.clone(),
                    port: s.port,
                    user: s.user.clone(),
                })
                .collect(),
            projects: scan
                .projects
                .iter()
                .map(|p| Project {
                    key: p.key.clone(),
                    name: p.name.clone(),
                    path: p.path.to_string_lossy().into_owned(),
                    git: p.git,
                    hidden: p.hidden,
                    from_chats: p.from_chats,
                    missing: p.missing,
                    worktrees: p.worktrees.iter().map(|w| w.name.clone()).collect(),
                })
                .collect(),
            chats,
            reasons,
            left_out: scan.left_out.clone(),
            warnings: scan.warnings.clone(),
        }
    }
}
