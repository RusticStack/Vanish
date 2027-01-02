//! The sidebar as TSX sees it. Small copies of what `vanish_client::sidebar` decided.

use nsh_core::prelude::*;
use vanish_client::contracts::{ProjectIconOverride, json};
use vanish_client::sidebar::{self as side, drop, search, snooze};
use vanish_client::{ChatKey, ServerKey};

use crate::pictures::{self, Place};
use crate::threads::{Checks, Provider, PullRequestStatus};

#[allow(clippy::cast_precision_loss)]
pub fn millis(at: i64) -> f64 {
    at as f64
}

#[allow(clippy::cast_possible_truncation)]
pub fn whole(at: f64) -> i64 {
    at as i64
}

pub fn driver(name: &str) -> Option<Provider> {
    match name {
        "claudeAgent" => Some(Provider::Claude),
        "codex" => Some(Provider::Codex),
        "antigravity" => Some(Provider::Antigravity),
        "devin" => Some(Provider::Devin),
        "grok" => Some(Provider::Grok),
        _ => None,
    }
}

/// A thread by the server it is on and its id there.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarChat {
    /// The server it is on.
    pub server: String,
    /// Its id on that server.
    pub thread: String,
}

impl From<&ChatKey> for SidebarChat {
    fn from(chat: &ChatKey) -> Self {
        Self {
            server: chat.server.to_string(),
            thread: chat.thread.to_string(),
        }
    }
}

impl From<&SidebarChat> for ChatKey {
    fn from(chat: &SidebarChat) -> Self {
        Self::new(ServerKey::new(chat.server.as_str()), chat.thread.as_str())
    }
}

/// A shortcut opens just one of these, without asking for the row to draw.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarDestination {
    pub chat: Option<SidebarChat>,
    pub draft: Option<SharedString>,
}

impl SidebarDestination {
    pub fn from_row(row: &side::Row) -> Option<Self> {
        match &row.body {
            side::RowBody::Thread(thread) => Some(Self {
                chat: Some((&thread.chat).into()),
                draft: None,
            }),
            side::RowBody::Draft(draft) => Some(Self {
                chat: None,
                draft: Some(draft.draft.clone().into()),
            }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarDirection {
    Home,
    End,
    Up,
    Down,
    Parent,
}

/// A part of the list.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarSection {
    Pinned,
    Active,
    Working,
    Snoozed,
    Settled,
}

impl From<side::Section> for SidebarSection {
    fn from(section: side::Section) -> Self {
        match section {
            side::Section::Pinned => Self::Pinned,
            side::Section::Active => Self::Active,
            side::Section::Working => Self::Working,
            side::Section::Snoozed => Self::Snoozed,
            side::Section::Settled => Self::Settled,
        }
    }
}

/// Three lines, one line in a shelf, one line in a project, or under a thread group.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarLook {
    Card,
    Slim,
    Folder,
    Member,
}

impl From<side::Look> for SidebarLook {
    fn from(look: side::Look) -> Self {
        match look {
            side::Look::Card => Self::Card,
            side::Look::Slim => Self::Slim,
            side::Look::Folder => Self::Folder,
            side::Look::Member => Self::Member,
        }
    }
}

/// What takes the place of the time; `none` shows the time.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarStatus {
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
    Action,
    Limited,
    Failed,
    Woke,
    Done,
}

impl From<side::RowStatus> for SidebarStatus {
    fn from(status: side::RowStatus) -> Self {
        use side::RowStatus as From;
        match status {
            From::None => Self::None,
            From::Connecting => Self::Connecting,
            From::Reconnecting => Self::Reconnecting,
            From::Offline => Self::Offline,
            From::Preparing => Self::Preparing,
            From::Working => Self::Working,
            From::Goal => Self::Goal,
            From::Waiting => Self::Waiting,
            From::Approval => Self::Approval,
            From::Input => Self::Input,
            From::Action => Self::Action,
            From::Limited => Self::Limited,
            From::Failed => Self::Failed,
            From::Woke => Self::Woke,
            From::Done => Self::Done,
        }
    }
}

fn standing(state: side::PullRequestState) -> PullRequestStatus {
    match state {
        side::PullRequestState::Open => PullRequestStatus::Open,
        side::PullRequestState::Draft => PullRequestStatus::Draft,
        side::PullRequestState::Merged => PullRequestStatus::Merged,
        side::PullRequestState::Closed => PullRequestStatus::Closed,
    }
}

/// A pull request of a thread.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarPullRequest {
    /// Its number on GitHub.
    pub number: f64,
    /// Its address on GitHub.
    pub url: String,
    /// Null until GitHub answered.
    pub state: Option<PullRequestStatus>,
    /// Null while nobody read them, or when the repository has none.
    pub checks: Option<Checks>,
}

