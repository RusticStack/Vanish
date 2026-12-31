//! The pull requests of chats against a fake `gh` and a clock the tests move.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use vanish_contracts::OrchestrationV2Command;
use vanish_core::dispatch::CommandSink as _;
use vanish_core::model::Clock as _;
use vanish_core::testing::decode;
use vanish_github::model::CheckStatus;

mod chats;
use chats::fake::{Fake, check_run, detail_routes, reference};
use chats::{
    MINUTE, START, checkout, command, counted, link, merged, pull, server, start, thread, write,
};

const REPOSITORIES: [&str; 4] = ["o/r", "o/web", "me/tool", "team/api"];

#[tokio::test]
async fn thirty_open_ones_in_fifty_chats_take_two_requests() {
    let of = |i: u64| (REPOSITORIES[usize::try_from(i % 4).unwrap()], 1 + i % 30);
    let threads = (0..50)
        .map(|i| {
            let (repository, number) = of(i % 30);
            thread(
                &format!("thread:{i}"),
                json!({ "pullRequests": [link(repository, number)] }),
            )
        })
        .collect();
    let server = server(threads).await;
    let pulls: Vec<_> = (0..30).map(|i| (of(i).0, pull(of(i).0, of(i).1))).collect();
    server.world(&pulls);
    server.quiet().await;
    assert_eq!(
        server.fake.calls().len(),
        2,
        "30 pull requests, 25 in a request"
    );
    assert_eq!(server.link("thread:49").await["snapshot"]["state"], "open");

    // Nobody looks, so the badges wait.
    assert_eq!(server.after(5 * MINUTE).await, 0);
    assert_eq!(server.after(10 * MINUTE).await, 2);
    server.pulls.somebody_looks();
    server.quiet().await;
    assert_eq!(server.after(5 * MINUTE).await, 2);

    let done: Vec<_> = pulls
        .iter()
        .map(|(repository, pull)| (*repository, merged(pull.clone(), "2026-01-01T00:21:00Z")))
        .collect();
    server.world(&done);
    server.pulls.somebody_looks();
    assert_eq!(server.after(5 * MINUTE).await, 2);
    assert_eq!(
        server.link("thread:49").await["snapshot"]["state"],
        "merged"
    );
    assert_eq!(server.quiet().await, None, "a timer is left");
    server.pulls.somebody_looks();
    assert_eq!(server.after(24 * 60 * MINUTE).await, 0);
}

#[tokio::test]
async fn without_an_open_one_nothing_is_started() {
    let server = server(vec![thread("thread:1", json!({}))]).await;
    assert_eq!(server.quiet().await, None);
    server.pulls.somebody_looks();
    assert_eq!(server.after(24 * 60 * MINUTE).await, 0);
}

#[tokio::test]
async fn one_that_cannot_be_read_leaves_the_others_alone() {
    let mut server = server(vec![
        thread("thread:1", json!({ "pullRequests": [link("o/r", 1)] })),
        thread("thread:2", json!({ "pullRequests": [link("o/gone", 2)] })),
    ])
    .await;
    server.world(&[("o/r", pull("o/r", 1))]);
    server.quiet().await;
    assert_eq!(
        server.link("thread:1").await["snapshot"]["title"],
        "Change 1"
    );
    assert!(server.link("thread:2").await["snapshot"].is_null());
    // The missing one is asked for again only by a look.
    server.send("thread.archive", "thread:1", json!({})).await;
    assert_eq!(server.quiet().await, None);
    assert_eq!(server.after(20 * MINUTE).await, 0);
    server.world(&[("o/gone", pull("o/gone", 2))]);
    server.pulls.somebody_looks();
    assert_eq!(server.after(0).await, 1);
    assert_eq!(
        server.link("thread:2").await["snapshot"]["title"],
        "Change 2"
    );
}

