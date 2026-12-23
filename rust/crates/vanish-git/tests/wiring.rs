//! The caches of different parts of the crate must agree on when refs moved.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step fails the test"
)]

mod support;

use std::time::Duration;

use support::{git, init, run};
use tokio_util::sync::CancellationToken;
use vanish_git::refs::ListRefsInput;
use vanish_git::status::Status;
use vanish_git::{DriverPaths, GitDriver};

#[tokio::test(flavor = "multi_thread")]
async fn a_branch_list_is_read_again_once_status_sees_refs_move() {
    let temp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(temp.path()).unwrap();
    let repo = root.join("repo");
    init(&repo, &[("a.txt", "a\n")]);
    let status = Status::new(git(), Box::new(|| Duration::ZERO));
    let driver = GitDriver::new(
        git(),
        DriverPaths {
            worktrees_dir: root.join("worktrees"),
            home_dir: root.clone(),
        },
    )
    .with_refs_generations(status.refs_generations().clone());
    let cancel = CancellationToken::new();
    let input = ListRefsInput {
        cwd: repo.clone(),
        ..ListRefsInput::default()
    };
    let names = |result: vanish_git::refs::ListRefsResult| {
        result.refs.into_iter().map(|r| r.name).collect::<Vec<_>>()
    };

    assert_eq!(
        names(driver.list_refs(&input, &cancel).await.unwrap()),
        ["main"]
    );
    // The first look counts as a change; list again so the cache is current.
    status.read_ref_snapshot(&repo, None, &cancel).await;
    assert_eq!(
        names(driver.list_refs(&input, &cancel).await.unwrap()),
        ["main"]
    );
    run(&repo, &["branch", "outside"]);
    // Still the snapshot until something notices.
    assert_eq!(
        names(driver.list_refs(&input, &cancel).await.unwrap()),
        ["main"]
    );
    status.read_ref_snapshot(&repo, None, &cancel).await;
    assert_eq!(
        names(driver.list_refs(&input, &cancel).await.unwrap()),
        ["main", "outside"]
    );
}
