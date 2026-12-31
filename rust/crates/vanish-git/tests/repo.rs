//! Repository detection and ignored paths, as recorded.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step fails the test"
)]

mod support;

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use support::{Recording, commit_all, git, init, normalized, remove, run, snapshot, tag, write};
use tokio_util::sync::CancellationToken;
use vanish_git::VcsError;
use vanish_git::repo;

fn answer<T>(result: Result<T, VcsError>, encode: impl FnOnce(T) -> Value) -> Value {
    match result {
        Ok(value) => json!({ "ok": encode(value) }),
        Err(error) => json!({ "error": { "tag": tag(&error), "detail": error.detail() } }),
    }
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

#[test]
fn a_recording_keeps_the_full_ref_when_the_branch_header_is_ambiguous() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    init(root, &[("file", "text")]);
    run(root, &["branch", "-m", "(detached)"]);
    let oid = run(root, &["rev-parse", "HEAD"]);
    assert!(snapshot(root).contains(&format!("\nHEAD refs/heads/(detached) {oid}")));
    run(root, &["checkout", "-q", "--detach"]);
    assert!(snapshot(root).contains(&format!("\nHEAD  {oid}")));
    run(root, &["tag", "tagged"]);
    run(root, &["symbolic-ref", "HEAD", "refs/tags/tagged"]);
    assert!(snapshot(root).contains(&format!("\nHEAD refs/tags/tagged {oid}")));
}

#[tokio::test(flavor = "multi_thread")]
async fn repositories_are_read_as_recorded() {
    let recording = Recording::open("repositories");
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
    for (name, cwd) in &folders {
        let mut scenario = recording.scenario(name);
        let found = answer(repo::detect_repository(&git, cwd, &cancel).await, |found| {
            found.map_or(
                Value::Null,
                |found| json!({ "rootPath": found.root_path, "metadataPath": found.metadata_path }),
            )
        });
        scenario.answer("detectRepository", &normalized(&root, &found));
        scenario.skip("listWorkspaceFiles");
        scenario.skip("listRemotes");
        let kept = answer(
            repo::filter_ignored_paths(&git, cwd, &ignored, &cancel).await,
            |paths| json!(paths),
        );
        scenario.answer("filterIgnoredPaths", &normalized(&root, &kept));
    }

    let made = root.join("init");
    std::fs::create_dir_all(&made).unwrap();
    repo::init_repository(&git, &made, &cancel).await.unwrap();
    recording
        .scenario("a new repository")
        .state("init", snapshot(&made));
}
