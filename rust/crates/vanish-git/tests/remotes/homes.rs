//! Two local bare repositories, one shared choice, and a checkout cloned from the mirror.
#![allow(clippy::unwrap_used, reason = "a failed fixture is a test failure")]

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio_util::sync::CancellationToken;
use vanish_git::homes;
use vanish_git::push::{PushState, PushStatus};
use vanish_git::refs::ListRefsInput;
use vanish_git::status::{LocalOptions, RemoteOptions, Status};
use vanish_git::{CommitDriver, DriverPaths, Git, GitDriver, GitOptions};

use crate::support::{self, commit_all, git, git_env, init, run, write};

struct Pair {
    _temp: tempfile::TempDir,
    root: PathBuf,
    work: PathBuf,
    driver: GitDriver,
    cancel: CancellationToken,
}

fn tip(repo: &Path) -> String {
    run(repo, &["rev-parse", "main"])
}

impl Pair {
    fn new() -> Self {
        let temp = tempfile::Builder::new()
            .prefix("Git homes ")
            .tempdir()
            .unwrap();
        let root = dunce::canonicalize(temp.path()).unwrap();
        let seed = root.join("seed");
        init(&seed, &[("a", "initial\n")]);
        run(&seed, &["branch", "trunk"]);
        for remote in ["mirror.git", "factory.git"] {
            run(&root, &["clone", "-q", "--bare", "seed", remote]);
        }
        run(&root, &["clone", "-q", "mirror.git", "work"]);
        let work = root.join("work");
        run(&work, &["remote", "set-url", "origin", "../mirror.git"]);
        run(&work, &["remote", "add", "factory", "../factory.git"]);
        run(&work, &["fetch", "-q", "factory"]);
        run(&work, &["remote", "set-head", "factory", "trunk"]);
        run(&work, &["config", "branch.main.pushRemote", "origin"]);
        run(&work, &["config", "remote.pushDefault", "origin"]);
        let driver = GitDriver::new(
            git(),
            DriverPaths {
                home_dir: root.clone(),
                worktrees_dir: root.join("worktrees"),
            },
        );
        Self {
            _temp: temp,
            root,
            work,
            driver,
            cancel: CancellationToken::new(),
        }
    }

    async fn select(&self, cwd: &Path) {
        homes::set(
            &self.driver,
            cwd,
            Some("factory"),
            Some("origin"),
            &self.cancel,
        )
        .await
        .unwrap();
    }

    fn edit(&self, message: &str) {
        write(&self.work, "a", message);
        commit_all(&self.work, message);
    }
}

#[tokio::test]
async fn linked_worktrees_share_the_choice_and_status_uses_the_primary_immediately() {
    let pair = Pair::new();
    let (repo, driver, cancel) = (&pair.work, &pair.driver, &pair.cancel);
    let linked = pair.root.join("linked");
    run(
        repo,
        &["worktree", "add", "-q", "--detach", "../linked", "main"],
    );
    let status = Status::new(git(), Box::new(|| Duration::ZERO));
    let input = ListRefsInput {
        cwd: repo.clone(),
        include_matching_remote_refs: true,
        ..Default::default()
    };
    let refs = || driver.list_refs(&input, cancel);
    let options = LocalOptions::default();
    let local = || status.local_details(repo, &options, cancel);
    assert!(
        refs()
            .await
            .unwrap()
            .refs
            .iter()
            .any(|r| r.name == "origin/main" && r.is_default)
    );
    assert!(local().await.unwrap().is_default_branch);
    let seed = pair.root.join("seed");
    write(&seed, "a", "only on the primary\n");
    commit_all(&seed, "ahead");
    run(&seed, &["push", "-q", "../factory.git", "main"]);
    run(repo, &["fetch", "-q", "factory"]);

    pair.select(&linked).await;
    let homes = homes::read(driver.git(), repo, cancel).await.unwrap();
    assert_eq!(homes.primary_name(), Some("factory"));
    assert_eq!(homes.mirror.as_deref(), Some("origin"));
    assert_eq!(
        driver
            .resolve_primary_remote_name(repo, cancel)
            .await
            .unwrap(),
        "factory"
    );
    assert_eq!(
        driver
            .resolve_configured_push_remote_name(repo, "main", cancel)
            .await
            .unwrap()
            .as_deref(),
        Some("factory")
    );
    assert_eq!(
        driver
            .resolve_worktree_base_remote(repo, "main", cancel)
            .await
            .unwrap()
            .unwrap()
            .remote_name,
        "factory"
    );
    assert_eq!(
        driver
            .resolve_remote_tracking_commit(repo, "main", "origin", cancel)
            .await
            .unwrap()
            .remote_ref_name,
        "factory/main"
    );
    let list = refs().await.unwrap().refs;
    assert!(
        list.iter()
            .any(|r| r.name == "factory/trunk" && r.is_default)
    );
    assert!(list.iter().any(
        |r| r.name == "main" && r.upstream_ref.as_deref() == Some("refs/remotes/factory/main")
    ));
    let here = local().await.unwrap();
    assert!(!here.is_default_branch);
    assert_eq!(here.upstream_ref.as_deref(), Some("factory/main"));
    assert_eq!((here.ahead_count, here.behind_count), (0, 1));
    let read = RemoteOptions {
        without_refresh: true,
        ..Default::default()
    };
    let remote = status.remote_details(repo, &read, cancel).await.unwrap();
    assert_eq!(remote.default_branch.as_deref(), Some("trunk"));
    assert_eq!(remote.upstream_ref.as_deref(), Some("factory/main"));
    assert_eq!(remote.behind_count, 1);
    let poll = status
        .read_poll(repo, Some("main"), false, cancel)
        .await
        .unwrap();
    assert_eq!(poll.details, remote);

    let pulled = driver.pull_current_branch(repo, cancel).await.unwrap();
    assert_eq!(pulled.upstream_ref.as_deref(), Some("factory/main"));
    assert_eq!(tip(repo), tip(&seed));
    assert_eq!(
        run(repo, &["config", "branch.main.remote"]).trim(),
        "origin"
    );

    homes::set(driver, repo, None, None, cancel).await.unwrap();
    assert_eq!(
        homes::explicit_primary(driver.git(), &linked, cancel)
            .await
            .unwrap(),
        None
    );
    assert!(local().await.unwrap().is_default_branch);
    assert_eq!(
        status
            .remote_details(repo, &read, cancel)
            .await
            .unwrap()
            .upstream_ref
            .as_deref(),
        Some("origin/main")
    );
    // A Git edit made outside the server must invalidate the warmed picker too.
    let _ = refs().await.unwrap();
    run(&linked, &["config", "vanish.primaryRemote", "factory"]);
    assert!(
        refs()
            .await
            .unwrap()
            .refs
            .iter()
            .any(|r| r.name == "factory/trunk" && r.is_default)
    );
}

