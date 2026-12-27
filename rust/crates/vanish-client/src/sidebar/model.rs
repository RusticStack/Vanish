//! What the sidebar shows: rows in order, and what a screen asks for beside them.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use super::pull_requests::Checks;
use crate::{ChatKey, Id, ServerKey};

/// Epoch milliseconds.
pub type Millis = i64;

/// A project as the sidebar groups it: one repository may be a project on several servers.
pub type ProjectKey = Arc<str>;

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
    /// Groups whose fold differs from how their section starts, as `collapse_key` names them.
    pub toggled_groups: HashSet<Arc<str>>,
    /// Threads under their project's heading; none lists cards.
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
    /// Folders that show more than the first few threads.
    pub shown_all: HashSet<ProjectKey>,
    pub two_lines: bool,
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
    /// Its first line.
    pub preview: String,
    pub created_at: Millis,
}

/// The rows from top to bottom. Rows of a closed shelf, group or folder are left out.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct List {
    pub rows: Vec<Row>,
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
    pub body: RowBody,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RowBody {
    Draft(DraftRow),
    /// The line under the drafts.
    Divider,
    Thread(Arc<ThreadRow>),
    Group(GroupRow),
    Folder(FolderRow),
    Shelf(ShelfRow),
    /// Shows more rows: of a folder, or of the settled shelf.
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
    /// One line under a project's heading.
    Folder,
    /// Two lines under a project's heading.
    FolderTwoLines,
    /// Under a thread group's heading.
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
    /// `Look::Member` only.
    pub group: Option<Arc<str>>,
    pub last_in_group: bool,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    Attention,
    Failed,
    Working,
    Unread,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FolderRow {
    pub project: ProjectKey,
    pub title: Arc<str>,
    pub pinned: bool,
    pub collapsed: bool,
    pub hidden: u32,
    /// For the threads it hides.
    pub dot: Option<Dot>,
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
    /// None for the settled shelf.
    pub project: Option<ProjectKey>,
    pub count: u32,
    /// The folder shows all of them: the row folds it again.
    pub less: bool,
}
