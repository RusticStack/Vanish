//! A thread as a client draws it: its records, and the rows it shows, those of the thread a fork
//! came from included.

use std::collections::{HashMap, HashSet};

use vanish_contracts::{
    OrchestrationV2AppThread, OrchestrationV2AppThreadForkedFrom, OrchestrationV2ProjectedTurnItem,
    OrchestrationV2ProjectedTurnItemVisibility as Shown, OrchestrationV2Run,
    OrchestrationV2RunAttempt, OrchestrationV2ThreadProjection,
    OrchestrationV2TurnItem as TurnItem, ThreadId,
};
use vanish_db::rusqlite::Connection;

use super::items::{self, any_item};
use super::shell::fork_runs;
use crate::model::Error;
use crate::store::reads;

/// What a fork of a run shows the history of, if it shows one. A side chat shows only its own.
pub(crate) fn inherited_fork(
    thread: &OrchestrationV2AppThread,
) -> Option<&vanish_contracts::OrchestrationV2AppThreadForkedFromRun> {
    match &thread.forked_from {
        Some(OrchestrationV2AppThreadForkedFrom::Run(fork))
            if thread.lineage.side_chat != Some(true) =>
        {
            Some(fork)
        }
        _ => None,
    }
}

/// Which items of a thread are part of its conversation.
pub(crate) struct Visibility {
    /// Runs rewound away, and runs whose queued input never arrived.
    hidden: HashMap<String, bool>,
    /// Attempts that were given up for another, by run and root node.
    superseded: HashSet<(String, String)>,
    /// Runs someone asked to stop.
    stopped: HashSet<String>,
}

impl Visibility {
    /// With `inherited`, the rules a fork applies to the thread it came from: a later rewind there
    /// takes nothing from the fork.
    pub(crate) fn new<'a>(
        runs: &[OrchestrationV2Run],
        attempts: &[OrchestrationV2RunAttempt],
        items: impl IntoIterator<Item = &'a TurnItem>,
        inherited: bool,
    ) -> Self {
        let mut hidden = HashMap::new();
        for run in runs {
            let mut status = run.status.as_str();
            if inherited && status == "rolled_back" {
                let cancelled = attempts.iter().any(|attempt| {
                    attempt.run_id == run.id && attempt.status.as_str() == "cancelled"
                });
                if !cancelled {
                    continue;
                }
                status = "cancelled";
            }
            let rolled_back = status == "rolled_back";
            let held = status == "queued" || (status == "cancelled" && run.started_at.is_none());
            if rolled_back || held {
                hidden.insert(run.id.as_str().to_owned(), rolled_back);
            }
        }
        let superseded: HashSet<(String, String)> = attempts
            .iter()
            .filter(|attempt| attempt.status.as_str() == "superseded")
            .map(|attempt| {
                (
                    attempt.run_id.as_str().to_owned(),
                    attempt.root_node_id.as_str().to_owned(),
                )
            })
            .collect();
        let mut stopped = HashSet::new();
        if !superseded.is_empty() {
            for item in items {
                if let TurnItem::RunInterruptRequest(request) = item
                    && request.status.as_str() != "cancelled"
                    && let Some(run) = &request.run_id
                {
                    stopped.insert(run.as_str().to_owned());
                }
            }
        }
        Self {
            hidden,
            superseded,
            stopped,
        }
    }

    pub(crate) fn shows(&self, item: &TurnItem) -> bool {
        let intent = match item {
            TurnItem::UserMessage(message) => Some(message.input_intent.as_str()),
            _ => None,
        };
        let run = any_item!(item, i => i.run_id.as_ref().map(|id| id.as_str()));
        let node = any_item!(item, i => i.node_id.as_ref().map(|id| id.as_str()));
        let interrupt = matches!(item, TurnItem::RunInterruptResult(_));
        self.shows_item(run, node, intent, interrupt)
    }

    /// The same from an item's columns: its run and node, the intent of a user message, and whether
    /// it is the result of a stop.
    pub(crate) fn shows_item(
        &self,
        run: Option<&str>,
        node: Option<&str>,
        intent: Option<&str>,
        interrupt_result: bool,
    ) -> bool {
        match run.and_then(|run| self.hidden.get(run)) {
            Some(true) => return false,
            Some(false) if intent == Some("queued_turn") => return false,
            _ => {}
        }
        // A stop that a steer replaced is only worth showing next to the stop someone asked for.
        if interrupt_result && let (Some(run), Some(node)) = (run, node) {
            let superseded = self.superseded.contains(&(run.to_owned(), node.to_owned()));
            return !superseded || self.stopped.contains(run);
        }
        true
    }
}

