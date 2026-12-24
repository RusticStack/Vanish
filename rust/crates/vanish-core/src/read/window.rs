//! The newest part of a thread, as a client opens it: the last turns, and the records those rows
//! and the thread's live work refer to. What it costs grows with the turns shown, not with the
//! age of the thread.

use std::collections::HashSet;

use serde_json::Value;
use vanish_contracts::{
    OrchestrationV2AppThread, OrchestrationV2ProjectedTurnItem,
    OrchestrationV2ProjectedTurnItemVisibility as Shown, OrchestrationV2Run,
    OrchestrationV2ThreadProjection, OrchestrationV2TurnItem as TurnItem, RunId, ThreadId,
};
use vanish_db::rusqlite::{Connection, Row, params};

use super::items::any_item;
use super::projection::{Visibility, fork_marker, inherited_fork, number, row};
use super::shell::{fork_runs, presented_run};
use crate::model::Error;
use crate::store::{decode, many, one, reads};

/// The turns a first view holds at most, and the rows of the long one it may be inside.
pub(crate) const TURN_ITEMS: usize = 500;
/// One row more than a page may show, so that it can say there is older history.
pub(crate) const PAGE_ROWS: usize = 77;
/// The turns a first view starts with.
pub(crate) const DEFAULT_USER_TURNS: usize = 10;
const TURN_PAGE_ROWS: usize = TURN_ITEMS + 2;
/// Turn starts looked at for the oldest turn to include.
const MAX_TURN_STARTS: usize = 152;

#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub row_limit: usize,
    pub user_turns: Option<usize>,
    /// Leave out messages that no loaded row or live run refers to.
    pub prune_messages: bool,
}

/// What a fork takes of the thread it came from.
struct Cut {
    run: RunId,
    ordinal: u64,
    /// The runs the fork was made with, if written down.
    members: Option<HashSet<String>>,
    /// The position of the newest item the fork may see; with none it sees no items.
    end: Option<u64>,
}

/// Columns of one item, enough to say whether it is shown.
struct Light {
    ordinal: u64,
    id: String,
    kind: String,
    run: Option<String>,
    node: Option<String>,
    intent: Option<String>,
    by_user: bool,
}

const LIGHT: &str = "ordinal, id, type, run_id, node_id,
    CASE WHEN type = 'user_message' THEN json_extract(body, '$.inputIntent') END,
    CASE WHEN type = 'user_message' THEN json_extract(body, '$.createdBy') END";

fn light(row: &Row<'_>) -> Result<Light, Error> {
    let by: Option<String> = row.get(6)?;
    Ok(Light {
        ordinal: u64::try_from(row.get::<_, i64>(0)?).unwrap_or(0),
        id: row.get(1)?,
        kind: row.get(2)?,
        run: row.get(3)?,
        node: row.get(4)?,
        intent: row.get(5)?,
        by_user: by.as_deref() == Some("user"),
    })
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn json_list<'a>(ids: impl IntoIterator<Item = &'a String>) -> String {
    Value::from_iter(ids.into_iter().map(String::as_str)).to_string()
}

/// The rules for which items exist at all, read without the thread's history.
pub(crate) fn visibility(
    conn: &Connection,
    thread_id: &ThreadId,
    inherited: bool,
) -> Result<Visibility, Error> {
    let runs: Vec<OrchestrationV2Run> = many(
        conn,
        "run",
        "SELECT body FROM runs WHERE thread_id = ?1
           AND status IN ('queued', 'cancelled', 'rolled_back')",
        [thread_id.as_str()],
    )?;
    let attempts: Vec<vanish_contracts::OrchestrationV2RunAttempt> = many(
        conn,
        "attempt",
        "SELECT body FROM records WHERE thread_id = ?1 AND kind = 'attempt'
           AND status IN ('superseded', 'cancelled')",
        [thread_id.as_str()],
    )?;
    let mut requests: Vec<TurnItem> = Vec::new();
    for attempt in &attempts {
        if attempt.status.as_str() == "superseded" {
            requests.extend(many::<TurnItem>(
                conn,
                "turn item",
                "SELECT body FROM items WHERE run_id = ?1 AND type = 'run_interrupt_request'",
                [attempt.run_id.as_str()],
            )?);
        }
    }
    Ok(Visibility::new(&runs, &attempts, &requests, inherited))
}

/// Which items a window may hold.
struct Eligible<'a> {
    visible: Visibility,
    cut: Option<&'a Cut>,
    /// Runs the cut allows, and whether items without a run count.
    allowed: Option<(HashSet<String>, bool)>,
}

impl Eligible<'_> {
    fn new<'a>(
        conn: &Connection,
        thread: &OrchestrationV2AppThread,
        cut: Option<&'a Cut>,
    ) -> Result<Eligible<'a>, Error> {
        let allowed = match cut {
            None => None,
            Some(cut) => {
                let runs: Vec<OrchestrationV2Run> = many(
                    conn,
                    "run",
                    "SELECT body FROM runs WHERE thread_id = ?1 AND ordinal <= ?2",
                    params![thread.id.as_str(), signed(cut.ordinal)],
                )?;
                let allowed = runs
                    .into_iter()
                    .map(|run| run.id.as_str().to_owned())
                    .filter(|id| cut.members.as_ref().is_none_or(|all| all.contains(id)))
                    .collect();
                let runless = thread
                    .history_origin
                    .as_ref()
                    .is_some_and(|origin| origin.as_str() == "v1_import");
                Some((allowed, runless))
            }
        };
        Ok(Eligible {
            visible: visibility(conn, &thread.id, cut.is_some())?,
            cut,
            allowed,
        })
    }

    fn holds(&self, item: &Light) -> bool {
        if let Some((runs, runless)) = &self.allowed {
            let allowed = match &item.run {
                None => *runless,
                Some(run) => runs.contains(run),
            };
            if !allowed {
                return false;
            }
        }
        self.visible.shows_item(
            item.run.as_deref(),
            item.node.as_deref(),
            item.intent.as_deref(),
            item.kind == "run_interrupt_result",
        )
    }

    fn end(&self) -> i64 {
        match self.cut {
            None => i64::MAX,
            Some(cut) => cut.end.map_or(-1, signed),
        }
    }
}

