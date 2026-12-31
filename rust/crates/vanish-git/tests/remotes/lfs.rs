//! No network transport or account. The only LFS transfer uses two local bare repositories.

#![allow(clippy::unwrap_used, reason = "a failed step fails the test")]

use std::path::Path;

use tokio_util::sync::CancellationToken;
use vanish_git::lfs::{download, for_panel, status};
use vanish_git::push::PushState;
use vanish_git::{CommitDriver, Git, GitCommand, GitFailureReason, GitOptions};

use crate::support::{commit_all, git, git_env, init, remove, run, try_run, write, write_hook};

const OID: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn pointer(size: u64) -> String {
    format!("version https://git-lfs.github.com/spec/v1\noid sha256:{OID}\nsize {size}\n")
}

fn choose_primary(work: &Path) {
    run(work, &["config", "vanish.primaryRemote", "primary"]);
    run(work, &["config", "vanish.mirrorRemote", "origin"]);
}

#[tokio::test]
async fn plain_panel_reads_skip_the_extra_config_read_and_git_lfs() {
    let temp = tempfile::Builder::new()
        .prefix("Git panel ")
        .tempdir()
        .unwrap();
    let root = dunce::canonicalize(temp.path()).unwrap();
    let work = root.join("repo");
    init(&work, &[("nested/file", "text")]);
    run(&work, &["remote", "add", "origin", "../bare.git"]);
    // Multiple remotes alone must not trigger LFS publication lookups.
    run(&work, &["remote", "add", "upstream", "../base.git"]);
    let trace = root.join("trace");
    std::fs::create_dir(&trace).unwrap();
    let mut env: Vec<_> = git_env().into_iter().map(|(k, v)| (k, Some(v))).collect();
    env.push((
        "GIT_TRACE2_EVENT".into(),
        Some(trace.clone().into_os_string()),
    ));
    let git = Git::new(GitOptions {
        ceiling_directory: None,
        env,
    });
    let cancel = CancellationToken::new();
    let cwd = work.join("nested");
    let calls = || std::fs::read_dir(&trace).unwrap().count();
    let panel = for_panel(&git, &cwd, &cancel).await.unwrap();
    let panel_calls = calls();
    assert_eq!(panel.homes.primary_name(), Some("origin"));
    assert!(panel.large_files.unwrap().is_none());
    // The full inspection still reports installation status, even on a plain checkout.
    let full = status(&git, &cwd, &cancel).await.unwrap();
    assert_eq!(full.missing_files, 0);
    let full_calls = calls() - panel_calls;
    assert!(
        (1..=5).contains(&panel_calls),
        "{panel_calls} panel Git processes"
    );
    assert!(
        panel_calls + 2 <= full_calls,
        "{panel_calls} panel vs {full_calls} full Git processes"
    );
}

#[tokio::test]
async fn linked_panel_reads_clone_choices_and_worktree_lfs_overrides_separately() {
    let temp = tempfile::tempdir().unwrap();
    let work = temp.path().join("repo");
    init(&work, &[("nested/file", "text")]);
    run(&work, &["remote", "add", "origin", "../mirror.git"]);
    run(&work, &["remote", "add", "primary", "../primary.git"]);
    run(&work, &["config", "extensions.worktreeConfig", "true"]);
    run(
        &work,
        &["worktree", "add", "-q", "-b", "second", "../linked", "main"],
    );
    let linked = temp.path().join("linked/nested");
    run(
        &linked,
        &["config", "--worktree", "vanish.primaryRemote", "origin"],
    );
    run(
        &linked,
        &["config", "--worktree", "branch.second.remote", "origin"],
    );
    let url = "https://assets.invalid/objects";
    run(&linked, &["config", "--worktree", "lfs.url", url]);
    let (git, cancel) = (git(), CancellationToken::new());
    let panel = for_panel(&git, &linked, &cancel).await.unwrap();
    assert_eq!(panel.homes.primary, None);
    let endpoint = panel.large_files.unwrap().unwrap().download.unwrap();
    assert_eq!(endpoint.address, url);
    assert!(endpoint.confirmation.is_some());
    choose_primary(&work);
    let panel = for_panel(&git, &linked, &cancel).await.unwrap();
    assert_eq!(panel.homes.primary_name(), Some("primary"));
    assert_eq!(panel.git_push_remote.as_deref(), Some("origin"));
    let selected = panel.large_files.unwrap().unwrap().download.unwrap();
    assert_eq!(selected.address, url);
    assert!(selected.confirmation.is_some());
    assert_ne!(selected.confirmation, endpoint.confirmation);
}

