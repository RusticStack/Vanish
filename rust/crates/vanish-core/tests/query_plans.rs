//! The plan of every statement the reads run, so that none of them walks a table that grows with
//! the chats. Run with `--nocapture` to print the plans.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;
use std::sync::Mutex;

use rusqlite::Connection;
use rusqlite::trace::{TraceEvent, TraceEventCodes};
use vanish_contracts::{DateTimeUtc, ThreadId};
use vanish_core::model::{ClaimOptions, EffectLane, Error, ImportOrigin};
use vanish_core::store::{Store, reads};
use vanish_db::Database;

static STATEMENTS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn record(event: TraceEvent<'_>) {
    if let TraceEvent::Stmt(statement, _) = event {
        STATEMENTS
            .lock()
            .unwrap()
            .insert(statement.sql().into_owned());
    }
}

/// Statements that are meant to walk a whole list: all projects, all threads at a purge sweep,
/// every thread's folder before a file restore (a user's rare command) and the old events at a
/// pruning. Newest event by `seq` stops at the first row.
const WHOLE_LIST: [(&str, &str); 9] = [
    ("projects", "FROM projects"),
    ("threads", "relationshipToParent') IS 'subagent'"),
    ("records", "WHERE kind = 'scope'"),
    (
        "session_threads",
        "supportsMultipleProviderThreadsPerSession",
    ),
    ("transfers", "t.type = 'merge_back'"),
    ("events", "events AS old"),
    ("events", "ORDER BY seq DESC LIMIT 1"),
    ("threads", "deleted_at IS NOT NULL"),
    ("threads", "json_extract(body, '$.forkedFrom.type') = 'run'"),
];

/// Indexes that hold only unfinished work, so reading one whole costs what is open.
const PARTIAL: [&str; 17] = [
    "runs_owing",
    "runs_live",
    "items_open",
    "records_open",
    "records_pending",
    "records_asking",
    "subagents_open",
    "subagents_owing",
    "outbox_pending",
    "outbox_open",
    "outbox_settled",
    "outbox_failed",
    "records_owned_open",
    "provider_sessions_live",
    // Errors that ended a run, and chats a usage limit stopped: few, whatever the chats hold.
    "items_failed",
    "threads_limit_recovery",
    // Chats that have a worktree: asked only when one is about to be removed.
    "threads_worktree",
];

const TABLES: [&str; 13] = [
    "events",
    "receipts",
    "outbox",
    "threads",
    "runs",
    "items",
    "positions",
    "messages",
    "records",
    "subagents",
    "transfers",
    "session_threads",
    "provider_sessions",
];

/// The names a statement gives its tables.
fn table_of<'a>(sql: &str, name: &'a str) -> Option<&'a str> {
    let mut words = sql.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
    let mut previous = "";
    let mut before = "";
    words.find_map(|word| {
        let aliased = word == name && previous == "AS" && TABLES.contains(&before);
        let found = (word == name && TABLES.contains(&name))
            .then_some(name)
            .or_else(|| {
                aliased.then(|| {
                    TABLES
                        .iter()
                        .copied()
                        .find(|table| *table == before)
                        .unwrap()
                })
            });
        before = previous;
        previous = word;
        found
    })
}

