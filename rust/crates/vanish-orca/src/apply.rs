//! Handing the chosen items to the server. Every item is added by itself and looked up first, so an
//! interrupted import continues where it stopped and a repeated one only adds what is new.

use std::collections::HashMap;
use std::future::Future;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::Models;
use crate::transcript::{self, History};
use crate::types::{Account, Chat, Continuation, Project, Provider, Scan, Server};

/// Why the server could not look up or store an item.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct HostError(pub String);

/// What makes an item the same one on a later import.
#[derive(Debug, Clone, Copy)]
pub enum Lookup<'a> {
    /// The same by provider and folder. Without a folder, an [`InPlace`](crate::Access::InPlace)
    /// account is the vendor's default and a [`NeedsSignIn`](crate::Access::NeedsSignIn) one is told apart by its label.
    Account(&'a Account),
    Server(&'a Server),
    Project(&'a Path),
}

/// A chat the core already holds: imported earlier, or a session started in Vanish itself.
#[derive(Debug, Clone)]
pub struct Existing {
    pub project_id: String,
    /// The time the vendor's transcript had when it was imported, as [`Chat::updated_at`] writes it.
    pub updated_at: Option<String>,
    /// A turn has run in Vanish. Its history is then Vanish's own and is never replaced.
    pub ran_here: bool,
}

/// A chat to create. It must be stored with its history in one step, or not at all.
#[derive(Debug)]
pub struct NewChat<'a> {
    pub chat: &'a Chat,
    pub project_id: &'a str,
    /// `None`: whichever account is selected when the chat runs.
    pub account_id: Option<&'a str>,
    /// The session is held elsewhere: continue a fork of it, never the session itself.
    pub fork: bool,
    pub history: History,
}

/// What the core and its settings provide. Every method returns Vanish's id of the item.
pub trait Host: Sync {
    fn find(
        &self,
        item: Lookup<'_>,
    ) -> impl Future<Output = Result<Option<String>, HostError>> + Send;
    fn add_account(
        &self,
        account: &Account,
    ) -> impl Future<Output = Result<String, HostError>> + Send;
    fn add_server(&self, server: &Server)
    -> impl Future<Output = Result<String, HostError>> + Send;
    fn add_project(
        &self,
        project: &Project,
    ) -> impl Future<Output = Result<String, HostError>> + Send;
    fn find_chat(
        &self,
        provider: Provider,
        session_id: &str,
    ) -> impl Future<Output = Result<Option<Existing>, HostError>> + Send;
    /// The models that can be chosen now.
    fn models(&self) -> &Models;
    /// Adds the chat, or brings an imported one up to date ([`Existing`]). What the user changed in
    /// Vanish, such as its title, stays.
    fn add_chat(&self, chat: NewChat<'_>)
    -> impl Future<Output = Result<String, HostError>> + Send;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Choice {
    Take,
    /// For a chat: continue a fork.
    Copy,
    Skip,
}

/// What to take. An item without a choice follows the defaults.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Choices {
    /// By item key.
    pub items: HashMap<String, Choice>,
    /// Also projects hidden in Orca that no taken chat needs.
    pub hidden_projects: bool,
    /// Also chats that can only be shown.
    pub history_only: bool,
    /// Take chats another program has open, as forks.
    pub copy_open_chats: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Account,
    Server,
    Project,
    Chat,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type", content = "detail")]
pub enum Outcome {
    Added,
    /// Imported before, and now brought up to date.
    Refreshed,
    AlreadyThere,
    Skipped(String),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportItem {
    pub kind: Kind,
    pub key: String,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub items: Vec<ReportItem>,
}

impl Report {
    #[must_use]
    pub fn count(&self, kind: Kind, matches: impl Fn(&Outcome) -> bool) -> usize {
        self.items
            .iter()
            .filter(|item| item.kind == kind && matches(&item.outcome))
            .count()
    }

    fn push(&mut self, kind: Kind, key: &str, outcome: Outcome) {
        self.items.push(ReportItem {
            kind,
            key: key.to_owned(),
            outcome,
        });
    }
}

async fn ensure<H: Host>(
    host: &H,
    lookup: Lookup<'_>,
    add: impl Future<Output = Result<String, HostError>>,
) -> (Option<String>, Outcome) {
    match host.find(lookup).await {
        Ok(Some(id)) => (Some(id), Outcome::AlreadyThere),
        Ok(None) => match add.await {
            Ok(id) => (Some(id), Outcome::Added),
            Err(error) => (None, Outcome::Failed(error.0)),
        },
        Err(error) => (None, Outcome::Failed(error.0)),
    }
}

const NOT_CHOSEN: &str = "Not chosen.";

/// Why a chat is not taken, or whether it is taken as a fork.
fn decide(chat: &Chat, choices: &Choices) -> Result<bool, String> {
    let choice = choices.items.get(&chat.key).copied();
    if choice == Some(Choice::Skip) {
        return Err(NOT_CHOSEN.to_owned());
    }
    if let Continuation::HistoryOnly { reason } = &chat.continuation {
        return if choice.is_some() || choices.history_only {
            Ok(false)
        } else {
            Err(reason.clone())
        };
    }
    let copy = choice == Some(Choice::Copy) || (chat.open && choices.copy_open_chats);
    if copy && chat.provider == Provider::Antigravity {
        return Err("Antigravity cannot fork a conversation.".to_owned());
    }
    if chat.open && !copy {
        return Err(
            "Another program has it open. Close it there and import again, or take a \
                    copy."
                .to_owned(),
        );
    }
    Ok(copy)
}

/// Imports the chosen items. Accounts, servers and projects come first, since chats refer to them.
pub async fn apply<H: Host>(scan: &Scan, choices: &Choices, host: &H) -> Report {
    let mut report = Report::default();
    let skip = |key: &str| choices.items.get(key) == Some(&Choice::Skip);

    let mut accounts = HashMap::new();
    for account in &scan.accounts {
        if skip(&account.key) {
            report.push(
                Kind::Account,
                &account.key,
                Outcome::Skipped(NOT_CHOSEN.into()),
            );
            continue;
        }
        let (id, outcome) = ensure(host, Lookup::Account(account), host.add_account(account)).await;
        report.push(Kind::Account, &account.key, outcome);
        if let Some(id) = id {
            accounts.insert(account.key.as_str(), id);
        }
    }

    for server in &scan.servers {
        let outcome = if skip(&server.key) {
            Outcome::Skipped(NOT_CHOSEN.into())
        } else {
            ensure(host, Lookup::Server(server), host.add_server(server))
                .await
                .1
        };
        report.push(Kind::Server, &server.key, outcome);
    }

    // A project a taken chat needs is taken unless it was refused.
    let needed: std::collections::HashSet<&str> = scan
        .chats
        .iter()
        .filter(|chat| decide(chat, choices).is_ok())
        .filter_map(|chat| chat.project.as_deref())
        .collect();
    let mut projects = HashMap::new();
    for project in &scan.projects {
        let chosen = choices.items.get(&project.key).copied();
        let wanted = match chosen {
            Some(choice) => choice != Choice::Skip,
            None if needed.contains(project.key.as_str()) => true,
            None => !project.from_chats && (!project.hidden || choices.hidden_projects),
        };
        let outcome = if !wanted {
            Outcome::Skipped(match (chosen, project.hidden) {
                (None, true) => "Hidden in Orca.".to_owned(),
                (None, false) => "None of its chats is taken.".to_owned(),
                (Some(_), _) => NOT_CHOSEN.to_owned(),
            })
        } else if project.missing {
            Outcome::Skipped("Its folder no longer exists.".to_owned())
        } else {
            let lookup = Lookup::Project(&project.path);
            let (id, outcome) = ensure(host, lookup, host.add_project(project)).await;
            if let Some(id) = id {
                projects.insert(project.key.as_str(), id);
            }
            outcome
        };
        report.push(Kind::Project, &project.key, outcome);
    }

    for chat in &scan.chats {
        let outcome = import_chat(chat, choices, host, &projects, &accounts).await;
        report.push(Kind::Chat, &chat.key, outcome);
    }
    report
}

async fn import_chat<H: Host>(
    chat: &Chat,
    choices: &Choices,
    host: &H,
    projects: &HashMap<&str, String>,
    accounts: &HashMap<&str, String>,
) -> Outcome {
    // Before anything else, so a chat imported earlier is never reported as skipped.
    let existing = match host.find_chat(chat.provider, &chat.session_id).await {
        Ok(existing) => existing,
        Err(error) => return Outcome::Failed(error.0),
    };
    let (project_id, fork) = if let Some(existing) = &existing {
        let choice = choices.items.get(&chat.key).copied();
        let newer = existing
            .updated_at
            .as_deref()
            .is_none_or(|imported| chat.updated_at.as_str() > imported);
        // An open one is written again even when unchanged, so that it is continued as a copy.
        let forks = chat.provider != Provider::Antigravity;
        let fork = forks && (chat.open || choice == Some(Choice::Copy));
        if existing.ran_here || choice == Some(Choice::Skip) || !(newer || chat.open && forks) {
            return Outcome::AlreadyThere;
        }
        (existing.project_id.as_str(), fork)
    } else {
        let fork = match decide(chat, choices) {
            Ok(fork) => fork,
            Err(reason) => return Outcome::Skipped(reason),
        };
        let Some(project_id) = chat.project.as_deref().and_then(|key| projects.get(key)) else {
            // Its folder, and so its project, may be gone.
            return Outcome::Skipped(match &chat.continuation {
                Continuation::HistoryOnly { reason } => reason.clone(),
                _ => "Its project was not taken.".to_owned(),
            });
        };
        (project_id.as_str(), fork)
    };
    let (provider, path, models) = (
        chat.provider,
        chat.transcript.clone(),
        host.models().clone(),
    );
    let read = move || transcript::read_history(provider, &path, &models);
    let history = match tokio::task::spawn_blocking(read).await {
        Ok(Ok(history)) => history,
        Ok(Err(error)) => return Outcome::Failed(format!("Its transcript: {error}.")),
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    let new = NewChat {
        chat,
        project_id,
        account_id: chat
            .account
            .as_deref()
            .and_then(|key| accounts.get(key))
            .map(String::as_str),
        fork,
        history,
    };
    match host.add_chat(new).await {
        Ok(_) if existing.is_some() => Outcome::Refreshed,
        Ok(_) => Outcome::Added,
        Err(error) => Outcome::Failed(error.0),
    }
}