#[tokio::test]
async fn failures_back_off_and_a_limit_stops_every_request() {
    let server = server(vec![thread(
        "thread:1",
        json!({ "pullRequests": [link("o/r", 1)] }),
    )])
    .await;
    let failing = json!([{ "when": [""], "status": 502, "body": {} }]);
    server.fake.routes(failing).unwrap();
    server.quiet().await;
    let mut tries = Vec::new();
    for minute in 1..=30 {
        if server.after(MINUTE).await > 0 {
            tries.push(minute);
        }
    }
    assert_eq!(tries, [1, 3, 7, 15, 30]);
    // vanish-github keeps to the limit by the clock of the PC.
    let started = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let started = i64::try_from(started).unwrap();
    server
        .after(started - server.clock.now().epoch_millis())
        .await;
    let limited = json!([{
        "when": [""], "status": 403, "headers": { "retry-after": "3" },
        "body": { "message": "You have exceeded a secondary rate limit" },
    }]);
    server.fake.routes(limited).unwrap();
    server.pulls.refresh(vec![reference("o/r", 1)]);
    assert_eq!(server.after(0).await, 1);
    server.fake.routes(json!([])).unwrap();
    server.world(&[("o/r", pull("o/r", 1))]);
    server.pulls.refresh(vec![reference("o/r", 1)]);
    assert_eq!(server.after(0).await, 0);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(server.after(MINUTE).await, 1);
    assert_eq!(server.link("thread:1").await["snapshot"]["state"], "open");
}

#[tokio::test]
async fn a_settled_chat_is_read_once_more_and_then_left() {
    let mut server = server(vec![thread(
        "thread:1",
        json!({ "pullRequests": [link("o/r", 1)] }),
    )])
    .await;
    server.world(&[("o/r", pull("o/r", 1))]);
    server.quiet().await;
    server.world(&[("o/r", merged(pull("o/r", 1), "2026-01-01T00:00:30Z"))]);
    server.send("thread.settle", "thread:1", json!({})).await;
    assert_eq!(server.after(0).await, 1);
    assert_eq!(server.link("thread:1").await["snapshot"]["state"], "merged");
    assert_eq!(server.quiet().await, None);
}

#[tokio::test]
async fn a_watch_tells_once_what_changed_also_after_a_restart() {
    let mut server = server(vec![thread("thread:1", json!({}))]).await;
    let check = |status: &str, conclusion: Option<&str>| {
        detail_routes(vec![check_run("build", status, conclusion)], Vec::new())
    };
    server.fake.routes(check("IN_PROGRESS", None)).unwrap();
    server.world(&[("o/r", counted(pull("o/r", 1), "IN_PROGRESS", "aaaaaaa"))]);
    server.watch("thread:1", None).await;
    let next = server.quiet().await;
    assert!(server.told("thread:1").await.is_empty());
    assert_eq!(
        server.link("thread:1").await["watch"]["checksPending"],
        true
    );
    assert!(*server.pulls.checks_running().borrow());
    assert!(next.is_some_and(|next| next <= MINUTE), "{next:?}");
    // Counters that did not move cost the one shared request.
    assert_eq!(server.after(MINUTE).await, 1);

    server
        .fake
        .routes(check("COMPLETED", Some("FAILURE")))
        .unwrap();
    server.world(&[("o/r", counted(pull("o/r", 1), "FAILURE", "aaaaaaa"))]);
    server.after(MINUTE).await;
    let told = server.told("thread:1").await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("build"), "{told:?}");

    // A server that starts again finds the watch and has nothing new to tell.
    let fake = Fake {
        github: server.fake.restarted(),
        dir: std::mem::replace(&mut server.fake.dir, tempfile::tempdir().unwrap()),
    };
    let (store, clock) = (server.store.clone(), Arc::clone(&server.clock));
    drop(server);
    let server = start(store, clock, fake).await;
    server.quiet().await;
    server.after(5 * MINUTE).await;
    assert_eq!(server.told("thread:1").await.len(), 1);

    server.world(&[("o/r", merged(pull("o/r", 1), "2026-01-01T00:08:00Z"))]);
    server.after(5 * MINUTE).await;
    let told = server.told("thread:1").await;
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(
        told[1].contains("merged") && told[1].contains("bbbbbbb"),
        "{told:?}"
    );
    assert!(server.link("thread:1").await["watch"].is_null());
    assert_eq!(server.quiet().await, None);
}