/// The oldest row of the turns a view starts with, and where its newest user turn starts.
fn boundary(
    conn: &Connection,
    thread_id: &ThreadId,
    eligible: &Eligible<'_>,
    user_turns: Option<usize>,
) -> Result<(u64, Option<u64>), Error> {
    let Some(user_turns) = user_turns else {
        return Ok((0, None));
    };
    let wanted = user_turns + 2;
    // Turn starts, newest first: messages that begin a turn, and notifications that woke a run.
    let mut starts: Vec<(u64, bool)> = Vec::new();
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {LIGHT} FROM items WHERE thread_id = ?1 AND type = 'user_message' AND ordinal <= ?2
         ORDER BY ordinal DESC"
    ))?;
    let mut rows = statement.query(params![thread_id.as_str(), eligible.end()])?;
    let mut users = 0;
    while users < wanted
        && starts.len() < MAX_TURN_STARTS
        && let Some(found) = rows.next()?
    {
        let item = light(found)?;
        if !matches!(item.intent.as_deref(), Some("turn_start" | "queued_turn"))
            || !eligible.holds(&item)
        {
            continue;
        }
        users += usize::from(item.by_user);
        starts.push((item.ordinal, item.by_user));
    }
    let oldest = if users >= wanted {
        starts.last().map_or(0, |start| start.0)
    } else {
        0
    };
    let mut runs =
        conn.prepare_cached("SELECT id FROM runs WHERE thread_id = ?1 ORDER BY ordinal DESC")?;
    let mut first = conn.prepare_cached(&format!(
        "SELECT {LIGHT} FROM items WHERE run_id = ?1 AND type IN ('user_message', 'notification')
         ORDER BY ordinal LIMIT 1"
    ))?;
    let mut runs = runs.query([thread_id.as_str()])?;
    let mut counted = 0;
    while counted < MAX_TURN_STARTS
        && let Some(run) = runs.next()?
    {
        let run: String = run.get(0)?;
        let mut found = first.query([run])?;
        let Some(found) = found.next()? else {
            continue;
        };
        let item = light(found)?;
        if i64::try_from(item.ordinal).unwrap_or(i64::MAX) > eligible.end()
            || !eligible.holds(&item)
        {
            continue;
        }
        counted += 1;
        // Older than every turn that can still matter.
        if item.ordinal < oldest {
            break;
        }
        if item.kind == "notification" {
            starts.push((item.ordinal, false));
        }
    }
    starts.sort_unstable_by_key(|start| std::cmp::Reverse(start.0));
    starts.truncate(MAX_TURN_STARTS);
    let users: Vec<u64> = starts
        .iter()
        .filter(|start| start.1)
        .map(|start| start.0)
        .take(wanted)
        .collect();
    let boundary = if users.len() >= wanted {
        users.last().copied().unwrap_or(0)
    } else if starts.len() >= MAX_TURN_STARTS {
        starts.last().map_or(0, |start| start.0)
    } else {
        0
    };
    Ok((boundary, users.first().copied()))
}

/// The ids of the items a window holds, in no particular order.
fn retained(
    conn: &Connection,
    thread_id: &ThreadId,
    eligible: &Eligible<'_>,
    limits: Limits,
) -> Result<HashSet<String>, Error> {
    let mut kept = HashSet::new();
    let mut interrupted = HashSet::new();
    if limits.row_limit > 0 {
        let (boundary, latest) = boundary(conn, thread_id, eligible, limits.user_turns)?;
        let most = limits.row_limit.max(TURN_PAGE_ROWS);
        let mut statement = conn.prepare_cached(&format!(
            "SELECT {LIGHT} FROM items WHERE thread_id = ?1 AND ordinal <= ?2 AND ordinal >= ?3
             ORDER BY ordinal DESC, id DESC"
        ))?;
        let mut rows = statement.query(params![
            thread_id.as_str(),
            eligible.end(),
            signed(boundary)
        ])?;
        let mut newest: Vec<Light> = Vec::new();
        let mut since_latest = 0;
        while newest.len() < most
            && let Some(found) = rows.next()?
        {
            let item = light(found)?;
            if !eligible.holds(&item) {
                continue;
            }
            since_latest += usize::from(latest.is_some_and(|latest| item.ordinal >= latest));
            newest.push(item);
        }
        // Whole turns while the newest one fits, otherwise the page starts inside it.
        newest.truncate(if (1..=TURN_ITEMS).contains(&since_latest) {
            TURN_PAGE_ROWS
        } else {
            limits.row_limit
        });
        for item in newest {
            if item.kind == "run_interrupt_result"
                && let Some(run) = item.run
            {
                interrupted.insert(run);
            }
            kept.insert(item.id);
        }
    }
    for run in interrupted {
        let mut statement = conn.prepare_cached(
            "SELECT id FROM items WHERE run_id = ?1 AND type = 'run_interrupt_request'
               AND status <> 'cancelled'",
        )?;
        let mut rows = statement.query([run])?;
        while let Some(found) = rows.next()? {
            kept.insert(found.get(0)?);
        }
    }
    // The thread's newest item places what arrives next, whatever it is.
    if eligible.cut.is_none() {
        let mut statement = conn.prepare_cached(
            "SELECT id FROM items WHERE thread_id = ?1 ORDER BY ordinal DESC, id DESC LIMIT 1",
        )?;
        let mut rows = statement.query([thread_id.as_str()])?;
        if let Some(found) = rows.next()? {
            kept.insert(found.get(0)?);
        }
    }
    Ok(kept)
}

fn load_items(conn: &Connection, ids: &HashSet<String>) -> Result<Vec<TurnItem>, Error> {
    let mut items: Vec<TurnItem> = many(
        conn,
        "turn item",
        "SELECT i.body FROM json_each(?1) AS wanted CROSS JOIN items AS i ON i.id = wanted.value",
        [json_list(ids)],
    )?;
    by_position(&mut items);
    Ok(items)
}

fn by_position(items: &mut [TurnItem]) {
    items.sort_by(|a, b| {
        let key = |item: &TurnItem| any_item!(item, i => i.ordinal);
        key(a)
            .cmp(&key(b))
            .then_with(|| any_item!(a, i => i.id.as_str()).cmp(any_item!(b, i => i.id.as_str())))
    });
}

/// What the loaded rows refer to.
#[derive(Default)]
struct Cohort {
    runs: HashSet<String>,
    nodes: HashSet<String>,
    provider_threads: HashSet<String>,
    provider_turns: HashSet<String>,
    messages: HashSet<String>,
    plans: HashSet<String>,
    checkpoints: HashSet<String>,
    handoffs: HashSet<String>,
}

