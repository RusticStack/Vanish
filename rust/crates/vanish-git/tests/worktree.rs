//! Creating, listing and removing worktrees, compared with the TypeScript driver.

// Test code, helpers included.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod driver_support;
mod support;

use std::cell::RefCell;
use std::path::Path;

use driver_support::{Oracle, Step, call, compare};
use serde_json::{Value, json};
use support::{commit_all, remove, run, write};
use vanish_recordings::ORIGINAL_PROJECT_FILE;

/// `root/repo` with an ignore rule and one commit.
fn repository(root: &Path) {
    support::init(
        &root.join("repo"),
        &[
            (".gitignore", "ignored/\n*.log\n"),
            ("a.txt", "a\n"),
            ("dir/b.txt", "b\n"),
        ],
    );
}

/// The repository with a linked worktree on `feature` at `root/wt`.
fn with_worktree(root: &Path) {
    repository(root);
    run(
        &root.join("repo"),
        &["worktree", "add", "-q", "-b", "feature", "../wt"],
    );
}

fn with_submodule(root: &Path) {
    support::init(&root.join("sub"), &[("s.txt", "s\n")]);
    repository(root);
    let repo = root.join("repo");
    let added = std::process::Command::new("git")
        .current_dir(&repo)
        .envs(support::git_env())
        .env("GIT_ALLOW_PROTOCOL", "file")
        .args(["submodule", "add", "-q", "../sub", "lib"])
        .status()
        .unwrap();
    assert!(added.success());
    commit_all(&repo, "submodule");
}

fn removal(extra: Value) -> Step<'static> {
    let mut input = json!({ "cwd": "$ROOT/repo", "path": "$ROOT/wt" });
    for (key, value) in extra.as_object().unwrap() {
        input[key] = value.clone();
    }
    call("removeWorktree", json!([input]))
}