#[tokio::test]
async fn a_watch_that_was_put_away_goes_on_when_its_chat_comes_back() {
    let mut server = server(vec![thread("thread:1", json!({}))]).await;
    let check = |status: &str, conclusion: Option<&str>| {
        detail_routes(vec![check_run("build", status, conclusion)], Vec::new())
    };
    server.fake.routes(check("IN_PROGRESS", None)).unwrap();
    server.world(&[("o/r", counted(pull("o/r", 1), "IN_PROGRESS", "aaaaaaa"))]);
    server.watch("thread:1", None).await;
    server.quiet().await;
    let started = server.link("thread:1").await["watch"]["startedAt"].clone();

    let by_user = json!({ "reason": "user" });
    for (away, back, how) in [
        ("settle", "unsettle", by_user),
        ("archive", "unarchive", json!({})),
    ] {
        server
            .send(&format!("thread.{away}"), "thread:1", json!({}))
            .await;
        server.quiet().await;
        assert!(server.link("thread:1").await["watch"].is_null(), "{away}");
        assert_eq!(server.after(24 * 60 * MINUTE).await, 0, "{away}");
        server
            .send(&format!("thread.{back}"), "thread:1", how)
            .await;
        let watch = server.link("thread:1").await["watch"].clone();
        assert_eq!(watch["startedAt"], started, "{back}");
        assert!(watch["putAwayAt"].is_null(), "{watch}");
        server.quiet().await;
    }
    assert!(server.told("thread:1").await.is_empty());

    // What happened meanwhile is told, also when a message brings the chat back.
    server.send("thread.settle", "thread:1", json!({})).await;
    server
        .fake
        .routes(check("COMPLETED", Some("FAILURE")))
        .unwrap();
    server.world(&[("o/r", counted(pull("o/r", 1), "FAILURE", "aaaaaaa"))]);
    server.after(60 * MINUTE).await;
    server.message("thread:1", "Go on").await;
    server.quiet().await;
    let told = server.told("thread:1").await;
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told[1].contains("build"), "{told:?}");

    // One the user ended stays ended.
    let ended = json!({
        "host": "github.com", "repository": "o/r", "number": 1, "watching": false,
    });
    server
        .send("thread.pull-request.watch", "thread:1", ended)
        .await;
    server.send("thread.archive", "thread:1", json!({})).await;
    server.send("thread.unarchive", "thread:1", json!({})).await;
    assert!(server.link("thread:1").await["watch"].is_null());
}

const UNTIL_CHANGE: &str = "9999-12-31T23:59:59.001Z";

/// A comment as the batched read answers it for a chat that waits for one.
fn commented(mut pull: Value, login: &str, at: &str) -> Value {
    pull["updatedAt"] = json!(at);
    pull["latestComments"] = json!({ "nodes": [{
        "id": "comment:1", "author": { "login": login }, "body": "Please rename this",
        "createdAt": at, "lastEditedAt": null, "isMinimized": false,
    }] });
    pull
}

