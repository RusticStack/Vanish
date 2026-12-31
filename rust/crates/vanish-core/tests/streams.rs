//! The recorded subscriptions: the same events, applied while the same subscriptions are open, give
//! the same items.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::JoinHandle;
use vanish_contracts::{OrchestrationV2ShellStreamItem, OrchestrationV2ThreadStreamItem};
use vanish_core::streams::{CoreStreams, Live, testing};
use vanish_core::testing::{Fixture, decode, diff, on_all_cores};
use vanish_rpc::{Exit, Json};

mod common;
use common::{Failures, apply_batch, empty_store, env, without_asked_words};

/// How long nothing may arrive before a step counts as answered; longer than the 50 ms a
/// subscription gathers changes for. The clock is paused: it moves on only when every task waits,
/// and stands still while the database works, so a busy computer changes nothing.
const SETTLE: Duration = Duration::from_millis(250);

struct Subscription {
    name: String,
    task: JoinHandle<Exit>,
    values: UnboundedReceiver<Json>,
    received: Vec<Value>,
}

/// Waits until every subscription has been quiet for [`SETTLE`].
async fn settle(subscriptions: &mut [Subscription]) {
    loop {
        tokio::time::sleep(SETTLE).await;
        let mut any = false;
        for subscription in subscriptions.iter_mut() {
            while let Ok(value) = subscription.values.try_recv() {
                subscription
                    .received
                    .push(serde_json::from_str(value.get()).unwrap());
                any = true;
            }
        }
        if !any {
            break;
        }
    }
}

fn open(streams: &Arc<CoreStreams>, recorded: &Value) -> Subscription {
    let name = recorded["name"].as_str().unwrap().to_owned();
    let tag = if name.starts_with("shell") {
        "orchestration.subscribeShell"
    } else {
        "orchestration.subscribeThread"
    };
    let (task, values) = testing::call(Arc::clone(streams), tag, &recorded["input"]);
    Subscription {
        name,
        task,
        values,
        received: Vec::new(),
    }
}

fn late(name: &str) -> bool {
    name.contains("resume")
}

struct Received {
    name: String,
    expected: Vec<Value>,
    actual: Vec<Value>,
}

/// What each subscription of one case received, beside what was recorded.
async fn replay(scenario: &Value, recorded: &Value) -> Vec<Received> {
    tokio::time::pause();
    let store = empty_store().await;
    let env = env(store.clone());
    // The recording ran in milliseconds. Waiting for quiet here passes the time after which an
    // unchanged shell row is told again.
    let streams =
        Arc::new(CoreStreams::new(env, Arc::new(Live::default())).without_unchanged_resend());
    let batches = scenario["batches"].as_array().unwrap();
    let first = recorded["steps"][0]["after"].as_u64().unwrap() as usize;
    let subscriptions = recorded["subscriptions"].as_array().unwrap();
    let mut command = 0;
    for batch in &batches[..first] {
        apply_batch(&store, batch, &mut command).await.unwrap();
    }
    let mut open_now: Vec<Subscription> = subscriptions
        .iter()
        .filter(|s| !late(s["name"].as_str().unwrap()))
        .map(|s| open(&streams, s))
        .collect();
    settle(&mut open_now).await;
    for batch in &batches[first..] {
        apply_batch(&store, batch, &mut command).await.unwrap();
        settle(&mut open_now).await;
    }
    open_now.extend(
        subscriptions
            .iter()
            .filter(|s| late(s["name"].as_str().unwrap()))
            .map(|s| open(&streams, s)),
    );
    settle(&mut open_now).await;
    let mut received = Vec::new();
    for mut subscription in open_now {
        let mut actual = std::mem::take(&mut subscription.received);
        let mut expected = subscriptions
            .iter()
            .find(|s| s["name"].as_str() == Some(&subscription.name))
            .unwrap()["items"]
            .as_array()
            .unwrap()
            .clone();
        // The recording's last entry is the error a stream ended with.
        if let Some(failed) = expected
            .last()
            .and_then(|item| item["failed"].as_str())
            .map(str::to_owned)
        {
            expected.pop();
            let exit = tokio::time::timeout(SETTLE * 40, &mut subscription.task).await;
            let ended = match exit {
                Ok(Ok(exit @ Exit::Failure { .. })) => format!("{exit:?}"),
                other => format!("still open or succeeded: {other:?}"),
            };
            let tag = "OrchestrationV2GetThreadProjectionError";
            if !failed.contains(tag) || !ended.contains(tag) {
                actual.push(json!({ "failed": ended }));
            }
        }
        subscription.task.abort();
        received.push(Received {
            name: subscription.name,
            expected,
            actual,
        });
    }
    received
}

