//! What a sweep, a watch and a restart ask of GitHub, and what they make of the answers.

mod common;

use std::collections::HashMap;

use common::{Fake, Test, check_run, detail_routes, kind, pull, reference};
use serde_json::{Value, json};
use vanish_github::model::{CheckStatus, State};
use vanish_github::pull::PullRef;
use vanish_github::watch::{Seen, WatchState, end_message, evaluate, plan_read, said_since};
use vanish_github::{Error, GhProgram, GitHub, interactive};

fn watch() -> WatchState {
    WatchState {
        started_at: "2026-01-01T00:00:00Z".to_owned(),
        remarks_through: "2026-01-01T00:00:00Z".to_owned(),
        ..WatchState::default()
    }
}

fn ten() -> (Vec<PullRef>, Value) {
    let refs = (1..=10).map(|number| reference("o/r", number)).collect();
    let pulls: serde_json::Map<String, Value> = (1..=10)
        .map(|number| (number.to_string(), pull(number, "feature", "aaaaaaa")))
        .collect();
    (refs, json!({ "o/r": pulls }))
}

/// What the core's watch reactor does, for an hour of two-minute sweeps.
#[tokio::test]
async fn an_hour_of_watching_ten_pull_requests() -> Test {
    let fake = Fake::new()?;
    let (refs, mut world) = ten();
    fake.world(world.clone())?;
    let pending = vec![check_run("test", "IN_PROGRESS", None)];
    fake.routes(detail_routes(pending, Vec::new()))?;

    let mut watches = vec![watch(); refs.len()];
    let mut seen: HashMap<u64, Seen> = HashMap::new();
    for sweep in 0..30_i64 {
        let now = 1_770_000_000_000 + sweep * 120_000;
        if sweep == 10 {
            world["o/r"]["3"]["mergeable"] = json!("CONFLICTING");
            fake.world(world.clone())?;
        }
        for (index, state) in fake
            .github
            .pull_requests(&refs)
            .await
            .into_iter()
            .enumerate()
        {
            let state = state?;
            let last = seen.get(&state.number);
            let plan = plan_read(last, &state.fingerprint, &[&watches[index]], now);
            if !plan.detail {
                continue;
            }
            let detail = fake.github.detail(&refs[index]).await?;
            let remarks = if plan.remarks {
                Some(fake.github.remarks(&refs[index]).await?)
            } else {
                None
            };
            watches[index] =
                evaluate(&watches[index], &detail.reading(), remarks.as_deref(), now).next;
            let read = Seen {
                at: now,
                fingerprint: state.fingerprint,
                remarks_read: remarks.is_some() || last.is_some_and(|last| last.remarks_read),
            };
            seen.insert(state.number, read);
        }
    }

    // One batched request a sweep; full reads at the start, on the one change, and every half hour.
    assert_eq!(fake.count("r9:repository"), 30);
    assert_eq!(fake.count("page:commits"), 21);
    assert_eq!(fake.count("dismissals:timelineItems"), 20);
    assert_eq!(fake.count("actions/runs"), 42);
    assert_eq!(fake.calls().len(), 113);
    Ok(())
}

#[tokio::test]
async fn a_deleted_repository_and_a_missing_pull_request_fail_alone() -> Test {
    let fake = Fake::new()?;
    fake.world(json!({ "o/r": { "1": pull(1, "feature", "aaaaaaa") } }))?;
    let refs = [
        reference("o/r", 1),
        reference("gone/r", 1),
        reference("o/r", 9),
    ];
    let found = fake.github.pull_requests(&refs).await;
    assert_eq!(fake.calls().len(), 1);
    assert_eq!(found[0].as_ref().map(|p| p.number).ok(), Some(1));
    let Err(gone @ Error::NotFound { .. }) = &found[1] else {
        panic!("{:?}", found[1]);
    };
    assert!(gone.ends_watch());
    assert!(
        gone.to_string()
            .contains("Could not resolve to a Repository")
    );
    assert!(matches!(found[2], Err(Error::PullRequestMissing)));
    Ok(())
}

