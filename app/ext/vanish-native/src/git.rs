//! Git in the app: what a folder offers, its branches, where a chat works, and the commands.
//!
//! What is offered and why is decided in `vanish_client::git`. Here the servers are asked, their
//! answers are kept per folder and TSX hears what changed.

mod ask;
mod branches;
mod commands;
mod folders;
mod homes;
pub mod invented;
mod queries;
mod views;
mod world;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use nsh_core::prelude::*;
use vanish_client::ServerKey;
use vanish_client::contracts::ThreadEnvMode;
use vanish_client::git::actions::{self, ActionKind, Lines, Situation};
use vanish_client::git::repositories::{self, OwnFolder, Reach, Tracked};
use vanish_client::git::worktree::name as folder_name;

use commands::GitPush;
pub use folders::FolderStatus;
use folders::{Detail, Folder, State, Want};
use invented::GitSample;
pub use views::Hearing;
use views::{List, Value};
use world::At;
pub use world::project_folders;

use crate::live::{ListChange, Rows};

pub fn register(registry: &mut Registry) {
    registry
        .module::<Git>()
        .class::<GitPush>()
        .class::<Checkout>()
        .class::<homes::GitRemotes>()
        .class::<CommitFiles>()
        .class::<Branches>()
        .class::<Workspace>()
        .class::<ChatRepositories>();
}

/// Where Git works: the folder of a chat, or of the new chat of a project.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct GitPlace {
    pub server: String,
    /// A chat; null for the new chat of a project.
    pub thread: Option<String>,
    pub project: Option<String>,
    /// The worktree a new chat shares.
    pub worktree: Option<String>,
    /// Another repository than the one the chat works in.
    pub folder: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum GitActionKind {
    Commit,
    #[prop(rename = "commitPush")]
    CommitPush,
    Push,
    Pull,
    /// Offered for a branch that went its own way; it cannot be pressed.
    Sync,
}

/// The button.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct GitAction {
    pub kind: GitActionKind,
    pub label: String,
    /// Why it cannot be pressed now.
    pub reason: Option<String>,
}

/// A line of the menu beside it.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct GitMenuLine {
    pub kind: GitActionKind,
    pub label: String,
    /// Why it cannot be pressed now.
    pub reason: Option<String>,
}

/// What the menu says under its lines.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct GitNotice {
    /// False: a warning.
    pub error: bool,
    pub text: String,
}

/// Added and deleted lines under a name.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct GitLines {
    pub label: String,
    pub insertions: u32,
    pub deletions: u32,
}

/// How much changed.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct GitChanges {
    /// "Uncommitted" or "vs main".
    pub label: String,
    pub insertions: u32,
    pub deletions: u32,
    /// The lines can be told apart by what the files are: `Git.readFiles` has them read.
    pub by_kind: bool,
    /// Empty until they were read.
    pub breakdown: Vec<GitLines>,
}

/// A command that runs in the folder.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct GitRunning {
    pub text: String,
    /// The last line a hook wrote.
    pub output: Option<String>,
    /// Epoch milliseconds.
    pub started_at: Option<f64>,
    pub cancellable: bool,
}

/// What was done. It stands in the place of the button for ten seconds.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct GitDone {
    pub title: String,
    pub description: Option<String>,
}

/// The Git controls of a folder.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct CheckoutState {
    pub folder: Option<String>,
    /// The server can show Git remotes and large files in this checkout.
    pub git_homes: bool,
    /// The folder's own name.
    pub name: String,
    /// Its status was read.
    pub ready: bool,
    /// False once it is known that there is none.
    pub repository: bool,
    /// Null: no branch is checked out, or not known yet.
    pub branch: Option<String>,
    /// The branch the chat last ran on, when the folder is on another one now.
    pub moved_from: Option<String>,
    pub uncommitted: bool,
    /// Not a repository itself, but the project has others in it: none is made here.
    pub holds_repositories: bool,
    /// Nothing to do yet: a chat that never ran in a clean folder.
    pub quiet: bool,
    /// The changes are counted, also while it is quiet.
    pub counts: bool,
    pub initializing: bool,
    /// A branch is being checked out.
    pub switching: bool,
    pub action: GitAction,
    pub menu: Vec<GitMenuLine>,
    pub notices: Vec<GitNotice>,
    pub changes: Option<GitChanges>,
    /// Why the status cannot be read.
    pub error: Option<String>,
    pub running: Option<GitRunning>,
    pub done: Option<GitDone>,
}

