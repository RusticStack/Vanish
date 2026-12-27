//! What recordings cannot show: cancelling, the background index refresh and the refs cache.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod driver_support;
mod support;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use driver_support::driver;
use support::{run, write, write_hook};
use tokio_util::sync::CancellationToken;
use vanish_git::branches::SwitchRefInput;
use vanish_git::refs::ListRefsInput;
use vanish_git::worktree::{
    CreateWorktreeInput, CreateWorktreeOptions, RemoveWorktreeInput, WorktreeProgress,
};
use vanish_git::{DriverError, GitDriver};

fn repository() -> (tempfile::TempDir, PathBuf) {
    let base = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(base.path()).unwrap();
    support::init(
        &root.join("repo"),
        &[("a.txt", "a\n"), ("dir/b.txt", "b\n")],
    );
    (base, root)
}

fn creation(cwd: &Path, path: &Path, new: &str) -> CreateWorktreeInput {
    CreateWorktreeInput {
        cwd: cwd.to_path_buf(),
        ref_name: "main".to_owned(),
        new_ref_name: Some(new.to_owned()),
        base_ref_name: None,
        path: Some(path.to_string_lossy().into_owned()),
    }
}

fn leftovers(git_dir: &Path) -> Vec<String> {
    std::fs::read_dir(git_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".lock") || name.ends_with(".vanish-refresh"))
        .collect()
}

