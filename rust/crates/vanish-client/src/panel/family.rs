//! The family of a chat: the chat it came from, its forks and side chats, and the agents it
//! started, for the thread panel (`related`) and the tab Subagents (`agents`).

mod bonds;
mod card;
mod elsewhere;
mod lineage;
mod overview;
mod progress;
mod started;
mod stop;
mod subject;
mod text;
mod tree;
mod workflow;

use std::collections::HashMap;

use vanish_contracts::OrchestrationV2ThreadShell as ThreadShell;

use crate::{Changes, ChatKey, Id, ServerSnapshot};

pub use lineage::related;
pub use overview::{agents, working};
pub use subject::subject;

/// The key in [`Toggled`] that says whether the user sees the agents that are done. Their chats are
/// read only then.
pub const PREVIOUS: &str = "previous";

/// Rows deeper than this are not indented any further.
const MAX_DEPTH: usize = 3;

/// How a chat belongs to the one on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    /// The chat this one was forked from.
    Parent,
    /// The chat whose agent started this one.
    ParentAgent,
    Fork,
    SideChat,
    /// Context went from one to the other.
    Transfer,
    Agent,
    /// A chat of its own that the agent of this one started.
    Started,
}

/// What a row of the family is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Chat(Relation),
    /// Several agents that follow a plan; `open` shows its phases below it.
    Workflow {
        open: bool,
    },
    /// A step of the workflow above.
    Phase {
        open: bool,
        settled: usize,
        members: usize,
    },
    /// An agent of the workflow above. It may have no chat of its own.
    Member,
}

/// The color of a row's dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Busy,
    Failed,
    Done,
    Quiet,
}

/// Since when an agent works, and until when it did. In epoch milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    pub started: i64,
    /// `None` while it works.
    pub ended: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// Its own chat stops, as with the Stop button there.
    Chat { thread: Id },
    /// The turn of `thread` stops this agent alone.
    Agent {
        thread: Id,
        agent: Id,
        /// The turn that started it.
        run: Option<Id>,
        /// Its own chat, which stops as well: set when Vanish started the agent.
        child: Option<Id>,
    },
    /// The whole workflow of `thread`.
    Workflow { thread: Id, agent: Id },
}

/// What the hover card says about an agent beyond its row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Card {
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Where it works when that differs from this chat: "Computer", "Project", "Branch",
    /// "Worktree".
    pub places: Vec<(&'static str, String)>,
}

/// The other computer on which an agent works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Away {
    pub environment: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The same for as long as the row lives.
    pub key: String,
    /// How far it is indented.
    pub depth: usize,
    pub kind: Kind,
    /// The chat a press opens.
    pub thread: Option<Id>,
    /// Where that chat is when it is not on this server.
    pub away: Option<Away>,
    pub title: String,
    /// The account it runs on, for its picture.
    pub account: Option<String>,
    /// The kind of agent behind that account.
    pub driver: Option<String>,
    /// "Running", "Done".
    pub status: &'static str,
    pub tone: Tone,
    /// "Needs approval" or "Needs input".
    pub attention: Option<&'static str>,
    pub timing: Option<Timing>,
    /// A workflow took its answer from an earlier run.
    pub cached: bool,
    pub updated: Option<i64>,
    /// How many agents it started itself.
    pub children: usize,
    /// The last lines of its work or its result, on one line.
    pub detail: Option<String>,
    pub branch: Option<String>,
    /// Which of the agents its program knows it is, such as `Explore`.
    pub role: Option<String>,
    /// "3 tools · 45k tokens", as far as its program says so.
    pub usage: Option<String>,
    pub card: Card,
    pub stop: Option<Stop>,
}

/// Merges a fork back into the chat it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeBack {
    pub target: Id,
    /// `None` when that chat is not known here.
    pub title: Option<String>,
    /// `None` until a turn of the fork is complete.
    pub run: Option<Id>,
}

