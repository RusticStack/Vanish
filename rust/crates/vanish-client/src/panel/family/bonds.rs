//! Which chats stand beside the one on screen, and how they are tied to it.

use indexmap::IndexMap;
use indexmap::map::Entry;
use vanish_contracts::{
    OrchestrationV2AppThreadForkedFrom as ForkedFrom, OrchestrationV2AppThreadLineage as Lineage,
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2ContextTransferStatus as TransferStatus,
    OrchestrationV2ContextTransferType as TransferType, OrchestrationV2TurnItemStatus as Status,
};

use super::is_parked;
use super::progress::{activity, chat_word, is_active, is_agent_chat};
use crate::chat::{ChatData, Subagent};
use crate::{ServerSnapshot, ThreadShell};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tie {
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
pub(super) struct Bond {
    pub tie: Tie,
    /// The other chat is the source and the one on screen the target.
    pub is_source: bool,
    /// What the target does, in the server's word.
    pub status: Option<&'static str>,
}

impl Bond {
    pub fn is_parent(self) -> bool {
        self.tie != Tie::Transfer && self.is_source
    }
}

/// The chats beside the one on screen, by id.
#[derive(Default)]
pub(super) struct Bonds<'a>(pub IndexMap<&'a str, Bond>);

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
pub(super) fn origin<'a>(
    forked_from: Option<&'a ForkedFrom>,
    lineage: &'a Lineage,
) -> Option<&'a str> {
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

/// The chats around a chat. `listed` gets the chats of agents right below it.
pub(super) fn bonds<'a>(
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
