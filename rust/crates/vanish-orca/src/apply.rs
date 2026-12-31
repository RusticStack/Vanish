//! Handing the chosen items to the server. Every item is added by itself and looked up first, so an
//! interrupted import continues where it stopped and a repeated one only adds what is new.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::Path;

use vanish_contracts::{
    OrcaChoice as Choice, OrcaChoices as Choices, OrcaKind as Kind, OrcaOutcome as Outcome,
    OrcaReportItem as ReportItem,
};

use crate::folders;
use crate::transcript::{self, History};
use crate::types::{Account, Chat, Continuation, Project, Provider, Scan};

/// Why the server could not look up or store an item.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct HostError(pub String);

/// What makes an item the same one on a later import.
#[derive(Debug, Clone, Copy)]
pub enum Lookup<'a> {
    /// The same by provider and folder. Without a folder, an [`InPlace`](crate::Access::InPlace)
    /// account is the vendor's default and a [`NeedsSignIn`](crate::Access::NeedsSignIn) one is
    /// told apart by its key.
    Account(&'a Account),
    Project(&'a Path),
}

/// An account or project Vanish has or had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Known {
    /// Vanish's id of it.
    Here(String),
    /// The user removed it in Vanish.
    Removed,
}

/// A chat Vanish has or had: imported earlier, or a session started in Vanish itself.
#[derive(Debug, Clone)]
pub enum KnownChat {
    Here(Existing),
    /// The user deleted it in Vanish.
    Removed,
}

#[derive(Debug, Clone)]
pub struct Existing {
    pub history_only: bool,
    pub project_id: String,
    /// The time the vendor's transcript had when it was imported, as [`Chat::updated_at`] writes it.
    pub updated_at: Option<String>,
    /// A turn has run in Vanish. Its history is then Vanish's own and is never replaced.
    pub ran_here: bool,
    /// Its first turn will continue a fork ([`NewChat::fork`]).
    pub fork: bool,
}

/// A chat to create. It must be stored with its history in one step, or not at all.
#[derive(Debug)]
pub struct NewChat<'a> {
    pub chat: &'a Chat,
    pub project_id: &'a str,
    /// The account whose folder holds the session. `None`: the vendor's default.
    pub account_id: Option<&'a str>,
    /// Of the worktree the chat ran in, when Orca knows it.
    pub branch: Option<&'a str>,
    /// The session is held elsewhere: continue a fork of it, never the session itself.
    pub fork: bool,
    pub history: History,
}