/// A thread's row.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarThread {
    /// A read reply ended successfully.
    pub finished: bool,
    /// Disambiguates chats in different worktrees.
    pub branch: Option<String>,
    /// The server it is on.
    pub server: String,
    /// Its id on that server.
    pub thread: String,
    /// How much of it the row shows.
    pub look: SidebarLook,
    /// The part of the list it is in.
    pub section: SidebarSection,
    /// Its name.
    pub title: String,
    /// The server is writing a new title.
    pub retitling: bool,
    /// Key of its project; null for a chat without one.
    pub project: Option<SharedString>,
    /// The project's name.
    pub project_title: Option<SharedString>,
    /// The server's name.
    pub server_label: SharedString,
    /// The server is this computer.
    pub this_machine: bool,
    /// It works in a folder of its own.
    pub in_worktree: bool,
    /// The agent it runs, then those it was handed off from, newest first.
    pub providers: Vec<Provider>,
    /// What takes the place of the time.
    pub status: SidebarStatus,
    /// Epoch milliseconds since when it works or waits.
    pub status_since: Option<f64>,
    /// Nothing here needs a look.
    pub recedes: bool,
    /// The last activity, or when it was settled.
    pub time: Option<f64>,
    /// When it wakes.
    pub wakes_at: Option<f64>,
    /// It sleeps until one of its pull requests changes.
    pub waits_for_pull_request: bool,
    /// The first words of what it asks, or what woke it.
    pub note: Option<String>,
    /// Kept at the top.
    pub pinned: bool,
    /// The pull request the row names.
    pub pull_request: Option<SidebarPullRequest>,
    /// How many pull requests it has.
    pub pull_requests: u32,
    /// How many subagents it runs.
    pub subagents: u32,
    /// It is the chat on screen.
    pub open: bool,
    /// It can be snoozed now.
    pub can_snooze: bool,
    /// The thread group it is listed under.
    pub group: Option<SharedString>,
    /// The last of its group.
    pub last_in_group: bool,
    /// The thread above it started it, or it was forked from that one.
    pub started: bool,
}

/// A folder of a project in which threads work: its own, or a worktree.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarWorkspace {
    /// Its own arrow controls the chat preview.
    pub collapse_key: SharedString,
    pub collapsed: bool,
    pub activity: SidebarActivity,
    /// Stays the same, also after a restart.
    pub workspace: SharedString,
    /// The project's key.
    pub project: SharedString,
    /// The server it is on.
    pub server: String,
    /// The project's id on that server.
    pub project_id: String,
    /// The folder.
    pub path: String,
    /// It is the project's own folder.
    pub primary: bool,
    /// What it is called.
    pub name: String,
    /// The branch it is on.
    pub branch: Option<String>,
    /// The branch where the name does not say it.
    pub below: Option<String>,
    /// The server's name.
    pub server_label: SharedString,
    /// The server is this computer.
    pub this_machine: bool,
    /// All its threads, also those it hides.
    pub threads: Vec<SidebarChat>,
    /// Their most urgent status.
    pub status: SidebarStatus,
    /// Their last activity.
    pub time: Option<f64>,
    /// The pull request of its branch.
    pub pull_request: Option<SidebarPullRequest>,
    /// How many pull requests its branch has.
    pub pull_requests: u32,
    /// The thread that a press opens; null when it has none.
    pub opens: Option<SidebarChat>,
    /// The open chat is one of its threads.
    pub open: bool,
    /// One of its threads is pinned, which keeps it at the top of its project.
    pub pinned: bool,
}

/// The line that folds the workspaces its chats started.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarFold {
    /// What the options call its fold.
    pub collapse_key: SharedString,
    /// They are folded away.
    pub collapsed: bool,
    /// How many there are.
    pub count: u32,
    /// The threads it hides by their status, the most urgent first.
    pub hidden: Vec<SidebarAlike>,
}

/// Threads with the same status.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarAlike {
    /// What they say.
    pub status: SidebarStatus,
    /// How many there are.
    pub count: u32,
    /// The agents of the first few.
    pub providers: Vec<Provider>,
}

/// The icon someone chose.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarMark {
    /// What `value` is.
    pub kind: SidebarMarkKind,
    /// A lucide name, an emoji or letters.
    pub value: String,
    /// The name of its color.
    pub color: Option<String>,
}

impl SidebarMark {
    /// As the servers keep it. They would refuse what is not an icon, so that is said here.
    pub fn chosen(&self) -> Result<ProjectIconOverride, String> {
        let (value, color) = (self.value.trim(), self.color.as_deref().unwrap_or("gray"));
        let icon = match self.kind {
            SidebarMarkKind::Lucide => {
                serde_json::json!({ "kind": "lucide", "name": value, "color": color })
            }
            SidebarMarkKind::Emoji => serde_json::json!({ "kind": "emoji", "emoji": value }),
            SidebarMarkKind::Monogram => {
                serde_json::json!({ "kind": "monogram", "text": value, "color": color })
            }
        };
        json::from_str(&icon.to_string())
            .map_err(|_: serde_json::Error| "That is not an icon.".to_owned())
    }
}

/// What an icon is drawn from.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarMarkKind {
    Lucide,
    Emoji,
    Monogram,
}

fn mark(icon: Option<&ProjectIconOverride>) -> Option<SidebarMark> {
    let made = |kind, value: &str, color| {
        Some(SidebarMark {
            kind,
            value: value.to_owned(),
            color,
        })
    };
    match icon? {
        ProjectIconOverride::Lucide(icon) => made(
            SidebarMarkKind::Lucide,
            &icon.name,
            Some(icon.color.as_str().to_owned()),
        ),
        ProjectIconOverride::Emoji(icon) => made(SidebarMarkKind::Emoji, &icon.emoji, None),
        ProjectIconOverride::Monogram(icon) => made(
            SidebarMarkKind::Monogram,
            &icon.text,
            Some(icon.color.as_str().to_owned()),
        ),
    }
}