impl Cohort {
    fn of(items: &[TurnItem]) -> Self {
        let mut cohort = Self::default();
        for item in items {
            any_item!(item, i => {
                cohort.runs.extend(i.run_id.as_ref().map(|id| id.as_str().to_owned()));
                cohort.nodes.extend(i.node_id.as_ref().map(|id| id.as_str().to_owned()));
                cohort.provider_threads
                    .extend(i.provider_thread_id.as_ref().map(|id| id.as_str().to_owned()));
                cohort.provider_turns
                    .extend(i.provider_turn_id.as_ref().map(|id| id.as_str().to_owned()));
            });
            match item {
                TurnItem::UserMessage(item) => {
                    cohort.messages.insert(item.message_id.as_str().to_owned());
                }
                TurnItem::AssistantMessage(item) => {
                    cohort.messages.insert(item.message_id.as_str().to_owned());
                }
                TurnItem::ProposedPlan(item) => {
                    cohort.plans.insert(item.plan_id.as_str().to_owned());
                }
                TurnItem::TodoList(item) => {
                    cohort.plans.insert(item.plan_id.as_str().to_owned());
                }
                TurnItem::Checkpoint(item) => {
                    cohort
                        .checkpoints
                        .insert(item.checkpoint_id.as_str().to_owned());
                }
                TurnItem::Handoff(item) => {
                    cohort
                        .handoffs
                        .insert(item.context_handoff_id.as_str().to_owned());
                }
                _ => {}
            }
        }
        cohort
    }
}

/// The newest todo list that still stands, and the run that owns it.
struct TodoList {
    plan: String,
    run: String,
    last_plan: String,
}

fn latest_todo_list(conn: &Connection, thread_id: &ThreadId) -> Result<Option<TodoList>, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT p.id, p.run_id FROM records AS p JOIN runs AS r ON r.id = p.run_id
         WHERE p.thread_id = ?1 AND p.kind = 'plan' AND p.status <> 'superseded'
           AND json_extract(p.body, '$.kind') = 'todo_list' AND r.thread_id = ?1
         ORDER BY r.ordinal DESC, p.id DESC",
    )?;
    let mut rows = statement.query([thread_id.as_str()])?;
    let Some(first) = rows.next()? else {
        return Ok(None);
    };
    let mut plan: String = first.get(0)?;
    let run: String = first.get(1)?;
    let replaced = match rows.next()? {
        Some(second) => second.get::<_, String>(1)? == run,
        None => false,
    };
    if replaced {
        // Plan ids cannot order replacements within a run; its rows can.
        let mut newest = conn.prepare_cached(
            "SELECT p.id FROM items AS i
             JOIN records AS p ON p.id = json_extract(i.body, '$.planId') AND p.kind = 'plan'
             WHERE i.run_id = ?1 AND i.type = 'todo_list' AND i.thread_id = ?2
               AND p.run_id = ?1 AND p.status <> 'superseded'
             ORDER BY i.ordinal DESC LIMIT 1",
        )?;
        let mut found = newest.query([run.as_str(), thread_id.as_str()])?;
        if let Some(found) = found.next()? {
            plan = found.get(0)?;
        }
    }
    let last_plan = conn
        .prepare_cached(
            "SELECT MAX(id) FROM records WHERE run_id = ?1 AND kind = 'plan' AND thread_id = ?2",
        )?
        .query_row([run.as_str(), thread_id.as_str()], |row| row.get(0))?;
    Ok(Some(TodoList {
        plan,
        run,
        last_plan,
    }))
}

/// A todo list of a run that is over is history, not the live list.
const SETTLED_LIST: &str = "(json_extract(r.body, '$.kind') = 'todo_list' AND r.run_id IS NOT NULL
    AND NOT EXISTS (SELECT 1 FROM runs WHERE id = r.run_id
      AND status IN ('queued', 'preparing', 'starting', 'running', 'waiting')))";

fn texts(
    conn: &Connection,
    sql: &str,
    values: impl vanish_db::rusqlite::Params,
    into: &mut HashSet<String>,
) -> Result<(), Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let mut rows = statement.query(values)?;
    while let Some(row) = rows.next()? {
        into.extend(row.get::<_, Option<String>>(0)?);
    }
    Ok(())
}