/// What the core and its settings provide.
pub trait Host: Sync {
    /// `None` for an item Vanish never had.
    fn find(
        &self,
        item: Lookup<'_>,
    ) -> impl Future<Output = Result<Option<Known>, HostError>> + Send;
    /// Returns Vanish's id of it, as [`add_project`](Self::add_project) does.
    fn add_account(
        &self,
        account: &Account,
    ) -> impl Future<Output = Result<String, HostError>> + Send;
    fn add_project(
        &self,
        project: &Project,
    ) -> impl Future<Output = Result<String, HostError>> + Send;
    /// The same place as a new chat started without a project.
    fn history_project(&self) -> impl Future<Output = Result<String, HostError>> + Send;
    fn find_chat(
        &self,
        provider: Provider,
        session_id: &str,
    ) -> impl Future<Output = Result<Option<KnownChat>, HostError>> + Send;
    /// Adds the chat, or brings an imported one up to date ([`Existing`]). What the user changed in
    /// Vanish, such as its title, stays.
    fn add_chat(&self, chat: NewChat<'_>) -> impl Future<Output = Result<(), HostError>> + Send;
}

/// The keys of what Vanish has already, and of what the user removed there.
///
/// # Errors
///
/// When the host cannot look an item up.
pub async fn known<H: Host>(
    scan: &Scan,
    host: &H,
) -> Result<(Vec<String>, Vec<String>), HostError> {
    let (mut present, mut removed) = (Vec::new(), Vec::new());
    let mut add = |key: &str, is_here: bool| {
        let keys = if is_here { &mut present } else { &mut removed };
        keys.push(key.to_owned());
    };
    let items = (scan.accounts.iter().map(|a| (&a.key, Lookup::Account(a)))).chain(
        scan.projects
            .iter()
            .map(|p| (&p.key, Lookup::Project(&p.path))),
    );
    for (key, item) in items {
        if let Some(known) = host.find(item).await? {
            add(key, matches!(known, Known::Here(_)));
        }
    }
    for chat in &scan.chats {
        if let Some(known) = host.find_chat(chat.provider, &chat.session_id).await? {
            add(&chat.key, matches!(known, KnownChat::Here(_)));
        }
    }
    Ok((present, removed))
}

const NOT_CHOSEN: &str = "Not chosen.";
const REMOVED: &str = "You removed it in Vanish.";

fn by_name(choices: &Choices, key: &str) -> bool {
    matches!(
        choices.items.get(key),
        Some(Choice::Take | Choice::Copy | Choice::History)
    )
}

/// Why a chat is not taken, or whether it is taken as a fork.
fn decide(chat: &Chat, choices: &Choices) -> Result<bool, String> {
    let choice = choices.items.get(&chat.key).copied();
    if choice == Some(Choice::Skip) {
        return Err(NOT_CHOSEN.to_owned());
    }
    if let Continuation::HistoryOnly { reason } = &chat.continuation {
        return if choice == Some(Choice::History)
            || (choice.is_some() && choices.reviewed.is_none())
        {
            Ok(false)
        } else {
            Err(reason.clone())
        };
    }
    if choice == Some(Choice::History) {
        return Err("The session can now be continued. Look again before importing it.".to_owned());
    }
    let copy = choice == Some(Choice::Copy);
    if chat.open && !copy {
        return Err(
            "Another program has it open. Close it there and import again, or take a copy."
                .to_owned(),
        );
    }
    Ok(copy)
}

/// How many items [`apply`] reports on.
#[must_use]
pub fn total(scan: &Scan) -> usize {
    scan.accounts.len() + scan.projects.len() + scan.chats.len()
}

/// Imports the chosen items and reports each to `done`. Accounts and projects come first, since
/// chats refer to them. The app keeps the SSH servers itself, so they are not touched here.
///
/// Every step is complete in itself: an import that is dropped keeps what it moved, and the next
/// one goes on from there.
pub async fn apply<H: Host>(
    scan: &Scan,
    choices: &Choices,
    host: &H,
    mut done: impl FnMut(ReportItem) + Send,
) {
    let mut report = |kind, key: &str, outcome| {
        done(ReportItem {
            kind,
            key: key.to_owned(),
            outcome,
        });
    };

    let mut accounts = HashMap::new();
    for account in &scan.accounts {
        let skip = choices.items.get(&account.key) == Some(&Choice::Skip);
        let outcome = match host.find(Lookup::Account(account)).await {
            // Also when it is not chosen: chats can still run on it.
            Ok(Some(Known::Here(id))) => {
                accounts.insert(account.key.as_str(), id);
                Outcome::AlreadyThere
            }
            Ok(_) if skip => Outcome::Skipped(NOT_CHOSEN.to_owned()),
            Ok(Some(Known::Removed)) if !by_name(choices, &account.key) => {
                Outcome::Skipped(REMOVED.to_owned())
            }
            Ok(_) => match host.add_account(account).await {
                Ok(id) => {
                    accounts.insert(account.key.as_str(), id);
                    Outcome::Added
                }
                Err(error) => Outcome::Failed(error.0),
            },
            Err(error) => Outcome::Failed(error.0),
        };
        report(Kind::Account, &account.key, outcome);
    }

    // A project a taken chat needs is taken unless it was refused.
    let mut needed: HashSet<&str> = HashSet::new();
    let mut needed_by_name: HashSet<&str> = HashSet::new();
    for chat in scan
        .chats
        .iter()
        .filter(|chat| decide(chat, choices).is_ok())
    {
        let Some(project) = chat.project.as_deref() else {
            continue;
        };
        needed.insert(project);
        if by_name(choices, &chat.key) {
            needed_by_name.insert(project);
        }
    }
    let mut projects = HashMap::new();
    for project in &scan.projects {
        let key = project.key.as_str();
        let chosen = choices.items.get(key).copied();
        let wanted = match chosen {
            Some(choice) => choice != Choice::Skip,
            None => needed.contains(key) || !project.from_chats && !project.hidden,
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
            let brought_back = chosen.is_some() || needed_by_name.contains(key);
            match host.find(Lookup::Project(&project.path)).await {
                Ok(Some(Known::Here(id))) => {
                    projects.insert(key, Ok(id));
                    Outcome::AlreadyThere
                }
                Ok(Some(Known::Removed)) if !brought_back => {
                    projects.insert(key, Err("You removed its project in Vanish."));
                    Outcome::Skipped(REMOVED.to_owned())
                }
                Ok(_) => match host.add_project(project).await {
                    Ok(id) => {
                        projects.insert(key, Ok(id));
                        Outcome::Added
                    }
                    Err(error) => Outcome::Failed(error.0),
                },
                Err(error) => Outcome::Failed(error.0),
            }
        };
        report(Kind::Project, key, outcome);
    }

    let mut taken = Taken {
        accounts,
        projects,
        history: None,
    };
    for chat in &scan.chats {
        let outcome = import_chat(scan, chat, choices, host, &mut taken).await;
        report(
            Kind::Chat,
            &chat.key,
            outcome.unwrap_or_else(|error| Outcome::Failed(error.0)),
        );
    }
}

/// Vanish's ids by item key. A project the user removed has the reason its chats stay out.
struct Taken<'a> {
    history: Option<String>,
    accounts: HashMap<&'a str, String>,
    projects: HashMap<&'a str, Result<String, &'static str>>,
}