/// The heading of a thread group.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarGroup {
    /// The group's id.
    pub group: SharedString,
    /// What the options call its fold.
    pub collapse_key: SharedString,
    /// The part of the list it is in.
    pub section: SidebarSection,
    /// Its name.
    pub name: String,
    /// The icon someone chose.
    pub icon: Option<SidebarMark>,
    /// Its threads in this part of the list.
    pub members: Vec<SidebarChat>,
    /// The settled shelf shows only some of its threads.
    pub partial: bool,
    /// Its threads are folded away.
    pub collapsed: bool,
    /// The open chat is one of its threads.
    pub active: bool,
    /// The most urgent status of its threads, while collapsed.
    pub status: SidebarStatus,
    /// All its threads wake at this time.
    pub wakes_at: Option<f64>,
}

/// The heading of a project.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarFolder {
    /// The project's key.
    pub project: SharedString,
    /// Its name.
    pub title: SharedString,
    /// Kept at the top.
    pub pinned: bool,
    /// The place of threads without a project.
    pub scratch: bool,
    /// A new thread can have a worktree of its own there.
    pub git: bool,
    /// Its threads are folded away.
    pub collapsed: bool,
    /// How many threads it has, also those it hides.
    pub count: u32,
    /// Their most urgent status, while collapsed.
    pub status: SidebarStatus,
}

/// The parts of the list that fold.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarShelfKind {
    Working,
    Snoozed,
    Settled,
}

/// The heading of the working, snoozed or settled threads.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarShelf {
    /// Which of them.
    pub section: SidebarShelfKind,
    /// How many threads it holds.
    pub count: u32,
    /// They are listed.
    pub open: bool,
    /// The first shelf of the list: it is pushed to the bottom of a short list.
    pub first: bool,
}

/// Shows more rows.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarMore {
    /// Whether this expands worktrees or chats.
    pub worktrees: bool,
    pub total: u32,
    pub hidden: SidebarActivity,
    /// The key of the workspace or the project; null for the settled shelf.
    pub place: Option<SharedString>,
    /// How many are hidden.
    pub count: u32,
    /// All are shown: the row folds them again.
    pub less: bool,
}

/// A new chat with text that is not sent.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarDraft {
    /// Its key among the drafts.
    pub draft: SharedString,
    /// The server it would start on.
    pub server: String,
    /// The project's id on that server.
    pub project_id: Option<String>,
    /// The project's key.
    pub project: Option<SharedString>,
    /// Its first line.
    pub preview: String,
    /// It is on screen.
    pub open: bool,
}

/// What a row is.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarRowKind {
    Projects,
    Folder,
    Workspace,
    Fold,
    Thread,
    Group,
    Shelf,
    More,
    Draft,
    Divider,
}

/// The part of a row in the card that shows where the user is.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarCardPart {
    Top,
    Middle,
    Bottom,
    /// The card has no other row.
    Whole,
}

impl From<side::CardPart> for SidebarCardPart {
    fn from(part: side::CardPart) -> Self {
        match part {
            side::CardPart::Top => Self::Top,
            side::CardPart::Middle => Self::Middle,
            side::CardPart::Bottom => Self::Bottom,
            side::CardPart::Whole => Self::Whole,
        }
    }
}

/// One line of the list. Exactly the part that `kind` names is there.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarRow {
    /// Which part is there.
    pub kind: SidebarRowKind,
    /// The number of its jump shortcut.
    pub jump: Option<u32>,
    /// How far in it stands: below its project 1, below its workspace 2.
    pub depth: u32,
    /// Its part in the card around the open chat's workspace.
    pub card: Option<SidebarCardPart>,
    /// A folder in which threads of a project work.
    pub workspace: Option<SidebarWorkspace>,
    /// The line that folds what is below a workspace.
    pub fold: Option<SidebarFold>,
    /// A thread.
    pub thread: Option<SidebarThread>,
    /// The heading of a thread group.
    pub group: Option<SidebarGroup>,
    /// The heading of a project.
    pub folder: Option<SidebarFolder>,
    /// The heading of a shelf.
    pub shelf: Option<SidebarShelf>,
    /// Shows more rows.
    pub more: Option<SidebarMore>,
    /// An unsent new chat.
    pub draft: Option<SidebarDraft>,
}

fn thread(row: &side::ThreadRow, label: SharedString, providers: Vec<Provider>) -> SidebarThread {
    SidebarThread {
        finished: row.finished,
        branch: row.branch.clone(),
        server: row.chat.server.to_string(),
        thread: row.chat.thread.to_string(),
        look: row.look.into(),
        section: row.section.into(),
        title: row.title.clone(),
        retitling: row.retitling,
        project: row.project.clone().map(Into::into),
        project_title: row.project_title.clone().map(Into::into),
        server_label: label,
        this_machine: row.this_machine,
        in_worktree: row.in_worktree,
        providers,
        status: row.status.into(),
        status_since: row.status_since.map(millis),
        recedes: row.recedes,
        time: row.time.map(millis),
        wakes_at: row.wakes_at.map(millis),
        waits_for_pull_request: row.waits_for_pull_request,
        note: row.note.clone(),
        pinned: row.pinned,
        pull_request: named(&row.pull_requests),
        pull_requests: row.pull_requests.count,
        subagents: row.subagents,
        open: row.open,
        can_snooze: row.can_snooze,
        group: row.group.clone().map(Into::into),
        last_in_group: row.last_in_group,
        started: row.started,
    }
}