/// What a commit or push is to do.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct GitRun {
    pub action: GitActionKind,
    /// Null: written from the changes.
    pub message: Option<String>,
    pub new_branch: bool,
    /// Only the files chosen in the commit dialog.
    pub chosen_files: bool,
}

/// Asked before the default branch is pushed.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct GitQuestion {
    pub title: String,
    pub text: String,
    /// The button that goes on.
    pub go: String,
    /// Why no new branch can be made for it.
    pub no_branch: Option<String>,
}

/// The commit dialog, besides its files.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct CommitState {
    pub name: String,
    pub branch: Option<String>,
    pub is_default: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub total: u32,
    pub chosen: u32,
    /// Of the chosen files.
    pub insertions: u32,
    pub deletions: u32,
}

/// A file that can go into a commit.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct CommitFile {
    pub path: String,
    pub insertions: u32,
    pub deletions: u32,
    pub chosen: bool,
}

/// A branch picker, besides its rows.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BranchesState {
    pub loading: bool,
    pub error: Option<String>,
    /// The line under the list.
    pub line: Option<String>,
    /// The name a new branch would get from what is typed.
    pub create: Option<String>,
    /// Some cannot be chosen while the agent runs.
    pub held: bool,
}

/// What stands behind a branch's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum BranchBadge {
    Current,
    Worktree,
    Remote,
    Default,
}

/// A row of a branch picker.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct Branch {
    pub name: String,
    pub badge: Option<BranchBadge>,
    pub remote: bool,
    /// It cannot be chosen while the agent runs.
    pub held: bool,
}

/// What a new chat works on after a branch was picked.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct PickedBranch {
    /// Null: the project's own folder.
    pub worktree_path: Option<String>,
}

/// The worktree of the project that was worked in last.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct PreviousWorktree {
    pub branch: Option<String>,
    pub path: String,
}

/// A further repository of a project.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct TrackedRepository {
    pub name: String,
    pub path: String,
    /// Where it lies in the project, when the name does not say that.
    pub place: Option<String>,
}

impl TrackedRepository {
    fn of(item: &Tracked, project: Option<&world::Project>) -> Self {
        Self {
            name: item.name.clone(),
            path: item.path.clone(),
            place: project.and_then(|project| item.place(&project.folder)),
        }
    }
}

/// Where a chat works, or a new one may.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct WorkspaceState {
    pub ready: bool,
    /// A new chat may choose where it works.
    pub offered: bool,
    /// The project's own folder is a repository.
    pub repository: bool,
    /// The branch that is checked out where the chat would work.
    pub branch: Option<String>,
    /// Where a chat works that has begun.
    pub fixed_name: Option<String>,
    pub fixed_path: Option<String>,
    pub previous: Option<PreviousWorktree>,
    pub worktree_by_default: bool,
    pub from_origin_by_default: bool,
    /// What a new worktree starts from unless another branch is chosen.
    pub base: Option<String>,
    /// The further repositories a new worktree can get.
    pub repositories: Vec<TrackedRepository>,
    /// Its repositories are being read.
    pub reading: bool,
}

/// A further repository shown with a chat.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatRepository {
    /// Where Git runs for it.
    pub path: String,
    pub name: String,
    /// Its branch, or what is wrong.
    pub detail: String,
    pub failed: bool,
    pub insertions: u32,
    pub deletions: u32,
    /// The user put it there and can take it away.
    pub pinned: bool,
}

/// The further repositories of a chat.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct RepositoriesState {
    pub shown: Vec<ChatRepository>,
    /// Those that can be added.
    pub others: Vec<TrackedRepository>,
    /// Others can be added at all.
    pub open: bool,
    /// There is none yet, and the chat's own folder is no repository either.
    pub explains: bool,
    pub reading: bool,
    /// The chat has a folder of its own with a worktree of each.
    pub own_folder: bool,
    /// The one that is being added.
    pub adding: Option<String>,
    /// Whether there is anything to list.
    pub offered: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum WorktreeCommandKind {
    /// Runs in a new worktree.
    Create,
    /// Runs before one is deleted.
    Remove,
}

