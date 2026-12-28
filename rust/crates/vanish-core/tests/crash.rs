//! A child process writes commands as fast as it can and is killed at a random moment, many
//! times over one database, and several databases at once. Whatever survives, each command is there whole or not at all: its
//! receipt, its events, its rows and its effect.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead as _, BufReader, Write as _};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};
use vanish_contracts::{CommandId, DateTimeUtc, ThreadId};
use vanish_core::model::{ClaimOptions, Commit, DomainEvent, Error, PendingEffect, Plan};
use vanish_core::store::{Store, reads};
use vanish_core::testing::{Fixture, decode, folder, on_all_cores};
use vanish_db::Database;
use vanish_db::rusqlite::Connection;

const DATABASE: &str = "VANISH_CRASH_DB";
const DATABASES: [usize; 5] = [0, 1, 2, 3, 4];
/// Of each database.
const KILLS: usize = 12;
const THREAD: &str = "import:codex:active";

async fn open(path: &str) -> Store {
    Store::open(Database::open(path).unwrap()).await.unwrap()
}

fn count(conn: &Connection, sql: &str) -> Result<i64, Error> {
    Ok(conn.query_row(sql, [], |row| row.get(0))?)
}

/// The command numbered `number`: a message, its turn item and an effect.
fn command(templates: &[Value], number: i64) -> Commit {
    let event = |template: &Value, kind: &str, id: String| {
        let mut event = template.clone();
        event["id"] = json!(format!("event:{kind}:{number}"));
        if kind != "thread" {
            event["payload"]["id"] = json!(id);
        }
        decode::<DomainEvent>(&event, "event").unwrap()
    };
    let mut events = Vec::new();
    if number == 0 {
        events.push(event(&templates[0], "thread", String::new()));
    }
    events.push(event(&templates[1], "message", format!("message:{number}")));
    events.push(event(&templates[2], "item", format!("item:{number}")));
    let effect: PendingEffect = decode(
        &json!({
            "id": format!("effect:{number}"),
            "commandId": format!("command:{number}"),
            "threadId": THREAD,
            "request": {"type": "terminal.cleanup"},
        }),
        "effect",
    )
    .unwrap();
    Commit {
        command_id: CommandId::new(format!("command:{number}")).unwrap(),
        thread_id: ThreadId::new(THREAD).unwrap(),
        command_type: "message.dispatch".to_owned(),
        accepted_at: DateTimeUtc::default(),
        plan: Plan {
            events,
            effects: vec![effect],
            ..Plan::default()
        },
    }
}

/// One thread, message and turn item event, as the session importer writes them.
fn templates() -> Vec<Value> {
    let fixture = Fixture::load("writes").unwrap();
    ["thread.created", "message.updated", "turn-item.updated"]
        .iter()
        .map(|kind| {
            fixture.cases[0]["events"]
                .as_array()
                .unwrap()
                .iter()
                .find(|event| event["type"] == *kind)
                .unwrap()
                .clone()
        })
        .collect()
}

/// The process that gets killed. Does nothing in an ordinary test run.
#[tokio::test]
async fn crash_child() {
    let Ok(path) = std::env::var(DATABASE) else {
        return;
    };
    let templates = templates();
    let store = open(&path).await;
    store
        .transact(|tx| tx.reconcile_after_process_loss(DateTimeUtc::default()))
        .await
        .unwrap();
    let mut number = store
        .read(|conn| count(conn, "SELECT COUNT(*) FROM receipts"))
        .await
        .unwrap();
    let mut out = std::io::stdout();
    // Ends by being killed; the bound only stops an orphan.
    let limit = number + 100_000;
    while number < limit {
        let commit = command(&templates, number);
        let done = store.transact(move |tx| tx.commit(commit)).await.unwrap();
        assert!(done.committed);
        writeln!(out, "\ncommitted {number}").unwrap();
        out.flush().unwrap();
        // Effects move on while commands arrive.
        if number % 3 == 0 {
            store
                .transact(|tx| {
                    let now = DateTimeUtc::default();
                    if let Some(effect) = tx.claim_next(&ClaimOptions::default(), now)? {
                        tx.succeed(&effect.id, now)?;
                    }
                    Ok(())
                })
                .await
                .unwrap();
        }
        number += 1;
    }
}

