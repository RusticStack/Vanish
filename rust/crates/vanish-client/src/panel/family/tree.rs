//! Which agent hangs below which in the tab Subagents, and in what order.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use vanish_contracts::{
    OrchestrationV2AppThreadForkedFrom as ForkedFrom, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2SubagentOrigin as Origin,
};

use super::Unlisted;
use super::progress::{
    Kept, Progress, chat_status, is_active, is_agent_chat, latest_by_chat, touched,
};
use super::workflow::{Member, Workflow};
use crate::chat::{ChatData, Subagent};
use crate::composer::active_run;
use crate::{ServerSnapshot, ThreadShell};

/// So many finished agents of the latest turn come before older ones.
const FOCUSED: usize = 8;

/// An agent the chat itself knows of.
struct Entry<'a> {
    chat: Option<&'a str>,
    agent: Option<&'a Subagent>,
    /// What an agent it started names as its parent.
    node: Option<&'a str>,
}

/// An agent with those it started.
pub(super) struct Node<'a> {
    pub key: String,
    pub chat: Option<&'a str>,
    pub shell: Option<&'a ThreadShell>,
    pub agent: Option<&'a Subagent>,
    pub progress: Progress<'a>,
    /// It or an agent below it works.
    pub is_busy: bool,
    /// When something last happened to it.
    at: i64,
    pub children: Vec<Node<'a>>,
}

impl Node<'_> {
    fn order(&self) -> (Reverse<bool>, Reverse<i64>, &str) {
        (Reverse(self.is_busy), Reverse(self.at), &self.key)
    }

    pub fn walk<'n>(&'n self, visit: &mut impl FnMut(&'n Self)) {
        visit(self);
        for child in &self.children {
            child.walk(visit);
        }
    }
}

pub(super) fn sort(nodes: &mut [Node]) {
    nodes.sort_by(|left, right| left.order().cmp(&right.order()));
}

fn key(chat: Option<&str>, agent: Option<&Subagent>) -> String {
    match (chat, agent) {
        (Some(chat), _) => format!("thread:{chat}"),
        (None, Some(agent)) => format!("subagent:{}", agent.id.as_str()),
        (None, None) => String::new(),
    }
}

/// The chats of agents below a chat, at any depth.
pub(super) struct Chats<'a> {
    top: &'a str,
    pub by_id: HashMap<&'a str, &'a ThreadShell>,
    by_parent: HashMap<&'a str, Vec<&'a ThreadShell>>,
}

impl<'a> Chats<'a> {
    pub fn new(server: &'a ServerSnapshot, top: &'a str, unlisted: &'a Unlisted) -> Self {
        let threads = &server.chats.threads;
        let read = unlisted.family.iter().flatten();
        let read = read.filter(|(id, _)| !threads.contains_key(*id));
        let all = threads.values().map(|chat| &**chat);
        let mut by_parent: HashMap<&str, Vec<&ThreadShell>> = HashMap::new();
        for chat in all.chain(read.map(|(_, chat)| chat)) {
            if is_agent_chat(chat)
                && let Some(parent) = &chat.lineage.parent_thread_id
                && *parent != chat.id
            {
                by_parent.entry(parent.as_str()).or_default().push(chat);
            }
        }
        let mut by_id = HashMap::new();
        let mut queue = vec![top];
        while let Some(parent) = queue.pop() {
            for chat in by_parent.get(parent).into_iter().flatten() {
                let id = chat.id.as_str();
                if id != top && by_id.insert(id, *chat).is_none() {
                    queue.push(id);
                }
            }
        }
        Self {
            top,
            by_id,
            by_parent,
        }
    }

    /// The agents whose chats hang below `parent`. Cheap to keep while the tree is built.
    fn below(&self, parent: &str) -> Vec<&'a ThreadShell> {
        if parent != self.top && !self.by_id.contains_key(parent) {
            return Vec::new();
        }
        self.by_parent.get(parent).cloned().unwrap_or_default()
    }

    /// Chats that work, and those above them.
    fn busy(&self) -> HashSet<&'a str> {
        let mut busy = HashSet::new();
        for chat in self
            .by_id
            .values()
            .filter(|chat| is_active(chat_status(chat)))
        {
            let mut next = Some(*chat);
            while let Some(chat) = next.filter(|chat| busy.insert(chat.id.as_str())) {
                let parent = chat.lineage.parent_thread_id.as_ref();
                next = parent.and_then(|parent| self.by_id.get(parent.as_str()).copied());
            }
        }
        busy
    }
}

