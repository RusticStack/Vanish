//! The pull request of a thread's branch.
//!
//! Looked up when a thread gets another branch or worktree, when its run ends, and, for one
//! opened elsewhere, now and then while somebody has the app in front of them. Lookups wait for
//! each other, so that those of a moment are one request.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::task::JoinSet;
use tokio::time::Instant;
use vanish_contracts::{
    OrchestrationV2AppThread, OrchestrationV2Command, OrchestrationV2CommandThreadPullRequestLink,
    OrchestrationV2CommandThreadPullRequestSync,
    OrchestrationV2CommandThreadPullRequestSyncExpected,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, ProjectId, PullRequestState,
    ThreadId, ThreadLinkedPullRequest, ThreadPullRequestLinkSource, ThreadPullRequestSnapshot, lit,
};
use vanish_db::rusqlite::Connection;
use vanish_github::branches::BranchOf;
use vanish_github::model::State;
use vanish_github::pull::{PullRef, PullRequest};
use vanish_github::repo::is_gitea;
use vanish_github::source::BranchCheckout;

use super::due::millis;
use super::links::{self, pull_ref};
use super::{PullRequests, command_id, while_needed};
use crate::decide::pull_requests::{legacy_link, links_of};
use crate::decide::task_result::is_terminal_run;
use crate::decide::thread_state::is_subagent_lineage;
use crate::model::{DomainEvent, Error, ProjectRecord, Publication};
use crate::store::reads;
use crate::streams::Live;

/// The events of a run's end come within moments of each other.
const GATHER: Duration = Duration::from_millis(if cfg!(feature = "testing") { 0 } else { 500 });
/// Looks look for new pull requests this often.
const LOOK_EVERY: i64 = 60_000;
/// A branch without a pull request is looked up again after a twelfth of the time its threads
/// have rested, within these bounds.
const RECHECK_MIN: i64 = 30 * 60_000;
const RECHECK_MAX: i64 = 24 * 60 * 60_000;
/// So that one look does not start git for every branch there is.
const RECHECKS_PER_LOOK: usize = 8;

/// The threads that are neither settled nor archived and have a branch.
pub(super) const WITH_BRANCH: &str = "SELECT body FROM threads
  WHERE deleted_at IS NULL AND archived_at IS NULL AND settled_at IS NULL
    AND json_extract(body, '$.branch') IS NOT NULL";

/// What decides which pull request a thread's branch has.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Place {
    project: ProjectId,
    worktree: Option<String>,
    branch: Option<String>,
}

fn place(thread: &OrchestrationV2AppThread) -> Place {
    Place {
        project: thread.project_id.clone(),
        worktree: thread.worktree_path.clone(),
        branch: thread.branch.clone(),
    }
}

/// A view can be abandoned during gathering. A branch change or run end
/// still deserves its own lookup even after the chat closes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Demand {
    View,
    Branch,
    Refresh,
}

type Wanted = HashMap<ThreadId, Demand>;

/// What is known of earlier lookups. Lost at a restart, which only makes the next look ask.
#[derive(Default)]
struct Lookups {
    wanted: Wanted,
    places: HashMap<ThreadId, Place>,
    read_at: HashMap<Place, i64>,
    looked_at: Option<i64>,
}

impl Lookups {
    fn want(&mut self, thread_id: &ThreadId, refresh: bool) {
        let demand = self
            .wanted
            .entry(thread_id.clone())
            .or_insert(Demand::Branch);
        if refresh {
            *demand = Demand::Refresh;
        } else if *demand == Demand::View {
            *demand = Demand::Branch;
        }
    }

    fn opened(&mut self, thread_id: &ThreadId) {
        self.wanted.entry(thread_id.clone()).or_insert(Demand::View);
    }

    fn take(&mut self, live: &Live) -> Wanted {
        let mut wanted = std::mem::take(&mut self.wanted);
        wanted.retain(|id, reason| *reason != Demand::View || live.viewers(id) > 0);
        wanted
    }

