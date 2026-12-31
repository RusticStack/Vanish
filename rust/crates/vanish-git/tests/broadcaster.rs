//! The broadcaster's behavior on real repositories.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "clippy.toml exempts test functions, not the helpers beside them"
)]

mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use support::{commit_all, git, init, run, write};
use tokio::sync::Notify;
use vanish_git::broadcaster::{Broadcaster, StatusSubscription};
use vanish_git::status::{
    AutoPull, ChangeRequest, ChangeRequestLookup, ChangeRequestState, FoundChangeRequest,
    SourceControlProviderInfo, Status, StatusError, StatusEvent, StatusHost, StatusWorkflow,
    SubscriptionInput,
};

/// Long enough for a slow machine; a passing test never waits it out.
const DEADLINE: Duration = Duration::from_secs(90);

#[derive(Default)]
struct Host {
    polled: Notify,
    lookups: AtomicUsize,
    pulls: AtomicUsize,
    busy: AtomicBool,
    measuring: AtomicBool,
    measured: Notify,
    auto_pull: AtomicBool,
    has_change_request: AtomicBool,
}

impl StatusHost for Host {
    async fn should_poll(&self, _: &Path) -> bool {
        self.polled.notify_waiters();
        true
    }

    async fn auto_pull_enabled(&self, _: &Path) -> bool {
        self.auto_pull.load(Ordering::SeqCst)
    }

    async fn source_control_provider(&self, _: &Path) -> Option<SourceControlProviderInfo> {
        None
    }

    async fn change_request(
        &self,
        _: &Path,
        lookup: ChangeRequestLookup<'_>,
    ) -> FoundChangeRequest {
        self.lookups.fetch_add(1, Ordering::SeqCst);
        let change_request =
            self.has_change_request
                .load(Ordering::SeqCst)
                .then(|| ChangeRequest {
                    number: 7,
                    title: "Seven".to_owned(),
                    url: "https://example.com/7".to_owned(),
                    base_ref: "main".to_owned(),
                    head_ref: lookup.branch.to_owned(),
                    state: ChangeRequestState::Open,
                    is_draft: None,
                    updated_at: None,
                });
        FoundChangeRequest {
            change_request,
            head_sha: None,
        }
    }

    async fn defer_auto_pull(&self) -> bool {
        if self.measuring.swap(false, Ordering::SeqCst) {
            self.measured.notified().await;
        }
        self.busy.load(Ordering::SeqCst)
    }

    async fn pull_if_clean(&self, cwd: &Path, _: &str) -> Result<AutoPull, StatusError> {
        self.pulls.fetch_add(1, Ordering::SeqCst);
        run(cwd, &["pull", "-q", "--ff-only"]);
        Ok(AutoPull::Pulled)
    }
}

struct Fixture {
    _temporary: tempfile::TempDir,
    root: PathBuf,
    host: Arc<Host>,
    broadcaster: Broadcaster<Host>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.broadcaster.shutdown();
        self.broadcaster.workflow().status().shutdown();
    }
}

impl Fixture {
    /// `repo` cloned from the bare `origin.git`. A zero interval never fetches.
    fn new(interval: Duration) -> Self {
        Self::with_interval(Box::new(move || interval))
    }

    fn with_interval(interval: vanish_git::status::FetchInterval) -> Self {
        let temporary = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(temporary.path()).unwrap();
        init(&root.join("seed"), &[("a.txt", "one\n")]);
        run(&root, &["clone", "-q", "--bare", "seed", "origin.git"]);
        run(&root, &["clone", "-q", "origin.git", "repo"]);
        let host = Arc::new(Host::default());
        let status = Status::new(git(), interval);
        let broadcaster = Broadcaster::new(StatusWorkflow::new(status, Arc::clone(&host)));
        Self {
            _temporary: temporary,
            root,
            host,
            broadcaster,
        }
    }

    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    fn cwd(&self) -> String {
        self.repo().to_string_lossy().into_owned()
    }

    fn input(&self, include_remote: bool, omit_files: bool) -> SubscriptionInput {
        SubscriptionInput {
            cwd: self.cwd(),
            include_remote: Some(include_remote),
            omit_working_tree_files: Some(omit_files),
        }
    }

    async fn subscribe(&self, include_remote: bool) -> StatusSubscription<Host> {
        self.broadcaster
            .stream_status(&self.input(include_remote, false))
            .await
            .unwrap()
    }

    fn push_elsewhere(&self) {
        let other = self.root.join("other");
        run(&self.root, &["clone", "-q", "origin.git", "other"]);
        write(&other, "theirs.txt", "theirs\n");
        commit_all(&other, "theirs");
        run(&other, &["push", "-q", "origin", "main"]);
    }
}