#[tokio::test]
async fn polls_resolve_the_recorded_base_against_the_current_primary() {
    let pair = Pair::new();
    let (repo, cancel) = (&pair.work, &pair.cancel);
    run(repo, &["checkout", "-q", "-b", "feature"]);
    pair.edit("feature");
    let key = "branch.feature.vanish-merge-base-ref";
    run(repo, &["config", key, "refs/remotes/origin/main"]);
    let trace = pair.root.join("trace");
    std::fs::create_dir(&trace).unwrap();
    let mut env: Vec<_> = git_env().into_iter().map(|(k, v)| (k, Some(v))).collect();
    env.push((
        "GIT_TRACE2_EVENT".into(),
        Some(trace.clone().into_os_string()),
    ));
    let counting = Status::new(
        Git::new(GitOptions {
            ceiling_directory: None,
            env,
        }),
        Box::new(|| Duration::ZERO),
    );
    let calls = || std::fs::read_dir(&trace).unwrap().count();
    let poll = || async {
        let before = calls();
        let poll = counting
            .read_poll(repo, Some("feature"), false, cancel)
            .await
            .unwrap();
        let count = calls() - before;
        let full = Status::new(git(), Box::new(|| Duration::ZERO));
        let options = RemoteOptions {
            without_refresh: true,
            ..Default::default()
        };
        assert_eq!(
            poll.details,
            full.remote_details(repo, &options, cancel).await.unwrap()
        );
        (poll, count)
    };
    let (implicit, ordinary) = poll().await;
    assert_eq!(implicit.details.ahead_count, 1);
    run(repo, &["config", "vanish.primaryRemote", "origin"]);
    let (explicit, same) = poll().await;
    assert_eq!(implicit.details, explicit.details);
    // The branch once came from the mirror. Both comparisons now use factory.
    run(repo, &["update-ref", "refs/remotes/factory/main", "HEAD"]);
    pair.select(repo).await;
    let (switched, changed) = poll().await;
    assert_eq!(switched.details.ahead_count, 0);
    run(repo, &["branch", "factory/main"]);
    let (aliased, _) = poll().await;
    assert_ne!(switched.input_stamp, aliased.input_stamp);
    // Recent Git rejects overlapping names in remote add, but still reads old configs.
    run(repo, &["config", "remote.team.url", "../mirror.git"]);
    run(repo, &["config", "remote.team/origin.url", "../mirror.git"]);
    run(repo, &["config", key, "refs/remotes/team/origin/main"]);
    let (slashed, nested) = poll().await;
    assert_eq!(slashed.details.ahead_count, 0);
    run(repo, &["update-ref", "-d", "refs/remotes/factory/main"]);
    let (missing, _) = poll().await;
    assert_eq!(missing.details.ahead_count, 1);
    // The explicit choice needs one strict clone-local config read.
    for selected in [same, changed, nested] {
        assert!(
            selected <= ordinary + 1,
            "{selected} explicit vs {ordinary} implicit Git processes"
        );
    }
}

