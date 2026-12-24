//! What the import screen gets.

use std::collections::HashMap;

use vanish_contracts::{OrcaAccount, OrcaChat, OrcaProject, OrcaScan, OrcaServer};

use crate::types::{Access, Continuation, Scan};
use crate::{folders, transcript};

/// In UTF-16 units, as a JavaScript client counts.
pub const MAX_TITLE: usize = 120;

impl From<&Scan> for OrcaScan {
    fn from(scan: &Scan) -> Self {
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
                        let held = reasons.iter().position(|r| r == reason);
                        Some(held.unwrap_or_else(|| {
                            reasons.push(reason.clone());
                            reasons.len() - 1
                        }) as u64)
                    }
                    _ => None,
                };
                let root = chat.project.as_deref().and_then(|key| roots.get(key));
                OrcaChat {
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
                .map(|a| OrcaAccount {
                    key: a.key.clone(),
                    provider: a.provider,
                    label: a.label.clone(),
                    organization: a.organization.clone(),
                    needs_sign_in: a.access == Access::NeedsSignIn,
                    in_orca_folder: a.in_orca_folder,
                    selected: a.selected,
                })
                .collect(),
            servers: scan
                .servers
                .iter()
                .map(|s| OrcaServer {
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
                .map(|p| OrcaProject {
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
            ..Self::default()
        }
    }
}
