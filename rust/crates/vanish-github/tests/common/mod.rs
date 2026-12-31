//! A `GitHub` whose `gh` is `examples/fake_gh.rs`, and the answers it gives.

#![allow(dead_code, clippy::panic)]

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tempfile::TempDir;
use vanish_github::pull::PullRef;
use vanish_github::watch::Change;
use vanish_github::{GhProgram, GitHub};

pub type Test = Result<(), Box<dyn std::error::Error>>;

pub struct Fake {
    pub dir: TempDir,
    pub github: GitHub,
}

pub fn kind(change: &Change) -> &'static str {
    match change {
        Change::ChecksFailed(_) => "checks-failed",
        Change::ChecksPassed { .. } => "checks-passed",
        Change::ChecksFinished { .. } => "checks-finished",
        Change::AwaitingApproval(_) => "checks-awaiting-approval",
        Change::Remarks(_) => "remarks",
        Change::NoChecks { .. } => "no-checks",
        Change::Conflicting => "conflicting",
        Change::MergeQueueRemoved { .. } => "merge-queue-removed",
    }
}

/// The program itself.
pub fn fake_gh() -> PathBuf {
    // The packages that use it build it under names of their own.
    let name = match env!("CARGO_PKG_NAME") {
        "vanish-github" => "fake_gh",
        "vanish-server" => "server_fake_gh",
        _ => "core_fake_gh",
    };
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let exe = std::env::current_exe().unwrap_or_default();
    exe.ancestors()
        .map(|dir| dir.join("examples").join(&name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| {
            // `cargo test --test <name>` leaves examples out.
            panic!(
                "{name} is not built: run `cargo build -p {} --examples` first",
                env!("CARGO_PKG_NAME")
            )
        })
}

fn program(dir: &Path) -> GhProgram {
    GhProgram {
        program: fake_gh(),
        env: vec![("FAKE_GH_DIR", dir.to_string_lossy().into_owned())],
    }
}

impl Fake {
    pub fn new() -> std::io::Result<Self> {
        let dir = tempfile::tempdir()?;
        let github = GitHub::new(program(dir.path()));
        Ok(Self { dir, github })
    }

    pub fn gitea(&self) -> vanish_github::Gitea {
        let name = match env!("CARGO_PKG_NAME") {
            "vanish-core" => "core_fake_gt",
            _ => "fake_gt",
        };
        let program = fake_gh().with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        vanish_github::Gitea::new(GhProgram {
            program,
            env: vec![
                (
                    "FAKE_GT_DIR",
                    self.dir.path().to_string_lossy().into_owned(),
                ),
                ("GITEA_TOKEN", "must-be-removed".to_owned()),
                ("GITEA_CLI_USER", "must-be-removed".to_owned()),
            ],
        })
    }

    /// The same GitHub seen by a server that has just started.
    pub fn restarted(&self) -> GitHub {
        GitHub::new(program(self.dir.path()))
    }

    pub fn routes(&self, routes: Value) -> std::io::Result<()> {
        std::fs::write(self.dir.path().join("routes.json"), routes.to_string())
    }

    pub fn world(&self, repositories: Value) -> std::io::Result<()> {
        let world = json!({ "viewer": "agent", "repositories": repositories });
        std::fs::write(self.dir.path().join("world.json"), world.to_string())
    }

    pub fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    pub fn count(&self, text: &str) -> usize {
        self.calls()
            .iter()
            .filter(|call| call.contains(text))
            .count()
    }
}

pub fn reference(repository: &str, number: u64) -> PullRef {
    PullRef::new("github.com", repository, number)
}

/// An open pull request of `o/r` as the batched query answers it.
pub fn pull(number: u64, head_branch: &str, head_sha: &str) -> Value {
    json!({
        "number": number,
        "title": format!("Change {number}"),
        "url": format!("https://github.com/o/r/pull/{number}"),
        "state": "OPEN",
        "isDraft": false,
        "mergeable": "MERGEABLE",
        "reviewDecision": null,
        "updatedAt": "2026-01-01T00:00:00Z",
        "mergedAt": null,
        "closedAt": null,
        "headRefName": head_branch,
        "baseRefName": "main",
        "headRefOid": head_sha,
        "isCrossRepository": false,
        "headRepository": { "nameWithOwner": "o/r" },
        "headRepositoryOwner": { "login": "o" },
        "author": { "login": "agent" },
        "mergedBy": null,
        "mergeCommit": null,
        "latestReviews": { "nodes": [] },
        "commits": { "nodes": [{ "commit": { "statusCheckRollup": {
            "state": "PENDING",
            "contexts": { "checkRunCountsByState": [], "statusContextCountsByState": [] },
        } } }] },
        "comments": { "totalCount": 0, "nodes": [] },
        "reviews": { "totalCount": 0, "nodes": [] },
        "reviewThreads": { "totalCount": 0 },
    })
}

pub fn check_run(name: &str, status: &str, conclusion: Option<&str>) -> Value {
    json!({
        "__typename": "CheckRun",
        "name": name,
        "status": status,
        "conclusion": conclusion,
        "startedAt": "2026-01-01T00:00:00Z",
        "completedAt": null,
        "detailsUrl": "https://github.com/o/r/actions/runs/1/job/2",
    })
}

/// The answers to the full read of a pull request with these checks and comments.
pub fn detail_routes(checks: Vec<Value>, comments: Vec<Value>) -> Value {
    let mut pull = pull(1, "feature", "aaaaaaa");
    pull["page"] = json!({ "nodes": [{ "commit": { "statusCheckRollup": {
        "state": "PENDING",
        "contexts": { "pageInfo": { "hasNextPage": false }, "nodes": checks },
    } } }] });
    pull["mergeQueueRemovals"] = json!({ "nodes": [] });
    let remarks = json!({
        "comments": { "nodes": comments },
        "reviews": { "nodes": [] },
        "dismissals": { "nodes": [] },
        "reviewThreads": { "pageInfo": { "hasPreviousPage": false }, "nodes": [] },
    });
    json!([
        { "when": ["page:commits"], "body": { "data": {
            "viewer": { "login": "agent" }, "repository": { "pullRequest": pull },
        } } },
        { "when": ["dismissals:timelineItems"], "body": { "data": {
            "repository": { "pullRequest": remarks },
        } } },
        { "when": ["status=action_required"], "body": { "workflow_runs": [] } },
        { "when": ["if-none-match: \"runs-1\""], "status": 304 },
        { "when": ["actions/runs?head_sha="], "headers": { "etag": "\"runs-1\"" }, "body": {
            "workflow_runs": [{
                "id": 7, "name": "Nightly", "status": "in_progress",
                "html_url": "https://github.com/o/r/actions/runs/7",
            }],
        } },
    ])
}
