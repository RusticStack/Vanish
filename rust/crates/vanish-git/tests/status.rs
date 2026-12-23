//! Runs every status read through the TypeScript original and the port on two identical
//! repositories, and compares the answers and the complete resulting tree, index and refs.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "clippy.toml exempts test functions, not the helpers beside them"
)]

mod support;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};
use support::{
    Oracle, commit_all, git, init, normalize_root, remove, run, snapshot, try_run, write,
};
use tokio_util::sync::CancellationToken;
use vanish_git::GitCommandError;
use vanish_git::status::{LocalOptions, RemoteOptions, Status};

struct Scenario {
    name: &'static str,
    /// Creates the repository below the case root.
    build: fn(&Path),
    cwd: &'static str,
}

fn r(root: &Path) -> PathBuf {
    root.join("repo")
}

const FILES: &[(&str, &str)] = &[
    (".gitignore", "*.log\nbuild/\n"),
    ("a.txt", "one\ntwo\nthree\n"),
    ("b.txt", "bee\nbee\n"),
    ("dir/c.txt", "sea\nsea\nsea\n"),
    ("dir/sub/d.txt", "dee\n"),
];

fn plain(root: &Path) {
    init(&r(root), FILES);
}

fn edits(root: &Path) {
    let repo = r(root);
    write(&repo, "a.txt", "one\nTWO\nthree\nfour\n");
    remove(&repo, "b.txt");
    write(&repo, "new.txt", "new\nlines\n");
    write(&repo, "fresh/deep/e.txt", "e\n");
    write(&repo, "fresh/f.txt", "f\nf\n");
    write(&repo, "debug.log", "ignored\n");
    write(&repo, "build/out.bin", [0_u8, 1, 2]);
}

fn dirty(root: &Path) {
    plain(root);
    edits(root);
}

fn staged(root: &Path) {
    plain(root);
    let repo = r(root);
    write(&repo, "a.txt", "staged\n");
    run(&repo, &["add", "a.txt"]);
    write(&repo, "a.txt", "working\nworking\n");
    write(&repo, "added.txt", "added\n");
    run(&repo, &["add", "added.txt"]);
    run(&repo, &["mv", "dir/c.txt", "dir/moved.txt"]);
    write(&repo, "intent.txt", "intent\n");
    run(&repo, &["add", "-N", "intent.txt"]);
    run(&repo, &["update-index", "--chmod=+x", "b.txt"]);
}

fn moved_unstaged(root: &Path) {
    plain(root);
    let repo = r(root);
    std::fs::rename(repo.join("dir/c.txt"), repo.join("dir/renamed.txt")).unwrap();
}

fn odd_names(root: &Path) {
    plain(root);
    let repo = r(root);
    write(&repo, "with space.txt", "x\n");
    write(&repo, "uni\u{e9}\u{4e16}.txt", "y\ny\n");
    write(&repo, "br[ack]et.txt", "z\n");
    write(&repo, "-dash.txt", "d\n");
}

fn binary(root: &Path) {
    plain(root);
    let repo = r(root);
    write(&repo, "a.txt", [0_u8, 1, 2, 3]);
    write(&repo, "blob.bin", [0_u8; 64]);
}

fn unborn(root: &Path) {
    init(&r(root), &[]);
    let repo = r(root);
    write(&repo, "staged.txt", "s\ns\n");
    run(&repo, &["add", "staged.txt"]);
    write(&repo, "loose.txt", "l\n");
}

fn unborn_empty(root: &Path) {
    init(&r(root), &[]);
}

fn detached(root: &Path) {
    dirty(root);
    run(&r(root), &["checkout", "-q", "--detach"]);
}

fn not_a_repository(root: &Path) {
    write(&r(root), "file.txt", "x\n");
}

fn missing(_: &Path) {}

fn conflict(root: &Path) {
    plain(root);
    let repo = r(root);
    run(&repo, &["checkout", "-q", "-b", "other"]);
    write(&repo, "a.txt", "theirs\n");
    remove(&repo, "b.txt");
    commit_all(&repo, "theirs");
    run(&repo, &["checkout", "-q", "main"]);
    write(&repo, "a.txt", "ours\n");
    write(&repo, "b.txt", "changed\n");
    commit_all(&repo, "ours");
    try_run(&repo, &["merge", "other"]);
}

/// `repo`, cloned from the bare `origin.git`, which `seed` filled.
fn cloned(root: &Path) {
    init(&root.join("seed"), FILES);
    run(root, &["clone", "-q", "--bare", "seed", "origin.git"]);
    run(root, &["clone", "-q", "origin.git", "repo"]);
}