/// A command a project runs for its worktrees. It needs the user's approval once.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct WorktreeCommand {
    pub kind: WorktreeCommandKind,
    pub command: String,
    pub approved: bool,
}

/// The worktree that no chat uses once this one is gone.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct LeftWorktree {
    /// Its own name.
    pub folder: String,
    pub path: String,
    /// What goes for good with it, a line for each repository.
    pub lost: Vec<String>,
}

fn count(n: u64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[allow(clippy::cast_precision_loss)]
fn millis(at: i64) -> f64 {
    at as f64
}

impl From<Lines> for GitLines {
    fn from(lines: Lines) -> Self {
        Self {
            label: lines.label,
            insertions: count(lines.insertions),
            deletions: count(lines.deletions),
        }
    }
}

fn want(folder: Option<Folder>, detail: Detail) -> Vec<Want> {
    folder
        .into_iter()
        .map(|folder| Want { folder, detail })
        .collect()
}

fn checkout(place: &GitPlace) -> CheckoutState {
    let at = At::of(place);
    let connected = world::connected(&at.server);
    let nothing = State::default();
    match &at.folder {
        Some(folder) => folders::with(folder, |state| controls(&at, state, connected)),
        None => controls(&at, &nothing, connected),
    }
}

fn controls(at: &At, state: &State, connected: bool) -> CheckoutState {
    let status = state.status.as_ref();
    let local = status.map(|status| &status.local);
    let situation = Situation {
        status,
        busy: state.running.is_some() || state.switching.is_some(),
        connected,
    };
    let action = situation.quick();
    let sum = status.map(actions::changes);
    let chat = at.chat.as_ref();
    let ran = chat.is_some_and(|chat| chat.ran);
    let report = state.running.is_some() || state.done.is_some();
    let quiet = actions::quiet(ran, &action, sum.as_ref(), report, state.error.is_some());
    let changes = sum.map(|sum| {
        // Compared with another branch the lines are not those of the changed files.
        let own = local.is_some_and(|local| {
            (local.insertions, local.deletions) == (sum.insertions, sum.deletions)
        });
        let files = state.present_files().filter(|_| own).unwrap_or_default();
        let lines = files
            .iter()
            .map(|file| (file.path.as_str(), file.insertions, file.deletions));
        GitChanges {
            by_kind: own && sum.insertions + sum.deletions > 0,
            breakdown: actions::breakdown(lines)
                .into_iter()
                .map(Into::into)
                .collect(),
            insertions: count(sum.insertions),
            deletions: count(sum.deletions),
            label: sum.label,
        }
    });
    let warnings = status.map(actions::warnings).unwrap_or_default();
    let notice = |error: bool, text: &str| GitNotice {
        error,
        text: text.to_owned(),
    };
    let mut notices: Vec<_> = warnings
        .into_iter()
        .map(|text| notice(false, text))
        .collect();
    notices.extend(state.error.as_deref().map(|text| notice(true, text)));
    // A chat in a worktree has a branch of its own; one in the shared folder can lose it.
    let moved = chat
        .filter(|chat| chat.worktree.is_none() && !at.beside && state.switching.is_none())
        .and_then(|chat| chat.branch.as_deref())
        .filter(|branch| state.branch().is_some_and(|now| now != *branch));
    let own = own_folder(at);
    let repository = local.map_or(at.folder.is_some(), |local| local.repository)
        && own.as_ref().is_none_or(|own| own.project);
    let several = || own.is_some() || tracked(at).0.iter().any(|repository| repository.git);
    let path = at.folder.as_ref().map(|folder| folder.path.as_str());
    CheckoutState {
        folder: path.map(Into::into),
        git_homes: repository && connected && homes::supported(&at.server),
        name: path.map(folder_name).unwrap_or_default().to_owned(),
        ready: status.is_some(),
        repository,
        branch: state
            .switching
            .clone()
            .or_else(|| state.branch().map(Into::into)),
        moved_from: moved.map(Into::into),
        uncommitted: local.is_some_and(|local| local.changed),
        holds_repositories: !repository && several(),
        quiet,
        counts: actions::counts(quiet, &action),
        initializing: state.initializing,
        switching: state.switching.is_some(),
        action: GitAction {
            kind: action.kind.into(),
            label: action.label.to_owned(),
            reason: action.reason.map(Into::into),
        },
        menu: situation
            .menu()
            .into_iter()
            .map(|line| GitMenuLine {
                kind: line.kind.into(),
                label: line.label.to_owned(),
                reason: line.reason.map(Into::into),
            })
            .collect(),
        notices,
        changes,
        error: state.error.clone(),
        running: state.running.as_ref().map(|running| GitRunning {
            text: running.text.clone(),
            output: running.output.clone(),
            started_at: Some(millis(running.since)),
            cancellable: running.cancellable,
        }),
        done: state.done.as_ref().map(|(done, _)| GitDone {
            title: done.title.clone(),
            description: done.description.clone(),
        }),
    }
}

/// The folders the project tracks, and whether they are being read.
fn tracked(at: &At) -> (Vec<Tracked>, bool) {
    match (&at.project_id, &at.project) {
        (Some(id), Some(project)) => {
            let known = queries::tracked(&at.server, id, project);
            (known.value.unwrap_or_default(), known.loading)
        }
        _ => (Vec::new(), false),
    }
}

/// The Git controls of one folder: its branch, the next action, how much changed.
#[class]
pub struct Checkout(Value<CheckoutState>);

#[class]
impl Checkout {
    /// Follows the folder of a place.
    pub fn new(place: GitPlace) -> Checkout {
        let folder = place.clone();
        Checkout(views::value(
            move || checkout(&place),
            move || want(At::of(&folder).folder, Detail::Remote),
        ))
    }

    /// The state now.
    pub fn now(&self) -> CheckoutState {
        self.0.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(state)] listener: Callback<CheckoutState>) -> Stop {
        self.0.on_change(listener)
    }
}

