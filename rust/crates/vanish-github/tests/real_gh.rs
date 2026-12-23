//! The queries against the real GitHub through the user's own `gh`: reads of public pull
//! requests only. `REAL_PULLS=owner/name#1,owner/name#2 cargo test -p vanish-github --test real_gh
//! -- --ignored --nocapture`

use vanish_github::pull::PullRef;
use vanish_github::{GhProgram, GitHub};

#[tokio::test]
#[ignore = "asks GitHub, with the user's gh"]
async fn public_pull_requests_can_be_read() {
    let named = std::env::var("REAL_PULLS").expect("REAL_PULLS");
    let refs: Vec<PullRef> = named
        .split(',')
        .map(|one| {
            let (repository, number) = one.split_once('#').expect("owner/name#number");
            PullRef::new("github.com", repository, number.parse().expect("a number"))
        })
        .collect();
    let github = GitHub::new(GhProgram::default());

    for (reference, found) in refs.iter().zip(github.pull_requests(&refs).await) {
        let found = found.expect("the batch answers");
        assert_eq!(found.number, reference.number);
        assert!(!found.title.is_empty() && found.head_sha.is_some());

        let detail = github.detail(reference).await.expect("the detail");
        assert_eq!(detail.pull_request.state, found.state);
        assert_eq!(detail.pull_request.head_sha, found.head_sha);
        assert!(detail.viewer.is_some());

        let remarks = github.remarks(reference).await.expect("the remarks");
        println!(
            "#{} {:?} merge {:?} review {:?} checks {:?} ({} read, {} placeholders) remarks {}",
            found.number,
            found.state,
            found.mergeability,
            found.review_decision,
            found.checks_state,
            detail.checks.len(),
            detail
                .checks
                .iter()
                .filter(|check| check.placeholder == Some(true))
                .count(),
            remarks.len(),
        );
    }
}