fn every_read(conn: &Connection) -> Result<(), Error> {
    let thread = ThreadId::new("t").unwrap();
    macro_rules! id {
        ($type:ident) => {
            &vanish_contracts::$type::new("x").unwrap()
        };
    }
    reads::thread(conn, &thread)?;
    reads::runs(conn, &thread)?;
    reads::run(conn, id!(RunId))?;
    reads::run_attempts(conn, &thread)?;
    reads::nodes(conn, &thread)?;
    reads::node(conn, id!(NodeId))?;
    reads::subagents(conn, &thread)?;
    reads::subagent(conn, id!(NodeId))?;
    reads::subagent_of_child(conn, &thread)?;
    reads::provider_sessions(conn, &thread)?;
    reads::session_bindings(conn, id!(ProviderSessionId))?;
    reads::provider_threads(conn, &thread)?;
    reads::provider_thread(conn, id!(ProviderThreadId))?;
    reads::provider_turns(conn, &thread)?;
    reads::provider_turn(conn, id!(ProviderTurnId))?;
    reads::runtime_requests(conn, &thread)?;
    reads::runtime_request(conn, id!(RuntimeRequestId))?;
    reads::pending_runtime_requests(conn, &thread)?;
    reads::messages(conn, &thread)?;
    reads::message(conn, id!(MessageId))?;
    reads::plans(conn, &thread)?;
    reads::plan(conn, id!(PlanId))?;
    reads::turn_items(conn, &thread)?;
    reads::open_turn_items(conn, &thread)?;
    reads::turn_item(conn, id!(TurnItemId))?;
    reads::checkpoint_scopes(conn, &thread)?;
    reads::checkpoints(conn, &thread)?;
    reads::context_handoff(conn, id!(ContextHandoffId))?;
    reads::context_handoffs(conn, &thread)?;
    reads::context_transfers(conn, &thread)?;
    reads::run_shown_by_live_fork(conn, &thread, id!(RunId))?;
    reads::child_threads(conn, &thread)?;
    reads::recovery_thread_ids(conn)?;
    reads::project(conn, id!(ProjectId))?;
    reads::projects(conn)?;
    reads::receipt(conn, id!(CommandId))?;
    reads::events_by_command(conn, id!(CommandId))?;
    reads::latest_sequence(conn, Some(&thread))?;
    reads::latest_sequence(conn, None)?;
    reads::events_after(conn, Some(&thread), 0, None, 10)?;
    reads::events_after(conn, None, 0, Some(10), 10)?;
    reads::effect(conn, "x")?;
    reads::effects_by_command(conn, id!(CommandId))?;
    reads::first_steers(conn, &thread, std::slice::from_ref(id!(MessageId)))?;
    reads::unsettled_steer_ids(conn, &thread, None)?;
    reads::unsettled_steer_ids(conn, &thread, Some(id!(MessageId)))?;
    reads::has_unsettled_checkpoint_capture(conn, &thread)?;
    reads::thread_attachment_ids(conn, &thread, false)?;
    reads::unpurged_thread_ids(conn)?;
    let origin = ImportOrigin {
        driver: vanish_contracts::ProviderDriverKind::new("codex").unwrap(),
        native_session_id: "x".to_owned(),
    };
    reads::import_fork_pending(conn, &thread, &origin)?;
    reads::imported_chat(conn, &origin)?;
    reads::session_was_deleted(conn, &origin)?;
    for lane in [
        None,
        Some(EffectLane::Turns),
        Some(EffectLane::Control),
        Some(EffectLane::Housekeeping),
        Some(EffectLane::Titles),
    ] {
        reads::running_effects(conn, lane.unwrap_or(EffectLane::Turns))?;
        let options = ClaimOptions {
            lane,
            ..ClaimOptions::default()
        };
        reads::next_claimable_at(conn, &options, DateTimeUtc::default())?;
    }
    Ok(())
}

/// The steps that walk a whole table, and the statements that could not be prepared.
fn walks(conn: &Connection, statements: &BTreeSet<String>) -> (Vec<String>, Vec<String>) {
    let mut walks = Vec::new();
    let mut unprepared = Vec::new();
    for sql in statements {
        let Ok(mut explain) = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")) else {
            unprepared.push(sql.clone());
            continue;
        };
        let nothing = vec![rusqlite::types::Null; explain.parameter_count()];
        let steps: Vec<String> = explain
            .query_map(rusqlite::params_from_iter(nothing), |row| row.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        println!("{sql}\n    {}", steps.join("\n    "));
        for step in &steps {
            let Some(rest) = step.strip_prefix("SCAN ") else {
                continue;
            };
            let name = rest.split_whitespace().next().unwrap_or_default();
            let Some(table) = table_of(sql, name).or(Some(name).filter(|n| *n == "projects"))
            else {
                // A common table expression or a JSON list.
                continue;
            };
            let partial = PARTIAL.iter().any(|index| rest.contains(index));
            let listed = WHOLE_LIST
                .iter()
                .any(|(of, part)| *of == table && sql.contains(part));
            if !partial && !listed {
                walks.push(format!("{step}\n  {sql}"));
            }
        }
    }
    (walks, unprepared)
}

