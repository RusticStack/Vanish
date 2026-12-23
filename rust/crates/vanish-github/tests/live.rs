//! Read-only reads of a public repository with the real `gh`. Run with `--ignored`.
//! Nothing here writes to GitHub.

use std::path::PathBuf;

use vanish_git::Git;
use vanish_github::issue::{IssueListInput, IssueRef, IssueScope, Issues};
use vanish_github::model::ListState;
use vanish_github::pr::api::PullApi;
use vanish_github::pr::reads::{FilterKind, ListInput};
use vanish_github::pr::service::{ProjectRepository, PullRequestRef, PullRequests};
use vanish_github::{GhProgram, GitHub};

fn project() -> ProjectRepository {
    ProjectRepository {
        project_id: "p".into(),
        project_title: "cli".into(),
        cwd: PathBuf::from("."),
        host: "github.com".into(),
        repository: "cli/cli".into(),
    }
}

#[tokio::test]
#[ignore = "talks to github.com"]
async fn reads_a_public_repository() -> Result<(), Box<dyn std::error::Error>> {
    let github = GitHub::new(GhProgram::default());
    let pulls = PullRequests::new(PullApi::new(github.clone()), Git::default());
    pulls.set_projects(vec![project()]);
    let mut failures = Vec::new();
    macro_rules! step {
        ($name:literal, $call:expr) => {{
            let started = std::time::Instant::now();
            let answer = $call.await;
            println!("  {} took {:?}", $name, started.elapsed());
            match answer {
                Ok(value) => Some(value),
                Err(error) => {
                    failures.push(format!("{}: {error}", $name));
                    None
                }
            }
        }};
    }

    for state in [ListState::Open, ListState::Closed, ListState::Merged] {
        let input = ListInput {
            state,
            limit: Some(10),
            ..ListInput::default()
        };
        if let Some(list) = step!("list", pulls.list(&input)) {
            println!(
                "list {state:?}: {} entries, errors {:?}",
                list.entries.len(),
                list.errors
            );
        }
    }
    let input = ListInput {
        state: ListState::Open,
        limit: Some(5),
        ..ListInput::default()
    };
    let first = pulls.list(&input).await?;
    let number = first.entries.first().map_or(1, |entry| entry.number);
    let reference = PullRequestRef {
        project_id: "p".into(),
        host: None,
        repository: "cli/cli".into(),
        number,
    };
    println!("reading #{number}");
    if let Some(detail) = step!("detail", pulls.detail(&reference, false)) {
        println!("detail: {} checks, {:?}", detail.checks.len(), detail.state);
    }
    if let Some(summary) = step!("summary", pulls.summary(&reference, true)) {
        println!("summary: {:?} +{:?}", summary.state, summary.additions);
    }
    if let Some(checks) = step!("checks", pulls.checks(&reference)) {
        println!("checks: {}", checks.checks.len());
    }
    if let Some(activity) = step!("activity", pulls.activity(&reference, false)) {
        println!(
            "activity: {} comments, {} commits, {} threads",
            activity.comments.len(),
            activity.commits.len(),
            activity.review_threads.len()
        );
    }
    if let Some(page) = step!("conversation", pulls.activity(&reference, true)) {
        println!("conversation: {} comments", page.comments.len());
    }
    if let Some(diff) = step!("diff", pulls.diff(&reference, None, None, None)) {
        println!("diff: {} bytes", diff.patch.len());
    }
    step!("preview", pulls.preview(&reference));
    step!("stack", pulls.stack(&reference, true));
    step!("filesViewed", pulls.files_viewed(&reference));
    step!("watchFingerprint", pulls.watch_fingerprint(&reference));
    // Refused without write access, which is the message the client shows.
    assert!(pulls.label_candidates(&reference).await.is_err());
    step!("artifacts", pulls.artifacts(&reference, 1, None));
    step!("changeBreakdown", pulls.change_breakdown(&reference));
    for kind in [
        FilterKind::Labels,
        FilterKind::Authors,
        FilterKind::References,
    ] {
        let options = pulls.filter_options(None, None, kind).await;
        println!(
            "filters {kind:?}: {} {} {}",
            options.labels.len(),
            options.authors.len(),
            options.references.len()
        );
    }
    println!(
        "stats: {}",
        pulls
            .list_stats(std::slice::from_ref(&reference))
            .await
            .len()
    );

    let issues = Issues::new(github);
    issues.set_projects(vec![project()]);
    let input = IssueListInput {
        state: "open".into(),
        limit: Some(10),
        ..IssueListInput::default()
    };
    let mut key = None;
    if let Some(list) = step!("issues.list", issues.list(&input)) {
        println!(
            "issues: {} entries, errors {:?}",
            list.entries.len(),
            list.errors
        );
        key = list.entries.first().map(|entry| entry.summary.key.clone());
    }
    let at = IssueScope {
        project_id: "p".into(),
        host: None,
        scope: "cli/cli".into(),
    };
    if let Some(key) = key {
        let issue = IssueRef {
            at: at.clone(),
            key,
        };
        if let Some(detail) = step!("issues.detail", issues.detail(&issue, false)) {
            println!(
                "issue #{}: {} comments, {} events, {} states",
                issue.key,
                detail.issue.comments.len(),
                detail.issue.events.len(),
                detail.issue.states.len()
            );
        }
        step!("issues.linkMetadata", issues.link_metadata(&issue));
    }
    if let Some(templates) = step!("issues.templates", issues.templates(&at)) {
        let names: Vec<_> = templates
            .templates
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        println!("templates: {names:?}");
    }
    step!("issues.candidates", issues.candidates(&at));

    assert!(failures.is_empty(), "{failures:#?}");
    Ok(())
}
