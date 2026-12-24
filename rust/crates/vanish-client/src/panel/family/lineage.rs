//! The sections Lineage and Side chats of the thread panel.

use std::cmp::Reverse;
use std::collections::HashSet;

use indexmap::IndexMap;
use indexmap::map::Entry;
use vanish_contracts::{
    OrchestrationV2AppThreadForkedFrom as ForkedFrom, OrchestrationV2AppThreadLineage as Lineage,
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2ContextTransferStatus as TransferStatus,
    OrchestrationV2ContextTransferType as TransferType,
    OrchestrationV2ProviderSessionStatus as SessionStatus, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2SubagentOrigin as Origin, OrchestrationV2TurnItemStatus as Status,
};

use super::card::{Around, Asked};
use super::progress::{
    Kept, Progress, activity, chat_word, is_active, is_agent_chat, label, latest_by_chat, tone,
};
use super::stop::stop_alone;
use super::text::{agent_title, card_preview, prompt_title};
use super::workflow::{Below, Member, Workflow};
use super::{
    Card, Kind, MergeBack, Missing, PREVIOUS, Related, Relation, Row, Stop, Toggled, Unlisted,
    is_parked,
};
use crate::chat::{ChatData, Subagent};
use crate::composer::session;
use crate::{ServerSnapshot, ThreadShell};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tie {
    Fork,
    Agent,
    Transfer,
}

impl Tie {
    fn new(lineage: &Lineage) -> Self {
        match lineage.relationship_to_parent {
            Some(Relationship::Subagent) => Self::Agent,
            _ => Self::Fork,
        }
    }
}

/// How a chat is tied to the one on screen.
#[derive(Debug, Clone, Copy)]
struct Bond {
    tie: Tie,
    /// The other chat is the source and the one on screen the target.
    is_source: bool,
    /// What the target does, in the server's word.
    status: Option<&'static str>,
}

impl Bond {
    fn is_parent(self) -> bool {
        self.tie != Tie::Transfer && self.is_source
    }
}

/// The chats beside the one on screen, by id.
#[derive(Default)]
struct Bonds<'a>(IndexMap<&'a str, Bond>);

impl<'a> Bonds<'a> {
    /// The first bond of a chat counts; the same one said again brings a newer status.
    fn add(&mut self, id: &'a str, bond: Bond) {
        match self.0.entry(id) {
            Entry::Vacant(entry) => {
                entry.insert(bond);
            }
            Entry::Occupied(mut entry) => {
                let first = entry.get_mut();
                if (first.tie, first.is_source) == (bond.tie, bond.is_source) {
                    first.status = bond.status;
                }
            }
        }
    }
}

/// The chat another one came from.
fn origin<'a>(forked_from: Option<&'a ForkedFrom>, lineage: &'a Lineage) -> Option<&'a str> {
    let forked = match forked_from {
        Some(ForkedFrom::Run(from)) => Some(&from.thread_id),
        _ => None,
    };
    let parent = forked.or(lineage.parent_thread_id.as_ref());
    parent.map(|id| id.as_str())
}

/// What an agent does, as its own chat knows it when that has had a turn.
fn agent_word(agent: &Subagent, chat: Option<&ThreadShell>) -> &'static str {
    let shown = if is_parked(agent) {
        Status::Waiting
    } else {
        agent.status
    };
    match chat {
        Some(chat) if activity(chat).is_some() => chat_word(chat),
        Some(chat) if chat.latest_run_id.is_some() && !is_active(agent.status) => {
            chat.status.as_str()
        }
        _ => shown.as_str(),
    }
}

/// A chat beside the one on screen, with what is known of it.
struct Relative<'a> {
    id: &'a str,
    bond: Bond,
    listed: Option<&'a ThreadShell>,
    /// The task it works on for the chat on screen.
    agent: Option<&'a Subagent>,
    workflow: Option<Workflow<'a>>,
}