#[tokio::test]
async fn a_chat_sleeps_until_its_pull_request_changes_also_after_a_restart() {
    let mut server = server(vec![
        thread("thread:1", json!({ "pullRequests": [link("o/r", 1)] })),
        thread("thread:2", json!({ "pullRequests": [link("o/web", 2)] })),
    ])
    .await;
    // Said before the user put the chat to sleep, so it is no news.
    let one = commented(pull("o/r", 1), "someone", "2026-01-01T00:00:30Z");
    server.world(&[("o/r", one.clone()), ("o/web", pull("o/web", 2))]);
    server.quiet().await;
    server.after(MINUTE).await;
    assert_eq!(server.fake.count("fragment Latest"), 0);
    let until = json!({ "snoozedUntil": UNTIL_CHANGE });
    server
        .send("thread.snooze", "thread:1", until.clone())
        .await;
    assert_eq!(server.after(15 * MINUTE).await, 1, "one request, as before");
    assert_eq!(server.fake.count("fragment Latest"), 1);

    let fake = Fake {
        github: server.fake.restarted(),
        dir: std::mem::replace(&mut server.fake.dir, tempfile::tempdir().unwrap()),
    };
    let (store, clock) = (server.store.clone(), Arc::clone(&server.clock));
    drop(server);
    let mut server = start(store, clock, fake).await;
    // The ids before are in the store.
    server.commands = 1;
    // The user's own words wake nobody.
    let own = commented(pull("o/r", 1), "agent", "2026-01-01T00:17:00Z");
    server.world(&[("o/r", own), ("o/web", pull("o/web", 2))]);
    server.quiet().await;
    let sleeping = server.thread("thread:1").await;
    assert_eq!(json!(sleeping.snoozed_until), json!(UNTIL_CHANGE));

    let said = commented(pull("o/r", 1), "someone", "2026-01-01T00:20:00Z");
    server.world(&[("o/r", said), ("o/web", pull("o/web", 2))]);
    assert_eq!(server.after(15 * MINUTE).await, 1);
    let woken = json!(server.thread("thread:1").await);
    assert_eq!(woken["snoozeNews"]["text"], "#1: new comment");
    assert_eq!(woken["snoozeNews"]["at"], woken["snoozedUntil"]);
    assert_eq!(woken["snoozedUntil"], json!(server.clock.now()));
    assert!(json!(server.thread("thread:2").await)["snoozeNews"].is_null());

    // It can sleep again, until the end.
    server
        .send("thread.snooze", "thread:1", until.clone())
        .await;
    server.world(&[
        ("o/r", merged(one, "2026-01-01T00:40:00Z")),
        ("o/web", pull("o/web", 2)),
    ]);
    server.after(15 * MINUTE).await;
    let woken = json!(server.thread("thread:1").await);
    assert_eq!(woken["snoozeNews"]["text"], "#1: merged");
    // Nothing is left that could wake it.
    let command = json!({
        "type": "thread.snooze", "commandId": "command:late", "threadId": "thread:1",
        "snoozedUntil": UNTIL_CHANGE,
    });
    let command: OrchestrationV2Command = decode(&command, "command").unwrap();
    let refused = server.dispatcher.dispatch(command.into()).await;
    let reason = format!("{:?}", refused.err());
    assert!(reason.contains("no open pull request"), "{reason}");
}

#[tokio::test]
async fn how_a_pull_request_is_at_the_first_reading_wakes_nobody() {
    let group = json!({ "id": "group-1", "name": "Later" });
    let mut server = server(vec![
        thread(
            "thread:1",
            json!({
                "pullRequests": [link("o/r", 1)], "group": group,
                "snoozedAt": START, "snoozedUntil": UNTIL_CHANGE,
            }),
        ),
        thread("thread:2", json!({})),
    ])
    .await;
    let state = |mergeable: &str| {
        let mut pull = pull("o/r", 1);
        pull["mergeable"] = json!(mergeable);
        pull
    };
    for mergeable in ["CONFLICTING", "MERGEABLE"] {
        server.world(&[("o/r", state(mergeable))]);
        server.after(15 * MINUTE).await;
        let sleeping = server.thread("thread:1").await;
        assert_eq!(json!(sleeping.snoozed_until), json!(UNTIL_CHANGE));
    }

    // Nothing would ever wake a chat without a pull request that sleeps with this one.
    server.settings.set(&json!({ "threadGroupsEnabled": true }));
    let joins = json!({ "group": group });
    server.send("thread.group.set", "thread:2", joins).await;
    let joined = json!(server.thread("thread:2").await);
    assert_eq!(joined["group"]["id"], "group-1");
    assert!(joined["snoozedUntil"].is_null(), "{joined}");

    server.world(&[("o/r", state("CONFLICTING"))]);
    server.after(15 * MINUTE).await;
    let woken = json!(server.thread("thread:1").await);
    assert_eq!(woken["snoozeNews"]["text"], "#1: merge conflict");
}