#[tokio::test]
async fn counts_only_tracked_pointers_in_the_checkout_including_cached_files() {
    let temp = tempfile::tempdir().unwrap();
    let work = temp.path();
    init(
        work,
        &[
            ("assets/.gitattributes", "*.bin filter=lfs -text\n"),
            ("assets/model 1.bin", &pointer(3)),
            ("assets/second.bin", &pointer(3)),
            ("assets/local.bin", &pointer(7)),
            ("assets/deleted.bin", &pointer(5)),
            ("outside.bin", &pointer(11)),
        ],
    );
    write(work, "assets/local.bin", "local edit");
    write(work, "assets/untracked.bin", pointer(8));
    remove(work, "assets/deleted.bin");
    write(work, &format!(".git/lfs/objects/ba/78/{OID}"), "abc");
    let state = status(&git(), &work.join("assets"), &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!((state.missing_files, state.missing_bytes), (2, 6));
    let panel = for_panel(&git(), &work.join("assets"), &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(panel.large_files.unwrap(), Some(state));
}

#[tokio::test]
async fn a_mirror_clone_downloads_from_the_primary_and_checks_out_the_file() {
    let temp = tempfile::Builder::new()
        .prefix("lfs homes ")
        .tempdir()
        .unwrap();
    let root = dunce::canonicalize(temp.path()).unwrap();
    if !try_run(&root, &["lfs", "version"]).0 {
        assert!(std::env::var_os("CI").is_none(), "CI needs git-lfs");
        return;
    }
    let mirror = url::Url::from_directory_path(root.join("mirror.git")).unwrap();
    init(
        &root.join("source"),
        &[
            (".gitattributes", "*.bin filter=lfs -text\n"),
            (
                ".lfsconfig",
                &format!("[remote \"origin\"]\nlfsurl = {mirror}\n"),
            ),
            ("large file.bin", &pointer(3)),
        ],
    );
    run(&root, &["clone", "-q", "--bare", "source", "primary.git"]);
    run(&root, &["clone", "-q", "--bare", "source", "mirror.git"]);
    let primary = root.join("primary.git");
    write(&primary, &format!("lfs/objects/ba/78/{OID}"), "abc");
    let (git, cancel) = (git(), CancellationToken::new());
    let clone = GitCommand::new("test.clone", &root)
        .env("GIT_ALLOW_PROTOCOL", "file")
        // Even when the user's Git would smudge, Vanish must not fetch from the
        // mirror while the clone is still receiving its own .lfsconfig.
        .env("GIT_LFS_SKIP_SMUDGE", "0")
        .args([
            "clone",
            "-q",
            "-c",
            "filter.lfs.clean=git-lfs clean -- %f",
            "-c",
            "filter.lfs.smudge=git-lfs smudge -- %f",
            "-c",
            "filter.lfs.process=git-lfs filter-process",
            "-c",
            "filter.lfs.required=true",
            "mirror.git",
            "work",
        ]);
    git.run(clone, &cancel).await.unwrap();
    let work = root.join("work");
    let url = url::Url::from_directory_path(primary).unwrap();
    run(&work, &["remote", "add", "primary", url.as_str()]);
    choose_primary(&work);
    run(&work, &["config", "lfs.remote.autodetect", "true"]);
    run(&work, &["config", "lfs.remote.searchall", "true"]);
    assert_eq!(
        run(&work, &["config", "branch.main.remote"]).trim(),
        "origin"
    );
    let before = status(&git, &work, &cancel).await.unwrap();
    assert!(before.installed);
    assert_eq!((before.missing_files, before.missing_bytes), (1, 3));
    assert!(before.download.is_none());
    let trace = root.join("transfer-trace");
    std::fs::create_dir(&trace).unwrap();
    let mut env: Vec<_> = git_env().into_iter().map(|(k, v)| (k, Some(v))).collect();
    env.push(("GIT_TRACE2_PARENT_SID".into(), None));
    env.push((
        "GIT_TRACE2_EVENT".into(),
        Some(trace.clone().into_os_string()),
    ));
    let transfer = Git::new(GitOptions {
        ceiling_directory: None,
        env,
    });
    download(&transfer, &work, None, &cancel).await.unwrap();
    // Git LFS may itself run ls-files. Only inspect the commands Vanish started.
    let mut saw_pull = false;
    for entry in std::fs::read_dir(&trace).unwrap() {
        let log = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        let events = log
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok());
        for event in events {
            if event["event"] != "start" || event["sid"].as_str().unwrap().contains('/') {
                continue;
            }
            let args = event["argv"].as_array().unwrap();
            saw_pull |= args.windows(2).any(|p| p[0] == "lfs" && p[1] == "pull");
            assert!(
                !args.iter().any(|arg| arg == ":(top,attr:filter=lfs)"),
                "transfer must leave pointer counts to the open panel"
            );
        }
    }
    assert!(saw_pull, "no Git transfer trace");
    let panel = for_panel(&git, &work, &cancel).await.unwrap();
    let after = panel.large_files.unwrap().unwrap();
    assert_eq!((after.missing_files, after.missing_bytes), (0, 0));
    assert_eq!(std::fs::read(work.join("large file.bin")).unwrap(), b"abc");
    assert_eq!(
        run(&work, &["config", "branch.main.remote"]).trim(),
        "origin"
    );
}

#[tokio::test]
async fn switching_to_a_branch_with_a_new_lfs_config_keeps_the_pointer() {
    let temp = tempfile::tempdir().unwrap();
    let work = temp.path();
    init(work, &[("file", "first")]);
    run(work, &["checkout", "-q", "-b", "received"]);
    write(work, ".gitattributes", "*.bin filter=lfs -text\n");
    write(
        work,
        ".lfsconfig",
        "[lfs]\nurl = https://unexpected.invalid/lfs\n",
    );
    write(work, "model.bin", pointer(3));
    commit_all(work, "new address");
    run(work, &["checkout", "-q", "main"]);
    // This local stand-in would stop the checkout if an unapproved smudge were possible.
    run(
        work,
        &[
            "config",
            "filter.lfs.smudge",
            "test \"$GIT_LFS_SKIP_SMUDGE\" = 1 && cat",
        ],
    );
    run(work, &["config", "filter.lfs.clean", "cat"]);
    run(work, &["config", "filter.lfs.required", "true"]);
    let (git, cancel) = (git(), CancellationToken::new());
    let switch = GitCommand::new("test.checkout", work)
        .env("GIT_LFS_SKIP_SMUDGE", "0")
        .args(["-c", "core.fsmonitor=false", "checkout", "received"]);
    git.run(switch, &cancel).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(work.join("model.bin")).unwrap(),
        pointer(3)
    );
    let state = status(&git, work, &cancel).await.unwrap();
    assert_eq!(state.missing_files, 1);
    assert!(state.download.unwrap().confirmation.is_some());
}