fn commit(place: &GitPlace) -> CommitState {
    let Some(folder) = At::of(place).folder else {
        let error = "The folder of this thread is not known yet.";
        return commit_state("", &State::default(), Some(error.to_owned()));
    };
    folders::with(&folder, |state| {
        commit_state(folder_name(&folder.path), state, state.error.clone())
    })
}

fn commit_state(name: &str, state: &State, error: Option<String>) -> CommitState {
    let files = state.files.as_deref().unwrap_or_default();
    let (chosen, insertions, deletions) = state.selection.sum(files);
    let local = state.status.as_ref().map(|status| &status.local);
    CommitState {
        name: name.to_owned(),
        branch: state.branch().map(Into::into),
        is_default: local.is_some_and(|local| local.is_default),
        loading: error.is_none() && (state.status.is_none() || state.files.is_none()),
        error,
        total: count(files.len() as u64),
        chosen: count(chosen as u64),
        insertions: count(insertions),
        deletions: count(deletions),
    }
}

fn commit_rows(place: &GitPlace) -> Rows<CommitFile> {
    let Some(folder) = At::of(place).folder else {
        return Rows::new();
    };
    folders::with(&folder, |state| {
        let files = state.files.iter().flatten();
        let row = |file: &vanish_client::git::status::ChangedFile| CommitFile {
            path: file.path.clone(),
            insertions: count(file.insertions),
            deletions: count(file.deletions),
            chosen: state.selection.has(&file.path),
        };
        files
            .map(|file| (file.path.clone().into(), row(file)))
            .collect()
    })
}

/// The files a commit can take. Which are chosen is kept with the folder.
#[class]
pub struct CommitFiles {
    place: GitPlace,
    state: Value<CommitState>,
    rows: List<CommitFile>,
}

#[class]
impl CommitFiles {
    /// Follows the changed files of a folder.
    pub fn new(place: GitPlace) -> CommitFiles {
        let wants = |place: &GitPlace| {
            let place = place.clone();
            move || want(At::of(&place).folder, Detail::Files)
        };
        let (a, b) = (place.clone(), place.clone());
        CommitFiles {
            state: views::value(move || commit(&a), wants(&place)),
            rows: views::list(move || commit_rows(&b), wants(&place)),
            place,
        }
    }

    /// The state besides the files.
    pub fn now(&self) -> CommitState {
        self.state.now()
    }

