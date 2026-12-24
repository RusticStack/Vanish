//! All threads of all servers, with what depends on more than one of them: which have a row, what
//! their children ask, and what runs for them elsewhere (`threadShell.ts`, `threadTagFilter.ts`).

use std::collections::{BTreeSet, HashSet};

use crate::contracts::{
    OrchestrationV2PendingRuntimeRequestSummaryKind as RequestKind,
    OrchestrationV2ShellThreadStatus as Status, OrchestrationV2ThreadHandoff as Handoff,
};
use crate::{ChatKey, Phase, ServerKey, ServerSnapshot, SyncStatus, ThreadShell};

use super::model::Millis;
use super::thread::{ChildRequest, Thread, millis};

/// A thread by its place in [`World::threads`].
pub(crate) type Index = usize;

/// A request on its way up to the threads above. What ranks higher replaces what is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Asks {
    Input,
    /// Only the user can answer it, not the agent above.
    UserOnlyInput,
    Approval,
}

pub(crate) struct World<'a> {
    pub servers: &'a [ServerSnapshot],
    pub threads: Vec<Thread<'a>>,
    /// Where each server's threads begin.
    starts: Vec<Index>,
}

/// Whether a thread is out of sight by its tags, or its copy elsewhere shows instead.
pub fn is_hidden(server: &ServerSnapshot, thread: &str) -> bool {
    let world = World::new(std::slice::from_ref(server));
    world
        .on(0, thread)
        .is_some_and(|index| !world.threads[index].visible)
}

impl<'a> World<'a> {
    pub fn new(servers: &'a [ServerSnapshot]) -> Self {
        let mut threads = Vec::with_capacity(
            servers
                .iter()
                .map(|server| server.chats.threads.len())
                .sum(),
        );
        let mut starts = Vec::with_capacity(servers.len());
        for (at, server) in servers.iter().enumerate() {
            starts.push(threads.len());
            let groups = server
                .config
                .as_ref()
                .is_some_and(|config| config.settings.thread_groups_enabled);
            let phase = server.connection.phase;
            threads.extend(
                (server.chats.threads.values()).map(|shell| Thread::new(shell, at, phase, groups)),
            );
        }
        let mut world = Self {
            servers,
            threads,
            starts,
        };
        world.roll_up_requests();
        world.mark_remote_work();
        world.mark_listed();
        world
    }

    /// The threads with a row of their own in a list of those that `takes` lets in. What a moved
    /// thread left behind has one only while that list does not show where the conversation goes
    /// on.
    pub fn listed(
        &self,
        takes: impl Fn(&Thread<'a>) -> bool,
    ) -> impl Iterator<Item = (Index, &Thread<'a>)> {
        let shows = move |thread: &Thread<'a>| thread.listed && takes(thread);
        self.threads.iter().enumerate().filter(move |(_, thread)| {
            shows(thread) && !thread.moved_to.is_some_and(|to| shows(&self.threads[to]))
        })
    }

    /// The threads a tag or a move does not hide, also those without a row.
    pub fn visible(&self) -> impl Iterator<Item = &Thread<'a>> {
        self.threads.iter().filter(|thread| thread.visible)
    }

    pub fn find(&self, chat: &ChatKey) -> Option<Index> {
        let server = self
            .servers
            .iter()
            .position(|server| server.key == chat.server)?;
        self.on(server, &chat.thread)
    }

    pub fn key(&self, index: Index) -> ChatKey {
        let server = self.threads[index].server;
        let place = index - self.starts[server];
        let snapshot = &self.servers[server];
        let thread = snapshot.chats.threads.get_index(place).map_or_else(
            || self.threads[index].shell.id.as_str().into(),
            |(id, _)| id.clone(),
        );
        ChatKey {
            server: snapshot.key.clone(),
            thread,
        }
    }

    /// A thread by its id on one server.
    fn on(&self, server: usize, thread: &str) -> Option<Index> {
        let place = self.servers[server].chats.threads.get_index_of(thread)?;
        Some(self.starts[server] + place)
    }

    /// The server that calls itself `environment`; unknown until its config arrived.
    fn server_of(&self, environment: &str) -> Option<usize> {
        self.servers.iter().position(|server| {
            server
                .config
                .as_ref()
                .is_some_and(|config| config.environment.environment_id.as_str() == environment)
        })
    }

    fn parent(&self, thread: &Thread) -> Option<Index> {
        let parent = thread.shell.lineage.parent_thread_id.as_ref()?;
        self.on(thread.server, parent.as_str())
    }

    /// The server and the thread that gave out this task.
    fn delegator(&self, thread: &Thread) -> Option<(usize, Option<Index>)> {
        let from = thread.shell.delegated_from.as_ref()?;
        let server = self.server_of(from.environment_id.as_str())?;
        Some((server, self.on(server, from.thread_id.as_str())))
    }