/// The cohort's nodes, those of live work, and all their parents, with the ids of all of them: an
/// id may name a node that was never written.
fn nodes(
    conn: &Connection,
    thread_id: &ThreadId,
    cohort: &Cohort,
    live_runs: &HashSet<String>,
    required: Option<&RunId>,
) -> Result<(Vec<vanish_contracts::OrchestrationV2ExecutionNode>, String), Error> {
    let thread = thread_id.as_str();
    let mut wanted = cohort.nodes.clone();
    texts(
        conn,
        &format!(
            "SELECT id FROM records AS r WHERE thread_id = ?1 AND kind = 'node'
               AND status IN ('pending', 'starting', 'running', 'waiting', 'active')
               AND status <> 'active' AND NOT {SETTLED_LIST}"
        ),
        [thread],
        &mut wanted,
    )?;
    // A provider's own subagents work without a run; their status is read from the newest root.
    texts(
        conn,
        "SELECT id FROM records WHERE thread_id = ?1 AND kind = 'node' AND run_id IS NULL
           AND json_extract(body, '$.kind') = 'root_turn'
         ORDER BY json_extract(body, '$.startedAt') DESC, id DESC LIMIT 1",
        [thread],
        &mut wanted,
    )?;
    let mut runs = cohort.runs.clone();
    runs.extend(live_runs.iter().cloned());
    runs.extend(required.map(|run| run.as_str().to_owned()));
    let runs = json_list(&runs);
    texts(
        conn,
        "SELECT json_extract(body, '$.rootNodeId') FROM records
         WHERE thread_id = ?1 AND kind = 'attempt'
           AND status IN ('pending', 'starting', 'running', 'waiting')",
        [thread],
        &mut wanted,
    )?;
    texts(
        conn,
        "SELECT json_extract(body, '$.rootNodeId') FROM records
         WHERE thread_id = ?1 AND kind = 'attempt'
           AND run_id IN (SELECT value FROM json_each(?2))",
        params![
            thread,
            json_list(
                cohort
                    .runs
                    .iter()
                    .chain(required.map(|r| r.as_str().to_owned()).iter())
            )
        ],
        &mut wanted,
    )?;
    texts(
        conn,
        "SELECT json_extract(body, '$.rootNodeId') FROM runs
         WHERE thread_id = ?1 AND id IN (SELECT value FROM json_each(?2))",
        [thread, runs.as_str()],
        &mut wanted,
    )?;
    texts(
        conn,
        "SELECT owner_id FROM records WHERE thread_id = ?1 AND kind = 'request'
           AND status IN ('pending', 'starting', 'running', 'waiting', 'active')
           AND status IN ('pending', 'waiting')",
        [thread],
        &mut wanted,
    )?;
    texts(
        conn,
        "SELECT json_extract(body, '$.parentNodeId') FROM subagents
         WHERE thread_id = ?1 AND status IN ('pending', 'starting', 'running', 'waiting')",
        [thread],
        &mut wanted,
    )?;
    texts(
        conn,
        "SELECT json_extract(body, '$.nodeId') FROM records
         WHERE thread_id = ?1 AND kind = 'provider_turn'
           AND status IN ('pending', 'starting', 'running', 'waiting', 'active')
           AND status IN ('starting', 'running', 'waiting')",
        [thread],
        &mut wanted,
    )?;
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    while !wanted.is_empty() {
        let batch: Vec<vanish_contracts::OrchestrationV2ExecutionNode> = many(
            conn,
            "node",
            "SELECT r.body FROM json_each(?2) AS wanted
             CROSS JOIN records AS r ON r.id = wanted.value AND r.kind = 'node'
             WHERE r.thread_id = ?1",
            [thread, json_list(&wanted).as_str()],
        )?;
        seen.extend(wanted.drain());
        for node in batch {
            if let Some(parent) = &node.parent_node_id
                && !seen.contains(parent.as_str())
            {
                wanted.insert(parent.as_str().to_owned());
            }
            found.push(node);
        }
    }
    found.sort_by(|a, b| {
        (a.started_at.map(|at| at.epoch_millis()), a.id.as_str())
            .cmp(&(b.started_at.map(|at| at.epoch_millis()), b.id.as_str()))
    });
    Ok((found, json_list(&seen)))
}

const LIVE_RUNS: &str = "SELECT id FROM runs WHERE thread_id = ?1
    AND status IN ('queued', 'preparing', 'starting', 'running', 'waiting')";

