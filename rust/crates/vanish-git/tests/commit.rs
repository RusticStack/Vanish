//! Commit, hooks and push as recorded: the answers and the state they leave behind.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helpers fail by panicking"
)]

mod case;
mod support;

use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use case::{Case, answer, driver, git, push_state};
use serde_json::{Value, json};
use support::{Recording, commit_all, remove, run, try_run, write};
use tokio_util::sync::CancellationToken;
use vanish_git::commit::{CommitOptions, CommitStage, PatchDetail};
use vanish_git::error::OutputStream;
use vanish_git::exec::CommandProgress;
use vanish_git::hooks::HookPolicy;
use vanish_git::push::PushOptions;
use vanish_git::status::Status;

/// A repository on `main` with a few files and an identity of its own.
fn basic(root: &Path) {
    let work = root.join("work");
    support::init(
        &work,
        &[
            ("a.txt", "one\ntwo\nthree\n"),
            ("b.txt", "bee\n"),
            ("dir/c.txt", "sea\n"),
            ("gone.txt", "going\n"),
            (".gitignore", "*.log\n"),
        ],
    );
    run(&work, &["config", "user.name", "A"]);
    run(&work, &["config", "user.email", "a@example.com"]);
}

fn dirty(root: &Path) {
    basic(root);
    let work = root.join("work");
    write(&work, "a.txt", "one\nTWO\nthree\n");
    write(&work, "new.txt", "fresh\n");
    write(&work, "image.png", b"\x89PNG\0\x01\x02");
    write(&work, "noise.log", "ignored\n");
    remove(&work, "gone.txt");
}

