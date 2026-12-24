//! Moving over from Orca, and without it from Claude Code and Codex themselves. The server of this
//! computer looks and moves, because their folders are here; SSH servers are found with the rest and
//! belong to `machines`.

use std::cell::RefCell;
use std::rc::Rc;

use indexmap::IndexMap;
use indexmap::map::Entry;
use nsh_core::prelude::*;
use vanish_client::contracts::{
    self, Empty, OrcaImportProgress, OrcaKind, OrcaOutcome, OrcaProvider, OrcaReportItem, methods,
};
use vanish_client::{FeedEvent, ServerKey};

use crate::live::{self, LiveFeed};
use crate::server::LOCAL;
use crate::threads::Provider;

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct OrcaAccount {
    pub key: String,
    pub provider: Provider,
    /// The address Orca shows, or "Default".
    pub label: String,
    pub organization: Option<String>,
    /// Its sign-in is in Orca's own vault, which nobody else opens.
    pub needs_sign_in: bool,
    /// Its folder is in Orca's data: with that folder the account is gone too.
    pub in_orca_folder: bool,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct OrcaServer {
    pub key: String,
    pub label: String,
    /// Its name in the user's ssh config.
    pub config_host: Option<String>,
    pub host: String,
    pub port: u32,
    pub user: Option<String>,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct OrcaProject {
    pub key: String,
    pub name: String,
    pub path: String,
    pub git: bool,
    pub hidden: bool,
    /// Not a project in Orca: a folder chats were held in.
    pub from_chats: bool,
    pub missing: bool,
    pub worktrees: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct OrcaChat {
    pub key: String,
    pub provider: Provider,
    pub title: String,
    /// The key of its project.
    pub project: Option<String>,
    pub updated_at: String,
    /// Another program has it open: it can only be taken as a copy.
    pub open: bool,
    /// Can be shown and not continued: an index into `reasons`.
    pub history_only: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct OrcaLeftOut {
    pub what: String,
    pub reason: String,
}

/// What was found.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct OrcaFinding {
    pub accounts: Vec<OrcaAccount>,
    pub servers: Vec<OrcaServer>,
    pub projects: Vec<OrcaProject>,
    pub chats: Vec<OrcaChat>,
    pub reasons: Vec<String>,
    pub left_out: Vec<OrcaLeftOut>,
    pub warnings: Vec<String>,
    /// Keys of what is in Vanish already. Servers are not among them.
    pub present: Vec<String>,
    /// Keys of what was moved earlier and removed in Vanish since.
    pub removed: Vec<String>,
}

fn provider(provider: OrcaProvider) -> Provider {
    match provider {
        OrcaProvider::Claude => Provider::Claude,
        OrcaProvider::Codex => Provider::Codex,
        OrcaProvider::Antigravity => Provider::Antigravity,
    }
}

impl From<contracts::OrcaScan> for OrcaFinding {
    fn from(scan: contracts::OrcaScan) -> Self {
        Self {
            accounts: scan
                .accounts
                .into_iter()
                .map(|account| OrcaAccount {
                    key: account.key,
                    provider: provider(account.provider),
                    label: account.label,
                    organization: account.organization,
                    needs_sign_in: account.needs_sign_in,
                    in_orca_folder: account.in_orca_folder,
                    selected: account.selected,
                })
                .collect(),
            servers: scan
                .servers
                .into_iter()
                .map(|server| OrcaServer {
                    key: server.key,
                    label: server.label,
                    config_host: server.config_host,
                    host: server.host,
                    port: server.port.into(),
                    user: server.user,
                })
                .collect(),
            projects: scan
                .projects
                .into_iter()
                .map(|project| OrcaProject {
                    key: project.key,
                    name: project.name,
                    path: project.path,
                    git: project.git,
                    hidden: project.hidden,
                    from_chats: project.from_chats,
                    missing: project.missing,
                    worktrees: project.worktrees,
                })
                .collect(),
            chats: scan
                .chats
                .into_iter()
                .map(|chat| OrcaChat {
                    key: chat.key,
                    provider: provider(chat.provider),
                    title: chat.title,
                    project: chat.project,
                    updated_at: chat.updated_at,
                    open: chat.open,
                    history_only: chat.history_only.and_then(|index| index.try_into().ok()),
                })
                .collect(),
            reasons: scan.reasons,
            left_out: scan
                .left_out
                .into_iter()
                .map(|left| OrcaLeftOut {
                    what: left.what,
                    reason: left.reason,
                })
                .collect(),
            warnings: scan.warnings,
            present: scan.present,
            removed: scan.removed,
        }
    }
}

/// Where chats are taken from.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum OrcaSource {
    Orca,
    /// The folders Claude Code and Codex keep their own chats in.
    Programs,
}

/// Looking at what there is to move over.
#[module]
pub struct Orca;

#[module]
impl Orca {
    /// What Orca has on this computer; nothing when it is not here.
    pub async fn scan() -> Result<Option<OrcaFinding>, String> {
        let found = live::command(|client| {
            client.call::<methods::OrcaScan>(ServerKey::new(LOCAL), &Empty {})
        })
        .await?;
        Ok(found.scan.map(OrcaFinding::from))
    }

    /// The chats Claude Code and Codex keep on this computer; nothing when there are none.
    pub async fn scan_programs() -> Result<Option<OrcaFinding>, String> {
        let found = live::command(|client| {
            client.call::<methods::ProgramsScan>(ServerKey::new(LOCAL), &Empty {})
        })
        .await?;
        Ok(found.scan.map(OrcaFinding::from))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum OrcaChoice {
    Take,
    /// A chat another program has open.
    Copy,
    Skip,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct OrcaPick {
    pub key: String,
    pub choice: OrcaChoice,
}

/// What to take. An item that is not named follows the usual rules.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct OrcaPicks {
    pub items: Vec<OrcaPick>,
    pub hidden_projects: bool,
    pub history_only: bool,
    pub copy_open_chats: bool,
}

impl From<OrcaPicks> for contracts::OrcaChoices {
    fn from(picks: OrcaPicks) -> Self {
        Self {
            items: picks
                .items
                .into_iter()
                .map(|pick| {
                    let choice = match pick.choice {
                        OrcaChoice::Take => contracts::OrcaChoice::Take,
                        OrcaChoice::Copy => contracts::OrcaChoice::Copy,
                        OrcaChoice::Skip => contracts::OrcaChoice::Skip,
                    };
                    (pick.key, choice)
                })
                .collect(),
            hidden_projects: picks.hidden_projects,
            history_only: picks.history_only,
            copy_open_chats: picks.copy_open_chats,
        }
    }
}

/// How far a move is.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct OrcaMoveState {
    pub done: u32,
    pub total: u32,
    /// Everything has an outcome.
    pub finished: bool,
    /// Why it ended early.
    pub failure: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum OrcaItemKind {
    Account,
    Server,
    Project,
    Chat,
}

#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum OrcaResult {
    Added,
    Refreshed,
    AlreadyThere,
    Skipped,
    Failed,
}

/// What became of one item.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct OrcaMoved {
    pub kind: OrcaItemKind,
    pub key: String,
    pub outcome: OrcaResult,
    /// Why it was skipped or failed.
    pub detail: Option<String>,
}

impl From<&OrcaReportItem> for OrcaMoved {
    fn from(item: &OrcaReportItem) -> Self {
        let (outcome, detail) = match &item.outcome {
            OrcaOutcome::Added => (OrcaResult::Added, None),
            OrcaOutcome::Refreshed => (OrcaResult::Refreshed, None),
            OrcaOutcome::AlreadyThere => (OrcaResult::AlreadyThere, None),
            OrcaOutcome::Skipped(why) => (OrcaResult::Skipped, Some(why.clone())),
            OrcaOutcome::Failed(why) => (OrcaResult::Failed, Some(why.clone())),
        };
        Self {
            kind: match item.kind {
                OrcaKind::Account => OrcaItemKind::Account,
                OrcaKind::Server => OrcaItemKind::Server,
                OrcaKind::Project => OrcaItemKind::Project,
                OrcaKind::Chat => OrcaItemKind::Chat,
            },
            key: item.key.clone(),
            outcome,
            detail,
        }
    }
}

type Moved = IndexMap<String, OrcaReportItem>;

/// Keeps what became of an item. A move that lost its connection starts over and finds in
/// Vanish what it added itself: that stays "added".
fn keep(moved: &mut Moved, item: OrcaReportItem) {
    match moved.entry(item.key.clone()) {
        Entry::Vacant(entry) => {
            entry.insert(item);
        }
        Entry::Occupied(mut entry) => {
            let again = matches!(
                item.outcome,
                OrcaOutcome::AlreadyThere | OrcaOutcome::Refreshed
            );
            let before = matches!(
                entry.get().outcome,
                OrcaOutcome::Added | OrcaOutcome::Refreshed
            );
            if !(again && before) {
                entry.insert(item);
            }
        }
    }
}

fn advance(state: &mut OrcaMoveState, moved: &mut Moved, event: FeedEvent<OrcaImportProgress>) {
    match event {
        FeedEvent::Value(progress) => {
            state.done = progress.done.try_into().unwrap_or(u32::MAX);
            state.total = progress.total.try_into().unwrap_or(u32::MAX);
            state.finished = progress.done >= progress.total;
            for item in progress.items {
                keep(moved, item);
            }
        }
        FeedEvent::Restarted => state.done = 0,
        FeedEvent::Failed(error) => state.failure = Some(error.to_string()),
    }
}

/// A running move. Disposing of it stops the move after the item at hand; what was moved stays.
#[class]
pub struct OrcaMove {
    feed: LiveFeed<OrcaMoveState>,
    moved: Rc<RefCell<Moved>>,
}

#[class]
impl OrcaMove {
    /// Starts moving what was chosen, on the server of this computer.
    pub fn new(from: OrcaSource, picks: OrcaPicks) -> OrcaMove {
        let moved = Rc::<RefCell<Moved>>::default();
        let into = Rc::clone(&moved);
        let hear = move |state: &mut OrcaMoveState, event: FeedEvent<OrcaImportProgress>| {
            advance(state, &mut into.borrow_mut(), event);
        };
        let (server, picks) = (ServerKey::new(LOCAL), picks.into());
        let feed = match from {
            OrcaSource::Orca => LiveFeed::new::<methods::OrcaImport>(server, &picks, hear),
            OrcaSource::Programs => LiveFeed::new::<methods::ProgramsImport>(server, &picks, hear),
        };
        OrcaMove { feed, moved }
    }

    /// How far it is.
    pub fn now(&self) -> OrcaMoveState {
        self.feed.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(state)] listener: Callback<OrcaMoveState>) -> Stop {
        self.feed.on_change(listener)
    }

    /// What became of the items so far.
    pub fn items(&self) -> Vec<OrcaMoved> {
        self.moved.borrow().values().map(OrcaMoved::from).collect()
    }
}

pub fn register(registry: &mut Registry) {
    registry.module::<Orca>().class::<OrcaMove>();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(done: u64, outcomes: &[(&str, OrcaOutcome)]) -> FeedEvent<OrcaImportProgress> {
        FeedEvent::Value(OrcaImportProgress {
            done,
            total: 3,
            items: outcomes
                .iter()
                .map(|(key, outcome)| OrcaReportItem {
                    kind: OrcaKind::Chat,
                    key: (*key).to_owned(),
                    outcome: outcome.clone(),
                })
                .collect(),
        })
    }

    #[test]
    fn a_move_that_starts_over_still_says_what_it_added() {
        let mut state = OrcaMoveState::default();
        let mut moved = Moved::default();
        let failed = || OrcaOutcome::Failed("Its file ends in a line.".to_owned());
        for event in [
            progress(0, &[]),
            progress(2, &[("one", OrcaOutcome::Added), ("two", failed())]),
            FeedEvent::Restarted,
            progress(1, &[("one", OrcaOutcome::Refreshed)]),
        ] {
            advance(&mut state, &mut moved, event);
        }
        assert!(!state.finished);
        advance(
            &mut state,
            &mut moved,
            progress(
                3,
                &[
                    ("two", OrcaOutcome::Added),
                    ("three", OrcaOutcome::AlreadyThere),
                ],
            ),
        );
        assert!(state.finished);
        let outcomes: Vec<_> = moved.values().map(|item| item.outcome.clone()).collect();
        assert_eq!(
            outcomes,
            [
                OrcaOutcome::Added,
                OrcaOutcome::Added,
                OrcaOutcome::AlreadyThere
            ]
        );
    }
}