/// The records behind the loaded items.
fn records(
    conn: &Connection,
    thread: OrchestrationV2AppThread,
    items: &[TurnItem],
    limits: Limits,
    required: Option<&RunId>,
) -> Result<OrchestrationV2ThreadProjection, Error> {
    let id = thread.id.clone();
    let cohort = Cohort::of(items);
    let todo = latest_todo_list(conn, &id)?;

    let mut live = HashSet::new();
    texts(conn, LIVE_RUNS, [id.as_str()], &mut live)?;
    let mut run_ids = cohort.runs.clone();
    run_ids.extend(live.iter().cloned());
    run_ids.extend(required.map(|run| run.as_str().to_owned()));
    if required.is_none()
        && let Some(run) = presented_run(conn, &id)?
    {
        // The list's row names this run even if its items are older than the window.
        run_ids.insert(run.id.as_str().to_owned());
    }
    if let Some(todo) = &todo {
        run_ids.insert(todo.run.clone());
        texts(
            conn,
            "SELECT id FROM runs WHERE thread_id = ?1
               AND json_extract(body, '$.providerThreadId') IS NOT NULL
               AND json_extract(body, '$.startedAt') IS NOT NULL
             ORDER BY ordinal DESC LIMIT 1",
            [id.as_str()],
            &mut run_ids,
        )?;
    }
    let mut runs: Vec<OrchestrationV2Run> = many(
        conn,
        "run",
        "SELECT r.body FROM json_each(?2) AS wanted CROSS JOIN runs AS r ON r.id = wanted.value
         WHERE r.thread_id = ?1",
        [id.as_str(), json_list(&run_ids).as_str()],
    )?;
    runs.sort_by_key(|run| run.ordinal);

    let cohort_runs = json_list(&cohort.runs);
    let mut attempts: Vec<vanish_contracts::OrchestrationV2RunAttempt> = many(
        conn,
        "attempt",
        "SELECT body FROM records WHERE rowid IN (
           SELECT rowid FROM records WHERE thread_id = ?1 AND kind = 'attempt'
             AND status IN ('pending', 'starting', 'running', 'waiting')
           UNION SELECT a.rowid FROM json_each(?2) AS wanted
             CROSS JOIN records AS a ON a.run_id = wanted.value AND a.kind = 'attempt'
             WHERE a.thread_id = ?1)",
        [id.as_str(), cohort_runs.as_str()],
    )?;
    attempts.sort_by(|a, b| {
        (a.run_id.as_str(), a.attempt_ordinal).cmp(&(b.run_id.as_str(), b.attempt_ordinal))
    });

    let (nodes, cohort_nodes) = nodes(conn, &id, &cohort, &live, required)?;

    let mut subagents: Vec<vanish_contracts::OrchestrationV2Subagent> = many(
        conn,
        "subagent",
        "SELECT body FROM subagents WHERE thread_id = ?1 AND (
           status IN ('pending', 'starting', 'running', 'waiting', 'idle')
           OR run_id IN (SELECT value FROM json_each(?2))
           OR json_extract(body, '$.parentNodeId') IN (SELECT value FROM json_each(?3)))",
        [id.as_str(), cohort_runs.as_str(), cohort_nodes.as_str()],
    )?;
    subagents.sort_by(|a, b| {
        (a.started_at.map(|at| at.epoch_millis()), a.id.as_str())
            .cmp(&(b.started_at.map(|at| at.epoch_millis()), b.id.as_str()))
    });

    let cohort_provider_threads = json_list(&cohort.provider_threads);
    let provider_sessions = many(
        conn,
        "provider session",
        "SELECT s.body FROM session_threads AS b JOIN provider_sessions AS s ON s.id = b.session_id
         WHERE b.thread_id = ?1 AND (s.status IN ('starting', 'running', 'waiting')
           OR s.id IN (SELECT json_extract(p.body, '$.providerSessionId')
             FROM json_each(?2) AS wanted
             CROSS JOIN records AS p ON p.id = wanted.value AND p.kind = 'provider_thread'))
         ORDER BY s.updated_at, s.id",
        [id.as_str(), cohort_provider_threads.as_str()],
    )?;

    let todo_provider_thread = todo.as_ref().and_then(|todo| {
        runs.iter()
            .find(|run| run.id.as_str() == todo.run)
            .and_then(|run| run.provider_thread_id.as_ref())
            .map(|id| id.as_str().to_owned())
    });
    let mut provider_threads: Vec<vanish_contracts::OrchestrationV2ProviderThread> = many(
        conn,
        "provider thread",
        "SELECT body FROM records WHERE rowid IN (
           SELECT rowid FROM records WHERE thread_id = ?1 AND kind = 'provider_thread'
             AND (status = 'active' OR id = ?4)
           UNION SELECT p.rowid FROM json_each(?2) AS wanted
             CROSS JOIN records AS p ON p.id = wanted.value AND p.kind = 'provider_thread'
           UNION SELECT p.rowid FROM json_each(?3) AS wanted
             CROSS JOIN records AS p ON p.owner_id = wanted.value AND p.kind = 'provider_thread')",
        params![
            id.as_str(),
            cohort_provider_threads,
            cohort_nodes,
            todo_provider_thread
        ],
    )?;
    provider_threads.sort_by(|a, b| {
        (a.first_run_ordinal.unwrap_or(0), a.id.as_str())
            .cmp(&(b.first_run_ordinal.unwrap_or(0), b.id.as_str()))
    });

    let cohort_turns = json_list(&cohort.provider_turns);
    let mut provider_turns: Vec<vanish_contracts::OrchestrationV2ProviderTurn> = many(
        conn,
        "provider turn",
        "SELECT body FROM records WHERE rowid IN (
           SELECT rowid FROM records WHERE thread_id = ?1 AND kind = 'provider_turn'
             AND status IN ('starting', 'running', 'waiting')
           UNION SELECT p.rowid FROM json_each(?2) AS wanted
             CROSS JOIN records AS p ON p.id = wanted.value AND p.kind = 'provider_turn'
           UNION SELECT p.rowid FROM json_each(?3) AS wanted CROSS JOIN records AS p
             ON json_extract(p.body, '$.nodeId') = wanted.value
               AND p.kind IN ('provider_turn', 'checkpoint')
             WHERE p.kind = 'provider_turn')
         AND thread_id = ?1",
        [id.as_str(), cohort_turns.as_str(), cohort_nodes.as_str()],
    )?;
    provider_turns.sort_by(|a, b| {
        (a.provider_thread_id.as_str(), a.ordinal).cmp(&(b.provider_thread_id.as_str(), b.ordinal))
    });

    let mut runtime_requests: Vec<vanish_contracts::OrchestrationV2RuntimeRequest> = many(
        conn,
        "request",
        "SELECT body FROM records WHERE rowid IN (
           SELECT rowid FROM records WHERE thread_id = ?1 AND kind = 'request'
             AND status IN ('pending', 'waiting')
           UNION SELECT q.rowid FROM json_each(?2) AS wanted
             CROSS JOIN records AS q ON q.owner_id = wanted.value AND q.kind = 'request'
           UNION SELECT q.rowid FROM json_each(?3) AS wanted CROSS JOIN records AS q
             ON json_extract(q.body, '$.providerTurnId') = wanted.value AND q.kind = 'request')
         AND thread_id = ?1",
        [id.as_str(), cohort_nodes.as_str(), cohort_turns.as_str()],
    )?;
    runtime_requests.sort_by(|a, b| {
        (a.created_at.epoch_millis(), a.id.as_str())
            .cmp(&(b.created_at.epoch_millis(), b.id.as_str()))
    });

    let todo_plan = todo.as_ref().map(|todo| todo.plan.as_str());
    let mut plans: Vec<vanish_contracts::OrchestrationV2PlanArtifact> = many(
        conn,
        "plan",
        &format!(
            "SELECT body FROM records WHERE rowid IN (
               SELECT rowid FROM records AS r WHERE thread_id = ?1 AND kind = 'plan'
                 AND status = 'active' AND NOT {SETTLED_LIST}
               UNION SELECT rowid FROM records WHERE id = ?3 AND kind = 'plan'
               UNION SELECT p.rowid FROM json_each(?2) AS wanted
                 CROSS JOIN records AS p ON p.id = wanted.value AND p.kind = 'plan')
             AND thread_id = ?1"
        ),
        params![id.as_str(), json_list(&cohort.plans), todo_plan],
    )?;
    plans.sort_by(|a, b| {
        // The list chosen as current comes last within its run.
        let key = |plan: &vanish_contracts::OrchestrationV2PlanArtifact| {
            let id = plan_id(plan);
            match &todo {
                Some(todo) if todo.plan == id => (todo.last_plan.clone(), true),
                _ => (id.to_owned(), false),
            }
        };
        key(a).cmp(&key(b))
    });

    let checkpoint_scopes = scopes(conn, &id, &cohort_runs, &cohort_nodes)?;
    let mut checkpoints: Vec<vanish_contracts::OrchestrationV2Checkpoint> = many(
        conn,
        "checkpoint",
        "SELECT body FROM records WHERE rowid IN (
           SELECT rowid FROM records WHERE thread_id = ?1 AND kind = 'checkpoint'
             AND status IN ('pending', 'capturing')
           UNION SELECT rowid FROM records WHERE thread_id = ?1 AND kind = 'checkpoint'
             AND run_id IS NULL AND status = 'ready'
             AND json_extract(body, '$.ordinalWithinScope') = 0
           UNION SELECT rowid FROM (SELECT rowid FROM records
             WHERE thread_id = ?1 AND kind = 'checkpoint' AND status = 'ready'
               AND json_extract(body, '$.appRunOrdinal') IS NOT NULL
             ORDER BY json_extract(body, '$.appRunOrdinal') DESC LIMIT 1)
           UNION SELECT c.rowid FROM json_each(?2) AS wanted
             CROSS JOIN records AS c ON c.id = wanted.value AND c.kind = 'checkpoint'
           UNION SELECT c.rowid FROM json_each(?3) AS wanted
             CROSS JOIN records AS c ON c.run_id = wanted.value AND c.kind = 'checkpoint'
           UNION SELECT c.rowid FROM json_each(?4) AS wanted CROSS JOIN records AS c
             ON json_extract(c.body, '$.nodeId') = wanted.value
               AND c.kind IN ('provider_turn', 'checkpoint')
             WHERE c.kind = 'checkpoint')
         AND thread_id = ?1",
        [
            id.as_str(),
            json_list(&cohort.checkpoints).as_str(),
            cohort_runs.as_str(),
            cohort_nodes.as_str(),
        ],
    )?;
    checkpoints.sort_by(|a, b| {
        (a.scope_id.as_str(), a.ordinal_within_scope)
            .cmp(&(b.scope_id.as_str(), b.ordinal_within_scope))
    });

    let context_handoffs = handoffs(conn, &id, &cohort)?;
    let context_transfers = many(
        conn,
        "context transfer",
        "SELECT body FROM transfers WHERE rowid IN (
           SELECT rowid FROM transfers WHERE source_thread_id = ?1
             AND (status IN ('pending', 'running', 'waiting')
               OR json_extract(body, '$.contextHandoffId') IN (SELECT value FROM json_each(?2))
               OR target_run_id IN (SELECT value FROM json_each(?3)))
           UNION SELECT rowid FROM transfers WHERE target_thread_id = ?1
             AND (status IN ('pending', 'running', 'waiting')
               OR json_extract(body, '$.contextHandoffId') IN (SELECT value FROM json_each(?2))
               OR target_run_id IN (SELECT value FROM json_each(?3))))
         ORDER BY rowid",
        [
            id.as_str(),
            json_list(&cohort.handoffs).as_str(),
            cohort_runs.as_str(),
        ],
    )?;

    let mut projection = OrchestrationV2ThreadProjection {
        updated_at: thread.updated_at,
        thread,
        runs,
        attempts,
        nodes,
        subagents,
        provider_sessions,
        provider_threads,
        provider_turns,
        runtime_requests,
        messages: Vec::new(),
        plans,
        turn_items: Vec::new(),
        checkpoint_scopes,
        checkpoints,
        context_handoffs,
        context_transfers,
        visible_turn_items: Vec::new(),
    };
    projection.messages = messages(conn, &projection, items, &cohort, limits.prune_messages)?;
    Ok(projection)
}

