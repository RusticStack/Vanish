//! The pull requests of chats against a fake `gh` and a clock the tests move.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use vanish_core::model::Clock as _;
use vanish_github::model::CheckStatus;

mod chats;
use chats::fake::{Fake, check_run, detail_routes, reference};
use chats::{MINUTE, checkout, command, counted, link, merged, pull, server, start, thread, write};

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