async fn cancel_during_checkout(driver: &GitDriver, cwd: &Path, root: &Path) {
    let repo = root.join("repo");
    let worktree = root.join("cancelled ü");
    // The hook connects back, prints a progress line and waits to be killed.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let gate = root.join("hook-gate.cjs");
    write(
        root,
        "hook-gate.cjs",
        format!(
            "const s = require('node:net').connect({port}, '127.0.0.1'); s.on('connect', () => process.stderr.write('Updating files:  50% (1/1000)\\n')); s.on('error', () => process.exit()); s.on('close', () => process.exit()); s.resume();"
        ),
    );
    let hook = format!(
        "#!/bin/sh\nexec node \"{}\"\n",
        gate.to_string_lossy().replace('\\', "/")
    );
    write_hook(&repo, ".git/hooks/post-checkout", hook);
    let connection = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        // Ends when the hook's process does, which closes the socket.
        let _ = socket.read(&mut [0; 1]);
    });

    let cancel = CancellationToken::new();
    let claims = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let options = CreateWorktreeOptions {
        progress: Some({
            let (cancel, claims) = (cancel.clone(), claims.clone());
            Arc::new(move |event| match event {
                WorktreeProgress::Checkout { total: 1000, .. } => cancel.cancel(),
                WorktreeProgress::Claimed(_) => {
                    claims.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                _ => {}
            })
        }),
        ..CreateWorktreeOptions::default()
    };
    let input = creation(cwd, &worktree, "vanish/cancel");
    let cancelled = tokio::time::timeout(
        Duration::from_secs(60),
        driver.create_worktree(&input, &options, &cancel),
    )
    .await
    .expect("the cancel is noticed");
    assert!(
        matches!(cancelled, Err(DriverError::Cancelled)),
        "{cancelled:?}"
    );
    assert_eq!(claims.load(std::sync::atomic::Ordering::SeqCst), 0);
    let listed = run(cwd, &["worktree", "list", "--porcelain"]);
    assert!(!listed.contains("cancelled"), "{listed}");
    assert_eq!(run(cwd, &["branch", "--list", "vanish/cancel"]), "");
    assert!(!worktree.exists());
    connection.join().unwrap();

    // A retry gets the same path and branch.
    std::fs::remove_file(repo.join(".git/hooks/post-checkout")).unwrap();
    driver
        .create_worktree(
            &input,
            &CreateWorktreeOptions::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    let listed = run(cwd, &["worktree", "list", "--porcelain"]);
    assert!(!listed.contains("locked"), "{listed}");
    assert_eq!(
        run(&worktree, &["branch", "--show-current"]),
        "vanish/cancel\n"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hook_that_prints_megabytes_does_not_stop_a_switch() {
    let (_base, root) = repository();
    let repo = root.join("repo");
    run(&repo, &["branch", "other"]);
    let hook = "#!/bin/sh\nyes 'a line of a hook' | head -c 1100000 >&2\n";
    write_hook(&repo, ".git/hooks/post-checkout", hook);
    let switch = SwitchRefInput {
        cwd: repo,
        ref_name: "other".to_owned(),
    };
    let switched = driver(&root)
        .switch_ref(&switch, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(switched.ref_name.as_deref(), Some("other"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_before_the_claim_removes_the_worktree_and_branch() {
    for linked in [false, true] {
        let (_base, root) = repository();
        let repo = root.join("repo");
        let cwd = if linked {
            run(&repo, &["config", "worktree.useRelativePaths", "true"]);
            run(&repo, &["worktree", "add", "-q", "--detach", "../checkout"]);
            root.join("checkout")
        } else {
            repo
        };
        cancel_during_checkout(&driver(&root), &cwd, &root).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_after_the_claim_keeps_the_worktree() {
    let (_base, root) = repository();
    let repo = root.join("repo");
    let worktree = root.join("kept");
    let cancel = CancellationToken::new();
    let options = CreateWorktreeOptions {
        progress: Some({
            let cancel = cancel.clone();
            Arc::new(move |event| {
                if matches!(event, WorktreeProgress::Claimed(_)) {
                    cancel.cancel();
                }
            })
        }),
        ..CreateWorktreeOptions::default()
    };
    let result = driver(&root)
        .create_worktree(&creation(&repo, &worktree, "kept"), &options, &cancel)
        .await;
    assert!(matches!(result, Err(DriverError::Cancelled)), "{result:?}");
    assert_eq!(run(&worktree, &["branch", "--show-current"]), "kept\n");
    let listed = run(&repo, &["worktree", "list", "--porcelain"]);
    assert!(!listed.contains("locked"), "{listed}");
}

#[tokio::test(flavor = "multi_thread")]
async fn refreshes_the_new_index_in_the_background_and_leaves_nothing_behind() {
    let (_base, root) = repository();
    let repo = root.join("repo");
    let driver = driver(&root);
    let worktree = root.join("background");
    let cancel = CancellationToken::new();
    driver
        .create_worktree(
            &creation(&repo, &worktree, "background"),
            &CreateWorktreeOptions::default(),
            &cancel,
        )
        .await
        .unwrap();
    driver.finish_index_refreshes().await;
    let admin = repo.join(".git/worktrees/background");
    assert_eq!(leftovers(&admin), Vec::<String>::new());
    // Not racy any more: the index is newer than the second the files were checked out in.
    let modified = |path: PathBuf| {
        let time = std::fs::metadata(path).unwrap().modified().unwrap();
        time.duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    };
    assert!(modified(admin.join("index")) > modified(worktree.join("a.txt")));
    assert_eq!(run(&worktree, &["status", "--porcelain"]), "");

    // Removing straight away stops the pending refresh instead of racing it.
    let removed = root.join("removed");
    driver
        .create_worktree(
            &creation(&repo, &removed, "removed"),
            &CreateWorktreeOptions::default(),
            &cancel,
        )
        .await
        .unwrap();
    let input = RemoveWorktreeInput {
        cwd: repo.clone(),
        path: removed.to_string_lossy().into_owned(),
        ..RemoveWorktreeInput::default()
    };
    driver.remove_worktree(&input, &cancel).await.unwrap();
    assert!(!removed.exists());
    assert!(!repo.join(".git/worktrees/removed").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn one_of_two_creations_of_a_branch_wins() {
    let (_base, root) = repository();
    let repo = root.join("repo");
    let driver = driver(&root);
    let cancel = CancellationToken::new();
    let options = CreateWorktreeOptions::default();
    let first = creation(&repo, &root.join("first"), "same");
    let second = creation(&repo, &root.join("second"), "same");
    let (first, second) = tokio::join!(
        driver.create_worktree(&first, &options, &cancel),
        driver.create_worktree(&second, &options, &cancel),
    );
    assert_ne!(first.is_ok(), second.is_ok(), "{first:?} {second:?}");
    let winner = first.or(second).unwrap().worktree.path;
    assert_eq!(
        run(Path::new(&winner), &["branch", "--show-current"]),
        "same\n"
    );
    assert_eq!(
        run(&repo, &["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        2
    );
    driver.finish_index_refreshes().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_external_worktrees_and_branches_within_the_snapshot_window() {
    let (_base, root) = repository();
    let repo = root.join("repo");
    run(&repo, &["branch", "feature"]);
    let driver = driver(&root);
    let cancel = CancellationToken::new();
    let list = async |query: &str, refresh: bool| {
        let input = ListRefsInput {
            cwd: repo.clone(),
            query: Some(query.to_owned()),
            refresh,
            ..ListRefsInput::default()
        };
        driver.list_refs(&input, &cancel).await.unwrap().refs
    };
    let held = async || list("feature", true).await[0].worktree_path.clone();
    let spelled = |name: &str| Some(root.join(name).to_string_lossy().into_owned());

    assert_eq!(held().await, None);
    run(
        &repo,
        &["worktree", "add", "-q", "../another checkout", "feature"],
    );
    assert_eq!(held().await, spelled("another checkout"));
    run(
        &repo,
        &[
            "worktree",
            "move",
            "../another checkout",
            "../moved checkout",
        ],
    );
    assert_eq!(held().await, spelled("moved checkout"));
    run(&repo, &["worktree", "remove", "../moved checkout"]);
    assert_eq!(held().await, None);

    run(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "new-branch",
            "../another checkout",
        ],
    );
    assert_eq!(
        list("new-branch", true).await[0].worktree_path,
        spelled("another checkout")
    );
    assert_eq!(
        list("new-branch", false).await[0].worktree_path,
        spelled("another checkout")
    );

    run(&repo, &["branch", "made-outside"]);
    let made = list("made-outside", true).await;
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].worktree_path, None);
}
