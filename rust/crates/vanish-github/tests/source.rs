//! The checkout's side against real git. GitHub is a folder of bare repositories that a fake ssh
//! serves as `git@github.com`, and the fake `gh` answers for its API.

mod common;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{Fake, Test, pull};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use vanish_git::status::{ChangeRequestLookup, ChangeRequestState};
use vanish_git::worktree::CreateWorktreeOptions;
use vanish_git::{DriverPaths, Git, GitDriver, GitOptions};
use vanish_github::Error;
use vanish_github::checkout::CheckoutMode;
use vanish_github::clone::{CloneInput, ClonePhase, CloneSnapshot, CloneTracker, OnCloned};
use vanish_github::source::SourceControl;

const SSH: &str = r#"#!/bin/sh
for last; do :; done
service=${last%% *}
repository=$(printf %s "${last#* }" | tr -d "'")
case "$repository" in slow/*) sleep 15; exit 1 ;; esac
exec git "${service#git-}" "$(dirname "$0")/$repository"
"#;

struct World {
    fake: Fake,
    source: SourceControl,
    work: PathBuf,
    env: Vec<(OsString, Option<OsString>)>,
    /// The commit of the `feature` branch of `o/r`, also `refs/pull/1/head`.
    feature: String,
}

fn git(env: &[(OsString, Option<OsString>)], cwd: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    command.current_dir(cwd).args(args);
    for (name, value) in env {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    let out = command.output().map_err(|error| error.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    } else {
        Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}

/// `o/r` with `main` and `feature`, the fork `me/r` with its own `main`, and a clone of `o/r`.
fn world() -> Result<World, Box<dyn std::error::Error>> {
    let fake = Fake::new()?;
    let root = fake.dir.path().to_path_buf();
    let forward = |path: PathBuf| path.to_string_lossy().replace('\\', "/");
    let remotes = root.join("github");
    std::fs::create_dir_all(&remotes)?;
    std::fs::write(remotes.join("ssh.sh"), SSH)?;
    std::fs::write(
        root.join("gitconfig"),
        "[user]\nname = T\nemail = t@example.com\n",
    )?;
    let env: Vec<(OsString, Option<OsString>)> = [
        ("GIT_CONFIG_GLOBAL", forward(root.join("gitconfig"))),
        ("GIT_CONFIG_NOSYSTEM", "1".to_owned()),
        (
            "GIT_SSH_COMMAND",
            format!("sh \"{}\"", forward(remotes.join("ssh.sh"))),
        ),
        ("GIT_SSH_VARIANT", "simple".to_owned()),
    ]
    .map(|(name, value)| (name.into(), Some(value.into())))
    .into();
    let run = |cwd: &Path, args: &[&str]| git(&env, cwd, args);

    for repository in ["o/r.git", "me/r.git"] {
        let path = remotes.join(repository);
        std::fs::create_dir_all(&path)?;
        run(
            &path,
            &["init", "--quiet", "--bare", "--initial-branch=main"],
        )?;
    }
    let seed = root.join("seed");
    std::fs::create_dir_all(&seed)?;
    run(&seed, &["init", "--quiet", "--initial-branch=main"])?;
    let origin = forward(remotes.join("o/r.git"));
    let fork = forward(remotes.join("me/r.git"));
    run(
        &seed,
        &["commit", "--quiet", "--allow-empty", "-m", "start"],
    )?;
    run(&seed, &["push", "--quiet", &origin, "main"])?;
    run(&seed, &["switch", "--quiet", "-c", "feature"])?;
    run(
        &seed,
        &["commit", "--quiet", "--allow-empty", "-m", "feature"],
    )?;
    run(
        &seed,
        &[
            "push",
            "--quiet",
            &origin,
            "feature",
            "feature:refs/pull/1/head",
        ],
    )?;
    let feature = run(&seed, &["rev-parse", "HEAD"])?;
    run(&seed, &["push", "--quiet", &fork, "feature:main"])?;
    run(
        &seed,
        &["push", "--quiet", &origin, "feature:refs/pull/2/head"],
    )?;

    let work = root.join("work");
    run(
        &root,
        &["clone", "--quiet", "git@github.com:o/r.git", "work"],
    )?;

    let git = Git::new(GitOptions {
        env: env.clone(),
        ..GitOptions::default()
    });
    let paths = DriverPaths {
        worktrees_dir: root.join("worktrees"),
        home_dir: root.clone(),
    };
    let driver = GitDriver::new(git.clone(), paths);
    let source = SourceControl::new(fake.github.clone(), git, driver);
    Ok(World {
        fake,
        source,
        work,
        env,
        feature,
    })
}

impl World {
    fn git(&self, cwd: &Path, args: &[&str]) -> Result<String, String> {
        git(&self.env, cwd, args)
    }

    async fn checkout(
        &self,
        reference: &str,
        mode: CheckoutMode,
    ) -> Result<vanish_github::checkout::PreparedThread, Error> {
        let options = CreateWorktreeOptions::default();
        let cancel = CancellationToken::new();
        self.source
            .prepare_pull_request_thread(&self.work, reference, mode, &options, &cancel)
            .await
    }
}

fn lookup(branch: &str) -> ChangeRequestLookup<'_> {
    ChangeRequestLookup {
        branch,
        upstream_ref: Some("origin/feature"),
        default_branch: Some("main"),
        is_default_branch: false,
        refresh_missing: false,
    }
}

#[tokio::test]
async fn turn_instructions_share_git_reads_and_follow_the_current_ssh_mapping() -> Test {
    let fake = Fake::new()?;
    let root = fake.dir.path();
    let work = root.join("turn checkout");
    std::fs::create_dir(&work)?;
    let global = root.join("gitconfig");
    std::fs::write(&global, "")?;
    let env = vec![
        (
            "GIT_CONFIG_GLOBAL".into(),
            Some(global.as_os_str().to_owned()),
        ),
        ("GIT_CONFIG_NOSYSTEM".into(), Some("1".into())),
    ];
    let run = |args: &[&str]| git(&env, &work, args);
    run(&["init", "--quiet", "--initial-branch=main"])?;
    let trace = root.join("git.log");
    let mut traced = env.clone();
    traced.push(("GIT_TRACE".into(), Some(trace.as_os_str().to_owned())));
    let git = Git::new(GitOptions {
        env: traced,
        ..Default::default()
    });
    let source = SourceControl::new(
        vanish_github::Providers::new(fake.github.clone(), fake.gitea()),
        git.clone(),
        GitDriver::new(
            git,
            DriverPaths {
                home_dir: root.to_owned(),
                worktrees_dir: root.join("worktrees"),
            },
        ),
    );
    let calls = || {
        let log = std::fs::read_to_string(&trace).unwrap_or_default();
        ["git config --local", "git remote -v", "gh-resolved"]
            .map(|query| log.lines().filter(|line| line.contains(query)).count())
    };
    for _ in 0..20 {
        assert!(source.turn_repository(&work).await.is_none());
    }
    assert_eq!(calls(), [1, 1, 0]);
    run(&["remote", "add", "origin", "https://github.com/x/mirror.git"])?;
    run(&["remote", "add", "primary", "git@ssh.example:o/r.git"])?;
    run(&["config", "--local", "vanish.primaryRemote", "primary"])?;
    let nested = work.join("subfolder");
    std::fs::create_dir(&nested)?;
    let mut starts = tokio::task::JoinSet::new();
    for index in 0..20 {
        let source = source.clone();
        let work = if index % 2 == 0 {
            work.clone()
        } else {
            nested.clone()
        };
        starts.spawn(async move { source.turn_repository(&work).await });
    }
    for found in starts.join_all().await {
        let found = found.ok_or("no primary")?;
        assert_eq!(found.host, "https://git.example:3080/Code");
        assert_eq!(found.name_with_owner(), "o/r");
    }
    assert_eq!(calls(), [2, 2, 0]);
    assert_eq!(fake.count("gt auth status "), 1);
    assert_eq!(fake.count("gt config get ssh_host "), 2);
    std::fs::write(root.join("swap-ssh"), "")?;
    source.gitea_discovery().await;
    assert_eq!(
        source
            .turn_repository(&work)
            .await
            .ok_or("no rerouted primary")?
            .host,
        "https://git.example:3080/code"
    );
    std::fs::write(root.join("ssh-unavailable"), "")?;
    source.gitea_discovery().await;
    assert!(source.turn_repository(&work).await.is_none());
    std::fs::remove_file(root.join("ssh-unavailable"))?;
    assert_eq!(
        source
            .turn_repository(&work)
            .await
            .ok_or("cached failed gt call")?
            .host,
        "https://git.example:3080/code"
    );
    std::fs::write(root.join("logout"), "")?;
    source.gitea_discovery().await;
    assert!(source.turn_repository(&work).await.is_none());
    std::fs::remove_file(root.join("logout"))?;
    source.gitea_discovery().await;
    assert_eq!(
        source
            .turn_repository(&work)
            .await
            .ok_or("no resumed primary")?
            .host,
        "https://git.example:3080/code"
    );
    run(&["config", "--local", "vanish.primaryRemote", "origin"])?;
    std::fs::write(&global, "[broken")?;
    assert!(source.turn_repository(&work).await.is_none());
    std::fs::write(&global, "")?;
    assert_eq!(
        source
            .turn_repository(&work)
            .await
            .ok_or("cached a failed read")?
            .name_with_owner(),
        "x/mirror"
    );
    Ok(())
}

#[tokio::test]
async fn discovery_keeps_checkout_identity_and_tracking_together() -> Test {
    use vanish_github::branches::BranchOf;
    let world = world()?;
    let found = pull(1, "feature", &world.feature);
    world.fake.routes(
        json!([{ "when": ["pullRequests(headRefName"], "body": { "data": {
        "b0": { "pullRequests": { "nodes": [found] } },
    } } }]),
    )?;
    world.git(&world.work, &["switch", "--quiet", "feature"])?;
    let trace = world.fake.dir.path().join("trace.jsonl");
    let mut env = world.env.clone();
    env.push((
        "GIT_TRACE2_EVENT".into(),
        Some(trace.clone().into_os_string()),
    ));
    let git = Git::new(GitOptions {
        env,
        ..GitOptions::default()
    });
    let source = SourceControl::new(
        world.fake.github.clone(),
        git.clone(),
        GitDriver::new(
            git,
            DriverPaths {
                worktrees_dir: world.fake.dir.path().join("worktrees"),
                home_dir: world.fake.dir.path().to_owned(),
            },
        ),
    );
    let read = async || -> Result<_, Box<dyn std::error::Error>> {
        std::fs::write(&trace, "")?;
        let checkout = source
            .branch_checkout(&world.work)
            .await?
            .ok_or("no checkout")?;
        assert_eq!(checkout.repository.name_with_owner(), "o/r");
        let of = BranchOf {
            checkout: &checkout,
            branch: "feature",
        };
        let rows = source.branch_pull_requests(&[of], false).await;
        let calls: Vec<_> = std::fs::read_to_string(&trace)?
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|row| row["event"] == "start")
            .map(|row| row["argv"].clone())
            .collect();
        assert!(!calls.is_empty() && calls.len() <= 4, "{calls:?}");
        Ok(rows.into_iter().next().ok_or("no answer")??)
    };
    for _ in 0..2 {
        assert_eq!(read().await?.ok_or("no pull")?.number, 1);
    }
    assert_eq!(world.fake.count("graphql"), 1);

    // A changed upstream, then a changed URL with that same upstream.
    world.git(
        &world.work,
        &["remote", "add", "fork", "git@github.com:me/r.git"],
    )?;
    assert_eq!(read().await?.ok_or("no pull")?.number, 1);
    let before = world.fake.count("graphql");
    let mut node = forked(&world.feature);
    node["headRefName"] = json!("feature");
    world.fake.routes(
        json!([{ "when": ["pullRequests(headRefName"], "body": {"data": {
        "b0": { "pullRequests": { "nodes": [node] } },
    }} }]),
    )?;
    world.git(&world.work, &["config", "branch.feature.remote", "fork"])?;
    let pull = read().await?.ok_or("no fork")?;
    assert_eq!(pull.head_repository.as_deref(), Some("me/r"));
    world.git(
        &world.work,
        &["remote", "set-url", "fork", "git@github.com:them/r.git"],
    )?;
    assert!(read().await?.is_none());
    assert_eq!(world.fake.count("graphql"), before + 2);
    Ok(())
}

#[tokio::test]
async fn a_mirror_merge_cannot_vouch_for_an_ambiguous_ssh_primary() -> Test {
    let world = world()?;
    let run = |args: &[&str]| world.git(&world.work, args);
    run(&["remote", "set-url", "origin", "git@github-work:o/r.git"])?;
    run(&["remote", "add", "mirror", "https://github.com/o/r.git"])?;
    run(&["config", "vanish.primaryRemote", "origin"])?;
    run(&["config", "vanish.mirrorRemote", "mirror"])?;
    let mut mirror = pull(1, "feature", &world.feature);
    mirror["state"] = json!("MERGED");
    world.fake.routes(
        json!([{ "when": ["pullRequests(headRefName"], "body": { "data": {
        "repository": { "pullRequests": { "nodes": [mirror] } },
    } } }]),
    )?;
    let alias = "ssh://github-work/o/r.git";
    let canonical = "https://github.com/o/r.git";
    let check = async |source: &SourceControl, address: &str| {
        source
            .verified_branch_pull_request(&world.work, "feature", address)
            .await
    };
    assert!(check(&world.source, alias).await.is_none());
    assert!(check(&world.source, canonical).await.is_none());
    assert!(world.fake.calls().is_empty());

    let git = Git::new(GitOptions {
        env: world.env.clone(),
        ..GitOptions::default()
    });
    let source = SourceControl::new(
        vanish_github::Providers::new(world.fake.github.clone(), world.fake.gitea()),
        git.clone(),
        GitDriver::new(
            git,
            DriverPaths {
                home_dir: world.fake.dir.path().to_owned(),
                worktrees_dir: world.fake.dir.path().join("checkout trees"),
            },
        ),
    );
    let file = |name| world.fake.dir.path().join(name);
    std::fs::write(file("feature"), &world.feature)?;
    std::fs::write(file("github-alias"), "")?;
    let (repo, open) = check(&source, alias).await.ok_or("no Gitea pull")?;
    assert_eq!(repo.host, "https://git.example:3080/Code");
    assert_eq!(open.state, vanish_github::model::State::Open);
    assert_eq!(open.head_sha.as_deref(), Some(world.feature.as_str()));
    std::fs::write(file("state"), "merged")?;
    let (_, merged) = check(&source, alias).await.ok_or("no merge")?;
    assert_eq!(merged.state, vanish_github::model::State::Merged);
    std::fs::write(file("change-ssh"), "")?;
    assert!(check(&source, alias).await.is_none());
    std::fs::write(file("duplicate-ssh"), "")?;
    assert!(check(&source, alias).await.is_none());
    assert_eq!(world.fake.count("graphql"), 0);

    for signal in ["change-ssh", "duplicate-ssh"] {
        std::fs::remove_file(file(signal))?;
    }
    let gate = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
    std::fs::write(file("hold-list"), gate.local_addr()?.port().to_string())?;
    let switch = async {
        let (mut pending, _) = gate.accept().await?;
        run(&["config", "--unset", "vanish.mirrorRemote"])?;
        run(&["config", "vanish.primaryRemote", "mirror"])?;
        tokio::io::AsyncWriteExt::write_all(&mut pending, &[1]).await?;
        Test::Ok(())
    };
    let (answer, changed) = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::join!(check(&source, alias), switch)
    })
    .await?;
    changed?;
    assert!(answer.is_none(), "the primary changed during the read");
    assert!(check(&source, alias).await.is_none());
    let (repo, merged) = check(&source, canonical).await.ok_or("no GitHub merge")?;
    assert_eq!(repo.host, "github.com");
    assert_eq!(merged.state, vanish_github::model::State::Merged);
    assert_eq!(world.fake.count("graphql"), 1);
    Ok(())
}

#[tokio::test]
async fn confirming_a_move_rechecks_the_ssh_alias_even_if_the_accounts_are_the_same() -> Test {
    let fake = Fake::new()?;
    let gt = fake.gitea();
    let remote = "git@ssh.example:o/r.git";
    let first = "https://git.example:3080/Code/o/r";
    let second = "https://git.example:3080/code/o/r";
    assert_eq!(gt.ssh_page(remote, false).await.as_deref(), Some(first));
    std::fs::write(fake.dir.path().join("swap-ssh"), "")?;
    assert_eq!(gt.ssh_page(remote, true).await.as_deref(), Some(second));
    assert_eq!(gt.ssh_page(remote, false).await.as_deref(), Some(second));
    std::fs::write(fake.dir.path().join("logout"), "")?;
    assert!(gt.ssh_page(remote, true).await.is_none());
    assert!(gt.known_hosts().borrow().web_url(remote).is_none());
    Ok(())
}

#[tokio::test]
async fn gitea_origin_beats_a_github_mirror_and_a_primary_change_invalidates_the_branch() -> Test {
    let world = world()?;
    let gt = world.fake.gitea();
    let mut hosts = gt.known_hosts();
    assert!(hosts.borrow().web_url("git@ssh.example:o/r.git").is_none());
    assert!(gt.ssh_page("git@github.com:o/r.git", false).await.is_none());
    assert!(
        gt.ssh_page("https://git.example:3080/Code/o/r.git", false)
            .await
            .is_none()
    );
    assert_eq!(world.fake.count("gt "), 0);
    assert_eq!(
        gt.ssh_page("git@ssh.example:o/r.git", false)
            .await
            .as_deref(),
        Some("https://git.example:3080/Code/o/r")
    );
    assert!(
        gt.ssh_page("git@unrelated.example:o/r.git", false)
            .await
            .is_none()
    );
    std::fs::write(world.fake.dir.path().join("feature"), &world.feature)?;
    let git = Git::new(GitOptions {
        env: world.env.clone(),
        ..GitOptions::default()
    });
    let source = SourceControl::new(
        vanish_github::Providers::new(world.fake.github.clone(), gt),
        git.clone(),
        GitDriver::new(
            git.clone(),
            DriverPaths {
                home_dir: world.fake.dir.path().to_owned(),
                worktrees_dir: world.fake.dir.path().join("gitea worktrees"),
            },
        ),
    );
    let run = |args: &[&str]| world.git(&world.work, args);
    run(&["remote", "set-url", "origin", "git@ssh.example:o/r.git"])?;
    run(&["remote", "add", "mirror", "https://github.com/o/r.git"])?;
    let host = "https://git.example:3080/Code";
    assert_eq!(
        source
            .provider(&world.work)
            .await
            .ok_or("no provider")?
            .base_url,
        host
    );
    assert!(hosts.has_changed()?);
    {
        let known = hosts.borrow_and_update();
        let expected = format!("{host}/o/r");
        assert_eq!(
            known.web_url("git@ssh.example:o/r.git").as_ref(),
            Some(&expected)
        );
        assert_eq!(known.web_url(&expected).as_ref(), Some(&expected));
        assert!(
            known
                .web_url("https://git.example:3080/other/o/r")
                .is_none()
        );
        assert!(known.web_url("git@unrelated.example:o/r.git").is_none());
    }
    let account = source.lookup_repository(&format!("{host}/o/r")).await?;
    assert!(!hosts.has_changed()?);
    assert_eq!(account.provider, "gitea");
    assert_eq!(account.ssh_url, "git@ssh.example:o/r.git");
    assert!(
        source
            .without_gitea()
            .branch_pull_request(&world.work, &lookup("feature"))
            .await
            .is_none()
    );
    let pull = source
        .branch_pull_request(&world.work, &lookup("feature"))
        .await
        .ok_or("no pull")?;
    assert_eq!(pull.url, format!("{host}/o/r/pulls/1"));
    // The branch and remote names have not changed. The previous PR still
    // must not follow the checkout to an unrelated server.
    run(&[
        "remote",
        "set-url",
        "origin",
        "git@elsewhere.example:o/r.git",
    ])?;
    assert!(
        source
            .branch_pull_request(&world.work, &lookup("feature"))
            .await
            .is_none()
    );
    run(&["remote", "set-url", "origin", "git@ssh.example:o/r.git"])?;
    assert_eq!(world.fake.count("graphql"), 0);
    run(&["config", "vanish.primaryRemote", "origin"])?;
    run(&["config", "vanish.mirrorRemote", "mirror"])?;
    let homes = vanish_git::homes::read(&git, &world.work, &CancellationToken::new()).await?;
    let reported = source.mirror_error(&homes).await.ok_or("no mirror error")?;
    assert!(reported.contains("sign-in"));
    assert!(!reported.contains("hidden-test-secret"));
    std::fs::write(world.fake.dir.path().join("no-admin"), "")?;
    assert!(source.mirror_error(&homes).await.is_none());
    assert_eq!(world.fake.count("push_mirrors"), 1);
    let options = CreateWorktreeOptions::default();
    let prepared = source
        .prepare_pull_request_thread(
            &world.work,
            &pull.url,
            CheckoutMode::Worktree,
            &options,
            &CancellationToken::new(),
        )
        .await?;
    assert_eq!(
        prepared.pull_request.head_sha.as_ref(),
        Some(&world.feature)
    );
    assert_eq!(prepared.branch, "feature");
    assert!(
        source
            .verified_branch_pull_request(&world.work, "feature", "ssh://ssh.example/o/r.git")
            .await
            .is_some()
    );
    std::fs::write(world.fake.dir.path().join("offline"), "")?;
    assert!(
        source
            .verified_branch_pull_request(&world.work, "feature", "ssh://ssh.example/o/r.git")
            .await
            .is_none()
    );
    let failure = source.pull_request_named(&world.work, "#1").await;
    assert!(failure.is_err());
    assert!(!format!("{failure:?}").contains("hidden-test-secret"));
    run(&["config", "--unset", "vanish.mirrorRemote"])?;
    run(&["config", "vanish.primaryRemote", "mirror"])?;
    assert_eq!(
        source
            .repository(&world.work, None)
            .await
            .ok_or("no primary")?
            .host,
        "github.com"
    );
    run(&["config", "vanish.primaryRemote", "gone"])?;
    assert!(source.repository(&world.work, None).await.is_none());
    assert!(
        source
            .branch_pull_request(&world.work, &lookup("feature"))
            .await
            .is_none()
    );
    Ok(())
}

#[tokio::test]
async fn the_pull_request_of_a_branch_is_asked_for_once() -> Test {
    let world = world()?;
    let found = pull(1, "feature", &world.feature);
    world.fake.routes(
        json!([{ "when": ["pullRequests(headRefName"], "body": { "data": {
        "repository": { "pullRequests": { "nodes": [found] } },
    } } }]),
    )?;
    world.git(&world.work, &["switch", "--quiet", "feature"])?;

    let provider = world
        .source
        .provider(&world.work)
        .await
        .ok_or("no provider")?;
    assert_eq!(provider.base_url, "https://github.com");
    for _ in 0..2 {
        let found = world
            .source
            .change_request(&world.work, lookup("feature"))
            .await;
        let request = found.change_request.ok_or("no pull request")?;
        assert_eq!(
            (request.number, request.state),
            (1, ChangeRequestState::Open)
        );
        assert_eq!(found.head_sha.as_deref(), Some(world.feature.as_str()));
    }
    assert_eq!(world.fake.calls().len(), 1);
    world.source.forget_branches(&world.work);
    world
        .source
        .change_request(&world.work, lookup("feature"))
        .await;
    assert_eq!(world.fake.calls().len(), 2);
    Ok(())
}

#[tokio::test]
async fn a_pull_request_gets_a_worktree_once() -> Test {
    let world = world()?;
    world
        .fake
        .world(json!({ "o/r": { "1": pull(1, "feature", &world.feature) } }))?;

    let first = world.checkout("#1", CheckoutMode::Worktree).await?;
    let path = first.worktree_path.clone().ok_or("no worktree")?;
    assert_eq!(first.branch, "feature");
    assert!(first.is_on_pull_request_head && first.run_setup_script);
    assert_eq!(world.git(&path, &["rev-parse", "HEAD"])?, world.feature);
    assert_eq!(
        world.git(&path, &["rev-parse", "--abbrev-ref", "@{upstream}"])?,
        "origin/feature"
    );
    assert!(
        world
            .source
            .checked_out_pull_request(&world.work, "feature", "https://github.com/o/r/pull/1")
            .await
    );

    let again = world.checkout("1", CheckoutMode::Worktree).await?;
    assert_eq!(
        again.worktree_path.and_then(|p| p.canonicalize().ok()),
        path.canonicalize().ok()
    );
    assert!(again.is_on_pull_request_head && !again.run_setup_script);
    Ok(())
}

fn forked(head: &str) -> Value {
    let mut node = pull(2, "main", head);
    node["isCrossRepository"] = json!(true);
    node["headRepository"] = json!({ "nameWithOwner": "me/r" });
    node["headRepositoryOwner"] = json!({ "login": "me" });
    node
}

#[tokio::test]
async fn a_fork_gets_its_own_remote_and_branch() -> Test {
    let world = world()?;
    world
        .fake
        .world(json!({ "o/r": { "2": forked(&world.feature) } }))?;
    world
        .fake
        .routes(json!([{ "when": ["repos/me/r"], "body": {
        "html_url": "https://github.com/me/r", "ssh_url": "git@github.com:me/r.git",
    } }]))?;

    let prepared = world
        .checkout("https://github.com/o/r/pull/2", CheckoutMode::Worktree)
        .await?;
    let path = prepared.worktree_path.ok_or("no worktree")?;
    assert_eq!(prepared.branch, "vanish/pr-2/main");
    assert!(prepared.is_on_pull_request_head);
    assert_eq!(world.git(&path, &["rev-parse", "HEAD"])?, world.feature);
    assert_eq!(
        world.git(&path, &["rev-parse", "--abbrev-ref", "@{upstream}"])?,
        "me/main"
    );
    Ok(())
}

#[tokio::test]
async fn checking_out_in_place_refuses_to_lose_edits() -> Test {
    let world = world()?;
    world
        .fake
        .world(json!({ "o/r": { "1": pull(1, "feature", &world.feature) } }))?;
    std::fs::write(world.work.join("file"), "one")?;
    world.git(&world.work, &["add", "file"])?;
    let refused = world.checkout("#1", CheckoutMode::Local).await;
    let Err(error) = refused else {
        panic!("{refused:?}");
    };
    assert!(error.to_string().contains("uncommitted changes"), "{error}");

    world.git(&world.work, &["rm", "--quiet", "--force", "file"])?;
    let prepared = world.checkout("#1", CheckoutMode::Local).await?;
    assert_eq!(prepared.branch, "feature");
    assert!(prepared.worktree_path.is_none() && prepared.is_on_pull_request_head);
    assert_eq!(
        world.git(&world.work, &["branch", "--show-current"])?,
        "feature"
    );

    // The same branch cannot also go into a worktree.
    let refused = world.checkout("#1", CheckoutMode::Worktree).await;
    let Err(error) = refused else {
        panic!("{refused:?}");
    };
    assert!(
        error
            .to_string()
            .contains("already checked out in the main repo"),
        "{error}"
    );
    Ok(())
}

async fn ended(tracker: &CloneTracker, project: &str) -> Result<CloneSnapshot, String> {
    let mut changes = tracker.subscribe();
    let wait = changes.wait_for(|all| {
        all.iter()
            .any(|s| s.project_id == project && s.phase != ClonePhase::Running)
    });
    tokio::time::timeout(Duration::from_secs(60), wait)
        .await
        .map_err(|_| "the clone did not end")?
        .map_err(|_| "the tracker is gone")?;
    tracker
        .get(project)
        .ok_or_else(|| "the clone is gone".to_owned())
}

fn counting(done: &Arc<AtomicUsize>) -> OnCloned {
    let done = done.clone();
    Arc::new(move |_| {
        let done = done.clone();
        Box::pin(async move {
            done.fetch_add(1, Ordering::SeqCst);
        })
    })
}

#[tokio::test]
async fn only_signed_in_gitea_clones_look_up_the_entered_remote() -> Test {
    let fake = Fake::new()?;
    let root = fake.dir.path();
    let git = Git::new(GitOptions::default());
    let source = SourceControl::new(
        vanish_github::Providers::new(fake.github.clone(), fake.gitea()),
        git.clone(),
        GitDriver::new(
            git,
            DriverPaths {
                home_dir: root.to_owned(),
                worktrees_dir: root.join("worktrees"),
            },
        ),
    );
    let input = |address: &str| CloneInput {
        remote_url: Some(address.to_owned()),
        destination_path: root.join("my clone").to_string_lossy().into_owned(),
        ..CloneInput::default()
    };
    for raw in [
        "/local/owner/repo",
        "https://github.com/o/r.git",
        "git@github.com:o/r.git",
        "https://user:secret@git.example:3080/Code/o/r.git",
        "https://git.example:3080/Code/o/r?token=secret",
        "https://git.example:3080/other/../Code/o/r",
        "ssh://git:secret@ssh.example/o/r.git",
        "ssh://git@ssh.example/x/../o/r.git",
    ] {
        assert!(
            source
                .prepare_clone(&input(raw))
                .await?
                .repository
                .is_none()
        );
    }
    assert!(fake.calls().is_empty());
    for raw in [
        "https://unknown.example/o/r",
        "https://git.example:3080/CODE/o/r",
        "http://git.example:3080/Code/o/r",
        "https://git.example:3081/Code/o/r",
        "https://revoked.example/o/r",
        "git@unknown.example:o/r.git",
    ] {
        let prepared = source.prepare_clone(&input(raw)).await?;
        assert!(prepared.repository.is_none());
        assert_eq!(prepared.remote_url, raw);
    }
    assert_eq!(fake.count("gt repo view "), 0);
    for (raw, base) in [
        ("https://git.example:3080/Code/o/r", "Code"),
        ("https://git.example:3080/code/o/r.git", "code"),
        ("git@ssh.example:o/r.git", "Code"),
        ("ssh://git@ssh.example:2202/o/r.git", "code"),
    ] {
        let prepared = source.prepare_clone(&input(raw)).await?;
        let repo = prepared.repository.ok_or("no Gitea metadata")?;
        assert_eq!(repo.provider, "gitea");
        assert_eq!(repo.url, format!("https://git.example:3080/{base}/o/r"));
        assert_eq!(prepared.remote_url, raw.replace("ssh://git@", "ssh://"));
    }
    assert_eq!(fake.count("gt repo view "), 4);
    assert!(fake.calls().iter().all(|line| !line.contains("secret")));
    Ok(())
}

#[tokio::test]
async fn a_clone_is_tracked_to_its_end() -> Test {
    let world = world()?;
    world.fake.routes(json!([{ "when": ["repos/o/r"], "body": {
        "full_name": "o/r", "html_url": "https://github.com/o/r", "ssh_url": "git@github.com:o/r.git",
    } }]))?;
    let destination = world.fake.dir.path().join("projects").join("r");
    let prepared = world
        .source
        .prepare_clone(&CloneInput {
            repository: Some("o/r".to_owned()),
            destination_path: destination.to_string_lossy().into_owned(),
            ..CloneInput::default()
        })
        .await?;
    let tracker = CloneTracker::new(world.source.clone());
    let done = Arc::new(AtomicUsize::new(0));
    tracker.claim("p", prepared.clone(), counting(&done))?;
    let twice = tracker.claim("q", prepared, counting(&done));
    assert!(twice.is_err(), "one destination, one clone");
    tracker.start("p");

    let snapshot = ended(&tracker, "p").await?;
    assert_eq!(snapshot.phase, ClonePhase::Done, "{:?}", snapshot.error);
    assert_eq!(snapshot.percent, Some(100));
    assert_eq!(done.load(Ordering::SeqCst), 1);
    assert!(destination.join(".git").is_dir());
    Ok(())
}

#[tokio::test]
async fn a_failed_clone_can_be_retried_and_a_running_one_cancelled() -> Test {
    let world = world()?;
    let tracker = CloneTracker::new(world.source.clone());
    let done = Arc::new(AtomicUsize::new(0));
    let into = |name: &str, url: &str| CloneInput {
        remote_url: Some(url.to_owned()),
        destination_path: world
            .fake
            .dir
            .path()
            .join(name)
            .to_string_lossy()
            .into_owned(),
        ..CloneInput::default()
    };

    let missing = into("missing", "git@github.com:o/nothing.git");
    let prepared = world.source.prepare_clone(&missing).await?;
    tracker.claim("p", prepared, counting(&done))?;
    tracker.start("p");
    let failed = ended(&tracker, "p").await?;
    assert_eq!(failed.phase, ClonePhase::Failed);
    assert!(failed.error.is_some_and(|error| !error.is_empty()));
    assert!(tracker.retry("p").await?);
    assert_eq!(ended(&tracker, "p").await?.phase, ClonePhase::Failed);
    tracker.discard("p").await;
    assert_eq!(tracker.get("p"), None);

    let slow = into("slow", "git@github.com:slow/r.git");
    let prepared = world.source.prepare_clone(&slow).await?;
    tracker.claim("s", prepared, counting(&done))?;
    tracker.start("s");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let asked = std::time::Instant::now();
    assert!(tracker.cancel("s").await);
    assert!(
        asked.elapsed() < Duration::from_secs(10),
        "{:?}",
        asked.elapsed()
    );
    let cancelled = tracker.get("s").ok_or("gone")?;
    assert_eq!(cancelled.phase, ClonePhase::Cancelled);
    assert!(!world.fake.dir.path().join("slow").join(".git").exists());
    assert_eq!(done.load(Ordering::SeqCst), 0);
    Ok(())
}
