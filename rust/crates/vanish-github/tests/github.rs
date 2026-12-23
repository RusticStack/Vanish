//! What a client sees and what it costs, against a fake `gh`.

mod common;

use std::time::Duration;

use common::{Test, fake, project, reference};
use serde_json::{Value, json};
use vanish_git::Git;
use vanish_github::issue::{IssueListInput, IssueRef, IssueScope, Issues};
use vanish_github::pr::api::{PullApi, Target};
use vanish_github::pr::checks::Revalidator;
use vanish_github::pr::service::{PullRequests, ServiceError};

fn summary_route() -> Value {
    json!({ "when": ["PullRequest"], "batch": true, "body": { "data": { "repository": {
        "pullRequest": {
            "number": 1, "title": "One", "url": "https://github.com/o/r/pull/1", "state": "OPEN",
            "isDraft": false, "headRefName": "feature", "baseRefName": "main",
            "headRefOid": "abc", "createdAt": "2026-01-01T00:00:00Z",
            "updatedAt": "2026-01-01T00:00:00Z"
        }
    } } } })
}

/// Lets the held answers expire without waiting.
async fn pass(seconds: u64) {
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(seconds)).await;
    tokio::time::resume();
}

#[tokio::test]
async fn an_hour_of_watching_ten_pull_requests_is_one_request_a_sweep() -> Test {
    let fake = fake(&json!([summary_route()]))?;
    let pulls = PullRequests::new(PullApi::new(fake.github.clone()), Git::default());
    pulls.set_projects(vec![project(fake.dir.path(), "o/r")]);
    let references: Vec<_> = (1..=10).map(|number| reference("o/r", number)).collect();
    // The watch reactor sweeps every two minutes and asks for every fingerprint at once.
    for _ in 0..30 {
        let asked: Vec<_> = references
            .iter()
            .map(|reference| {
                let (pulls, reference) = (pulls.clone(), reference.clone());
                tokio::spawn(async move { pulls.watch_fingerprint(&reference).await })
            })
            .collect();
        for answer in asked {
            assert!(answer.await??.is_some());
        }
        pass(120).await;
    }
    assert_eq!(
        fake.count("PullRequestWatchFingerprint"),
        30,
        "{}",
        fake.calls().len()
    );
    assert_eq!(fake.calls().len(), 30);
    Ok(())
}

#[tokio::test]
async fn a_spent_rate_limit_stops_further_requests() -> Test {
    let fake = fake(&json!([{
        "when": [], "status": 403,
        "headers": { "x-ratelimit-remaining": "0", "x-ratelimit-limit": "5000",
            "x-ratelimit-reset": "4102444800", "x-ratelimit-resource": "graphql" },
        "body": { "message": "API rate limit exceeded" }
    }]))?;
    let pulls = PullRequests::new(PullApi::new(fake.github.clone()), Git::default());
    pulls.set_projects(vec![project(fake.dir.path(), "o/r")]);
    let first = pulls.summary(&reference("o/r", 1), true).await;
    assert!(first.is_err());
    let asked = fake.calls().len();
    let second = pulls.summary(&reference("o/r", 2), true).await;
    let message = second
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(message.contains("rate limit"), "{message}");
    assert_eq!(fake.calls().len(), asked, "nothing is sent while paused");
    Ok(())
}

#[tokio::test]
async fn a_missing_login_reads_as_unauthenticated() -> Test {
    let fake = fake(&json!([{
        "when": [], "status": 0, "exit": 4,
        "stderr": "To get started with GitHub CLI, please run:  gh auth login"
    }]))?;
    let pulls = PullRequests::new(PullApi::new(fake.github.clone()), Git::default());
    pulls.set_projects(vec![project(fake.dir.path(), "o/r")]);
    let error = pulls.summary(&reference("o/r", 1), true).await.err();
    assert!(
        matches!(
            &error,
            Some(ServiceError::Unavailable {
                reason: "cli-unauthenticated",
                ..
            })
        ),
        "{error:?}"
    );
    Ok(())
}

