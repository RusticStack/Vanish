//! Listing refs and creating, switching, renaming and deleting branches, as recorded.

// Test code, helpers included.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod driver_support;
mod support;

use std::path::Path;
use std::time::Duration;

use driver_support::{Step, call, compare};
use serde_json::{Value, json};
use support::{Recording, commit_all, remove, run, write};

/// A commit on the current branch at its own time, so date ordering shows.
fn commit_at(repo: &Path, seconds: u64, message: &str) {
    let date = format!("@{seconds} +0000");
    let status = std::process::Command::new("git")
        .current_dir(repo)
        .envs(support::git_env())
        .env("GIT_AUTHOR_NAME", "A")
        .env("GIT_AUTHOR_EMAIL", "a@example.com")
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_NAME", "A")
        .env("GIT_COMMITTER_EMAIL", "a@example.com")
        .env("GIT_COMMITTER_DATE", &date)
        .args(["commit", "-q", "--allow-empty", "-m", message])
        .status()
        .unwrap();
    assert!(status.success());
}

fn branch_at(repo: &Path, name: &str, seconds: u64) {
    run(repo, &["checkout", "-q", "-b", name, "main"]);
    commit_at(repo, seconds, name);
    run(repo, &["checkout", "-q", "main"]);
}

/// Two remotes, one with a slash in its name, local and remote-only branches of different
/// ages, a linked worktree, tags and checkpoint refs.
fn crowded(root: &Path) {
    let repo = root.join("repo");
    support::init(&repo, &[("a.txt", "a\n"), ("dir/b.txt", "b\n")]);
    branch_at(&repo, "feature", 1_700_000_100);
    branch_at(&repo, "Feature-Two", 1_700_000_050);
    branch_at(&repo, "x/y", 1_700_000_300);
    branch_at(&repo, "οδοσ", 1_700_000_200);
    branch_at(&repo, "same-age-b", 1_700_000_010);
    branch_at(&repo, "same-age-a", 1_700_000_010);
    run(root, &["clone", "-q", "--bare", "repo", "remote.git"]);
    run(&repo, &["remote", "add", "origin", "../remote.git"]);
    run(&repo, &["remote", "add", "team/fork", "../remote.git"]);
    run(&repo, &["fetch", "-q", "--all"]);
    run(&repo, &["remote", "set-head", "origin", "main"]);
    run(&repo, &["push", "-q", "origin", "feature:remote-only"]);
    run(
        &repo,
        &[
            "branch",
            "-q",
            "--set-upstream-to=origin/feature",
            "feature",
        ],
    );
    run(&repo, &["tag", "v1"]);
    run(&repo, &["tag", "-a", "-m", "two", "v2", "feature"]);
    run(
        &repo,
        &["update-ref", "refs/vanish/checkpoints/abc/turn/1", "HEAD"],
    );
    run(&repo, &["worktree", "add", "-q", "../wt", "x/y"]);
}

fn list(extra: Value) -> Step<'static> {
    let mut input = json!({ "cwd": "$ROOT/repo" });
    for (key, value) in extra.as_object().unwrap() {
        input[key] = value.clone();
    }
    call("listRefs", json!([input]))
}

