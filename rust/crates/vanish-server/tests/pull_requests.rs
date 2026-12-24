//! Chats and their pull requests with the real program and a fake `gh`: found, shown to the apps,
//! and the chats settled once they are merged or closed.
#![cfg(all(debug_assertions, not(feature = "ts-client")))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;
#[path = "../../vanish-github/tests/common/mod.rs"]
mod github;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/peer.rs"]
mod peer;

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::{Folders, Program};
use github::Fake;
use peer::Peer;
use serde_json::{Value, json};
use vanish_client::contracts::methods as m;
use vanish_contracts::DateTimeUtc;

fn git(folder: &Path, arguments: &[&str]) {
    let who = [
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
    ];
    let mut git = Command::new("git");
    let done = git
        .current_dir(folder)
        .args(who)
        .args(arguments)
        .output()
        .unwrap();
    assert!(done.status.success(), "{arguments:?}: {done:?}");
}

/// A checkout of `o/r` in `project`, and one of its pushed branch `feature` in `worktree`.
fn checkouts(project: &Path, worktree: &Path) {
    let worktree = worktree.to_str().unwrap();
    for arguments in [
        &["init", "-q", "-b", "main"][..],
        &["commit", "-q", "--allow-empty", "-m", "first"],
        &["remote", "add", "origin", "https://github.com/o/r.git"],
        &["update-ref", "refs/remotes/origin/main", "HEAD"],
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
        &["worktree", "add", "-q", "-b", "feature", worktree],
        &["update-ref", "refs/remotes/origin/feature", "HEAD"],
        &["config", "branch.feature.remote", "origin"],
        &["config", "branch.feature.merge", "refs/heads/feature"],
    ] {
        git(project, arguments);
    }
}

/// The server with `gh` as its only fake program.
fn start(folders: &Folders, fake: &Fake) -> (Program, Peer) {
    let program = folders.start_with(|command| {
        command
            .env_remove("VANISH_REPLAY")
            .env("VANISH_FAKE_PROGRAMS", folders.root.path())
            .env("FAKE_GH_DIR", fake.dir.path());
    });
    let peer = Peer::connect(&program);
    // As the app does while its window is in front.
    peer.call::<m::ServerReportClientActivity>(json!({
        "clientId": "client-one",
        "clientKind": "desktop-renderer",
        "visible": true,
        "focused": true,
        "recentlyInteracted": true,
        "scopes": [],
        "observedAt": now(),
    }))
    .unwrap();
    (program, peer)
}

fn now() -> DateTimeUtc {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    DateTimeUtc::from_epoch_millis(now.as_millis().try_into().unwrap()).unwrap()
}

fn create_chat(peer: &Peer, id: &str, branch: Option<&str>, worktree: Option<&Path>) {
    peer.call::<m::DispatchCommand>(json!({
        "type": "thread.create",
        "commandId": format!("command:{id}"),
        "createdBy": "user",
        "creationSource": "web",
        "threadId": id,
        "projectId": "project-one",
        "title": id,
        "modelSelection": { "instanceId": "codex", "model": "gpt-test" },
        "runtimeMode": "full-access",
        "interactionMode": "default",
        "branch": branch,
        "worktreePath": worktree,
    }))
    .unwrap();
}

/// The chat as the app's list has it, once it is as asked.
fn wait_for(peer: &Peer, fake: &Fake, id: &str, is_there: impl Fn(&Value) -> bool) -> Value {
    let began = Instant::now();
    loop {
        let server = peer.client.server(&peer.key).unwrap();
        let mut chats = server.chats.threads.values();
        let chat = chats.find(|chat| chat.id.as_str() == id);
        let chat = chat.map_or(Value::Null, |chat| serde_json::to_value(&**chat).unwrap());
        if is_there(&chat) {
            return chat;
        }
        assert!(
            began.elapsed() < Duration::from_secs(90),
            "{chat:#}\nasked of gh: {:#?}",
            fake.calls()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn chats_show_their_pull_requests_and_settle_when_those_end() {
    let folders = Folders::new();
    let fake = Fake::new().unwrap();
    let gh = format!("gh{}", std::env::consts::EXE_SUFFIX);
    std::fs::copy(github::fake_gh(), folders.path(&gh)).unwrap();
    let (project, worktree) = (folders.path("project"), folders.path("worktree"));
    checkouts(&project, &worktree);
    let mut pulls = json!({
        "1": github::pull(1, "feature", "aaaaaaa"),
        "2": github::pull(2, "other", "bbbbbbb"),
    });
    fake.world(json!({ "o/r": pulls })).unwrap();

    let (program, peer) = start(&folders, &fake);
    peer.call::<m::ProjectsMutate>(json!({
        "type": "project.create",
        "commandId": "command:project",
        "projectId": "project-one",
        "title": "One",
        "workspaceRoot": project,
        "scripts": [{
            "id": "tidy",
            "name": "Tidy",
            "command": "echo done > settled.txt",
            "icon": "configure",
            "runOnWorktreeCreate": false,
            "runOnSettle": true,
        }],
    }))
    .unwrap();
    create_chat(&peer, "by-branch", Some("feature"), Some(&worktree));
    create_chat(&peer, "by-link", None, None);
    create_chat(&peer, "without", None, None);
    peer.call::<m::DispatchCommand>(json!({
        "type": "thread.pull-request.link",
        "commandId": "command:link",
        "threadId": "by-link",
        "host": "github.com",
        "repository": "o/r",
        "number": 2,
        "url": "https://github.com/o/r/pull/2",
        "source": "manual",
    }))
    .unwrap();
    wait_for(&peer, &fake, "by-branch", |chat| {
        let pull = &chat["branchPullRequest"];
        pull["number"] == 1 && pull["snapshot"]["state"] == "open"
    });
    wait_for(&peer, &fake, "by-link", |chat| {
        chat["pullRequests"][0]["snapshot"]["state"] == "open"
    });
    program.end();

    // Both end while the server is off.
    for (number, state) in [("1", "MERGED"), ("2", "CLOSED")] {
        pulls[number]["state"] = json!(state);
        pulls[number]["closedAt"] = json!(now());
        pulls[number]["updatedAt"] = json!(now());
    }
    pulls["1"]["mergedAt"] = json!(now());
    fake.world(json!({ "o/r": pulls })).unwrap();
    let asked_before = fake.calls().len();
    assert!(!worktree.join("settled.txt").exists());

    let (program, peer) = start(&folders, &fake);
    let is_settled = |chat: &Value| chat["settledOverride"] == "settled";
    let merged = wait_for(&peer, &fake, "by-branch", is_settled);
    let closed = wait_for(&peer, &fake, "by-link", is_settled);
    assert_eq!(merged["branchPullRequest"]["snapshot"]["state"], "merged");
    assert_eq!(closed["pullRequests"][0]["snapshot"]["state"], "closed");
    let began = Instant::now();
    while !worktree.join("settled.txt").exists() {
        assert!(
            began.elapsed() < Duration::from_secs(90),
            "the settle script does not run"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let asked = fake.calls().split_off(asked_before);
    assert!(
        asked.iter().any(|call| call.contains("\"p1\"")),
        "both are read in one request: {asked:#?}"
    );
    // The branch is looked up again, and a closed one is read once more when its chat settles.
    assert!(asked.len() <= 3, "{asked:#?}");
    let without = wait_for(&peer, &fake, "without", |_| true);
    assert_eq!(without["settledOverride"], Value::Null);
    program.end();
}
