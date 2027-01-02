//! The sidebar's rows.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use crate::contracts::{
    OrchestrationV2PendingBackgroundTask as BackgroundTask, ProjectIconOverride, ThreadGroup,
};
use crate::{Id, ProjectShell, ServerSnapshot, SyncStatus, ThreadShell};

use super::model::{
    Activity, Alike, CardPart, Draft, DraftPlace, DraftRow, Empty, FoldRow, FolderRow, Folders,
    GroupRow, List, ListOptions, Look, Millis, MoreRow, PullRequests, Row, RowBody, RowStatus,
    Section, ShelfRow, ThreadRow, WorkspaceRow,
};
use super::projects::{Directory, NO_PROJECT, NO_PROJECT_TITLE};
use super::sections::{Sections, soonest};
use super::snooze::{INDEFINITE, snooze_news};
use super::thread::Thread;
use super::workspaces::{self, Threads, Workspace};
use super::world::{Index, World};
use super::{pull_requests, status};

const WORKSPACE_PREVIEW: usize = 3;
const CHAT_PREVIEW: usize = 5;
const PHONE_PREVIEW: usize = 2;
/// How many threads with one status a folded line shows by their agent.
const AGENTS_SHOWN: usize = 3;
const EARLIER_ACCOUNTS: usize = 2;

/// Keep a bounded preview in the original (possibly manual) order. Ties go to the
/// earlier row, without sorting the entire history to find two to five names.
fn preview(ranks: impl Iterator<Item = u8>, room: usize) -> Vec<usize> {
    let mut best = Vec::with_capacity(room);
    for (at, rank) in ranks.enumerate() {
        let place = best.partition_point(|&(before, _)| before <= rank);
        if place < room {
            if best.len() == room {
                best.pop();
            }
            best.insert(place, (rank, at));
        }
    }
    best.into_iter().map(|(_, at)| at).collect()
}

/// The rows of the sidebar, from top to bottom.
///
/// Runs on every change: it reads the records in place and builds only the rows that show.
#[must_use]
pub fn build(servers: &[ServerSnapshot], options: &ListOptions) -> List {
    let world = World::new(servers);
    let directory = Directory::new(servers, &options.hidden_servers, &options.grouping);
    let scope = directory.scope(&options.scope, &options.grouping);
    let mut activity = Activity::default();
    let mut matches = Vec::new();
    let mut sections = Sections::collect(
        &world,
        &directory,
        scope.as_ref(),
        options,
        |index, thread, section| {
            if activity.include(thread, options.now, options.filter) {
                matches.push((index, section));
            }
        },
    );
    let mut builder = Builder {
        world: &world,
        directory: &directory,
        options,
        open: options
            .open
            .as_ref()
            .and_then(|open| world.row_of(open, &options.hidden_servers)),
        icons: None,
        account_ids: HashMap::new(),
        key_buf: String::new(),
        rows: Vec::with_capacity(match &options.folders {
            // Projects, workspaces and folded lines stand between the threads.
            Some(_) => {
                2 * (sections.pinned.len() + sections.active.len() + directory.groups.len()) + 8
            }
            None => sections.pinned.len() + sections.active.len() + 8,
        }),
        arranged: (options.folders.iter())
            .flat_map(|folders| folders.workspaces.iter().enumerate())
            .map(|(place, key)| (&**key, place))
            .collect(),
        jumps: 0,
        depth: 0,
        changes_at: sections.changes_at,
    };
    if options.filter.is_some() {
        matches.sort_by_key(|&(index, _)| std::cmp::Reverse(world.threads[index].activity()));
        for (index, section) in matches {
            builder.thread(
                index,
                Spot {
                    section,
                    look: Look::Card,
                    place: None,
                },
                None,
                false,
            );
        }
        return List {
            empty: builder.rows.is_empty().then_some(Empty::NoThreads),
            rows: builder.rows,
            activity,
            changes_at: builder.changes_at,
        };
    }
    sections.sort(&world, options);
    let drafts = builder.drafts(scope.as_ref());
    let has_drafts = !drafts.is_empty();
    let in_sight = sections.pinned.len()
        + sections.active.len()
        + sections.working.len()
        + sections.snoozed.len();
    let mut has_folders = false;
    if let Some(folders) = &options.folders {
        let folders = builder.folders(folders, scope.as_ref(), &sections, &drafts);
        has_folders = !folders.is_empty();
        if has_folders && !options.phone {
            builder.push("projects", RowBody::Projects);
        }
        let busy = folders.len() > 3;
        for (at, folder) in folders.iter().enumerate() {
            builder.folder(folder, busy, at == 0);
        }
    } else {
        for (draft, group) in &drafts {
            builder.draft(draft, *group);
        }
        if has_drafts {
            builder.push("divider", RowBody::Divider);
        }
        builder.section(Section::Pinned, &sections.pinned, true, &[]);
        builder.section(Section::Active, &sections.active, true, &[]);
    }
    if has_folders || in_sight + sections.settled.len() > 0 {
        builder.shelves(&sections);
    }

    let empty = (!has_drafts
        && !has_folders
        && in_sight == 0
        && (sections.settled.is_empty() || scope.is_some()))
    .then(|| {
        if servers.iter().all(is_waiting) {
            Empty::Loading
        } else if directory.groups.is_empty() && options.hidden_servers.is_empty() {
            Empty::NoProjects
        } else if scope.is_some() {
            Empty::NoneInScope {
                settled: !sections.settled.is_empty(),
            }
        } else if !options.hidden_servers.is_empty() {
            Empty::NoneOnServers
        } else {
            Empty::NoThreads
        }
    });
    List {
        rows: builder.rows,
        activity,
        empty,
        changes_at: builder.changes_at,
    }
}

/// Whether a server has not delivered its list, not even one from the last run.
fn is_waiting(server: &ServerSnapshot) -> bool {
    matches!(
        server.chats.status,
        SyncStatus::Empty | SyncStatus::Synchronizing
    ) && server.chats.threads.is_empty()
        && server.chats.projects.is_empty()
}

struct Builder<'a> {
    world: &'a World<'a>,
    directory: &'a Directory<'a>,
    options: &'a ListOptions,
    /// The row that stands for the open chat.
    open: Option<Index>,
    /// The icon of each group. Its threads carry it, and the first that has one speaks for all,
    /// also from a closed section.
    icons: Option<HashMap<&'a str, &'a ProjectIconOverride>>,
    /// Interns account ids within a single build so shared accounts allocate one `Arc<str>`.
    account_ids: HashMap<&'a str, Id>,
    /// Reusable buffer for formatting row keys directly into `Arc<str>`.
    key_buf: String,
    rows: Vec<Row>,
    /// Where someone put a workspace.
    arranged: HashMap<&'a str, usize>,
    jumps: u8,
    /// How far in the next row stands.
    depth: u8,
    changes_at: Option<Millis>,
}

/// A project with its threads and unsent chats.
struct Folder<'a> {
    /// None for the threads without a project while no server has a place for them.
    group: Option<usize>,
    threads: Threads,
    drafts: Vec<&'a Draft>,
}

/// Which threads of a workspace show.
#[derive(Clone, Copy, PartialEq)]
enum Shows {
    All,
    /// The open one, so that the user sees where they are, and those that need the user.
    Urgent,
    /// The open one.
    Open,
}

/// The threads and unsent chats of one workspace, or of one project without workspaces.
struct Lines<'l, 'a> {
    /// What the row that shows more of them is named after.
    kind: &'static str,
    key: &'l str,
    project: Option<usize>,
    threads: &'l Threads,
    drafts: &'l [&'a Draft],
}

/// Where rows stand in the list.
#[derive(Clone, Copy)]
struct Spot<'p> {
    section: Section,
    look: Look,
    /// The workspace or the project that lists them; none for a section of the whole list.
    place: Option<&'p str>,
}

impl<'a> Builder<'a> {
    fn intern_account(&mut self, account: &'a str) -> Id {
        if let Some(id) = self.account_ids.get(account) {
            return id.clone();
        }
        let id: Id = Arc::from(account);
        self.account_ids.insert(account, id.clone());
        id
    }

    fn key_from_buf(&mut self) -> Arc<str> {
        Arc::from(self.key_buf.as_str())
    }

    fn draft_row_key(&mut self, draft_key: &str) -> Arc<str> {
        self.key_buf.clear();
        let _ = write!(self.key_buf, "draft:{draft_key}");
        self.key_from_buf()
    }