    /// Hears every later state.
    pub fn on_state(&self, #[args(state)] listener: Callback<CommitState>) -> Stop {
        self.state.on_change(listener)
    }

    /// The path of every file.
    pub fn keys(&self) -> Vec<SharedString> {
        self.rows.keys()
    }

    /// One file, or null when it no longer differs.
    pub fn row(&self, key: String) -> Option<CommitFile> {
        self.rows.row(&key)
    }

    /// Hears how the list changes.
    pub fn on_change(&self, #[args(change)] listener: Callback<ListChange>) -> Stop {
        self.rows.on_change(listener)
    }

    /// Takes a file out of the commit, or back in.
    pub fn toggle(&self, path: String) {
        self.choose(|state| state.selection.toggle(&path));
    }

    /// Takes all files, or none when all are chosen.
    pub fn toggle_all(&self) {
        self.choose(|state| {
            let files = state.files.as_deref().unwrap_or_default();
            state.selection.toggle_all(files);
        });
    }

    /// Takes all files again.
    pub fn clear(&self) {
        self.choose(|state| state.selection.clear());
    }

    /// Reads the files again after that failed.
    pub fn retry(&self) {
        if let Some(folder) = At::of(&self.place).folder {
            folders::retry(&folder);
        }
    }
}

impl CommitFiles {
    fn choose(&self, change: impl FnOnce(&mut State)) {
        if let Some(folder) = At::of(&self.place).folder {
            folders::update(&folder, change);
        }
    }
}

/// The branches of a folder, by what is typed.
#[class]
pub struct Branches {
    picker: Rc<branches::Picker>,
    state: Value<BranchesState>,
    rows: List<Branch>,
}

#[class]
impl Branches {
    /// Lists the branches of a place, to check one out or, with `forWorktree`, to start a new
    /// worktree from one.
    pub fn new(place: GitPlace, for_worktree: bool) -> Branches {
        let picker = branches::Picker::new(place, for_worktree);
        let (state, rows) = branches::views_of(&picker);
        Branches {
            picker,
            state,
            rows,
        }
    }

    /// The state besides the rows.
    pub fn now(&self) -> BranchesState {
        self.state.now()
    }

    /// Hears every later state.
    pub fn on_state(&self, #[args(state)] listener: Callback<BranchesState>) -> Stop {
        self.state.on_change(listener)
    }

    /// The name of every branch listed so far.
    pub fn keys(&self) -> Vec<SharedString> {
        self.rows.keys()
    }

    /// One branch.
    pub fn row(&self, key: String) -> Option<Branch> {
        self.rows.row(&key)
    }

    /// Hears how the list changes.
    pub fn on_change(&self, #[args(change)] listener: Callback<ListChange>) -> Stop {
        self.rows.on_change(listener)
    }

    /// Lists the branches whose name has this in it.
    pub fn search(&self, query: String) {
        self.picker.search(&query);
    }

    /// Reads the next page.
    pub fn more(&self) {
        self.picker.more();
    }

    /// Reads the list again after that failed.
    pub fn retry(&self) {
        self.picker.retry();
    }
}

fn workspace(place: &GitPlace) -> WorkspaceState {
    let at = At::of(place);
    let main = at.main();
    let local = main.as_ref().and_then(|main| {
        folders::with(main, |state| {
            state.status.as_ref().map(|status| status.local.clone())
        })
    });
    let repository = match &local {
        Some(local) => local.repository,
        None => main.is_some(),
    };
    let begun = at.chat.is_some();
    // A chat that has begun stays where it is, so nothing else is asked for it.
    let (tracked, reading) = if begun {
        (Vec::new(), false)
    } else {
        tracked(&at)
    };
    let choices: Vec<_> = repositories::choices(&tracked)
        .into_iter()
        .map(|item| TrackedRepository::of(item, at.project.as_ref()))
        .collect();
    let base = main
        .as_ref()
        .filter(|_| !begun && local.as_ref().is_some_and(|local| local.repository))
        .and_then(queries::base);
    let branch = at
        .folder
        .as_ref()
        .and_then(|folder| folders::with(folder, |state| state.branch().map(str::to_owned)));
    let project = at.project.as_ref();
    let previous = at
        .project_id
        .as_deref()
        .filter(|_| !begun)
        .and_then(|id| world::previous(&at.server, id, at.worktree.as_deref()));
    WorkspaceState {
        ready: local.is_some(),
        offered: !begun && main.is_some() && (repository || !choices.is_empty()),
        repository,
        branch,
        fixed_name: at
            .folder
            .as_ref()
            .filter(|_| begun)
            .map(|_| match &at.worktree {
                Some(path) => folder_name(path).to_owned(),
                None => "Local checkout".to_owned(),
            }),
        fixed_path: at.folder.filter(|_| begun).map(|folder| folder.path),
        previous: previous.map(|(branch, path)| PreviousWorktree { branch, path }),
        worktree_by_default: project.is_some_and(|project| {
            let by_file = || {
                at.project_id
                    .as_deref()
                    .and_then(|id| queries::mode_of_file(&at.server, id))
            };
            project.worktree_by_default
                || (project.asks_file && !begun && by_file() == Some(ThreadEnvMode::Worktree))
        }),
        from_origin_by_default: project.is_none_or(|project| project.from_origin_by_default),
        base,
        repositories: choices,
        reading,
    }
}