fn hook(work: &Path, name: &str, script: &str) {
    let path = work.join(".git/hooks").join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, format!("#!/bin/sh\n{script}")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

async fn check_prepare(
    recording: &Recording,
    context: &str,
    setup: impl Fn(&Path),
    subdirectory: &str,
    files: Option<&[&str]>,
    detail: PatchDetail,
) {
    let mut case = Case::new(recording, context, setup);
    let files: Option<Vec<String>> = files.map(|files| files.iter().map(|&f| f.into()).collect());
    let context = driver(&case.state)
        .prepare_commit_context(
            &case.work().join(subdirectory),
            files.as_deref(),
            detail,
            &CancellationToken::new(),
        )
        .await;
    case.check("context", answer(context));
}

/// The staged patch is decoded as one buffer, so each encoding is staged on its own.
#[tokio::test]
async fn legacy_encodings_are_read_as_recorded() {
    let recording = Recording::open("legacy_encodings");
    let samples: &[(&str, &[u8])] = &[
        ("gbk", b"\xc4\xe3\xba\xc3\xa3\xac\xca\xc0\xbd\xe7\xa1\xa3\xce\xd2\xc3\xc7\xd4\xda\xd5\xe2\xc0\xef\n"),
        ("gb18030-four-byte", b"\xd6\xd0\xce\xc4 \x95\x32\x82\x36 \xb5\xc4\xce\xc4\xbc\xfe\n"),
        ("big5", b"\xb3\x6f\xac\x4f\xa4\x40\xad\xd3\xa4\xa4\xa4\xe5\xc0\xc9\xae\xd7\n"),
        ("shift-jis", b"\x82\xb1\x82\xea\x82\xcd\x93\xfa\x96\x7b\x8c\xea\x82\xc5\x82\xb7\x81\x42\n"),
        ("euc-jp", b"\xa4\xb3\xa4\xec\xa4\xcf\xc6\xfc\xcb\xdc\xb8\xec\xa4\xc7\xa4\xb9\xa1\xa3\n"),
        ("euc-kr", b"\xbe\xc8\xb3\xe7\xc7\xcf\xbc\xbc\xbf\xe4 \xbc\xbc\xb0\xe8\n"),
        ("windows-1251", b"\xcf\xf0\xe8\xe2\xe5\xf2, \xec\xe8\xf0! \xdd\xf2\xee \xf4\xe0\xe9\xeb.\n"),
        ("windows-1252", b"\x93Smart quotes\x94 and an ellipsis\x85 caf\xe9 \xfcber\n"),
        ("invalid-utf8", b"ok \xc3\xa9 then \xff\xfe and \xe2\x82\n"),
        ("utf8-bom", b"\xef\xbb\xbfwith a mark\n"),
        ("high-bytes", b"\x81\x81\x90\xa0\xfe\xff\x80 \x8f\x9d\n"),
    ];
    let mut case = Case::new(&recording, "encodings", |root| {
        basic(root);
        for (name, bytes) in samples {
            write(&root.join("work"), name, bytes);
        }
    });
    let driver = driver(&case.state);
    for (name, _) in samples {
        let context = driver
            .prepare_commit_context(
                &case.work(),
                Some(&[(*name).to_owned()]),
                PatchDetail::WithPatch,
                &CancellationToken::new(),
            )
            .await;
        case.check(name, answer(context));
    }
}

#[tokio::test]
async fn a_commit_is_prepared_as_recorded() {
    let recording = &Recording::open("prepare_commit");
    let full = PatchDetail::WithPatch;
    check_prepare(recording, "clean", basic, "", None, full).await;
    check_prepare(recording, "everything", dirty, "", None, full).await;
    check_prepare(
        recording,
        "summary only",
        dirty,
        "",
        None,
        PatchDetail::SummaryOnly,
    )
    .await;
    check_prepare(recording, "from a subdirectory", dirty, "dir", None, full).await;
    check_prepare(
        recording,
        "selected",
        dirty,
        "dir",
        Some(&["a.txt", "gone.txt"]),
        full,
    )
    .await;
    let forced = |root: &Path| {
        dirty(root);
        let work = root.join("work");
        write(&work, "kept.log", "forced\n");
        run(&work, &["add", "-f", "kept.log"]);
        run(&work, &["rm", "-q", "--cached", "b.txt"]);
        write(&work, "kept.log", "forced, then edited\n");
    };
    check_prepare(
        recording,
        "force-added ignored and staged deletion",
        forced,
        "",
        Some(&["kept.log", "b.txt", "a.txt"]),
        full,
    )
    .await;
    check_prepare(
        recording,
        "force-added ignored, all",
        forced,
        "",
        None,
        full,
    )
    .await;
    check_prepare(
        recording,
        "selected ignored file that is not staged",
        dirty,
        "",
        Some(&["noise.log"]),
        full,
    )
    .await;
    check_prepare(
        recording,
        "selected missing file",
        dirty,
        "",
        Some(&["nowhere.txt"]),
        full,
    )
    .await;
    check_prepare(
        recording,
        "large patch and legacy encoding",
        |root| {
            basic(root);
            let work = root.join("work");
            let large: String = (0..4000).map(|n| format!("line number {n}\n")).collect();
            write(&work, "large.txt", large);
            // "这是一个中文文件，我们的内容" in GB18030.
            write(
                &work,
                "a-chinese.txt",
                b"\xd5\xe2\xca\xc7\xd2\xbb\xb8\xf6\xd6\xd0\xce\xc4\xce\xc4\xbc\xfe\xa3\xac\xce\xd2\xc3\xc7\xb5\xc4\xc4\xda\xc8\xdd\n",
            );
        },
        "",
        None,
        full,
    )
    .await;
    check_prepare(
        recording,
        "unborn",
        |root| {
            let work = root.join("work");
            support::init(&work, &[]);
            write(&work, "first.txt", "hello\n");
        },
        "",
        None,
        full,
    )
    .await;
    check_prepare(
        recording,
        "merge resolved to HEAD",
        |root| {
            merge_conflict(root);
            let work = root.join("work");
            write(&work, "a.txt", "main side\n");
            run(&work, &["add", "a.txt"]);
        },
        "",
        None,
        full,
    )
    .await;
    check_prepare(
        recording,
        "conflict markers",
        merge_conflict,
        "",
        None,
        full,
    )
    .await;
}

fn merge_conflict(root: &Path) {
    basic(root);
    let work = root.join("work");
    run(&work, &["checkout", "-q", "-b", "side"]);
    write(&work, "a.txt", "other side\n");
    commit_all(&work, "side");
    run(&work, &["checkout", "-q", "main"]);
    write(&work, "a.txt", "main side\n");
    commit_all(&work, "main");
    assert!(!try_run(&work, &["merge", "side"]).0);
}

#[derive(Default)]
struct Commit<'a> {
    subdirectory: &'a str,
    subject: &'a str,
    body: &'a str,
    expected_branch: Option<&'a str>,
    /// `Some(None)` stages everything.
    stage: Option<Option<&'a [&'a str]>>,
    unverified: bool,
}