fn plan_id(plan: &vanish_contracts::OrchestrationV2PlanArtifact) -> &str {
    match plan {
        vanish_contracts::OrchestrationV2PlanArtifact::ProposedPlan(plan) => plan.id.as_str(),
        vanish_contracts::OrchestrationV2PlanArtifact::TodoList(plan) => plan.id.as_str(),
    }
}

fn scopes(
    conn: &Connection,
    thread_id: &ThreadId,
    runs: &str,
    nodes: &str,
) -> Result<Vec<vanish_contracts::OrchestrationV2CheckpointScope>, Error> {
    let mut scopes: Vec<vanish_contracts::OrchestrationV2CheckpointScope> = many(
        conn,
        "scope",
        "SELECT body FROM records WHERE thread_id = ?1 AND kind = 'scope' AND (
           run_id IN (SELECT value FROM json_each(?2))
           OR json_extract(body, '$.nodeId') IN (SELECT value FROM json_each(?3))
           OR json_extract(body, '$.kind') = 'manual')",
        [thread_id.as_str(), runs, nodes],
    )?;
    scopes.sort_by(|a, b| {
        (a.ordinal_within_parent, a.id.as_str()).cmp(&(b.ordinal_within_parent, b.id.as_str()))
    });
    Ok(scopes)
}

/// Handoffs without the history they carry, which no client draws.
fn handoffs(
    conn: &Connection,
    thread_id: &ThreadId,
    cohort: &Cohort,
) -> Result<Vec<vanish_contracts::OrchestrationV2ContextHandoff>, Error> {
    many(
        conn,
        "handoff",
        "SELECT json_replace(
             json_remove(body, '$.history', '$.delivery.omittedItemIds', '$.delivery.runId'),
             '$.delivery.itemIds', json('[]'))
         FROM records WHERE thread_id = ?1 AND kind = 'handoff'
           AND (status IN ('pending', 'ready') OR id IN (SELECT value FROM json_each(?2)))
         ORDER BY rowid",
        [thread_id.as_str(), json_list(&cohort.handoffs).as_str()],
    )
}

fn is_live(run: &OrchestrationV2Run) -> bool {
    matches!(
        run.status.as_str(),
        "queued" | "preparing" | "starting" | "running" | "waiting"
    )
}

pub(crate) fn task_run(
    task: &vanish_contracts::OrchestrationV2PendingBackgroundTask,
) -> Option<&RunId> {
    use vanish_contracts::OrchestrationV2PendingBackgroundTask as Task;
    match task {
        Task::Subagent(task) => task.run_id.as_ref(),
        Task::Command(task) => task.run_id.as_ref(),
        Task::Monitor(task) => task.run_id.as_ref(),
        Task::BackgroundTask(task) => task.run_id.as_ref(),
    }
}