fn workspace(row: &side::WorkspaceRow, label: SharedString) -> SidebarWorkspace {
    SidebarWorkspace {
        collapse_key: row.collapse_key.clone().into(),
        collapsed: row.collapsed,
        activity: row.activity.into(),
        workspace: row.workspace.clone().into(),
        project: row.project.clone().into(),
        server: row.server.to_string(),
        project_id: row.project_id.to_string(),
        path: row.path.clone(),
        primary: row.primary,
        name: row.name.clone(),
        branch: row.branch.clone(),
        below: row.below.clone(),
        server_label: label,
        this_machine: row.this_machine,
        threads: row.threads.iter().map(SidebarChat::from).collect(),
        status: row.status.into(),
        time: row.time.map(millis),
        pull_request: named(&row.pull_requests),
        pull_requests: row.pull_requests.count,
        opens: row.opens.as_ref().map(SidebarChat::from),
        open: row.open,
        pinned: row.pinned,
    }
}

/// The pull request a row names.
fn named(pull_requests: &side::PullRequests) -> Option<SidebarPullRequest> {
    let shown = pull_requests.shown.as_ref()?;
    Some(SidebarPullRequest {
        number: number(shown.number),
        url: shown.url.clone(),
        state: Some(standing(pull_requests.state)),
        checks: pull_requests.checks.map(Into::into),
    })
}

#[allow(clippy::cast_precision_loss)]
fn number(number: u64) -> f64 {
    number as f64
}

impl SidebarRow {
    /// `label` is for a workspace and a thread, `providers` for a thread, `hidden` for the threads
    /// that a line folds.
    pub fn new(
        row: &side::Row,
        label: SharedString,
        providers: Vec<Provider>,
        hidden: impl IntoIterator<Item = Vec<Provider>>,
    ) -> Self {
        let mut made = Self {
            kind: SidebarRowKind::Divider,
            jump: row.jump.map(u32::from),
            depth: row.depth.into(),
            card: row.card.map(Into::into),
            workspace: None,
            fold: None,
            thread: None,
            group: None,
            folder: None,
            shelf: None,
            more: None,
            draft: None,
        };
        match &row.body {
            side::RowBody::Divider => {}
            side::RowBody::Projects => made.kind = SidebarRowKind::Projects,
            side::RowBody::Workspace(row) => {
                made.kind = SidebarRowKind::Workspace;
                made.workspace = Some(workspace(row, label));
            }
            side::RowBody::Fold(row) => {
                made.kind = SidebarRowKind::Fold;
                made.fold = Some(SidebarFold {
                    collapse_key: row.collapse_key.clone().into(),
                    collapsed: row.collapsed,
                    count: row.count,
                    hidden: (row.hidden.iter().zip(hidden))
                        .map(|(alike, providers)| SidebarAlike {
                            status: alike.status.into(),
                            count: alike.count,
                            providers,
                        })
                        .collect(),
                });
            }
            side::RowBody::Thread(row) => {
                made.kind = SidebarRowKind::Thread;
                made.thread = Some(thread(row, label, providers));
            }
            side::RowBody::Group(row) => {
                made.kind = SidebarRowKind::Group;
                made.group = Some(SidebarGroup {
                    group: row.group.clone().into(),
                    collapse_key: row.collapse_key.clone().into(),
                    section: row.section.into(),
                    name: row.name.clone(),
                    icon: mark(row.icon.as_ref()),
                    members: row.members.iter().map(SidebarChat::from).collect(),
                    partial: row.partial,
                    collapsed: row.collapsed,
                    active: row.active,
                    status: row.status.into(),
                    wakes_at: row.wakes_at.map(millis),
                });
            }
            side::RowBody::Folder(row) => {
                made.kind = SidebarRowKind::Folder;
                made.folder = Some(SidebarFolder {
                    project: row.project.clone().into(),
                    title: row.title.clone().into(),
                    pinned: row.pinned,
                    scratch: row.scratch,
                    git: row.git,
                    collapsed: row.collapsed,
                    count: row.count,
                    status: row.status.into(),
                });
            }
            side::RowBody::Shelf(row) => {
                made.kind = SidebarRowKind::Shelf;
                made.shelf = Some(SidebarShelf {
                    section: match row.section {
                        side::Section::Working => SidebarShelfKind::Working,
                        side::Section::Snoozed => SidebarShelfKind::Snoozed,
                        _ => SidebarShelfKind::Settled,
                    },
                    count: row.count,
                    open: row.open,
                    first: row.first,
                });
            }
            side::RowBody::More(row) => {
                made.kind = SidebarRowKind::More;
                made.more = Some(SidebarMore {
                    worktrees: row.worktrees,
                    total: row.total,
                    hidden: row.hidden.into(),
                    place: row.place.clone().map(Into::into),
                    count: row.count,
                    less: row.less,
                });
            }
            side::RowBody::Draft(row) => {
                made.kind = SidebarRowKind::Draft;
                made.draft = Some(SidebarDraft {
                    draft: row.draft.clone().into(),
                    server: row.server.to_string(),
                    project_id: row.project_id.as_ref().map(ToString::to_string),
                    project: row.project.clone().map(Into::into),
                    preview: row.preview.clone(),
                    open: row.open,
                });
            }
        }
        made
    }
}