/// The sections Lineage and Side chats of the thread panel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Related {
    /// The chat it came from, its forks, and the chats its agent started.
    pub chats: Vec<Row>,
    /// Agents that work, wait or can go on.
    pub active: Vec<Row>,
    /// Agents that are done.
    pub previous: Vec<Row>,
    pub side_chats: Vec<Row>,
    pub running: usize,
    pub running_side_chats: usize,
    pub merge: Option<MergeBack>,
    /// The agent's process can be let go; the next message starts it again.
    pub can_disconnect: bool,
    /// The tab Subagents has something to show.
    pub has_agents: bool,
}

/// The tab Subagents.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Agents {
    /// Flat: agents below their parent, phases and members below their workflow when it is open.
    pub rows: Vec<Row>,
    /// "2 working · 5 done".
    pub summary: String,
    pub total: usize,
}

/// The agents of a chat that work right now and the chats they started, for the strip above its
/// message field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Working {
    /// The chat is read, so what is not in `rows` does not work.
    pub is_known: bool,
    /// As in the tab, without the phases of workflows and without who is done. Started chats that
    /// work are last.
    pub rows: Vec<Row>,
}

/// Chats the server leaves out of the list, read on demand.
#[derive(Debug, Clone, Default)]
pub struct Unlisted {
    /// From `threadFamily`, by id. `None` until it was read.
    pub family: Option<HashMap<Id, ThreadShell>>,
    /// From `threadTitles`, by id. `None`: the server does not know the chat any more.
    pub titles: HashMap<Id, Option<String>>,
}

/// What must be read before the rows are complete.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Missing {
    /// The family of the chat.
    pub family: bool,
    /// Titles of these chats.
    pub titles: Vec<Id>,
}

/// A side chat or an agent's chat, as the tab that shows it beside another chat says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    /// Its row in the chat it belongs to, without `detail`.
    pub row: Row,
    /// The chat it belongs to.
    pub parent: Id,
    /// `None` when that chat is not known here.
    /// The user wrote in it.
    pub used: bool,
}

/// What the user opened or closed against the default, by `Row::key`.
pub type Toggled = HashMap<String, bool>;

impl Row {
    /// A row with a title and nothing else.
    fn new(key: String, depth: usize, kind: Kind, title: String) -> Self {
        Self {
            key,
            depth: depth.min(MAX_DEPTH),
            kind,
            thread: None,
            away: None,
            title,
            account: None,
            driver: None,
            status: "",
            tone: Tone::Quiet,
            attention: None,
            timing: None,
            cached: false,
            updated: None,
            children: 0,
            detail: None,
            branch: None,
            role: None,
            usage: None,
            card: Card::default(),
            stop: None,
        }
    }
}

/// Whether a change can alter the rows of a chat's family.
///
/// Text that streams into the chat or into one outside of its family does not. A running agent of
/// the family counts, since the change can be its status as well; its text alone leaves the rows
/// as they are.
#[must_use]
pub fn touches_family(changes: &Changes, server: &ServerSnapshot, chat: &ChatKey) -> bool {
    let own = changes.chats.get(chat);
    if own.is_some_and(|own| own.reset || own.thread || own.activity) {
        return true;
    }
    let Some(list) = changes.servers.get(&chat.server) else {
        return false;
    };
    // A chat that is gone cannot be looked up any more.
    if list.config || list.projects || list.chats_reset || !list.chats_removed.is_empty() {
        return true;
    }
    let threads = &server.chats.threads;
    let own = threads.get(&*chat.thread);
    let root = own.map_or(&*chat.thread, |own| own.lineage.root_thread_id.as_str());
    let starter = own.and_then(|own| bonds::starter(server, own));
    let is_related = |id: &Id| {
        *id != chat.thread
            && threads.get(id).is_none_or(|other| {
                let parent = other.lineage.parent_thread_id.as_ref();
                other.lineage.root_thread_id.as_str() == root
                    || parent.is_some_and(|parent| parent.as_str() == &*chat.thread)
                    || bonds::starter(server, other) == Some(&*chat.thread)
                    || starter == Some(&**id)
            })
    };
    list.chats.iter().any(is_related)
}