/// The messages the loaded rows and the live work need, in the order of their rows.
fn messages(
    conn: &Connection,
    projection: &OrchestrationV2ThreadProjection,
    items: &[TurnItem],
    cohort: &Cohort,
    prune: bool,
) -> Result<Vec<vanish_contracts::OrchestrationV2ConversationMessage>, Error> {
    let thread_id = projection.thread.id.as_str();
    let mut wanted = cohort.messages.clone();
    if prune {
        let mut replying = HashSet::new();
        let mut others = HashSet::new();
        let loaded: HashSet<&str> = projection.runs.iter().map(|run| run.id.as_str()).collect();
        for run in &projection.runs {
            wanted.insert(run.user_message_id.as_str().to_owned());
            if let Some(message) = run
                .delegated_completion
                .as_ref()
                .and_then(|cohort| cohort.delivery.as_ref())
            {
                wanted.insert(message.message_id.as_str().to_owned());
            }
            if is_live(run) {
                replying.insert(run.id.as_str().to_owned());
                texts(
                    conn,
                    "SELECT id FROM messages WHERE run_id = ?1 AND thread_id = ?2
                       AND (json_extract(body, '$.role') = 'user'
                         OR json_extract(body, '$.streaming') = 1)",
                    [run.id.as_str(), thread_id],
                    &mut wanted,
                )?;
            }
        }
        replying.extend(projection.runs.last().map(|run| run.id.as_str().to_owned()));
        let background = projection
            .provider_threads
            .iter()
            .flat_map(|thread| &thread.pending_background_tasks)
            .filter_map(task_run);
        let checkpointed = projection
            .checkpoints
            .iter()
            .filter_map(|checkpoint| checkpoint.run_id.as_ref());
        for run in background.chain(checkpointed) {
            replying.insert(run.as_str().to_owned());
            if !loaded.contains(run.as_str()) {
                others.insert(run.as_str().to_owned());
            }
        }
        for run in others {
            texts(
                conn,
                "SELECT json_extract(body, '$.userMessageId') FROM runs
                 WHERE id = ?1 AND thread_id = ?2",
                [run.as_str(), thread_id],
                &mut wanted,
            )?;
        }
        for handoff in &projection.context_handoffs {
            wanted.extend(
                handoff
                    .summary_message_id
                    .as_ref()
                    .map(|id| id.as_str().to_owned()),
            );
        }
        texts(
            conn,
            "SELECT id FROM messages WHERE thread_id = ?1 AND json_extract(body, '$.role') = 'user'
             ORDER BY json_extract(body, '$.updatedAt') DESC, id DESC LIMIT 1",
            [thread_id],
            &mut wanted,
        )?;
        let lineage = &projection.thread.lineage;
        if lineage
            .relationship_to_parent
            .as_ref()
            .is_some_and(|r| r.as_str() == "subagent")
        {
            texts(
                conn,
                "SELECT id FROM messages WHERE thread_id = ?1
                   AND json_extract(body, '$.role') = 'user' ORDER BY created_at, id LIMIT 1",
                [thread_id],
                &mut wanted,
            )?;
        }
        for run in replying {
            texts(
                conn,
                "SELECT id FROM messages WHERE run_id = ?1 AND thread_id = ?2
                   AND json_extract(body, '$.role') = 'assistant'
                   AND json_extract(body, '$.streaming') = 0
                 ORDER BY created_at DESC, id DESC LIMIT 1",
                [run.as_str(), thread_id],
                &mut wanted,
            )?;
        }
    } else {
        for run in projection.runs.iter().filter(|run| is_live(run)) {
            texts(
                conn,
                "SELECT id FROM messages WHERE run_id = ?1 AND thread_id = ?2",
                [run.id.as_str(), thread_id],
                &mut wanted,
            )?;
        }
    }
    let mut messages: Vec<vanish_contracts::OrchestrationV2ConversationMessage> = many(
        conn,
        "message",
        "SELECT m.body FROM json_each(?2) AS wanted CROSS JOIN messages AS m ON m.id = wanted.value
         WHERE m.thread_id = ?1",
        [thread_id, json_list(&wanted).as_str()],
    )?;
    order(conn, thread_id, &mut messages, items)?;
    Ok(messages)
}

/// The order of the rows that hold the messages, then of their creation.
fn order(
    conn: &Connection,
    thread_id: &str,
    messages: &mut [vanish_contracts::OrchestrationV2ConversationMessage],
    items: &[TurnItem],
) -> Result<(), Error> {
    let loaded: HashSet<&str> = items
        .iter()
        .filter_map(|item| match item {
            TurnItem::UserMessage(item) => Some(item.message_id.as_str()),
            TurnItem::AssistantMessage(item) => Some(item.message_id.as_str()),
            _ => None,
        })
        .collect();
    let mut extra = Vec::new();
    let mut statement = conn.prepare_cached(
        "SELECT body FROM items WHERE thread_id = ?1 AND json_extract(body, '$.messageId') = ?2
           AND type IN ('user_message', 'assistant_message')
         ORDER BY ordinal LIMIT 1",
    )?;
    for message in messages.iter() {
        if !loaded.contains(message.id.as_str()) {
            let mut rows = statement.query([thread_id, message.id.as_str()])?;
            if let Some(found) = rows.next()? {
                let text: String = found.get(0)?;
                extra.push(decode::<TurnItem>("turn item", &text)?);
            }
        }
    }
    super::projection::order_messages(messages, items.iter().chain(&extra));
    Ok(())
}

/// The window of one thread: the records, with the rows it shows.
fn thread_window(
    conn: &Connection,
    thread: OrchestrationV2AppThread,
    limits: Limits,
    cut: Option<&Cut>,
    seen: &mut HashSet<ThreadId>,
) -> Result<(OrchestrationV2ThreadProjection, Vec<TurnItem>), Error> {
    let eligible = Eligible::new(conn, &thread, cut)?;
    let ids = retained(conn, &thread.id, &eligible, limits)?;
    let items = load_items(conn, &ids)?;
    let id = thread.id.clone();
    let mut projection = records(conn, thread, &items, limits, cut.map(|cut| &cut.run))?;

    let shown = visibility(conn, &id, false)?;
    let local: Vec<OrchestrationV2ProjectedTurnItem> = items
        .iter()
        .filter(|item| shown.shows(item))
        .map(|item| row(Shown::Local, item.clone()))
        .collect();
    seen.insert(id);
    projection.visible_turn_items = with_history(conn, &projection.thread, local, limits, seen)?;
    number(&mut projection.visible_turn_items, 0);
    Ok((projection, items))
}

/// A fork's own rows with those of the thread it came from in front, as far as a page reaches.
fn with_history(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
    local: Vec<OrchestrationV2ProjectedTurnItem>,
    limits: Limits,
    seen: &mut HashSet<ThreadId>,
) -> Result<Vec<OrchestrationV2ProjectedTurnItem>, Error> {
    let Some(fork) = inherited_fork(thread) else {
        return Ok(local);
    };
    if seen.contains(&fork.thread_id) {
        return Ok(local);
    }
    let user_turns = local.iter().filter(|row| is_user_turn(&row.item)).count();
    // A page full of the fork's own rows reads no ancestor: its turns, or one long run of work.
    if limits.user_turns.is_some() {
        let own: i64 = conn
            .prepare_cached(
                "SELECT COUNT(*) FROM (SELECT 1 FROM items WHERE thread_id = ?1 LIMIT ?2)",
            )?
            .query_row(
                params![
                    thread.id.as_str(),
                    i64::try_from(limits.row_limit).unwrap_or(i64::MAX)
                ],
                |row| row.get(0),
            )?;
        let full = limits.row_limit > 0 && usize::try_from(own).unwrap_or(0) >= limits.row_limit;
        if (user_turns == 0 && full) || (user_turns > 0 && local.len() > TURN_ITEMS) {
            return Ok(local);
        }
    }
    let Some(source) = reads::thread(conn, &fork.thread_id)? else {
        return Ok(local);
    };
    let inherited = match source_cut(conn, thread, fork)? {
        None => Vec::new(),
        Some(cut) => {
            let limits = Limits {
                // The source may hold one long turn; together with ours it must fill a page.
                row_limit: if limits.user_turns.is_some() && limits.row_limit > 0 && user_turns > 0
                {
                    limits
                        .row_limit
                        .max(TURN_PAGE_ROWS.saturating_sub(local.len()))
                } else {
                    limits.row_limit
                },
                ..limits
            };
            let limits = if cut.end.is_none() {
                Limits {
                    row_limit: 0,
                    ..limits
                }
            } else {
                limits
            };
            let source_id = source.id.clone();
            let (source, items) = thread_window(conn, source, limits, Some(&cut), seen)?;
            inherited_rows(conn, &source_id, source, items, &cut)?
        }
    };
    let mut rows = inherited;
    rows.push(fork_marker(thread, fork)?);
    rows.extend(local);
    Ok(rows)
}