impl Relative<'_> {
    fn status(&self) -> Option<&'static str> {
        match (&self.workflow, self.agent) {
            (Some(_), Some(agent)) => Some(agent.status.as_str()),
            // Taking back the turn of an agent stops the agent.
            _ if self.bond.tie == Tie::Agent && self.bond.status == Some("rolled_back") => {
                Some("interrupted")
            }
            _ => self.bond.status,
        }
    }

    fn is_side_chat(&self) -> bool {
        let is_side = |chat: &ThreadShell| chat.lineage.side_chat == Some(true);
        !self.bond.is_parent() && self.listed.is_some_and(is_side)
    }

    fn relation(&self) -> Relation {
        match (self.bond.tie, self.bond.is_parent()) {
            (Tie::Agent, true) => Relation::ParentAgent,
            (_, true) => Relation::Parent,
            _ if self.is_side_chat() => Relation::SideChat,
            (Tie::Agent, _) => Relation::Agent,
            (Tie::Fork, _) => Relation::Fork,
            (Tie::Transfer, _) => Relation::Transfer,
        }
    }

    /// The chat of an agent that Vanish started is not in the list.
    fn is_omitted(&self) -> bool {
        let is_own = |agent: &Subagent| agent.origin == Origin::AppOwned;
        self.listed.is_none() && self.agent.is_some_and(is_own)
    }

    fn needs_title(&self) -> bool {
        let is_named = |agent: &Subagent| match &agent.title {
            Some(title) => !title.is_empty(),
            None => !agent.prompt.is_empty(),
        };
        self.listed.is_none() && !self.agent.is_some_and(is_named)
    }
}

/// A status after which an agent does nothing more by itself.
fn is_finished(status: Option<&str>) -> bool {
    matches!(
        status,
        Some("completed" | "failed" | "cancelled" | "interrupted" | "idle")
    )
}

fn merge_back(server: &ServerSnapshot, chat: &ChatData) -> Option<MergeBack> {
    let lineage = &chat.thread.lineage;
    if lineage.relationship_to_parent != Some(Relationship::Fork) {
        return None;
    }
    let target = origin(chat.thread.forked_from.as_ref(), lineage)?;
    let runs = || chat.runs.values();
    let last = runs()
        .filter(|run| matches!(run.status, RunStatus::Waiting | RunStatus::Completed))
        .max_by_key(|run| run.ordinal);
    let is_complete = |ordinal: u64| {
        !runs().any(|run| {
            run.ordinal > ordinal
                && matches!(
                    run.status,
                    RunStatus::Preparing | RunStatus::Starting | RunStatus::Running
                )
        })
    };
    Some(MergeBack {
        target: target.into(),
        title: server
            .chats
            .threads
            .get(target)
            .map(|target| target.title.clone()),
        run: last
            .filter(|run| is_complete(run.ordinal))
            .map(|run| run.id.as_str().into()),
    })
}

/// Whether the tab Subagents has a row to show.
enum Presence {
    No,
    Yes,
    /// Only agents whose chats may be archived or deleted.
    Unsure,
}

fn presence(
    server: &ServerSnapshot,
    thread: &str,
    chat: Option<&ChatData>,
    unlisted: &Unlisted,
    listed: &[&str],
) -> Presence {
    let find = |id: &str| {
        let listed = server.chats.threads.get(id).map(|chat| &**chat);
        listed.or_else(|| unlisted.family.as_ref()?.get(id))
    };
    let is_below = |id: &str| {
        let mut seen = HashSet::new();
        let mut next = find(id);
        while let Some(chat) = next.filter(|chat| is_agent_chat(chat) && seen.insert(&chat.id)) {
            let parent = chat.lineage.parent_thread_id.as_ref();
            if parent.is_some_and(|parent| parent.as_str() == thread) {
                return true;
            }
            next = parent.and_then(|parent| find(parent.as_str()));
        }
        false
    };
    let kept = Kept::new(chat);
    let read = unlisted.family.iter().flatten().filter(|(_, chat)| {
        let parent = chat.lineage.parent_thread_id.as_ref();
        is_agent_chat(chat) && parent.is_some_and(|parent| parent.as_str() == thread)
    });
    let mut children = listed.iter().copied().chain(read.map(|(id, _)| &**id));
    let is_there = |agent: &&Subagent| {
        let chat = agent.child_thread_id.as_ref();
        is_active(agent.status) || chat.is_none_or(|chat| is_below(chat.as_str()))
    };
    if children.any(|id| id != thread && !kept.undone.contains(id))
        || kept.agents.iter().any(is_there)
    {
        Presence::Yes
    } else if !kept.agents.is_empty() && unlisted.family.is_none() {
        Presence::Unsure
    } else {
        Presence::No
    }
}