/// Why there is nothing to show.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarEmpty {
    Loading,
    NoProjects,
    NoThreads,
    NoneInScope,
    NoneActiveInScope,
    NoneOnServers,
}

/// Distinct chats in scope, before folding the list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, JsObject)]
pub struct SidebarActivity {
    pub waiting: u32,
    pub running: u32,
    pub failed: u32,
    pub unread: u32,
    pub total: u32,
}

impl From<side::Activity> for SidebarActivity {
    fn from(a: side::Activity) -> Self {
        Self {
            waiting: a.waiting,
            running: a.running,
            failed: a.failed,
            unread: a.unread,
            total: a.total,
        }
    }
}

/// The list as a whole.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarSummary {
    pub activity: SidebarActivity,
    /// Null while there are rows.
    pub empty: Option<SidebarEmpty>,
    /// When time alone changes the list: call `tick` then.
    pub changes_at: Option<f64>,
}

impl Default for SidebarSummary {
    fn default() -> Self {
        Self {
            empty: Some(SidebarEmpty::Loading),
            activity: SidebarActivity::default(),
            changes_at: None,
        }
    }
}

impl From<&side::List> for SidebarSummary {
    fn from(list: &side::List) -> Self {
        Self {
            activity: list.activity.into(),
            empty: list.empty.as_ref().map(|empty| match empty {
                side::Empty::Loading => SidebarEmpty::Loading,
                side::Empty::NoProjects => SidebarEmpty::NoProjects,
                side::Empty::NoThreads => SidebarEmpty::NoThreads,
                side::Empty::NoneInScope { settled: false } => SidebarEmpty::NoneInScope,
                side::Empty::NoneInScope { settled: true } => SidebarEmpty::NoneActiveInScope,
                side::Empty::NoneOnServers => SidebarEmpty::NoneOnServers,
            }),
            changes_at: list.changes_at.map(millis),
        }
    }
}

/// One checkout of a project.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarMember {
    /// The server it is on.
    pub server: String,
    /// The project's id on that server.
    pub id: String,
    /// The folder on that server.
    pub path: String,
}

/// A project as the sidebar groups it: one repository can be on several servers.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarProject {
    /// A path or machine distinguishing same-named projects.
    pub hint: Option<String>,
    pub chat_count: Option<u32>,
    /// Stays the same while it is the same project.
    pub key: SharedString,
    /// The name people see.
    pub title: SharedString,
    /// Its checkouts. A new chat starts in the first.
    pub members: Vec<SidebarMember>,
    /// Kept at the top.
    pub pinned: bool,
    /// The icon someone chose.
    pub icon: Option<SidebarMark>,
    /// The address of the picture it brings along, unless it has an icon.
    pub picture: Option<String>,
    /// Whether it brings one along is not known yet: `lookForPicture` finds out.
    pub picture_open: bool,
}

/// Where a picture of the project may be.
pub fn places(entry: &side::ProjectEntry) -> Vec<Place> {
    if entry.icon.is_some() {
        return Vec::new();
    }
    let chosen = |member: &side::ProjectMember| {
        let favicon = entry.favicon.as_ref()?;
        (favicon.server == member.server && favicon.project == member.project)
            .then(|| favicon.path.clone())
    };
    let members = entry.members.iter().filter(|member| !member.archived);
    members
        .map(|member| Place {
            server: member.server.clone(),
            folder: member.path.clone(),
            chosen: chosen(member),
        })
        .collect()
}

impl SidebarProject {
    pub fn new(entry: &side::ProjectEntry, places: &[Place]) -> Self {
        let picture = pictures::known(places);
        Self {
            key: entry.key.clone().into(),
            hint: entry.hint.clone(),
            chat_count: entry.chat_count,
            title: entry.title.clone().into(),
            members: entry
                .members
                .iter()
                .filter(|member| !member.archived)
                .map(|member| SidebarMember {
                    server: member.server.to_string(),
                    id: member.project.to_string(),
                    path: member.path.clone(),
                })
                .collect(),
            pinned: entry.pinned,
            icon: mark(entry.icon.as_ref()),
            picture: picture.url,
            picture_open: picture.open,
        }
    }
}

/// The order of projects.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarProjectOrder {
    Updated,
    Created,
    Manual,
}

/// Which checkouts are one project.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarGrouping {
    Repository,
    RepositoryPath,
    Separate,
}

impl From<SidebarGrouping> for side::GroupingMode {
    fn from(grouping: SidebarGrouping) -> Self {
        match grouping {
            SidebarGrouping::Repository => Self::Repository,
            SidebarGrouping::RepositoryPath => Self::RepositoryPath,
            SidebarGrouping::Separate => Self::Separate,
        }
    }
}

/// What holds for one checkout in place of the choice for all.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarGroupingRule {
    /// The checkout, as `ProjectDetails.group` names it.
    pub checkout: String,
    /// Which others it is one project with.
    pub grouping: SidebarGrouping,
}

/// Which checkouts are one project, by the choice for all and the rules for single ones.
pub fn project_grouping(
    all: SidebarGrouping,
    rules: &[SidebarGroupingRule],
) -> side::ProjectGrouping {
    side::ProjectGrouping {
        mode: all.into(),
        overrides: rules
            .iter()
            .map(|rule| (rule.checkout.as_str().into(), rule.grouping.into()))
            .collect(),
    }
}

