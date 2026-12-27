//! The sidebar's rows.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use crate::contracts::{
    OrchestrationV2PendingBackgroundTask as BackgroundTask, ProjectIconOverride,
};
use crate::{Id, ServerSnapshot, SyncStatus, ThreadShell};

use super::model::{
    DraftRow, Empty, FolderRow, Folders, GroupRow, List, ListOptions, Look, Millis, MoreRow,
    PullRequests, Row, RowBody, RowStatus, Section, ShelfRow, ThreadRow,
};
use super::projects::Directory;
use super::sections::{Sections, soonest};
use super::snooze::{INDEFINITE, snooze_news};
use super::thread::Thread;
use super::world::{Index, World};
use super::{pull_requests, status};

/// How many threads of a folder show before "Show more".
const FOLDER_PREVIEW: usize = 6;
const EARLIER_ACCOUNTS: usize = 2;

/// The rows of the sidebar, from top to bottom.
///
/// Runs on every change: it reads the records in place and builds only the rows that show.
#[must_use]
pub fn build(servers: &[ServerSnapshot], options: &ListOptions) -> List {
    let world = World::new(servers);
    let directory = Directory::new(servers, &options.hidden_servers, &options.grouping);
    let scope = directory.scope(&options.scope, &options.grouping);
    let sections = Sections::new(&world, &directory, scope.as_ref(), options);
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
        rows: Vec::with_capacity(sections.pinned.len() + sections.active.len() + 8),
        jumps: 0,
        changes_at: sections.changes_at,
    };
    let has_drafts = builder.drafts(scope.as_ref());
    let folders = options
        .folders
        .as_ref()
        .map(|folders| builder.folders(folders, scope.as_ref(), &sections.active));

    let in_sight = sections.pinned.len()
        + sections.active.len()
        + sections.working.len()
        + sections.snoozed.len();
    let has_folders = folders.as_ref().is_some_and(|folders| !folders.is_empty());
    if has_folders || in_sight + sections.settled.len() > 0 {
        builder.section(Section::Pinned, &sections.pinned, true, &[]);
        match folders {
            Some(folders) => folders
                .into_iter()
                .for_each(|folder| builder.folder(folder)),
            None => builder.section(Section::Active, &sections.active, true, &[]),
        }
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
    jumps: u8,
    changes_at: Option<Millis>,
}

/// A project's threads, and which of them show.
struct Folder {
    group: usize,
    collapsed: bool,
    shown: Vec<Index>,
    hidden: Vec<Index>,
    can_show_less: bool,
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

    fn folder_row_key(&mut self, project_key: &str, more: bool) -> Arc<str> {
        self.key_buf.clear();
        if more {
            let _ = write!(self.key_buf, "folder:{project_key}:more");
        } else {
            let _ = write!(self.key_buf, "folder:{project_key}");
        }
        self.key_from_buf()
    }

    fn shelf_row_key(&mut self, section: &str) -> Arc<str> {
        self.key_buf.clear();
        let _ = write!(self.key_buf, "shelf:{section}");
        self.key_from_buf()
    }