/// Where a chat works, and what a new one may choose from.
#[class]
pub struct Workspace(Value<WorkspaceState>);

#[class]
impl Workspace {
    /// Follows the project of a place.
    pub fn new(place: GitPlace) -> Workspace {
        let at = At::of(&place);
        if let (None, Some(id)) = (&at.chat, &at.project_id) {
            queries::read_tracked_again(&at.server, id);
        }
        let folder = place.clone();
        Workspace(views::value(
            move || workspace(&place),
            move || {
                let at = At::of(&folder);
                let mut wants = want(at.main(), Detail::Local);
                let beside = at
                    .folder
                    .filter(|folder| wants.iter().all(|held| held.folder != *folder));
                wants.extend(want(beside, Detail::Local));
                wants
            },
        ))
    }

    /// The state now.
    pub fn now(&self) -> WorkspaceState {
        self.0.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(state)] listener: Callback<WorkspaceState>) -> Stop {
        self.0.on_change(listener)
    }
}

/// What the user did with the further repositories of a chat. It is kept until the app ends.
#[derive(Default)]
struct Chosen {
    pinned: Vec<String>,
    adding: Option<String>,
}

thread_local! {
    static CHOSEN: RefCell<HashMap<GitChat, Chosen>> = RefCell::new(HashMap::new());
}

/// A chat, or the new one of a project.
type GitChat = (ServerKey, String);

fn chat_at(place: &GitPlace) -> GitChat {
    let new = || format!("new/{}", place.project.as_deref().unwrap_or_default());
    let chat = place.thread.clone().unwrap_or_else(new);
    (ServerKey::new(&place.server), chat)
}

fn chosen<T>(chat: &GitChat, change: impl FnOnce(&mut Chosen) -> T) -> T {
    CHOSEN.with(|all| change(all.borrow_mut().entry(chat.clone()).or_default()))
}

/// What is known about the repositories of a chat.
struct Surroundings {
    at: At,
    own: Option<OwnFolder>,
    tracked: Vec<Tracked>,
    reading: bool,
    shown: Vec<repositories::Shown>,
    others: Vec<TrackedRepository>,
    open: bool,
    offered: bool,
}

/// The folder a chat has of its own when its project has several repositories.
fn own_folder(at: &At) -> Option<OwnFolder> {
    let lone = at.thread.is_none() || at.worktree.is_none() || at.beside;
    let folder = at.folder.as_ref().filter(|_| !lone)?;
    queries::own_folder(folder)
}

fn surroundings(place: &GitPlace) -> Surroundings {
    let at = At::of(place);
    let in_place = at.worktree.is_none();
    let own = own_folder(&at);
    let (tracked, reading) = tracked(&at);
    let touched = place
        .thread
        .as_deref()
        .map(|thread| world::touched(&at.server, thread))
        .unwrap_or_default();
    let pinned = chosen(&chat_at(place), |chosen| chosen.pinned.clone());
    let reach = Reach {
        tracked: &tracked,
        touched: &touched,
        pinned: &pinned,
        folder: at.folder.as_ref().map(|folder| folder.path.as_str()),
        own: own.as_ref(),
        in_place,
    };
    let others = reach.others().into_iter();
    let others = others.map(|item| TrackedRepository::of(item, at.project.as_ref()));
    Surroundings {
        shown: reach.shown(),
        others: others.collect(),
        open: reach.open(),
        offered: reach.offered(),
        at,
        own,
        tracked,
        reading,
    }
}

