//! Every remote is a bare repository next to the throwaway checkout.
#![allow(clippy::unwrap_used, reason = "a failed fixture is a test failure")]

mod support;

use std::path::{Path, PathBuf};

use support::{git, init, run, try_run, write, write_hook};
use tokio_util::sync::CancellationToken;
use vanish_git::homes;
use vanish_git::mirrors::{self, Comparison, State};
use vanish_git::{DriverError, DriverPaths, GitDriver};

struct Pair {
    _root: tempfile::TempDir,
    work: PathBuf,
    primary: PathBuf,
    mirror: PathBuf,
    driver: GitDriver,
    cancel: CancellationToken,
}

impl Pair {
    async fn new() -> Self {
        let temp = tempfile::Builder::new()
            .prefix("Two homes ")
            .tempdir()
            .unwrap();
        let root = dunce::canonicalize(temp.path()).unwrap();
        let work = root.join("work");
        init(&work, &[("a", "initial\n")]);
        for home in ["primary", "mirror"] {
            run(&root, &["clone", "-q", "--bare", "work", home]);
            run(&work, &["remote", "add", home, &format!("../{home}")]);
        }
        let driver = GitDriver::new(
            git(),
            DriverPaths {
                home_dir: root.clone(),
                worktrees_dir: root.join("worktrees"),
            },
        );
        let cancel = CancellationToken::new();
        homes::set(&driver, &work, Some("primary"), Some("mirror"), &cancel)
            .await
            .unwrap();
        Self {
            _root: temp,
            work,
            primary: root.join("primary"),
            mirror: root.join("mirror"),
            driver,
            cancel,
        }
    }

    async fn homes(&self) -> homes::Homes {
        homes::read(self.driver.git(), &self.work, &self.cancel)
            .await
            .unwrap()
    }

    async fn compare(&self) -> Comparison {
        mirrors::compare(
            self.driver.git(),
            &self.work,
            &self.homes().await,
            &self.cancel,
        )
        .await
        .unwrap()
    }

    async fn save(
        &self,
        mirror: &str,
        branch: &str,
        oid: &str,
        local: &str,
    ) -> Result<(), DriverError> {
        mirrors::rescue(
            &self.driver,
            &self.work,
            mirror,
            branch,
            oid,
            local,
            &self.cancel,
        )
        .await
    }
}

fn advance(bare: &Path, message: &str) -> String {
    let oid = run(
        bare,
        &["commit-tree", "main^{tree}", "-p", "main", "-m", message],
    );
    run(bare, &["update-ref", "refs/heads/main", oid.trim()]);
    oid.trim().to_owned()
}

#[tokio::test]
async fn comparison_reads_only_advertised_tips_and_proven_local_ancestry() {
    let pair = Pair::new().await;
    let initial = pair.compare().await;
    assert_eq!(initial.state, State::InSync);
    assert!(initial.branches.is_empty());
    let first = run(&pair.work, &["rev-parse", "HEAD"]);
    let primary = advance(&pair.primary, "primary change");
    let unknown = pair.compare().await;
    assert_eq!(unknown.state, State::Unknown);
    assert!(unknown.reason.is_some());
    assert_eq!(
        unknown.branches[0].primary_oid.as_deref(),
        Some(primary.as_str())
    );
    assert_eq!(
        unknown.branches[0].mirror_oid.as_deref(),
        Some(first.trim())
    );
    assert!(!try_run(&pair.work, &["cat-file", "-e", &primary]).0);
    assert!(!pair.work.join(".git/FETCH_HEAD").exists());
    assert!(run(&pair.work, &["for-each-ref", "refs/remotes"]).is_empty());

    run(&pair.work, &["fetch", "-q", "primary"]);
    let behind = pair.compare().await;
    assert_eq!(behind.state, State::Behind);
    assert_eq!(behind.branches.len(), 1);
    assert_eq!(behind.branches[0].name, "main");

    let mirror = advance(&pair.mirror, "different mirror change");
    run(&pair.work, &["fetch", "-q", "mirror"]);
    let diverged = pair.compare().await;
    assert_eq!(diverged.state, State::Own);
    assert_eq!(
        diverged.branches[0].mirror_oid.as_deref(),
        Some(mirror.as_str())
    );
    assert!(diverged.reason.is_none());
    write(&pair.work, ".git/shallow", format!("{primary}\n"));
    assert_eq!(pair.compare().await.state, State::Unknown);
}

#[tokio::test]
async fn missing_branches_are_directional_and_a_mirror_only_tip_can_be_saved() {
    let pair = Pair::new().await;
    run(&pair.primary, &["branch", "ahead"]);
    run(&pair.mirror, &["branch", "keep/me"]);
    let compared = pair.compare().await;
    assert_eq!(compared.state, State::Own);
    assert_eq!(compared.branches.len(), 2);
    let (ahead, keep) = (&compared.branches[0], &compared.branches[1]);
    assert_eq!(ahead.name, "ahead");
    assert_eq!(ahead.state, State::Behind);
    assert!(ahead.mirror_oid.is_none());
    assert_eq!(keep.name, "keep/me");
    assert!(keep.primary_oid.is_none());
    let oid = keep.mirror_oid.as_deref().unwrap();
    pair.save("mirror", &keep.name, oid, "recovered")
        .await
        .unwrap();
    assert_eq!(run(&pair.work, &["rev-parse", "recovered"]).trim(), oid);
}

