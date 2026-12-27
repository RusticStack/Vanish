//! What recordings cannot show: cancellation, timeouts and concurrency.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step fails the test"
)]

mod support;

use std::path::Path;
use std::time::{Duration, Instant};

use support::{git, init, run, snapshot, try_run, write};
use vanish_git::VcsError;
use vanish_git::checkpoint::{CaptureInput, Checkpoints, PrepareObjects};

const REF: &str = "refs/vanish/orchestration-v2/checkpoints/thread/turn/1";

fn input(cwd: &Path, reference: &str) -> CaptureInput {
    CaptureInput {
        cwd: cwd.to_path_buf(),
        checkpoint_ref: reference.to_owned(),
        ..CaptureInput::default()
    }
}

/// A repository where staging `file.slow` runs `clean`.
fn slow_repository(root: &Path, clean: &str) {
    init(root, &[("a.txt", "a\n")]);
    run(root, &["config", "filter.slow.clean", clean]);
    run(root, &["config", "filter.slow.required", "true"]);
    write(root, ".gitattributes", "*.slow filter=slow\n");
    write(root, "file.slow", "slow\n");
}

/// The repository's state without the folder capture keeps its own index in.
fn state(root: &Path) -> String {
    snapshot(root).replace("\"vanish-checkpoint-indexes\", ", "")
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "checkpoints are off by default"]
async fn a_cancelled_capture_changes_nothing_and_can_be_retried() {
    let temp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(temp.path()).unwrap();
    slow_repository(&root, "mkdir .git/started; sleep 20; cat");
    let checkpoints = Checkpoints::new(git());
    let before = state(&root);

    let capture = tokio::spawn({
        let (checkpoints, input) = (checkpoints.clone(), input(&root, REF));
        async move { checkpoints.capture(input, None).await }
    });
    let started = root.join(".git/started");
    let deadline = Instant::now() + Duration::from_secs(20);
    while !started.exists() {
        assert!(Instant::now() < deadline, "staging never started");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    capture.abort();
    // Killing Git and removing the scratch files happens after the caller is gone.
    let expected = before.replace("\"refs\"]", "\"refs\", \"started\"]");
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut after = state(&root);
    // The walk skips .git, so only its listing shows the marker the filter left.
    while after != expected && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
        after = state(&root);
    }
    assert_eq!(after, expected);

    run(&root, &["config", "filter.slow.clean", "cat"]);
    checkpoints.capture(input(&root, REF), None).await.unwrap();
    assert_eq!(run(&root, &["show", &format!("{REF}:file.slow")]), "slow\n");
}

/// Takes as long as the thirty-second staging timeout.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "checkpoints are off by default"]
async fn a_timed_out_first_capture_prepares_blobs_without_publishing_a_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(temp.path()).unwrap();
    slow_repository(
        &root,
        "if mkdir .git/slept 2>/dev/null; then sleep 45; fi; cat",
    );
    let checkpoints = Checkpoints::new(git());
    let mut job: Option<PrepareObjects> = None;

    let error = checkpoints
        .capture(input(&root, REF), Some(&mut |found| job = Some(found)))
        .await
        .unwrap_err();
    assert!(matches!(error, VcsError::Timeout { .. }), "{error}");
    assert!(!try_run(&root, &["rev-parse", "--verify", "-q", REF]).0);
    let blob = run(&root, &["hash-object", "--no-filters", "file.slow"]);
    let blob = blob.trim();
    assert!(!try_run(&root, &["cat-file", "-e", blob]).0);

    let job = job.expect("a timed-out staging leaves work to run");
    checkpoints.prepare_objects(job).await.unwrap();
    assert!(try_run(&root, &["cat-file", "-e", blob]).0);
    assert!(!try_run(&root, &["rev-parse", "--verify", "-q", REF]).0);
    checkpoints.capture(input(&root, REF), None).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "checkpoints are off by default"]
async fn concurrent_captures_record_the_same_tree() {
    let temp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(temp.path()).unwrap();
    init(&root, &[("a.txt", "a\n"), ("b.txt", "b\n")]);
    write(&root, "a.txt", "changed\n");
    write(&root, "new.txt", "new\n");
    let checkpoints = Checkpoints::new(git());
    let refs: Vec<String> = (1..=6)
        .map(|turn| format!("refs/vanish/test/{turn}"))
        .collect();
    let captures: Vec<_> = refs
        .iter()
        .map(|reference| {
            let (checkpoints, input) = (checkpoints.clone(), input(&root, reference));
            tokio::spawn(async move { checkpoints.capture(input, None).await })
        })
        .collect();
    for capture in captures {
        capture.await.unwrap().unwrap();
    }
    let tree = |reference: &str| run(&root, &["rev-parse", &format!("{reference}^{{tree}}")]);
    for reference in &refs[1..] {
        assert_eq!(tree(reference), tree(&refs[0]));
    }
}