    fn place_row_key(&mut self, kind: &str, place: &str, more: bool) -> Arc<str> {
        self.key_buf.clear();
        let _ = write!(
            self.key_buf,
            "{kind}:{place}{}",
            if more { ":more" } else { "" }
        );
        self.key_from_buf()
    }

    fn shelf_row_key(&mut self, section: &str) -> Arc<str> {
        self.key_buf.clear();
        let _ = write!(self.key_buf, "shelf:{section}");
        self.key_from_buf()
    }

    fn group_row_key(&mut self, spot: Spot, id: &str) -> Arc<str> {
        self.key_buf.clear();
        let _ = write!(self.key_buf, "group:{}:{id}", name(spot.section));
        // A group can have threads in several workspaces.
        if let Some(place) = spot.place {
            let _ = write!(self.key_buf, ":{place}");
        }
        self.key_from_buf()
    }

    fn thread_row_key(&mut self, chat: &crate::ChatKey) -> Arc<str> {
        self.key_buf.clear();
        let _ = write!(self.key_buf, "{}:{}", chat.server, chat.thread);
        self.key_from_buf()
    }

    fn accounts(&mut self, thread: &Thread<'a>) -> Vec<Id> {
        let current = account(thread);
        let mut ids = Vec::with_capacity(1);
        ids.push(self.intern_account(current));
        for earlier in thread
            .shell
            .provider_instance_history
            .iter()
            .rev()
            .map(|account| account.as_str())
            .filter(|account| *account != current)
            .take(EARLIER_ACCOUNTS)
        {
            ids.push(self.intern_account(earlier));
        }
        ids
    }

    fn push(&mut self, key: impl Into<Arc<str>>, body: RowBody) {
        const LAST_JUMP: u8 = 9;
        let has_jump = matches!(body, RowBody::Draft(_) | RowBody::Thread(_));
        let jump = (has_jump && self.jumps < LAST_JUMP).then(|| {
            self.jumps += 1;
            self.jumps
        });
        self.rows.push(Row {
            key: key.into(),
            jump,
            depth: self.depth,
            card: None,
            body,
        });
    }

    /// The unsent chats and the projects they are for, the newest first.
    fn drafts(&self, scope: Option<&HashSet<usize>>) -> Vec<(&'a Draft, Option<usize>)> {
        let options = self.options;
        let mut drafts: Vec<(&Draft, Option<usize>)> = (options.drafts.iter())
            .filter(|draft| !options.hidden_servers.contains(&draft.server))
            .map(|draft| {
                let servers = self.world.servers;
                let group = draft.project.as_ref().and_then(|project| {
                    let server = servers
                        .iter()
                        .position(|server| server.key == draft.server)?;
                    let place = servers[server].chats.projects.get_index_of(project)?;
                    self.directory.group_at((server, place))
                });
                (draft, group)
            })
            .filter(|(_, group)| {
                scope.is_none_or(|scope| group.is_some_and(|group| scope.contains(&group)))
            })
            .collect();
        drafts.sort_by_key(|(draft, _)| std::cmp::Reverse(draft.created_at));
        drafts
    }

    fn draft(&mut self, draft: &Draft, group: Option<usize>) {
        let project = group.map(|group| &self.directory.groups[group]);
        let key = self.draft_row_key(&draft.key);
        self.push(
            key,
            RowBody::Draft(DraftRow {
                draft: draft.key.clone(),
                server: draft.server.clone(),
                project: project
                    .filter(|project| !project.scratch)
                    .map(|project| project.key.clone()),
                project_id: draft.project.clone(),
                preview: draft.preview.clone(),
                open: self.is_open(draft),
            }),
        );
    }

    fn is_open(&self, draft: &Draft) -> bool {
        self.options.open_draft.as_ref() == Some(&draft.key)
    }

