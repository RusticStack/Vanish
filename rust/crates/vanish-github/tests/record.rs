//! The reads behind the common screens against a public repository. Replayed from
//! `fixtures/recorded.jsonl`; `--ignored` records that file again with the real `gh`.

mod common;

use std::path::Path;

use common::{Fake, Test, gh_program, project, reference};
use vanish_git::Git;
use vanish_github::GitHub;
use vanish_github::issue::{IssueListInput, IssueRef, IssueScope, Issues};
use vanish_github::pr::api::PullApi;
use vanish_github::pr::reads::ListInput;
use vanish_github::pr::service::PullRequests;

const REPOSITORY: &str = "cli/cli";
const NUMBER: u64 = 15233;
const ISSUE: &str = "15423";

/// Requests of one screen, by name.
type Counts = Vec<(&'static str, usize)>;

async fn screens(fake: &Fake) -> Result<Counts, Box<dyn std::error::Error>> {
    let pulls = PullRequests::new(PullApi::new(fake.github.clone()), Git::default());
    pulls.set_projects(vec![project(fake.dir.path(), REPOSITORY)]);
    let issues = Issues::new(fake.github.clone());
    issues.set_projects(vec![project(fake.dir.path(), REPOSITORY)]);
    let at = IssueScope {
        project_id: "p".into(),
        host: None,
        scope: REPOSITORY.into(),
    };
    let issue = IssueRef {
        at: at.clone(),
        key: ISSUE.into(),
    };
    let pull = reference(REPOSITORY, NUMBER);
    let mut counts = Counts::new();
    let mut step = |name| {
        counts.push((name, fake.calls().len()));
        fake.forget();
    };

    let list = ListInput {
        limit: Some(10),
        ..ListInput::default()
    };
    pulls.list(&list).await?;
    step("pull request list");
    pulls.list(&list).await?;
    step("pull request list again");
    let detail = pulls.detail(&pull, false).await?;
    assert_eq!(detail.number, NUMBER);
    step("pull request page");
    pulls.activity(&pull, false).await?;
    step("its activity");
    pulls.diff(&pull, None, None, None).await?;
    step("its diff");
    pulls.detail(&pull, false).await?;
    pulls.activity(&pull, false).await?;
    pulls.diff(&pull, None, None, None).await?;
    step("the same page again");

    let open = IssueListInput {
        state: "open".into(),
        limit: Some(10),
        ..IssueListInput::default()
    };
    let listed = issues.list(&open).await?;
    assert!(listed.errors.is_empty(), "{:?}", listed.errors);
    step("issue list");
    issues.detail(&issue, false).await?;
    step("issue page");
    issues.templates(&at).await?;
    step("issue templates");
    Ok(counts)
}

fn fixtures() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/recorded.jsonl")
}

#[tokio::test]
#[ignore = "talks to github.com"]
async fn record() -> Test {
    let dir = tempfile::tempdir()?;
    let github = GitHub::new(gh_program(dir.path(), vec![("FAKE_GH_REAL", "gh".into())]));
    let fake = Fake { dir, github };
    println!("{:?}", screens(&fake).await?);
    std::fs::copy(fake.dir.path().join("recorded.jsonl"), fixtures())?;
    Ok(())
}

#[tokio::test]
async fn counts_the_requests_of_common_screens() -> Test {
    let dir = tempfile::tempdir()?;
    std::fs::copy(fixtures(), dir.path().join("recorded.jsonl"))?;
    let github = GitHub::new(gh_program(dir.path(), Vec::new()));
    let fake = Fake { dir, github };
    let started = std::time::Instant::now();
    let counts = screens(&fake).await?;
    println!("{counts:#?} in {:?}", started.elapsed());
    // The real repository answers everything; a change here is a change in what a screen costs.
    assert!(counts.iter().all(|(_, count)| *count < 20), "{counts:?}");
    assert_eq!(counts[1].1, 0, "a repeated list is held");
    assert_eq!(counts[5].1, 0, "a reopened page is held");
    Ok(())
}
