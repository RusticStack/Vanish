//! Repository detection, listing and remotes, compared with the TypeScript original.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step fails the test"
)]

mod support;

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use support::{Oracle, commit_all, git, init, remove, run, snapshot, write};
use tokio_util::sync::CancellationToken;
use vanish_git::VcsError;
use vanish_git::repo;

fn answer<T>(result: Result<T, VcsError>, encode: impl FnOnce(T) -> Value) -> Value {
    match result {
        Ok(value) => json!({ "ok": encode(value) }),
        Err(error) => json!({ "error": { "tag": error.tag(), "detail": error.detail() } }),
    }
}

/// The fields of a TypeScript answer that are not about when it was read.
fn without_freshness(mut reply: Value) -> Value {
    if let Some(value) = reply.get_mut("ok").and_then(Value::as_object_mut) {
        value.remove("freshness");
        value.remove("kind");
        if let Some(remotes) = value.get_mut("remotes").and_then(Value::as_array_mut) {
            for remote in remotes {
                // An option encodes as { _id, _tag, value }.
                let push_url = remote["pushUrl"].get("value").cloned();
                remote["pushUrl"] = push_url.unwrap_or(Value::Null);
            }
        }
    }
    reply
}

fn normalized(root: &Path, value: &Value) -> String {
    support::normalize_root(root, &value.to_string())
}

/// Folders of every kind a project can point at.
fn build(root: &Path) -> Vec<(&'static str, PathBuf)> {
    let repo_dir = root.join("repo");
    init(
        &repo_dir,
        &[
            (".gitignore", "*.log\nbuild/\n"),
            ("a.txt", "a\n"),
            ("dir/b.txt", "b\n"),
            ("ünï cödé/файл.txt", "u\n"),
            ("gone.txt", "g\n"),
        ],
    );
    run(
        &repo_dir,
        &["remote", "add", "origin", "https://example.com/a/b.git"],
    );
    run(
        &repo_dir,
        &["remote", "add", "fork", "git@example.com:c/d.git"],
    );
    run(
        &repo_dir,
        &[
            "remote",
            "set-url",
            "--push",
            "fork",
            "git@example.com:c/push.git",
        ],
    );
    run(
        &repo_dir,
        &[
            "remote",
            "set-url",
            "--add",
            "origin",
            "https://example.com/second.git",
        ],
    );
    write(&repo_dir, "new.txt", "n\n");
    write(&repo_dir, "x.log", "ignored\n");
    write(&repo_dir, "build/out", "ignored\n");
    write(&repo_dir, "it's here.txt", "i\n");
    remove(&repo_dir, "gone.txt");
    run(
        &repo_dir,
        &["worktree", "add", "-q", "../linked", "-b", "side"],
    );

    let unborn = root.join("unborn");
    std::fs::create_dir_all(&unborn).unwrap();
    run(&unborn, &["init", "-q"]);
    write(&unborn, "u.txt", "u\n");
    std::fs::create_dir_all(root.join("plain/inner")).unwrap();
    run(root, &["init", "-q", "--bare", "bare.git"]);
    write(root, "broken/.git", "gitdir: /nowhere/at/all\n");
    write(root, "garbage/.git", "not a gitdir line\n");
    let outside = root.join("outside");
    init(&outside, &[("o.txt", "o\n")]);
    std::fs::create_dir_all(root.join("elsewhere")).unwrap();
    run(&outside, &["config", "core.worktree", "../../elsewhere"]);
    commit_all(&unborn.join("../repo"), "more");

    vec![
        ("repository", repo_dir.clone()),
        ("subdirectory", repo_dir.join("dir")),
        ("git directory", repo_dir.join(".git")),
        ("ignored directory", repo_dir.join("build")),
        ("linked worktree", root.join("linked")),
        ("unborn", unborn),
        ("not a repository", root.join("plain/inner")),
        ("bare", root.join("bare.git")),
        ("missing", root.join("missing/folder")),
        ("broken gitdir", root.join("broken")),
        ("garbage gitfile", root.join("garbage")),
        ("worktree elsewhere", outside),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn repositories_match_typescript() {
    let Some(mut oracle) = Oracle::start() else {
        println!("TypeScript reference not available; differential test skipped");
        return;
    };
    let base = tempfile::Builder::new().prefix("vgr").tempdir().unwrap();
    let root = dunce::canonicalize(base.path()).unwrap();
    let folders = build(&root);
    let git = git();
    let cancel = CancellationToken::new();
    let ignored: Vec<String> = [
        "a.txt",
        "x.log",
        "build",
        "build/out",
        "dir/y.log",
        "nowhere",
        "ünï cödé/файл.txt",
        "it's here.txt",
        "../repo/x.log",
        "sp ace.log",
    ]
    .map(str::to_owned)
    .to_vec();
    let mut failures = Vec::new();
    let mut compared = 0;
    for (name, cwd) in &folders {
        let calls = [
            (
                "detectRepository",
                oracle.call("detectRepository", json!({ "cwd": cwd })),
                answer(repo::detect_repository(&git, cwd, &cancel).await, |found| {
                    found.map_or(Value::Null, |found| {
                        json!({ "rootPath": found.root_path, "metadataPath": found.metadata_path })
                    })
                }),
            ),
            (
                "listWorkspaceFiles",
                oracle.call("listWorkspaceFiles", json!({ "cwd": cwd })),
                answer(
                    repo::list_workspace_files(&git, cwd, &cancel).await,
                    |files| json!({ "paths": files.paths, "truncated": files.truncated }),
                ),
            ),
            (
                "listRemotes",
                oracle.call("listRemotes", json!({ "cwd": cwd })),
                answer(
                    repo::list_remotes(&git, cwd, &cancel).await,
                    |remotes| json!({ "remotes": remotes }),
                ),
            ),
            (
                "filterIgnoredPaths",
                oracle.call(
                    "filterIgnoredPaths",
                    json!({ "cwd": cwd, "paths": ignored }),
                ),
                answer(
                    repo::filter_ignored_paths(&git, cwd, &ignored, &cancel).await,
                    |paths| json!(paths),
                ),
            ),
        ];
        for (op, ts, port) in calls {
            compared += 1;
            // A missing folder's spawn error is worded by the runtime on each side.
            let ts = normalized(&root, &without_freshness(ts));
            let port = normalized(&root, &port);
            if ts != port {
                failures.push(format!(
                    "{name}: {op}\n  typescript: {ts}\n  rust:       {port}"
                ));
            }
        }
    }

    // Initialising a folder leaves the same repository behind.
    let (ts, port) = (root.join("init-ts"), root.join("init-rs"));
    std::fs::create_dir_all(&ts).unwrap();
    std::fs::create_dir_all(&port).unwrap();
    let reply = oracle.call("initRepository", json!({ "cwd": ts }));
    assert_eq!(reply, json!({ "ok": null }));
    repo::init_repository(&git, &port, &cancel).await.unwrap();
    assert_eq!(snapshot(&ts), snapshot(&port));
    compared += 1;

    println!("{} folders, {compared} compared answers", folders.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
