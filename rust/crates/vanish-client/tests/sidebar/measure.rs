//! How long the sidebar takes. Run with:
//! `cargo test --release -p vanish-client --test sidebar -- --ignored measure --nocapture`

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use vanish_client::sidebar::search::{Messages, search};
use vanish_client::sidebar::{Folders, ListOptions, ProjectGrouping, build};
use vanish_client::{
    ChatKey, ChatList, ConnectionStatus, Id, Phase, ServerKey, ServerSnapshot, SyncStatus,
};

use crate::case::read;

const NOW: i64 = 1_800_000_000_000;
const MINUTE: i64 = 60_000;
const THREADS: i64 = 2_000;
const PROJECTS: i64 = 60;

fn at(from_now: i64) -> Value {
    json!(vanish_client::contracts::DateTimeUtc::from_epoch_millis(NOW + from_now).unwrap())
}

/// Mostly settled, as after months of use: 10 % open, a few of them pinned, running or in groups.
fn thread(number: i64) -> Value {
    let mut thread: Value =
        serde_json::from_str(include_str!("../fixtures/thread-shell.json")).unwrap();
    let mut set = |name: &str, value: Value| thread[name] = value;
    let ago = -(number * 37 % 50_000 + 5) * MINUTE;
    set("id", json!(format!("thread-{number}")));
    set("projectId", json!(format!("project-{}", number % PROJECTS)));
    set(
        "title",
        json!(format!(
            "Fix the scroll position of list {number} after a resize"
        )),
    );
    set("branch", json!(format!("vanish/fix-scroll-{number}")));
    set("createdAt", at(ago - 60 * MINUTE));
    set("updatedAt", at(ago));
    set("latestUserMessageAt", at(ago - 10 * MINUTE));
    set("latestRunRequestedAt", at(ago - 10 * MINUTE));
    set("latestRunStartedAt", at(ago - 9 * MINUTE));
    set("latestRunCompletedAt", at(ago));
    set("lastVisitedAt", at(ago + MINUTE));
    match number % 100 {
        0..10 => {}
        10..14 => {
            set("snoozedAt", at(ago));
            set("snoozedUntil", at((number + 5) * MINUTE));
        }
        14..20 => set(
            "lineage",
            json!({
                "parentThreadId": format!("thread-{}", number - 10),
                "relationshipToParent": "subagent",
                "rootThreadId": format!("thread-{}", number - 10),
            }),
        ),
        _ => {
            set("settledOverride", json!("settled"));
            set("settledAt", at(ago + 2 * MINUTE));
        }
    }
    match number % 100 {
        0 => {
            set("pinnedAt", at(ago));
            set("pinOrderKey", json!(format!("a{}", number / 100 % 10)));
        }
        1 | 2 => {
            set("status", json!("running"));
            set("activeRunId", json!("run"));
            set("latestRunCompletedAt", Value::Null);
        }
        3..6 => set(
            "group",
            json!({ "id": format!("g{}", number / 400), "name": "Release" }),
        ),
        _ => {}
    }
    thread
}

fn project(number: i64) -> Value {
    let mut project: Value =
        serde_json::from_str(include_str!("../fixtures/project-shell.json")).unwrap();
    project["id"] = json!(format!("project-{number}"));
    project["title"] = json!(format!("app-{number}"));
    project["workspaceRoot"] = json!(format!("C:\\Work\\app-{number}"));
    project
}

fn server() -> ServerSnapshot {
    let config: Value =
        serde_json::from_str(include_str!("../fixtures/server-config.json")).unwrap();
    let id = |value: &Value| Id::from(value["id"].as_str().unwrap());
    ServerSnapshot {
        key: ServerKey::new("home"),
        label: "Home".to_owned(),
        this_machine: true,
        url: String::new(),
        connection: ConnectionStatus {
            phase: Phase::Connected,
            ..ConnectionStatus::default()
        },
        config: Some(Arc::new(read(&config))),
        chats: ChatList {
            status: SyncStatus::Live,
            threads: Arc::new(
                (0..THREADS)
                    .map(thread)
                    .map(|thread| (id(&thread), Arc::new(read(&thread))))
                    .collect(),
            ),
            projects: Arc::new(
                (0..PROJECTS)
                    .map(project)
                    .map(|project| (id(&project), Arc::new(read(&project))))
                    .collect(),
            ),
            ..ChatList::default()
        },
        clock_ahead: 0,
        notifications_error: None,
        ports: Vec::new(),
    }
}

fn time(name: &str, mut run: impl FnMut() -> usize) {
    const RUNS: usize = 300;
    let mut times: Vec<Duration> = Vec::with_capacity(RUNS);
    let mut rows = 0;
    for _ in 0..RUNS {
        let start = Instant::now();
        rows = std::hint::black_box(run());
        times.push(start.elapsed());
    }
    times.sort();
    println!(
        "{name}: {rows} rows, median {:?}, 95 % below {:?}",
        times[RUNS / 2],
        times[RUNS * 95 / 100],
    );
}

#[test]
#[ignore = "prints times, best in release"]
fn measure() {
    let servers = [server()];
    let closed = ListOptions {
        now: NOW,
        open: Some(ChatKey {
            server: ServerKey::new("home"),
            thread: "thread-7".into(),
        }),
        scope: Default::default(),
        hidden_servers: Default::default(),
        working_open: true,
        snoozed_open: false,
        settled_open: false,
        settled_shown: 10,
        toggled_groups: Default::default(),
        folders: None,
        working_shelf: true,
        grouping: ProjectGrouping::default(),
        drafts: Vec::new(),
        open_draft: None,
    };
    let open = ListOptions {
        snoozed_open: true,
        settled_open: true,
        settled_shown: 100,
        ..closed.clone()
    };
    let everything = ListOptions {
        settled_shown: usize::MAX,
        ..open.clone()
    };
    let folders = ListOptions {
        folders: Some(Folders::default()),
        ..closed.clone()
    };
    println!("{THREADS} threads in {PROJECTS} projects");
    for (name, options) in [
        ("cards, shelves closed", &closed),
        ("shelves open, 100 settled", &open),
        ("every thread listed", &everything),
        ("folders", &folders),
    ] {
        time(name, || build(&servers, options).rows.len());
        let (one, other) = (build(&servers, options), build(&servers, options));
        time(&format!("{name}, compared"), || {
            usize::from(one == other) * one.rows.len()
        });
    }
    for typed in ["scroll 1234", "resize", "scrol positoin", "zzzz"] {
        time(&format!("search \"{typed}\""), || {
            search(&servers, &closed, typed, Messages::default()).len()
        });
    }
}