    fn publication(&mut self, publication: &Publication) {
        for stored in &publication.events {
            match &stored.event {
                DomainEvent::ThreadCreated(event) => self.want(&event.thread_id, false),
                DomainEvent::ThreadArchived(event) => match event.r#type {
                    ThreadEvent::ThreadUnarchived => self.want(&event.thread_id, false),
                    ThreadEvent::ThreadUnsettled => self.want(&event.thread_id, true),
                    // A new title is no reason to look.
                    ThreadEvent::ThreadMetadataUpdated
                        if self.places.get(&event.thread_id) != Some(&place(&event.payload)) =>
                    {
                        self.want(&event.thread_id, false);
                    }
                    ThreadEvent::ThreadArchived | ThreadEvent::ThreadDeleted => {
                        self.places.remove(&event.thread_id);
                    }
                    _ => {}
                },
                DomainEvent::CheckpointCaptured(event) => self.want(&event.thread_id, true),
                DomainEvent::RunUpdated(event) if is_terminal_run(event.payload.status) => {
                    self.want(&event.thread_id, true);
                }
                _ => {}
            }
        }
    }

    /// Picks the branches to look up for somebody who came to look, the longest unread first.
    fn look(&mut self, threads: &[OrchestrationV2AppThread], now: i64) {
        let mut branches: HashMap<Place, (i64, Vec<&ThreadId>)> = HashMap::new();
        for thread in threads {
            // The state of an open one is read with the others.
            let open = thread.branch_pull_request.as_ref().and_then(Option::as_ref);
            let open = open.is_some_and(|reference| {
                reference
                    .snapshot
                    .as_ref()
                    .is_none_or(|snapshot| snapshot.state == PullRequestState::Open)
            });
            if !open && !is_subagent_lineage(&thread.lineage) {
                let branch = branches
                    .entry(place(thread))
                    .or_insert((i64::MIN, Vec::new()));
                branch.0 = branch.0.max(thread.updated_at.epoch_millis());
                branch.1.push(&thread.id);
            }
        }
        self.read_at.retain(|place, _| branches.contains_key(place));
        let mut due: Vec<_> = branches
            .into_iter()
            .filter_map(|(place, (active_at, threads))| {
                let every = ((now - active_at) / 12).clamp(RECHECK_MIN, RECHECK_MAX);
                let read_at = self.read_at.get(&place).copied();
                read_at
                    .is_none_or(|read_at| now - read_at >= every)
                    .then_some((read_at, std::cmp::Reverse(active_at), place, threads))
            })
            .collect();
        due.sort_by_key(|(read_at, active_at, ..)| (*read_at, *active_at));
        for (_, _, place, threads) in due.into_iter().take(RECHECKS_PER_LOOK) {
            // Before the lookup, so that one that keeps failing leaves room for others.
            self.read_at.insert(place, now);
            for thread_id in threads {
                self.want(thread_id, true);
            }
        }
    }
}

/// A thread to look up, as it was read.
struct Candidate {
    thread: OrchestrationV2AppThread,
    project: ProjectRecord,
    sequence: u64,
    demand: Demand,
    /// Its own checkouts of the project's tracked folders.
    folders: Vec<PathBuf>,
}

impl Candidate {
    fn wanted(&self, live: &Live) -> bool {
        self.demand != Demand::View || live.viewers(&self.thread.id) > 0
    }
}

type Checkouts = HashMap<(PathBuf, bool), Option<Arc<BranchCheckout>>>;

struct Lookup<'a> {
    candidate: &'a Candidate,
    checkout: Arc<BranchCheckout>,
    branch: String,
    folder: bool,
}

impl Lookup<'_> {
    fn wanted(&self, live: &Live) -> bool {
        self.candidate.wanted(live)
            && (!is_gitea(&self.checkout.repository.host)
                || wants_gitea(live, &self.candidate.thread))
    }
}