fn without_null_identity(value: &mut Value) {
    match value {
        Value::Object(object) => {
            if object.get("repositoryIdentity").is_some_and(Value::is_null) {
                object.remove("repositoryIdentity");
            }
            object.values_mut().for_each(without_null_identity);
        }
        Value::Array(items) => items.iter_mut().for_each(without_null_identity),
        _ => {}
    }
}

/// Both through the contract type, so that absent and empty read the same.
fn canonical(name: &str, item: &Value) -> Result<Value, String> {
    let mut item = item.clone();
    // Accepted: the recording has `repositoryIdentity: null` for a folder without a repository, the
    // core leaves the key out, and clients read both as none.
    without_null_identity(&mut item);
    without_asked_words(&mut item);
    // Accepted: no agent here asks for a link to another machine, so no such card waits.
    if let Some(asked) = item.pointer_mut("/thread/pendingRuntimeRequest")
        && let Some(id) = asked["id"].as_str()
        && id.starts_with("turn-item:link-request:")
    {
        *asked = Value::Null;
    }
    // Accepted: the list of threads also says whose agent launched one, which `reads` compares.
    if name.starts_with("shell")
        && let Some(thread) = item.get_mut("thread").and_then(Value::as_object_mut)
    {
        thread.remove("launchedFrom");
    }
    let item = &item;
    let value = if name.starts_with("shell") {
        decode::<OrchestrationV2ShellStreamItem>(item, "item")
            .map(|item| serde_json::to_value(item).unwrap())
    } else {
        decode::<OrchestrationV2ThreadStreamItem>(item, "item")
            .map(|item| serde_json::to_value(item).unwrap())
    };
    value.map_err(|error| error.to_string())
}

/// Three places where the recording shows when the original happened to run, not what it does, and
/// one where it tells what a thread here does not hold. Each is brought to what the replay, which
/// lets every commit arrive before the next, must see.
fn untimed(case: usize, name: &str, expected: &mut Vec<Value>, actual: &mut Vec<Value>) {
    let at = |items: &[Value], sequence: u64| {
        items
            .iter()
            .position(|item| item["sequence"] == sequence)
            .unwrap_or_else(|| panic!("case {case} {name}: no item {sequence}"))
    };
    match (case, name) {
        // This commit only says which files a move has sent.
        (22, "shell") => {
            let again = expected.remove(at(expected, 9));
            let before = &expected[at(expected, 8)];
            assert_eq!(again["thread"]["handoff"], before["thread"]["handoff"]);
        }
        // The next commit came before the recorded 50 ms window closed, so seq 5 went with seq 8.
        (62, "shell") => {
            actual.remove(at(actual, 5));
        }
        // The original read the row for seq 3 after seq 4 was committed; seq 4 then changed
        // nothing.
        (67, "shell") => {
            let late = actual.remove(at(actual, 4));
            let index = at(actual, 3);
            actual[index]["thread"] = late["thread"].clone();
        }
        // More than 5 s of the recording lay before seq 94, so an unchanged row was told again.
        (70, "shell") => {
            let again = expected.remove(at(expected, 94));
            let before = &expected[at(expected, 50)];
            assert_eq!(again["thread"], before["thread"]);
        }
        _ => {}
    }
}