#[tokio::test]
async fn the_agent_of_a_sleeping_chat_is_not_told_what_wakes_it() {
    let mut server = server(vec![thread("thread:1", json!({}))]).await;
    let check = |status: &str, conclusion: Option<&str>| {
        detail_routes(vec![check_run("build", status, conclusion)], Vec::new())
    };
    server.fake.routes(check("IN_PROGRESS", None)).unwrap();
    server.world(&[("o/r", counted(pull("o/r", 1), "IN_PROGRESS", "aaaaaaa"))]);
    server.watch("thread:1", None).await;
    server.quiet().await;
    let until = json!({ "snoozedUntil": UNTIL_CHANGE });
    server
        .send("thread.snooze", "thread:1", until.clone())
        .await;
    server
        .fake
        .routes(check("COMPLETED", Some("FAILURE")))
        .unwrap();
    server.world(&[("o/r", counted(pull("o/r", 1), "FAILURE", "aaaaaaa"))]);
    server.after(MINUTE).await;
    let woken = json!(server.thread("thread:1").await);
    assert_eq!(woken["snoozeNews"]["text"], "#1: checks failed");
    server.after(5 * MINUTE).await;
    assert!(server.told("thread:1").await.is_empty());

    // Its watch goes on, and ends with the pull request.
    assert!(server.link("thread:1").await["watch"].is_object());
    server.send("thread.snooze", "thread:1", until).await;
    server.world(&[("o/r", merged(pull("o/r", 1), "2026-01-01T00:08:00Z"))]);
    server.after(5 * MINUTE).await;
    let woken = json!(server.thread("thread:1").await);
    assert_eq!(woken["snoozeNews"]["text"], "#1: merged");
    assert!(server.link("thread:1").await["watch"].is_null());
    assert!(server.told("thread:1").await.is_empty());
}

const GITEA: &str = "https://git.example:3080/Code";

async fn watching_gitea() -> chats::Server {
    let mut server = server(vec![thread("thread:1", json!({}))]).await;
    std::fs::write(server.fake.dir.path().join("feature"), "aaaaaaa").unwrap();
    std::fs::write(server.fake.dir.path().join("comments-offline"), "").unwrap();
    server
        .send(
            "thread.pull-request.watch",
            "thread:1",
            json!({
                "host": GITEA, "repository": "o/r", "number": 1, "watching": true,
                "link": { "url": format!("{GITEA}/o/r/pulls/1"), "source": "manual" },
            }),
        )
        .await;
    assert_eq!(server.quiet().await, Some(MINUTE / 2));
    assert!(*server.pulls.checks_running().borrow());
    server
}

#[tokio::test]
async fn a_gitea_outage_releases_the_hold_but_only_account_loss_ends_the_watch() {
    let server = watching_gitea().await;
    let folder = server.fake.dir.path();
    std::fs::write(folder.join("offline"), "").unwrap();
    server.after(MINUTE / 2).await;
    assert_eq!(server.quiet().await, Some(MINUTE));
    assert!(*server.pulls.checks_running().borrow());
    server.after(MINUTE).await;
    assert_eq!(server.quiet().await, Some(2 * MINUTE));
    assert!(!*server.pulls.checks_running().borrow());
    std::fs::remove_file(folder.join("offline")).unwrap();
    server.after(2 * MINUTE).await;
    assert!(*server.pulls.checks_running().borrow());
    assert_eq!(server.quiet().await, Some(MINUTE / 2));

    std::fs::write(folder.join("logout"), "").unwrap();
    assert!(server.gt.discover().await.accounts.is_empty());
    let calls = server.fake.count("gt pr ");
    for _ in 0..7 {
        server.after(MINUTE / 2).await;
        assert!(!*server.pulls.checks_running().borrow());
        assert!(server.link("thread:1").await["watch"].is_object());
    }
    server.after(MINUTE / 2).await;
    assert!(server.link("thread:1").await["watch"].is_null());
    assert!(!*server.pulls.checks_running().borrow());
    assert_eq!(server.quiet().await, None);
    assert_eq!(server.fake.count("gt pr "), calls);
    let told = server.told("thread:1").await;
    assert_eq!(told.len(), 1);
    assert!(told[0].contains("gt auth login"));
}