/// A directory link that needs no privilege: a junction on Windows.
fn link_directory(target: &Path, link: &Path) {
    #[cfg(windows)]
    {
        // mklink reads a forward slash as the start of a switch.
        let native = |path: &Path| path.components().collect::<std::path::PathBuf>();
        let status = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(native(link))
            .arg(native(target))
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

fn succeeded(answer: &Value) -> bool {
    answer.get("ok").is_some()
}

fn detail(answer: &Value) -> &str {
    answer["error"]["detail"].as_str().unwrap_or("")
}

#[tokio::test(flavor = "multi_thread")]
async fn removes_worktrees_like_the_typescript_driver() {
    let Some(mut oracle) = Oracle::start() else {
        return;
    };
    let oracle = &mut oracle;

    // (name, what happens to the worktree, extra input, whether it is removed)
    type Change = fn(&Path);
    let cases: Vec<(&str, Change, Value, bool)> = vec![
        ("clean", |_| {}, json!({}), true),
        (
            "modified",
            |r| write(r, "wt/a.txt", "changed\n"),
            json!({}),
            false,
        ),
        (
            "modified, forced",
            |r| write(r, "wt/a.txt", "changed\n"),
            json!({ "force": true }),
            true,
        ),
        (
            "staged",
            |r| {
                write(r, "wt/new.txt", "n\n");
                run(&r.join("wt"), &["add", "new.txt"]);
            },
            json!({}),
            false,
        ),
        ("deleted", |r| remove(r, "wt/a.txt"), json!({}), false),
        (
            "untracked",
            |r| write(r, "wt/u/deep/u.txt", "u\n"),
            json!({}),
            false,
        ),
        (
            "untracked, allowed",
            |r| write(r, "wt/u/deep/u.txt", "u\n"),
            json!({ "allowUntracked": true }),
            true,
        ),
        (
            "modified, untracked allowed",
            |r| write(r, "wt/a.txt", "changed\n"),
            json!({ "allowUntracked": true }),
            false,
        ),
        (
            "untracked, forced",
            |r| write(r, "wt/u.txt", "u\n"),
            json!({ "force": true }),
            true,
        ),
        (
            "untracked hidden by config",
            |r| {
                run(
                    &r.join("repo"),
                    &["config", "status.showUntrackedFiles", "no"],
                );
                write(r, "wt/u.txt", "u\n");
            },
            json!({}),
            false,
        ),
        (
            "ignored",
            |r| {
                write(r, "wt/ignored/x/y.txt", "i\n");
                write(r, "wt/trace.log", "i\n");
            },
            json!({}),
            true,
        ),
        (
            "locked",
            |r| {
                run(&r.join("repo"), &["worktree", "lock", "../wt"]);
            },
            json!({ "force": true }),
            false,
        ),
        (
            "locked with a reason",
            |r| {
                run(
                    &r.join("repo"),
                    &[
                        "worktree",
                        "lock",
                        "--reason",
                        "on a stick\nsecond",
                        "../wt",
                    ],
                );
            },
            json!({}),
            false,
        ),
        (
            "locked by an interrupted creation",
            |r| {
                let reason = "vanish-create-0f9b1c2d-3e4f-4a5b-8c6d-7e8f9a0b1c2d";
                run(
                    &r.join("repo"),
                    &["worktree", "lock", "--reason", reason, "../wt"],
                );
            },
            json!({ "force": true }),
            false,
        ),
        (
            "detached",
            |r| {
                run(&r.join("wt"), &["checkout", "-q", "--detach"]);
            },
            json!({}),
            true,
        ),
        (
            "detached with a change",
            |r| {
                run(&r.join("wt"), &["checkout", "-q", "--detach"]);
                write(r, "wt/a.txt", "changed\n");
            },
            json!({}),
            false,
        ),
        ("missing folder", |r| remove(r, "wt"), json!({}), true),
        (
            "missing and locked",
            |r| {
                run(&r.join("repo"), &["worktree", "lock", "../wt"]);
                remove(r, "wt");
            },
            json!({}),
            false,
        ),
        (
            "registration already pruned",
            |r| {
                remove(r, "wt");
                run(&r.join("repo"), &["worktree", "prune"]);
            },
            json!({}),
            true,
        ),
        (
            "broken link file",
            |r| write(r, "wt/.git", "gitdir: /nowhere\n"),
            json!({ "force": true }),
            false,
        ),
        ("relative path", |_| {}, json!({ "path": "../wt" }), true),
        (
            "trailing separator",
            |_| {},
            json!({ "path": "$ROOT/wt/" }),
            true,
        ),
        // Git would match the short name; only the folder at this path counts.
        ("short name", |_| {}, json!({ "path": "wt" }), true),
        (
            "called from the worktree",
            |_| {},
            json!({ "cwd": "$ROOT/wt" }),
            true,
        ),
        (
            "plain folder",
            |r| write(r, "plain/keep.txt", "k\n"),
            json!({ "path": "$ROOT/plain", "force": true }),
            false,
        ),
        (
            "main checkout",
            |_| {},
            json!({ "path": "$ROOT/repo", "force": true }),
            false,
        ),
        (
            "another repository's worktree",
            |r| {
                support::init(&r.join("other"), &[("o", "o\n")]);
                run(
                    &r.join("other"),
                    &["worktree", "add", "-q", "-b", "theirs", "../theirs"],
                );
            },
            json!({ "path": "$ROOT/theirs", "force": true }),
            false,
        ),
        (
            "copy of a worktree",
            |r| {
                write(r, "copy/.git", std::fs::read(r.join("wt/.git")).unwrap());
                write(r, "copy/a.txt", "a\n");
            },
            json!({ "path": "$ROOT/copy", "force": true }),
            false,
        ),
        (
            "links to outside",
            |r| {
                write(r, "outside/precious.txt", "p\n");
                std::fs::create_dir_all(r.join("wt/ignored")).unwrap();
                link_directory(&r.join("outside"), &r.join("wt/ignored/link"));
            },
            json!({}),
            true,
        ),
        (
            "links to outside, forced",
            |r| {
                write(r, "outside/precious.txt", "p\n");
                link_directory(&r.join("outside"), &r.join("wt/untracked-link"));
            },
            json!({ "force": true }),
            true,
        ),
        (
            "read-only file",
            |r| {
                write(r, "wt/ignored/ro.txt", "r\n");
                let file = r.join("wt/ignored/ro.txt");
                let mut permissions = std::fs::metadata(&file).unwrap().permissions();
                permissions.set_readonly(true);
                std::fs::set_permissions(file, permissions).unwrap();
            },
            json!({}),
            true,
        ),
    ];
    let count = cases.len();
    for (name, change, extra, removed) in cases {
        let setup = |root: &Path| {
            with_worktree(root);
            change(root);
        };
        let answers = compare(oracle, name, &setup, &[removal(extra)]).await;
        assert_eq!(succeeded(&answers[0]), removed, "{name}: {}", answers[0]);
    }
    assert_eq!(count, 31);
}

#[tokio::test(flavor = "multi_thread")]
async fn keeps_populated_submodules_and_held_files() {
    let Some(mut oracle) = Oracle::start() else {
        return;
    };
    let oracle = &mut oracle;

    let worktree = |root: &Path| {
        with_submodule(root);
        run(
            &root.join("repo"),
            &["worktree", "add", "-q", "-b", "feature", "../wt"],
        );
    };
    let populated = |root: &Path| {
        worktree(root);
        let cloned = std::process::Command::new("git")
            .current_dir(root.join("wt"))
            .envs(support::git_env())
            .env("GIT_ALLOW_PROTOCOL", "file")
            .args(["submodule", "update", "-q", "--init"])
            .status()
            .unwrap();
        assert!(cloned.success());
    };
    // Deinitialized submodules leave their clone under the admin directory.
    let deinitialized = |root: &Path| {
        populated(root);
        run(&root.join("wt"), &["submodule", "deinit", "-q", "--all"]);
    };

    let empty = compare(
        oracle,
        "uninitialized submodule",
        &worktree,
        &[removal(json!({}))],
    )
    .await;
    assert!(succeeded(&empty[0]), "{}", empty[0]);

    let steps = [removal(json!({})), removal(json!({ "force": true }))];
    let full = compare(oracle, "populated submodule", &populated, &steps).await;
    assert!(
        detail(&full[0]).contains("containing submodules"),
        "{}",
        full[0]
    );
    assert!(succeeded(&full[1]), "{}", full[1]);

    let left = compare(oracle, "deinitialized submodule", &deinitialized, &steps).await;
    assert!(
        detail(&left[0]).contains("containing submodules"),
        "{}",
        left[0]
    );

    // A file something holds open cannot move on Windows: the folder stays whole.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let held: RefCell<Option<std::fs::File>> = RefCell::default();
        let hold = |root: &Path| {
            let file = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(root.join("wt/dir/b.txt"))
                .unwrap();
            *held.borrow_mut() = Some(file);
        };
        let release = |_: &Path| {
            held.borrow_mut().take();
        };
        let setup = |root: &Path| {
            with_worktree(root);
            write(root, "wt/ignored/i.txt", "i\n");
        };
        let steps = [
            Step::Do(&hold),
            removal(json!({})),
            Step::Do(&release),
            removal(json!({})),
        ];
        let answers = compare(oracle, "held file", &setup, &steps).await;
        assert!(
            detail(&answers[0]).contains("failed to delete"),
            "{}",
            answers[0]
        );
        assert!(succeeded(&answers[1]), "{}", answers[1]);
    }
    #[cfg(unix)]
    let _: Option<RefCell<()>> = None;
}

fn creation(input: Value, options: Value) -> Step<'static> {
    let mut merged = json!({
        "worktreesDirectory": "$ROOT/wts",
        "refreshIndexBeforeReturning": true,
    });
    for (key, value) in options.as_object().unwrap() {
        merged[key] = value.clone();
    }
    let mut args = json!({ "cwd": "$ROOT/repo", "path": null });
    for (key, value) in input.as_object().unwrap() {
        args[key] = value.clone();
    }
    call("createWorktree", json!([args, merged]))
}

