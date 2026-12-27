//! A project's workspaces: its own folder and its worktrees, each with the threads that work there.

use std::collections::HashMap;
use std::sync::Arc;

use crate::ProjectShell;
use crate::contracts::ThreadGroup;

use super::model::{Draft, DraftPlace};
use super::projects::Directory;
use super::sort::gather_groups;
use super::thread::Thread;
use super::world::{Index, World};

/// What the names of new branches start with.
const BRANCH_PREFIX: &str = "vanish/";

/// The threads of one place in the list, in its order.
#[derive(Debug, Clone, Default)]
pub(crate) struct Threads {
    /// Pinned ones, and those of a group with a pinned one.
    pub pinned: Vec<Index>,
    pub others: Vec<Index>,
}

impl Threads {
    pub fn all(&self) -> impl Iterator<Item = Index> {
        self.pinned.iter().chain(&self.others).copied()
    }

    pub fn len(&self) -> usize {
        self.pinned.len() + self.others.len()
    }

    /// Those of a group side by side, and what a thread started below that one, oldest first.
    pub fn gather(&mut self, world: &World) {
        for list in [&mut self.pinned, &mut self.others] {
            gather_groups(world, list, false);
            let group = |index: Index| world.threads[index].group.map(|group| &group.id);
            for family in list.chunk_by_mut(|left, right| group(*left) == group(*right)) {
                let Some(first) = family
                    .iter()
                    .position(|&index| leads(&world.threads[index]))
                else {
                    continue;
                };
                family.swap(0, first);
                family[1..].sort_unstable_by_key(|&index| age(world, index));
            }
        }
    }
}

/// Whether the other threads of its group were started by it or forked from it.
pub(crate) fn leads(thread: &Thread) -> bool {
    is_led(thread)
        && thread
            .group
            .is_some_and(|group| ThreadGroup::led_by(&thread.shell.id) == group.id)
}

/// Whether one of the threads of its group leads it, instead of a name that someone gave it.
pub(crate) fn is_led(thread: &Thread) -> bool {
    thread
        .group
        .is_some_and(|group| group.id.starts_with(ThreadGroup::LED))
}

fn age<'a>(world: &World<'a>, index: Index) -> (i64, &'a str) {
    let thread = &world.threads[index];
    (thread.created(), thread.shell.id.as_str())
}

pub(crate) struct Workspace<'a> {
    pub key: Arc<str>,
    pub server: usize,
    pub project: &'a ProjectShell,
    pub path: &'a str,
    pub threads: Threads,
    pub drafts: Vec<&'a Draft>,
    /// The workspaces that its threads started. They have none of their own: what one of them
    /// started is among them.
    pub children: Vec<Self>,
}

impl Workspace<'_> {
    pub fn is_primary(&self) -> bool {
        self.path == self.project.workspace_root
    }

    /// The thread it was made for.
    fn maker(&self, world: &World) -> Option<Index> {
        self.threads.all().min_by_key(|&index| age(world, index))
    }

    /// The branch it is on, as the last active of its threads knows it.
    pub fn branch<'w>(&self, world: &World<'w>) -> Option<&'w str> {
        let branches = self.threads.all().filter_map(|index| {
            let thread = &world.threads[index];
            let branch = thread.shell.branch.as_deref()?;
            (!branch.is_empty()).then(|| (thread.activity(), branch))
        });
        branches.max().map(|(_, branch)| branch)
    }

    /// What a worktree is called: its branch. That is only a number until its first thread has a
    /// title, and then the title says more.
    pub fn name(&self, world: &World) -> String {
        match (self.branch(world), self.maker(world)) {
            (Some(branch), Some(maker)) if is_unnamed(branch) => {
                world.threads[maker].shell.title.clone()
            }
            (Some(branch), _) => branch
                .strip_prefix(BRANCH_PREFIX)
                .unwrap_or(branch)
                .to_owned(),
            (None, _) => last_folder(self.path).to_owned(),
        }
    }
}

/// Whether a branch still has the number it was made with.
fn is_unnamed(branch: &str) -> bool {
    let name = branch.rsplit('/').next().unwrap_or(branch);
    let number = name.strip_prefix("vanish-").unwrap_or(name);
    number.len() == 8 && number.bytes().all(|letter| letter.is_ascii_hexdigit())
}

pub(crate) fn last_folder(path: &str) -> &str {
    let is_separator = |mark| matches!(mark, '/' | '\\');
    path.trim_end_matches(is_separator)
        .rsplit(is_separator)
        .next()
        .map(str::trim)
        .filter(|folder| !folder.is_empty())
        .unwrap_or(path)
}

/// The workspaces of one project while they are found.
struct Found<'a> {
    all: Vec<Workspace<'a>>,
    /// By their server and folder.
    places: HashMap<(usize, &'a str), usize>,
}