#[tokio::test]
async fn a_terminal_gitea_pull_wakes_once_without_reading_five_hundred_comments() {
    for state in ["merged", "closed"] {
        let mut server = watching_gitea().await;
        let before = server.fake.count("gt pr comment ") + server.fake.count("gt pr review ");
        std::fs::write(server.fake.dir.path().join("many-comments"), "").unwrap();
        std::fs::write(server.fake.dir.path().join("state"), state).unwrap();
        server
            .send(
                "thread.snooze",
                "thread:1",
                json!({ "snoozedUntil": UNTIL_CHANGE }),
            )
            .await;
        server.after(MINUTE / 2).await;
        let woken = json!(server.thread("thread:1").await);
        assert_eq!(woken["snoozeNews"]["text"], format!("#1: {state}"));
        let link = server.link("thread:1").await;
        assert_eq!(link["snapshot"]["state"], state);
        assert!(link["watch"].is_null());
        assert!(!*server.pulls.checks_running().borrow());
        assert_eq!(server.after(60 * MINUTE).await, 0);
        assert!(server.told("thread:1").await.is_empty());
        assert_eq!(
            server.fake.count("gt pr comment ") + server.fake.count("gt pr review "),
            before
        );
        assert_eq!(server.fake.count("gt pr list "), 0);
    }
}

#[tokio::test]
async fn partial_gitea_remarks_keep_checks_and_retry_the_unread_cursor_once() {
    let mut server = watching_gitea().await;
    let before = server.link("thread:1").await;
    server
        .send(
            "thread.snooze",
            "thread:1",
            json!({ "snoozedUntil": UNTIL_CHANGE }),
        )
        .await;
    let comments = server.fake.count("gt pr comment ");
    server.after(MINUTE / 2).await;
    let failed = server.link("thread:1").await;
    assert_eq!(failed["snapshot"]["checksState"], "pending");
    assert_eq!(
        failed["watch"]["remarksThrough"],
        before["watch"]["remarksThrough"]
    );
    assert_eq!(failed["watch"]["remarkIds"], before["watch"]["remarkIds"]);
    assert_eq!(server.fake.count("gt pr comment "), comments + 1);
    std::fs::remove_file(server.fake.dir.path().join("comments-offline")).unwrap();
    server.after(MINUTE / 2).await;
    let read = server.link("thread:1").await;
    assert_ne!(
        read["watch"]["remarksThrough"],
        before["watch"]["remarksThrough"]
    );
    assert_eq!(server.fake.count("gt pr comment "), comments + 2);
    assert!(server.told("thread:1").await.is_empty());
    assert!(json!(server.thread("thread:1").await)["snoozeNews"].is_object());
}

#[tokio::test]
async fn only_the_last_view_can_discover_a_gitea_branch_in_a_shared_checkout() {
    let server = server(Vec::new()).await;
    let root = server.fake.dir.path().join("work");
    checkout(&root);
    chats::git(
        &root,
        &["remote", "set-url", "origin", &format!("{GITEA}/o/r.git")],
    );
    std::fs::write(server.fake.dir.path().join("feature"), "aaaaaaa").unwrap();
    let ids: Vec<_> = (0..11)
        .map(|i| vanish_contracts::ThreadId::new(format!("thread:{i}")).unwrap())
        .collect();
    let threads = ids
        .iter()
        .map(|id| thread(id.as_str(), json!({ "branch": "feature" })))
        .collect();
    write(&server.store, threads).await;
    assert_eq!(server.quiet().await, None);
    assert!(server.fake.calls().is_empty());

    for id in &ids[..10] {
        let _view = server.pulls.viewing(id);
    }
    let view = server.pulls.viewing(&ids[10]);
    server.quiet().await;
    for id in &ids[..10] {
        assert!(
            server
                .thread(id.as_str())
                .await
                .branch_pull_request
                .flatten()
                .is_none()
        );
    }
    let latest = server
        .thread(ids[10].as_str())
        .await
        .branch_pull_request
        .flatten()
        .unwrap();
    assert_eq!(latest.url, format!("{GITEA}/o/r/pulls/1"));
    assert_eq!(server.fake.count("gt pr list "), 1);
    assert_eq!(server.fake.count("gt pr view "), 1);
    assert_eq!(server.fake.count("gt pr checks "), 1);
    drop(view);
    assert_eq!(server.quiet().await, None);
    assert_eq!(server.after(60 * MINUTE).await, 0);
}