/// A row that names the thread and id of its item, at a position given later.
pub(crate) fn row(visibility: Shown, item: TurnItem) -> OrchestrationV2ProjectedTurnItem {
    OrchestrationV2ProjectedTurnItem {
        position: 0,
        visibility,
        source_thread_id: items::thread_id(&item).clone(),
        source_item_id: any_item!(&item, i => i.id.clone()),
        item,
    }
}

pub(crate) fn number(rows: &mut [OrchestrationV2ProjectedTurnItem], from: u64) {
    for (position, row) in (from..).zip(rows) {
        row.position = position;
    }
}

/// The line that says a thread was forked here.
pub(crate) fn fork_marker(
    thread: &OrchestrationV2AppThread,
    source: &vanish_contracts::OrchestrationV2AppThreadForkedFromRun,
) -> Result<OrchestrationV2ProjectedTurnItem, Error> {
    let marker: TurnItem = serde_json::from_value(serde_json::json!({
        "id": format!("turn-item:fork:{}", thread.id.as_str()),
        "threadId": thread.id,
        "runId": null,
        "nodeId": null,
        "providerThreadId": null,
        "providerTurnId": null,
        "nativeItemRef": null,
        "parentItemId": null,
        "ordinal": 0,
        "status": "completed",
        "title": "Forked from conversation",
        "startedAt": null,
        "completedAt": thread.created_at,
        "updatedAt": thread.created_at,
        "type": "fork",
        "source": { "type": "run", "threadId": source.thread_id, "runId": source.run_id },
        "targetThreadId": thread.id,
    }))
    .map_err(|error| Error::StoredRecord {
        table: "thread",
        cause: error.to_string(),
    })?;
    let mut marker = row(Shown::Synthetic, marker);
    marker.source_thread_id = source.thread_id.clone();
    Ok(marker)
}

/// A thread's items and the rows it shows, as far as a fork of it needs them.
struct History {
    thread: OrchestrationV2AppThread,
    runs: Vec<OrchestrationV2Run>,
    attempts: Vec<OrchestrationV2RunAttempt>,
    items: Vec<TurnItem>,
    shown: Vec<OrchestrationV2ProjectedTurnItem>,
}

fn history(
    conn: &Connection,
    thread: OrchestrationV2AppThread,
    seen: &mut HashSet<ThreadId>,
) -> Result<History, Error> {
    let runs = reads::runs(conn, &thread.id)?;
    let attempts = reads::run_attempts(conn, &thread.id)?;
    let items: Vec<TurnItem> = reads::turn_items(conn, &thread.id)?
        .into_iter()
        .map(super::wire::turn_item)
        .collect();
    let shown = shown_rows(conn, &thread, &runs, &attempts, &items, seen)?;
    Ok(History {
        thread,
        runs,
        attempts,
        items,
        shown,
    })
}

/// Every row the thread shows, in order.
fn shown_rows(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
    runs: &[OrchestrationV2Run],
    attempts: &[OrchestrationV2RunAttempt],
    items: &[TurnItem],
    seen: &mut HashSet<ThreadId>,
) -> Result<Vec<OrchestrationV2ProjectedTurnItem>, Error> {
    let visible = Visibility::new(runs, attempts, items, false);
    let local = items
        .iter()
        .filter(|item| visible.shows(item))
        .map(|item| row(Shown::Local, item.clone()));

    let mut rows = Vec::new();
    seen.insert(thread.id.clone());
    if let Some(fork) = inherited_fork(thread)
        && !seen.contains(&fork.thread_id)
        && let Some(source) = reads::thread(conn, &fork.thread_id)?
    {
        let source = history(conn, source, seen)?;
        rows = inherited_rows(conn, thread, fork, source)?;
        rows.push(fork_marker(thread, fork)?);
    }
    rows.extend(local);
    number(&mut rows, 0);
    Ok(rows)
}