/// Another clone pushes a commit to `branch`.
fn push_elsewhere(root: &Path, branch: &str, file: &str) {
    let other = root.join("other");
    if !other.exists() {
        run(root, &["clone", "-q", "origin.git", "other"]);
    }
    run(&other, &["checkout", "-q", "-B", branch]);
    write(&other, file, "from elsewhere\n");
    commit_all(&other, file);
    run(&other, &["push", "-q", "origin", branch]);
}

fn ahead_and_behind(root: &Path) {
    cloned(root);
    push_elsewhere(root, "main", "theirs.txt");
    let repo = r(root);
    run(&repo, &["fetch", "-q"]);
    write(&repo, "ours.txt", "ours\n");
    commit_all(&repo, "ours");
    edits(root);
}

fn remote_moved(root: &Path) {
    cloned(root);
    push_elsewhere(root, "main", "theirs.txt");
    push_elsewhere(root, "side", "side.txt");
}

fn feature_without_upstream(root: &Path) {
    cloned(root);
    let repo = r(root);
    run(&repo, &["checkout", "-q", "-b", "feature"]);
    write(&repo, "one.txt", "1\n");
    commit_all(&repo, "one");
    write(&repo, "a.txt", "changed\n");
    commit_all(&repo, "two");
    write(&repo, "three.txt", "3\n3\n3\n");
}

fn feature_pushed(root: &Path) {
    feature_without_upstream(root);
    let repo = r(root);
    run(&repo, &["push", "-q", "-u", "origin", "feature"]);
    write(&repo, "local.txt", "local\n");
    commit_all(&repo, "local only");
}

fn upstream_gone(root: &Path) {
    feature_pushed(root);
    let repo = r(root);
    run(&repo, &["push", "-q", "origin", "--delete", "feature"]);
}

fn upstream_remote_deleted_elsewhere(root: &Path) {
    feature_pushed(root);
    run(
        &root.join("origin.git"),
        &["update-ref", "-d", "refs/heads/feature"],
    );
}

fn configured_base(root: &Path) {
    cloned(root);
    let repo = r(root);
    run(&repo, &["checkout", "-q", "-b", "develop"]);
    write(&repo, "dev.txt", "dev\n");
    commit_all(&repo, "dev");
    run(&repo, &["checkout", "-q", "-b", "topic"]);
    write(&repo, "topic.txt", "topic\n");
    commit_all(&repo, "topic");
    run(&repo, &["config", "branch.topic.gh-merge-base", "develop"]);
}

fn second_remote(root: &Path) {
    cloned(root);
    let repo = r(root);
    run(root, &["clone", "-q", "--bare", "seed", "fork.git"]);
    run(&repo, &["remote", "add", "fork", "../fork.git"]);
    run(&repo, &["fetch", "-q", "fork"]);
    run(
        &repo,
        &["checkout", "-q", "-b", "topic", "--track", "fork/main"],
    );
    write(&repo, "topic.txt", "topic\n");
    commit_all(&repo, "topic");
}

fn no_origin_head(root: &Path) {
    feature_without_upstream(root);
    run(&r(root), &["remote", "set-head", "origin", "--delete"]);
}

fn unreachable_remote(root: &Path) {
    cloned(root);
    run(&r(root), &["remote", "set-url", "origin", "../nowhere.git"]);
}

fn local_upstream(root: &Path) {
    plain(root);
    let repo = r(root);
    run(&repo, &["checkout", "-q", "-b", "topic", "--track", "main"]);
    write(&repo, "topic.txt", "topic\n");
    commit_all(&repo, "topic");
}

fn worktree(root: &Path) {
    cloned(root);
    run(
        &r(root),
        &["worktree", "add", "-q", "-b", "linked", "../linked"],
    );
    write(&root.join("linked"), "a.txt", "linked change\n");
    write(&root.join("linked"), "extra.txt", "x\n");
}

fn submodule(root: &Path) {
    init(&root.join("lib"), &[("lib.txt", "lib\n")]);
    plain(root);
    let repo = r(root);
    run(&repo, &["submodule", "add", "-q", "../lib", "sub"]);
    commit_all(&repo, "submodule");
    write(&repo.join("sub"), "lib.txt", "changed\n");
}

fn nested_repository(root: &Path) {
    plain(root);
    let nested = r(root).join("nested");
    init(&nested, &[("n.txt", "n\n")]);
}

