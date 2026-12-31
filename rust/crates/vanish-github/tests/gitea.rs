//! Both accounts, the CLI and its server are invented.
mod common;

use std::collections::HashSet;
use std::fs;

use common::{Fake, Test};
use vanish_github::Providers;
use vanish_github::model::{CheckStatus, ChecksState, CommentKind, ReviewDecision};
use vanish_github::pull::PullRef;
use vanish_github::{Error, GhProgram, Gitea};

const ONE: &str = "https://git.example:3080/Code";
const TWO: &str = "https://git.example:3080/code";

#[tokio::test]
async fn active_references_read_checks_without_a_list_even_off_the_first_page() -> Test {
    let fake = Fake::new()?;
    let gt = fake.gitea();
    assert!(gt.signed_in(ONE).await);
    let providers = Providers::new(fake.github.clone(), gt);
    for (first, count) in [(1, 1), (1, 10), (99, 1)] {
        let refs: Vec<_> = (first..first + count)
            .map(|id| PullRef::new(ONE, "o/r", id))
            .collect();
        let checks = refs.iter().cloned().collect();
        let before = fake.count("gt pr ");
        let rows = providers.states(&refs, &HashSet::new(), &checks).await;
        assert_eq!(rows.len(), refs.len());
        for (reference, result) in refs.iter().zip(rows) {
            let row = result?;
            assert_eq!(row.pull.number, reference.number);
            assert!(row.pull.checks_state.is_some());
            assert_eq!(row.pull.review_decision, Some(ReviewDecision::Approved));
            assert!(row.detail.is_some());
        }
        assert_eq!(fake.count("gt pr ") - before, refs.len() * 2);
    }
    assert_eq!(fake.count("gt pr list "), 0);
    Ok(())
}

#[tokio::test]
async fn comments_are_bounded_without_losing_status_or_accepting_mixed_heads() -> Test {
    let fake = Fake::new()?;
    let providers = Providers::new(fake.github.clone(), fake.gitea());
    let reference = PullRef::new(ONE, "o/r", 1);
    let folder = fake.dir.path();
    fs::write(folder.join("feature"), "aaaaaaa")?;
    fs::write(folder.join("changed-head"), "")?;
    assert!(providers.detail(&reference).await.is_err());
    fs::remove_file(folder.join("changed-head"))?;
    fs::write(folder.join("many-comments"), "")?;
    let remarks = providers.remarks(&reference).await?;
    assert_eq!(remarks.len(), 502);
    assert_eq!(fake.count("gt pr comment list "), 11);

    fs::write(folder.join("overflow"), "")?;
    let watched = HashSet::from([reference.clone()]);
    let results = providers
        .states(std::slice::from_ref(&reference), &watched, &watched)
        .await;
    let read = results.into_iter().next().ok_or("no status")??;
    assert_eq!(read.pull.checks_state, Some(ChecksState::Pending));
    assert_eq!(read.pull.head_sha.as_deref(), Some("aaaaaaa"));
    assert!(read.pull.remarks.is_empty());
    assert!(read.remarks.is_some_and(|remarks| remarks.is_err()));
    assert_eq!(fake.count("gt pr comment list "), 22);
    Ok(())
}