impl<'a> Found<'a> {
    fn at(
        &mut self,
        world: &World<'a>,
        server: usize,
        project: &'a ProjectShell,
        path: &'a str,
    ) -> &mut Workspace<'a> {
        let place = *self.places.entry((server, path)).or_insert_with(|| {
            self.all.push(Workspace {
                key: format!("{}:{path}", world.servers[server].key).into(),
                server,
                project,
                path,
                threads: Threads::default(),
                drafts: Vec::new(),
                children: Vec::new(),
            });
            self.all.len() - 1
        });
        &mut self.all[place]
    }
}

/// The workspaces of a project from top to bottom: those with a pinned thread, the project's own
/// folder, then the others. The project's own folder is there also without threads, as a place to
/// start one.
///
/// `threads` are those of the project; `arranged` says where someone put a workspace.
pub(crate) fn of_project<'a>(
    world: &World<'a>,
    directory: &Directory<'a>,
    project: usize,
    threads: &Threads,
    drafts: &[&'a Draft],
    arranged: &HashMap<&str, usize>,
) -> Vec<Workspace<'a>> {
    let group = &directory.groups[project];
    let shell = |(server, place): (usize, usize)| {
        let (_, project) = world.servers[server].chats.projects.get_index(place)?;
        Some(&**project)
    };
    let mut found = Found {
        all: Vec::new(),
        places: HashMap::new(),
    };
    for (is_pinned, list) in [(true, &threads.pinned), (false, &threads.others)] {
        for &index in list {
            let thread = &world.threads[index];
            let Some(project) = directory.place(thread).and_then(shell) else {
                continue;
            };
            let worktree = thread.shell.worktree_path.as_deref();
            let path = worktree.filter(|path| !path.trim().is_empty());
            let path = path.unwrap_or(&project.workspace_root);
            let own = &mut found.at(world, thread.server, project, path).threads;
            if is_pinned {
                &mut own.pinned
            } else {
                &mut own.others
            }
            .push(index);
        }
    }
    for draft in drafts {
        let member = group.members.iter().find_map(|((server, _), _, _)| {
            let server_of = &world.servers[*server];
            let id = draft
                .project
                .as_ref()
                .filter(|_| server_of.key == draft.server)?;
            Some((*server, &**server_of.chats.projects.get(id)?))
        });
        if let Some((server, project)) = member {
            let path = match &draft.place {
                DraftPlace::Worktree(path) => path,
                _ => &project.workspace_root,
            };
            found.at(world, server, project, path).drafts.push(draft);
        }
    }
    if !group.archived && !found.all.iter().any(Workspace::is_primary) {
        let lead = (group.members.iter()).find(|(_, member, _)| std::ptr::eq(*member, group.lead));
        if let Some(((server, _), project, _)) = lead.or(group.members.first()) {
            found.at(world, *server, project, &project.workspace_root);
        }
    }
    let mut all = found.all;
    let parents = parents(world, &all);
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by_key(|&at| {
        let workspace = &all[at];
        (
            workspace.threads.pinned.is_empty(),
            !workspace.is_primary(),
            arranged.get(&*workspace.key).map_or(0, |place| place + 1),
        )
    });
    for workspace in &mut all {
        workspace.threads.gather(world);
    }
    let mut roots: Vec<Workspace> = Vec::with_capacity(all.len());
    let mut place = vec![0; all.len()];
    let mut all: Vec<Option<Workspace>> = all.into_iter().map(Some).collect();
    for &at in order.iter().filter(|at| parents[**at].is_none()) {
        place[at] = roots.len();
        roots.extend(all[at].take());
    }
    for at in order {
        if let Some(parent) = parents[at] {
            roots[place[parent]].children.extend(all[at].take());
        }
    }
    roots
}

/// The workspace below which each one stands: that of the thread that started the one it was made
/// for. Of several one above the other it is the uppermost.
fn parents(world: &World, all: &[Workspace]) -> Vec<Option<usize>> {
    let mut leads_at: HashMap<&str, usize> = HashMap::new();
    for (at, workspace) in all.iter().enumerate() {
        for index in workspace.threads.all() {
            let thread = &world.threads[index];
            if let Some(group) = thread.group.filter(|_| leads(thread)) {
                leads_at.insert(&group.id, at);
            }
        }
    }
    if leads_at.is_empty() {
        return vec![None; all.len()];
    }
    let above: Vec<Option<usize>> = (all.iter().enumerate())
        .map(|(at, workspace)| {
            if workspace.is_primary() {
                return None;
            }
            let group = world.threads[workspace.maker(world)?].group?;
            leads_at
                .get(group.id.as_str())
                .copied()
                .filter(|parent| *parent != at)
        })
        .collect();
    let uppermost = |from: usize| {
        let mut top = from;
        for _ in 0..all.len() {
            match above[top] {
                Some(next) => top = next,
                None => return Some(top),
            }
        }
        // They started each other: nobody is above.
        None
    };
    (0..all.len())
        .map(|at| uppermost(at).filter(|top| *top != at))
        .collect()
}