    /// An empty project stays in the directory. Pins and an explicit scope also keep it here.
    fn folders(
        &self,
        folders: &Folders,
        scope: Option<&HashSet<usize>>,
        sections: &Sections,
        drafts: &[(&'a Draft, Option<usize>)],
    ) -> Vec<Folder<'a>> {
        let projects = &self.directory.groups;
        let empty = |group| Folder {
            group,
            threads: Threads::default(),
            drafts: Vec::new(),
        };
        let mut own: Vec<Folder> = (0..projects.len())
            .map(|group| empty(Some(group)))
            .collect();
        let scratch = projects.iter().position(|project| project.scratch);
        let mut loose = empty(scratch);
        let is_loose = |group: &usize| !projects[*group].scratch;
        for (is_pinned, list) in [(true, &sections.pinned), (false, &sections.active)] {
            for &index in list {
                let group = self.directory.group_of(&self.world.threads[index]);
                let folder = match group.filter(is_loose) {
                    Some(group) => &mut own[group],
                    None => &mut loose,
                };
                let threads = &mut folder.threads;
                if is_pinned {
                    &mut threads.pinned
                } else {
                    &mut threads.others
                }
                .push(index);
            }
        }
        for (draft, group) in drafts {
            match group.filter(is_loose) {
                Some(group) => own[group].drafts.push(draft),
                None => loose.drafts.push(draft),
            }
        }
        let has = |folder: &Folder| folder.threads.len() + folder.drafts.len() > 0;
        let order = self
            .directory
            .ordered(self.world, folders.order, &folders.manual);
        let mut listed = self.directory.pickable(&order);
        match scope {
            Some(scope) => listed.retain(|project| scope.contains(project)),
            None => listed.extend(
                (order.iter())
                    .filter(|project| projects[**project].archived && has(&own[**project])),
            ),
        }
        listed.retain(|&project| {
            !projects[project].scratch
                && (scope.is_some() || projects[project].pinned || has(&own[project]))
        });
        let is_asked_for =
            scope.is_some_and(|scope| scratch.is_some_and(|scratch| scope.contains(&scratch)));
        let mut own: Vec<Option<Folder>> = own.into_iter().map(Some).collect();
        let mut all: Vec<Folder> = (listed.into_iter())
            .filter_map(|project| own[project].take())
            .collect();
        if has(&loose) || is_asked_for {
            loose.threads.gather(self.world);
            all.push(loose);
        }
        all
    }

    fn folder(&mut self, folder: &Folder<'a>, busy: bool, first: bool) {
        let (world, directory) = (self.world, self.directory);
        let Some(folders) = &self.options.folders else {
            return;
        };
        let project = folder.group.map(|group| &directory.groups[group]);
        let own = project.filter(|project| !project.scratch);
        let project_key = project.map_or_else(|| NO_PROJECT.into(), |project| project.key.clone());
        let collapsed = folders.collapsed.contains(&project_key);
        let threads = || folder.threads.all().map(|index| &world.threads[index]);
        let has_branch =
            |thread: &Thread| thread.shell.branch.is_some() || thread.shell.worktree_path.is_some();
        let is_repository =
            |shell: &ProjectShell| matches!(shell.repository_identity, Some(Some(_)));
        let key = self.place_row_key("folder", &project_key, false);
        self.push(
            key,
            RowBody::Folder(FolderRow {
                project: project_key.clone(),
                title: project.map_or_else(|| NO_PROJECT_TITLE.into(), |it| it.title.clone()),
                pinned: own.is_some_and(|project| project.pinned),
                scratch: own.is_none(),
                git: own.is_some_and(|project| {
                    project
                        .members
                        .iter()
                        .any(|(_, shell, _)| is_repository(shell))
                        || threads().any(has_branch)
                }),
                collapsed,
                count: count(folder.threads.len()),
                status: if collapsed {
                    status::of_group(threads(), self.options.now)
                } else {
                    RowStatus::None
                },
            }),
        );
        self.depth = 1;
        let shows = if collapsed { Shows::Open } else { Shows::All };
        let Some(group) = folder.group.filter(|_| own.is_some()) else {
            let lines = Lines {
                kind: "folder",
                key: &project_key,
                project: folder.group,
                threads: &folder.threads,
                drafts: &folder.drafts,
            };
            self.lines(&lines, shows);
            self.depth = 0;
            return;
        };
        // One that is to get a worktree of its own is in no workspace yet.
        let (new, placed): (Vec<&Draft>, Vec<&Draft>) =
            (folder.drafts.iter()).partition(|draft| draft.place == DraftPlace::New);
        for draft in new {
            if shows == Shows::All || self.is_open(draft) {
                self.draft(draft, folder.group);
            }
        }
        let workspaces = workspaces::of_project(
            world,
            directory,
            group,
            &folder.threads,
            &placed,
            &self.arranged,
        );
        // On a short phone, leave room for the second pinned project and its first
        // branch. Hiding just one worktree would cost as much space as showing it.
        let room = if self.options.compact && self.options.phone && workspaces.len() >= 3 {
            1
        } else if self.options.compact && workspaces.len() > WORKSPACE_PREVIEW {
            2
        } else {
            WORKSPACE_PREVIEW
        };
        let crowded = workspaces.len() > room;
        let key =
            (crowded && !collapsed).then(|| self.place_row_key("worktrees", &project_key, true));
        let all = key
            .as_ref()
            .is_some_and(|key| folders.shown_all.contains(key));
        let visible = (key.is_some() && !all).then(|| {
            preview(
                workspaces.iter().map(|workspace| {
                    std::iter::once(workspace)
                        .chain(&workspace.children)
                        .map(|part| {
                            if self.has_visible(part, Shows::Open) {
                                0
                            } else if !part.drafts.is_empty()
                                || !part.threads.pinned.is_empty()
                                || folders.opened.contains(&part.key)
                            {
                                1
                            } else if part.threads.len() == 0 {
                                4
                            } else if part.is_primary()
                                || part
                                    .threads
                                    .all()
                                    .any(|i| status::needs_user(&world.threads[i]))
                            {
                                2
                            } else {
                                3
                            }
                        })
                        .min()
                        .unwrap_or(4)
                }),
                room,
            )
        });
        let mut hidden = Activity::default();
        let mut first_available = first && self.open.is_none();
        for (at, workspace) in workspaces.iter().enumerate() {
            if visible.as_ref().is_some_and(|shown| !shown.contains(&at)) {
                for part in std::iter::once(workspace).chain(&workspace.children) {
                    for index in part.threads.all() {
                        hidden.include(&world.threads[index], self.options.now, None);
                    }
                }
                continue;
            }
            let compact = (busy || crowded) && !first_available;
            self.workspace(group, workspace, 1, shows, compact);
            first_available &= workspace.threads.len() == 0;
        }
        if let Some(key) = key {
            self.depth = 1;
            self.push(
                key.clone(),
                RowBody::More(MoreRow {
                    place: Some(key),
                    worktrees: true,
                    total: count(workspaces.len()),
                    count: count(workspaces.len() - room),
                    less: all,
                    hidden,
                }),
            );
        }
        self.depth = 0;
    }

    /// Whether one of its threads or unsent chats shows.
    fn has_visible(&self, workspace: &Workspace, shows: Shows) -> bool {
        shows == Shows::All
            || workspace
                .threads
                .all()
                .any(|index| self.is_shown(index, shows))
            || workspace.drafts.iter().any(|draft| self.is_open(draft))
    }

    fn is_shown(&self, index: Index, shows: Shows) -> bool {
        shows == Shows::All
            || Some(index) == self.open
            || shows == Shows::Urgent && status::needs_user(&self.world.threads[index])
    }

    /// A workspace, its threads, and the workspaces that they started.
    fn workspace(
        &mut self,
        project: usize,
        workspace: &Workspace<'a>,
        depth: u8,
        shows: Shows,
        compact: bool,
    ) {
        if self.has_visible(workspace, shows) {
            let first = self.rows.len();
            self.depth = depth;
            let row = self.workspace_row(project, workspace, compact, shows);
            let open = row.open;
            let collapsed = row.collapsed;
            let key = self.place_row_key("workspace", &workspace.key, false);
            self.push(key, RowBody::Workspace(Arc::new(row)));
            self.depth = 2;
            let lines = if collapsed && shows == Shows::All {
                Shows::Open
            } else {
                shows
            };
            let own = Lines {
                kind: "workspace",
                key: &workspace.key,
                project: Some(project),
                threads: &workspace.threads,
                drafts: &workspace.drafts,
            };
            self.lines(&own, lines);
            if open {
                let card = &mut self.rows[first..];
                let last = card.len() - 1;
                for (at, row) in card.iter_mut().enumerate() {
                    row.card = Some(match at {
                        _ if last == 0 => CardPart::Whole,
                        0 => CardPart::Top,
                        _ if at == last => CardPart::Bottom,
                        _ => CardPart::Middle,
                    });
                }
            }
        }
        let mut children = shows;
        if shows == Shows::All && !workspace.children.is_empty() {
            self.depth = 2;
            if self.fold_row(workspace) {
                children = Shows::Urgent;
            }
        }
        for child in &workspace.children {
            self.workspace(project, child, 2, children, compact);
        }
    }

    fn workspace_row(
        &mut self,
        project: usize,
        workspace: &Workspace<'a>,
        compact: bool,
        shows: Shows,
    ) -> WorkspaceRow {
        // The key formerly belonged to the separate "agents" line. Keep existing folds.
        let collapse_key = self.place_row_key("agents", &workspace.key, false);
        let world = self.world;
        let project = &self.directory.groups[project];
        let threads = || workspace.threads.all().map(|index| &world.threads[index]);
        let is_primary = workspace.is_primary();
        let branch = workspace.branch(world);
        let title = || {
            let projects = &world.servers[workspace.server].chats.projects;
            let place = projects.get_index_of(workspace.project.id.as_str())?;
            self.directory.title_at((workspace.server, place))
        };
        let opens = (workspace.threads.all()).max_by_key(|&index| {
            (
                world.threads[index].visited(),
                world.threads[index].created(),
            )
        });
        let open = self.has_visible(workspace, Shows::Open);
        let mut activity = Activity::default();
        for thread in threads() {
            activity.include(thread, self.options.now, None);
        }
        let auto_fold = compact
            && !open
            && workspace.drafts.is_empty()
            && !self
                .options
                .folders
                .as_ref()
                .is_some_and(|f| f.opened.contains(&workspace.key));
        WorkspaceRow {
            collapsed: shows != Shows::All
                || self.options.toggled_groups.contains(&collapse_key)
                || auto_fold,
            collapse_key,
            activity,
            workspace: workspace.key.clone(),
            project: project.key.clone(),
            server: world.servers[workspace.server].key.clone(),
            project_id: workspace.project.id.as_str().into(),
            path: workspace.path.to_owned(),
            primary: is_primary,
            name: if is_primary {
                title().unwrap_or(&project.title).to_string()
            } else {
                workspace.name(world)
            },
            branch: branch.map(str::to_owned),
            below: branch.filter(|_| is_primary).map(str::to_owned),
            this_machine: world.servers[workspace.server].this_machine,
            threads: workspace
                .threads
                .all()
                .map(|index| world.key(index))
                .collect(),
            status: status::of_group(threads(), self.options.now),
            time: threads().map(Thread::activity).max(),
            pull_requests: threads()
                .filter(|thread| thread.shell.branch.as_deref() == branch)
                .map(|thread| pull_requests::of_thread(thread.shell))
                .find(|found| found.shown.is_some())
                .unwrap_or_else(PullRequests::default),
            opens: opens.map(|index| world.key(index)),
            open,
            pinned: !workspace.threads.pinned.is_empty(),
        }
    }

    /// The separate line for the worktrees created by chats of this workspace.
    fn fold_row(&mut self, workspace: &Workspace<'a>) -> bool {
        let key = self.place_row_key("children", &workspace.key, false);
        let collapsed = self.options.toggled_groups.contains(&key);
        let hidden = if collapsed {
            let threads: Vec<_> = workspace
                .children
                .iter()
                .flat_map(|child| child.threads.all())
                .collect();
            self.alike(&threads)
        } else {
            Vec::new()
        };
        self.push(
            key.clone(),
            RowBody::Fold(FoldRow {
                server: self.world.servers[workspace.server].key.clone(),
                collapse_key: key,
                collapsed,
                count: count(workspace.children.len()),
                hidden,
            }),
        );
        collapsed
    }

    /// The threads by what they say, the most urgent first.
    fn alike(&mut self, threads: &[Index]) -> Vec<Alike> {
        let world = self.world;
        let mut found: Vec<(u8, Alike)> = Vec::new();
        for &index in threads {
            let thread = &world.threads[index];
            let (rank, status) = status::urgency(thread, self.options.now);
            let account = self.intern_account(account(thread));
            let at = match found.iter().position(|(_, alike)| alike.status == status) {
                Some(at) => at,
                None => {
                    let accounts = Vec::new();
                    found.push((
                        rank,
                        Alike {
                            status,
                            count: 0,
                            accounts,
                        },
                    ));
                    found.len() - 1
                }
            };
            let (best, alike) = &mut found[at];
            *best = rank.min(*best);
            alike.count += 1;
            if alike.accounts.len() < AGENTS_SHOWN {
                alike.accounts.push(account);
            }
        }
        found.sort_by_key(|(rank, _)| *rank);
        found.into_iter().map(|(_, alike)| alike).collect()
    }

    /// The unsent chats and the threads of one place, and the row that shows more of them.
    fn lines(&mut self, lines: &Lines, shows: Shows) {
        let Lines {
            key: place,
            threads,
            ..
        } = *lines;
        for draft in lines.drafts {
            if shows == Shows::All || self.is_open(draft) {
                self.draft(draft, lines.project);
            }
        }
        let folders = self.options.folders.as_ref();
        let has_all = folders.is_some_and(|folders| folders.shown_all.contains(place));
        let room = if self.options.phone {
            PHONE_PREVIEW
        } else if self.options.compact {
            3
        } else {
            CHAT_PREVIEW
        };
        let is_cut = shows == Shows::All && threads.len() > room;
        let visible = (is_cut && !has_all).then(|| {
            preview(
                threads.all().map(|index| {
                    let thread = &self.world.threads[index];
                    if self.open == Some(index) {
                        0
                    } else if thread.is_pinned() {
                        1
                    } else {
                        2 + status::urgency(thread, self.options.now).0
                    }
                }),
                room,
            )
        });
        let mut hidden = Activity::default();
        let mut offset = 0;
        for (section, list) in [
            (Section::Pinned, &threads.pinned),
            (Section::Active, &threads.others),
        ] {
            let spot = Spot {
                section,
                look: Look::Folder,
                place: Some(place),
            };
            if let Some(visible) = &visible {
                let mut shown = Vec::new();
                for (at, &index) in list.iter().enumerate() {
                    if visible.contains(&(offset + at)) {
                        shown.push(index);
                    } else {
                        hidden.include(&self.world.threads[index], self.options.now, None);
                    }
                }
                offset += list.len();
                self.rows(spot, &shown, true, list);
            } else if shows == Shows::All {
                self.rows(spot, list, true, &[]);
            } else {
                let shown: Vec<Index> = (list.iter().copied())
                    .filter(|index| self.is_shown(*index, shows))
                    .collect();
                self.rows(spot, &shown, false, &[]);
            }
        }
        if is_cut {
            let key = self.place_row_key(lines.kind, place, true);
            self.push(
                key,
                RowBody::More(MoreRow {
                    place: Some(place.into()),
                    count: hidden.total,
                    hidden,
                    total: count(threads.len()),
                    worktrees: false,
                    less: has_all,
                }),
            );
        }
    }

    fn shelves(&mut self, sections: &Sections) {
        let options = self.options;
        let mut first = true;
        for (section, threads, open) in [
            (Section::Working, &sections.working, options.working_open),
            (Section::Snoozed, &sections.snoozed, options.snoozed_open),
            (Section::Settled, &sections.settled, options.settled_open),
        ] {
            // Settled is where a thread is dropped to settle it, so its header always shows.
            if threads.is_empty() && section != Section::Settled {
                continue;
            }
            let name = name(section);
            let key = self.shelf_row_key(name);
            self.push(
                key,
                RowBody::Shelf(ShelfRow {
                    section,
                    count: count(threads.len()),
                    open,
                    first: std::mem::take(&mut first),
                }),
            );
            if !open {
                // The open chat stays in sight, so the user can see where they are.
                let open: Vec<Index> = self
                    .open
                    .filter(|open| threads.contains(open))
                    .into_iter()
                    .collect();
                self.section(section, &open, false, &[]);
            } else if section == Section::Settled {
                let page = sections.settled_page(self.world, options.settled_shown, self.open);
                self.section(section, &page, true, threads);
                let hidden = count(threads.len() - page.len());
                if hidden > 0 {
                    self.push(
                        "shelf:settled:more",
                        RowBody::More(MoreRow {
                            place: None,
                            count: hidden,
                            total: count(threads.len()),
                            hidden: Activity::default(),
                            worktrees: false,
                            less: false,
                        }),
                    );
                }
            } else {
                self.section(section, threads, true, &[]);
            }
        }
    }

    /// The rows of one section. `list` has the threads of a group side by side. `all` is the
    /// whole section when `list` is only a page of it.
    fn section(&mut self, section: Section, list: &[Index], with_groups: bool, all: &[Index]) {
        let look = match section {
            Section::Snoozed | Section::Settled => Look::Slim,
            _ => Look::Card,
        };
        let spot = Spot {
            section,
            look,
            place: None,
        };
        self.rows(spot, list, with_groups, all);
    }

    fn rows(&mut self, spot: Spot, list: &[Index], with_groups: bool, all: &[Index]) {
        let world = self.world;
        let group_of = |index: Index| world.threads[index].group.filter(|_| with_groups);
        let group_counts = (all.len() > list.len()).then(|| {
            let mut counts: HashMap<&'a str, usize> = HashMap::new();
            for &index in all {
                if let Some(group) = world.threads[index].group {
                    *counts.entry(group.id.as_str()).or_insert(0) += 1;
                }
            }
            counts
        });
        for run in list.chunk_by(|left, right| {
            matches!(
                (group_of(*left), group_of(*right)),
                (Some(left), Some(right)) if left.id == right.id
            )
        }) {
            match group_of(run[0]) {
                Some(group) => {
                    let is_partial = group_counts.as_ref().is_some_and(|counts| {
                        counts.get(group.id.as_str()).copied().unwrap_or(0) > run.len()
                    });
                    if self.options.folders.is_some() && workspaces::is_led(&world.threads[run[0]])
                    {
                        // Beside folders these need no heading: they stand below the first.
                        let has_first = workspaces::leads(&world.threads[run[0]]);
                        for (at, &index) in run.iter().enumerate() {
                            let started = has_first && at > 0 && spot.place.is_some();
                            self.thread(index, spot, None, started);
                        }
                    } else {
                        self.group(spot, group, run, is_partial);
                    }
                }
                None => self.thread(run[0], spot, None, false),
            }
        }
    }

    fn group(&mut self, spot: Spot, group: &'a ThreadGroup, members: &[Index], partial: bool) {
        let section = spot.section;
        let world = self.world;
        let threads = || members.iter().map(|&index| &world.threads[index]);
        let id: Arc<str> = group.id.as_str().into();
        // Snoozed and Settled hold threads set aside, so their groups start closed. Pinned, Active
        // and Working never list the same group together: they share its fold.
        let starts_collapsed = matches!(section, Section::Snoozed | Section::Settled);
        let collapse_key: Arc<str> = if starts_collapsed {
            format!("{}:{id}", name(section)).into()
        } else {
            id.clone()
        };
        let collapsed = self.options.toggled_groups.contains(&collapse_key) != starts_collapsed;
        let wake = world.threads[members[0]].snoozed_until();
        let wakes_at = wake.filter(|_| {
            section == Section::Snoozed && threads().all(|thread| thread.snoozed_until() == wake)
        });
        let icon = self.icon(&group.id).or(group.icon.as_ref()).cloned();
        let key = self.group_row_key(spot, &id);
        self.push(
            key,
            RowBody::Group(GroupRow {
                group: id.clone(),
                collapse_key,
                section,
                name: group.name.clone(),
                icon,
                members: members.iter().map(|&index| world.key(index)).collect(),
                partial,
                collapsed,
                active: self.open.is_some_and(|open| members.contains(&open)),
                status: if collapsed {
                    status::of_group(threads(), self.options.now)
                } else {
                    RowStatus::None
                },
                wakes_at,
            }),
        );
        let spot = Spot {
            look: if spot.place.is_some() {
                spot.look
            } else {
                Look::Member
            },
            ..spot
        };
        for (at, &index) in members.iter().enumerate() {
            if collapsed && Some(index) != self.open {
                continue;
            }
            let place = Member {
                group: id.clone(),
                is_last: collapsed || at + 1 == members.len(),
                shares_wake: wakes_at.is_some(),
            };
            self.thread(index, spot, Some(place), false);
        }
    }

    fn icon(&mut self, group: &str) -> Option<&'a ProjectIconOverride> {
        let (world, options) = (self.world, self.options);
        let icons = self.icons.get_or_insert_with(|| {
            let mut icons = HashMap::new();
            for thread in world.visible() {
                if let Some(group) = thread.group
                    && let Some(icon) = &group.icon
                    && !options
                        .hidden_servers
                        .contains(&world.servers[thread.server].key)
                {
                    icons.entry(group.id.as_str()).or_insert(icon);
                }
            }
            icons
        });
        icons.get(group).copied()
    }