async fn until(
    subscription: &mut StatusSubscription<Host>,
    what: &str,
    wanted: impl Fn(&StatusEvent) -> bool,
) -> StatusEvent {
    let mut seen = Vec::new();
    let found = tokio::time::timeout(DEADLINE, async {
        loop {
            let event = subscription.next().await.expect("the stream ended");
            if wanted(&event) {
                return event;
            }
            seen.push(event);
        }
    })
    .await;
    found.unwrap_or_else(|_| panic!("no {what}; saw {seen:#?}"))
}

fn local_on(event: &StatusEvent, branch: &str) -> bool {
    matches!(event, StatusEvent::LocalUpdated { local } if local.ref_name.as_deref() == Some(branch))
}

fn snapshot_of(event: StatusEvent) -> Arc<vanish_git::status::LocalStatus> {
    match event {
        StatusEvent::Snapshot { local, .. } => local,
        other => panic!("expected a snapshot, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn streams_a_snapshot_then_the_changes_of_each_refresh() {
    let fixture = Fixture::new(Duration::ZERO);
    let mut full = fixture.subscribe(true).await;
    let mut compact = fixture
        .broadcaster
        .stream_status(&fixture.input(false, true))
        .await
        .unwrap();
    let first = snapshot_of(full.next().await.unwrap());
    assert!(!first.has_working_tree_changes);
    snapshot_of(compact.next().await.unwrap());

    write(&fixture.repo(), "a.txt", "one\ntwo\n");
    let local = fixture
        .broadcaster
        .refresh_local_status(&fixture.cwd())
        .await
        .unwrap();
    assert_eq!(local.working_tree.files.len(), 1);

    let changed = |event: &StatusEvent| matches!(event, StatusEvent::LocalUpdated { local } if local.has_working_tree_changes);
    let StatusEvent::LocalUpdated { local } = until(&mut full, "change", changed).await else {
        unreachable!()
    };
    assert_eq!(local.working_tree.files[0].path, "a.txt");
    assert!(local.working_tree.files_omitted.is_none());
    let StatusEvent::LocalUpdated { local } = until(&mut compact, "change", changed).await else {
        unreachable!()
    };
    assert!(local.working_tree.files.is_empty());
    assert_eq!(local.working_tree.files_omitted, Some(true));
    assert_eq!(local.working_tree.file_count, Some(1));
    assert_eq!(
        local.working_tree.files_digest.as_ref().map(String::len),
        Some(32)
    );
    assert_eq!(local.working_tree.insertions, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn reads_changes_totals_only_while_a_subscriber_shows_them() {
    let fixture = Fixture::new(Duration::ZERO);
    let mut passive = fixture.subscribe(false).await;
    assert!(
        snapshot_of(passive.next().await.unwrap())
            .branch_changes
            .is_none()
    );
    let mut detailed = fixture.subscribe(true).await;
    assert!(
        snapshot_of(detailed.next().await.unwrap())
            .branch_changes
            .is_some()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_checkout_and_commit_publish_without_a_poll() {
    let fixture = Fixture::new(Duration::ZERO);
    let mut status = fixture.subscribe(true).await;

    run(&fixture.repo(), &["checkout", "-q", "-b", "topic"]);
    until(&mut status, "local status of topic", |e| {
        local_on(e, "topic")
    })
    .await;

    write(&fixture.repo(), "b.txt", "bee\n");
    commit_all(&fixture.repo(), "bee");
    until(&mut status, "totals after a commit", |event| {
        matches!(event, StatusEvent::LocalUpdated { local }
            if !local.has_working_tree_changes
                && local.branch_changes.as_ref().is_some_and(|c| c.insertions == 1))
    })
    .await;

    // A soft reset moves only the branch ref; the change shows as uncommitted again.
    run(&fixture.repo(), &["reset", "-q", "--soft", "HEAD~1"]);
    until(&mut status, "a soft reset", |event| {
        matches!(event, StatusEvent::LocalUpdated { local } if local.has_working_tree_changes)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_directory_initialized_later_is_published() {
    let fixture = Fixture::new(Duration::ZERO);
    let plain = fixture.root.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let cwd = plain.to_string_lossy().into_owned();
    let input = SubscriptionInput {
        cwd,
        ..fixture.input(false, false)
    };
    let mut status = fixture.broadcaster.stream_status(&input).await.unwrap();
    assert!(!snapshot_of(status.next().await.unwrap()).is_repo);
    run(&plain, &["init", "-q"]);
    until(&mut status, "the new repository", |event| {
        local_on(event, "main")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_checkout_publishes_the_new_branch_before_returning() {
    let fixture = Fixture::new(Duration::ZERO);
    let mut status = fixture.subscribe(true).await;
    run(&fixture.repo(), &["checkout", "-q", "-b", "next"]);
    fixture
        .broadcaster
        .refresh_after_checkout(&fixture.cwd())
        .await;
    let published = until(&mut status, "local status of next", |event| {
        local_on(event, "next")
    });
    // Everything published by now is there without a wait.
    let published = tokio::time::timeout(Duration::ZERO, published).await;
    assert!(published.is_ok(), "not published yet");
}

#[tokio::test]
async fn disabled_fetch_reads_the_initial_remote_then_stays_asleep() {
    let reads = Arc::new(AtomicUsize::new(0));
    let enabled = Arc::new(AtomicBool::new(false));
    let fixture = Fixture::with_interval(Box::new({
        let reads = Arc::clone(&reads);
        let enabled = Arc::clone(&enabled);
        move || {
            reads.fetch_add(1, Ordering::SeqCst);
            if enabled.load(Ordering::SeqCst) {
                Duration::from_secs(30)
            } else {
                Duration::ZERO
            }
        }
    }));
    let mut watching = fixture.subscribe(true).await;
    until(&mut watching, "the first remote", |event| {
        matches!(event, StatusEvent::RemoteUpdated { remote: Some(r) } if r.behind_count == 0)
    })
    .await;

    tokio::time::pause();
    reads.store(0, Ordering::SeqCst);
    let hour = Duration::from_secs(3601);
    assert!(
        tokio::time::timeout(hour, fixture.host.polled.notified())
            .await
            .is_err()
    );
    assert_eq!(reads.load(Ordering::SeqCst), 0);

    tokio::time::resume();
    drop(watching);
    fixture.push_elsewhere();
    let other = SubscriptionInput {
        cwd: fixture.root.join("other").to_string_lossy().into_owned(),
        ..fixture.input(true, false)
    };
    let mut switched = fixture.broadcaster.stream_status(&other).await.unwrap();
    until(&mut switched, "the other checkout", |event| {
        matches!(event, StatusEvent::RemoteUpdated { remote: Some(_) })
    })
    .await;
    drop(switched);
    let mut watching = fixture.subscribe(true).await;
    assert!(
        matches!(watching.next().await, Some(StatusEvent::Snapshot { remote: Some(r), .. }) if r.behind_count == 0)
    );

    tokio::time::pause();
    assert!(
        tokio::time::timeout(hour, fixture.host.polled.notified())
            .await
            .is_err()
    );
    let poll = fixture.host.polled.notified();
    enabled.store(true, Ordering::SeqCst);
    fixture.broadcaster.settings_changed();
    tokio::time::timeout(Duration::from_secs(1), poll)
        .await
        .expect("the fetch is already due");
    tokio::time::resume();
    until(&mut watching, "a fetch after changing settings", |event| {
        matches!(event, StatusEvent::RemoteUpdated { remote: Some(r) } if r.behind_count == 1)
    }).await;
}

#[tokio::test]
async fn polls_the_remote_only_while_a_subscriber_takes_it() {
    let fixture = Fixture::new(Duration::from_secs(1));
    let mut passive = fixture.subscribe(false).await;
    passive.next().await.unwrap();
    let mut watching = fixture.subscribe(true).await;
    until(&mut watching, "the first remote", |event| {
        matches!(event, StatusEvent::RemoteUpdated { remote: Some(_) })
    })
    .await;

    fixture.push_elsewhere();
    // Jump past the upstream cache lifetime. Run Git itself against real deadlines.
    let polled = fixture.host.polled.notified();
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(30)).await;
    tokio::time::resume();
    tokio::time::timeout(DEADLINE, polled)
        .await
        .expect("no scheduled remote poll");
    let behind = |event: &StatusEvent| matches!(event, StatusEvent::RemoteUpdated { remote: Some(r) } if r.behind_count == 1);
    until(&mut watching, "behind", behind).await;
    // Passive observers receive what the poll found.
    until(&mut passive, "behind", behind).await;

    drop(watching);
    tokio::time::pause();
    assert!(
        tokio::time::timeout(DEADLINE, fixture.host.polled.notified())
            .await
            .is_err(),
        "a passive subscriber kept the remote poller running"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_enabled_clean_default_branch_is_pulled_when_behind() {
    let fixture = Fixture::new(Duration::from_secs(1));
    fixture.host.auto_pull.store(true, Ordering::SeqCst);
    fixture.push_elsewhere();
    // A refresh waits only five seconds for its fetch, which a loaded machine can exceed.
    fixture
        .broadcaster
        .workflow()
        .status()
        .refresh_upstream(&fixture.repo(), true, &Default::default())
        .await;
    let refreshed = fixture
        .broadcaster
        .refresh_status(&fixture.cwd(), false)
        .await
        .unwrap();
    assert_eq!(fixture.host.pulls.load(Ordering::SeqCst), 1);
    assert_eq!(refreshed.status.remote.behind_count, 0);
    assert!(fixture.repo().join("theirs.txt").is_file());
}

#[tokio::test]
async fn pressure_leaves_incoming_commits_visible_and_the_next_poll_can_pull() {
    let fixture = Fixture::new(Duration::from_secs(30));
    let host = &fixture.host;
    host.auto_pull.store(true, Ordering::SeqCst);
    host.busy.store(true, Ordering::SeqCst);
    host.measuring.store(true, Ordering::SeqCst);
    fixture.push_elsewhere();
    fixture
        .broadcaster
        .workflow()
        .status()
        .refresh_upstream(&fixture.repo(), true, &Default::default())
        .await;

    let mut watching = fixture.subscribe(true).await;
    until(&mut watching, "incoming commits before the pressure reading", |event| {
        matches!(event, StatusEvent::RemoteUpdated { remote: Some(r) } if r.behind_count == 1)
    }).await;
    host.measured.notify_one();
    let refreshed = fixture
        .broadcaster
        .refresh_status(&fixture.cwd(), false)
        .await
        .unwrap();
    assert_eq!(refreshed.status.remote.behind_count, 1);
    assert_eq!(host.pulls.load(Ordering::SeqCst), 0);
    assert!(!fixture.repo().join("theirs.txt").exists());

    host.busy.store(false, Ordering::SeqCst);
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(60)).await;
    tokio::time::resume();
    until(&mut watching, "the pull after recovery", |event| {
        matches!(event, StatusEvent::RemoteUpdated { remote: Some(r) } if r.behind_count == 0)
    }).await;
    assert_eq!(host.pulls.load(Ordering::SeqCst), 1);
    assert!(fixture.repo().join("theirs.txt").is_file());
}

#[tokio::test]
async fn pressure_defers_an_unwatched_checkout_but_allows_manual_pull() {
    let fixture = Fixture::new(Duration::from_secs(30));
    fixture.host.busy.store(true, Ordering::SeqCst);
    fixture.push_elsewhere();
    let repo = fixture.repo();
    run(&repo, &["fetch", "-q", "origin"]);
    assert_eq!(
        fixture
            .host
            .auto_pull_default_branch(&repo, "main")
            .await
            .unwrap(),
        AutoPull::Deferred
    );
    assert_eq!(fixture.host.pulls.load(Ordering::SeqCst), 0);
    let driver = vanish_git::GitDriver::new(
        git(),
        vanish_git::DriverPaths {
            home_dir: fixture.root.clone(),
            worktrees_dir: fixture.root.join("worktrees"),
        },
    );
    driver
        .pull_current_branch(&repo, &Default::default())
        .await
        .unwrap();
    assert!(repo.join("theirs.txt").is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_explicit_refresh_digests_the_refs_and_asks_for_the_pull_request() {
    let fixture = Fixture::new(Duration::ZERO);
    run(&fixture.repo(), &["checkout", "-q", "-b", "topic"]);
    let cwd = fixture.cwd();
    let before = fixture
        .broadcaster
        .refresh_status(&cwd, false)
        .await
        .unwrap();
    assert!(before.status.remote.pr.is_none());
    assert_eq!(before.refs_digest.as_ref().map(String::len), Some(32));

    fixture
        .host
        .has_change_request
        .store(true, Ordering::SeqCst);
    run(&fixture.repo(), &["branch", "another"]);
    let after = fixture
        .broadcaster
        .refresh_status(&cwd, false)
        .await
        .unwrap();
    assert_ne!(after.refs_digest, before.refs_digest);
    assert_eq!(after.status.remote.pr.map(|pr| pr.number), Some(7));
    let local_only = fixture
        .broadcaster
        .refresh_status(&cwd, true)
        .await
        .unwrap();
    assert_eq!(local_only.refs_digest, after.refs_digest);
    assert_eq!(local_only.status.remote.pr.map(|pr| pr.number), Some(7));
}

#[tokio::test(flavor = "multi_thread")]
async fn refreshes_requested_during_a_refresh_share_one_follow_up() {
    let fixture = Fixture::new(Duration::ZERO);
    let cwd = fixture.cwd();
    let refresh = || fixture.broadcaster.refresh_status(&cwd, false);
    let results = tokio::join!(refresh(), refresh(), refresh(), refresh(), refresh());
    assert!(results.0.is_ok() && results.4.is_ok());
    // One for the refresh that was running and one for the four that queued behind it.
    assert_eq!(fixture.host.lookups.load(Ordering::SeqCst), 2);
}