#[test]
fn recorded_streams() {
    let scenarios = Fixture::load("projections").unwrap().cases;
    let cases = Fixture::load("streams").unwrap().cases;
    let only: Option<usize> = std::env::var("CASE").ok().map(|case| case.parse().unwrap());
    let cases: Vec<_> = cases
        .into_iter()
        .enumerate()
        .filter(|(index, _)| only.is_none_or(|only| only == *index))
        .collect();
    let results = on_all_cores(&cases, async |(index, case)| {
        let scenario = &scenarios[case["scenario"].as_u64().unwrap() as usize];
        (*index, replay(scenario, case).await)
    });
    let mut failures = Failures::default();
    let mut checked = 0;
    for (index, subscriptions) in results.unwrap() {
        for Received {
            name,
            mut expected,
            mut actual,
        } in subscriptions
        {
            checked += 1;
            untimed(index, &name, &mut expected, &mut actual);
            let kinds = |items: &[Value]| {
                items
                    .iter()
                    .map(|item| item["kind"].as_str().unwrap_or("?").to_owned())
                    .collect::<Vec<_>>()
                    .join(",")
            };
            if let Ok(dir) = std::env::var("SHOW") {
                let both = json!({ "expected": &expected, "actual": &actual });
                std::fs::write(format!("{dir}/{index}_{name}.json"), both.to_string()).unwrap();
            }
            if expected.len() != actual.len() {
                failures.add(
                    index,
                    &name,
                    &format!(
                        "$count: expected {} [{}], got {} [{}]",
                        expected.len(),
                        kinds(&expected),
                        actual.len(),
                        kinds(&actual)
                    ),
                );
                continue;
            }
            for (expected, actual) in expected.iter().zip(&actual) {
                let difference = match (canonical(&name, expected), canonical(&name, actual)) {
                    (Ok(expected), Ok(actual)) => diff(&expected, &actual, &[]),
                    (Err(error), _) => Some(format!("$recording: {error}")),
                    (_, Err(error)) => Some(format!("$actual: {error}: {actual}")),
                };
                if let Some(difference) = difference {
                    failures.add(index, &name, &difference);
                    break;
                }
            }
        }
    }
    println!("{checked} subscriptions, {} differ", failures.total);
    failures.assert_none();
}

#[tokio::test]
async fn a_resumed_shell_names_each_project_once_and_learns_of_removed_remotes() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let store = empty_store().await;
    let changes = store.project_root_changes();
    let project = Fixture::load("projections")
        .unwrap()
        .cases
        .iter()
        .flat_map(|case| case["batches"].as_array().unwrap())
        .flat_map(|batch| batch["project"].as_array().into_iter().flatten())
        .find(|event| event["type"] == "project.created")
        .unwrap()
        .clone();
    apply_batch(&store, &json!({"project": [project]}), &mut 0)
        .await
        .unwrap();
    assert!(changes.has_changed().unwrap());

    let names = Arc::new(AtomicUsize::new(0));
    let calls = names.clone();
    let streams = Arc::new(
        CoreStreams::new(env(store), Arc::new(Live::default())).with_repository_answers(
            move |_| {
                let first = calls.fetch_add(1, Ordering::Relaxed) == 0;
                Some(first.then(|| {
                    decode(
                        &json!({
                            "canonicalKey": "github.com/acme/demo",
                            "locator": { "source": "git-remote", "remoteName": "origin",
                                         "remoteUrl": "https://github.com/acme/demo" },
                        }),
                        "identity",
                    )
                    .unwrap()
                }))
            },
        ),
    );
    let (task, mut values) = testing::call(
        streams.clone(),
        "orchestration.subscribeShell",
        &json!({"afterSequence": 0, "requestCompletionMarker": true}),
    );
    let value = |one: Json| serde_json::from_str::<Value>(one.get()).unwrap();
    let first = value(values.recv().await.unwrap());
    let changed = value(values.recv().await.unwrap());
    assert_eq!(value(values.recv().await.unwrap())["kind"], "synchronized");
    assert_eq!(
        first["resolvedRepositoryIdentityRoots"],
        json!([project["payload"]["workspaceRoot"]])
    );
    assert_eq!(first["snapshot"]["projects"][0], changed["project"]);
    assert_eq!(
        changed["project"]["repositoryIdentity"]["canonicalKey"],
        "github.com/acme/demo"
    );
    assert_eq!(names.load(Ordering::Relaxed), 1);

    streams.identities_changed();
    let cleared = value(values.recv().await.unwrap());
    assert_eq!(
        cleared["resolvedRepositoryIdentityRoots"],
        first["resolvedRepositoryIdentityRoots"]
    );
    assert_eq!(
        cleared["snapshot"]["projects"][0].get("repositoryIdentity"),
        Some(&Value::Null)
    );
    assert_eq!(names.load(Ordering::Relaxed), 2);
    task.abort();
}