fn chat_repositories(place: &GitPlace) -> RepositoriesState {
    let around = surroundings(place);
    let row = |item: repositories::Shown| {
        let folder = Folder {
            server: around.at.server.clone(),
            path: item.folder.clone(),
        };
        folders::with(&folder, |state| {
            let local = state.status.as_ref().map(|status| &status.local);
            let detail = match (&state.error, local) {
                (Some(error), _) => error.as_str(),
                (None, None) => "",
                (None, Some(local)) if !local.repository => "Not a Git repository",
                (None, Some(local)) => local.branch.as_deref().unwrap_or("Detached HEAD"),
            };
            ChatRepository {
                detail: detail.to_owned(),
                failed: state.error.is_some(),
                insertions: count(local.map_or(0, |local| local.insertions)),
                deletions: count(local.map_or(0, |local| local.deletions)),
                pinned: item.pinned,
                path: item.folder,
                name: item.name,
            }
        })
    };
    let own = around.at.folder.as_ref().is_some_and(|folder| {
        folders::with(folder, |state| {
            let status = state.status.as_ref();
            status.is_none_or(|status| status.local.repository)
        }) && around.own.as_ref().is_none_or(|own| own.project)
    });
    RepositoriesState {
        explains: around.shown.is_empty() && around.open && !own,
        open: around.open,
        shown: around.shown.into_iter().map(row).collect(),
        others: around.others,
        reading: around.reading,
        own_folder: around.own.is_some(),
        adding: chosen(&chat_at(place), |chosen| chosen.adding.clone()),
        offered: around.offered,
    }
}

/// The further repositories of a chat's project.
#[class]
pub struct ChatRepositories {
    place: GitPlace,
    state: Value<RepositoriesState>,
}

#[class]
impl ChatRepositories {
    /// Follows the repositories of a chat, or of the new one of a project.
    pub fn new(place: GitPlace) -> ChatRepositories {
        let (a, b) = (place.clone(), place.clone());
        let wants = move || {
            let around = surroundings(&b);
            let shown = around.shown.into_iter();
            let folder = |item: repositories::Shown| Folder {
                server: around.at.server.clone(),
                path: item.folder,
            };
            let want = |folder| Want {
                folder,
                detail: Detail::Local,
            };
            shown.map(folder).map(want).collect()
        };
        ChatRepositories {
            place,
            state: views::value(move || chat_repositories(&a), wants),
        }
    }

    /// The state now.
    pub fn now(&self) -> RepositoriesState {
        self.state.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(state)] listener: Callback<RepositoriesState>) -> Stop {
        self.state.on_change(listener)
    }

    /// Shows a repository with the chat. A chat with a folder of its own gets a worktree of it.
    pub async fn add(this: Instance<Self>, path: String) -> Result<(), String> {
        let place = this.with(|all| all.place.clone());
        let chat = chat_at(&place);
        let around = surroundings(&place);
        if around.own.is_none() {
            chosen(&chat, |chosen| {
                chosen.pinned.retain(|held| *held != path);
                chosen.pinned.push(path);
            });
            views::changed();
            return Ok(());
        }
        let found = around.tracked.iter().find(|item| item.path == path);
        let name = found
            .map_or(folder_name(&path), |item| &item.name)
            .to_owned();
        chosen(&chat, |chosen| chosen.adding = Some(name));
        views::changed();
        let result = folders::to_the_end(commands::add_repository(around.at, path)).await;
        chosen(&chat, |chosen| chosen.adding = None);
        views::changed();
        result
    }

    /// Takes a repository away that was added by hand.
    pub fn remove(&self, path: String) {
        chosen(&chat_at(&self.place), |chosen| {
            chosen.pinned.retain(|held| *held != path)
        });
        views::changed();
    }
}

/// What Git is told to do. A command goes on when the control that started it is gone.
#[module]
pub struct Git;

#[module]
impl Git {
    /// Makes a repository of the folder.
    pub async fn init(place: GitPlace) -> Result<(), String> {
        folders::to_the_end(commands::init(place)).await
    }