fn autocrlf(root: &Path) {
    plain(root);
    let repo = r(root);
    run(&repo, &["config", "core.autocrlf", "true"]);
    write(&repo, "a.txt", "one\r\ntwo\r\nthree\r\n");
    write(&repo, "b.txt", "bee\r\nchanged\r\n");
}

fn bare(root: &Path) {
    init(&root.join("seed"), FILES);
    run(root, &["clone", "-q", "--bare", "seed", "repo"]);
}

const SCENARIOS: &[Scenario] = &[
    Scenario {
        name: "clean",
        build: plain,
        cwd: "repo",
    },
    Scenario {
        name: "dirty",
        build: dirty,
        cwd: "repo",
    },
    Scenario {
        name: "staged",
        build: staged,
        cwd: "repo",
    },
    Scenario {
        name: "moved_unstaged",
        build: moved_unstaged,
        cwd: "repo",
    },
    Scenario {
        name: "odd_names",
        build: odd_names,
        cwd: "repo",
    },
    Scenario {
        name: "binary",
        build: binary,
        cwd: "repo",
    },
    Scenario {
        name: "unborn",
        build: unborn,
        cwd: "repo",
    },
    Scenario {
        name: "unborn_empty",
        build: unborn_empty,
        cwd: "repo",
    },
    Scenario {
        name: "detached",
        build: detached,
        cwd: "repo",
    },
    Scenario {
        name: "subdirectory",
        build: dirty,
        cwd: "repo/dir",
    },
    Scenario {
        name: "git_directory",
        build: dirty,
        cwd: "repo/.git",
    },
    Scenario {
        name: "not_a_repository",
        build: not_a_repository,
        cwd: "repo",
    },
    Scenario {
        name: "missing_directory",
        build: missing,
        cwd: "repo",
    },
    Scenario {
        name: "bare",
        build: bare,
        cwd: "repo",
    },
    Scenario {
        name: "conflict",
        build: conflict,
        cwd: "repo",
    },
    Scenario {
        name: "ahead_and_behind",
        build: ahead_and_behind,
        cwd: "repo",
    },
    Scenario {
        name: "remote_moved",
        build: remote_moved,
        cwd: "repo",
    },
    Scenario {
        name: "feature_without_upstream",
        build: feature_without_upstream,
        cwd: "repo",
    },
    Scenario {
        name: "feature_pushed",
        build: feature_pushed,
        cwd: "repo",
    },
    Scenario {
        name: "upstream_gone",
        build: upstream_gone,
        cwd: "repo",
    },
    Scenario {
        name: "upstream_deleted_elsewhere",
        build: upstream_remote_deleted_elsewhere,
        cwd: "repo",
    },
    Scenario {
        name: "configured_base",
        build: configured_base,
        cwd: "repo",
    },
    Scenario {
        name: "second_remote",
        build: second_remote,
        cwd: "repo",
    },
    Scenario {
        name: "no_origin_head",
        build: no_origin_head,
        cwd: "repo",
    },
    Scenario {
        name: "unreachable_remote",
        build: unreachable_remote,
        cwd: "repo",
    },
    Scenario {
        name: "local_upstream",
        build: local_upstream,
        cwd: "repo",
    },
    Scenario {
        name: "linked_worktree",
        build: worktree,
        cwd: "linked",
    },
    Scenario {
        name: "submodule",
        build: submodule,
        cwd: "repo",
    },
    Scenario {
        name: "nested_repository",
        build: nested_repository,
        cwd: "repo",
    },
    Scenario {
        name: "autocrlf",
        build: autocrlf,
        cwd: "repo",
    },
];

fn answer<T: Serialize>(result: Result<T, GitCommandError>) -> Value {
    match result {
        Ok(value) => json!({ "ok": value }),
        Err(error) => {
            json!({ "error": { "tag": "GitCommandError", "detail": error.detail } })
        }
    }
}

fn local_options(options: &Value) -> LocalOptions {
    LocalOptions {
        without_divergence: options["includeDivergence"] == json!(false),
        without_numstat: options["includeNumstat"] == json!(false),
        include_branch_changes: options["includeBranchChanges"] == json!(true),
        full_stat_check: options["fullStatCheck"] == json!(true),
    }
}