#[tokio::test]
async fn unchanged_checks_are_asked_conditionally_and_not_read_again() -> Test {
    let etag = json!({ "etag": "\"a\"" });
    let fake = fake(&json!([
        { "when": ["if-none-match"], "status": 304 },
        { "when": ["/pulls/5"], "headers": etag, "body": { "head": { "sha": "abc" } } },
        { "when": ["check-runs"], "headers": etag, "body": { "check_runs": [] } },
        { "when": ["/status"], "headers": etag, "body": { "statuses": [] } },
        { "when": ["actions/runs"], "headers": etag, "body": { "workflow_runs": [] } }
    ]))?;
    let revalidator = Revalidator::new(PullApi::new(fake.github.clone()));
    let target = Target::new("github.com", "o/r", 5);
    let mut reads = 0;
    for _ in 0..3 {
        revalidator
            .checks(&target, async |_| {
                reads += 1;
                let checks = vanish_github::model::Checks {
                    state: vanish_github::model::State::Open,
                    checks: Vec::new(),
                    workflow_approvals_required: Some(0),
                    observed_at: 0,
                };
                Ok((checks, Some("abc".to_owned())))
            })
            .await?;
        pass(20).await;
    }
    assert_eq!(reads, 1);
    assert!(fake.count("if-none-match") >= 4, "{:?}", fake.calls());
    Ok(())
}

fn issue_answer() -> Value {
    json!({ "data": {
        "viewer": { "login": "octocat" },
        "repository": { "viewerPermission": "WRITE", "issue": {
            "number": 3, "title": "Broken", "url": "https://github.com/o/r/issues/3",
            "state": "OPEN", "createdAt": "2026-01-01T00:00:00Z",
            "updatedAt": "2026-01-02T00:00:00Z", "body": "It is.", "viewerCanUpdate": true,
            "viewerCanClose": true, "comments": { "totalCount": 0, "nodes": [] }
        } }
    } })
}

fn scope() -> IssueScope {
    IssueScope {
        project_id: "p".into(),
        host: None,
        scope: "o/r".into(),
    }
}

#[tokio::test]
async fn an_issue_reads_without_the_status_preview_and_closes_with_a_reason() -> Test {
    let fake = fake(&json!([
        { "when": ["IssueDetailWithStatus"],
            "body": { "errors": [{ "message": "Field 'planningStatuses' doesn't exist" }] } },
        { "when": ["IssueStatuses"],
            "body": { "errors": [{ "message": "Field 'planningStatuses' doesn't exist" }] } },
        { "when": ["query IssueDetail("], "body": issue_answer() },
        { "when": ["query IssueNodeId("], "body": { "data": { "repository": {
            "issue": { "id": "I_3", "state": "OPEN", "stateReason": null } } } } },
        { "when": ["PATCH", "repos/o/r/issues/3"], "body": {} }
    ]))?;
    let issues = Issues::new(fake.github.clone());
    issues.set_projects(vec![project(fake.dir.path(), "o/r")]);
    let issue = IssueRef {
        at: scope(),
        key: "3".into(),
    };
    let detail = issues.detail(&issue, false).await?;
    let names: Vec<_> = detail
        .issue
        .states
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(names, ["Open", "Completed", "Not planned", "Duplicate"]);
    assert!(detail.issue.viewer_permissions.set_state);
    issues.set_state(&issue, "Not planned").await?;
    assert_eq!(
        fake.count("\"state_reason\":\"not_planned\""),
        1,
        "{:?}",
        fake.calls()
    );
    let error = issues
        .set_state(&issue, "Shipped")
        .await
        .err()
        .map(|e| e.to_string());
    assert_eq!(
        error.as_deref(),
        Some("Issue operation setState failed: A GitHub issue has no \"Shipped\" state.")
    );
    Ok(())
}

#[tokio::test]
async fn the_issue_list_searches_like_the_client_asked() -> Test {
    let fake = fake(&json!([
        { "when": ["IssueViewer"], "body": { "data": { "viewer": { "login": "octocat" } } } },
        { "when": ["IssueSearch"], "body": { "data": { "search": {
            "pageInfo": { "hasNextPage": true, "endCursor": "next" },
            "nodes": [{ "__typename": "Issue", "number": 3, "title": "Broken",
                "state": "CLOSED", "stateReason": "NOT_PLANNED" }]
        } } } }
    ]))?;
    let issues = Issues::new(fake.github.clone());
    issues.set_projects(vec![project(fake.dir.path(), "o/r")]);
    let listed = issues
        .list(&IssueListInput {
            state: "closed".into(),
            involvement: Some("assigned".into()),
            labels: vec!["good \"first\"".into()],
            query: Some("crash  now".into()),
            ..IssueListInput::default()
        })
        .await?;
    assert_eq!(listed.entries.len(), 1, "{:?}", listed.errors);
    assert_eq!(listed.entries[0].summary.state.name, "Not planned");
    assert_eq!(
        listed.next_cursors.values().next().map(String::as_str),
        Some("next")
    );
    let sent = fake.calls().join("\n");
    for part in [
        "is:issue repo:o/r is:closed assignee:octocat label:",
        "sort:updated-desc",
        "crash",
    ] {
        assert!(sent.contains(part), "{part}: {sent}");
    }
    Ok(())
}