fn names(answer: &Value) -> Vec<&str> {
    answer["ok"]["refs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect()
}

fn succeeded(answer: &Value) -> bool {
    answer.get("ok").is_some()
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_refs_as_recorded() {
    let recording = &Recording::open("list_refs");

    let outside_change = |root: &Path| {
        run(&root.join("repo"), &["branch", "made-outside"]);
        // A refresh within five seconds of the last one gets the same answer.
        std::thread::sleep(Duration::from_secs(5));
    };
    let steps = [
        list(json!({})),
        list(json!({ "query": "FEA" })),
        list(json!({ "query": "ΟΔΟΣ" })),
        list(json!({ "query": "nothing-like-it" })),
        list(json!({ "refKind": "local" })),
        list(json!({ "refKind": "remote" })),
        list(json!({ "includeMatchingRemoteRefs": true })),
        list(json!({ "limit": 2 })),
        list(json!({ "limit": 2, "cursor": 2 })),
        list(json!({ "limit": 2, "cursor": 500 })),
        list(json!({ "cwd": "$ROOT/repo/dir" })),
        list(json!({ "cwd": "$ROOT/wt" })),
        Step::Do(&outside_change),
        list(json!({ "refresh": true })),
        call("listLocalBranchNames", json!(["$ROOT/repo"])),
        call("resolvePrimaryRemoteName", json!(["$ROOT/repo"])),
        call("resolveDefaultBranchName", json!(["$ROOT/repo", "origin"])),
        call(
            "resolvePublishedBranchRef",
            json!(["$ROOT/repo", "feature"]),
        ),
        call(
            "remoteExists",
            json!([{ "cwd": "$ROOT/repo", "remoteName": "team/fork" }]),
        ),
        call(
            "remoteBranchExists",
            json!([{ "cwd": "$ROOT/repo", "remoteName": "origin", "refName": "remote-only" }]),
        ),
    ];
    let answers = compare(recording, "crowded", &crowded, &steps).await;
    assert!(
        !names(&answers[0])
            .iter()
            .any(|name| name.contains("checkpoint"))
    );
    assert!(names(&answers[2]).contains(&"οδοσ"), "{}", answers[2]);
    assert!(
        names(&answers[12]).contains(&"made-outside"),
        "{}",
        answers[12]
    );

    // A detached worktree in the middle of a rebase or bisect still holds its branch.
    let busy = |root: &Path| {
        crowded(root);
        let repo = root.join("repo");
        run(&repo, &["worktree", "add", "-q", "../bisected", "feature"]);
        run(&root.join("bisected"), &["bisect", "start"]);
        run(&root.join("bisected"), &["bisect", "bad"]);
        run(&root.join("bisected"), &["bisect", "good", "HEAD~1"]);
        run(
            &repo,
            &["worktree", "add", "-q", "../rebased", "Feature-Two"],
        );
        write(root, "rebased/a.txt", "mine\n");
        commit_all(&root.join("rebased"), "mine");
        run(&repo, &["checkout", "-q", "-b", "theirs", "main"]);
        write(root, "repo/a.txt", "theirs\n");
        commit_all(&repo, "theirs");
        run(&repo, &["checkout", "-q", "main"]);
        let (ok, _) = support::try_run(&root.join("rebased"), &["rebase", "theirs"]);
        assert!(!ok);
    };
    compare(recording, "busy worktrees", &busy, &[list(json!({}))]).await;

    for (name, change) in [
        ("detached", &["checkout", "-q", "--detach"][..]),
        ("unborn", &["checkout", "-q", "--orphan", "fresh"][..]),
    ] {
        let setup = |root: &Path| {
            crowded(root);
            run(&root.join("repo"), change);
        };
        compare(recording, name, &setup, &[list(json!({}))]).await;
    }

    let bare_folder = |root: &Path| write(root, "repo/a.txt", "a\n");
    let steps = [
        list(json!({})),
        list(json!({ "cwd": "$ROOT/missing" })),
        call("initRepo", json!([{ "cwd": "$ROOT/repo" }])),
        list(json!({ "refresh": true })),
    ];
    let answers = compare(recording, "not a repository", &bare_folder, &steps).await;
    assert_eq!(answers[0]["ok"]["isRepo"], json!(false), "{}", answers[0]);
}

fn branch_op(op: &'static str, extra: Value) -> Step<'static> {
    let mut input = json!({ "cwd": "$ROOT/repo" });
    for (key, value) in extra.as_object().unwrap() {
        input[key] = value.clone();
    }
    call(op, json!([input]))
}

async fn run_cases(recording: &Recording, cases: Vec<(&str, Step<'static>, bool)>) {
    for (name, step, expected) in cases {
        let answers = compare(recording, name, &crowded, &[step, list(json!({}))]).await;
        assert_eq!(succeeded(&answers[0]), expected, "{name}: {}", answers[0]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn renames_and_deletes_branches_as_recorded() {
    let recording = &Recording::open("rename_and_delete_branches");
    let cases: Vec<(&str, Step<'static>, bool)> = vec![
        (
            "rename",
            branch_op(
                "renameBranch",
                json!({ "oldBranch": "feature", "newBranch": "better" }),
            ),
            true,
        ),
        (
            "rename onto a taken name",
            branch_op(
                "renameBranch",
                json!({ "oldBranch": "feature", "newBranch": "same-age-a" }),
            ),
            true,
        ),
        (
            "rename exactly onto a taken name",
            branch_op(
                "renameBranch",
                json!({ "oldBranch": "feature", "newBranch": "same-age-a", "exactName": true }),
            ),
            false,
        ),
        (
            "rename to itself",
            branch_op(
                "renameBranch",
                json!({ "oldBranch": "feature", "newBranch": "feature" }),
            ),
            true,
        ),
        (
            "delete unmerged",
            branch_op("deleteLocalBranch", json!({ "refName": "Feature-Two" })),
            false,
        ),
        (
            "delete forced",
            branch_op(
                "deleteLocalBranch",
                json!({ "refName": "feature", "force": true }),
            ),
            true,
        ),
        (
            "delete one in a worktree",
            branch_op(
                "deleteLocalBranch",
                json!({ "refName": "x/y", "force": true }),
            ),
            false,
        ),
        (
            "create branch from a remote",
            branch_op(
                "createBranch",
                json!({ "branch": "n", "startPoint": "origin/feature" }),
            ),
            true,
        ),
        (
            "resolve a tag",
            branch_op("resolveCommit", json!({ "revision": "v2" })),
            true,
        ),
        (
            "resolve nothing",
            branch_op("resolveCommit", json!({ "revision": "nope" })),
            false,
        ),
    ];
    run_cases(recording, cases).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn creates_and_switches_branches_as_recorded() {
    let recording = &Recording::open("create_and_switch_branches");

    let create = |extra| branch_op("createRef", extra);
    let switch = |name: &str| branch_op("switchRef", json!({ "refName": name }));
    let cases: Vec<(&str, Step<'static>, bool)> = vec![
        ("create", create(json!({ "refName": "new" })), true),
        (
            "create and switch",
            create(json!({ "refName": "new", "switchRef": true })),
            true,
        ),
        (
            "create tracking a remote",
            create(json!({ "refName": "new", "startPoint": "origin/remote-only" })),
            true,
        ),
        (
            "create existing",
            create(json!({ "refName": "feature" })),
            false,
        ),
        (
            "create with a bad name",
            create(json!({ "refName": "a..b" })),
            false,
        ),
        (
            "create option-like",
            create(json!({ "refName": "-x" })),
            false,
        ),
        (
            "create from nothing",
            create(json!({ "refName": "n", "startPoint": "nope" })),
            false,
        ),
        ("switch local", switch("feature"), true),
        (
            "switch to a remote-only branch",
            switch("origin/remote-only"),
            true,
        ),
        (
            "switch to a remote with a local twin",
            switch("origin/feature"),
            true,
        ),
        ("switch to a slash remote", switch("team/fork/x/y"), false),
        ("switch to a tag", switch("v1"), true),
        ("switch to a commit", switch("feature~0"), true),
        ("switch back", switch("-"), true),
        ("switch to nothing", switch("nope"), false),
        ("switch to a branch in a worktree", switch("x/y"), false),
        ("switch option-like", switch("--orphan"), false),
        ("switch to a path", switch("a.txt"), false),
    ];
    run_cases(recording, cases).await;

    // Local changes that a switch would overwrite stay.
    let dirty = |root: &Path| {
        crowded(root);
        run(&root.join("repo"), &["checkout", "-q", "-b", "other"]);
        write(root, "repo/a.txt", "other\n");
        commit_all(&root.join("repo"), "other");
        run(&root.join("repo"), &["checkout", "-q", "main"]);
        write(root, "repo/a.txt", "unsaved\n");
        remove(root, "repo/dir/b.txt");
        write(root, "repo/untracked.txt", "u\n");
    };
    let answers = compare(recording, "local changes", &dirty, &[switch("other")]).await;
    assert!(!succeeded(&answers[0]), "{}", answers[0]);
}