fn wants_gitea(live: &Live, thread: &OrchestrationV2AppThread) -> bool {
    live.viewers(&thread.id) > 0 || links::follows_gitea(thread)
}

fn candidate(
    conn: &Connection,
    thread_id: &ThreadId,
    demand: Demand,
) -> Result<Option<Candidate>, Error> {
    let Some(thread) = reads::thread(conn, thread_id)? else {
        return Ok(None);
    };
    if thread.deleted_at.is_some() || thread.archived_at.is_some() {
        return Ok(None);
    }
    let project = reads::project(conn, &thread.project_id)?;
    let Some(project) = project.filter(|project| project.deleted_at.is_none()) else {
        return Ok(None);
    };
    let mut folders: Vec<PathBuf> = Vec::new();
    if !project.tracked_folders.is_empty() {
        for scope in reads::checkpoint_scopes(conn, thread_id)? {
            // Anybody can move the project's own checkout to another branch at any time.
            let own = scope.repository_path.as_ref().is_some_and(|repository| {
                *repository != scope.cwd
                    && project
                        .tracked_folders
                        .iter()
                        .any(|folder| folder.path == *repository)
            });
            let cwd = PathBuf::from(scope.cwd);
            if own && !folders.contains(&cwd) {
                folders.push(cwd);
            }
        }
    }
    Ok(Some(Candidate {
        sequence: reads::latest_sequence(conn, Some(thread_id))?,
        thread,
        project,
        demand,
        folders,
    }))
}

fn with_branch(conn: &Connection) -> Result<Vec<OrchestrationV2AppThread>, Error> {
    links::threads(conn, WITH_BRANCH, [])
}

fn is_same(left: &ThreadLinkedPullRequest, right: &ThreadLinkedPullRequest) -> bool {
    left.project_id == right.project_id
        && left.repository.eq_ignore_ascii_case(&right.repository)
        && left.number == right.number
        && left.url == right.url
}

fn ended_before(pull: &PullRequest, thread: &OrchestrationV2AppThread) -> bool {
    let ended_at = match pull.state {
        State::Open => None,
        State::Merged => pull.merged_at.as_deref(),
        State::Closed => pull.closed_at.as_deref(),
    };
    millis(ended_at).is_some_and(|at| at < thread.created_at.epoch_millis())
}

/// A worktree can be gone while its folder is still there; git then works in the project.
async fn checkout_of(candidate: &Candidate) -> PathBuf {
    if let Some(worktree) = &candidate.thread.worktree_path {
        let worktree = Path::new(worktree);
        // What cannot be read counts as there.
        if tokio::fs::try_exists(worktree.join(".git"))
            .await
            .unwrap_or(true)
        {
            return worktree.to_owned();
        }
    }
    PathBuf::from(&candidate.project.workspace_root)
}