/// An unsent new chat as the app keeps it.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarUnsent {
    /// Its key among the drafts.
    pub key: String,
    /// The server it would start on.
    pub server: String,
    /// The project's id on that server.
    pub project_id: Option<String>,
    /// The worktree it will work in, when that is there already.
    pub worktree: Option<String>,
    /// It gets a worktree of its own when it is sent.
    pub new_worktree: bool,
    /// Its first line.
    pub preview: String,
    /// Epoch milliseconds.
    pub created_at: f64,
}

/// A temporary view across every folder.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarFilter {
    Waiting,
    Running,
    Failed,
    Unread,
    History,
}

/// The choices the list follows. They are this device's, not the server's.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarOptions {
    pub phone: bool,
    pub compact: bool,
    pub filter: Option<SidebarFilter>,
    pub opened_workspaces: Vec<String>,
    /// The chat on screen.
    pub open: Option<SidebarChat>,
    /// The unsent new chat on screen.
    pub open_draft: Option<String>,
    /// Only these projects; empty shows all.
    pub scope: Vec<String>,
    /// Servers whose threads are left out.
    pub hidden_servers: Vec<String>,
    /// The working shelf lists its threads.
    pub working_open: bool,
    /// The snoozed shelf lists its threads.
    pub snoozed_open: bool,
    /// The settled shelf lists its threads.
    pub settled_open: bool,
    /// How many settled threads an open shelf shows.
    pub settled_shown: u32,
    /// Groups whose fold differs from how their section starts, and the folded lines of
    /// workspaces.
    pub toggled_groups: Vec<String>,
    /// Projects with their workspaces and threads instead of cards.
    pub by_project: bool,
    /// The order of the projects.
    pub project_order: SidebarProjectOrder,
    /// The order someone made.
    pub manual_order: Vec<String>,
    /// Projects whose threads are folded away.
    pub collapsed_projects: Vec<String>,
    /// Workspaces in the order someone made.
    pub workspace_order: Vec<String>,
    /// Workspaces, and projects without any, that show all their threads.
    pub expanded: Vec<String>,
    /// Running threads get their own shelf.
    pub working_shelf: bool,
    /// Which checkouts are one project.
    pub grouping: SidebarGrouping,
    /// The checkouts it does not hold for.
    pub grouping_rules: Vec<SidebarGroupingRule>,
    /// Unsent new chats.
    pub drafts: Vec<SidebarUnsent>,
}

impl SidebarOptions {
    /// These choices as the list reads them.
    pub fn list(&self, now: i64) -> side::ListOptions {
        let keys = |list: &[String]| list.iter().map(|key| key.as_str().into()).collect();
        side::ListOptions {
            now,
            phone: self.phone,
            compact: self.compact,
            filter: self.filter.map(|filter| match filter {
                SidebarFilter::Waiting => side::ListFilter::Waiting,
                SidebarFilter::Running => side::ListFilter::Running,
                SidebarFilter::Failed => side::ListFilter::Failed,
                SidebarFilter::Unread => side::ListFilter::Unread,
                SidebarFilter::History => side::ListFilter::History,
            }),
            open: self.open.as_ref().map(ChatKey::from),
            scope: self.scope.iter().map(|key| key.as_str().into()).collect(),
            hidden_servers: self
                .hidden_servers
                .iter()
                .map(|key| ServerKey::new(key.as_str()))
                .collect(),
            working_open: self.working_open,
            snoozed_open: self.snoozed_open,
            settled_open: self.settled_open,
            settled_shown: self.settled_shown as usize,
            toggled_groups: keys(&self.toggled_groups),
            folders: self.by_project.then(|| side::Folders {
                order: self.order(),
                manual: self.manual(),
                collapsed: keys(&self.collapsed_projects),
                opened: keys(&self.opened_workspaces),
                workspaces: (self.workspace_order.iter())
                    .map(|key| key.as_str().into())
                    .collect(),
                shown_all: keys(&self.expanded),
            }),
            working_shelf: self.working_shelf,
            grouping: project_grouping(self.grouping, &self.grouping_rules),
            drafts: self
                .drafts
                .iter()
                .map(|draft| side::Draft {
                    key: draft.key.as_str().into(),
                    server: ServerKey::new(draft.server.as_str()),
                    project: draft.project_id.as_deref().map(Into::into),
                    place: match &draft.worktree {
                        _ if draft.new_worktree => side::DraftPlace::New,
                        Some(worktree) => side::DraftPlace::Worktree(worktree.clone()),
                        None => side::DraftPlace::Project,
                    },
                    preview: draft.preview.clone(),
                    created_at: whole(draft.created_at),
                })
                .collect(),
            open_draft: self.open_draft.as_deref().map(Into::into),
        }
    }

    pub fn order(&self) -> side::ProjectOrder {
        match self.project_order {
            SidebarProjectOrder::Updated => side::ProjectOrder::Updated,
            SidebarProjectOrder::Created => side::ProjectOrder::Created,
            SidebarProjectOrder::Manual => side::ProjectOrder::Manual,
        }
    }

    pub fn manual(&self) -> Vec<side::ProjectKey> {
        self.manual_order
            .iter()
            .map(|key| key.as_str().into())
            .collect()
    }
}