fn with_refs(root: &Path) {
    repository(root);
    let repo = root.join("repo");
    run(&repo, &["branch", "feature"]);
    run(&repo, &["tag", "v1"]);
    run(root, &["clone", "-q", "--bare", "repo", "remote.git"]);
    run(&repo, &["remote", "add", "origin", "../remote.git"]);
    run(&repo, &["fetch", "-q", "origin"]);
    write(root, "repo/sub/tracked.txt", "t\n");
    commit_all(&repo, "sub");
    write(root, "repo/untracked-dir/x.txt", "x\n");
    write(root, "occupied/x.txt", "x\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn creates_worktrees_like_the_typescript_driver() {
    let Some(mut oracle) = Oracle::start() else {
        return;
    };
    let oracle = &mut oracle;

    let cases: Vec<(&str, Value, Value, bool)> = vec![
        (
            "existing branch",
            json!({ "refName": "feature" }),
            json!({}),
            true,
        ),
        (
            "new branch with a base",
            json!({ "refName": "main", "newRefName": "vanish/one", "baseRefName": "main" }),
            json!({}),
            true,
        ),
        (
            "new branch from a remote",
            json!({ "refName": "origin/main", "newRefName": "two", "baseRefName": "origin/main" }),
            json!({}),
            true,
        ),
        (
            "explicit path",
            json!({ "refName": "feature", "path": "$ROOT/here" }),
            json!({}),
            true,
        ),
        (
            "relative path",
            json!({ "refName": "feature", "path": "../rel" }),
            json!({}),
            true,
        ),
        ("tag", json!({ "refName": "v1" }), json!({}), true),
        (
            "long unicode name",
            json!({ "refName": "main", "newRefName": "fix/αβγδεζηθικλμνξοπρστ-very-long" }),
            json!({}),
            true,
        ),
        (
            "tracked subfolder",
            json!({ "cwd": "$ROOT/repo/sub", "refName": "feature" }),
            json!({}),
            true,
        ),
        (
            "untracked subfolder",
            json!({ "cwd": "$ROOT/repo/untracked-dir", "refName": "feature" }),
            json!({}),
            false,
        ),
        (
            "checked out",
            json!({ "refName": "main" }),
            json!({}),
            false,
        ),
        (
            "unknown ref",
            json!({ "refName": "nope" }),
            json!({}),
            false,
        ),
        (
            "unknown start point",
            json!({ "refName": "nope", "newRefName": "n" }),
            json!({}),
            false,
        ),
        (
            "taken name",
            json!({ "refName": "main", "newRefName": "feature" }),
            json!({}),
            false,
        ),
        (
            "occupied path",
            json!({ "refName": "main", "newRefName": "n", "path": "$ROOT/occupied" }),
            json!({}),
            false,
        ),
        (
            "option-like ref",
            json!({ "refName": "--detach" }),
            json!({}),
            false,
        ),
        (
            "option-like new name",
            json!({ "refName": "main", "newRefName": "-b" }),
            json!({}),
            false,
        ),
        (
            "relative worktrees directory",
            json!({ "refName": "feature" }),
            json!({ "worktreesDirectory": "some/where" }),
            false,
        ),
        (
            "not a repository",
            json!({ "cwd": "$ROOT/occupied", "refName": "main" }),
            json!({}),
            false,
        ),
    ];
    for (name, input, options, created) in cases {
        let steps = [creation(input, options)];
        let answers = compare(oracle, name, &with_refs, &steps).await;
        assert_eq!(succeeded(&answers[0]), created, "{name}: {}", answers[0]);
    }

    // The same branch gets the same folder name, with a number when that is taken.
    let detach = |root: &Path| {
        let parent = root.join("wts/repo");
        let first = std::fs::read_dir(parent).unwrap().next().unwrap().unwrap();
        run(&first.path(), &["checkout", "-q", "--detach"]);
    };
    let steps = [
        creation(json!({ "refName": "feature" }), json!({})),
        Step::Do(&detach),
        creation(json!({ "refName": "feature" }), json!({})),
    ];
    let answers = compare(oracle, "taken folder", &with_refs, &steps).await;
    let second = answers[1]["ok"]["worktree"]["path"].as_str().unwrap();
    assert!(second.ends_with("-2"), "{second}");
}

/// The project's file under the name each side looks for.
fn project_file(root: &Path, contents: &str) {
    write(root, "repo/vanish.json", contents);
    write(root, &format!("repo/{ORIGINAL_PROJECT_FILE}"), contents);
}

#[tokio::test(flavor = "multi_thread")]
async fn honors_project_files_and_hooks_like_the_typescript_driver() {
    let Some(mut oracle) = Oracle::start() else {
        return;
    };
    let oracle = &mut oracle;
    let input = || json!({ "refName": "main", "newRefName": "n" });

    let sparse = |root: &Path| {
        repository(root);
        project_file(
            root,
            "{ // sparse\n \"worktreeSparsePatternsPath\": \"./sparse\", }",
        );
        write(root, "repo/sparse", "/dir/\n");
        commit_all(&root.join("repo"), "sparse");
        run(&root.join("repo"), &["config", "checkout.workers", "2"]);
    };
    let answers = compare(oracle, "sparse", &sparse, &[creation(input(), json!({}))]).await;
    assert!(succeeded(&answers[0]), "{}", answers[0]);

    for (name, project) in [
        (
            "missing pattern file",
            r#"{"worktreeSparsePatternsPath": "nowhere"}"#,
        ),
        (
            "escaping pattern file",
            r#"{"worktreeSparsePatternsPath": "../x"}"#,
        ),
        ("pattern folder", r#"{"worktreeSparsePatternsPath": "dir"}"#),
        ("invalid project file", "{ nope"),
    ] {
        let setup = |root: &Path| {
            repository(root);
            project_file(root, project);
            commit_all(&root.join("repo"), "project");
        };
        let answers = compare(oracle, name, &setup, &[creation(input(), json!({}))]).await;
        assert_eq!(
            succeeded(&answers[0]),
            name == "invalid project file",
            "{name}: {}",
            answers[0]
        );
    }

    let hook = |script: &'static str| {
        move |root: &Path| {
            repository(root);
            let hook = root.join("repo/.git/hooks/post-checkout");
            write(root, "repo/.git/hooks/post-checkout", script);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let _ = hook;
        }
    };
    let passing = hook("#!/bin/sh\necho from-hook > hooked.txt\n");
    let answers = compare(oracle, "hook", &passing, &[creation(input(), json!({}))]).await;
    assert!(succeeded(&answers[0]), "{}", answers[0]);
    // As with plain Git, the worktree and branch of a failed hook stay.
    let failing = hook("#!/bin/sh\nexit 1\n");
    let answers = compare(
        oracle,
        "failing hook",
        &failing,
        &[creation(input(), json!({}))],
    )
    .await;
    assert!(!succeeded(&answers[0]), "{}", answers[0]);
}

/// `repo` with submodule `lib`, which has a submodule `inner`.
fn nested_submodules(root: &Path) {
    let add = |repo: &Path, url: &str, path: &str| {
        let added = std::process::Command::new("git")
            .current_dir(repo)
            .envs(support::git_env())
            .env("GIT_ALLOW_PROTOCOL", "file")
            .args(["submodule", "add", "-q", url, path])
            .status()
            .unwrap();
        assert!(added.success());
        commit_all(repo, "submodule");
    };
    support::init(&root.join("inner"), &[("i.txt", "i\n")]);
    support::init(&root.join("lib"), &[("l.txt", "l\n")]);
    add(&root.join("lib"), "../inner", "inner");
    repository(root);
    add(&root.join("repo"), "../lib", "lib");
}

#[tokio::test(flavor = "multi_thread")]
async fn checks_out_submodules_like_the_typescript_driver() {
    let Some(mut oracle) = Oracle::start() else {
        return;
    };
    let oracle = &mut oracle;
    let input = || json!({ "refName": "main", "newRefName": "n", "path": "$ROOT/wt" });

    for (name, setting, project) in [
        ("recursive", None, None),
        ("settings none", Some("none"), None),
        (
            "settings top level",
            Some("top-level"),
            Some(r#"{"worktreeSubmodules":"none"}"#),
        ),
        (
            "project none",
            None,
            Some(r#"{"worktreeSubmodules":"none"}"#),
        ),
        (
            "project top level",
            None,
            Some(r#"{"worktreeSubmodules":"top-level"}"#),
        ),
    ] {
        let setup = |root: &Path| {
            nested_submodules(root);
            if let Some(project) = project {
                project_file(root, project);
                commit_all(&root.join("repo"), "project");
            }
        };
        let options = setting.map_or_else(|| json!({}), |mode| json!({ "submodules": mode }));
        let answers = compare(oracle, name, &setup, &[creation(input(), options)]).await;
        assert!(succeeded(&answers[0]), "{name}: {}", answers[0]);
    }

    let unreachable = |root: &Path| {
        nested_submodules(root);
        std::fs::rename(root.join("lib"), root.join("lib-gone")).unwrap();
        std::fs::remove_dir_all(root.join("repo/.git/modules")).unwrap();
    };
    let answers = compare(
        oracle,
        "unreachable",
        &unreachable,
        &[creation(input(), json!({}))],
    )
    .await;
    assert_eq!(
        answers[0]["ok"]["events"].as_array().unwrap().last(),
        Some(&json!({ "submodulesFinished": false })),
        "{}",
        answers[0]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_and_prunes_worktrees_like_the_typescript_driver() {
    let Some(mut oracle) = Oracle::start() else {
        return;
    };
    let oracle = &mut oracle;

    let many = |root: &Path| {
        repository(root);
        let repo = root.join("repo");
        for name in ["attached", "locked", "gone", "moved", "detached"] {
            let path = format!("../{name}");
            run(&repo, &["worktree", "add", "-q", "-b", name, &path]);
        }
        run(&root.join("detached"), &["checkout", "-q", "--detach"]);
        run(&repo, &["worktree", "lock", "../locked"]);
        remove(root, "locked");
        remove(root, "gone");
        std::fs::rename(root.join("moved"), root.join("elsewhere")).unwrap();
    };
    let steps = [
        call("listWorktreePaths", json!(["$ROOT/repo"])),
        call("listWorktreePaths", json!(["$ROOT/attached"])),
        call("pruneWorktrees", json!([{ "cwd": "$ROOT/repo" }])),
        call("listWorktreePaths", json!(["$ROOT/repo"])),
    ];
    let answers = compare(oracle, "many", &many, &steps).await;
    assert_eq!(
        answers[0]["ok"].as_array().unwrap().len(),
        3,
        "{}",
        answers[0]
    );

    let bare = |root: &Path| {
        repository(root);
        run(root, &["clone", "-q", "--bare", "repo", "bare.git"]);
        run(
            &root.join("bare.git"),
            &["worktree", "add", "-q", "../of-bare", "main"],
        );
    };
    let steps = [
        call("listWorktreePaths", json!(["$ROOT/of-bare"])),
        call(
            "removeWorktree",
            json!([{ "cwd": "$ROOT/bare.git", "path": "$ROOT/of-bare" }]),
        ),
    ];
    let answers = compare(oracle, "bare", &bare, &steps).await;
    assert!(succeeded(&answers[1]), "{}", answers[1]);
}