#[tokio::test]
async fn remote_specific_urls_follow_the_home_choice_and_push_override() {
    let temp = tempfile::tempdir().unwrap();
    let work = temp.path();
    let (git, cancel) = (git(), CancellationToken::new());
    init(
        work,
        &[(
            ".lfsconfig",
            "[remote \"primary\"]\nlfsurl = https://storage.invalid/files\n",
        )],
    );
    run(work, &["remote", "add", "origin", "../mirror.git"]);
    run(work, &["remote", "add", "primary", "../primary.git"]);
    run(work, &["config", "branch.main.pushRemote", "primary"]);
    run(
        work,
        &[
            "config",
            "remote.primary.lfspushurl",
            "https://uploads.invalid/files",
        ],
    );
    let fallback = status(&git, work, &cancel).await.unwrap();
    assert!(fallback.download.is_none());
    let upload = fallback.upload.unwrap();
    assert_eq!(upload.address, "https://uploads.invalid/files");
    assert!(upload.confirmation.is_some());
    choose_primary(work);
    let selected = status(&git, work, &cancel).await.unwrap();
    assert_eq!(selected.upload, Some(upload));
    let target = selected.download.unwrap();
    assert_eq!(target.address, "https://storage.invalid/files");
    assert!(target.confirmation.is_some());
    let local = url::Url::from_directory_path(dunce::canonicalize(work).unwrap()).unwrap();
    run(work, &["config", "lfs.url", local.as_str()]);
    let file = status(&git, work, &cancel).await.unwrap().download.unwrap();
    assert_eq!(file.address, local.as_str());
    assert!(file.confirmation.is_none());
}

