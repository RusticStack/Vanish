//! What the sidebar shows: rows in order, and what a screen asks for beside them.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use super::pull_requests::Checks;
use crate::{ChatKey, Id, ServerKey};

/// Epoch milliseconds.
pub type Millis = i64;

/// A project as the sidebar groups it: one repository may be a project on several servers.
pub type ProjectKey = Arc<str>;

/// A temporary view across every fold and shelf in the current scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListFilter {
    Waiting,
    Running,
    Failed,
    Unread,
    History,
}

/// Each chat counts once. An unread result may also be a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Activity {
    pub waiting: u32,
    pub running: u32,
    pub failed: u32,
    pub unread: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Pinned,
    Active,
    Working,
    Snoozed,
    Settled,
}

/// The look and what the list is asked to leave out. It changes with the user, not the server.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ListOptions {
    pub now: Millis,
    pub filter: Option<ListFilter>,
    pub phone: bool,
    /// A short viewport or a narrow desktop sidebar.
    pub compact: bool,
    /// The chat on screen. It stays listed where a closed shelf would hide it.
    pub open: Option<ChatKey>,
    /// Only these projects; empty shows all.
    pub scope: BTreeSet<ProjectKey>,
    pub hidden_servers: BTreeSet<ServerKey>,
    pub working_open: bool,
    pub snoozed_open: bool,
    pub settled_open: bool,
    /// How many settled threads an open shelf shows.
    pub settled_shown: usize,
    /// Groups whose fold differs from how their section starts, and lines of a workspace that hide
    /// what is below them, as `collapse_key` names them.
    pub toggled_groups: HashSet<Arc<str>>,
    /// Projects with their workspaces, and the threads in those; none lists cards.
    pub folders: Option<Folders>,
    /// Running threads get their own shelf.
    pub working_shelf: bool,
    pub grouping: ProjectGrouping,
    /// Unsent new chats.
    pub drafts: Vec<Draft>,
    pub open_draft: Option<Arc<str>>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Folders {
    pub order: ProjectOrder,
    /// For `ProjectOrder::Manual`.
    pub manual: Vec<ProjectKey>,
    pub collapsed: HashSet<ProjectKey>,
    /// Workspaces the user opened even when the list is busy.
    pub opened: HashSet<Arc<str>>,
    /// Workspaces that someone put in an order. The others of a project stand above them, the one
    /// with the last message first.
    pub workspaces: Vec<Arc<str>>,
    /// Workspaces and projects that show more than the first few threads.
    pub shown_all: HashSet<Arc<str>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProjectOrder {
    #[default]
    Updated,
    Created,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjectGrouping {
    pub mode: GroupingMode,
    pub overrides: BTreeMap<Arc<str>, GroupingMode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GroupingMode {
    #[default]
    Repository,
    RepositoryPath,
    Separate,
}

/// A new chat with text that is not sent.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub key: Arc<str>,
    pub server: ServerKey,
    pub project: Option<Id>,
    /// Where it will work.
    pub place: DraftPlace,
    /// Its first line.
    pub preview: String,
    pub created_at: Millis,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DraftPlace {
    /// The project's own folder.
    #[default]
    Project,
    /// The folder of a worktree that is there.
    Worktree(String),
    /// A worktree that is made when it is sent.
    New,
}

/// The rows from top to bottom. Rows of a closed shelf, group or folder are left out.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct List {
    pub rows: Vec<Row>,
    pub activity: Activity,
    /// Why there is nothing to show.
    pub empty: Option<Empty>,
    /// When time alone changes the list: a thread wakes, a grace period ends.
    pub changes_at: Option<Millis>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Empty {
    NoProjects,
    NoThreads,
    /// The projects in scope show nothing; `settled` when they have settled threads.
    NoneInScope {
        settled: bool,
    },
    NoneOnServers,
    /// No server has delivered its list yet.
    Loading,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Stays the same while the row stands for the same thing.
    pub key: Arc<str>,
    /// The number of its jump shortcut, from 1.
    pub jump: Option<u8>,
    /// How far in it stands: 1 below its project, 2 below its workspace or as a workspace that
    /// another one started. No row stands further in.
    pub depth: u8,
    /// Its part of the card that shows where the user is.
    pub card: Option<CardPart>,
    pub body: RowBody,
}

/// The rows of the open chat's workspace are drawn as one card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardPart {
    Top,
    Middle,
    Bottom,
    /// The card has no other row.
    Whole,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RowBody {
    Draft(DraftRow),
    /// The line under the drafts.
    Divider,
    /// The heading above the projects.
    Projects,
    Folder(FolderRow),
    Workspace(Arc<WorkspaceRow>),
    /// The line that folds the workspaces a chat started.
    Fold(FoldRow),
    Thread(Arc<ThreadRow>),
    Group(GroupRow),
    Shelf(ShelfRow),
    /// Shows more rows: of a workspace, or of the settled shelf.
    More(MoreRow),
}

#[derive(Debug, Clone, PartialEq)]
pub struct DraftRow {
    pub draft: Arc<str>,
    pub server: ServerKey,
    pub project: Option<ProjectKey>,
    pub project_id: Option<Id>,
    pub preview: String,
    pub open: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Three lines.
    Card,
    /// One line, for the shelves.
    Slim,
    /// One line in a project.
    Folder,
    /// Under a thread group's heading in the list of cards.
    Member,
}

/// What takes the place of the time. `None` shows the time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowStatus {
    None,
    Connecting,
    Reconnecting,
    Offline,
    Preparing,
    Working,
    Goal,
    Waiting,
    Approval,
    Input,
    /// The user has to do something outside the chat.
    Action,
    Limited,
    Failed,
    Woke,
    Done,
}

/// Everything a row draws. Text that streams is not in it, so a running chat leaves it equal.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadRow {
    pub chat: ChatKey,
    pub look: Look,
    pub section: Section,
    pub title: String,
    /// The server is writing a new title.
    pub retitling: bool,
    /// None for a chat without a project.
    pub project: Option<ProjectKey>,
    pub project_title: Option<Arc<str>>,
    pub branch: Option<String>,
    /// A read, successful reply. Says nothing about a live provider process.
    pub finished: bool,
    pub this_machine: bool,
    pub in_worktree: bool,
    /// The account, then those it was handed off from, newest first.
    pub accounts: Vec<Id>,
    pub status: RowStatus,
    /// Since when it works or waits on the clock of this computer, for a running clock.
    pub status_since: Option<Millis>,
    /// Quiet: nothing here needs a look.
    pub recedes: bool,
    /// The last activity, or when it was settled.
    pub time: Option<Millis>,
    /// Its own wake time; none when its group shows one for all, or when no time wakes it.
    pub wakes_at: Option<Millis>,
    /// It sleeps until one of its pull requests changes.
    pub waits_for_pull_request: bool,
    /// The first words of what it asks. Or what woke it: "approved", or "#12: approved" for another
    /// pull request than the one the row names.
    pub note: Option<String>,
    pub pinned: bool,
    pub pull_requests: PullRequests,
    pub subagents: u32,
    pub open: bool,
    pub can_snooze: bool,
    /// The group whose heading it lists under.
    pub group: Option<Arc<str>>,
    pub last_in_group: bool,
    /// The thread above it in the same workspace started it, or it was forked from that one.
    pub started: bool,
}

/// A folder of a project in which threads work: its own, or a worktree.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkspaceRow {
    /// Stays the same, also after a restart.
    pub workspace: Arc<str>,
    pub collapse_key: Arc<str>,
    pub collapsed: bool,
    pub activity: Activity,
    pub project: ProjectKey,
    pub server: ServerKey,
    /// The project on that server.
    pub project_id: Id,
    pub path: String,
    /// The project's own folder.
    pub primary: bool,
    pub name: String,
    /// The branch it is on, as far as its threads know.
    pub branch: Option<String>,
    /// The branch where the name does not say it.
    pub below: Option<String>,
    pub this_machine: bool,
    /// All its threads, also those it hides. Snoozed and settled ones list elsewhere.
    pub threads: Vec<ChatKey>,
    /// Their most urgent status.
    pub status: RowStatus,
    /// The last activity of its threads.
    pub time: Option<Millis>,
    /// The pull requests of its branch.
    pub pull_requests: PullRequests,
    /// The thread that a press opens: the one looked at last, else the newest.
    pub opens: Option<ChatKey>,
    /// The open chat is one of its threads.
    pub open: bool,
    /// One of its threads is pinned, which keeps it at the top of its project.
    pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FoldRow {
    pub server: ServerKey,
    /// What `ListOptions::toggled_groups` calls it.
    pub collapse_key: Arc<str>,
    pub collapsed: bool,
    pub count: u32,
    /// The threads it hides by their status, the most urgent first. Empty while they show.
    pub hidden: Vec<Alike>,
}

/// Threads with the same status.
#[derive(Debug, Clone, PartialEq)]
pub struct Alike {
    pub status: RowStatus,
    pub count: u32,
    /// The accounts of the first few.
    pub accounts: Vec<Id>,
}

/// The pull request a row names, and how many the thread has.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PullRequests {
    pub shown: Option<PullRequest>,
    pub count: u32,
    /// Of all of them: open while one is, a draft when all are.
    pub state: PullRequestState,
    /// Of the one that shows. None while nobody read them, or when the repository has none.
    pub checks: Option<Checks>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PullRequestState {
    #[default]
    Open,
    Draft,
    Merged,
    Closed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PullRequest {
    pub number: u64,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GroupRow {
    pub group: Arc<str>,
    /// What `ListOptions::toggled_groups` calls it.
    pub collapse_key: Arc<str>,
    pub section: Section,
    pub name: String,
    pub icon: Option<crate::contracts::ProjectIconOverride>,
    pub members: Vec<ChatKey>,
    /// The settled shelf shows only some of its threads.
    pub partial: bool,
    pub collapsed: bool,
    /// The open chat is one of its threads.
    pub active: bool,
    /// The most urgent status of its threads, while collapsed.
    pub status: RowStatus,
    /// All its threads wake at this time.
    pub wakes_at: Option<Millis>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FolderRow {
    pub project: ProjectKey,
    pub title: Arc<str>,
    pub pinned: bool,
    /// The place of chats without a project.
    pub scratch: bool,
    /// A new thread can have a worktree of its own there.
    pub git: bool,
    pub collapsed: bool,
    /// Its threads, also those it hides. Snoozed and settled ones list elsewhere.
    pub count: u32,
    /// Their most urgent status, while collapsed.
    pub status: RowStatus,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShelfRow {
    /// `Working`, `Snoozed` or `Settled`.
    pub section: Section,
    pub count: u32,
    pub open: bool,
    /// The first shelf of the list: it is pushed to the bottom of a short list.
    pub first: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MoreRow {
    /// What `Folders::shown_all` calls the workspace or project. None for the settled shelf.
    pub place: Option<Arc<str>>,
    pub count: u32,
    pub total: u32,
    pub worktrees: bool,
    pub hidden: Activity,
    /// All of them show: the row folds them again.
    pub less: bool,
}
