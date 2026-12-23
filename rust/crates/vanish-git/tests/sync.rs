//! Remotes, fetching and pulling, compared with the TypeScript driver.

// Test code, helpers included.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod driver_support;
mod support;

use std::path::Path;

use driver_support::{Oracle, call, compare};
use serde_json::{Value, json};
use support::{commit_all, run, write};

/// `repo` cloned from the bare `remote.git`, and `other` to push from.
fn cloned(root: &Path) {
    support::init(&root.join("seed"), &[("a.txt", "a\n"), ("b.txt", "b\n")]);
    run(&root.join("seed"), &["branch", "topic"]);
    run(root, &["clone", "-q", "--bare", "seed", "remote.git"]);
    run(root, &["clone", "-q", "remote.git", "repo"]);
    run(root, &["clone", "-q", "remote.git", "other"]);
}

fn push_change(root: &Path, branch: &str) {
    let other = root.join("other");
    run(&other, &["checkout", "-q", branch]);
    write(root, "other/a.txt", format!("from {branch}\n"));
    commit_all(&other, "upstream change");
    run(&other, &["push", "-q", "origin", branch]);
}

fn at(extra: Value) -> Value {
    let mut input = json!({ "cwd": "$ROOT/repo" });
    for (key, value) in extra.as_object().unwrap() {
        input[key] = value.clone();
    }
    json!([input])
}

fn succeeded(answer: &Value) -> bool {
    answer.get("ok").is_some()
}