    fn thread(&mut self, index: Index, spot: Spot, member: Option<Member>, started: bool) {
        let Spot { section, look, .. } = spot;
        let world = self.world;
        let thread = &world.threads[index];
        let shell = thread.shell;
        let now = self.options.now;
        let open = self.open == Some(index);
        let display = status::display(thread, now, open);
        let place = self.directory.place(thread);
        let project = place
            .and_then(|place| self.directory.group_at(place))
            .map(|group| &self.directory.groups[group])
            .filter(|project| !project.scratch);
        let (can_snooze, snooze_from) = thread.can_snooze(now);
        self.changes_at = soonest(self.changes_at, snooze_from);
        let chat = world.key(index);
        let shares_wake = member.as_ref().is_some_and(|member| member.shares_wake);
        let last_in_group = member.as_ref().is_some_and(|member| member.is_last);
        let key = self.thread_row_key(&chat);
        let accounts = self.accounts(thread);
        let pull_requests = pull_requests::of_thread(shell);
        self.push(
            key,
            RowBody::Thread(Arc::new(ThreadRow {
                look,
                section,
                title: shell.title.clone(),
                retitling: thread.is_retitling(),
                project: project.map(|project| project.key.clone()),
                project_title: project
                    .and(place)
                    .and_then(|place| self.directory.title_at(place))
                    .cloned(),
                branch: shell.branch.clone(),
                finished: display.status == RowStatus::None && status::finished(thread),
                this_machine: world.servers[thread.server].this_machine,
                in_worktree: shell.worktree_path.is_some(),
                accounts,
                status: display.status,
                status_since: display
                    .since
                    .map(|since| since - world.servers[thread.server].clock_ahead),
                recedes: display.recedes,
                time: Some(if section == Section::Settled {
                    thread.settled_time()
                } else {
                    thread.activity()
                }),
                wakes_at: thread.snoozed_until().filter(|wake| {
                    section == Section::Snoozed && !shares_wake && *wake < INDEFINITE
                }),
                waits_for_pull_request: section == Section::Snoozed
                    && thread.waits_for_pull_request(),
                note: note(display.status, shell, &pull_requests),
                pinned: thread.is_pinned(),
                pull_requests,
                subagents: subagents(thread),
                open,
                can_snooze,
                group: member.map(|member| member.group),
                last_in_group,
                started,
                chat,
            })),
        );
    }
}