#[tokio::test]
async fn effective_lfs_addresses_are_redacted_and_confirmation_is_specific() {
    let temp = tempfile::tempdir().unwrap();
    let work = temp.path();
    let (git, cancel) = (git(), CancellationToken::new());
    let config = "[lfs]\nurl = https://user:secret@files.example.invalid/r?token=hidden\npushurl = https://mirror.example.invalid/r\n";
    init(work, &[(".lfsconfig", config)]);
    run(
        work,
        &[
            "remote",
            "add",
            "origin",
            "https://mirror.example.invalid/r.git",
        ],
    );
    run(
        work,
        &[
            "remote",
            "add",
            "primary",
            "https://git.example.invalid:3000/base/r.git",
        ],
    );
    choose_primary(work);
    let initial = status(&git, work, &cancel).await.unwrap();
    let target = initial.download.as_ref().unwrap();
    assert_eq!(target.address, "https://files.example.invalid/r");
    assert!(!format!("{initial:?}").contains("hidden"));
    let confirmation = target.confirmation.as_deref().unwrap();
    assert!(initial.upload.as_ref().unwrap().confirmation.is_none());
    assert_eq!(
        download(&git, work, None, &cancel)
            .await
            .unwrap_err()
            .reason,
        Some(GitFailureReason::LfsConfirmationRequired)
    );
    // The working file may be absent, with a different value in the index or only HEAD.
    write(work, ".lfsconfig", config.replace("hidden", "changed"));
    run(work, &["add", ".lfsconfig"]);
    remove(work, ".lfsconfig");
    let staged = for_panel(&git, work, &cancel)
        .await
        .unwrap()
        .large_files
        .unwrap()
        .unwrap();
    assert_ne!(staged.download, initial.download);
    let refused = download(&git, work, Some(confirmation), &cancel)
        .await
        .unwrap_err();
    assert_eq!(
        refused.reason,
        Some(GitFailureReason::LfsConfirmationRequired)
    );
    assert!(!format!("{refused:?}").contains("secret"));
    run(work, &["rm", "--cached", "-f", ".lfsconfig"]);
    let committed = for_panel(&git, work, &cancel)
        .await
        .unwrap()
        .large_files
        .unwrap();
    assert_eq!(committed.as_ref(), Some(&initial));
    assert_eq!(
        status(&git, work, &cancel).await.unwrap().download,
        initial.download
    );
    run(
        work,
        &[
            "config",
            "lfs.url",
            "https://git.example.invalid:3000/base/lfs",
        ],
    );
    let local = status(&git, work, &cancel).await.unwrap().download.unwrap();
    assert_eq!(local.address, "https://git.example.invalid:3000/base/lfs");
    assert!(local.confirmation.is_none());
    run(
        work,
        &[
            "config",
            "url.https://elsewhere.invalid/lfs.insteadOf",
            "https://git.example.invalid:3000/base/lfs",
        ],
    );
    let alias = status(&git, work, &cancel).await.unwrap().download.unwrap();
    assert_eq!(alias.address, "https://elsewhere.invalid/lfs");
    assert!(alias.confirmation.is_some());
}

#[tokio::test]
async fn push_asks_before_the_hook_and_names_the_missing_large_file_after_approval() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let work = root.join("work");
    init(&work, &[("file", "first")]);
    run(root, &["init", "-q", "--bare", "remote.git"]);
    run(&work, &["remote", "add", "origin", "../remote.git"]);
    run(&work, &["push", "-q", "-u", "origin", "main"]);
    write(
        &work,
        ".lfsconfig",
        "[lfs]\npushurl = https://uploads.example.invalid/files\n",
    );
    commit_all(&work, "second");
    write_hook(
        &work,
        ".git/hooks/pre-push",
        format!(
            "#!/bin/sh\necho ran > hook-ran\necho 'Git LFS upload failed:'\necho '  (missing) data/large file.bin ({OID})'\nexit 1\n"
        ),
    );
    let (git, cancel) = (git(), CancellationToken::new());
    let driver = CommitDriver::new(git.clone());
    let state = PushState {
        branch: Some("main".to_owned()),
        has_upstream: true,
        upstream_ref: Some("origin/main".to_owned()),
        ahead_count: 1,
        ..PushState::default()
    };
    let refused = driver
        .push_current_branch(&work, &state, None, None, &cancel)
        .await
        .unwrap_err();
    assert_eq!(
        refused.command_error().unwrap().reason,
        Some(GitFailureReason::LfsConfirmationRequired)
    );
    assert!(!work.join("hook-ran").exists());
    let approved = status(&git, &work, &cancel)
        .await
        .unwrap()
        .upload
        .unwrap()
        .confirmation
        .unwrap();
    let refused = driver
        .push_current_branch_with_lfs(&work, &state, None, None, Some(&approved), &cancel)
        .await
        .unwrap_err();
    let error = refused.command_error().unwrap();
    assert!(work.join("hook-ran").exists());
    assert_eq!(error.reason, Some(GitFailureReason::PushLfsFailed));
    assert!(error.detail.contains("data/large file.bin"));
}