#[tokio::test]
async fn dropping_a_slow_gitea_view_cancels_only_its_read() {
    let mut slow = link("o/r", 1);
    slow["host"] = json!(GITEA);
    slow["url"] = json!(format!("{GITEA}/o/r/pulls/1"));
    let server = server(vec![thread("thread:1", json!({ "pullRequests": [slow] }))]).await;
    assert_eq!(server.quiet().await, None);
    let gate = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    std::fs::write(
        server.fake.dir.path().join("hold-1"),
        gate.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    server
        .fake
        .routes(detail_routes(Vec::new(), Vec::new()))
        .unwrap();
    server.world(&[("o/r", pull("o/r", 1))]);
    let id = vanish_contracts::ThreadId::new("thread:1").unwrap();
    let view = server.pulls.viewing(&id);
    let mut fast = server
        .pulls
        .follow(vanish_github::pull::PullRef::new(GITEA, "o/r", 2));
    let mut github = server.pulls.follow(reference("o/r", 1));
    tokio::time::timeout(Duration::from_secs(30), async {
        let (_held, _) = gate.accept().await.unwrap();
        let other = fast.recv().await.unwrap().unwrap();
        assert_eq!(other.checks[0].status, CheckStatus::Failure);
        assert_eq!(github.recv().await.unwrap().unwrap().pull_request.number, 1);
        drop(view);
        server.quiet().await;
    })
    .await
    .expect("a delayed CLI held another reading or outlived its last view");
    assert_eq!(server.fake.count("gt pr checks 1 "), 0);
    assert_eq!(server.fake.count("gt pr checks 2 "), 1);
    assert_eq!(server.fake.count("gt pr list "), 0);
}

#[tokio::test]
async fn an_agent_can_link_a_gitea_pull_request_without_opening_the_chat() {
    let server = server(vec![thread("thread:1", json!({}))]).await;
    assert_eq!(server.quiet().await, None);
    let url = "https://forge.example:3443/Team/T/Kit/pulls/9";
    let created = command(
        "thread:1",
        "item:1",
        "run:1",
        "gt pr create --title fix",
        url,
    );
    write(&server.store, vec![created]).await;
    assert_eq!(server.quiet().await, None);
    let linked = server.link("thread:1").await;
    assert_eq!(linked["source"], "created");
    assert_eq!(linked["host"], "https://forge.example:3443/Team");
    assert_eq!(linked["url"], url);
    assert_eq!(linked["number"], 9);
    assert!(linked["snapshot"].is_null());
    server.pulls.somebody_looks();
    assert_eq!(server.after(24 * 60 * MINUTE).await, 0);
    assert_eq!(server.quiet().await, None);
}

#[tokio::test]
async fn the_agents_own_commands_link_push_and_merge() {
    let mut server = server(vec![thread("thread:1", json!({}))]).await;
    let passed = check_run("build", "COMPLETED", Some("SUCCESS"));
    server
        .fake
        .routes(detail_routes(vec![passed], Vec::new()))
        .unwrap();
    server.world(&[("o/r", counted(pull("o/r", 1), "SUCCESS", "aaaaaaa"))]);
    let url = "https://github.com/o/r/pull/1";
    let created = command("thread:1", "item:1", "run:1", "gh pr create --fill", url);
    write(&server.store, vec![created]).await;
    server.quiet().await;
    let link = server.link("thread:1").await;
    assert_eq!(link["source"], "created");
    assert_eq!(link["snapshot"]["state"], "open");

    server.watch("thread:1", Some("merged")).await;
    server.quiet().await;
    let told = server.told("thread:1").await.len();
    let pushed = command("thread:1", "item:2", "run:1", "git push", "");
    write(&server.store, vec![pushed]).await;
    server.quiet().await;
    let watch = server.link("thread:1").await["watch"].clone();
    assert!(watch["pushedAt"].is_string(), "{watch}");

    // Its own merge is no news.
    server.world(&[("o/r", merged(pull("o/r", 1), "2026-01-01T00:00:30Z"))]);
    let merge = command("thread:1", "item:3", "run:1", "gh pr merge 1 --squash", "");
    write(&server.store, vec![merge]).await;
    server.quiet().await;
    assert_eq!(server.link("thread:1").await["snapshot"]["state"], "merged");
    assert!(server.link("thread:1").await["watch"].is_null());
    assert_eq!(server.told("thread:1").await.len(), told);
}

#[tokio::test]
async fn a_follower_gets_every_change_from_the_shared_reads() {
    let server = server(Vec::new()).await;
    let check = |status: &str, conclusion: Option<&str>| {
        detail_routes(vec![check_run("build", status, conclusion)], Vec::new())
    };
    server.fake.routes(check("IN_PROGRESS", None)).unwrap();
    server.world(&[("o/r", counted(pull("o/r", 1), "IN_PROGRESS", "aaaaaaa"))]);
    let mut readings = server.pulls.follow(reference("o/r", 1));
    server.quiet().await;
    let first = readings.try_recv().unwrap().unwrap();
    assert_eq!(first.checks[0].status, CheckStatus::Pending);
    assert_eq!(server.after(MINUTE).await, 1);
    assert!(readings.try_recv().is_err(), "nothing changed");
    server
        .fake
        .routes(check("COMPLETED", Some("SUCCESS")))
        .unwrap();
    server.world(&[("o/r", counted(pull("o/r", 1), "SUCCESS", "aaaaaaa"))]);
    server.after(MINUTE).await;
    let second = readings.try_recv().unwrap().unwrap();
    assert_eq!(second.checks[0].status, CheckStatus::Success);
    drop(readings);
    assert_eq!(server.after(5 * MINUTE).await, 0);
    assert_eq!(server.quiet().await, None);
}

#[tokio::test]
async fn the_pull_request_of_a_branch_is_found_and_followed_to_its_merge() {
    let mut server = server(Vec::new()).await;
    checkout(&server.fake.dir.path().join("work"));
    server.world(&[]);
    let on_branch = |id: &str| thread(id, json!({ "branch": "feature" }));
    write(
        &server.store,
        vec![on_branch("thread:1"), on_branch("thread:2")],
    )
    .await;
    server.quiet().await;
    assert_eq!(
        server.fake.count("headRefName:"),
        1,
        "one branch, one lookup"
    );
    assert!(
        server
            .thread("thread:1")
            .await
            .branch_pull_request
            .flatten()
            .is_none()
    );

    // Opened in the browser: a look finds it, but not every look asks.
    server.world(&[("o/r", pull("o/r", 1))]);
    server.pulls.somebody_looks();
    server.after(0).await;
    assert_eq!(server.fake.count("headRefName:"), 1);
    server.clock.advance(31 * MINUTE);
    server.pulls.somebody_looks();
    server.quiet().await;
    assert_eq!(server.fake.count("headRefName:"), 2);
    let found = json!(server.thread("thread:2").await.branch_pull_request);
    assert_eq!(found["number"], 1, "{found}");
    assert_eq!(found["snapshot"]["state"], "open");

    server.world(&[("o/r", merged(pull("o/r", 1), "2026-01-01T00:32:00Z"))]);
    server.after(5 * MINUTE).await;
    let found = json!(server.thread("thread:1").await.branch_pull_request);
    assert_eq!(found["snapshot"]["state"], "merged", "{found}");
    assert_eq!(
        server.fake.count("headRefName:"),
        3,
        "a newer one could have taken its place"
    );
    assert_eq!(server.quiet().await, None);

    // A thread made after the merge has nothing to do with it.
    let mut late = on_branch("thread:3");
    late["payload"]["createdAt"] = json!("2026-01-02T00:00:00.000Z");
    write(&server.store, vec![late]).await;
    server.quiet().await;
    assert!(
        server
            .thread("thread:3")
            .await
            .branch_pull_request
            .flatten()
            .is_none()
    );
    server.send("thread.archive", "thread:3", json!({})).await;
}