#[tokio::test]
async fn rescue_of_an_unknown_tip_changes_only_the_requested_branch() {
    let pair = Pair::new().await;
    let cwd = &pair.work;
    run(cwd, &["fetch", "-q", "mirror"]);
    run(cwd, &["config", "fetch.prune", "true"]);
    run(cwd, &["config", "fetch.pruneTags", "true"]);
    run(cwd, &["config", "remote.mirror.tagOpt", "--tags"]);
    run(cwd, &["tag", "keep"]);
    let oid = advance(&pair.mirror, "save this");
    run(&pair.mirror, &["tag", "do-not-bring"]);
    let compared = pair.compare().await;
    assert_eq!(compared.state, State::Unknown);
    assert_eq!(
        compared.branches[0].mirror_oid.as_deref(),
        Some(oid.as_str())
    );
    let refs = || {
        run(
            cwd,
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/remotes",
                "refs/tags",
            ],
        )
    };
    let before = refs();
    let config = run(cwd, &["config", "--local", "--list"]);
    let fetch_head = std::fs::read(cwd.join(".git/FETCH_HEAD")).unwrap();
    let head = run(cwd, &["rev-parse", "HEAD"]);
    write(cwd, "a", "unsaved work\n");
    write_hook(
        cwd,
        ".git/hooks/reference-transaction",
        "#!/bin/sh\nexit 1\n",
    );
    pair.save("mirror", "main", &oid, "rescue/main")
        .await
        .unwrap();
    assert_eq!(run(cwd, &["rev-parse", "rescue/main"]).trim(), oid);
    assert_eq!(
        run(cwd, &["symbolic-ref", "HEAD"]).trim(),
        "refs/heads/main"
    );
    assert_eq!(run(cwd, &["rev-parse", "HEAD"]), head);
    assert_eq!(run(&pair.primary, &["rev-parse", "main"]), head);
    assert_eq!(run(&pair.mirror, &["rev-parse", "main"]).trim(), oid);
    assert_eq!(
        std::fs::read_to_string(cwd.join("a")).unwrap(),
        "unsaved work\n"
    );
    assert_eq!(
        std::fs::read(cwd.join(".git/FETCH_HEAD")).unwrap(),
        fetch_head
    );
    assert_eq!(run(cwd, &["config", "--local", "--list"]), config);
    assert_eq!(refs(), before);
    assert_eq!(pair.compare().await.state, State::Own);
}

#[tokio::test]
async fn stale_selections_and_unsafe_names_never_download_or_overwrite() {
    let pair = Pair::new().await;
    let cwd = &pair.work;
    let old = run(cwd, &["rev-parse", "HEAD"]);
    let oid = advance(&pair.mirror, "other work");
    run(cwd, &["branch", "taken"]);
    for local in ["main", "taken", "../bad", "--option", "@{-1}", "x\ny"] {
        assert!(pair.save("mirror", "main", &oid, local).await.is_err());
    }
    assert!(pair.save("primary", "main", &oid, "saved").await.is_err());
    assert!(pair.save("mirror", "missing", &oid, "saved").await.is_err());
    assert!(
        pair.save("mirror", "main", old.trim(), "saved")
            .await
            .is_err()
    );
    assert!(pair.save("mirror", "main", "HEAD", "saved").await.is_err());
    assert_eq!(run(cwd, &["rev-parse", "taken"]), old);
    run(cwd, &["symbolic-ref", "HEAD", "refs/heads/unborn"]);
    assert!(pair.save("mirror", "main", &oid, "unborn").await.is_err());
    let stale = pair.homes().await;
    homes::set(&pair.driver, cwd, None, None, &pair.cancel)
        .await
        .unwrap();
    let git = pair.driver.git();
    assert!(
        mirrors::compare(git, cwd, &pair.homes().await, &pair.cancel)
            .await
            .is_none()
    );
    assert_eq!(
        mirrors::compare(git, cwd, &stale, &pair.cancel)
            .await
            .unwrap()
            .state,
        State::Unknown
    );
    assert!(pair.save("mirror", "main", &oid, "saved").await.is_err());
    assert!(!try_run(cwd, &["cat-file", "-e", &oid]).0);
    assert!(!try_run(cwd, &["show-ref", "--verify", "refs/heads/saved"]).0);
}

#[tokio::test]
async fn failed_remote_reads_report_a_reason_without_echoing_git_diagnostics() {
    let pair = Pair::new().await;
    run(
        &pair.work,
        &["remote", "set-url", "mirror", "../private-value"],
    );
    let compared = pair.compare().await;
    assert_eq!(compared.state, State::Unknown);
    assert!(compared.branches.is_empty());
    let reason = compared.reason.unwrap();
    assert!(reason.contains("mirror"));
    assert!(!reason.contains("private-value"));
}