/// The turn whose agents come first: the one that runs, or the last that started agents.
pub(super) fn focused_run<'a>(chat: &'a ChatData, agents: &[&'a Subagent]) -> Option<&'a str> {
    let runs: HashSet<&str> = agents
        .iter()
        .filter_map(|agent| Some(agent.run_id.as_ref()?.as_str()))
        .collect();
    let active = active_run(chat).filter(|run| runs.contains(run.id.as_str()));
    let started = || {
        let started = chat.runs.values().filter(|run| {
            run.started_at.is_some()
                && run.status != RunStatus::RolledBack
                && runs.contains(run.id.as_str())
        });
        started.max_by_key(|run| run.ordinal).map(|run| &**run)
    };
    if let Some(run) = active.or_else(started) {
        return Some(run.id.as_str());
    }
    let newest = agents.iter().rev().max_by_key(|agent| agent.updated_at);
    newest?.run_id.as_ref().map(|run| run.as_str())
}

/// The agents of a chat, each at the place where its row goes.
pub(super) struct Tree<'a> {
    chats: Chats<'a>,
    workflows: HashMap<&'a str, Workflow<'a>>,
    entries: Vec<Entry<'a>>,
    /// Entries by the node of the agent that started them.
    started_by: HashMap<&'a str, Vec<usize>>,
    /// Chats that have their place already.
    seen: HashSet<&'a str>,
    placed: HashSet<usize>,
}