#[tokio::test]
async fn one_batch_per_repo_and_extra_reads_only_for_a_watched_pull() -> Test {
    let fake = Fake::new()?;
    let gt = fake.gitea();
    assert!(fake.calls().is_empty());
    let discovery = gt.discover().await;
    assert_eq!(discovery.version.as_deref(), Some("gt version 2.3.0"));
    assert_eq!(
        discovery
            .accounts
            .iter()
            .filter(|a| a.user.is_some())
            .count(),
        2
    );
    assert!(!format!("{discovery:?}").contains("hidden-test-secret"));
    let providers = Providers::new(fake.github.clone(), gt);
    let first = PullRef::new(ONE, "o/r", 1);
    let second = PullRef::new(ONE, "o/r", 2);
    let third = PullRef::new(TWO, "o/r", 1);
    let refs = [first.clone(), second.clone(), third.clone()];
    let results = providers
        .states(&refs, &HashSet::new(), &HashSet::new())
        .await;
    assert_eq!(results.len(), 3);
    for (row, expected) in results.into_iter().zip(&refs) {
        let read = row?;
        assert_eq!(read.pull.url, expected.url());
        assert_eq!(PullRef::from_url(&read.pull.url).as_ref(), Some(expected));
        assert!(read.detail.is_none());
    }
    assert_eq!(fake.count("gt pr list "), 2);
    assert_eq!(fake.count("gt pr view "), 0);
    assert_eq!(fake.count("gt pr checks "), 0);
    assert_eq!(fake.count("gt pr review "), 0);
    let watched = HashSet::from([first.clone()]);
    let rows = providers.states(&refs, &watched, &watched).await;
    let read = rows.into_iter().next().ok_or("no summary")??;
    assert_eq!(read.pull.remarks.len(), 3);
    assert_eq!(read.pull.remarks[2].kind, CommentKind::ReviewComment);
    assert_eq!(
        read.pull.remarks[1].review_state.as_deref(),
        Some("APPROVED")
    );
    assert_ne!(read.pull.remarks[0].id, read.pull.remarks[1].id);
    assert_eq!(read.pull.checks_state, Some(ChecksState::Pending));
    assert_eq!(read.pull.review_decision, Some(ReviewDecision::Approved));
    let detail = read.detail.ok_or("no detail")?;
    assert_eq!(detail.viewer.as_deref(), Some("local"));
    assert_eq!(detail.checks[0].status, CheckStatus::Pending);
    assert_eq!(detail.checks[0].url, None);
    assert_eq!(fake.count("gt pr checks "), 1);
    let failed = providers.detail(&second).await?;
    assert_eq!(failed.pull_request.checks_state, Some(ChecksState::Failing));
    assert_eq!(
        providers.detail(&third).await?.viewer.as_deref(),
        Some("guest")
    );
    assert_eq!(providers.subject(&third).await?.1, "A body");
    assert_eq!(fake.count("gt auth status "), 1);
    assert!(!format!("{detail:?}").contains("hidden-test-secret"));
    Ok(())
}

#[tokio::test]
async fn only_a_missing_cli_or_a_reliably_absent_account_ends_a_watch() -> Test {
    let fake = Fake::new()?;
    let absent = Gitea::new(GhProgram {
        program: fake.dir.path().join("not-installed"),
        env: Vec::new(),
    });
    let reference = PullRef::new(ONE, "o/r", 1);
    let failed = async |gt| {
        Providers::new(fake.github.clone(), gt)
            .pull_request(&reference)
            .await
            .err()
            .ok_or("the invented read must fail")
    };
    let missing = failed(absent).await?;
    assert!(matches!(missing, Error::GiteaCliMissing) && missing.ends_watch());
    let gt = fake.gitea();
    let folder = fake.dir.path();
    fs::write(folder.join("offline"), "")?;
    assert!(!failed(gt.clone()).await?.ends_watch());
    fs::write(folder.join("auth-failed"), "")?;
    assert!(gt.discover().await.failed);
    let error = failed(gt.clone()).await?;
    assert!(!error.ends_watch());
    assert!(!format!("{error:?}").contains("hidden-test-secret"));
    fs::remove_file(folder.join("auth-failed"))?;
    fs::write(folder.join("partial-status"), "")?;
    assert!(gt.discover().await.failed);
    assert!(!failed(gt.clone()).await?.ends_watch());
    fs::remove_file(folder.join("partial-status"))?;
    fs::write(folder.join("logout"), "")?;
    assert!(!gt.discover().await.failed);
    let signed_out = failed(gt).await?;
    assert!(matches!(signed_out, Error::GiteaNotSignedIn) && signed_out.ends_watch());
    assert_eq!(fake.count("gt pr view "), 1);
    Ok(())
}

#[tokio::test]
async fn unauthenticated_or_unknown_instances_never_get_a_request() -> Test {
    let fake = Fake::new()?;
    let gt = fake.gitea();
    let providers = Providers::new(fake.github.clone(), gt.clone());
    for host in [
        "https://unknown.example",
        "https://git.example:3080",
        "https://git.example:3080/CODE",
        "https://git.example:3081/Code",
        "http://git.example:3080/Code",
        "https://revoked.example",
    ] {
        let pull = PullRef::new(host, "o/r", 1);
        assert!(providers.subject(&pull).await.is_err());
        assert!(providers.pull_request(&pull).await.is_err());
    }
    assert!(
        providers
            .subject(&PullRef::new(ONE, "o/../r", 1))
            .await
            .is_err()
    );
    assert_eq!(fake.count(" --host "), 0);
    fs::write(fake.dir.path().join("logout"), "")?;
    let signed_out = gt.discover().await;
    assert!(!signed_out.failed && signed_out.version.is_some() && signed_out.accounts.is_empty());
    assert!(
        providers
            .subject(&PullRef::new(ONE, "o/r", 1))
            .await
            .is_err()
    );
    assert_eq!(fake.count(" --host "), 0);
    Ok(())
}