impl PullRequests {
    /// Looks up the pull requests of branches until the future is dropped.
    pub(super) async fn follow_branches(&self) -> Result<(), Error> {
        let mut published = self.env.store.subscribe();
        let mut looks = self.looks();
        let mut views = self.live.view_changes();
        let mut visible = HashSet::new();
        views.mark_changed();
        let mut lookups = Lookups::default();
        let mut job: JoinSet<Vec<(ThreadId, Place)>> = JoinSet::new();
        let mut start_at: Option<Instant> = None;
        loop {
            #[cfg(feature = "testing")]
            let asked = self.quiet.asked();
            loop {
                match published.try_recv() {
                    Ok(publication) => lookups.publication(&publication),
                    // What was missed is found by the next look.
                    Err(TryRecvError::Lagged(_)) => {}
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Closed) => return Ok(()),
                }
            }
            if views.has_changed().unwrap_or(false) {
                views.mark_unchanged();
                let open = self.live.open_threads();
                for id in open.difference(&visible) {
                    lookups.opened(id);
                }
                visible = open;
            }
            if looks.has_changed().unwrap_or(false) {
                looks.mark_unchanged();
                self.look_for_new(&mut lookups).await;
            }
            if lookups.wanted.is_empty() {
                #[cfg(feature = "testing")]
                if job.is_empty() {
                    self.quiet.branches.send_replace(asked);
                }
            } else if job.is_empty() {
                let at = *start_at.get_or_insert_with(|| Instant::now() + GATHER);
                if at <= Instant::now() {
                    start_at = None;
                    let this = self.clone();
                    let wanted = lookups.take(&self.live);
                    if wanted.is_empty() {
                        continue;
                    }
                    job.spawn(async move { this.find(wanted).await });
                }
            }
            let start = start_at.filter(|_| job.is_empty());
            tokio::select! {
                publication = published.recv() => match publication {
                    Ok(publication) => lookups.publication(&publication),
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => return Ok(()),
                },
                Some(found) = job.join_next() => match found {
                    Ok(found) => {
                        let now = self.now();
                        for (thread_id, place) in found {
                            lookups.read_at.insert(place.clone(), now);
                            lookups.places.insert(thread_id, place);
                        }
                    }
                    Err(error) => tracing::warn!(%error, "a branch lookup failed"),
                },
                Ok(()) = looks.changed() => looks.mark_changed(),
                Ok(()) = views.changed() => views.mark_changed(),
                () = self.branches_wake.notified() => {}
                () = async {
                    match start {
                        Some(at) => tokio::time::sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                } => {}
            }
        }
    }

    async fn look_for_new(&self, lookups: &mut Lookups) {
        let now = self.now();
        if lookups.looked_at.is_some_and(|at| now - at < LOOK_EVERY) {
            return;
        }
        lookups.looked_at = Some(now);
        match self.env.store.read(with_branch).await {
            Ok(threads) => lookups.look(&threads, now),
            Err(error) => tracing::warn!(%error, "the branches of the threads were not read"),
        }
    }

    /// Looks up the branch of a thread now, for a decision that depends on it.
    pub(crate) async fn look_up(&self, thread_id: &ThreadId) {
        self.find(HashMap::from([(thread_id.clone(), Demand::Refresh)]))
            .await;
    }

    /// The pull request of these threads' branches ended. A newer one may have taken its place,
    /// so its end is stored only when the branch still leads to it.
    pub(super) async fn find_successors(&self, threads: Vec<ThreadId>) {
        let wanted = threads
            .into_iter()
            .map(|id| (id, Demand::Refresh))
            .collect();
        let candidates = self.candidates(wanted).await;
        for candidate in &candidates {
            self.source.forget_branches(&checkout_of(candidate).await);
        }
        self.find_branches(&candidates).await;
    }

    /// Looks up the branches of these threads and stores what is new. Returns where it looked.
    async fn find(&self, wanted: Wanted) -> Vec<(ThreadId, Place)> {
        let candidates = self.candidates(wanted).await;
        self.find_branches(&candidates).await;
        self.find_in_folders(&candidates).await;
        candidates
            .into_iter()
            .filter(|candidate| candidate.wanted(&self.live))
            .map(|candidate| (candidate.thread.id.clone(), place(&candidate.thread)))
            .collect()
    }

    async fn candidates(&self, wanted: Wanted) -> Vec<Candidate> {
        let read = self.env.store.read(move |conn| {
            wanted
                .iter()
                .filter_map(|(id, demand)| candidate(conn, id, *demand).transpose())
                .collect::<Result<Vec<_>, _>>()
        });
        read.await.unwrap_or_else(|error| {
            tracing::warn!(%error, "the threads of a branch lookup were not read");
            Vec::new()
        })
    }

