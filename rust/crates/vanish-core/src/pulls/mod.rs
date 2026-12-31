//! The pull requests of chats: their state, their watches and the pull request of a branch.
//!
//! One loop reads all of them together: what is linked and open, what is watched, and what a
//! workflow waits for. GitHub answers 25 of them in one request, and only a watched one whose
//! counters moved is read in full. While nothing is open there is no timer and no request.

mod agent;
mod branches;
pub use vanish_contracts::pull::chains;
mod due;
mod links;
mod shell;
mod tracker;
mod watches;

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::{JoinError, JoinSet};
use vanish_contracts::{
    CommandId, OrchestrationV2Command, OrchestrationV2CommandThreadPullRequestLink,
    OrchestrationV2CommandThreadPullRequestLinkSync,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2TurnItem, ThreadId,
    ThreadLinkedPullRequest, ThreadPullRequestLink, ThreadPullRequestLinkSource,
    ThreadPullRequestSnapshot, lit,
};
use vanish_github::model::{Comment, State};
use vanish_github::pull::{Detail, PullRef, PullRequest};
use vanish_github::repo::{self, Locator};
use vanish_github::source::SourceControl;
use vanish_github::watch::{Fingerprint, Plan, Seen, plan_read};
use vanish_github::{Error as GitHubError, Providers};

use crate::Env;
use crate::decide::pull_requests::links_of;
use crate::decide::task_result::is_terminal_run;
use crate::dispatch::CommandSink;
use crate::model::{Command, DomainEvent, Error, IdRequest, Publication, ServerCommand};
use crate::nap;
use crate::store::reads;
use crate::streams::Live;

use agent::{Agents, Did};
pub(crate) use links::{is_linked, pull_ref};
use tracker::{Answer, Due, Outcome, Tracker, Work};
use watches::FAILURE_LIMIT;

/// After this long without a look at the app, badges are read slowly.
const LOOKING: i64 = 10 * 60_000;
/// Looks closer together than this are one.
const LOOK_EVERY: i64 = 30_000;
/// A rate limit that names no end.
const PAUSE: i64 = 60_000;

/// What a reading of a followed pull request found. An error is one that does not pass by
/// itself.
pub type Reading = Result<Arc<Detail>, GitHubError>;

struct Follower {
    pull: PullRef,
    readings: mpsc::UnboundedSender<Reading>,
    /// The counters at the last reading it got.
    last: Option<String>,
}

#[derive(Default)]
struct Inbox {
    refresh: Vec<PullRef>,
    followers: Vec<Follower>,
}

/// Reads the pull requests of chats. Clones share everything.
#[derive(Clone)]
pub struct PullRequests {
    env: Env,
    commands: Arc<dyn CommandSink>,
    providers: Providers,
    live: Arc<Live>,
    source: SourceControl,
    agents: Arc<Agents>,
    inbox: Arc<Mutex<Inbox>>,
    wake: Arc<Notify>,
    branches_wake: Arc<Notify>,
    looked_at: Arc<watch::Sender<i64>>,
    checks_running: Arc<watch::Sender<bool>>,
    #[cfg(feature = "testing")]
    quiet: Arc<Quiet>,
}

/// How far the loops got, for tests that move the clock themselves.
#[cfg(feature = "testing")]
#[derive(Default)]
struct Quiet {
    asked: std::sync::atomic::AtomicU64,
    branches: watch::Sender<u64>,
    /// With the time of the next read.
    states: watch::Sender<(u64, Option<i64>)>,
}

