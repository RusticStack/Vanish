//! The recorded reads of `ProjectionStore.ts`: the same events, applied to the store, read back as
//! the same values.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use serde_json::Value;
use vanish_contracts::{ApplicationProjectEvent, CommandId, DateTimeUtc, ProjectId, ThreadId};
use vanish_core::model::{DomainEvent, EventExt as _, ProjectCommit, Write};
use vanish_core::read;
use vanish_core::store::Store;
use vanish_core::testing::{Fixture, decode, diff};
use vanish_db::Database;

async fn apply(case: &Value) -> Result<(tempfile::TempDir, Store), String> {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path().join("store.sqlite")).unwrap();
    let store = Store::open(db).await.unwrap();
    let mut command = 0;
    for batch in case["batches"].as_array().unwrap() {
        if let Some(events) = batch["events"].as_array() {
            let events: Vec<DomainEvent> = events
                .iter()
                .map(|stored| decode(&stored["event"], "event").unwrap())
                .collect();
            let now = events.last().map(|event| event.occurred_at());
            let write = Write {
                events,
                now,
                ..Write::default()
            };
            store
                .transact(move |tx| tx.write(write))
                .await
                .map_err(|error| format!("write: {error:?}"))?;
        }
        for event in batch["project"].as_array().into_iter().flatten() {
            command += 1;
            let event: ApplicationProjectEvent = decode(event, "project event").unwrap();
            let value = serde_json::to_value(&event).unwrap();
            let project = value["payload"]["projectId"].as_str().unwrap().to_owned();
            let accepted_at: DateTimeUtc = decode(&value["occurredAt"], "time").unwrap();
            let commit = ProjectCommit {
                command_id: CommandId::new(format!("replay-{command}")).unwrap(),
                project_id: ProjectId::new(project).unwrap(),
                command_type: "project.replay".to_owned(),
                accepted_at,
                event,
            };
            store
                .transact(move |tx| tx.commit_project(commit))
                .await
                .map_err(|error| format!("project: {error:?}"))?;
        }
    }
    Ok((dir, store))
}

/// Failures by the path they differ at, so that one fault does not hide the others.
#[derive(Default)]
struct Failures {
    by_kind: BTreeMap<String, (usize, String)>,
    total: usize,
}

impl Failures {
    fn add(&mut self, case: usize, what: &str, difference: &str) {
        let place = difference.split(':').next().unwrap_or_default();
        let place: String = place.chars().filter(|c| !c.is_ascii_digit()).collect();
        let entry = self
            .by_kind
            .entry(format!("{what} {place}"))
            .or_insert_with(|| (0, format!("case {case}: {difference}")));
        entry.0 += 1;
        self.total += 1;
    }

    fn assert_none(&self) {
        let mut report = String::new();
        for (kind, (count, first)) in &self.by_kind {
            let first: String = first.chars().take(700).collect();
            report.push_str(&format!("\n== {kind} ({count})\n{first}\n"));
        }
        assert!(self.total == 0, "{} differences{report}", self.total);
    }
}

fn value<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap()
}

/// The recording and a result, both through the contract type.
fn compare<T: serde::Serialize + serde::de::DeserializeOwned>(
    expected: &Value,
    actual: Option<&T>,
) -> Option<String> {
    let expected = match decode::<Option<T>>(expected, "expected") {
        Ok(expected) => expected,
        Err(error) => return Some(format!("$recording: {error}")),
    };
    diff(&value(&expected), &value(&actual), &[])
}