    /// Resolving an SSH address can itself run gt. The same checkout may
    /// be in this pass for a closed chat as well as an open one.
    async fn checkout(
        &self,
        cache: &mut Checkouts,
        candidate: &Candidate,
        cwd: &Path,
    ) -> Option<Arc<BranchCheckout>> {
        let enabled = wants_gitea(&self.live, &candidate.thread);
        let wanted = || {
            candidate.wanted(&self.live) && (!enabled || wants_gitea(&self.live, &candidate.thread))
        };
        if !wanted() {
            return None;
        }
        let entry = cache.entry((cwd.to_owned(), enabled));
        match entry {
            std::collections::hash_map::Entry::Occupied(slot) => slot.get().clone(),
            std::collections::hash_map::Entry::Vacant(slot) => {
                let source = if enabled {
                    self.source.clone()
                } else {
                    self.source.without_gitea()
                };
                let result = while_needed(&self.live, wanted, source.branch_checkout(cwd)).await?;
                let checkout = result.unwrap_or_else(|error| {
                    tracing::info!(%error, "a branch repository was not read");
                    None
                });
                slot.insert(checkout.map(Arc::new)).clone()
            }
        }
    }

    async fn find_branches(&self, candidates: &[Candidate]) {
        let mut checkouts = Checkouts::new();
        let mut lookups = Vec::new();
        for candidate in candidates
            .iter()
            .filter(|candidate| candidate.wanted(&self.live))
        {
            let Some(branch) = &candidate.thread.branch else {
                if candidate
                    .thread
                    .branch_pull_request
                    .as_ref()
                    .is_some_and(Option::is_some)
                {
                    self.save(candidate, None, None).await;
                }
                continue;
            };
            let root = Path::new(&candidate.project.workspace_root);
            let Some(project) = self.checkout(&mut checkouts, candidate, root).await else {
                continue;
            };
            let cwd = checkout_of(candidate).await;
            let checkout = if cwd == root {
                project
            } else {
                // A linked worktree can have its own effective URLs and tracking refs.
                let Some(local) = self.checkout(&mut checkouts, candidate, &cwd).await else {
                    continue;
                };
                if local.repository.host != project.repository.host
                    || !local
                        .repository
                        .name_with_owner()
                        .eq_ignore_ascii_case(&project.repository.name_with_owner())
                {
                    continue;
                }
                local
            };
            lookups.push(Lookup {
                candidate,
                checkout,
                branch: branch.clone(),
                folder: false,
            });
        }
        self.read_branches(&lookups).await;
    }