impl Default for SidebarOptions {
    fn default() -> Self {
        Self {
            phone: false,
            compact: false,
            filter: None,
            opened_workspaces: Vec::new(),
            open: None,
            open_draft: None,
            scope: Vec::new(),
            hidden_servers: Vec::new(),
            working_open: false,
            snoozed_open: false,
            settled_open: false,
            settled_shown: 10,
            toggled_groups: Vec::new(),
            by_project: false,
            project_order: SidebarProjectOrder::Updated,
            manual_order: Vec::new(),
            collapsed_projects: Vec::new(),
            workspace_order: Vec::new(),
            expanded: Vec::new(),
            working_shelf: false,
            grouping: SidebarGrouping::Repository,
            grouping_rules: Vec::new(),
            drafts: Vec::new(),
        }
    }
}

/// One choice of the snooze menu.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarSnooze {
    /// Its words.
    pub label: String,
    /// When that is, such as "Tue 9:00 AM".
    pub when: String,
    /// Epoch milliseconds.
    pub until: f64,
}

impl From<snooze::Preset> for SidebarSnooze {
    fn from(preset: snooze::Preset) -> Self {
        Self {
            label: preset.label,
            when: preset.when,
            until: millis(preset.until),
        }
    }
}

/// A thread group a menu offers.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarGroupChoice {
    /// The group's id.
    pub id: String,
    /// Its name.
    pub name: String,
}

/// What a menu over one or several threads has to know. The counts say how many of them each
/// action is for.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarMenu {
    /// How many threads there are.
    pub count: u32,
    /// Kept at the top.
    pub pinned: u32,
    /// Finished and put away.
    pub settled: u32,
    /// Asleep.
    pub snoozed: u32,
    /// A run holds these: they can be neither archived nor moved.
    pub running: u32,
    /// All of them can be snoozed now.
    pub can_snooze: bool,
    /// Snoozed until then, each sleeps until one of its pull requests changes. Null when one of
    /// them has none that can.
    pub until_pull_request: Option<f64>,
    /// They can be marked as unread.
    pub can_mark_unread: u32,
    /// The server is writing a title for these.
    pub retitling: u32,
    /// They are in a group.
    pub grouped: u32,
    /// Their agents watch a pull request, which ends when they are settled or archived.
    pub watching: u32,
    /// The groups they can join; null while a server has groups off.
    pub groups: Option<Vec<SidebarGroupChoice>>,
    /// The name of a single thread, else empty.
    pub title: String,
    /// The branch of a single thread.
    pub branch: Option<String>,
    /// The folder a single thread works in.
    pub path: Option<String>,
    /// The worktree of a single thread; null for one in the project's own folder.
    pub worktree: Option<String>,
    /// The server settles a single thread by itself after a while.
    pub auto_settles: bool,
    /// A single thread can move to another project.
    pub can_move: bool,
    /// A single thread can go on on another computer.
    pub can_move_away: bool,
    /// A turn the user can choose to move after.
    pub move_after_run: Option<String>,
    /// The finished turn whose idle provider session may be released.
    pub release_after_run: Option<String>,
    /// The folder of a single chat without a project can become one.
    pub can_become_project: bool,
}

impl From<side::Menu> for SidebarMenu {
    fn from(menu: side::Menu) -> Self {
        let single = menu.single;
        Self {
            count: menu.count,
            pinned: menu.pinned,
            settled: menu.settled,
            snoozed: menu.snoozed,
            running: menu.running,
            can_snooze: menu.can_snooze,
            until_pull_request: menu.until_pull_request.map(millis),
            can_mark_unread: menu.can_mark_unread,
            retitling: menu.retitling,
            grouped: menu.grouped,
            watching: menu.watching,
            groups: menu.groups.map(|groups| {
                groups
                    .into_iter()
                    .map(|group| SidebarGroupChoice {
                        id: group.id,
                        name: group.name,
                    })
                    .collect()
            }),
            can_move: single.as_ref().is_some_and(|single| single.can_move),
            can_move_away: single.as_ref().is_some_and(|single| single.can_move_away),
            move_after_run: single
                .as_ref()
                .and_then(|single| single.move_after_run.clone()),
            release_after_run: single
                .as_ref()
                .and_then(|single| single.release_after_run.clone()),
            can_become_project: single
                .as_ref()
                .is_some_and(|single| single.can_become_project),
            branch: single.as_ref().and_then(|single| single.branch.clone()),
            path: single.as_ref().and_then(|single| single.path.clone()),
            worktree: single.as_ref().and_then(|single| single.worktree.clone()),
            auto_settles: single.as_ref().is_some_and(|single| single.auto_settles),
            title: single.map(|single| single.title).unwrap_or_default(),
        }
    }
}

/// Why a thread stopped.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarProblem {
    Limit,
    Error,
}

/// The hover card of a thread.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarDetails {
    /// Its name.
    pub title: String,
    /// Key of its project; null for a chat without one.
    pub project: Option<SharedString>,
    /// The project's name.
    pub project_title: Option<String>,
    /// The server's name.
    pub server: String,
    /// The server is this computer.
    pub this_machine: bool,
    /// The git branch it works on.
    pub branch: Option<String>,
    /// The last folder of its worktree's path.
    pub worktree: Option<String>,
    /// Whose agent it runs.
    pub provider: Option<Provider>,
    /// The model's name.
    pub model: Option<String>,
    /// The account's name while there are several.
    pub account: Option<String>,
    /// The accounts it was handed off from, oldest first.
    pub earlier: Vec<String>,
    /// Why it stopped.
    pub problem: Option<SidebarProblem>,
    /// Its pull requests in the order they were linked.
    pub pull_requests: Vec<SidebarPullRequest>,
}