/// The string literals of a source file that are statements.
fn statements_in(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut chars = source.chars();
    while let Some(c) = chars.next() {
        match c {
            // A comment can hold a lone quote.
            '/' if chars.as_str().starts_with('/') => {
                chars.by_ref().find(|c| *c == '\n');
            }
            '"' => {
                let mut text = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => text.extend(chars.next().filter(|c| *c != '\n')),
                        c => text.push(c),
                    }
                }
                let start = text.trim_start();
                if [
                    "SELECT ", "INSERT ", "UPDATE ", "DELETE ", "WITH ", "SELECT\n",
                ]
                .iter()
                .any(|word| start.starts_with(word))
                {
                    found.push(text);
                }
            }
            _ => {}
        }
    }
    found
}

/// Every statement written out in the store, also those of the write path and the narrow reads,
/// which the trace below does not run.
const SOURCES: [&str; 11] = [
    include_str!("../src/store/apply.rs"),
    include_str!("../src/store/attachments.rs"),
    include_str!("../src/store/reads.rs"),
    include_str!("../src/store/commit.rs"),
    include_str!("../src/store/import.rs"),
    include_str!("../src/store/load.rs"),
    include_str!("../src/store/outbox.rs"),
    include_str!("../src/store/positions.rs"),
    include_str!("../src/store/project.rs"),
    include_str!("../src/store/prune.rs"),
    include_str!("../src/store/rows.rs"),
];

/// The files whose decisions have statements of their own.
const DECISIONS: [&str; 16] = [
    include_str!("../src/decide/delegation.rs"),
    include_str!("../src/decide/delegation/finalize.rs"),
    include_str!("../src/decide/fork.rs"),
    include_str!("../src/decide/handoff/reads.rs"),
    include_str!("../src/decide/limit_recovery.rs"),
    include_str!("../src/decide/metadata/archive.rs"),
    include_str!("../src/decide/metadata/cascade.rs"),
    include_str!("../src/decide/metadata/group.rs"),
    include_str!("../src/decide/requests.rs"),
    include_str!("../src/decide/runs/rollback.rs"),
    include_str!("../src/decide/settlement.rs"),
    include_str!("../src/decide/stop/hold.rs"),
    include_str!("../src/decide/thread_change.rs"),
    include_str!("../src/decide/view.rs"),
    include_str!("../src/dispatch/launch.rs"),
    include_str!("../src/dispatch/launch/prepare.rs"),
];

#[tokio::test]
async fn decisions_use_indexes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    drop(Store::open(Database::open(&path).unwrap()).await.unwrap());
    let conn = Connection::open(&path).unwrap();
    let statements: BTreeSet<String> = DECISIONS
        .iter()
        .flat_map(|source| statements_in(source))
        .flat_map(|sql| match sql.as_str() {
            // The start of the statements `handoff/reads.rs` puts together, with their ends.
            "SELECT row, id, run_id, type, ordinal FROM items" => vec![
                format!("{sql} WHERE thread_id = ?1 ORDER BY ordinal, id"),
                format!("{sql} WHERE thread_id = ?1 AND run_id IS NULL"),
                format!(
                    "{sql} WHERE run_id IN (SELECT value FROM json_each(?2)) AND +thread_id = ?1"
                ),
            ],
            _ => vec![sql],
        })
        .collect();
    let (walks, unprepared) = walks(&conn, &statements);
    println!(
        "{} statements, not prepared: {unprepared:#?}",
        statements.len()
    );
    assert!(statements.len() > 30);
    assert!(
        walks.is_empty(),
        "statements that walk a table:\n{}",
        walks.join("\n")
    );
}