    async fn read_branches(&self, lookups: &[Lookup<'_>]) {
        let github_only = self.source.without_gitea();
        let mut linked = HashSet::new();
        for refresh in [true, false] {
            let (gitea, github): (Vec<_>, Vec<_>) = lookups
                .iter()
                .filter(|lookup| (lookup.candidate.demand == Demand::Refresh) == refresh)
                .partition(|lookup| is_gitea(&lookup.checkout.repository.host));
            for (source, mut batch) in [(&self.source, gitea), (&github_only, github)] {
                batch.retain(|lookup| lookup.wanted(&self.live));
                if batch.is_empty() {
                    continue;
                }
                let wanted: Vec<_> = batch
                    .iter()
                    .map(|lookup| BranchOf {
                        checkout: &lookup.checkout,
                        branch: &lookup.branch,
                    })
                    .collect();
                let interested = || batch.iter().any(|lookup| lookup.wanted(&self.live));
                let read = source.branch_pull_requests(&wanted, refresh);
                let Some(answers) = while_needed(&self.live, interested, read).await else {
                    continue;
                };
                for (lookup, answer) in batch.into_iter().zip(answers) {
                    if !lookup.wanted(&self.live) {
                        continue;
                    }
                    let detected = match answer {
                        Ok(detected) => detected,
                        Err(error) => {
                            tracing::info!(branch = lookup.branch, %error, "a branch was not looked up");
                            continue;
                        }
                    };
                    let thread = &lookup.candidate.thread;
                    if !lookup.folder {
                        self.associate(lookup, detected.as_ref()).await;
                        continue;
                    }
                    let Some(pull) = detected.filter(|pull| pull.state == State::Open) else {
                        continue;
                    };
                    let Some(key) = PullRef::from_url(&pull.url) else {
                        continue;
                    };
                    // One the user took off stays off.
                    let known = links_of(thread).iter().any(|link| pull_ref(link) == key);
                    if !known && linked.insert((thread.id.clone(), key.clone())) {
                        self.link_of_folder(&thread.id, key, pull.url).await;
                    }
                }
            }
        }
    }

    async fn associate(&self, lookup: &Lookup<'_>, detected: Option<&PullRequest>) {
        let candidate = lookup.candidate;
        let repository = &lookup.checkout.repository;
        let thread = &candidate.thread;
        let known = thread.branch_pull_request.clone().flatten();
        let name = repository.name_with_owner();
        if detected.is_some_and(|pull| {
            pull.host != repository.host || !pull.repository.eq_ignore_ascii_case(&name)
        }) {
            return;
        }
        let found = detected.map(|pull| {
            let mut found = ThreadLinkedPullRequest {
                project_id: candidate.project.project_id.clone(),
                repository: name,
                number: pull.number,
                url: pull.url.clone(),
                snapshot: None,
            };
            let previous = known.as_ref().filter(|known| is_same(known, &found));
            let previous = previous.and_then(|known| known.snapshot.as_ref());
            found.snapshot = Some(links::branch_snapshot(pull, previous, self.env.clock.now()));
            (pull, found)
        });
        let mut branch = found.as_ref().map(|(_, found)| found.clone());
        // An old one of a branch name used again, unless the thread was made for it.
        if let Some((pull, reference)) = &found
            && ended_before(pull, thread)
            && !known
                .as_ref()
                .is_some_and(|known| is_same(known, reference))
            && !self
                .source
                .checked_out_pull_request(&lookup.checkout.cwd, &lookup.branch, &pull.url)
                .await
        {
            branch = None;
        }
        // A previous link can belong to a different host than the branch does now.
        let can_read = |reference: &ThreadLinkedPullRequest| {
            !pull_ref(&legacy_link(reference)).is_gitea() || wants_gitea(&self.live, thread)
        };
        // The branch is deleted after a merge, while the thread still shows it.
        if branch.is_none()
            && thread.worktree_path.is_none()
            && let Some(known) = &known
        {
            if !can_read(known) {
                return;
            }
            match self.ended_on(known).await {
                Ok(Some(ended)) if ended.head_branch == lookup.branch => {
                    branch = Some(ThreadLinkedPullRequest {
                        snapshot: Some(ended),
                        ..known.clone()
                    });
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::info!(%error, "the pull request of a branch was not read");
                    return;
                }
            }
        }
        let mut linked = None;
        if let Some((pull, reference)) = found
            && pull.state == State::Open
            && thread.pull_requests.as_ref().is_none_or(Vec::is_empty)
            && let Some(old) = thread.linked_pull_request.as_ref().and_then(Option::as_ref)
            && !is_same(old, &reference)
            && can_read(old)
            && matches!(self.ended_on(old).await, Ok(Some(_)))
        {
            linked = Some(ThreadLinkedPullRequest {
                snapshot: None,
                ..reference
            });
        }
        let unchanged = match (&known, &branch) {
            (None, None) => true,
            (Some(known), Some(branch)) => {
                is_same(known, branch)
                    && match (&known.snapshot, &branch.snapshot) {
                        (Some(known), Some(read)) => links::says_the_same(known, read),
                        (known, read) => known.is_none() && read.is_none(),
                    }
            }
            _ => false,
        };
        if (!unchanged || linked.is_some()) && lookup.wanted(&self.live) {
            self.save(candidate, branch, linked).await;
        }
    }

    /// How a pull request ended, if it is merged or closed.
    async fn ended_on(
        &self,
        reference: &ThreadLinkedPullRequest,
    ) -> Result<Option<ThreadPullRequestSnapshot>, vanish_github::Error> {
        let known = reference.snapshot.as_ref();
        if let Some(ended) = known.filter(|known| known.state != PullRequestState::Open) {
            return Ok(Some(ended.clone()));
        }
        let pull = pull_ref(&legacy_link(reference));
        let pull = self.providers.pull_request(&pull).await?;
        let now = self.env.clock.now();
        Ok((pull.state != State::Open).then(|| links::snapshot(&pull, known, now)))
    }

    async fn save(
        &self,
        candidate: &Candidate,
        branch: Option<ThreadLinkedPullRequest>,
        linked: Option<ThreadLinkedPullRequest>,
    ) {
        let Candidate {
            thread,
            project,
            sequence,
            ..
        } = candidate;
        self.dispatched("the pull request of a branch was not stored", async {
            self.sync_thread(thread, project, *sequence, branch, linked)
                .await
        })
        .await;
    }

    /// Stores the pull request of a thread's branch, unless the thread moved on since it was
    /// read.
    pub(super) async fn sync_thread(
        &self,
        thread: &OrchestrationV2AppThread,
        project: &ProjectRecord,
        sequence: u64,
        branch: Option<ThreadLinkedPullRequest>,
        linked: Option<ThreadLinkedPullRequest>,
    ) -> Result<(), Error> {
        let id = format!(
            "server:thread-pull-request:{}:{}",
            thread.id,
            self.new_id("branch")
        );
        self.dispatch(OrchestrationV2Command::ThreadPullRequestSync(Box::new(
            OrchestrationV2CommandThreadPullRequestSync {
                r#type: lit::ThreadPullRequestSync,
                command_id: command_id(&id)?,
                thread_id: thread.id.clone(),
                project_id: thread.project_id.clone(),
                snapshot_sequence: sequence,
                expected: OrchestrationV2CommandThreadPullRequestSyncExpected {
                    workspace_root: project.workspace_root.clone(),
                    branch: thread.branch.clone(),
                    worktree_path: thread.worktree_path.clone(),
                    linked_pull_request: thread.linked_pull_request.clone().flatten(),
                    branch_pull_request: thread.branch_pull_request.clone().flatten(),
                },
                branch_pull_request: branch,
                linked_pull_request: linked,
            },
        )))
        .await
    }

    /// The project's tracked folders have branches of their own in a thread's worktrees. An
    /// open pull request there is linked like one the thread opened.
    async fn find_in_folders(&self, candidates: &[Candidate]) {
        let mut lookups = Vec::new();
        let mut checkouts = Checkouts::new();
        for candidate in candidates {
            for cwd in &candidate.folders {
                let wanted = || candidate.wanted(&self.live);
                let Some(Some(branch)) =
                    while_needed(&self.live, wanted, self.source.own_branch(cwd)).await
                else {
                    continue;
                };
                let thread = &candidate.thread;
                if thread.worktree_path.is_none() || thread.branch.as_ref() == Some(&branch) {
                    let Some(checkout) = self.checkout(&mut checkouts, candidate, cwd).await else {
                        continue;
                    };
                    lookups.push(Lookup {
                        candidate,
                        checkout,
                        branch,
                        folder: true,
                    });
                }
            }
        }
        self.read_branches(&lookups).await;
    }

    async fn link_of_folder(&self, thread_id: &ThreadId, key: PullRef, url: String) {
        // The same every time, so it cannot come back after an unlink.
        let id = format!(
            "server:thread-repository-pull-request:{thread_id}:{}/{}#{}",
            key.host, key.repository, key.number
        );
        self.dispatched("a tracked folder's pull request was not linked", async {
            self.dispatch(OrchestrationV2Command::ThreadPullRequestLink(
                OrchestrationV2CommandThreadPullRequestLink {
                    r#type: lit::ThreadPullRequestLink,
                    command_id: command_id(&id)?,
                    thread_id: thread_id.clone(),
                    host: key.host,
                    repository: key.repository,
                    number: key.number,
                    url,
                    source: ThreadPullRequestLinkSource::Created,
                    repository_web_url: None,
                },
            ))
            .await
        })
        .await;
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use serde_json::json;
    use vanish_contracts::{DateTimeUtc, UNTIL_PULL_REQUEST_CHANGES};

    const START: &str = "2026-01-01T00:00:00.000Z";

    fn on_branch(id: &str) -> Candidate {
        let thread = serde_json::from_value(json!({
            "createdBy": "user", "creationSource": "web", "id": id, "projectId": "project:1",
            "title": id, "providerInstanceId": "codex",
            "modelSelection": { "instanceId": "codex", "model": "gpt-5" },
            "runtimeMode": "full-access", "interactionMode": "default",
            "branch": "feature", "worktreePath": null, "activeProviderThreadId": null,
            "lineage": { "parentThreadId": null, "relationshipToParent": null, "rootThreadId": id },
            "forkedFrom": null, "createdAt": START, "updatedAt": START, "archivedAt": null,
            "deletedAt": null,
        }))
        .unwrap();
        let project = serde_json::from_value(json!({
            "projectId": "project:1", "title": "Work", "workspaceRoot": "work",
            "hasCustomTitle": false, "autoPull": false, "scripts": [], "trackedFolders": [],
            "createdAt": START, "updatedAt": START,
        }))
        .unwrap();
        Candidate {
            thread,
            project,
            sequence: 0,
            demand: Demand::Refresh,
            folders: Vec::new(),
        }
    }

    #[tokio::test]
    async fn one_view_never_enables_gt_for_another_branch_or_tracked_folder() {
        let live = Live::default();
        let first = on_branch("thread:1");
        let second = on_branch("thread:2");
        let view = live.view(&first.thread.id);
        assert!(wants_gitea(&live, &first.thread));
        assert!(!wants_gitea(&live, &second.thread));
        let wanted = || wants_gitea(&live, &first.thread);
        let reading = async move {
            drop(view);
            std::future::pending::<()>().await
        };
        assert_eq!(while_needed(&live, wanted, reading).await, None);
        assert!(!wants_gitea(&live, &first.thread));
    }

    #[test]
    fn ten_abandoned_views_leave_only_the_last_and_independent_requests() {
        let live = Live::default();
        let mut lookups = Lookups::default();
        let ids: Vec<_> = (0..11)
            .map(|i| ThreadId::new(format!("thread:{i}")).unwrap())
            .collect();
        for id in &ids[..10] {
            let _view = live.view(id);
            lookups.opened(id);
        }
        let _view = live.view(&ids[10]);
        lookups.opened(&ids[10]);
        let wanted = lookups.take(&live);
        assert_eq!(wanted.len(), 1);
        assert!(wanted.contains_key(&ids[10]));
        lookups.opened(&ids[0]);
        lookups.want(&ids[0], false);
        lookups.want(&ids[1], true);
        lookups.opened(&ids[1]);
        let wanted = lookups.take(&live);
        assert!(wanted[&ids[0]] == Demand::Branch);
        assert!(wanted[&ids[1]] == Demand::Refresh);
    }

    #[test]
    fn only_a_snooze_for_pull_request_news_keeps_a_branch_active() {
        let live = Live::default();
        let mut candidate = on_branch("thread:1");
        let thread = &mut candidate.thread;
        thread.branch_pull_request = Some(Some(ThreadLinkedPullRequest {
            project_id: thread.project_id.clone(),
            repository: "o/r".into(),
            number: 9,
            url: "https://forge.example/o/r/pulls/9".into(),
            snapshot: None,
        }));
        thread.snoozed_until = Some(Some(thread.updated_at));
        assert!(!wants_gitea(&live, thread));
        thread.snoozed_until = Some(Some(
            DateTimeUtc::from_epoch_millis(UNTIL_PULL_REQUEST_CHANGES).unwrap(),
        ));
        assert!(wants_gitea(&live, thread));
        thread.settled_at = Some(thread.updated_at);
        assert!(!wants_gitea(&live, thread));
    }
}