fn is_user_turn(item: &TurnItem) -> bool {
    matches!(item, TurnItem::UserMessage(message)
        if matches!(message.input_intent.as_str(), "turn_start" | "queued_turn")
            && message.created_by.as_str() == "user")
}

/// Where a fork was cut from its source, or `None` if that run is not there.
fn source_cut(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
    fork: &vanish_contracts::OrchestrationV2AppThreadForkedFromRun,
) -> Result<Option<Cut>, Error> {
    let run: Option<OrchestrationV2Run> = one(
        conn,
        "run",
        "SELECT body FROM runs WHERE id = ?1 AND thread_id = ?2",
        [fork.run_id.as_str(), fork.thread_id.as_str()],
    )?;
    let Some(run) = run else {
        return Ok(None);
    };
    let members = fork_runs(conn, &thread.id)?.map(|ids| ids.into_iter().collect());
    let members = match members {
        Some(members) => Some(members),
        None => {
            let runs: Vec<OrchestrationV2Run> = reads::runs(conn, &fork.thread_id)?;
            Some(
                runs.into_iter()
                    .filter(|run| {
                        !(run.status.as_str() == "rolled_back"
                            && run.completed_at.is_some_and(|at| at < thread.created_at))
                    })
                    .map(|run| run.id.as_str().to_owned())
                    .collect(),
            )
        }
    };
    // The newest item of the newest run up to the cut; before runs existed, the newest item.
    let mut end: Option<i64> = conn
        .prepare_cached(
            "SELECT (SELECT MAX(ordinal) FROM items WHERE run_id = r.id) AS end FROM runs AS r
             WHERE r.thread_id = ?1 AND r.ordinal <= ?2
               AND EXISTS (SELECT 1 FROM items WHERE run_id = r.id)
             ORDER BY r.ordinal DESC LIMIT 1",
        )?
        .query_map(
            params![fork.thread_id.as_str(), signed(run.ordinal)],
            |row| row.get(0),
        )?
        .next()
        .transpose()?;
    if end.is_none() {
        end = conn
            .prepare_cached(
                "SELECT ordinal FROM items WHERE thread_id = ?1 AND run_id IS NULL
                   AND json_extract(body, '$.historyOrigin') = 'v1_import'
                 ORDER BY ordinal DESC LIMIT 1",
            )?
            .query_map([fork.thread_id.as_str()], |row| row.get(0))?
            .next()
            .transpose()?;
    }
    Ok(Some(Cut {
        run: run.id,
        ordinal: run.ordinal,
        members,
        end: end.and_then(|end| u64::try_from(end).ok()),
    }))
}

/// What the source's window gives the fork.
fn inherited_rows(
    conn: &Connection,
    source_id: &ThreadId,
    source: OrchestrationV2ThreadProjection,
    items: Vec<TurnItem>,
    cut: &Cut,
) -> Result<Vec<OrchestrationV2ProjectedTurnItem>, Error> {
    let mut rows: Vec<_> = source
        .visible_turn_items
        .into_iter()
        .filter(|row| {
            super::items::thread_id(&row.item) != source_id || matches!(row.item, TurnItem::Fork(_))
        })
        .map(|mut row| {
            row.visibility = Shown::Inherited;
            row
        })
        .collect();
    let visible = visibility(conn, source_id, true)?;
    let runless = source
        .thread
        .history_origin
        .is_some_and(|origin| origin.as_str() == "v1_import");
    rows.extend(
        items
            .into_iter()
            .filter(|item| {
                visible.shows(item)
                    && match any_item!(item, i => i.run_id.as_ref()) {
                        None => runless,
                        Some(run) => {
                            cut.members
                                .as_ref()
                                .is_none_or(|all| all.contains(run.as_str()))
                                && source
                                    .runs
                                    .iter()
                                    .any(|r| &r.id == run && r.ordinal <= cut.ordinal)
                        }
                    }
            })
            .map(|item| row(Shown::Inherited, item)),
    );
    Ok(rows)
}

/// The newest part of a thread, or `None` if there is no such thread. Cards of requests still
/// open are with it, however old: the answer panel is built from them.
pub(crate) fn read(
    conn: &Connection,
    thread_id: &ThreadId,
    limits: Limits,
) -> Result<Option<(OrchestrationV2ThreadProjection, Vec<TurnItem>)>, Error> {
    let Some(thread) = reads::thread(conn, thread_id)? else {
        return Ok(None);
    };
    if thread.deleted_at.is_some() {
        return Ok(None);
    }
    let (projection, mut items) = thread_window(conn, thread, limits, None, &mut HashSet::new())?;
    let held: HashSet<&str> = items
        .iter()
        .map(|item| any_item!(item, i => i.id.as_str()))
        .collect();
    let cards: Vec<TurnItem> = many::<TurnItem>(
        conn,
        "turn item",
        "SELECT i.body FROM records AS q
         CROSS JOIN items AS i ON i.node_id = q.owner_id
         WHERE q.thread_id = ?1 AND q.kind = 'request' AND q.status = 'pending'
           AND i.thread_id = ?1 AND i.type IN ('approval_request', 'user_input_request')
           AND json_extract(i.body, '$.requestId') = q.id",
        [thread_id.as_str()],
    )?
    .into_iter()
    .filter(|item| !held.contains(any_item!(item, i => i.id.as_str())))
    .collect();
    if !cards.is_empty() {
        items.extend(cards);
        by_position(&mut items);
    }
    Ok(Some((projection, items)))
}