    /// Flags the threads above a child that asks, up its chain of subagents and side chats.
    fn roll_up_requests(&mut self) {
        let mut requests: Vec<Option<Asks>> = vec![None; self.threads.len()];
        let mut delegated: Vec<(Index, Index)> = Vec::new();
        for (index, thread) in self.threads.iter().enumerate() {
            if thread.shell.delegated_from.is_some()
                && let Some((server, Some(parent))) = self.delegator(thread)
                && server != thread.server
            {
                delegated.push((index, parent));
            }
            if thread.is_side_chat() {
                let request = open_request(thread).or(waits(thread)).map(present);
                if let (Some(parent), Some(request)) = (self.parent(thread), request) {
                    requests[parent] = requests[parent].max(Some(request));
                }
                continue;
            }
            if !thread.is_subagent() {
                continue;
            }
            let Some(request) = rolled_up(thread) else {
                continue;
            };
            let Some(parent) = self.parent(thread) else {
                continue;
            };
            let asked_at = thread
                .shell
                .pending_runtime_request
                .as_ref()
                .map(|request| request.created_at.epoch_millis());
            if request == Asks::Input
                && asked_at.is_some_and(|at| wake_is_pending(&self.threads[parent], at))
            {
                continue;
            }
            self.flag(&mut requests, parent, request, Some(index));
        }
        // A task on another server may itself pass on what its own children ask, so each pass
        // settles one more server of a chain.
        let mut changed = !delegated.is_empty();
        while changed {
            changed = false;
            for (task, parent) in &delegated {
                let request = requests[*task].max(rolled_up(&self.threads[*task]));
                if let Some(request) = request {
                    changed |= self.flag(&mut requests, *parent, request, None);
                }
            }
        }
        for (thread, request) in self.threads.iter_mut().zip(requests) {
            thread.child_request = request.map(|request| match request {
                Asks::Input | Asks::UserOnlyInput => ChildRequest::Input,
                Asks::Approval => ChildRequest::Approval,
            });
        }
    }

    fn flag(
        &self,
        requests: &mut [Option<Asks>],
        first: Index,
        request: Asks,
        child: Option<Index>,
    ) -> bool {
        let mut seen: Vec<Index> = child.into_iter().collect();
        let mut next = Some(first);
        let mut changed = false;
        while let Some(index) = next
            && !seen.contains(&index)
        {
            seen.push(index);
            let thread = &self.threads[index];
            // An agent at work can answer its child's question; an idle one needs the user.
            if request == Asks::Input && is_child_live(thread) {
                break;
            }
            if requests[index] < Some(request) {
                requests[index] = Some(request);
                changed = true;
            }
            next = (thread.is_subagent() || thread.is_side_chat())
                .then(|| self.parent(thread))
                .flatten();
        }
        changed
    }

    /// Marks threads whose task on another connected server is at work.
    fn mark_remote_work(&mut self) {
        let parents: Vec<Index> = self
            .threads
            .iter()
            .filter(|task| {
                task.shell.delegated_from.is_some()
                    && task.phase == Phase::Connected
                    && task.shell.archived_at.is_none()
                    && task.is_active()
                    && task.shell.blocked_on_thread_wait != Some(true)
            })
            .filter_map(|task| match self.delegator(task)? {
                (server, Some(parent)) if server != task.server => Some(parent),
                _ => None,
            })
            .collect();
        for parent in parents {
            let thread = &mut self.threads[parent];
            // Its own work, wait or failure says more.
            thread.remote_working = !thread.is_active()
                && !matches!(thread.runtime, Some(Status::Idle | Status::Failed));
        }
    }

    fn mark_listed(&mut self) {
        let mut visible = vec![true; self.threads.len()];
        for index in self.hidden_by_tags() {
            visible[index] = false;
        }
        let mut moved_to = vec![None; self.threads.len()];
        for (index, thread) in self.threads.iter().enumerate() {
            let Some(Handoff::Departed(moved)) = &thread.shell.handoff else {
                continue;
            };
            let Some(server) = self.server_of(moved.environment_id.as_str()) else {
                continue;
            };
            match self.on(server, moved.thread_id.as_str()) {
                Some(copy) => moved_to[index] = Some(copy),
                // Gone there, so what is left here has nothing to say either.
                None if self.servers[server].chats.status == SyncStatus::Live => {
                    visible[index] = false;
                }
                None => {}
            }
        }
        let listed: Vec<bool> = self
            .threads
            .iter()
            .zip(&visible)
            .map(|(thread, visible)| {
                *visible
                    && thread.shell.archived_at.is_none()
                    && thread.has_own_row()
                    && !self.is_under_delegator(thread)
            })
            .collect();
        for (index, thread) in self.threads.iter_mut().enumerate() {
            thread.listed = listed[index];
            thread.visible = visible[index];
            thread.moved_to = moved_to[index];
        }
    }

    /// A task shows under the thread that gave it out, while that one is there and not archived.
    fn is_under_delegator(&self, thread: &Thread) -> bool {
        matches!(
            self.delegator(thread),
            Some((_, Some(parent))) if self.threads[parent].shell.archived_at.is_none()
        )
    }