impl<'a> Tree<'a> {
    pub fn new(chats: Chats<'a>, kept: &Kept<'a>, is_complete: bool) -> Self {
        let latest = latest_by_chat(kept.agents.iter().copied());
        // An archived or deleted chat leaves the list while the record of its agent stays. One that
        // works is there: its record can come before its chat.
        let gone: HashSet<&str> = latest
            .iter()
            .filter(|(chat, agent)| {
                is_complete && !is_active(agent.status) && !chats.by_id.contains_key(**chat)
            })
            .map(|(chat, _)| *chat)
            .collect();
        let without_chat = kept.agents.iter().copied();
        let without_chat = without_chat.filter(|agent| agent.child_thread_id.is_none());
        let shown = latest.iter().filter(|(chat, _)| !gone.contains(*chat));
        let shown: Vec<(Option<&str>, &Subagent)> = shown
            .map(|(chat, agent)| (Some(*chat), *agent))
            .chain(without_chat.map(|agent| (None, agent)))
            .collect();
        let workflows: HashMap<&str, Workflow> = shown
            .iter()
            .filter_map(|(_, agent)| {
                let workflow = Workflow::new(agent, |chat| !gone.contains(chat))?;
                Some((agent.id.as_str(), workflow))
            })
            .collect();
        let mut seen: HashSet<&str> = workflows
            .values()
            .flat_map(Workflow::members)
            .filter_map(Member::chat)
            .collect();
        seen.insert(chats.top);

        let mut entries: Vec<Entry> = shown
            .into_iter()
            .filter(|(chat, _)| chat.is_none_or(|chat| !seen.contains(chat)))
            .map(|(chat, agent)| Entry {
                chat,
                agent: Some(agent),
                node: Some(agent.id.as_str()),
            })
            .collect();
        for chat in chats.below(chats.top) {
            let id = chat.id.as_str();
            if !seen.contains(id) && !latest.contains_key(id) && !kept.undone.contains(id) {
                entries.push(Entry {
                    chat: Some(id),
                    agent: None,
                    node: match chat.forked_from.as_ref().and_then(Option::as_ref) {
                        Some(ForkedFrom::Node(from)) => Some(from.node_id.as_str()),
                        _ => None,
                    },
                });
            }
        }
        let nodes: HashSet<&str> = entries.iter().filter_map(|entry| entry.node).collect();
        let mut started_by: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, entry) in entries.iter().enumerate() {
            // The agent program's own agents hang below the agent that started them, whatever the
            // chats say.
            if let Some(agent) = entry.agent
                && agent.origin == Origin::ProviderNative
                && let Some(parent) = nodes.get(agent.parent_node_id.as_str())
            {
                started_by.entry(*parent).or_default().push(index);
            }
        }
        Self {
            chats,
            workflows,
            entries,
            started_by,
            seen,
            placed: HashSet::new(),
        }
    }

    fn started_by(&self, node: Option<&str>) -> Vec<usize> {
        let entries = node.and_then(|node| self.started_by.get(node));
        entries.cloned().unwrap_or_default()
    }

    /// The entries that no other entry leads to.
    fn roots(&self) -> Vec<usize> {
        let nested: HashSet<usize> = self.started_by.values().flatten().copied().collect();
        let all = 0..self.entries.len();
        let (mut roots, others): (Vec<usize>, Vec<usize>) =
            all.partition(|index| !nested.contains(index));
        let mut reached: HashSet<usize> = HashSet::new();
        let mut queue = roots.clone();
        while let Some(index) = queue.pop() {
            for below in self.started_by(self.entries[index].node) {
                if reached.insert(below) {
                    queue.push(below);
                }
            }
        }
        // Agents that name each other as their parents.
        roots.extend(others.into_iter().filter(|index| !reached.contains(index)));
        roots
    }

    fn is_busy(&self, index: usize, busy: &HashSet<&str>, seen: &mut HashSet<usize>) -> bool {
        if !seen.insert(index) {
            return false;
        }
        let entry = &self.entries[index];
        let is_chat_busy = |chat: Option<&str>| chat.is_some_and(|chat| busy.contains(chat));
        let workflow = entry
            .agent
            .and_then(|agent| self.workflows.get(agent.id.as_str()));
        entry.agent.is_some_and(|agent| is_active(agent.status))
            || is_chat_busy(entry.chat)
            || workflow.is_some_and(|workflow| {
                workflow.members().any(|member| is_chat_busy(member.chat()))
            })
            || self
                .started_by(entry.node)
                .into_iter()
                .any(|below| self.is_busy(below, busy, seen))
    }

    /// The entries at the top, in the order in which they claim the agents below them.
    pub fn claims(&self, focus: Option<&str>) -> Vec<usize> {
        let busy = self.chats.busy();
        let mut claims: Vec<_> = self
            .roots()
            .into_iter()
            .map(|index| {
                let entry = &self.entries[index];
                let recorded = entry.agent.map(|agent| Progress::new(agent, None));
                let shell = entry
                    .chat
                    .and_then(|chat| self.chats.by_id.get(chat).copied());
                let is_busy = self.is_busy(index, &busy, &mut HashSet::new());
                (
                    Reverse(is_busy),
                    Reverse(last_change(recorded.as_ref(), shell)),
                    key(entry.chat, entry.agent),
                    index,
                )
            })
            .collect();
        claims.sort();
        let is_focused = |index: usize| {
            let Some(focus) = focus else {
                return true;
            };
            self.entries[index].agent.is_some_and(|agent| {
                let run = agent.run_id.as_ref();
                run.map_or(agent.workflow.is_some(), |run| run.as_str() == focus)
            })
        };
        let mut room = FOCUSED;
        let (first, later): (Vec<_>, Vec<_>) =
            claims
                .into_iter()
                .partition(|(Reverse(is_busy), _, _, index)| {
                    let takes_room = !is_busy && room > 0 && is_focused(*index);
                    room -= usize::from(takes_room);
                    *is_busy || takes_room
                });
        let order = first.into_iter().chain(later);
        order.map(|(_, _, _, index)| index).collect()
    }

    /// The row of an entry with all below it, unless it has its place already.
    pub fn place(&mut self, index: usize) -> Option<Node<'a>> {
        let entry = &self.entries[index];
        let (chat, agent, node) = (entry.chat, entry.agent, entry.node);
        let is_seen = chat.is_some_and(|chat| self.seen.contains(chat));
        if is_seen || !self.placed.insert(index) {
            return None;
        }
        Some(self.grow(chat, agent, node))
    }

    fn grow(
        &mut self,
        chat: Option<&'a str>,
        agent: Option<&'a Subagent>,
        node: Option<&str>,
    ) -> Node<'a> {
        self.seen.extend(chat);
        let shell = chat.and_then(|chat| self.chats.by_id.get(chat).copied());
        let recorded = agent.map(|agent| Progress::new(agent, shell));
        let mut children: Vec<Node> = Vec::new();
        for below in self.started_by(node) {
            children.extend(self.place(below));
        }
        if let Some(chat) = chat {
            children.extend(self.grow_below(chat));
        }
        sort(&mut children);
        let progress = recorded.or_else(|| shell.map(Progress::of_chat));
        let progress = progress.unwrap_or(Progress::IDLE);
        let is_active = is_active(progress.status);
        Node {
            key: key(chat, agent),
            chat,
            shell,
            agent,
            is_busy: is_active || children.iter().any(|child| child.is_busy),
            at: last_change(Some(&progress), shell),
            progress,
            children,
        }
    }

    /// The agents whose chats hang below a chat and have no place yet.
    pub fn grow_below(&mut self, chat: &str) -> Vec<Node<'a>> {
        let mut nodes = Vec::new();
        for below in self.chats.below(chat) {
            let id = below.id.as_str();
            if !self.seen.contains(id) {
                nodes.push(self.grow(Some(id), None, None));
            }
        }
        nodes
    }

    /// Whether a member of a workflow works in its own chat, also when the workflow has ended.
    pub fn has_busy_member(&self, workflow: &Workflow) -> bool {
        workflow.members().any(|member| {
            let chat = member.chat().and_then(|chat| self.chats.by_id.get(chat));
            chat.is_some_and(|chat| is_active(chat_status(chat)))
        })
    }

    pub fn workflow(&self, node: &Node) -> Option<&Workflow<'a>> {
        self.workflows.get(node.agent?.id.as_str())
    }
}

/// When something last happened to an agent, as far as its row sorts by it.
fn last_change(progress: Option<&Progress>, shell: Option<&ThreadShell>) -> i64 {
    let recorded = progress.map(|progress| {
        let (started, ended) = (progress.started, progress.ended);
        progress
            .updated
            .max(started.unwrap_or(0))
            .max(ended.unwrap_or(0))
    });
    let shell = shell.map(|chat| touched(chat).max(chat.created_at.epoch_millis()));
    recorded.max(shell).unwrap_or(0)
}