/// What must hold after any crash.
fn check(conn: &Connection) -> Result<i64, Error> {
    let integrity: String = conn.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    assert_eq!(integrity, "ok");
    let commands = count(conn, "SELECT COUNT(*) FROM receipts")?;
    assert_eq!(count(conn, "SELECT COUNT(*) FROM outbox")?, commands);
    assert_eq!(count(conn, "SELECT COUNT(*) FROM messages")?, commands);
    assert_eq!(count(conn, "SELECT COUNT(*) FROM items")?, commands);
    // The first command also made the thread.
    let events = count(conn, "SELECT COUNT(*) FROM events")?;
    assert_eq!(events, commands * 2 + i64::from(commands > 0));
    // Each command whole: its receipt points at its last event, and its rows and effect exist.
    let broken = count(
        conn,
        "SELECT COUNT(*) FROM receipts AS r WHERE r.status <> 'accepted'
           OR r.result_seq <> (SELECT MAX(seq) FROM events WHERE command_id = r.command_id)
           OR NOT EXISTS (SELECT 1 FROM outbox WHERE command_id = r.command_id
                AND id = 'effect:' || substr(r.command_id, 9))
           OR NOT EXISTS (SELECT 1 FROM messages
                WHERE id = 'message:' || substr(r.command_id, 9))
           OR NOT EXISTS (SELECT 1 FROM items WHERE id = 'item:' || substr(r.command_id, 9))",
    )?;
    assert_eq!(broken, 0);
    assert_eq!(
        count(
            conn,
            "SELECT COUNT(*) FROM events AS e
             WHERE NOT EXISTS (SELECT 1 FROM receipts WHERE command_id = e.command_id)"
        )?,
        0
    );
    Ok(commands)
}

#[test]
fn a_killed_writer_never_leaves_half_a_command() {
    on_all_cores(&DATABASES, async |_| kill_a_writer().await).unwrap();
}

async fn kill_a_writer() {
    let dir = folder().unwrap();
    let path = dir.join("store.sqlite");
    let path = path.to_str().unwrap().to_owned();
    drop(open(&path).await);
    let program = std::env::current_exe().unwrap();
    let mut total = 0;
    let mut acknowledged: i64 = -1;
    for round in 0..KILLS {
        let mut child = Command::new(&program)
            .args(["crash_child", "--exact", "--nocapture"])
            .env(DATABASE, &path)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let (first, started) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut last = None;
            for line in output.lines().map_while(Result::ok) {
                if let Some(number) = line.strip_prefix("committed ") {
                    last = number.parse::<i64>().ok();
                    let _ = first.send(());
                }
            }
            last
        });
        started
            .recv_timeout(Duration::from_secs(60))
            .expect("the child committed nothing");
        let mut wait = [0; 1];
        getrandom::fill(&mut wait).unwrap();
        std::thread::sleep(Duration::from_millis(u64::from(wait[0] % 80)));
        // Only the process this test started.
        child.kill().unwrap();
        child.wait().unwrap();
        if let Some(last) = reader.join().unwrap() {
            acknowledged = acknowledged.max(last);
        }
        let store = open(&path).await;
        total = store.read(check).await.unwrap();
        // What the child was told is committed is still there.
        assert!(
            total > acknowledged,
            "round {round}: {total} commands, {acknowledged} was acknowledged"
        );
        store.close().await.unwrap();
    }
    // A retry of a committed command changes nothing.
    let store = open(&path).await;
    let again = command(&templates(), total - 1);
    let done = store.transact(move |tx| tx.commit(again)).await.unwrap();
    assert!(!done.committed);
    assert_eq!(store.read(check).await.unwrap(), total);
    let receipt = store
        .read(move |conn| {
            reads::receipt(
                conn,
                &CommandId::new(format!("command:{}", total - 1)).unwrap(),
            )
        })
        .await
        .unwrap();
    assert!(receipt.is_some());
    println!("{total} commands survived {KILLS} kills");
}