    /// Reviews a push or commit and push before starting either step.
    pub async fn review_push(place: GitPlace, run: GitRun) -> Result<GitPush, String> {
        commands::review_push(place, run).await
    }

    /// Runs an action without a push. False when it was cancelled.
    pub async fn run(place: GitPlace, run: GitRun) -> Result<bool, String> {
        folders::to_the_end(commands::run(place, run)).await
    }

    /// Takes over what is new on the remote.
    pub async fn pull(place: GitPlace) -> Result<(), String> {
        folders::to_the_end(commands::pull(place)).await
    }

    /// The repositories that were added to a new chat stay with it once it is sent.
    pub fn keep_repositories(from: GitPlace, to: GitPlace) {
        let added = CHOSEN.with(|all| all.borrow_mut().remove(&chat_at(&from)));
        if let Some(added) = added {
            CHOSEN.with(|all| all.borrow_mut().insert(chat_at(&to), added));
            views::changed();
        }
    }

    /// Stops the running push.
    pub fn cancel(place: GitPlace) {
        commands::cancel(&place);
    }

    /// Has the folder and its remote looked at again.
    pub fn refresh(place: GitPlace) {
        if let Some(folder) = At::of(&place).folder {
            invented::note("refresh", &serde_json::json!(folder.path));
            folders::refresh(&folder);
        }
    }

    /// Has everything on screen looked at again, when the user comes back to the window.
    pub fn look_again() {
        folders::look_again();
    }

    /// Reads which files changed, for the summary by kind of file.
    pub async fn read_files(place: GitPlace) {
        commands::read_files(place).await;
    }

    /// What to ask before an action, or null.
    pub fn question(place: GitPlace, action: GitActionKind) -> Option<GitQuestion> {
        let folder = At::of(&place).folder?;
        let question = folders::with(&folder, |state| {
            actions::question(state.status.as_ref()?, ActionKind::from(action))
        })?;
        Some(GitQuestion {
            title: question.title.to_owned(),
            text: question.text,
            go: question.go,
            no_branch: question.no_branch,
        })
    }

    /// Checks a branch out, or moves the chat to where it is.
    pub async fn pick_branch(place: GitPlace, name: String) -> Result<PickedBranch, String> {
        folders::to_the_end(commands::pick(place, name)).await
    }

    /// Makes a branch and checks it out.
    pub async fn create_branch(place: GitPlace, name: String) -> Result<PickedBranch, String> {
        folders::to_the_end(commands::create(place, name)).await
    }

    /// Puts the chat's folder back on the branch the chat last ran on.
    pub async fn restore_branch(place: GitPlace) -> Result<(), String> {
        folders::to_the_end(commands::restore(place)).await
    }

    /// The commands a project runs for its worktrees.
    pub async fn layout_commands(
        server: String,
        project: String,
    ) -> Result<Vec<WorktreeCommand>, String> {
        commands::layout_commands(ServerKey::new(server), project).await
    }

    /// Lets a project run these commands.
    pub async fn approve_layout_commands(
        server: String,
        project: String,
        commands: Vec<WorktreeCommand>,
    ) -> Result<(), String> {
        commands::approve(ServerKey::new(server), project, commands).await
    }

    /// The worktree that no chat uses once this one is gone, or null.
    pub async fn left_worktree(server: String, thread: String) -> Option<LeftWorktree> {
        commands::left_worktree(ServerKey::new(server), thread).await
    }

    /// What goes for good with a worktree, a line for each repository.
    pub async fn worktree_losses(server: String, path: String) -> Vec<String> {
        commands::worktree_losses(ServerKey::new(server), path).await
    }

    /// Deletes a worktree with what is in it.
    pub async fn remove_worktree(
        server: String,
        project: String,
        path: String,
    ) -> Result<(), String> {
        let work = commands::remove_worktree(ServerKey::new(server), project, path);
        folders::to_the_end(work).await
    }

    /// Changes the invented repositories. Only for tests and pictures.
    pub fn sample(next: GitSample) {
        invented::change(next);
    }

    /// The commands that went out since the last call, as JSON. Only with invented data.
    pub fn sent() -> String {
        invented::sent()
    }
}