    fn hidden_by_tags(&self) -> HashSet<Index> {
        let tags: Vec<Vec<&str>> = self
            .servers
            .iter()
            .map(|server| match &server.config {
                Some(config) if config.settings.hide_tagged_threads => config
                    .settings
                    .hidden_thread_tags
                    .iter()
                    .map(|tag| tag.trim())
                    .filter(|tag| !tag.is_empty())
                    .collect(),
                _ => Vec::new(),
            })
            .collect();
        if tags.iter().all(Vec::is_empty) {
            return HashSet::new();
        }
        let mut known: Vec<Option<bool>> = vec![None; self.threads.len()];
        for start in 0..self.threads.len() {
            let mut chain = Vec::new();
            let mut index = start;
            let hidden = loop {
                if let Some(hidden) = known[index] {
                    break hidden;
                }
                // A thread met again on the way up ends the search: a broken circle stays visible.
                known[index] = Some(false);
                chain.push(index);
                let thread = &self.threads[index];
                let above =
                    if thread.has_own_row() || thread.shell.lineage.parent_thread_id.is_none() {
                        let from = thread.shell.delegated_from.as_ref();
                        from.map(|_| self.delegator(thread).and_then(|(_, parent)| parent))
                    } else {
                        Some(self.parent(thread))
                    };
                match above {
                    Some(Some(parent)) => index = parent,
                    // Its parent is not here to ask, so it stays out of sight.
                    Some(None) => break true,
                    None => {
                        break thread.shell.tags.as_ref().is_some_and(|own| {
                            own.0
                                .iter()
                                .any(|tag| tags[thread.server].contains(&tag.as_str()))
                        });
                    }
                }
            };
            for index in chain {
                known[index] = Some(hidden);
            }
        }
        known
            .into_iter()
            .enumerate()
            .filter_map(|(index, hidden)| (hidden == Some(true)).then_some(index))
            .collect()
    }

    /// The row that stands for a chat: its own, or that of the nearest thread above it. A chain
    /// that breaks off leads back to the chat itself.
    pub fn row_of(&self, chat: &ChatKey, hidden: &BTreeSet<ServerKey>) -> Option<Index> {
        let is_there = |index: &Index| {
            let thread = &self.threads[*index];
            thread.visible && !hidden.contains(&self.servers[thread.server].key)
        };
        let start = self.find(chat).filter(is_there)?;
        let mut index = start;
        let mut seen = HashSet::new();
        loop {
            let thread = &self.threads[index];
            let above = if thread.has_own_row() {
                match self.delegator(thread) {
                    Some((_, Some(parent)))
                        if is_there(&parent)
                            && self.threads[parent].shell.archived_at.is_none() =>
                    {
                        Some(parent)
                    }
                    _ => return Some(index),
                }
            } else {
                self.parent(thread).filter(is_there)
            };
            match above {
                Some(parent) if seen.insert(index) => index = parent,
                _ => return Some(start),
            }
        }
    }
}

/// Whether the conversation went on on another server, and this is what it left behind.
pub(crate) fn has_departed(shell: &ThreadShell) -> bool {
    matches!(shell.handoff, Some(Handoff::Departed(_)))
}

/// Whether a child still works, so that the thread above waits for it.
fn is_child_live(thread: &Thread) -> bool {
    match thread.shell.activity_run_status {
        Some(status) => status.is_some(),
        None => matches!(
            thread.shell.status,
            Status::Preparing | Status::Starting | Status::Running | Status::Waiting
        ),
    }
}

fn open_request(thread: &Thread) -> Option<ChildRequest> {
    match thread.shell.pending_runtime_request.as_ref()?.kind {
        RequestKind::AuthRefresh => None,
        RequestKind::UserInput => Some(ChildRequest::Input),
        _ => Some(ChildRequest::Approval),
    }
}

fn waits(thread: &Thread) -> Option<ChildRequest> {
    thread.waits_on_user.then_some(ChildRequest::Input)
}

fn present(request: ChildRequest) -> Asks {
    match request {
        ChildRequest::Input => Asks::Input,
        ChildRequest::Approval => Asks::Approval,
    }
}

/// What a subagent or a task asks the thread above.
fn rolled_up(thread: &Thread) -> Option<Asks> {
    if (!thread.is_subagent() && thread.shell.delegated_from.is_none())
        || thread.is_native_subagent()
    {
        return None;
    }
    let user_only = thread
        .shell
        .pending_runtime_request
        .as_ref()
        .is_some_and(|request| request.user_only == Some(true));
    let request = (is_child_live(thread) || user_only)
        .then(|| open_request(thread))
        .flatten()
        .or(waits(thread))?;
    Some(match request {
        ChildRequest::Input if user_only || thread.waits_on_user => Asks::UserOnlyInput,
        request => present(request),
    })
}

/// The server wakes an idle agent for its child's question a moment later. Until a run asked for
/// after the question, or a stop after it, the agent is still about to answer.
fn wake_is_pending(parent: &Thread, asked_at: Millis) -> bool {
    let shell = parent.shell;
    let after = |at| millis(at).is_some_and(|at| at >= asked_at);
    shell.status == Status::Queued
        || !(after(shell.latest_run_requested_at.flatten())
            || (matches!(shell.status, Status::Interrupted | Status::Cancelled)
                && after(shell.latest_run_completed_at.flatten())))
}