/// The session exists only in its account's own folder.
fn needs_its_account(chat: &Chat) -> bool {
    matches!(
        &chat.continuation,
        Continuation::Claude {
            only_config_dir: Some(_)
        } | Continuation::Codex {
            only_codex_home: Some(_)
        }
    )
}

fn branch<'a>(scan: &'a Scan, chat: &Chat) -> Option<&'a str> {
    let folder = folders::key(chat.cwd.as_deref()?);
    let project = scan
        .projects
        .iter()
        .find(|p| Some(&p.key) == chat.project.as_ref())?;
    let worktree = project
        .worktrees
        .iter()
        .find(|w| folders::key(&w.path) == folder)?;
    worktree.branch.as_deref()
}

async fn import_chat<H: Host>(
    scan: &Scan,
    chat: &Chat,
    choices: &Choices,
    host: &H,
    taken: &mut Taken<'_>,
) -> Result<Outcome, HostError> {
    // Before anything else, so a chat imported earlier is never reported as skipped.
    let existing = match host.find_chat(chat.provider, &chat.session_id).await? {
        Some(KnownChat::Here(existing)) => Some(existing),
        Some(KnownChat::Removed) if !by_name(choices, &chat.key) => {
            return Ok(Outcome::Skipped(REMOVED.to_owned()));
        }
        _ => None,
    };
    let (project_id, fork) = if let Some(existing) = &existing {
        let choice = choices.items.get(&chat.key).copied();
        let newer = existing
            .updated_at
            .as_deref()
            .is_none_or(|imported| chat.updated_at.as_str() > imported);
        // Refreshing a transcript cannot grant a resume, or drop one when a folder disappears.
        if existing.history_only != matches!(chat.continuation, Continuation::HistoryOnly { .. }) {
            return Ok(Outcome::AlreadyThere);
        }
        let fork =
            !existing.history_only && (existing.fork || chat.open || choice == Some(Choice::Copy));
        // One that is open now is written again even when unchanged, to be continued as a copy.
        let changed = newer || fork != existing.fork;
        if existing.ran_here || choice == Some(Choice::Skip) || !changed {
            return Ok(Outcome::AlreadyThere);
        }
        (existing.project_id.as_str(), fork)
    } else {
        let fork = match decide(chat, choices) {
            Ok(fork) => fork,
            Err(reason) => return Ok(Outcome::Skipped(reason)),
        };
        match chat
            .project
            .as_deref()
            .and_then(|key| taken.projects.get(key))
        {
            Some(Ok(project_id)) => (project_id.as_str(), fork),
            Some(Err(reason)) => return Ok(Outcome::Skipped((*reason).to_owned())),
            None if choices.items.get(&chat.key) == Some(&Choice::History)
                && matches!(chat.continuation, Continuation::HistoryOnly { .. })
                && !scan.projects.iter().any(|project| {
                    Some(&project.key) == chat.project.as_ref() && !project.missing
                }) =>
            {
                let id = match &mut taken.history {
                    Some(id) => id,
                    slot @ None => slot.insert(host.history_project().await?),
                };
                (id.as_str(), false)
            }
            // Its folder, and so its project, may be gone.
            None => {
                return Ok(Outcome::Skipped(match &chat.continuation {
                    Continuation::HistoryOnly { reason } => reason.clone(),
                    _ => "Its project was not taken.".to_owned(),
                }));
            }
        }
    };
    let account_id = chat
        .account
        .as_deref()
        .and_then(|key| taken.accounts.get(key));
    if account_id.is_none() && needs_its_account(chat) {
        return Ok(Outcome::Skipped("Its account was not taken.".to_owned()));
    }
    let (provider, path) = (chat.provider, chat.transcript.clone());
    let read = move || transcript::read_history(provider, &path);
    let history = tokio::task::spawn_blocking(read)
        .await
        .map_err(|error| HostError(error.to_string()))?
        .map_err(|error| HostError(format!("Its transcript: {error}.")))?;
    if history.messages.is_empty() {
        return Err(HostError(
            "Its transcript no longer has a readable message. Look again.".to_owned(),
        ));
    }
    host.add_chat(NewChat {
        chat,
        project_id,
        account_id: account_id.map(String::as_str),
        branch: branch(scan, chat),
        fork,
        history,
    })
    .await?;
    Ok(if existing.is_some() {
        Outcome::Refreshed
    } else {
        Outcome::Added
    })
}