#[cfg(feature = "testing")]
impl Quiet {
    fn asked(&self) -> u64 {
        self.asked.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn ask(&self) -> u64 {
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    }
}

/// What a pass found, and when it started.
struct Passed {
    started: i64,
    outcomes: Vec<Outcome>,
}

type States = Vec<(Work, vanish_github::Result<vanish_github::Reading>)>;

/// The full read of a pull request.
struct Read {
    open: Open,
    detail: Result<Detail, GitHubError>,
    /// `None` when they were not asked for.
    remarks: Option<Result<Vec<Comment>, GitHubError>>,
}

/// A pull request between its state and its full read.
struct Open {
    work: Work,
    fingerprint: Fingerprint,
    plan: Plan,
    follow: bool,
    outcome: Outcome,
}

fn command_id(id: &str) -> Result<CommandId, Error> {
    CommandId::new(id).map_err(|error| Error::StoredRecord {
        table: "receipts",
        cause: error.to_string(),
    })
}

/// The server cannot read it, now or in a minute.
fn is_missing(error: &GitHubError) -> bool {
    error.ends_watch()
}

/// Cancel the read when its last view closes. The CLI child belongs to the read future.
async fn while_needed<T>(
    live: &Live,
    wanted: impl Fn() -> bool,
    read: impl Future<Output = T>,
) -> Option<T> {
    let mut changes = live.view_changes();
    let closed = async {
        while wanted() {
            if changes.changed().await.is_err() {
                break;
            }
        }
    };
    tokio::select! {
        biased;
        () = closed => None,
        answer = read => Some(answer),
    }
}

/// Resolving the repository can itself start gt. Keep both reads under the
/// same demand check and never let disabling Gitea select a GitHub mirror.
async fn cleanup_read(
    live: &Live,
    id: &ThreadId,
    manual: bool,
    watched: bool,
    primary_url: Option<&str>,
    read: impl AsyncFnOnce(bool) -> Option<(Locator, PullRequest)>,
) -> Option<(Locator, PullRequest)> {
    if manual || watched {
        return read(true).await;
    }
    let open = || live.viewers(id) > 0;
    if open() {
        return while_needed(live, open, read(true)).await.flatten();
    }
    let primary = repo::github_primary(primary_url?)?;
    let (repository, pull) = read(false).await?;
    (repository == primary).then_some((repository, pull))
}

impl PullRequests {
    #[must_use]
    pub fn new(
        env: Env,
        commands: Arc<dyn CommandSink>,
        providers: impl Into<Providers>,
        source: SourceControl,
    ) -> Self {
        Self {
            env,
            commands,
            providers: providers.into(),
            live: Arc::default(),
            source,
            agents: Arc::default(),
            inbox: Arc::default(),
            wake: Arc::default(),
            branches_wake: Arc::default(),
            looked_at: Arc::new(watch::Sender::new(i64::MIN)),
            checks_running: Arc::new(watch::Sender::new(false)),
            #[cfg(feature = "testing")]
            quiet: Arc::default(),
        }
    }

    #[must_use]
    pub fn with_live(mut self, live: Arc<Live>) -> Self {
        self.live = live;
        self
    }

    /// Fetch fresh merge evidence and recheck the selected repository afterwards.
    pub async fn verified_for_cleanup(
        &self,
        id: ThreadId,
        cwd: &Path,
        branch: &str,
        primary_url: Option<&str>,
        manual: bool,
    ) -> Option<(Locator, PullRequest)> {
        let watched = if manual {
            false
        } else {
            let id = id.clone();
            let thread = self
                .env
                .store
                .read(move |conn| reads::thread(conn, &id))
                .await
                .ok()??;
            if thread.deleted_at.is_some() || thread.branch.as_deref() != Some(branch) {
                return None;
            }
            thread.archived_at.is_none() && links::follows_gitea(&thread)
        };
        let read = async |allow_gitea| {
            let source = if allow_gitea {
                self.source.clone()
            } else {
                self.source.without_gitea()
            };
            source
                .verified_branch_pull_request(cwd, branch, primary_url?)
                .await
        };
        cleanup_read(&self.live, &id, manual, watched, primary_url, read).await
    }

    fn inbox(&self) -> MutexGuard<'_, Inbox> {
        self.inbox.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> i64 {
        self.env.clock.now().epoch_millis()
    }

    /// Reads these pull requests again soon, together with what else is due, and stores what
    /// changed in every chat that links them.
    pub fn refresh(&self, pulls: Vec<PullRef>) {
        self.inbox().refresh.extend(pulls);
        self.wake.notify_one();
    }

    /// The pull request as GitHub has it now, for somebody who waits for the answer.
    ///
    /// # Errors
    /// When GitHub does not answer, or not with this pull request.
    pub async fn read(&self, pull: &PullRef) -> Result<PullRequest, GitHubError> {
        vanish_github::interactive(self.providers.pull_request(pull)).await
    }

    /// The pull request in full, now and after every change, until the receiver is dropped. It
    /// is read with the others, so waiting for one costs no request of its own.
    #[must_use]
    pub fn follow(&self, pull: PullRef) -> mpsc::UnboundedReceiver<Reading> {
        let (readings, receiver) = mpsc::unbounded_channel();
        self.inbox().followers.push(Follower {
            pull,
            readings,
            last: None,
        });
        self.wake.notify_one();
        receiver
    }