/// Makes the rows of the sections.
struct Rows<'a, 'b> {
    thread: &'b str,
    around: Around<'a>,
    unlisted: &'a Unlisted,
    toggled: &'b Toggled,
}

/// The part of a member's work or result that its card shows.
fn member_detail(member: &Member) -> Option<String> {
    card_preview(member.status, member.result(), member.task())
}

impl<'a> Rows<'a, '_> {
    fn title(&self, relative: &Relative, chat: Option<&ThreadShell>) -> String {
        let read = || {
            let titles = &self.unlisted.titles;
            let read = titles.get(relative.id).filter(|_| relative.needs_title());
            read?.clone()
        };
        let workflow = relative
            .workflow
            .as_ref()
            .and_then(|workflow| workflow.name);
        let of_agent = || {
            let agent = relative.agent?;
            let title = agent.title.clone();
            title.or_else(|| Some(prompt_title(&agent.prompt).into_owned()))
        };
        let title = workflow
            .map(str::to_owned)
            .or_else(read)
            .or_else(|| chat.map(|chat| chat.title.clone()))
            .or_else(of_agent)
            .unwrap_or_else(|| relative.id.to_owned());
        if relative.bond.tie == Tie::Agent {
            agent_title(&title)
        } else {
            title
        }
    }

    fn card(&self, agent: &'a Subagent, chat: Option<&'a ThreadShell>) -> Card {
        let own = chat.filter(|_| agent.origin == Origin::AppOwned);
        let own = own.map(|chat| &chat.model_selection);
        let account = own.map_or(agent.provider_instance_id.as_str(), |selection| {
            selection.instance_id.as_str()
        });
        let model = own.map(|selection| selection.model.as_str());
        let asked = Asked {
            reported: None,
            model: model.or(agent.model.as_deref()),
            selection: own.or(agent.model_selection.as_ref()),
            account,
        };
        self.around.card(asked, chat)
    }

    fn stop(&self, relative: &Relative, progress: &Progress, driver: Option<&str>) -> Option<Stop> {
        let agent = relative.agent?;
        let is_native = agent.origin == Origin::ProviderNative;
        if relative.workflow.is_some() {
            let can_stop =
                agent.status == Status::Running && is_native && driver == Some("claudeAgent");
            return can_stop.then(|| Stop::Workflow {
                thread: self.thread.into(),
                agent: agent.id.as_str().into(),
            });
        }
        let works = is_active(progress.status) && progress.started.is_some();
        let is_recorded = !is_native || is_active(agent.status);
        stop_alone(agent).filter(|_| works && is_recorded)
    }

    /// Adds the row of a chat, and the rows below it when it is an open workflow.
    fn show(&self, relative: &Relative<'a>, rows: &mut Vec<Row>) {
        let family = || self.unlisted.family.as_ref()?.get(relative.id);
        let chat = relative.listed.or_else(family);
        let agent = relative.agent;
        let progress = agent.map(|agent| Progress::new(agent, chat));
        let status = if relative.bond.is_parent() {
            relative.listed.map(chat_word)
        } else {
            relative.status()
        };
        let is_waiting = agent.is_some_and(is_parked);
        let shown = if is_waiting { Some("waiting") } else { status };
        let own = chat.filter(|_| agent.is_some_and(|agent| agent.origin == Origin::AppOwned));
        let account = own
            .map(|chat| chat.model_selection.instance_id.as_str())
            .or_else(|| agent.map(|agent| agent.provider_instance_id.as_str()))
            .or_else(|| chat.map(|chat| chat.provider_instance_id.as_str()));
        let driver = agent.map(|agent| {
            let known = account.and_then(|account| self.around.driver(account));
            known.unwrap_or(agent.driver.as_str())
        });
        let key = format!("thread:{}", relative.id);
        let open = self.toggled.get(&key).copied().unwrap_or(false);
        let kind = if relative.workflow.is_some() {
            Kind::Workflow { open }
        } else {
            Kind::Chat(relative.relation())
        };
        let hides_timing = is_waiting || status == Some("failed");
        rows.push(Row {
            thread: Some(relative.id.into()),
            account: account.map(str::to_owned),
            driver: driver.map(str::to_owned),
            status: label(shown.unwrap_or_default()),
            tone: tone(status.unwrap_or_default()),
            timing: progress
                .filter(|_| !hides_timing)
                .and_then(|progress| progress.timing()),
            detail: progress.and_then(|progress| {
                let status = if is_waiting {
                    Status::Waiting
                } else {
                    progress.status
                };
                card_preview(status, progress.result, progress.doing)
            }),
            card: agent
                .map(|agent| self.card(agent, chat))
                .unwrap_or_default(),
            stop: progress.and_then(|progress| self.stop(relative, &progress, driver)),
            ..Row::new(key.clone(), 0, kind, self.title(relative, chat))
        });
        if let (true, Some(workflow), Some(agent)) = (open, &relative.workflow, agent) {
            let below = Below {
                around: &self.around,
                toggled: self.toggled,
                key: &key,
                agent,
                account: agent.provider_instance_id.as_str(),
                driver,
                depth: 1,
                detail: member_detail,
            };
            workflow.show(&below, rows, |_, _| {});
        }
    }
}