/// Each stream's lines, and the hooks, in order: between them the order is by chance.
fn event_summary(events: &[Value]) -> Value {
    let of = |keep: &dyn Fn(&Value) -> bool| -> Vec<Value> {
        events.iter().filter(|event| keep(event)).cloned().collect()
    };
    json!({
        "stdout": of(&|e| e["stream"] == "stdout"),
        "stderr": of(&|e| e["stream"] == "stderr"),
        "hooks": of(&|e| e["kind"] != "line"),
    })
}

async fn check_commit(
    recording: &Recording,
    context: &str,
    setup: impl Fn(&Path),
    commit: Commit<'_>,
) {
    let mut case = Case::new(recording, context, setup);
    let files: Option<Vec<String>> = commit
        .stage
        .flatten()
        .map(|files| files.iter().map(|&f| f.into()).collect());
    let subject = if commit.subject.is_empty() {
        "Change things"
    } else {
        commit.subject
    };
    let events = Mutex::new(Vec::new());
    let progress = |event: CommandProgress<'_>| {
        events.lock().unwrap().push(match event {
            CommandProgress::Output { stream, line } => {
                let stream = if stream == OutputStream::Stdout {
                    "stdout"
                } else {
                    "stderr"
                };
                json!({ "kind": "line", "stream": stream, "text": line })
            }
            CommandProgress::HookStarted(name) => json!({ "kind": "start", "name": name }),
            CommandProgress::HookFinished(hook) => {
                json!({ "kind": "finish", "name": hook.hook_name, "exitCode": hook.exit_code })
            }
        });
    };
    let result = driver(&case.state)
        .commit(
            &case.work().join(commit.subdirectory),
            subject,
            commit.body,
            CommitOptions {
                progress: Some(&progress),
                expected_branch: commit.expected_branch,
                stage: commit.stage.map(|_| CommitStage {
                    file_paths: files.as_deref(),
                    unverified: commit.unverified,
                }),
                ..CommitOptions::default()
            },
            &CancellationToken::new(),
        )
        .await;
    case.answer("progress", event_summary(&events.into_inner().unwrap()));
    case.check("commit", answer(result));
}