/// What a fork takes from its source, up to the run it was cut at.
fn inherited_rows(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
    fork: &vanish_contracts::OrchestrationV2AppThreadForkedFromRun,
    source: History,
) -> Result<Vec<OrchestrationV2ProjectedTurnItem>, Error> {
    let Some(cut) = source.runs.iter().find(|run| run.id == fork.run_id) else {
        return Ok(Vec::new());
    };
    let ordinals: HashMap<&str, u64> = match fork_runs(conn, &thread.id)? {
        Some(members) => source
            .runs
            .iter()
            .filter(|run| members.iter().any(|id| id == run.id.as_str()))
            .map(|run| (run.id.as_str(), run.ordinal))
            .collect(),
        // A fork made before its runs were written down: all up to the cut, but what had been
        // rewound before the fork existed.
        None => source
            .runs
            .iter()
            .filter(|run| {
                !(run.status.as_str() == "rolled_back"
                    && run.completed_at.is_some_and(|at| at < thread.created_at))
            })
            .map(|run| (run.id.as_str(), run.ordinal))
            .collect(),
    };
    // Items without a run are history only in a thread imported from before runs.
    let runless = source
        .thread
        .history_origin
        .as_ref()
        .is_some_and(|origin| origin.as_str() == "v1_import");

    // What the source itself inherited comes first.
    let mut rows: Vec<_> = source
        .shown
        .into_iter()
        .filter(|row| {
            items::thread_id(&row.item) != &source.thread.id
                || matches!(row.item, TurnItem::Fork(_))
        })
        .map(|mut row| {
            row.visibility = Shown::Inherited;
            row
        })
        .collect();
    let visible = Visibility::new(&source.runs, &source.attempts, &source.items, true);
    rows.extend(
        source
            .items
            .iter()
            .filter(|item| {
                visible.shows(item)
                    && match any_item!(item, i => i.run_id.as_ref()) {
                        None => runless,
                        Some(run) => ordinals
                            .get(run.as_str())
                            .is_some_and(|ordinal| *ordinal <= cut.ordinal),
                    }
            })
            .map(|item| row(Shown::Inherited, item.clone())),
    );
    Ok(rows)
}

/// Messages in the order their turn items stand, for those that have one.
pub(crate) fn order_messages<'a>(
    messages: &mut [vanish_contracts::OrchestrationV2ConversationMessage],
    items: impl IntoIterator<Item = &'a TurnItem>,
) {
    let mut ordinals: HashMap<&str, u64> = HashMap::new();
    for item in items {
        let (message, ordinal) = match item {
            TurnItem::UserMessage(item) => (item.message_id.as_str(), item.ordinal),
            TurnItem::AssistantMessage(item) => (item.message_id.as_str(), item.ordinal),
            _ => continue,
        };
        let first = ordinals.entry(message).or_insert(ordinal);
        *first = (*first).min(ordinal);
    }
    messages.sort_by(|a, b| {
        let key = |m: &vanish_contracts::OrchestrationV2ConversationMessage| {
            (
                ordinals.get(m.id.as_str()).copied().unwrap_or(u64::MAX),
                m.created_at.epoch_millis(),
            )
        };
        key(a)
            .cmp(&key(b))
            .then_with(|| a.id.as_str().cmp(b.id.as_str()))
    });
}

/// The whole thread. Loads all of it: for what a client opens, use the window.
pub(crate) fn full(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Option<(OrchestrationV2ThreadProjection, Vec<TurnItem>)>, Error> {
    let Some(thread) = reads::thread(conn, thread_id)? else {
        return Ok(None);
    };
    if thread.deleted_at.is_some() {
        return Ok(None);
    }
    let history = history(conn, thread, &mut HashSet::new())?;
    let mut messages = reads::messages(conn, thread_id)?;
    order_messages(&mut messages, &history.items);
    let projection = OrchestrationV2ThreadProjection {
        updated_at: history.thread.updated_at,
        nodes: reads::nodes(conn, thread_id)?,
        subagents: reads::subagents(conn, thread_id)?,
        provider_sessions: reads::provider_sessions(conn, thread_id)?,
        provider_threads: reads::provider_threads(conn, thread_id)?,
        provider_turns: reads::provider_turns(conn, thread_id)?,
        runtime_requests: reads::runtime_requests(conn, thread_id)?,
        messages,
        plans: reads::plans(conn, thread_id)?,
        checkpoint_scopes: reads::checkpoint_scopes(conn, thread_id)?,
        checkpoints: reads::checkpoints(conn, thread_id)?,
        context_handoffs: reads::context_handoffs(conn, thread_id)?,
        context_transfers: reads::context_transfers(conn, thread_id)?,
        visible_turn_items: history.shown,
        turn_items: Vec::new(),
        thread: history.thread,
        runs: history.runs,
        attempts: history.attempts,
    };
    Ok(Some((projection, history.items)))
}
