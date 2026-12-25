//! Tracks what the approvals of a connection depend on: the turns, the threads and what the user
//! has allowed.
//!
//! No I/O happens here: [`Session::handle`] returns the events and replies.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use serde_json::{Value, json};

use crate::approval::{Allowances, Pending};
use crate::event::{Event, EventKind};
use crate::permissions::Permissions;
use crate::protocol as p;
use crate::rpc::Incoming;

/// Ended turns remembered so a late `turn/start` response does not reopen one.
const ENDED_TURNS: usize = 64;

/// The answer to one request of the server: its id, then a result or an error code and text.
pub(crate) type Reply = (Value, Result<Value, (i64, String)>);

/// What the connection does with one incoming message.
#[derive(Debug, Default)]
pub(crate) struct Output {
    pub(crate) events: Vec<Event>,
    /// Answers to the server: request id and result, or an error code and message.
    pub(crate) replies: Vec<Reply>,
}

impl Output {
    pub(crate) fn emit(&mut self, thread_id: &str, turn_id: Option<&str>, kind: EventKind) {
        self.events.push(Event {
            thread_id: Some(thread_id.to_owned()),
            turn_id: turn_id.map(str::to_owned),
            kind,
        });
    }

    fn account(&mut self, kind: EventKind) {
        self.events.push(Event {
            thread_id: None,
            turn_id: None,
            kind,
        });
    }
}

/// Kind and move target of each file of a change, by path.
pub(crate) type FileKinds = BTreeMap<String, (&'static str, Option<String>)>;

#[derive(Debug, Default)]
pub(crate) struct Turn {
    pub(crate) thread_id: String,
    /// Kind and move target by path of each `fileChange` item, for its approval.
    pub(crate) file_changes: HashMap<String, FileKinds>,
}

#[derive(Debug, Default)]
pub(crate) struct Session {
    pub(crate) turns: HashMap<String, Turn>,
    /// Turns that are over, each with its status.
    ended: VecDeque<(String, String)>,
    pub(crate) pending: Vec<Pending>,
    pub(crate) allowances: Allowances,
    /// MCP servers whose confirmations reach the user even with full access.
    pub(crate) ask_servers: Vec<String>,
    /// Permissions of the latest turn or load of each thread.
    pub(crate) permissions: HashMap<String, Permissions>,
    /// Subagent threads and the thread that started them.
    parents: HashMap<String, String>,
    pub(crate) closed_threads: HashSet<String>,
}

impl Session {
    /// Records a turn the server started for us.
    pub(crate) fn open_turn(&mut self, thread_id: &str, turn_id: &str) {
        if !self.ended.iter().any(|(ended, _)| ended == turn_id) {
            self.turns
                .entry(turn_id.to_owned())
                .or_insert_with(|| Turn {
                    thread_id: thread_id.to_owned(),
                    ..Turn::default()
                });
        }
    }

    /// Whether the turn was interrupted or failed. Its items were settled when it ended, so a
    /// late report about one changes nothing.
    fn stopped(&self, turn_id: &str) -> bool {
        self.ended.iter().any(|(ended, status)| {
            ended == turn_id && matches!(status.as_str(), "interrupted" | "failed")
        })
    }

    /// The permissions that govern a thread: its own, else its parent's.
    pub(crate) fn permissions_of(&self, thread_id: &str) -> Option<&Permissions> {
        let mut current = thread_id;
        // Bounded: a cycle would be a server bug.
        for _ in 0..32 {
            if let Some(permissions) = self.permissions.get(current) {
                return Some(permissions);
            }
            current = self.parents.get(current)?;
        }
        None
    }

    pub(crate) fn handle(&mut self, incoming: Incoming) -> Output {
        let mut out = Output::default();
        match incoming {
            Incoming::Notification { method, params } => {
                self.notification(&method, params, &mut out);
            }
            Incoming::Request { id, method, params } => {
                self.request(id, &method, params, &mut out);
            }
            Incoming::Closed(_) => {
                self.pending.clear();
                self.turns.clear();
            }
        }
        out
    }

    fn notification(&mut self, method: &str, params: Value, out: &mut Output) {
        macro_rules! read {
            ($type:ty) => {
                match serde_json::from_value::<$type>(params) {
                    Ok(value) => value,
                    Err(_) => return,
                }
            };
        }
        match method {
            "turn/started" => {
                let n = read!(p::TurnStartedNotification);
                self.open_turn(&n.thread_id, &n.turn.id);
            }
            "turn/completed" => {
                let n = read!(p::TurnCompletedNotification);
                self.turns.remove(&n.turn.id);
                if self.ended.len() == ENDED_TURNS {
                    self.ended.pop_front();
                }
                self.ended.push_back((n.turn.id, n.turn.status));
            }
            "item/started" => {
                let n = read!(p::ItemStartedNotification);
                if self.stopped(&n.turn_id) {
                    return;
                }
                match n.item {
                    p::ThreadItem::CollabAgentToolCall {
                        receiver_thread_ids,
                    } => self.register_children(&n.thread_id, &receiver_thread_ids),
                    p::ThreadItem::FileChange { id, changes } => {
                        self.note_file_change(&n.turn_id, id, changes);
                    }
                    _ => {}
                }
            }
            "item/completed" => {
                let n = read!(p::ItemCompletedNotification);
                if self.stopped(&n.turn_id) {
                    return;
                }
                match n.item {
                    p::ThreadItem::CollabAgentToolCall {
                        receiver_thread_ids,
                    } => self.register_children(&n.thread_id, &receiver_thread_ids),
                    p::ThreadItem::SubAgentActivity { agent_thread_id } => {
                        self.register_children(&n.thread_id, &[agent_thread_id]);
                    }
                    _ => {}
                }
            }
            "account/login/completed" => {
                let n = read!(p::AccountLoginCompletedNotification);
                out.account(EventKind::LoginCompleted {
                    login_id: n.login_id,
                    success: n.success,
                    error: n.error,
                });
            }
            "serverRequest/resolved" => {
                let id = &params["requestId"];
                if let Some(index) = self
                    .pending
                    .iter()
                    .position(|pending| pending.rpc_id == *id)
                {
                    let pending = self.pending.remove(index);
                    out.emit(
                        &pending.thread_id,
                        pending.turn_id.as_deref(),
                        EventKind::RequestResolved {
                            request_id: pending.request_id,
                        },
                    );
                }
            }
            "thread/closed" => {
                let n = read!(p::ThreadClosedNotification);
                self.closed_threads.insert(n.thread_id);
            }
            _ => {}
        }
    }

    fn register_children(&mut self, parent: &str, children: &[String]) {
        for child in children {
            if child != parent {
                self.parents.insert(child.clone(), parent.to_owned());
            }
        }
    }

    /// Answers of an approval request the server should get now, without asking anyone.
    pub(crate) fn reply(out: &mut Output, id: Value, result: Value) {
        out.replies.push((id, Ok(result)));
    }

    pub(crate) fn refuse(out: &mut Output, id: Value, code: i64, message: String) {
        out.replies.push((id, Err((code, message))));
    }

    pub(crate) fn failed_handler(out: &mut Output, id: Value, method: &str) {
        let message = format!("Codex App Server request handler failed for method '{method}'");
        out.replies.push((id, Err((-32603, message))));
    }

    pub(crate) fn decline(out: &mut Output, id: Value) {
        out.replies.push((id, Ok(json!({ "action": "cancel" }))));
    }
}