/// A row's place in its group.
struct Member {
    group: Arc<str>,
    is_last: bool,
    shares_wake: bool,
}

/// What it asks, or what woke it.
fn note(status: RowStatus, shell: &ThreadShell, pull_requests: &PullRequests) -> Option<String> {
    match status {
        RowStatus::Approval | RowStatus::Input => {
            shell.pending_runtime_request.as_ref()?.text.clone()
        }
        RowStatus::Woke => {
            let news = snooze_news(shell)?;
            // The row names this pull request anyway.
            let shown = pull_requests.shown.as_ref();
            let number = shown.map(|shown| format!("#{}: ", shown.number));
            let words = number.and_then(|number| news.strip_prefix(&number));
            Some(words.unwrap_or(news).to_owned())
        }
        _ => None,
    }
}

#[cfg(test)]
pub(crate) fn row_key(chat: &crate::ChatKey) -> String {
    format!("{}:{}", chat.server, chat.thread)
}

pub(crate) fn name(section: Section) -> &'static str {
    match section {
        Section::Pinned => "pinned",
        Section::Active => "active",
        Section::Working => "working",
        Section::Snoozed => "snoozed",
        Section::Settled => "settled",
    }
}

fn count(items: usize) -> u32 {
    u32::try_from(items).unwrap_or(u32::MAX)
}

pub(crate) fn account<'a>(thread: &Thread<'a>) -> &'a str {
    if thread.runtime.is_some() {
        thread.shell.provider_instance_id.as_str()
    } else {
        thread.shell.model_selection.instance_id.as_str()
    }
}