    /// Somebody has the app in front of them, so the badges are kept fresh for a while. Call it
    /// as often as you like.
    pub fn somebody_looks(&self) {
        let now = self.now();
        self.looked_at.send_if_modified(|last| {
            let is_new = now.saturating_sub(*last) >= LOOK_EVERY;
            if is_new {
                *last = now;
            }
            is_new
        });
    }

    /// Changed from the start when somebody looked already.
    fn looks(&self) -> watch::Receiver<i64> {
        let mut looks = self.looked_at.subscribe();
        if *looks.borrow() != i64::MIN {
            looks.mark_changed();
        }
        looks
    }

    /// Whether checks of a watched pull request run now: the PC should stay awake for them.
    #[must_use]
    pub fn checks_running(&self) -> watch::Receiver<bool> {
        self.checks_running.subscribe()
    }

    /// Hold a view without a network subscription in the clock-driven tests.
    #[cfg(feature = "testing")]
    pub fn viewing(&self, id: &ThreadId) -> impl Drop {
        self.live.view(id)
    }

    /// Waits until everything due by the clock is done, and says when something is due next.
    /// For tests, which move the clock themselves.
    #[cfg(feature = "testing")]
    pub async fn quiet(&self) -> Option<i64> {
        let mut next = None;
        // What one loop stores can be work for the other.
        for _ in 0..2 {
            let asked = self.quiet.ask();
            self.branches_wake.notify_one();
            let mut branches = self.quiet.branches.subscribe();
            branches.wait_for(|done| *done >= asked).await.ok()?;
            let asked = self.quiet.ask();
            self.wake.notify_one();
            let mut states = self.quiet.states.subscribe();
            next = states.wait_for(|(done, _)| *done >= asked).await.ok()?.1;
        }
        next
    }

    /// Reads and reacts until the future is dropped. Call it once recovery has run.
    ///
    /// # Errors
    /// When the store cannot be read at the start.
    pub async fn run(&self) -> Result<(), Error> {
        tokio::try_join!(self.follow_states(), self.follow_branches()).map(|_| ())
    }

    async fn follow_states(&self) -> Result<(), Error> {
        let mut published = self.env.store.subscribe();
        let mut looks = self.looks();
        let mut views = self.live.view_changes();
        let mut tracker = Tracker::new(self.now());
        let mut pass: JoinSet<Passed> = JoinSet::new();
        let mut reload = true;
        loop {
            #[cfg(feature = "testing")]
            let asked = self.quiet.asked();
            // Everything that is committed counts before the next read starts.
            loop {
                match published.try_recv() {
                    Ok(publication) => {
                        reload |= self.publication(&publication, &mut tracker).await;
                    }
                    Err(TryRecvError::Lagged(_)) => reload = true,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Closed) => return Ok(()),
                }
            }
            if std::mem::take(&mut reload) {
                self.reload(&mut tracker).await;
            }
            if looks.has_changed().unwrap_or(false) {
                looks.mark_unchanged();
                tracker.look(self.now());
            }
            for pull in std::mem::take(&mut self.inbox().refresh) {
                tracker.ask(&pull, self.now());
            }
            let mut wake = None;
            if pass.is_empty() {
                let now = self.now();
                let looking = now.saturating_sub(*self.looked_at.borrow()) < LOOKING;
                match tracker.due(now, looking, &self.followed(), &self.live) {
                    Due::Now(work) => {
                        let this = self.clone();
                        pass.spawn(async move { this.pass(now, work).await });
                    }
                    Due::At(at) => wake = Some(at),
                    Due::Never => {}
                }
                #[cfg(feature = "testing")]
                if pass.is_empty() {
                    self.quiet.states.send_replace((asked, wake));
                }
            }
            tokio::select! {
                publication = published.recv() => match publication {
                    Ok(publication) => {
                        reload = self.publication(&publication, &mut tracker).await;
                    }
                    Err(RecvError::Lagged(_)) => reload = true,
                    Err(RecvError::Closed) => return Ok(()),
                },
                Some(passed) = pass.join_next() => self.passed(passed, &mut tracker),
                Ok(()) = looks.changed() => looks.mark_changed(),
                Ok(()) = views.changed() => {}
                () = self.wake.notified() => {}
                () = nap::until(&*self.env.clock, wake) => {}
            }
        }
    }

    fn passed(&self, passed: Result<Passed, JoinError>, tracker: &mut Tracker) {
        match passed {
            Ok(passed) => {
                tracker.merge(passed.started, self.now(), passed.outcomes);
                self.report_checks(tracker);
            }
            Err(error) => tracing::warn!(%error, "a pass over the pull requests failed"),
        }
    }