#[tokio::test]
async fn commits_as_recorded() {
    let recording = &Recording::open("commit");
    let staged = |root: &Path| {
        dirty(root);
        run(&root.join("work"), &["add", "a.txt"]);
    };
    check_commit(
        recording,
        "what is staged",
        staged,
        Commit {
            body: "\n \t\n  indented body\n\n",
            ..Commit::default()
        },
    )
    .await;
    check_commit(
        recording,
        "stage everything",
        dirty,
        Commit {
            stage: Some(None),
            ..Commit::default()
        },
    )
    .await;
    check_commit(
        recording,
        "stage selected beside other staged work",
        |root| {
            dirty(root);
            let work = root.join("work");
            write(&work, "b.txt", "staged elsewhere\n");
            run(&work, &["add", "b.txt"]);
        },
        Commit {
            subdirectory: "dir",
            stage: Some(Some(&["a.txt", "new.txt", "gone.txt"])),
            ..Commit::default()
        },
    )
    .await;
    check_commit(
        recording,
        "nothing to commit",
        basic,
        Commit {
            stage: Some(None),
            ..Commit::default()
        },
    )
    .await;
    check_commit(recording, "nothing staged", dirty, Commit::default()).await;
    check_commit(
        recording,
        "unverified empty selection keeps staged work",
        staged,
        Commit {
            stage: Some(Some(&["b.txt"])),
            unverified: true,
            ..Commit::default()
        },
    )
    .await;
    check_commit(
        recording,
        "another branch",
        staged,
        Commit {
            expected_branch: Some("elsewhere"),
            ..Commit::default()
        },
    )
    .await;
    check_commit(
        recording,
        "rejected by pre-commit",
        |root| {
            dirty(root);
            let work = root.join("work");
            write(&work, "b.txt", "staged before\n");
            run(&work, &["add", "b.txt"]);
            hook(
                &work,
                "pre-commit",
                "echo checking\necho 'lint failed' >&2\nexit 1\n",
            );
        },
        Commit {
            stage: Some(Some(&["a.txt"])),
            ..Commit::default()
        },
    )
    .await;
    check_commit(
        recording,
        "hooks that write and add files",
        |root| {
            dirty(root);
            let work = root.join("work");
            write(&work, "b.txt", "staged before\n");
            run(&work, &["add", "b.txt"]);
            hook(
                &work,
                "pre-commit",
                "printf 'made by hook\\n' > generated.txt\ngit add generated.txt\nprintf 'progress 1\\rprogress 2\\n'\n",
            );
            hook(&work, "post-commit", "echo done >&2\n");
        },
        Commit {
            stage: Some(Some(&["a.txt", "new.txt"])),
            ..Commit::default()
        },
    )
    .await;
    check_commit(
        recording,
        "a post-commit hook that commits again",
        |root| {
            dirty(root);
            hook(
                &root.join("work"),
                "post-commit",
                "test -e .git/again && exit 0\ntouch .git/again\ngit commit -q --allow-empty -m second\n",
            );
        },
        Commit {
            stage: Some(Some(&["a.txt"])),
            ..Commit::default()
        },
    )
    .await;
    check_commit(
        recording,
        "conflict markers",
        merge_conflict,
        Commit {
            stage: Some(None),
            ..Commit::default()
        },
    )
    .await;
    check_commit(
        recording,
        "selection during a merge",
        merge_conflict,
        Commit {
            stage: Some(Some(&["a.txt"])),
            ..Commit::default()
        },
    )
    .await;
    check_commit(
        recording,
        "resolved merge",
        |root| {
            merge_conflict(root);
            write(&root.join("work"), "a.txt", "both sides\n=======\n");
        },
        Commit {
            stage: Some(None),
            ..Commit::default()
        },
    )
    .await;
    check_commit(
        recording,
        "first commit",
        |root| {
            let work = root.join("work");
            support::init(&work, &[]);
            run(&work, &["config", "user.name", "A"]);
            run(&work, &["config", "user.email", "a@example.com"]);
            write(&work, "first.txt", "hello\n");
            write(&work, "second.txt", "there\n");
        },
        Commit {
            stage: Some(Some(&["first.txt"])),
            ..Commit::default()
        },
    )
    .await;
}

/// `basic` with `main` pushed to a bare remote beside it.
fn with_remote(root: &Path) {
    basic(root);
    let work = root.join("work");
    run(root, &["init", "-q", "--bare", "remote.git"]);
    run(&work, &["remote", "add", "origin", "../remote.git"]);
    run(
        &work,
        &["config", "remote.origin.followRemoteHEAD", "never"],
    );
    run(&work, &["push", "-q", "-u", "origin", "main"]);
}

fn ahead(root: &Path) {
    with_remote(root);
    let work = root.join("work");
    write(&work, "b.txt", "more\n");
    commit_all(&work, "more");
}

#[derive(Default, Clone, Copy)]
struct Push<'a> {
    fallback: Option<&'a str>,
    remote_name: Option<&'a str>,
    expected_branch: Option<&'a str>,
    /// The base-branch resolver belongs to status; scenarios say what it would find.
    comparable_base: bool,
    /// `Some`: push under an approval, of what is there when `true`.
    approve: Option<bool>,
}

