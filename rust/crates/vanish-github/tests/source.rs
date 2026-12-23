//! Source control with a real git and a fake `gh`. The remote is `git@github.com:o/r.git`;
//! an ssh command of the test's own serves it from a bare repository on disk.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::{Fake, Test, fake};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use vanish_git::{CommitDriver, DriverPaths, Git, GitDriver};
use vanish_github::source::{BranchLookup, OpenOutcome, OpenRequest, PublishInput, SourceControl};

fn git(cwd: &Path, args: &[&str]) -> Result<String, Box<dyn std::error::Error>> {
    let out = Command::new("git").args(args).current_dir(cwd).output()?;
    if !out.status.success() {
        return Err(format!("git {args:?}: {}", String::from_utf8_lossy(&out.stderr)).into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// A repository on `main` with an identity of its own, whose ssh reaches `bare`.
fn repository(root: &Path, name: &str, bare: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let work = root.join(name);
    std::fs::create_dir(&work)?;
    git(&work, &["init", "--initial-branch=main"])?;
    let script = root.join(format!("{name}-ssh.sh"));
    std::fs::write(
        &script,
        format!(
            "for last; do :; done\ncase \"$last\" in\n*upload-pack*) exec git upload-pack '{bare}';;\n*receive-pack*) exec git receive-pack '{bare}';;\nesac\nexit 1\n",
            bare = slashed(bare)
        ),
    )?;
    for (key, value) in [
        ("user.name", "Test"),
        ("user.email", "test@example.invalid"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", "no-hooks"),
        ("ssh.variant", "simple"),
        ("core.sshCommand", &format!("sh '{}'", slashed(&script))),
    ] {
        git(&work, &["config", key, value])?;
    }
    std::fs::write(work.join("file.txt"), "one\n")?;
    git(&work, &["add", "."])?;
    git(&work, &["commit", "-m", "one"])?;
    Ok(work)
}

fn bare(root: &Path, name: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let path = root.join(name);
    git(root, &["init", "--bare", "--initial-branch=main", name])?;
    Ok(path)
}

fn control(fake: &Fake) -> SourceControl {
    let git = Git::default();
    SourceControl::new(
        fake.github.clone(),
        git.clone(),
        GitDriver::new(
            git.clone(),
            DriverPaths {
                worktrees_dir: fake.dir.path().join("worktrees"),
                home_dir: fake.dir.path().to_path_buf(),
            },
        ),
        CommitDriver::new(git, fake.dir.path()),
    )
}

fn pull(sha: &str) -> (Value, Value) {
    let repo = json!({ "id": 1, "name": "r", "full_name": "o/r", "owner": { "login": "o" } });
    let rest = json!({
        "number": 7, "title": "Feature", "html_url": "https://github.com/o/r/pull/7",
        "state": "open", "draft": false, "updated_at": "2026-01-01T00:00:00Z",
        "base": { "ref": "main", "repo": repo }, "head": { "ref": "feature", "sha": sha, "repo": repo }
    });
    let node = json!({
        "number": 7, "title": "Feature", "url": "https://github.com/o/r/pull/7", "state": "OPEN",
        "isDraft": false, "updatedAt": "2026-01-01T00:00:00Z", "baseRefName": "main",
        "headRefName": "feature", "headRefOid": sha, "isCrossRepository": false,
        "headRepository": { "name": "r", "nameWithOwner": "o/r" },
        "headRepositoryOwner": { "login": "o" }
    });
    (rest, node)
}

fn head_routes(found: Option<&str>) -> Value {
    let (rest, node) = pull(found.unwrap_or_default());
    let (rest, nodes) = match found {
        Some(_) => (json!([rest]), json!([node])),
        None => (json!([]), json!([])),
    };
    json!([
        { "when": ["PullRequestsByHead"], "batch": true,
            "body": { "data": { "repository": { "pullRequests": { "nodes": nodes } } } } },
        { "when": ["repos/o/r/pulls?"], "body": rest },
        { "when": ["--method POST", "repos/o/r/pulls"], "status": 201, "body": pull("x").0 },
        { "when": ["PullRequestByNumber"],
            "body": { "data": { "repository": { "pullRequest": node } } } },
        { "when": ["repos/o/r"], "body": {
            "id": 1, "name": "r", "full_name": "o/r", "default_branch": "main",
            "html_url": "https://github.com/o/r", "ssh_url": "git@github.com:o/r.git",
            "owner": { "login": "o" } } }
    ])
}

/// A checkout with `feature` committed and, when asked, pushed to `origin`.
fn feature(root: &Path, push: bool) -> Result<(PathBuf, String), Box<dyn std::error::Error>> {
    let remote = bare(root, "remote.git")?;
    let work = repository(root, "work", &remote)?;
    git(
        &work,
        &["remote", "add", "origin", "git@github.com:o/r.git"],
    )?;
    git(&work, &["push", "-u", "origin", "main"])?;
    git(&work, &["checkout", "-b", "feature"])?;
    std::fs::write(work.join("file.txt"), "two\n")?;
    git(&work, &["commit", "-am", "two"])?;
    if push {
        git(&work, &["push", "-u", "origin", "feature"])?;
    }
    let sha = git(&work, &["rev-parse", "HEAD"])?;
    Ok((work, sha))
}

fn lookup(upstream: Option<&'static str>) -> BranchLookup<'static> {
    BranchLookup {
        branch: "feature",
        upstream_ref: upstream,
        default_branch: Some("main"),
        is_default_branch: false,
        refresh_missing: false,
    }
}

#[tokio::test]
async fn a_branch_shows_its_pull_request_and_an_unpushed_one_asks_nothing() -> Test {
    let root = tempfile::tempdir()?;
    let (work, sha) = feature(root.path(), true)?;
    let fake = fake(&head_routes(Some(&sha)))?;
    let control = control(&fake);
    let found = control
        .branch_pull_request(&work, &lookup(Some("origin/feature")))
        .await;
    assert_eq!(found.map(|pull| pull.number), Some(7));
    let asked = fake.calls().len();
    control
        .branch_pull_request(&work, &lookup(Some("origin/feature")))
        .await;
    assert_eq!(fake.calls().len(), asked, "the answer is held");

    git(&work, &["checkout", "-b", "local"])?;
    let unpushed = BranchLookup {
        branch: "local",
        ..lookup(None)
    };
    assert_eq!(control.branch_pull_request(&work, &unpushed).await, None);
    assert_eq!(fake.calls().len(), asked);
    Ok(())
}

#[tokio::test]
async fn opening_a_pull_request_needs_the_pushed_commit_and_reports_what_it_made() -> Test {
    let root = tempfile::tempdir()?;
    let (work, _) = feature(root.path(), false)?;
    let fake = fake(&head_routes(None))?;
    let control = control(&fake);
    let request = |has_upstream: bool| OpenRequest {
        cwd: &work,
        branch: "feature",
        upstream_ref: has_upstream.then_some("origin/feature"),
        has_upstream,
        ahead_count: 0,
        pushed_to: None,
        base: None,
        draft: true,
    };
    let cancel = CancellationToken::new();
    let content = async |_: &str, _: &str, _: &str| Ok(("Title".to_owned(), "Body".to_owned()));
    let refused = control
        .open_pull_request(&request(false), content, &cancel)
        .await;
    let message = refused
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(message.contains("has not been pushed"), "{message}");

    git(&work, &["push", "-u", "origin", "feature"])?;
    let content =
        async |base: &str, _: &str, head: &str| Ok((format!("{head} into {base}"), String::new()));
    let opened = control
        .open_pull_request(&request(true), content, &cancel)
        .await?;
    assert!(
        matches!(&opened, OpenOutcome::Created { base, title, record: Some(_), .. }
            if base == "main" && title == "feature into main"),
        "{opened:?}"
    );
    assert_eq!(fake.count("--method POST"), 1, "{:?}", fake.calls());
    assert_eq!(fake.count("\"draft\":true"), 1);
    Ok(())
}

#[tokio::test]
async fn checking_out_a_pull_request_fetches_its_branch() -> Test {
    let root = tempfile::tempdir()?;
    let (work, sha) = feature(root.path(), true)?;
    git(&work, &["checkout", "main"])?;
    git(&work, &["branch", "-D", "feature"])?;
    let fake = fake(&head_routes(Some(&sha)))?;
    let (record, branch) = control(&fake)
        .checkout(&work, "#7", false, &CancellationToken::new())
        .await?;
    assert_eq!((record.number, branch.as_str()), (7, "feature"));
    assert_eq!(git(&work, &["rev-parse", "HEAD"])?, sha);
    assert_eq!(
        git(&work, &["rev-parse", "--abbrev-ref", "@{upstream}"])?,
        "origin/feature"
    );
    Ok(())
}

#[tokio::test]
async fn publishing_creates_the_repository_adds_the_remote_and_pushes() -> Test {
    let root = tempfile::tempdir()?;
    let remote = bare(root.path(), "new.git")?;
    let work = repository(root.path(), "fresh", &remote)?;
    let fake = fake(&json!([
        { "when": ["--method POST", "user/repos"], "status": 201, "body": {
            "id": 2, "name": "new", "full_name": "octocat/new",
            "html_url": "https://github.com/octocat/new",
            "ssh_url": "git@github.com:octocat/new.git", "owner": { "login": "octocat" } } },
        { "when": ["api", " user"], "body": { "login": "octocat", "id": 1 } }
    ]))?;
    let input = PublishInput {
        cwd: work.clone(),
        repository: "octocat/new".into(),
        private: true,
        remote_name: None,
        protocol: serde_json::from_str("\"ssh\"")?,
    };
    let published = control(&fake)
        .publish_repository(&input, &CancellationToken::new())
        .await?;
    assert_eq!(published.remote_name, "origin");
    assert_eq!(published.branch, "main");
    assert_eq!(serde_json::to_value(published.status)?, json!("pushed"));
    assert_eq!(
        git(&remote, &["rev-parse", "main"])?,
        git(&work, &["rev-parse", "main"])?
    );
    assert_eq!(fake.count("\"private\":true"), 1, "{:?}", fake.calls());
    Ok(())
}

#[tokio::test]
async fn the_template_of_a_commit_is_found_however_it_is_spelled() -> Test {
    let root = tempfile::tempdir()?;
    let remote = bare(root.path(), "remote.git")?;
    let work = repository(root.path(), "work", &remote)?;
    let fake = fake(&json!([]))?;
    let control = control(&fake);
    assert_eq!(control.change_request_template(&work, "HEAD").await, None);
    std::fs::create_dir(work.join(".github"))?;
    std::fs::write(work.join(".github/Pull_Request_Template.md"), "## Why\n")?;
    git(&work, &["add", "."])?;
    git(&work, &["commit", "-m", "template"])?;
    let template = control.change_request_template(&work, "HEAD").await;
    assert_eq!(template.as_deref(), Some("## Why"));
    assert!(fake.calls().is_empty());
    Ok(())
}