    fn group_row_key(&mut self, section: &str, id: &str) -> Arc<str> {
        self.key_buf.clear();
        let _ = write!(self.key_buf, "group:{section}:{id}");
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
            body,
        });
    }

    fn drafts(&mut self, scope: Option<&HashSet<usize>>) -> bool {
        let mut drafts: Vec<(&super::Draft, Option<usize>)> = self
            .options
            .drafts
            .iter()
            .filter(|draft| !self.options.hidden_servers.contains(&draft.server))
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
        for (draft, group) in &drafts {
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
                    open: self.options.open_draft.as_ref() == Some(&draft.key),
                }),
            );
        }
        if !drafts.is_empty() {
            self.push("divider", RowBody::Divider);
        }
        !drafts.is_empty()
    }

    fn folders(
        &self,
        folders: &Folders,
        scope: Option<&HashSet<usize>>,
        active: &[Index],
    ) -> Vec<Folder> {
        let order = self
            .directory
            .ordered(self.world, folders.order, &folders.manual);
        let mut groups = self.directory.pickable(&order);
        match scope {
            Some(scope) => groups.retain(|group| scope.contains(group)),
            // An archived project keeps a folder for its active threads, below the rest.
            None => groups.extend(
                order
                    .iter()
                    .filter(|group| self.directory.groups[**group].archived),
            ),
        }
        let mut threads: Vec<Vec<Index>> = vec![Vec::new(); self.directory.groups.len()];
        for &index in active {
            if let Some(group) = self.directory.group_of(&self.world.threads[index]) {
                threads[group].push(index);
            }
        }
        groups
            .into_iter()
            .filter_map(|at| {
                let group = &self.directory.groups[at];
                let threads = std::mem::take(&mut threads[at]);
                // One the user pinned or filtered to can start a thread while it has none.
                let is_kept = scope.is_some() || (group.pinned && !group.archived);
                if threads.is_empty() && !is_kept {
                    return None;
                }
                let collapsed = folders.collapsed.contains(&group.key);
                let show_all = !collapsed && folders.shown_all.contains(&group.key);
                let preview = if collapsed { 0 } else { FOLDER_PREVIEW };
                let hides =
                    |(at, index): (usize, &Index)| at >= preview && Some(*index) != self.open;
                let has_hidden = threads.iter().enumerate().any(hides);
                let (shown, hidden) = if show_all || !has_hidden {
                    (threads, Vec::new())
                } else {
                    let (hidden, shown): (Vec<_>, Vec<_>) = threads
                        .iter()
                        .enumerate()
                        .partition(|(at, index)| hides((*at, *index)));
                    let plain = |list: Vec<(usize, &Index)>| {
                        list.into_iter().map(|(_, index)| *index).collect()
                    };
                    (plain(shown), plain(hidden))
                };
                Some(Folder {
                    group: at,
                    collapsed,
                    shown,
                    hidden,
                    can_show_less: show_all && has_hidden,
                })
            })
            .collect()
    }

    fn folder(&mut self, folder: Folder) {
        let group = &self.directory.groups[folder.group];
        let two_lines = (self.options.folders.as_ref()).is_some_and(|folders| folders.two_lines);
        let hidden = count(folder.hidden.len());
        let threads = folder
            .hidden
            .iter()
            .map(|&index| &self.world.threads[index]);
        let key = self.folder_row_key(&group.key, false);
        self.push(
            key,
            RowBody::Folder(FolderRow {
                project: group.key.clone(),
                title: group.title.clone(),
                pinned: group.pinned,
                collapsed: folder.collapsed,
                hidden,
                dot: status::dot(threads),
            }),
        );
        let look = if two_lines {
            Look::FolderTwoLines
        } else {
            Look::Folder
        };
        for &index in &folder.shown {
            self.thread(index, Section::Active, look, None);
        }
        if folder.can_show_less || (!folder.collapsed && hidden > 0) {
            let key = self.folder_row_key(&group.key, true);
            self.push(
                key,
                RowBody::More(MoreRow {
                    project: Some(group.key.clone()),
                    count: hidden,
                    less: folder.can_show_less,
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
                            project: None,
                            count: hidden,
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
                    self.group(section, group, run, is_partial);
                }
                None => self.thread(run[0], section, look, None),
            }
        }
    }

    fn group(
        &mut self,
        section: Section,
        group: &'a crate::contracts::ThreadGroup,
        members: &[Index],
        partial: bool,
    ) {
        let world = self.world;
        let threads = || members.iter().map(|&index| &world.threads[index]);
        // Snoozed and Settled hold threads set aside, so their groups start closed. Pinned,
        // Active and Working never list the same group together: they share its fold.
        let starts_collapsed = matches!(section, Section::Snoozed | Section::Settled);
        let id: Arc<str> = group.id.as_str().into();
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
        let key = self.group_row_key(name(section), &id);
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
                    status::of_group(threads())
                } else {
                    RowStatus::None
                },
                wakes_at,
            }),
        );
        for (at, &index) in members.iter().enumerate() {
            if collapsed && Some(index) != self.open {
                continue;
            }
            let place = Member {
                group: id.clone(),
                is_last: collapsed || at + 1 == members.len(),
                shares_wake: wakes_at.is_some(),
            };
            self.thread(index, section, Look::Member, Some(place));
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

    fn thread(&mut self, index: Index, section: Section, look: Look, member: Option<Member>) {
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
                chat,
            })),
        );
    }
}

/// A row's place under its group's heading.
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
    use serde_json::json;

    use super::super::sample::{HOUR, NOW, at, chat, home, with_projects};
    use super::super::{GroupingMode, ProjectGrouping, projects};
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