async fn check_push(recording: &Recording, context: &str, setup: impl Fn(&Path), push: Push<'_>) {
    let mut case = Case::new(recording, context, setup);
    let cancel = CancellationToken::new();
    let driver = driver(&case.state);
    let work = case.work();

    let hooks = driver.push_hooks(&work, &cancel).await;
    let digest = hooks
        .as_ref()
        .ok()
        .and_then(|hooks| hooks.as_ref().map(|hooks| hooks.digest.clone()));
    // The digest covers the paths of the files.
    let strip = |mut value: Value| {
        for place in ["/ok", "/error/hooks"] {
            if let Some(hooks) = value.pointer_mut(place).and_then(Value::as_object_mut) {
                hooks.remove("digest");
            }
        }
        value
    };
    case.check("hooks", strip(answer(hooks)));

    let status = Status::new(git(), Box::new(|| Duration::from_secs(30)));
    let mut state = push_state(&status, &work).await.unwrap_or_default();
    status.shutdown();
    state.has_comparable_base = push.comparable_base;
    if let Some(branch) = &state.branch {
        let target = driver
            .resolve_push_target(&work, branch, state.has_upstream, &cancel)
            .await;
        case.check("target", answer(target));
    }

    let driver = match push.approve {
        Some(is_matching) => driver.with_hooks(HookPolicy::ApprovedPush {
            digest: if is_matching {
                digest
            } else {
                Some("stale".into())
            },
        }),
        None => driver,
    };
    let pushed = driver
        .push_current_branch(
            &work,
            &state,
            push.fallback,
            PushOptions {
                remote_name: push.remote_name,
                expected_branch: push.expected_branch,
            },
            &cancel,
        )
        .await;
    case.check("push", strip(answer(pushed)));
}