async fn port(status: &Status, op: &str, cwd: &Path, options: &Value) -> Value {
    let cancel = CancellationToken::new();
    match op {
        "statusDetailsLocal" => answer(
            status
                .local_details(cwd, &local_options(options), &cancel)
                .await,
        ),
        "statusDetails" => answer(status.details(cwd, &local_options(options), &cancel).await),
        "statusDetailsRemote" => {
            let options = RemoteOptions {
                without_refresh: options["refreshUpstream"] == json!(false),
                without_ahead_of_default: options["includeAheadOfDefault"] == json!(false),
                require_divergence: options["requireUpstreamDivergence"] == json!(true),
                await_fetch: false,
            };
            answer(status.remote_details(cwd, &options, &cancel).await)
        }
        "readStatusPoll" => {
            let branch = options["branch"].as_str().map(str::to_owned);
            let poll = status
                .read_poll(cwd, branch.as_deref(), true, &cancel)
                .await;
            json!({ "ok": poll.map(|poll| poll.details) })
        }
        other => json!({ "unknown": other }),
    }
}

/// The reads of one scenario, in order; the later ones fetch.
fn reads(branch: Option<&str>) -> Vec<(&'static str, Value)> {
    vec![
        ("statusDetailsLocal", json!({})),
        (
            "statusDetailsLocal",
            json!({ "includeBranchChanges": true }),
        ),
        ("statusDetailsLocal", json!({ "includeNumstat": false })),
        ("statusDetailsLocal", json!({ "includeDivergence": false })),
        ("statusDetailsRemote", json!({ "refreshUpstream": false })),
        (
            "statusDetailsRemote",
            json!({ "refreshUpstream": false, "includeAheadOfDefault": false }),
        ),
        ("statusDetails", json!({})),
        ("statusDetailsRemote", json!({})),
        (
            "statusDetailsRemote",
            json!({ "requireUpstreamDivergence": true }),
        ),
        ("readStatusPoll", json!({ "branch": branch })),
        (
            "statusDetailsLocal",
            json!({ "includeBranchChanges": true }),
        ),
    ]
}

fn without_root(root: &Path, value: &Value) -> String {
    normalize_root(root, &value.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn status_reads_match_the_typescript_original() {
    let Some(mut oracle) = Oracle::start_script("status.mjs", &[]) else {
        eprintln!("skipped: the TypeScript server or Node is not available");
        return;
    };
    let status = Status::new(git(), Box::new(|| Duration::from_secs(30)));
    let only = std::env::var("VANISH_SCENARIO").ok();
    let mut failures = Vec::new();
    let mut compared = 0;
    let mut scenarios = 0;
    for scenario in SCENARIOS {
        if only.as_deref().is_some_and(|only| only != scenario.name) {
            continue;
        }
        scenarios += 1;
        let temporary = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(temporary.path()).unwrap();
        let (ts_root, rs_root) = (base.join("ts"), base.join("rs"));
        for root in [&ts_root, &rs_root] {
            std::fs::create_dir_all(root).unwrap();
            (scenario.build)(root);
        }
        let (ts_cwd, rs_cwd) = (ts_root.join(scenario.cwd), rs_root.join(scenario.cwd));
        let branch = rs_cwd
            .is_dir()
            .then(|| try_run(&rs_cwd, &["symbolic-ref", "--quiet", "--short", "HEAD"]))
            .filter(|(ok, _)| *ok)
            .map(|(_, out)| out.trim().to_owned());
        for (op, options) in reads(branch.as_deref()) {
            let input = json!({
                "cwd": ts_cwd,
                "options": options,
                "branch": options["branch"],
                "refreshUpstream": true,
            });
            let started = Instant::now();
            let expected = without_root(&ts_root, &oracle.call(op, input));
            let ts_took = started.elapsed();
            let actual = without_root(&rs_root, &port(&status, op, &rs_cwd, &options).await);
            if std::env::var_os("VANISH_VERBOSE").is_some() {
                eprintln!(
                    "{} {op} {options} ts {ts_took:?} rs {:?}\n  {actual}",
                    scenario.name,
                    started.elapsed() - ts_took
                );
            }
            compared += 1;
            if expected != actual {
                failures.push(format!(
                    "{} {op} {options}\n  ts {expected}\n  rs {actual}",
                    scenario.name
                ));
            }
        }
        let (expected, actual) = (snapshot(&ts_root), snapshot(&rs_root));
        if expected != actual {
            let differs = expected
                .lines()
                .zip(actual.lines())
                .find(|(a, b)| a != b)
                .map_or_else(
                    || (String::from("(length)"), String::new()),
                    |(a, b)| (a.to_owned(), b.to_owned()),
                );
            failures.push(format!(
                "{} repository state\n  ts {}\n  rs {}",
                scenario.name, differs.0, differs.1
            ));
        }
    }
    status.shutdown();
    eprintln!("compared {compared} answers over {scenarios} scenarios");
    assert!(
        failures.is_empty(),
        "{} differences:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