/// The chats around a chat. `listed` gets the chats of agents right below it.
fn bonds<'a>(
    server: &'a ServerSnapshot,
    thread: &str,
    chat: Option<&'a ChatData>,
    latest: &IndexMap<&'a str, &'a Subagent>,
    listed: &mut Vec<&'a str>,
) -> Bonds<'a> {
    let threads = &server.chats.threads;
    let mut bonds = Bonds::default();
    for other in threads.values() {
        let id = other.id.as_str();
        let above = other.lineage.parent_thread_id.as_ref();
        if is_agent_chat(other) && above.is_some_and(|above| above.as_str() == thread) {
            listed.push(id);
        }
        let forked_from = other.forked_from.as_ref().and_then(Option::as_ref);
        let Some(origin) = origin(forked_from, &other.lineage).filter(|origin| *origin != id)
        else {
            continue;
        };
        let bond = Bond {
            tie: Tie::new(&other.lineage),
            is_source: id == thread,
            status: Some(chat_word(other)),
        };
        if id == thread {
            bonds.add(origin, bond);
        } else if origin == thread {
            bonds.add(id, bond);
        }
    }
    let Some(chat) = chat else {
        return bonds;
    };
    let own = &chat.thread;
    if !threads.contains_key(thread)
        && let Some(origin) = origin(own.forked_from.as_ref(), &own.lineage)
    {
        let bond = Bond {
            tie: Tie::new(&own.lineage),
            is_source: true,
            status: None,
        };
        bonds.add(origin, bond);
    }
    for (id, agent) in latest {
        let bond = Bond {
            tie: Tie::Agent,
            is_source: false,
            status: Some(agent_word(agent, threads.get(*id).map(|chat| &**chat))),
        };
        bonds.add(id, bond);
    }
    for transfer in chat.context_transfers.values() {
        let source = transfer.source_thread_id.as_str();
        let target = transfer.target_thread_id.as_str();
        let (id, is_source) = match (source == thread, target == thread) {
            (true, false) => (target, false),
            (false, true) => (source, true),
            _ => continue,
        };
        // The transfer of a fork waits for the fork's first turn, so the fork is not at work.
        let is_new_fork =
            transfer.r#type == TransferType::Fork && transfer.status == TransferStatus::Pending;
        let status = if is_new_fork {
            Status::Idle.as_str()
        } else {
            transfer.status.as_str()
        };
        let bond = Bond {
            tie: Tie::Transfer,
            is_source,
            status: Some(status),
        };
        bonds.add(id, bond);
    }
    bonds
}