#[tokio::test]
async fn what_others_said_last_comes_with_the_same_request() -> Test {
    let fake = Fake::new()?;
    let node = |login: &str, at: &str, fields: Value| {
        let mut node = json!({
            "id": at, "author": { "login": login }, "body": "Hello", "lastEditedAt": null,
            "isMinimized": false, "createdAt": at, "submittedAt": at,
        });
        for (name, value) in fields.as_object().into_iter().flatten() {
            node[name] = value.clone();
        }
        node
    };
    let mut first = pull(1, "feature", "aaaaaaa");
    first["latestComments"] = json!({ "nodes": [
        node("Agent", "2026-01-01T09:00:00Z", json!({})),
        node("spam", "2026-01-01T08:00:00Z", json!({ "isMinimized": true })),
        node("ada", "2026-01-01T01:00:00Z", json!({ "lastEditedAt": "2026-01-01T03:00:00Z" })),
    ] });
    // A line comment comes as a review without words.
    let silent = json!({ "state": "COMMENTED", "body": "" });
    first["latestRemarks"] = json!({ "nodes": [
        node("ada", "2026-01-01T02:00:00Z", json!({ "state": "APPROVED" })),
        node("ada", "2026-01-01T04:00:00Z", silent),
    ] });
    fake.world(json!({ "o/r": { "1": first, "2": pull(2, "other", "bbbbbbb") } }))?;
    let refs = [reference("o/r", 1), reference("o/r", 2)];
    let asked = refs[..1].iter().cloned().collect();
    let found = fake.github.pull_requests_with_remarks(&refs, &asked).await;
    assert_eq!(fake.calls().len(), 1);
    assert_eq!(fake.calls()[0].matches("...Latest").count(), 1);
    let [first, second] = &found[..] else {
        panic!("{found:?}");
    };
    assert!(second.as_ref().is_ok_and(|pull| pull.remarks.is_empty()));
    let remarks = &first.as_ref().map_err(ToString::to_string)?.remarks;
    let since = |hour: i64| said_since(remarks, 1_767_225_601_000 + hour * 3_600_000);
    assert_eq!(since(1), Some("approved"));
    assert_eq!(since(2), Some("new comments"));
    assert_eq!(since(3), Some("new comment"));
    assert_eq!(since(4), None, "only the user's own and a hidden one");

    fake.github.pull_requests(&refs).await;
    assert!(!fake.calls()[1].contains("Latest on PullRequest"));
    Ok(())
}

#[tokio::test]
async fn signed_out_and_without_gh() -> Test {
    let fake = Fake::new()?;
    fake.routes(json!([{ "when": [], "exit": 4,
        "stderr": "To get started with GitHub CLI, please run:  gh auth login" }]))?;
    let error = fake.github.pull_request(&reference("o/r", 1)).await;
    let Err(error @ Error::NotSignedIn { .. }) = error else {
        panic!("{error:?}");
    };
    assert!(error.ends_watch());
    assert_eq!(
        error.to_string(),
        "No GitHub credential for github.com: run `gh auth login --hostname github.com`."
    );

    let github = GitHub::new(GhProgram {
        program: "vanish-test-no-such-gh".into(),
        env: Vec::new(),
    });
    let error = github.pull_request(&reference("o/r", 1)).await;
    assert!(matches!(error, Err(Error::CliMissing { .. })), "{error:?}");
    Ok(())
}

fn quota(remaining: u64) -> Value {
    json!({
        "x-ratelimit-resource": "graphql",
        "x-ratelimit-limit": "5000",
        "x-ratelimit-remaining": remaining.to_string(),
        "x-ratelimit-reset": "4000000000",
    })
}

#[tokio::test]
async fn a_used_up_quota_stops_every_request() -> Test {
    let fake = Fake::new()?;
    fake.routes(json!([{ "when": ["graphql"], "headers": quota(0),
        "body": { "errors": [{ "type": "RATE_LIMITED", "message": "API rate limit exceeded" }] } }]))?;
    let one = reference("o/r", 1);
    let first = fake.github.pull_request(&one).await;
    let Err(first @ Error::RateLimit { .. }) = first else {
        panic!("{first:?}");
    };
    assert_eq!(first.retry_at(), Some(4_000_000_000_000));
    assert!(!first.ends_watch());
    let second = interactive(fake.github.pull_request(&one)).await;
    assert!(matches!(second, Err(Error::Paused { .. })), "{second:?}");
    assert_eq!(fake.calls().len(), 1);
    Ok(())
}

#[tokio::test]
async fn the_last_tenth_of_the_quota_is_kept_for_people() -> Test {
    let fake = Fake::new()?;
    let body = json!({ "data": { "r0": { "pullRequest": pull(1, "feature", "aaaaaaa") } } });
    fake.routes(json!([{ "when": ["graphql"], "headers": quota(400), "body": body }]))?;
    let one = reference("o/r", 1);
    fake.github.pull_request(&one).await?;
    let background = fake.github.pull_request(&one).await;
    assert!(
        matches!(background, Err(Error::Paused { .. })),
        "{background:?}"
    );
    interactive(fake.github.pull_request(&one)).await?;
    assert_eq!(fake.calls().len(), 2);
    Ok(())
}