    fn report_checks(&self, tracker: &Tracker) {
        let running = tracker.checks_running();
        self.checks_running
            .send_if_modified(|known| std::mem::replace(known, running) != running);
    }

    fn followed(&self) -> HashSet<PullRef> {
        let mut inbox = self.inbox();
        inbox
            .followers
            .retain(|follower| !follower.readings.is_closed());
        inbox
            .followers
            .iter()
            .map(|follower| follower.pull.clone())
            .collect()
    }

    async fn reload(&self, tracker: &mut Tracker) {
        match self.env.store.read(links::active).await {
            Ok(chats) => {
                for target in tracker.replace(chats, self.now()) {
                    self.end(&target).await;
                }
                self.report_checks(tracker);
            }
            Err(error) => tracing::warn!(%error, "the pull requests of the threads were not read"),
        }
    }

    /// Whether the threads must be read again.
    async fn publication(&self, publication: &Publication, tracker: &mut Tracker) -> bool {
        let mut reload = false;
        let now = self.now();
        for stored in &publication.events {
            match &stored.event {
                DomainEvent::ThreadPullRequestLinkUpdated(_) => reload = true,
                // Every event of a thread carries the whole of it.
                DomainEvent::ThreadArchived(event) => {
                    let thread = &event.payload;
                    let known = tracker.chats.iter().any(|chat| chat.id == event.thread_id);
                    let branch = thread.branch_pull_request.as_ref().and_then(Option::as_ref);
                    let links = links_of(thread);
                    if known || branch.is_some() || !links.is_empty() {
                        reload = true;
                    }
                    if event.r#type == ThreadEvent::ThreadSettled {
                        // Read once more, so that the state it settled with is right.
                        for link in links.iter().filter(|link| is_unfinished(link)) {
                            tracker.ask(&pull_ref(link), now);
                        }
                    }
                }
                DomainEvent::TurnItemUpdated(event) => {
                    if let OrchestrationV2TurnItem::CommandExecution(item) = &event.payload {
                        for did in self.agents.command(item, &tracker.chats) {
                            self.agent_did(&event.thread_id, item.id.as_str(), did, tracker)
                                .await;
                        }
                    }
                }
                DomainEvent::RunUpdated(event) if is_terminal_run(event.payload.status) => {
                    self.agents.run_ended(&event.thread_id, &event.payload.id);
                }
                _ => {}
            }
        }
        reload
    }

    async fn agent_did(&self, thread_id: &ThreadId, item: &str, did: Did, tracker: &mut Tracker) {
        let chat = tracker.chats.iter().find(|chat| chat.id == *thread_id);
        match did {
            Did::Closed => {
                let unfinished: Vec<PullRef> = chat
                    .into_iter()
                    .flat_map(|chat| &chat.links)
                    .filter(|linked| is_unfinished(&linked.link) || linked.link.watch.is_some())
                    .map(|linked| linked.pull.clone())
                    .collect();
                for pull in unfinished {
                    tracker.ask(&pull, self.now());
                }
            }
            Did::Pushed => {
                if chat.is_some_and(|chat| chat.watches().next().is_some()) {
                    let id = format!("server:pr-push-checks:{thread_id}:{item}");
                    self.dispatched("the checks of a watch were not taken back", async {
                        self.dispatch(ServerCommand::ThreadPullRequestWatchChecksReopen {
                            command_id: command_id(&id)?,
                            thread_id: thread_id.clone(),
                            after_push: Some(true),
                        })
                        .await
                    })
                    .await;
                }
            }
            Did::Created(pulls) => {
                for (pull, url) in pulls {
                    // The same for every update of the command, so it links once.
                    let id = format!(
                        "server:pr-created-link:{thread_id}:{item}:{}/{}#{}",
                        pull.host, pull.repository, pull.number
                    );
                    self.dispatched("a created pull request was not linked", async {
                        self.dispatch(OrchestrationV2Command::ThreadPullRequestLink(
                            OrchestrationV2CommandThreadPullRequestLink {
                                r#type: lit::ThreadPullRequestLink,
                                command_id: command_id(&id)?,
                                thread_id: thread_id.clone(),
                                host: pull.host,
                                repository: pull.repository,
                                number: pull.number,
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
        }
    }

    fn new_id(&self, name: &str) -> String {
        self.env.ids.allocate(IdRequest::Command {
            fixture_name: "pull-request",
            command_name: name,
        })
    }

    async fn dispatch(&self, command: impl Into<Command>) -> Result<(), Error> {
        self.commands.dispatch(command.into()).await.map(|_| ())
    }

    /// A refusal is an answer: the thread moved on meanwhile.
    async fn dispatched(
        &self,
        failed: &'static str,
        command: impl Future<Output = Result<(), Error>>,
    ) {
        if let Err(error) = command.await {
            tracing::info!(%error, "{failed}");
        }
    }

    async fn github_states(&self, work: Vec<Work>) -> States {
        let pulls: Vec<_> = work.iter().map(|item| item.pull.clone()).collect();
        let with_remarks = work
            .iter()
            .filter(|item| !item.sleepers.is_empty())
            .map(|item| item.pull.clone())
            .collect();
        let answers = self
            .providers
            .states(&pulls, &with_remarks, &HashSet::new())
            .await;
        work.into_iter().zip(answers).collect()
    }

    /// GitHub batches across repositories. A Gitea detail belongs to one
    /// reference and ends with its own last viewer, even while queued for gt.
    fn start_states(&self, work: Vec<Work>) -> JoinSet<States> {
        let mut batches = JoinSet::new();
        let mut github = Vec::new();
        for item in work {
            if !item.pull.is_gitea() {
                github.push(item);
                continue;
            }
            let this = self.clone();
            batches.spawn(async move {
                let wanted = || {
                    item.wanted(&this.live, |pull| {
                        this.inbox()
                            .followers
                            .iter()
                            .any(|f| f.pull == *pull && !f.readings.is_closed())
                    })
                };
                let read = this
                    .providers
                    .checked_gitea(&item.pull, !item.sleepers.is_empty());
                match while_needed(&this.live, wanted, read).await {
                    Some(answer) => vec![(item, answer)],
                    None => Vec::new(),
                }
            });
        }
        if !github.is_empty() {
            let this = self.clone();
            batches.spawn(async move { this.github_states(github).await });
        }
        batches
    }

    /// Advance each answer when it arrives. Only a chat watching multiple
    /// pull requests needs to wait for the other answers to get one message.
    async fn pass(self, started: i64, work: Vec<Work>) -> Passed {
        let ended = self.agents.done();
        let mut seen = HashSet::new();
        let together: HashSet<_> = work
            .iter()
            .flat_map(|work| &work.watches)
            .map(|target| target.thread_id.clone())
            .filter(|id| !seen.insert(id.clone()))
            .collect();
        let mut batches = self.start_states(work);
        let mut grouped = Vec::new();
        let mut held = Vec::new();
        let mut unsent = HashSet::new();
        let mut ended_branches = Vec::new();
        let mut outcomes = Vec::new();
        let mut reads: JoinSet<Read> = JoinSet::new();
        while !batches.is_empty() || !reads.is_empty() {
            let batch = tokio::select! {
                Some(batch) = batches.join_next(), if !batches.is_empty() => match batch {
                    Ok(rows) => rows,
                    Err(error) => {
                        tracing::warn!(%error, "a pull request batch failed");
                        continue;
                    }
                },
                Some(read) = reads.join_next(), if !reads.is_empty() => {
                    match read {
                        Ok(read) => outcomes.push(self.full_read(read, &mut held).await),
                        Err(error) => tracing::warn!(%error, "a pull request read failed"),
                    }
                    Vec::new()
                }
            };
            for (mut work, answer) in batch {
                let (pull, full, remarks) = match answer {
                    Ok(read) => (read.pull, read.detail, read.remarks),
                    Err(error) => {
                        let watches = std::mem::take(&mut work.watches);
                        let mut outcome = Outcome {
                            pull: work.pull,
                            asked: work.asked,
                            answer: Answer::Failed,
                            seen: work.seen,
                            failures: work.failures,
                        };
                        self.failed(&error, watches, &mut outcome, &mut held).await;
                        self.tell_error(&outcome.pull, &error);
                        if is_missing(&error) {
                            outcome.answer = Answer::Missing;
                        }
                        outcomes.push(outcome);
                        continue;
                    }
                };
                // First, so that a server that ends in between finds the news again.
                for sleeper in &work.sleepers {
                    if let Some(news) = links::news(&pull, sleeper.known.as_ref(), sleeper.since) {
                        self.end_snooze(&sleeper.thread_id, news).await;
                    }
                }
                self.store_state(&work, &pull, &mut ended_branches).await;
                let mut plan = Plan {
                    detail: false,
                    remarks: false,
                };
                if pull.state != State::Open {
                    self.finish(&work.watches, &pull, &mut held).await;
                    work.watches.clear();
                    work.seen = None;
                } else if !work.watches.is_empty() {
                    let states: Vec<_> = work.watches.iter().map(watches::Target::state).collect();
                    plan = plan_read(
                        work.seen.as_ref().map(|(seen, _)| seen),
                        &pull.fingerprint,
                        &states.iter().collect::<Vec<_>>(),
                        started,
                    );
                }
                let follow = self.is_news(&work.pull, &pull.fingerprint);
                let outcome = Outcome {
                    pull: work.pull.clone(),
                    asked: work.asked,
                    answer: Answer::Read,
                    seen: work.seen.take(),
                    failures: if full.is_some() { 0 } else { work.failures },
                };
                if !plan.detail && !follow {
                    outcomes.push(outcome);
                    continue;
                }
                let (providers, reference) = (self.providers.clone(), work.pull.clone());
                reads.spawn(async move {
                    let remarks = async {
                        match plan.remarks {
                            true => Some(match remarks {
                                Some(read) => read,
                                None => providers.remarks(&reference).await,
                            }),
                            false => None,
                        }
                    };
                    let detail = async {
                        match full {
                            Some(detail) => Ok(detail),
                            None => providers.detail(&reference).await,
                        }
                    };
                    let (detail, remarks) = tokio::join!(detail, remarks);
                    Read {
                        open: Open {
                            work,
                            fingerprint: pull.fingerprint,
                            plan,
                            follow,
                            outcome,
                        },
                        detail,
                        remarks,
                    }
                });
            }
            if !held.is_empty() {
                let (later, ready): (Vec<_>, Vec<_>) = std::mem::take(&mut held)
                    .into_iter()
                    .partition(|item| together.contains(&item.target.thread_id));
                grouped.extend(later);
                unsent.extend(self.send_held(ready).await);
            }
        }
        unsent.extend(self.send_held(grouped).await);
        for outcome in &mut outcomes {
            if unsent.contains(&outcome.pull) {
                outcome.seen = None;
            }
        }
        if !ended_branches.is_empty() {
            self.find_successors(ended_branches).await;
        }
        self.agents.forget(&ended);
        Passed { started, outcomes }
    }

    async fn full_read(&self, read: Read, held: &mut Vec<watches::Held>) -> Outcome {
        let Open {
            work,
            fingerprint,
            plan,
            follow,
            mut outcome,
        } = read.open;
        let detail = match read.detail {
            Ok(detail) => detail,
            Err(error) => {
                outcome.seen = None;
                self.failed(&error, work.watches, &mut outcome, held).await;
                if follow {
                    self.tell_error(&work.pull, &error);
                }
                return outcome;
            }
        };
        if plan.detail {
            outcome.failures = 0;
            // It ended between the two reads.
            if detail.pull_request.state != State::Open {
                self.finish(&work.watches, &detail.pull_request, held).await;
                outcome.seen = None;
            } else {
                // Comments that could not be read are asked for again; the checks count.
                let remarks = read.remarks.map(|remarks| {
                    remarks.inspect_err(|error| {
                        tracing::info!(pull = %work.pull.url(), %error, "the comments of a watched pull request were not read");
                    })
                });
                let said = remarks.as_ref().and_then(|remarks| remarks.as_deref().ok());
                let now = self.now();
                let covered = self.evaluate(&work.watches, &detail, said, now, held).await;
                let last = outcome.seen.take().map(|(seen, _)| seen);
                let seen = Seen {
                    at: match &last {
                        Some(last) if !plan.remarks => last.at,
                        _ => now,
                    },
                    remarks_read: if plan.remarks {
                        said.is_some()
                    } else {
                        last.is_some_and(|last| last.remarks_read)
                    },
                    fingerprint: fingerprint.clone(),
                };
                outcome.seen = Some((seen, covered));
            }
        }
        if follow {
            self.tell(&work.pull, &fingerprint, Arc::new(detail));
        }
        outcome
    }

    /// A read failed: pauses the host, ends watches whose link shows a merge already, and gives
    /// up those that failed too often for a reason that does not pass.
    async fn failed(
        &self,
        error: &GitHubError,
        watches: Vec<watches::Target>,
        outcome: &mut Outcome,
        held: &mut Vec<watches::Held>,
    ) {
        tracing::info!(pull = %outcome.pull.url(), %error, "a pull request was not read");
        if error.is_rate_limited() {
            let until = error.retry_at().unwrap_or_else(|| self.now() + PAUSE);
            outcome.answer = Answer::Paused(until);
        }
        if watches.is_empty() {
            return;
        }
        let watches = self.finish_merged_snapshots(watches, held).await;
        if watches.is_empty() || !(error.is_rate_limited() || error.ends_watch()) {
            // A host that cannot be reached can stay away for long; the watch waits for it.
            outcome.failures = 0;
        } else if !error.is_rate_limited() {
            outcome.failures += 1;
            if outcome.failures >= FAILURE_LIMIT {
                for target in &watches {
                    self.give_up(target, error).await;
                }
                outcome.failures = 0;
            }
        }
    }

    async fn end_snooze(&self, thread_id: &ThreadId, news: String) {
        self.dispatched("a sleeping thread was not woken", async {
            let id = format!("server:pr-snooze:{thread_id}:{}", self.new_id("snooze"));
            self.dispatch(ServerCommand::ThreadPullRequestSnoozeEnd {
                command_id: command_id(&id)?,
                thread_id: thread_id.clone(),
                news,
            })
            .await
        })
        .await;
    }

    /// Writes a reading to the links and the branch it belongs to, where it says something new.
    /// A branch whose pull request ended goes to `ended` instead.
    async fn store_state(&self, work: &Work, pull: &PullRequest, ended: &mut Vec<ThreadId>) {
        let now = self.env.clock.now();
        let mut wrote = false;
        for (thread_id, link) in &work.links {
            wrote |= self.store_link(thread_id, link, pull).await;
        }
        for (thread_id, reference) in &work.branches {
            let snapshot = links::snapshot(pull, reference.snapshot.as_ref(), now);
            let known = reference.snapshot.as_ref();
            if !known.is_some_and(|known| links::says_the_same(known, &snapshot)) {
                wrote = true;
                if pull.state != State::Open {
                    ended.push(thread_id.clone());
                    continue;
                }
                self.dispatched(
                    "the state of a branch's pull request was not stored",
                    async { self.store_branch(thread_id, reference, snapshot).await },
                )
                .await;
            }
        }
        // Settled chats keep their last state; what others learn is written to them too.
        if !wrote && !work.asked {
            return;
        }
        let reference = work.pull.clone();
        let settled = self
            .env
            .store
            .read(move |conn| links::settled_links(conn, &reference))
            .await;
        match settled {
            Ok(settled) => {
                for (thread_id, link) in &settled {
                    self.store_link(thread_id, link, pull).await;
                }
            }
            Err(error) => {
                tracing::warn!(%error, "the settled threads of a pull request were not read")
            }
        }
    }

    async fn store_link(
        &self,
        thread_id: &ThreadId,
        link: &ThreadPullRequestLink,
        pull: &PullRequest,
    ) -> bool {
        let snapshot = links::snapshot(pull, link.snapshot.as_ref(), self.env.clock.now());
        let url = links::renamed_url(link, pull);
        let known = link.snapshot.as_ref();
        if url.is_none() && known.is_some_and(|known| links::says_the_same(known, &snapshot)) {
            return false;
        }
        self.dispatched("the state of a pull request was not stored", async {
            let id = format!("server:pr-sync:{thread_id}:{}", self.new_id("sync"));
            self.dispatch(OrchestrationV2Command::ThreadPullRequestLinkSync(Box::new(
                OrchestrationV2CommandThreadPullRequestLinkSync {
                    r#type: lit::ThreadPullRequestLinkSync,
                    command_id: command_id(&id)?,
                    thread_id: thread_id.clone(),
                    host: pull_ref(link).host,
                    repository: link.repository.clone(),
                    number: link.number,
                    url,
                    snapshot,
                    stack: link.stack.clone(),
                },
            )))
            .await
        })
        .await;
        true
    }

    async fn store_branch(
        &self,
        thread_id: &ThreadId,
        reference: &ThreadLinkedPullRequest,
        snapshot: ThreadPullRequestSnapshot,
    ) -> Result<(), Error> {
        let id = thread_id.clone();
        let stored = self
            .env
            .store
            .read(move |conn| {
                let Some(thread) = reads::thread(conn, &id)? else {
                    return Ok(None);
                };
                let project = reads::project(conn, &thread.project_id)?;
                Ok(project
                    .map(|project| (thread, project, reads::latest_sequence(conn, Some(&id)))))
            })
            .await?;
        let Some((thread, project, sequence)) = stored else {
            return Ok(());
        };
        // Another pull request was found for the branch meanwhile.
        if thread.branch_pull_request.as_ref().and_then(Option::as_ref) != Some(reference) {
            return Ok(());
        }
        let branch = ThreadLinkedPullRequest {
            snapshot: Some(snapshot),
            ..reference.clone()
        };
        self.sync_thread(&thread, &project, sequence?, Some(branch), None)
            .await
    }

    /// Whether a follower has not seen these counters.
    fn is_news(&self, pull: &PullRef, fingerprint: &Fingerprint) -> bool {
        self.inbox().followers.iter().any(|follower| {
            !follower.readings.is_closed()
                && follower.pull == *pull
                && follower.last.as_ref() != Some(&fingerprint.status)
        })
    }

    fn tell(&self, pull: &PullRef, fingerprint: &Fingerprint, detail: Arc<Detail>) {
        for follower in &mut self.inbox().followers {
            if follower.pull == *pull && follower.last.as_ref() != Some(&fingerprint.status) {
                follower.last = Some(fingerprint.status.clone());
                // A receiver that is gone is dropped before the next read.
                let _ = follower.readings.send(Ok(detail.clone()));
            }
        }
    }

    fn tell_error(&self, pull: &PullRef, error: &GitHubError) {
        if !is_missing(error) {
            return;
        }
        for follower in &self.inbox().followers {
            if follower.pull == *pull {
                let _ = follower.readings.send(Err(error.clone()));
            }
        }
    }
}

/// Neither merged nor never read: a read can show its end.
fn is_unfinished(link: &ThreadPullRequestLink) -> bool {
    use vanish_contracts::PullRequestState::{Closed, Open};
    link.source != ThreadPullRequestLinkSource::StackDismissed
        && link
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| matches!(snapshot.state, Open | Closed))
}

#[cfg(test)]
mod cleanup_tests {
    use std::cell::Cell;

    use super::*;

    #[tokio::test]
    async fn automatic_cleanup_never_wakes_a_closed_forge_or_asks_its_github_mirror()
    -> Result<(), Box<dyn std::error::Error>> {
        let live = Live::default();
        let id = ThreadId::new("thread:1")?;
        let _other = live.view(&ThreadId::new("thread:2")?);
        let called = Cell::new(None);
        let found = async |manual, watched, primary: Option<&str>| {
            let read = async |gt: bool| {
                called.set(Some(gt));
                let host = if gt {
                    "https://forge.example/Team"
                } else {
                    "github.com"
                };
                let repo = Locator {
                    host: host.into(),
                    owner: "o".into(),
                    name: "r".into(),
                };
                let pull = PullRequest {
                    host: host.into(),
                    repository: "o/r".into(),
                    number: 7,
                    state: State::Merged,
                    head_branch: "feature".into(),
                    base_branch: "main".into(),
                    ..Default::default()
                };
                Some((repo, pull))
            };
            cleanup_read(&live, &id, manual, watched, primary, read)
                .await
                .is_some()
        };
        let forge = Some("https://forge.example/Team/o/r.git");
        for primary in [
            forge,
            Some("ssh://forge.example:2222/o/r.git"),
            Some("ssh://github-work/o/r.git"),
            Some("ssh://github.com-work/o/r.git"),
            Some("https://github.example.com:3000/o/r.git"),
            Some("https://github.example.com/Team/o/r.git"),
            None,
        ] {
            assert!(!found(false, false, primary).await);
            assert_eq!(called.get(), None);
        }
        assert!(found(false, false, Some("https://github.com/o/r.git")).await);
        assert_eq!(called.take(), Some(false));
        assert!(!found(false, false, Some("https://github.example.com/o/r.git")).await);
        assert_eq!(called.take(), Some(false));
        for (manual, watched) in [(true, false), (false, true)] {
            assert!(found(manual, watched, forge).await);
            assert_eq!(called.take(), Some(true));
        }
        let view = live.view(&id);
        assert!(found(false, false, forge).await);
        assert_eq!(called.take(), Some(true));
        let reading = async move |gt: bool| {
            assert!(gt);
            drop(view);
            std::future::pending().await
        };
        assert!(
            cleanup_read(&live, &id, false, false, forge, reading)
                .await
                .is_none()
        );
        Ok(())
    }
}