fn subagents(thread: &Thread) -> u32 {
    match thread.shell.running_subagent_count {
        Some(count) => u32::try_from(count).unwrap_or(u32::MAX),
        None => count(
            thread
                .shell
                .pending_background_tasks
                .iter()
                .filter(|task| matches!(task, BackgroundTask::Subagent(_)))
                .count(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::super::sample::{HOUR, NOW, at, chat, home, led_by, with_groups, with_projects};
    use super::super::{GroupingMode, ListFilter, ProjectGrouping, projects, search};
    use super::*;

    /// The row of a thread with these fields.
    fn row(fields: serde_json::Value) -> Arc<ThreadRow> {
        let servers = [home(&[("thread", fields)])];
        let options = ListOptions {
            now: NOW,
            snoozed_open: true,
            ..ListOptions::default()
        };
        let rows = build(&servers, &options).rows;
        rows.iter()
            .find_map(|row| match &row.body {
                RowBody::Thread(row) => Some(Arc::clone(row)),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn a_chat_that_waits_for_the_user_says_what_it_asks() {
        let request = |kind: &str, text: Option<&str>| {
            row(json!({ "pendingRuntimeRequest": {
                "id": "request", "kind": kind, "createdAt": at(0), "text": text,
            } }))
        };
        let approval = request("command", Some("cargo test"));
        assert_eq!(approval.status, RowStatus::Approval);
        assert_eq!(approval.note.as_deref(), Some("cargo test"));
        let question = request("user_input", Some("Which port?"));
        assert_eq!(question.status, RowStatus::Input);
        assert_eq!(question.note.as_deref(), Some("Which port?"));
        // A server of an earlier version does not say it.
        assert_eq!(request("command", None).note, None);
    }

    #[test]
    fn a_chat_that_sleeps_until_its_pull_request_changes_says_what_woke_it() {
        let asleep = row(json!({
            "snoozedAt": at(-HOUR), "snoozedUntil": "9999-12-31T23:59:59.001Z",
        }));
        assert_eq!(asleep.section, Section::Snoozed);
        assert!(asleep.waits_for_pull_request);
        assert_eq!(asleep.wakes_at, None, "no time to count down to");

        let mut news = json!({
            "snoozedAt": at(-HOUR), "snoozedUntil": at(-60_000),
            "snoozeNews": { "at": at(-60_000), "text": "#1: approved" },
        });
        let woke = row(news.clone());
        assert_eq!(woke.status, RowStatus::Woke);
        assert_eq!(woke.note.as_deref(), Some("#1: approved"));
        news["branchPullRequest"] = json!({
            "projectId": "project", "repository": "o/r", "number": 1,
            "url": "https://github.com/o/r/pull/1",
        });
        assert_eq!(row(news.clone()).note.as_deref(), Some("approved"));
        // Woken by the time of a later snooze, or seen already.
        news["snoozedUntil"] = json!(at(-30_000));
        assert_eq!(row(news.clone()).note, None);
        news["snoozedUntil"] = json!(at(-60_000));
        news["lastVisitedAt"] = json!(at(0));
        assert_eq!(row(news).note, None);
    }

    /// With projects as folders.
    fn as_folders() -> ListOptions {
        ListOptions {
            now: NOW,
            folders: Some(Folders::default()),
            ..ListOptions::default()
        }
    }

    /// The thread's last turn failed, and nobody has opened it since.
    fn unseen_failure(mut fields: Value) -> Value {
        fields["status"] = json!("failed");
        fields["lastVisitedAt"] = json!(at(-9 * HOUR));
        fields
    }

    /// Fields of a thread of the project "app" that was made and written to hours ago.
    fn made(hours: i64) -> Value {
        let then = at(-hours * HOUR);
        json!({ "projectId": "app", "createdAt": then, "latestUserAuthoredMessageAt": then })
    }

    /// The same for one in a worktree.
    fn in_worktree(worktree: &str, branch: &str, hours: i64) -> Value {
        let mut fields = made(hours);
        fields["worktreePath"] = json!(format!("/trees/{worktree}"));
        fields["branch"] = json!(branch);
        fields
    }

    fn started_by(thread: &str, mut fields: Value) -> Value {
        fields["group"] = led_by(thread);
        fields
    }

    fn pinned(mut fields: Value) -> Value {
        fields["pinnedAt"] = json!(at(-HOUR));
        fields
    }

    fn app(threads: &[(&str, Value)]) -> ServerSnapshot {
        with_groups(with_projects(home(threads), &[("app", json!({}))]))
    }

    /// The rows as a user reads them, each as far in as it stands. A workspace is in square
    /// brackets. What a row hides stands behind it.
    fn read(server: &ServerSnapshot, options: &ListOptions) -> Vec<String> {
        let list = build(std::slice::from_ref(server), options);
        let hides = |collapsed: bool, count: u32, status: RowStatus| match (collapsed, status) {
            (false, _) => String::new(),
            (true, RowStatus::None) => format!(" ({count})"),
            (true, status) => format!(" ({count}, {status:?})"),
        };
        let text = |row: &Row| match &row.body {
            RowBody::Projects => "Projects".to_owned(),
            RowBody::Folder(row) => {
                format!(
                    "{}/{}",
                    row.title,
                    hides(row.collapsed, row.count, row.status)
                )
            }
            RowBody::Workspace(row) => match &row.below {
                Some(below) => format!("[{} on {below}]", row.name),
                None => format!("[{}]", row.name),
            },
            RowBody::Fold(row) => {
                let hidden = row.hidden.iter();
                let hidden: Vec<String> = hidden
                    .map(|alike| format!("{} {:?}", alike.count, alike.status))
                    .collect();
                let hidden = if row.collapsed {
                    format!(" ({})", hidden.join(", "))
                } else {
                    String::new()
                };
                format!("{} Children{hidden}", row.count)
            }
            RowBody::Thread(row) => {
                format!("{}{}", if row.started { "> " } else { "" }, row.title)
            }
            RowBody::Group(row) => {
                let count = count(row.members.len());
                format!("{}:{}", row.name, hides(row.collapsed, count, row.status))
            }
            RowBody::Shelf(row) => format!("{:?} {}", row.section, row.count),
            RowBody::More(row) => format!("{} more", row.count),
            RowBody::Draft(row) => format!("Draft {}", row.preview),
            RowBody::Divider => "Divider".to_owned(),
        };
        let rows = list.rows.iter();
        rows.map(|row| "  ".repeat(row.depth.into()) + &text(row))
            .collect()
    }

    /// The rows between the heading and the shelves.
    fn read_projects(server: &ServerSnapshot, options: &ListOptions) -> Vec<String> {
        let mut rows = read(server, options);
        assert_eq!(rows.remove(0), "Projects");
        rows.retain(|row| !row.starts_with("Settled ") && !row.starts_with("Snoozed "));
        rows
    }

    fn project_key(server: &ServerSnapshot) -> crate::sidebar::ProjectKey {
        let servers = std::slice::from_ref(server);
        let order = super::super::ProjectOrder::Updated;
        let entries = projects(servers, &ProjectGrouping::default(), order, &[]);
        entries[0].key.clone()
    }

    #[test]
    fn empty_projects_stay_in_the_directory_until_pinned_or_scoped() {
        let project = |hours: i64, archived: bool| {
            json!({
                "updatedAt": at(-hours * HOUR),
                "archivedAt": archived.then(|| at(-hours * HOUR)),
            })
        };
        let threads = home(&[
            ("one", json!({ "projectId": "app" })),
            ("old", json!({ "projectId": "archived" })),
            ("lost", json!({ "projectId": "gone" })),
        ]);
        let server = with_projects(
            threads,
            &[
                ("empty", project(1, false)),
                ("app", project(9, false)),
                ("archived", project(1, true)),
                ("archived without threads", project(1, true)),
            ],
        );
        let expected = [
            "Projects",
            "app/",
            "  [app]",
            "    one",
            "archived/",
            "  [archived]",
            "    old",
            "No project/",
            "  lost",
            "Settled 0",
        ];
        assert_eq!(read(&server, &as_folders()), expected);
        let mut options = as_folders();
        let projects = projects(
            std::slice::from_ref(&server),
            &options.grouping,
            Default::default(),
            &[],
        );
        let empty = projects.iter().find(|p| &*p.title == "empty").unwrap();
        options.scope.insert(empty.key.clone());
        assert_eq!(read_projects(&server, &options), ["empty/", "  [empty]"]);
    }

    #[test]
    fn a_project_has_a_card_for_its_folder_and_for_each_worktree() {
        let mut main = made(9);
        main["branch"] = json!("main");
        let server = app(&[
            ("main", main),
            ("unnamed", in_worktree("a", "vanish/0a1b2c3d", 5)),
            ("second there", in_worktree("a", "vanish/0a1b2c3d", 1)),
            ("named", in_worktree("b", "vanish/fix-login", 4)),
            ("detached", {
                let mut fields = in_worktree("c", "", 6);
                fields["branch"] = json!(null);
                fields
            }),
            ("pinned", pinned(in_worktree("d", "feature/pins", 8))),
        ]);
        let mut options = as_folders();
        assert_eq!(
            read_projects(&server, &options),
            [
                "app/",
                "  [feature/pins]",
                "    pinned",
                "  [app on main]",
                "  [unnamed]",
                "  2 more",
            ]
        );
        options.open = Some(chat("detached"));
        let rows = read_projects(&server, &options);
        assert!(rows.contains(&"    detached".to_owned()));
        assert!(!rows.contains(&"  [unnamed]".to_owned()));
        let folders = options.folders.as_mut().unwrap();
        let places = super::build(std::slice::from_ref(&server), &as_folders());
        for row in places.rows {
            if let RowBody::More(more) = row.body {
                folders.shown_all.insert(more.place.unwrap());
            }
        }
        let places = super::build(std::slice::from_ref(&server), &options);
        for row in places.rows {
            if let RowBody::Workspace(workspace) = row.body {
                options
                    .folders
                    .as_mut()
                    .unwrap()
                    .opened
                    .insert(workspace.workspace.clone());
            }
        }
        let expected = [
            "app/",
            // A pinned thread takes its workspace to the top.
            "  [feature/pins]",
            "    pinned",
            "  [app on main]",
            "    main",
            // The others go by the last message. A branch that is only a number says nothing: the
            // title of the thread it was made for does.
            "  [unnamed]",
            "    second there",
            "    unnamed",
            "  [fix-login]",
            "    named",
            "  [c]",
            "    detached",
            "  2 more",
        ];
        assert_eq!(read_projects(&server, &options), expected);
    }

    #[test]
    fn a_workspace_leaves_with_its_last_thread() {
        let settled = |mut fields: Value| {
            fields["settledOverride"] = json!("settled");
            fields["settledAt"] = json!(at(-HOUR));
            fields
        };
        let server = app(&[
            ("done", settled(in_worktree("a", "vanish/done", 5))),
            ("open", in_worktree("b", "vanish/open", 5)),
            ("done too", settled(in_worktree("b", "vanish/open", 5))),
        ]);
        let expected = ["app/", "  [app]", "  [open]", "    open"];
        assert_eq!(read_projects(&server, &as_folders()), expected);
    }

    #[test]
    fn a_closed_folder_says_what_its_threads_want() {
        let server = app(&[
            ("rests", pinned(made(1))),
            ("asks", unseen_failure(in_worktree("a", "vanish/a", 2))),
            ("read", in_worktree("b", "vanish/b", 3)),
        ]);
        let mut options = as_folders();
        let folders = options.folders.as_mut().unwrap();
        folders.collapsed.insert(project_key(&server));
        let rows = read_projects(&server, &options);
        assert_eq!(
            rows,
            ["app/ (3, Failed)"],
            "a pinned thread does not open it"
        );
        options.open = Some(chat("read"));
        let rows = read_projects(&server, &options);
        assert_eq!(rows, ["app/ (3, Failed)", "  [b]", "    read"]);
    }

    #[test]
    fn the_workspace_itself_folds_its_chats_and_preserves_the_open_one() {
        let two = [("a", made(1)), ("b", made(2))];
        let expected = ["app/", "  [app]", "    a", "    b"];
        assert_eq!(read_projects(&app(&two), &as_folders()), expected);

        let server = app(&[
            ("a", made(1)),
            ("b", made(2)),
            ("asks", unseen_failure(made(3))),
            ("open", made(4)),
        ]);
        let mut options = as_folders();
        options.open = Some(chat("open"));
        let rows = read_projects(&server, &options);
        assert_eq!(rows[2..4], ["    a", "    b"]);

        let list = build(std::slice::from_ref(&server), &options);
        let folds = |row: &Row| match &row.body {
            RowBody::Workspace(workspace) => {
                assert_eq!(workspace.activity.failed, 1);
                Some(workspace.collapse_key.clone())
            }
            _ => None,
        };
        options.toggled_groups = list.rows.iter().filter_map(folds).collect();
        let expected = ["app/", "  [app]", "    open"];
        assert_eq!(read_projects(&server, &options), expected);
    }

    #[test]
    fn a_completed_reply_never_hides_background_work_from_the_running_filter() {
        let mut child = made(1);
        child["runningSubagentCount"] = json!(2);
        let mut command = made(2);
        command["pendingBackgroundTasks"] = json!([{"kind": "command", "taskId": "build"}]);
        let mut watch = made(3);
        watch["pendingBackgroundTasks"] =
            json!([{"kind": "monitor", "taskId": "pull-request-watch:123"}]);
        let server = app(&[("parent", child), ("compile", command), ("check", watch)]);
        let mut options = as_folders();
        options.filter = Some(ListFilter::Running);
        let list = build(std::slice::from_ref(&server), &options);
        assert_eq!((list.activity.total, list.activity.running), (3, 2));
        assert_eq!(list.rows.len(), 2);
        assert!(
            list.rows
                .iter()
                .all(|row| matches!(&row.body, RowBody::Thread(t)
            if !t.finished && t.status == RowStatus::Working))
        );
    }

    #[test]
    fn a_phone_preview_reserves_the_selection_and_counts_what_is_hidden() {
        let mut asks = made(3);
        asks["pendingRuntimeRequest"] = json!({"id":"ask","kind":"command","createdAt":at(0)});
        let mut running = made(4);
        running["status"] = json!("running");
        running["latestRunCompletedAt"] = Value::Null;
        running["activeRunId"] = json!("run");
        let server = app(&[
            ("pin", pinned(made(1))),
            ("old pin", pinned(made(2))),
            ("asks", asks),
            ("working", running),
            ("failed", unseen_failure(made(5))),
            ("open", made(8)),
        ]);
        let mut options = as_folders();
        options.phone = true;
        options.open = Some(chat("open"));
        let build_here = |options: &ListOptions| build(std::slice::from_ref(&server), options);
        let list = build_here(&options);
        let history = list
            .rows
            .iter()
            .find_map(|row| match &row.body {
                RowBody::More(more) => Some(more),
                _ => None,
            })
            .unwrap();
        assert_eq!((history.total, history.count), (6, 4));
        assert_eq!(
            history.hidden,
            Activity {
                waiting: 1,
                running: 1,
                failed: 1,
                unread: 1,
                total: 4
            }
        );
        assert_eq!(
            list.rows
                .iter()
                .filter(|row| matches!(row.body, RowBody::Thread(_)))
                .count(),
            2
        );
        assert!(
            list.rows
                .iter()
                .any(|row| matches!(&row.body, RowBody::Thread(t) if t.open && t.finished))
        );
        options
            .folders
            .as_mut()
            .unwrap()
            .shown_all
            .insert(history.place.clone().unwrap());
        assert_eq!(
            build_here(&options).jump(6).unwrap().key.as_ref(),
            "home:open"
        );
        options
            .folders
            .as_mut()
            .unwrap()
            .collapsed
            .insert(project_key(&server));
        for (filter, title) in [
            (ListFilter::Waiting, "asks"),
            (ListFilter::Running, "working"),
            (ListFilter::Failed, "failed"),
            (ListFilter::Unread, "failed"),
        ] {
            options.filter = Some(filter);
            let filtered = build_here(&options);
            assert_eq!(filtered.rows.len(), 1);
            assert_eq!(
                filtered.jump(1).unwrap().key.as_ref(),
                format!("home:{title}")
            );
            assert_eq!(filtered.activity, list.activity);
        }
        options.filter = Some(ListFilter::History);
        assert_eq!(build_here(&options).rows.len(), 6);
        options.hidden_servers.insert(server.key.clone());
        assert_eq!(build_here(&options).activity, Activity::default());
    }

    #[test]
    fn directory_paths_distinguish_repeated_titles_and_return_to_the_last_visit() {
        let mut read = made(9);
        read["lastVisitedAt"] = json!(at(-1));
        let server = with_projects(
            home(&[("read", read), ("recent", made(1))]),
            &[
                (
                    "app",
                    json!({"title":"Atlas","workspaceRoot":"C:\\work\\blue\\atlas"}),
                ),
                (
                    "other",
                    json!({"title":"Atlas","workspaceRoot":"C:\\work\\green\\atlas"}),
                ),
                ("third", json!({"title":"Other","pinnedAt":at(0)})),
            ],
        );
        let options = as_folders();
        let servers = std::slice::from_ref(&server);
        let directory = projects(servers, &options.grouping, Default::default(), &[]);
        let app = directory
            .iter()
            .find(|e| e.hint.as_deref() == Some("blue/atlas"))
            .unwrap();
        assert!(
            directory
                .iter()
                .any(|e| e.hint.as_deref() == Some("green/atlas"))
        );
        assert_eq!(
            search::last_in_project(servers, &options, &app.key),
            Some(chat("read"))
        );
        assert_eq!(read_projects(&server, &options)[0], "Other/");
    }

    #[test]
    fn what_wants_the_user_is_never_behind_show_more() {
        let names: Vec<String> = (0..9).map(|index| format!("t{index}")).collect();
        let mut threads: Vec<(&str, Value)> = (names.iter().zip(1..))
            .map(|(name, hours)| (name.as_str(), made(hours)))
            .collect();
        threads[7].1 = unseen_failure(threads[7].1.take());
        let rows = read_projects(&app(&threads), &as_folders());
        let expected = [
            "app/",
            "  [app]",
            "    t0",
            "    t1",
            "    t2",
            "    t3",
            "    t7",
            "    4 more",
        ];
        assert_eq!(rows, expected);
    }

    #[test]
    fn threads_an_agent_started_stand_below_it_or_in_workspaces_below_its_own() {
        let mut named = made(9);
        named["group"] = json!({ "id": "g", "name": "Release" });
        let server = app(&[
            ("second", started_by("lead", made(1))),
            ("lead", started_by("lead", made(4))),
            ("first", started_by("lead", made(3))),
            ("other", named),
            (
                "apart",
                started_by("lead", in_worktree("a", "vanish/apart", 2)),
            ),
            // What a child starts stands beside the child: no row stands further in.
            (
                "deeper",
                started_by("lead", in_worktree("b", "vanish/deeper", 1)),
            ),
        ]);
        let mut options = as_folders();
        let expected = [
            "app/",
            "  [app]",
            "    lead",
            "    > first",
            "    > second",
            "    Release:",
            "    other",
            "    2 Children",
            "    [deeper]",
            "    deeper",
            "    [apart]",
            "    apart",
        ];
        assert_eq!(read_projects(&server, &options), expected);

        let list = build(std::slice::from_ref(&server), &options);
        let children = |row: &Row| match &row.body {
            RowBody::Fold(fold) => Some(fold.collapse_key.clone()),
            _ => None,
        };
        options.toggled_groups = list.rows.iter().filter_map(children).collect();
        let rows = read_projects(&server, &options);
        assert_eq!(rows.last().unwrap(), "    2 Children (2 None)");

        // The list of cards has a heading for every group.
        let cards = ListOptions {
            folders: None,
            ..options
        };
        assert!(read(&server, &cards).contains(&"Lead:".to_owned()));
    }

    #[test]
    fn threads_whose_first_one_is_elsewhere_stand_alone() {
        let mut lead = started_by("lead", made(4));
        lead["settledOverride"] = json!("settled");
        lead["settledAt"] = json!(at(-HOUR));
        let server = app(&[
            ("lead", lead),
            ("here", started_by("lead", made(3))),
            (
                "apart",
                started_by("lead", in_worktree("a", "vanish/apart", 2)),
            ),
        ]);
        let expected = ["app/", "  [app]", "    here", "  [apart]", "    apart"];
        assert_eq!(read_projects(&server, &as_folders()), expected);
    }

    #[test]
    fn jumps_cycle_through_drafts_and_threads_but_arrows_stop_at_the_ends() {
        let server = app(&[("a", made(1)), ("b", made(2))]);
        let options = ListOptions {
            now: NOW,
            open_draft: Some("new".into()),
            drafts: vec![Draft {
                key: "new".into(),
                server: server.key.clone(),
                project: Some("app".into()),
                place: DraftPlace::Project,
                preview: "1 attachment".into(),
                created_at: NOW,
            }],
            ..Default::default()
        };
        let list = build(&[server], &options);
        let draft = list.jump(1).unwrap();
        let first = list.jump(2).unwrap();
        let last = list.jump(3).unwrap();
        assert!(list.jump(4).is_none());
        assert_eq!(&*draft.key, "draft:new");
        let open = list.rows.iter().position(Row::open_chat);
        assert_eq!(list.step(open, false), Some(first));
        assert_eq!(list.step(open, true), Some(last));
        assert_eq!(list.step(None, false), Some(draft));
        assert_eq!(list.adjacent(open, true), Some(draft));
        assert_eq!(list.adjacent(open, false), Some(first), "skip the divider");
        assert!(list.thread_range(None, 0).next().is_none());
    }

    #[test]
    fn keyboard_navigation_and_ranges_follow_folding_and_the_current_row_order() {
        let servers = [app(&[("a", made(1)), ("b", made(2)), ("c", made(3))])];
        let mut options = as_folders();
        options.open = Some(chat("b"));
        let list = build(&servers, &options);
        assert!(matches!(
            list.adjacent(None, false).unwrap().body,
            RowBody::Folder(_)
        ));
        let at = list.rows.iter().position(Row::open_chat).unwrap();
        let heading = list.parent(at).unwrap();
        let RowBody::Workspace(fold) = &heading.body else {
            panic!("no heading")
        };
        let first = at - 1;
        let last = at + 1;
        let keys = list
            .thread_range(Some(last), first)
            .map(|row| row.key.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(keys, ["home:a", "home:b", "home:c"]);
        assert_eq!(list.thread_range(Some(0), last).count(), 1);
        options.toggled_groups.insert(fold.collapse_key.clone());
        let folded = build(&servers, &options);
        let open = folded.rows.iter().position(Row::open_chat).unwrap();
        assert_eq!(folded.step(Some(open), false), folded.jump(1));
        assert!(folded.jump(2).is_none());
        assert_eq!(folded.thread_range(None, open).count(), 1);
        assert_eq!(folded.thread_range(Some(open), usize::MAX).count(), 0);
    }

    #[test]
    fn an_unsent_chat_stands_where_it_will_work() {
        let server = app(&[("one", in_worktree("a", "vanish/one", 3))]);
        let draft = |name: &str, place: DraftPlace| Draft {
            key: name.into(),
            server: server.key.clone(),
            project: Some("app".into()),
            place,
            preview: name.to_owned(),
            created_at: NOW,
        };
        let mut options = as_folders();
        options.drafts = vec![
            draft("here", DraftPlace::Project),
            draft("there", DraftPlace::Worktree("/trees/a".to_owned())),
            draft("new", DraftPlace::New),
        ];
        let expected = [
            "app/",
            "  Draft new",
            "  [app]",
            "    Draft here",
            "  [one]",
            "    Draft there",
            "    one",
        ];
        assert_eq!(read_projects(&server, &options), expected);
        let folders = options.folders.as_mut().unwrap();
        folders.collapsed.insert(project_key(&server));
        options.open_draft = Some("there".into());
        let expected = ["app/ (1)", "  [one]", "    Draft there"];
        assert_eq!(read_projects(&server, &options), expected);
    }

    #[test]
    fn the_rows_of_the_open_workspace_are_one_card() {
        let server = app(&[
            ("lead", started_by("lead", in_worktree("a", "vanish/a", 3))),
            ("beside", in_worktree("a", "vanish/a", 2)),
            ("child", started_by("lead", in_worktree("b", "vanish/b", 1))),
        ]);
        let mut options = as_folders();
        options.open = Some(chat("beside"));
        let list = build(std::slice::from_ref(&server), &options);
        let cards = list.rows.iter().filter_map(|row| row.card);
        let expected = [CardPart::Top, CardPart::Middle, CardPart::Bottom];
        assert_eq!(cards.collect::<Vec<_>>(), expected);
        let workspace = list.rows.iter().find_map(|row| match &row.body {
            RowBody::Workspace(it) if it.open => Some(it.clone()),
            _ => None,
        });
        let workspace = workspace.unwrap();
        assert_eq!(workspace.threads, [chat("beside"), chat("lead")]);
        assert_eq!(workspace.branch.as_deref(), Some("vanish/a"));
    }

    #[test]
    fn a_workspace_opens_the_thread_looked_at_last() {
        let visited = |hours: i64, seen: i64| {
            let mut fields = made(hours);
            fields["lastVisitedAt"] = json!(at(-seen * HOUR));
            fields
        };
        let server = app(&[("newer", visited(1, 2)), ("seen", visited(9, 1))]);
        let list = build(&[server], &as_folders());
        let opens = list.rows.iter().find_map(|row| match &row.body {
            RowBody::Workspace(it) => it.opens.clone(),
            _ => None,
        });
        assert_eq!(opens, Some(chat("seen")));
    }

    #[test]
    fn an_empty_list_says_why() {
        let options = ListOptions {
            now: NOW,
            ..ListOptions::default()
        };
        let empty = |server: &ServerSnapshot, options: &ListOptions| {
            build(std::slice::from_ref(server), options).empty
        };
        let mut waiting = home(&[]);
        waiting.chats.status = SyncStatus::Synchronizing;
        assert_eq!(empty(&waiting, &options), Some(Empty::Loading));
        assert_eq!(empty(&home(&[]), &options), Some(Empty::NoProjects));

        let settled = json!({
            "projectId": "app",
            "settledOverride": "settled",
            "settledAt": at(-HOUR),
        });
        let app = [("app", json!({})), ("other", json!({}))];
        let idle = with_projects(home(&[]), &app);
        assert_eq!(empty(&idle, &options), Some(Empty::NoThreads));
        let done = with_projects(home(&[("done", settled)]), &app);
        assert_eq!(empty(&done, &options), None, "the shelf shows");

        let grouping = ProjectGrouping {
            mode: GroupingMode::Separate,
            ..ProjectGrouping::default()
        };
        let servers = std::slice::from_ref(&done);
        let entries = projects(servers, &grouping, super::super::ProjectOrder::Updated, &[]);
        for entry in entries {
            let scoped = ListOptions {
                scope: [entry.key.clone()].into(),
                grouping: grouping.clone(),
                ..options.clone()
            };
            let settled = &*entry.title == "app";
            let why = Some(Empty::NoneInScope { settled });
            assert_eq!(empty(&done, &scoped), why, "{}", entry.title);
        }

        let hidden = ListOptions {
            hidden_servers: [done.key.clone()].into(),
            ..options
        };
        assert_eq!(empty(&done, &hidden), Some(Empty::NoneOnServers));
    }

    #[test]
    fn a_chat_that_ended_at_a_refused_call_needs_the_user_until_it_is_seen() {
        let status = |visited| {
            let fields = json!({ "latestRunPermissionDenied": true, "lastVisitedAt": at(visited) });
            let options = ListOptions {
                now: NOW,
                ..ListOptions::default()
            };
            let list = build(&[home(&[("one", fields)])], &options);
            let key = row_key(&chat("one"));
            let row = list.rows.iter().find(|row| *row.key == *key).unwrap();
            let RowBody::Thread(row) = &row.body else {
                panic!("a thread has a thread's row");
            };
            row.status
        };
        assert_eq!(status(-3 * HOUR), RowStatus::Action);
        assert_ne!(status(-HOUR), RowStatus::Action);
    }

    #[test]
    fn the_pull_request_of_a_branch_shows_what_the_server_last_read() {
        let state = |snapshot: serde_json::Value| {
            let branch = json!({
                "projectId": "app",
                "repository": "owner/app",
                "number": 7,
                "url": "https://github.com/owner/app/pull/7",
                "snapshot": snapshot,
            });
            let thread = (
                "one",
                json!({ "projectId": "app", "branchPullRequest": branch }),
            );
            let server = with_projects(home(&[thread]), &[("app", json!({}))]);
            let options = ListOptions {
                now: NOW,
                ..ListOptions::default()
            };
            let list = build(&[server], &options);
            let key = row_key(&chat("one"));
            let row = list.rows.iter().find(|row| *row.key == *key).unwrap();
            let RowBody::Thread(row) = &row.body else {
                panic!("a thread has a thread's row");
            };
            row.pull_requests.state
        };
        let read = |state: &str, is_draft: bool| {
            json!({
                "state": state,
                "title": "Limit the public routes",
                "headBranch": "limits",
                "baseBranch": "main",
                "isDraft": is_draft,
                "updatedAt": null,
                "syncedAt": at(-HOUR),
            })
        };
        assert_eq!(state(json!(null)), super::super::PullRequestState::Open);
        assert_eq!(
            state(read("open", true)),
            super::super::PullRequestState::Draft
        );
        assert_eq!(
            state(read("merged", false)),
            super::super::PullRequestState::Merged
        );
    }
}