/// The sections Lineage and Side chats of a chat, and what must be read for them.
///
/// The rows of an open workflow follow its row; a chat or an agent has the depth 0.
#[must_use]
pub fn related(
    server: &ServerSnapshot,
    thread: &str,
    chat: Option<&ChatData>,
    unlisted: &Unlisted,
    toggled: &Toggled,
) -> (Related, Missing) {
    let threads = &server.chats.threads;
    let tasks = chat.into_iter().flat_map(|chat| chat.subagents.values());
    let latest = latest_by_chat(tasks.clone().map(|agent| &**agent));
    let mut listed = Vec::new();
    let bonds = bonds(server, thread, chat, &latest, &mut listed);
    let merge = chat.and_then(|chat| merge_back(server, chat));
    let target = merge.as_ref().map(|merge| &*merge.target);
    let mut relatives: Vec<Relative> = bonds
        .0
        .into_iter()
        .map(|(id, bond)| {
            let is_agent = bond.tie == Tie::Agent && !bond.is_source;
            let agent = latest.get(id).copied().filter(|_| is_agent);
            Relative {
                id,
                bond,
                listed: threads.get(id).map(|chat| &**chat),
                agent,
                workflow: agent.and_then(|agent| Workflow::new(agent, |_| true)),
            }
        })
        .collect();
    relatives.sort_by_key(|relative| {
        let created = relative.listed.map(|chat| chat.created_at.epoch_millis());
        (
            !relative.bond.is_parent(),
            Some(relative.id) != target,
            Reverse(created),
            relative.id,
        )
    });

    let rows = Rows {
        thread,
        around: Around::new(server, thread, chat),
        unlisted,
        toggled,
    };
    let shows_previous = toggled.get(PREVIOUS).copied().unwrap_or(false);
    let mut missing = Missing::default();
    let mut related = Related::default();
    for relative in &relatives {
        if relative.needs_title() {
            let read = unlisted.titles.get(relative.id);
            if read.is_none() {
                missing.titles.push(relative.id.into());
            }
            // A transfer can outlive its chats, so its row waits for the answer.
            let is_shown = match (relative.bond.tie, read) {
                (Tie::Agent, _) | (Tie::Fork, None) => true,
                (Tie::Transfer, None) => false,
                (_, Some(title)) => title.is_some(),
            };
            if !is_shown {
                continue;
            }
        }
        let status = relative.status();
        let runs = usize::from(status == Some("running"));
        let section = if relative.is_side_chat() {
            related.running_side_chats += runs;
            &mut related.side_chats
        } else if relative.bond.tie != Tie::Agent || relative.bond.is_parent() {
            &mut related.chats
        } else if is_finished(status) {
            missing.family |= shows_previous && relative.is_omitted();
            &mut related.previous
        } else {
            related.running += runs;
            missing.family |= relative.is_omitted();
            &mut related.active
        };
        rows.show(relative, section);
    }
    let runs_alone = |agent: &&std::sync::Arc<Subagent>| {
        agent.child_thread_id.is_none()
            && agent.remote_child.is_none()
            && agent.status == Status::Running
    };
    related.running += tasks.filter(runs_alone).count();
    related.has_agents = !related.active.is_empty()
        || match presence(server, thread, chat, unlisted, &listed) {
            Presence::No => false,
            Presence::Yes => true,
            Presence::Unsure => {
                missing.family = true;
                true
            }
        };
    missing.family &= unlisted.family.is_none();
    related.can_disconnect = chat.and_then(session).is_some_and(|session| {
        !matches!(
            session.status,
            SessionStatus::Stopped | SessionStatus::Error
        )
    });
    related.merge = merge;
    (related, missing)
}