#[tokio::test]
async fn pushes_as_recorded() {
    let recording = &Recording::open("push");
    let plain = Push::default();
    check_push(recording, "ahead of upstream", ahead, plain).await;
    check_push(recording, "up to date", with_remote, plain).await;
    check_push(recording, "no remote", basic, plain).await;
    check_push(
        recording,
        "new branch",
        |root| {
            with_remote(root);
            let work = root.join("work");
            run(&work, &["checkout", "-q", "-b", "feature/new"]);
            write(&work, "b.txt", "feature\n");
            commit_all(&work, "feature");
        },
        Push {
            comparable_base: true,
            ..plain
        },
    )
    .await;
    check_push(
        recording,
        "branch that tracks a base",
        |root| {
            with_remote(root);
            let work = root.join("work");
            run(
                &work,
                &["checkout", "-q", "-b", "topic", "--track", "origin/main"],
            );
            write(&work, "b.txt", "topic\n");
            commit_all(&work, "topic");
        },
        plain,
    )
    .await;
    check_push(
        recording,
        "branch that tracks a local branch",
        |root| {
            with_remote(root);
            let work = root.join("work");
            run(
                &work,
                &["checkout", "-q", "-b", "local-topic", "--track", "main"],
            );
            write(&work, "b.txt", "local\n");
            commit_all(&work, "local");
        },
        plain,
    )
    .await;
    check_push(
        recording,
        "upstream deleted and pruned",
        |root| {
            with_remote(root);
            let work = root.join("work");
            run(&work, &["checkout", "-q", "-b", "gone"]);
            write(&work, "b.txt", "gone\n");
            commit_all(&work, "gone");
            run(&work, &["push", "-q", "-u", "origin", "gone"]);
            run(&work, &["push", "-q", "origin", "--delete", "gone"]);
        },
        Push {
            comparable_base: true,
            ..plain
        },
    )
    .await;
    check_push(
        recording,
        "push remote of a fork",
        |root| {
            ahead(root);
            run(root, &["init", "-q", "--bare", "fork.git"]);
            let work = root.join("work");
            run(&work, &["remote", "add", "fork", "../fork.git"]);
            run(&work, &["config", "remote.pushDefault", "fork"]);
        },
        plain,
    )
    .await;
    check_push(
        recording,
        "requested remote",
        |root| {
            ahead(root);
            run(root, &["init", "-q", "--bare", "fork.git"]);
            let work = root.join("work");
            run(&work, &["remote", "add", "fork", "../fork.git"]);
            run(&work, &["config", "branch.autoSetupRebase", "always"]);
        },
        Push {
            remote_name: Some("fork"),
            ..plain
        },
    )
    .await;
    let diverged = |root: &Path| {
        ahead(root);
        let work = root.join("work");
        run(&work, &["push", "-q"]);
        run(&work, &["reset", "-q", "--hard", "HEAD~1"]);
        write(&work, "b.txt", "other\n");
        commit_all(&work, "other");
    };
    check_push(recording, "rejected, not a fast forward", diverged, plain).await;
    check_push(
        recording,
        "rejected by the server",
        |root| {
            ahead(root);
            let path = root.join("remote.git/hooks/pre-receive");
            std::fs::write(&path, "#!/bin/sh\necho 'error: policy' >&2\nexit 1\n").unwrap();
        },
        plain,
    )
    .await;
    check_push(
        recording,
        "detached",
        |root| {
            with_remote(root);
            run(&root.join("work"), &["checkout", "-q", "--detach"]);
        },
        plain,
    )
    .await;
    check_push(
        recording,
        "another branch",
        ahead,
        Push {
            expected_branch: Some("elsewhere"),
            ..plain
        },
    )
    .await;
    let failing_hook = |root: &Path| {
        ahead(root);
        hook(
            &root.join("work"),
            "pre-push",
            "echo 'fatal: Authentication failed' >&2\nexit 3\n",
        );
    };
    check_push(recording, "stopped by pre-push", failing_hook, plain).await;
    let hooked = |root: &Path| {
        ahead(root);
        let work = root.join("work");
        hook(&work, "pre-push", "echo ran >> .git/ran\n");
        run(
            &work,
            &["config", "hook.audit.command", "echo audit >> .git/ran"],
        );
        run(&work, &["config", "hook.audit.event", "pre-push"]);
    };
    check_push(
        recording,
        "approved hooks",
        hooked,
        Push {
            approve: Some(true),
            ..plain
        },
    )
    .await;
    check_push(
        recording,
        "hooks that changed since approval",
        hooked,
        Push {
            approve: Some(false),
            ..plain
        },
    )
    .await;
    check_push(
        recording,
        "husky shim",
        |root| {
            ahead(root);
            let work = root.join("work");
            run(&work, &["config", "core.hooksPath", ".husky/_"]);
            write(
                &work,
                ".husky/_/pre-push",
                "#!/usr/bin/env sh\n. \"$(dirname \"$0\")/h\"",
            );
            write(
                &work,
                ".husky/_/h",
                "sh \"$(dirname \"$0\")/../$(basename \"$0\")\"\n",
            );
            write(&work, ".husky/pre-push", "echo husky >> .git/ran\n");
        },
        Push {
            approve: Some(true),
            ..plain
        },
    )
    .await;
}

#[tokio::test]
async fn a_range_is_read_as_recorded() {
    let recording = Recording::open("range_context");
    let mut case = Case::new(&recording, "topic", |root| {
        basic(root);
        let work = root.join("work");
        run(&work, &["checkout", "-q", "-b", "topic"]);
        let large: String = (0..6000).map(|n| format!("generated line {n}\n")).collect();
        write(&work, "large.txt", large);
        write(&work, "image.png", b"\x89PNG\0\x01\x02");
        commit_all(&work, "topic work: ünïcode subject");
        write(&work, "a.txt", "changed\n");
        commit_all(&work, "second");
    });
    // For a base that is not there all three reads fail, and the driver names whichever
    // failed first.
    let whichever_failed = |mut answer: Value| {
        if let Some(error) = answer.get_mut("error").and_then(Value::as_object_mut) {
            for field in ["operation", "argumentCount", "stderrLength"] {
                error.remove(field);
            }
        }
        answer
    };
    for base in ["main", "no-such-branch"] {
        let range = driver(&case.state)
            .read_range_context(&case.work(), base, &CancellationToken::new())
            .await;
        case.check(base, whichever_failed(answer(range)));
    }
}