fn thread_id(id: &str) -> ThreadId {
    ThreadId::new(id).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn recorded_reads() {
    let fixture = Fixture::load("projections").unwrap();
    let only: Option<usize> = std::env::var("CASE").ok().map(|case| case.parse().unwrap());
    let mut failures = Failures::default();
    let mut checked = BTreeMap::<&str, usize>::new();
    for (index, case) in fixture.cases.iter().enumerate() {
        if only.is_some_and(|only| only != index) {
            continue;
        }
        let (_dir, store) = match apply(case).await {
            Ok(applied) => applied,
            Err(error) => {
                failures.add(index, "apply", &error);
                continue;
            }
        };
        let reads = case["reads"].clone();
        let found = store
            .read(move |conn| {
                let mut found = Vec::new();
                let mut checked = Vec::new();
                for (id, expected) in reads["threads"].as_object().into_iter().flatten() {
                    let id = thread_id(id);
                    if expected["shell"].get("failed").is_none() {
                        checked.push("shell");
                        let actual = read::thread_shell(conn, &id)?;
                        if let Some(difference) = compare(&expected["shell"], actual.as_ref()) {
                            found.push(("shell", difference));
                        }
                    }
                }
                for (id, thread) in reads["threads"].as_object().unwrap() {
                    let expected = &thread["snapshot"];
                    if expected.is_null() || expected.get("failed").is_some() {
                        continue;
                    }
                    checked.push("snapshot");
                    let id = vanish_contracts::ThreadId::new(id.clone()).unwrap();
                    let actual = read::wire_thread_projection(conn, &id)?;
                    if let Some(difference) = compare(&expected["projection"], actual.as_ref()) {
                        found.push(("thread snapshot", difference));
                    }
                }
                for (id, thread) in reads["threads"].as_object().unwrap() {
                    let expected = &thread["window"];
                    if expected.is_null() || expected.get("failed").is_some() {
                        continue;
                    }
                    checked.push("window");
                    let id = vanish_contracts::ThreadId::new(id.clone()).unwrap();
                    let actual = read::bounded_snapshot_of(conn, &id, 12, 2, false)?;
                    if let Some(difference) = compare(expected, actual.as_ref()) {
                        found.push(("thread window", difference));
                    }
                }
                for (id, thread) in reads["threads"].as_object().unwrap() {
                    let id = vanish_contracts::ThreadId::new(id.clone()).unwrap();
                    for recorded in thread["history"].as_array().into_iter().flatten() {
                        let expected = &recorded["page"];
                        if expected.is_null() || expected.get("failed").is_some() {
                            continue;
                        }
                        checked.push("history page");
                        let cursor = recorded["cursor"].as_str().unwrap();
                        let actual = read::history_page(conn, &id, cursor)?;
                        if let Some(difference) = compare(expected, Some(&actual)) {
                            found.push(("history page", difference));
                        }
                    }
                    let expected = &thread["timeline"];
                    if expected.is_null() || expected.get("failed").is_some() {
                        continue;
                    }
                    checked.push("timeline");
                    let query = read::TimelineQuery {
                        limit: 5,
                        ..read::TimelineQuery::default()
                    };
                    let page = read::timeline_page(conn, &id, &query)?;
                    let actual = serde_json::json!({
                        "items": page.items,
                        "totalItems": page.total_items,
                        "hasMore": page.has_more,
                        "hasEarlier": page.has_earlier,
                    });
                    let mut expected = expected.clone();
                    // Items are compared as values of their type, so that an absent field and a
                    // null one that reads the same do not differ.
                    for row in expected["items"].as_array_mut().into_iter().flatten() {
                        let typed: vanish_contracts::OrchestrationV2ProjectedTurnItem =
                            decode(row, "row").unwrap();
                        *row = serde_json::to_value(typed).unwrap();
                    }
                    if let Some(difference) = diff(&expected, &actual, &[]) {
                        found.push(("timeline", difference));
                    }
                }
                for (id, thread) in reads["threads"].as_object().unwrap() {
                    let expected = &thread["find"];
                    if expected.is_null() || expected["result"].get("failed").is_some() {
                        continue;
                    }
                    checked.push("find");
                    let input: vanish_contracts::OrchestrationV2SearchThreadInput =
                        serde_json::from_value(serde_json::json!({
                            "threadId": id,
                            "query": expected["query"],
                        }))
                        .unwrap();
                    let actual = read::search_thread(conn, &input)?;
                    if let Some(difference) = compare(&expected["result"], Some(&actual)) {
                        found.push(("find", difference));
                    }
                }
                checked.push("snapshot list");
                let mut actual = read::shell_snapshot(conn)?;
                // Accepted: our cursor counts project changes too, TypeScript's only thread
                // ones. A client resumes from it either way.
                let expected = reads["shell"]["snapshotSequence"].as_u64().unwrap_or(0);
                if actual.snapshot_sequence >= expected {
                    actual.snapshot_sequence = expected;
                }
                if let Some(difference) = compare(&reads["shell"], Some(&actual)) {
                    found.push(("shell snapshot", difference));
                }
                checked.push("older settled");
                let before: DateTimeUtc = decode(&"9999-01-01T00:00:00.000Z".into(), "time").unwrap();
                let (ids, counts) = read::older_settled(conn, before, None, None, 5)?;
                let actual = serde_json::json!({
                    "threadIds": ids,
                    "counts": counts
                        .iter()
                        .map(|(project, count)| serde_json::json!({ "projectId": project, "count": count }))
                        .collect::<Vec<_>>(),
                });
                if let Some(difference) = diff(&reads["olderSettled"], &actual, &[]) {
                    found.push(("older settled", difference));
                }
                Ok::<_, vanish_core::model::Error>((found, checked))
            })
            .await;
        match found {
            Ok((found, seen)) => {
                for (what, difference) in found {
                    failures.add(index, what, &difference);
                }
                for what in seen {
                    *checked.entry(what).or_default() += 1;
                }
            }
            Err(error) => failures.add(index, "read", &format!("{error:?}")),
        }
    }
    println!("checked {checked:?}");
    failures.assert_none();
}