impl From<side::Details> for SidebarDetails {
    fn from(details: side::Details) -> Self {
        let agent = details.agent;
        Self {
            title: details.title,
            project: details.project.map(Into::into),
            project_title: details.project_title,
            server: details.server_label,
            this_machine: details.this_machine,
            branch: details.branch,
            worktree: details.worktree,
            provider: agent.as_ref().and_then(|agent| driver(&agent.driver)),
            model: agent.as_ref().map(|agent| agent.model.clone()),
            account: agent.and_then(|agent| agent.name),
            earlier: details.earlier,
            problem: details.problem.map(|problem| match problem {
                side::Problem::UsageLimit => SidebarProblem::Limit,
                side::Problem::Error => SidebarProblem::Error,
            }),
            pull_requests: details
                .pull_requests
                .into_iter()
                .map(|linked| SidebarPullRequest {
                    number: number(linked.number),
                    url: linked.url,
                    state: linked.state.map(standing),
                    checks: linked.checks.map(Into::into),
                })
                .collect(),
        }
    }
}

/// What to do with threads.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarVerb {
    Pin,
    Unpin,
    Settle,
    Unsettle,
    Snooze,
    Wake,
    DismissWoke,
    MarkUnread,
    Rename,
    Retitle,
    Archive,
    Unarchive,
    Delete,
    Group,
    Ungroup,
    AutoSettle,
    NeverSettle,
}

/// What to do with threads, and what that needs.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarAction {
    /// What to do.
    pub verb: SidebarVerb,
    /// For `snooze`: epoch milliseconds.
    pub until: Option<f64>,
    /// For `rename`.
    pub title: Option<String>,
    /// For `group`: the id of one the menu offers.
    pub group: Option<String>,
    /// For `group`: the name of a new one.
    pub name: Option<String>,
}

/// What a drop does to a thread besides moving it.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarDropVerb {
    None,
    Pin,
    Unpin,
    Settle,
    Unsettle,
    Wake,
}

/// Where a drop would put the dragged row.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarDrop {
    /// The row the line is drawn before; null at the end of the section.
    pub before: Option<SharedString>,
    /// What happens to it besides.
    pub verb: SidebarDropVerb,
}

impl From<drop::Target> for SidebarDrop {
    fn from(target: drop::Target) -> Self {
        Self {
            before: target.before.map(Into::into),
            verb: match target.verb {
                drop::Verb::None => SidebarDropVerb::None,
                drop::Verb::Pin => SidebarDropVerb::Pin,
                drop::Verb::Unpin => SidebarDropVerb::Unpin,
                drop::Verb::Settle => SidebarDropVerb::Settle,
                drop::Verb::Unsettle => SidebarDropVerb::Unsettle,
                drop::Verb::Wake => SidebarDropVerb::Wake,
            },
        }
    }
}

/// What to do with the threads under a group's heading.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SidebarGroupVerb {
    /// Pins them, or unpins the group where it is pinned.
    Pin,
    /// Settles them, or opens them again where they are settled.
    Settle,
    Snooze,
    Wake,
    /// Its threads stay where they are, on their own.
    Dissolve,
}

/// A stretch of a message.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarPart {
    /// Its words.
    pub text: String,
    /// The query found this.
    pub hit: bool,
}

/// A thread the search lists.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SidebarHit {
    pub branch: Option<String>,
    pub provider: Option<Provider>,
    pub server_label: String,
    /// The server it is on.
    pub server: String,
    /// Its id on that server.
    pub thread: String,
    /// Its name.
    pub title: String,
    /// Key of its project; null for a chat without one.
    pub project: Option<SharedString>,
    /// The project's name.
    pub project_title: Option<SharedString>,
    /// Finished and put away.
    pub settled: bool,
    /// The last activity.
    pub time: Option<f64>,
    /// The number of the pull request the query found.
    pub pull_request: Option<f64>,
    /// Where a message has the query, in parts; empty when the title has it.
    pub excerpt: Vec<SidebarPart>,
    /// What find in that chat starts with, when a message has the query.
    pub find: Option<String>,
    /// The message find starts at.
    pub message: Option<String>,
}

/// Something else the command palette offers.
#[derive(Debug, Clone, JsObject)]
pub struct SidebarName {
    /// What it is called.
    pub name: String,
    /// Other words that lead to it.
    pub words: Vec<String>,
}

impl From<search::Hit> for SidebarHit {
    fn from(hit: search::Hit) -> Self {
        let (parts, find, message) = hit.excerpt.map_or_else(Default::default, |excerpt| {
            (excerpt.parts, Some(excerpt.find), excerpt.message)
        });
        Self {
            server: hit.chat.server.to_string(),
            thread: hit.chat.thread.to_string(),
            title: hit.title,
            branch: hit.branch,
            server_label: hit.server_label,
            provider: hit.driver.as_deref().and_then(driver),
            project: hit.project.map(Into::into),
            project_title: hit.project_title.map(Into::into),
            settled: hit.settled,
            time: Some(millis(hit.time)),
            pull_request: hit.pull_request.map(number),
            excerpt: parts
                .into_iter()
                .map(|part| SidebarPart {
                    text: part.text,
                    hit: part.hit,
                })
                .collect(),
            find,
            message,
        }
    }
}