#[tokio::test]
async fn written_statements_use_indexes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    drop(Store::open(Database::open(&path).unwrap()).await.unwrap());
    let conn = Connection::open(&path).unwrap();
    let statements: BTreeSet<String> = SOURCES
        .iter()
        .flat_map(|source| statements_in(source))
        .collect();
    let (walks, unprepared) = walks(&conn, &statements);
    println!(
        "{} statements, not prepared: {unprepared:#?}",
        statements.len()
    );
    assert!(statements.len() > 40);
    assert!(
        walks.is_empty(),
        "statements that walk a table:\n{}",
        walks.join("\n")
    );
}

/// What clients read, from the source: opening or paging a chat, a subscription and a search
/// must cost what they show, not what the database holds.
const CLIENT_READS: [&str; 22] = [
    include_str!("../src/read/bounded.rs"),
    include_str!("../src/read/cursor.rs"),
    include_str!("../src/read/find.rs"),
    include_str!("../src/read/items.rs"),
    include_str!("../src/read/lists.rs"),
    include_str!("../src/read/message_search.rs"),
    include_str!("../src/read/mod.rs"),
    include_str!("../src/read/projection.rs"),
    include_str!("../src/read/rows.rs"),
    include_str!("../src/read/search.rs"),
    include_str!("../src/read/shell.rs"),
    include_str!("../src/read/snapshot.rs"),
    include_str!("../src/read/text.rs"),
    include_str!("../src/read/timeline.rs"),
    include_str!("../src/read/tool.rs"),
    include_str!("../src/read/window.rs"),
    include_str!("../src/read/wire.rs"),
    include_str!("../src/streams/attention.rs"),
    include_str!("../src/streams/output.rs"),
    include_str!("../src/streams/shell.rs"),
    include_str!("../src/streams/thread.rs"),
    include_str!("../src/streams/unary.rs"),
];

#[tokio::test]
async fn client_reads_use_indexes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    drop(Store::open(Database::open(&path).unwrap()).await.unwrap());
    let conn = Connection::open(&path).unwrap();
    let statements: BTreeSet<String> = CLIENT_READS
        .iter()
        .flat_map(|source| statements_in(source))
        .collect();
    let (walks, unprepared) = walks(&conn, &statements);
    println!(
        "{} statements, not prepared: {unprepared:#?}",
        statements.len()
    );
    assert!(statements.len() > 20);
    assert!(
        walks.is_empty(),
        "statements that walk a table:\n{}",
        walks.join("\n")
    );
}

#[tokio::test]
async fn reads_use_indexes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    drop(Store::open(Database::open(&path).unwrap()).await.unwrap());
    let mut conn = Connection::open(&path).unwrap();
    conn.trace_v2(TraceEventCodes::SQLITE_TRACE_STMT, Some(record))
        .unwrap();
    every_read(&conn).unwrap();
    conn.trace_v2(
        TraceEventCodes::SQLITE_TRACE_STMT,
        None::<fn(TraceEvent<'_>)>,
    )
    .unwrap();

    let statements = STATEMENTS.lock().unwrap().clone();
    let (walks, unprepared) = walks(&conn, &statements);
    assert!(unprepared.is_empty(), "{unprepared:#?}");
    println!("{} statements", statements.len());
    assert!(
        statements.len() > 30,
        "the trace saw only {}",
        statements.len()
    );
    assert!(
        walks.is_empty(),
        "statements that walk a table:\n{}",
        walks.join("\n")
    );
}