#[tokio::test]
async fn merged_between_two_sweeps() -> Test {
    let fake = Fake::new()?;
    let mut merged = pull(1, "feature", "aaaaaaa");
    fake.world(json!({ "o/r": { "1": merged.clone() } }))?;
    let one = reference("o/r", 1);
    let before = fake.github.pull_request(&one).await?;
    assert_eq!(before.state, State::Open);

    merged["state"] = json!("MERGED");
    merged["mergedAt"] = json!("2026-01-02T00:00:00Z");
    merged["mergedBy"] = json!({ "login": "octo" });
    merged["mergeCommit"] = json!({ "oid": "0123456789abcdef" });
    fake.world(json!({ "o/r": { "1": merged } }))?;
    let after = fake.github.pull_request(&one).await?;
    assert_eq!(after.state, State::Merged);
    assert_ne!(after.fingerprint, before.fingerprint);
    let wake = end_message(
        after.number,
        &after.url,
        after.state == State::Merged,
        &after.base_branch,
        after.merged_by.as_deref(),
        after.merge_commit_sha.as_deref(),
    );
    assert!(wake.text.contains("merged"), "{}", wake.text);
    assert!(wake.text.contains("octo"), "{}", wake.text);
    // Everything a sweep needs to end the watch came with the batch.
    assert_eq!(fake.calls().len(), 2);
    Ok(())
}

#[tokio::test]
async fn a_restart_does_not_wake_again() -> Test {
    let fake = Fake::new()?;
    let comment = json!({ "id": "c1", "author": { "login": "reviewer" }, "body": "Please rename it.",
        "createdAt": "2026-01-02T00:00:00Z", "lastEditedAt": null, "url": null, "isMinimized": false });
    let failed = vec![check_run("test", "COMPLETED", Some("FAILURE"))];
    fake.routes(detail_routes(failed, vec![comment]))?;
    let one = reference("o/r", 1);
    let now = 1_770_000_000_000;

    let detail = fake.github.detail(&one).await?;
    let remarks = fake.github.remarks(&one).await?;
    let report = evaluate(&watch(), &detail.reading(), Some(&remarks), now);
    let kinds: Vec<&str> = report.changes.iter().map(kind).collect();
    assert_eq!(kinds, ["checks-failed", "remarks"]);
    let stored = serde_json::to_string(&report.next)?;

    let github = fake.restarted();
    let detail = github.detail(&one).await?;
    let remarks = github.remarks(&one).await?;
    let kept: WatchState = serde_json::from_str(&stored)?;
    let report = evaluate(&kept, &detail.reading(), Some(&remarks), now + 120_000);
    assert_eq!(report.changes, []);
    Ok(())
}

#[tokio::test]
async fn unfinished_runs_are_shown_and_asked_for_conditionally() -> Test {
    let fake = Fake::new()?;
    let passed = vec![check_run("test", "COMPLETED", Some("SUCCESS"))];
    fake.routes(detail_routes(passed, Vec::new()))?;
    for _ in 0..2 {
        let detail = fake.github.detail(&reference("o/r", 1)).await?;
        let checks: Vec<(&str, CheckStatus)> = detail
            .checks
            .iter()
            .map(|check| (check.name.as_str(), check.status))
            .collect();
        assert_eq!(
            checks,
            [
                ("test", CheckStatus::Success),
                ("Nightly", CheckStatus::Pending)
            ]
        );
    }
    assert_eq!(fake.count("if-none-match: \"runs-1\""), 1);
    Ok(())
}

#[tokio::test]
async fn a_token_that_may_not_read_checks_gets_the_overall_state() -> Test {
    let fake = Fake::new()?;
    let mut node = pull(1, "feature", "aaaaaaa");
    node["state"] = json!("CLOSED");
    node["page"] =
        json!({ "nodes": [{ "commit": { "statusCheckRollup": { "state": "FAILURE" } } }] });
    let data = json!({ "repository": { "pullRequest": node } });
    fake.routes(json!([
        { "when": ["\"detailed\":true"], "body": { "data": data, "errors": [{
            "type": "FORBIDDEN", "message": "Resource not accessible by personal access token",
            "path": ["repository", "pullRequest", "page", "nodes", 0, "commit", "statusCheckRollup", "contexts"],
        }] } },
        { "when": ["\"detailed\":false"], "body": { "data": data } },
    ]))?;
    let detail = fake.github.detail(&reference("o/r", 1)).await?;
    assert_eq!(detail.checks.len(), 1);
    assert_eq!(detail.checks[0].name, "Overall check status");
    assert_eq!(detail.checks[0].status, CheckStatus::Failure);
    Ok(())
}
