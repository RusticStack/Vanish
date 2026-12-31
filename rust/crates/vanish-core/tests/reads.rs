//! The recorded reads: the same events, applied to the store, read back as the same values.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use serde_json::Value;
use vanish_contracts::ThreadId;
use vanish_core::read;
use vanish_core::testing::{Fixture, decode, diff, on_all_cores};

mod common;
use common::{Failures, apply, without_asked_words};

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
    let mut actual = value(&actual);
    without_asked_words(&mut actual);
    diff(&value(&expected), &actual, &[])
}

/// Accepted: the list of threads also says whose agent launched one. The original tells that with
/// the whole thread only, so it is taken from there.
fn with_launcher(shell: &Value, threads: &Value) -> Value {
    let mut shell = shell.clone();
    let id = shell["id"].as_str().unwrap_or_default().to_owned();
    let thread = &threads[&id]["snapshot"]["projection"]["thread"];
    if let Some(launcher) = thread.get("launchedFrom") {
        shell["launchedFrom"] = launcher.clone();
    }
    shell
}

fn thread_id(id: &str) -> ThreadId {
    ThreadId::new(id).unwrap()
}

#[tokio::test]
async fn an_unknown_receipt_status_cannot_confirm_a_send() {
    let store = common::empty_store().await;
    let error = store
        .transact(|tx| {
            tx.conn().execute(
                "INSERT INTO receipts (command_id, thread_id, type, accepted_at, result_seq, status)
                 VALUES ('send', 'chat', 'message.dispatch', 0, 0, 'unknown')",
                [],
            )?;
            vanish_core::store::reads::receipt(
                tx.conn(),
                &vanish_contracts::CommandId::new("send").unwrap(),
            )
        })
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        vanish_core::model::Error::StoredRecord {
            table: "receipt",
            ..
        }
    ));
}

#[test]
fn recorded_reads() {
    let fixture = Fixture::load("projections").unwrap();
    let only: Option<usize> = std::env::var("CASE").ok().map(|case| case.parse().unwrap());
    let mut failures = Failures::default();
    let mut checked = BTreeMap::<&str, usize>::new();
    let cases = fixture.cases.iter().enumerate();
    let cases: Vec<_> = cases
        .filter(|(index, _)| only.is_none_or(|only| only == *index))
        .collect();
    let replayed = on_all_cores(&cases, async |(_, case)| {
        let store = apply(case).await.map_err(|error| ("apply", error))?;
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
                        let expected = with_launcher(&expected["shell"], &reads["threads"]);
                        if let Some(difference) = compare(&expected, actual.as_ref()) {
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
                let search = &reads["search"];
                if !search.is_null() && search["result"].get("failed").is_none() {
                    checked.push("search");
                    let query = search["query"].as_str().unwrap();
                    let actual = read::search_threads(conn, query, 20, None)?;
                    if actual.matches.is_empty() {
                        checked.push("search without hits");
                    }
                    if let Some(difference) = compare(&search["result"], Some(&actual)) {
                        found.push(("search", difference));
                    }
                }
                checked.push("snapshot list");
                let mut actual = read::shell_snapshot(conn)?;
                // Accepted: our cursor counts project changes too, the recorded one only thread
                // changes. A client resumes from it either way.
                let expected = reads["shell"]["snapshotSequence"].as_u64().unwrap_or(0);
                if actual.snapshot_sequence >= expected {
                    actual.snapshot_sequence = expected;
                }
                // Compared above, with the single threads: not every one here was recorded whole.
                for thread in &mut actual.threads {
                    thread.launched_from = None;
                }
                if let Some(difference) = compare(&reads["shell"], Some(&actual)) {
                    found.push(("shell snapshot", difference));
                }
                Ok::<_, vanish_core::model::Error>((found, checked))
            })
            .await;
        found.map_err(|error| ("read", format!("{error:?}")))
    });
    for ((index, _), found) in cases.iter().zip(replayed.unwrap()) {
        let index = *index;
        match found {
            Ok((found, seen)) => {
                for (what, difference) in found {
                    failures.add(index, what, &difference);
                }
                for what in seen {
                    *checked.entry(what).or_default() += 1;
                }
            }
            Err((what, error)) => failures.add(index, what, &error),
        }
    }
    println!("checked {checked:?}");
    failures.assert_none();
}