#[tokio::test(flavor = "multi_thread")]
async fn pulls_like_the_typescript_driver() {
    let Some(mut oracle) = Oracle::start() else {
        return;
    };
    let oracle = &mut oracle;

    type Change = fn(&Path);
    let cases: Vec<(&str, Change, bool)> = vec![
        ("behind", |r| push_change(r, "main"), true),
        ("up to date", |_| {}, true),
        (
            "ahead",
            |r| {
                write(r, "repo/b.txt", "mine\n");
                commit_all(&r.join("repo"), "mine");
            },
            true,
        ),
        (
            "diverged",
            |r| {
                push_change(r, "main");
                write(r, "repo/b.txt", "mine\n");
                commit_all(&r.join("repo"), "mine");
            },
            false,
        ),
        (
            "behind with a conflicting edit",
            |r| {
                push_change(r, "main");
                write(r, "repo/a.txt", "unsaved\n");
            },
            false,
        ),
        (
            "behind with an unrelated edit",
            |r| {
                push_change(r, "main");
                write(r, "repo/b.txt", "unsaved\n");
                write(r, "repo/u.txt", "u\n");
            },
            true,
        ),
        (
            "no upstream",
            |r| {
                run(&r.join("repo"), &["checkout", "-q", "-b", "local"]);
            },
            false,
        ),
        (
            "detached",
            |r| {
                run(&r.join("repo"), &["checkout", "-q", "--detach"]);
            },
            false,
        ),
        (
            "upstream deleted",
            |r| {
                run(&r.join("repo"), &["checkout", "-q", "topic"]);
                run(
                    &r.join("other"),
                    &["push", "-q", "origin", "--delete", "topic"],
                );
            },
            false,
        ),
        (
            "remote gone",
            |r| std::fs::rename(r.join("remote.git"), r.join("gone.git")).unwrap(),
            false,
        ),
    ];
    for (name, change, expected) in cases {
        let setup = |root: &Path| {
            cloned(root);
            change(root);
        };
        let steps = [call("pullCurrentBranch", json!(["$ROOT/repo"]))];
        let answers = compare(oracle, name, &setup, &steps).await;
        assert_eq!(succeeded(&answers[0]), expected, "{name}: {}", answers[0]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn fetches_like_the_typescript_driver() {
    let Some(mut oracle) = Oracle::start() else {
        return;
    };
    let oracle = &mut oracle;

    let ahead = |root: &Path| {
        cloned(root);
        push_change(root, "main");
        push_change(root, "topic");
        run(
            &root.join("other"),
            &["push", "-q", "origin", "topic:refs/pull/7/head"],
        );
    };
    let cases: Vec<(&str, &str, Value, bool)> = vec![
        (
            "fetch",
            "fetchRemote",
            at(json!({ "remoteName": "origin" })),
            true,
        ),
        (
            "fetch a ref",
            "fetchRemote",
            at(json!({ "remoteName": "origin", "refName": "topic" })),
            true,
        ),
        (
            "fetch a missing ref",
            "fetchRemote",
            at(json!({ "remoteName": "origin", "refName": "nope" })),
            true,
        ),
        (
            "fetch a missing remote",
            "fetchRemote",
            at(json!({ "remoteName": "nope" })),
            false,
        ),
        (
            "fetch into a branch",
            "fetchRemoteBranch",
            at(json!({ "remoteName": "origin", "remoteBranch": "topic", "localBranch": "review" })),
            true,
        ),
        (
            "fetch a missing branch",
            "fetchRemoteBranch",
            at(json!({ "remoteName": "origin", "remoteBranch": "nope", "localBranch": "review" })),
            false,
        ),
        (
            "fetch a tracking branch",
            "fetchRemoteTrackingBranch",
            at(json!({ "remoteName": "origin", "remoteBranch": "topic" })),
            true,
        ),
        (
            "fetch a pull ref into a branch",
            "fetchRefIntoBranch",
            at(json!({ "ref": "refs/pull/7/head", "branch": "pr-7" })),
            true,
        ),
        (
            "fetch a pull ref",
            "fetchRefCommit",
            at(json!({ "ref": "refs/pull/7/head" })),
            true,
        ),
        (
            "fetch a missing pull ref",
            "fetchRefCommit",
            at(json!({ "ref": "refs/pull/8/head" })),
            false,
        ),
        (
            "set upstream",
            "setBranchUpstream",
            at(json!({ "branch": "main", "remoteName": "origin", "remoteBranch": "topic" })),
            true,
        ),
        (
            "set a missing upstream",
            "setBranchUpstream",
            at(json!({ "branch": "main", "remoteName": "origin", "remoteBranch": "nope" })),
            false,
        ),
        (
            "tracking commit",
            "resolveRemoteTrackingCommit",
            at(json!({ "refName": "main", "fallbackRemoteName": "origin" })),
            true,
        ),
        (
            "tracking commit of a remote ref",
            "resolveRemoteTrackingCommit",
            at(json!({ "refName": "origin/topic", "fallbackRemoteName": "origin" })),
            true,
        ),
        (
            "base remote",
            "resolveWorktreeBaseRemote",
            at(json!({ "refName": "main" })),
            true,
        ),
        (
            "base remote of a remote ref",
            "resolveWorktreeBaseRemote",
            at(json!({ "refName": "origin/topic" })),
            true,
        ),
        (
            "base commit",
            "fetchWorktreeBaseCommit",
            at(json!({ "refName": "main" })),
            true,
        ),
        (
            "base commit of an unknown branch",
            "fetchWorktreeBaseCommit",
            at(json!({ "refName": "nope" })),
            true,
        ),
    ];
    for (name, op, args, expected) in cases {
        let answers = compare(oracle, name, &ahead, &[call(op, args)]).await;
        assert_eq!(succeeded(&answers[0]), expected, "{name}: {}", answers[0]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn adds_remotes_like_the_typescript_driver() {
    let Some(mut oracle) = Oracle::start() else {
        return;
    };
    let oracle = &mut oracle;

    let with_urls = |root: &Path| {
        cloned(root);
        let repo = root.join("repo");
        run(
            &repo,
            &[
                "remote",
                "add",
                "fork",
                "git@github.com:Some-One/Project.git",
            ],
        );
        run(
            &repo,
            &["remote", "add", "name", "https://example.com/a/b.git"],
        );
    };
    let ensure = |preferred: &str, url: &str| {
        call(
            "ensureRemote",
            at(json!({ "preferredName": preferred, "url": url })),
        )
    };
    let steps = [
        ensure("x", "https://github.com/some-one/project"),
        ensure("x", "ssh://git@github.com:22/Some-One/Project.git/"),
        ensure("name", "https://example.com/other.git"),
        ensure("name", "https://example.com/third.git"),
        ensure("We ird/Name!!", "https://example.com/weird.git"),
        ensure("///", "https://example.com/nameless.git"),
        ensure("y", "../remote.git"),
    ];
    compare(oracle, "remotes", &with_urls, &steps).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn refreshes_a_checked_out_branch_like_the_typescript_driver() {
    let Some(mut oracle) = Oracle::start() else {
        return;
    };
    let oracle = &mut oracle;

    // `target` is where `origin/main` moved to; both sides compute it from the same history.
    type Change = fn(&Path);
    let cases: Vec<(&str, Change, Value)> = vec![
        ("fast forward", |_| {}, json!({})),
        ("expected branch", |_| {}, json!({ "branch": "main" })),
        ("another branch", |_| {}, json!({ "branch": "topic" })),
        ("edited", |r| write(r, "repo/b.txt", "unsaved\n"), json!({})),
        (
            "untracked in the way",
            |r| write(r, "repo/new.txt", "mine\n"),
            json!({}),
        ),
        (
            "own commit",
            |r| {
                write(r, "repo/b.txt", "mine\n");
                commit_all(&r.join("repo"), "mine");
            },
            json!({}),
        ),
    ];
    for (name, change, extra) in cases {
        let setup = |root: &Path| {
            cloned(root);
            write(root, "other/new.txt", "new\n");
            push_change(root, "main");
            run(&root.join("repo"), &["fetch", "-q"]);
            change(root);
        };
        let scratch = tempfile::tempdir().unwrap();
        setup(scratch.path());
        let target = run(&scratch.path().join("repo"), &["rev-parse", "origin/main"]);
        let mut input = json!({ "targetCommit": target.trim() });
        for (key, value) in extra.as_object().unwrap() {
            input[key] = value.clone();
        }
        let steps = [call("refreshCheckedOutBranch", at(input))];
        compare(oracle, name, &setup, &steps).await;
    }

    // A rewritten upstream is followed only while HEAD is where it was before the fetch.
    let rewritten = |root: &Path| {
        cloned(root);
        let other = root.join("other");
        write(root, "other/a.txt", "rewritten\n");
        run(
            &other,
            &["commit", "-q", "-a", "--amend", "-m", "rewritten"],
        );
        run(&other, &["push", "-q", "--force", "origin", "main"]);
        run(&root.join("repo"), &["fetch", "-q"]);
    };
    let scratch = tempfile::tempdir().unwrap();
    rewritten(scratch.path());
    let repo = scratch.path().join("repo");
    let head = run(&repo, &["rev-parse", "HEAD"]);
    let target = run(&repo, &["rev-parse", "origin/main"]);
    let steps = [
        call(
            "refreshCheckedOutBranch",
            at(json!({ "targetCommit": target.trim() })),
        ),
        call(
            "refreshCheckedOutBranch",
            at(json!({ "targetCommit": target.trim(), "resetWhenHeadCommit": head.trim() })),
        ),
    ];
    let answers = compare(oracle, "rewritten", &rewritten, &steps).await;
    assert_eq!(answers[1]["ok"]["moved"], json!(true), "{}", answers[1]);
}