#[tokio::test]
async fn the_mirror_cannot_prove_a_push_is_current_or_receive_it() {
    let pair = Pair::new();
    let (work, cancel) = (&pair.work, &pair.cancel);
    pair.select(work).await;
    let mirror = pair.root.join("mirror.git");
    let primary = pair.root.join("factory.git");
    let initial = tip(&mirror);
    let driver = CommitDriver::new(git());
    pair.edit("first");
    let mut state = PushState {
        branch: Some("main".to_owned()),
        has_upstream: true,
        upstream_ref: Some("origin/main".to_owned()),
        ..Default::default()
    };
    let pushed = driver
        .push_current_branch(work, &state, None, Some("main"), cancel)
        .await
        .unwrap();
    assert_eq!(pushed.status, PushStatus::Pushed);
    assert_eq!(pushed.upstream_branch.as_deref(), Some("factory/main"));
    let first = tip(work);
    assert_eq!(tip(&primary), first);
    assert_eq!(tip(&mirror), initial);
    let unchanged = driver
        .push_current_branch(work, &state, None, None, cancel)
        .await
        .unwrap();
    assert_eq!(unchanged.status, PushStatus::SkippedUpToDate);
    assert_eq!(unchanged.upstream_branch.as_deref(), Some("factory/main"));
    assert_eq!(
        run(work, &["config", "branch.main.remote"]).trim(),
        "origin"
    );
    // Make a sibling commit. No retry may replace the first one.
    run(work, &["checkout", "-q", "-B", "main", "HEAD~1"]);
    pair.edit("diverged");
    state.ahead_count = 1;
    assert!(
        driver
            .push_current_branch(work, &state, None, None, cancel)
            .await
            .is_err()
    );
    assert_eq!(tip(&primary), first);
    assert_eq!(tip(&mirror), initial);

    run(work, &["checkout", "-q", "-b", "new-topic"]);
    let new = PushState {
        branch: Some("new-topic".to_owned()),
        ahead_count: 1,
        ..Default::default()
    };
    driver
        .push_current_branch(work, &new, None, None, cancel)
        .await
        .unwrap();
    assert_eq!(
        run(work, &["config", "branch.new-topic.remote"]).trim(),
        "factory"
    );
    assert!(!support::try_run(&mirror, &["rev-parse", "--verify", "new-topic"]).0);
}

#[tokio::test]
async fn indirect_or_missing_push_targets_stop_before_either_repository_changes() {
    let pair = Pair::new();
    let (work, cancel) = (&pair.work, &pair.cancel);
    assert!(
        homes::set(&pair.driver, work, Some("origin"), Some("origin"), cancel)
            .await
            .is_err()
    );
    assert!(
        homes::set(&pair.driver, work, None, Some("origin"), cancel)
            .await
            .is_err()
    );
    assert!(
        homes::set(&pair.driver, work, Some("missing"), None, cancel)
            .await
            .is_err()
    );
    pair.select(work).await;
    let initial = tip(work);
    pair.edit("do not send");
    let driver = CommitDriver::new(git());
    let state = PushState {
        branch: Some("main".to_owned()),
        ahead_count: 1,
        ..Default::default()
    };
    let push = || driver.push_current_branch(work, &state, None, None, cancel);
    run(work, &["config", "push.recurseSubmodules", "only"]);
    assert!(
        push()
            .await
            .unwrap_err()
            .detail()
            .contains("push only submodules")
    );
    run(work, &["config", "--unset-all", "push.recurseSubmodules"]);
    for (key, value) in [
        ("remote.factory.pushurl", "../mirror.git"),
        ("url.../mirror.git.pushInsteadOf", "../factory.git"),
        ("url.../mirror.git.insteadOf", "../factory.git"),
        ("remote.factory.mirror", "true"),
    ] {
        run(work, &["config", key, value]);
        let error = push().await.unwrap_err();
        assert!(error.detail().contains("single Git URL"), "{error:?}");
        run(work, &["config", "--unset-all", key]);
    }
    run(
        work,
        &[
            "config",
            "--add",
            "remote.factory.pushurl",
            "../factory.git",
        ],
    );
    run(
        work,
        &["config", "--add", "remote.factory.pushurl", "../mirror.git"],
    );
    assert!(push().await.is_err());
    run(work, &["config", "--unset-all", "remote.factory.pushurl"]);
    run(work, &["config", "--add", "vanish.primaryRemote", "origin"]);
    assert!(push().await.is_err());
    pair.select(work).await;
    run(
        work,
        &[
            "config",
            "vanish.primaryRemote",
            "https://user:private@example.invalid/team/project",
        ],
    );
    let broken = homes::read(pair.driver.git(), work, cancel).await.unwrap();
    assert!(broken.primary_name().is_none());
    assert!(!format!("{broken:?}").contains("private"));
    pair.select(work).await;
    run(work, &["config", "vanish.mirrorRemote", "deleted"]);
    assert!(push().await.is_err());
    run(work, &["config", "vanish.mirrorRemote", "origin"]);
    run(work, &["remote", "remove", "factory"]);
    assert!(push().await.is_err());
    assert_eq!(tip(&pair.root.join("factory.git")), initial);
    assert_eq!(tip(&pair.root.join("mirror.git")), initial);
    assert!(
        homes::read(pair.driver.git(), work, cancel)
            .await
            .unwrap()
            .primary_name()
            .is_none()
    );
}
