//! Chats that settle by themselves (`ThreadSettlementService.ts`): after quiet days, after their
//! pull request was merged or closed, and delegates once their work is done.
//!
//! There is no sweep. Each open chat has the next time at which it can become due, and nothing
//! is read before that time unless something happens to the chat.

mod candidates;
mod rules;
mod scripts;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::Notify;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::task::JoinSet;
use vanish_contracts::{
    CommandId, DateTimeUtc, OrchestrationV2AppThread, OrchestrationV2Command,
    OrchestrationV2CommandThreadAutoSettle,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent,
    OrchestrationV2ProviderSessionStatus, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2TurnItemStatus as ItemStatus, ProjectId, RunId, ServerSettings, ThreadId, lit,
};

use crate::Env;
use crate::decide::background::{BACKGROUND_ITEM_TYPES, holds_completion_tasks};
use crate::decide::items::TurnItemExt as _;
use crate::decide::pull_requests::{legacy_link, links_of};
use crate::decide::task_result::is_terminal_run;
use crate::dispatch::CommandSink;
use crate::model::{BoxFuture, DomainEvent, Error, IdRequest, Publication};
use crate::pulls::{PullRequests, is_linked, pull_ref};

use candidates::Candidate;
use rules::{Facts, Rules, Verdict};
use scripts::Scripts;

/// A program in a chat's terminal keeps it open. Nothing says when it ends, so it is asked for
/// again after this long.
const BUSY: i64 = 10 * 60_000;
/// After a refusal that no event may follow; doubled each time.
const REFUSED: i64 = 2 * 60_000;
const REFUSED_MAX: i64 = 60 * 60_000;
/// No timer notices that the PC slept or that its clock was set.
const LONGEST_SLEEP: i64 = 60 * 60_000;

/// A project's settle script to run for a chat that settled.
pub struct SettleScript {
    pub thread: OrchestrationV2AppThread,
    /// The chat's worktree, which exists.
    pub worktree: String,
    /// Whether the command may still be written to its shell: the user can reopen the chat while
    /// the shell starts.
    pub may_write: Arc<dyn Fn() -> bool + Send + Sync>,
}

pub enum ScriptRun {
    /// The project has none, or this chat may not run it.
    NotStarted,
    Started {
        /// Whether its command reached the shell.
        written: BoxFuture<'static, bool>,
        /// When it ended. Dropping this may end the script.
        completed: BoxFuture<'static, ()>,
    },
}

/// What settling needs of the terminals.
pub trait Host: Send + Sync {
    /// Whether a program runs in a terminal of the chat.
    fn has_running_program<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, bool>;

    /// Closes the terminals of a chat that settled.
    fn close_terminals<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, ()>;

    fn run_settle_script(
        &self,
        script: SettleScript,
    ) -> BoxFuture<'_, Result<ScriptRun, Box<dyn std::error::Error + Send + Sync>>>;
}

/// The settings that decide about settling.
type Chosen = (Rules, HashMap<ProjectId, Rules>);

fn chosen(settings: &ServerSettings) -> Chosen {
    let projects = settings.project_settings_overrides.keys();
    (
        Rules {
            after_days: settings.sidebar_auto_settle_after_days,
            on_merge: settings.sidebar_auto_settle_on_merge,
            keep_pull_requests: settings.sidebar_auto_settle_keep_pull_requests,
        },
        projects
            .map(|project| (project.clone(), Rules::of(settings, project)))
            .collect(),
    )
}

/// Settles chats. Clones share everything.
#[derive(Clone)]
pub struct Settling {
    env: Env,
    commands: Arc<dyn CommandSink>,
    pulls: PullRequests,
    host: Arc<dyn Host>,
    scripts: Arc<Scripts>,
    /// Changed when a setting that decides about settling did.
    chosen: Arc<Mutex<Chosen>>,
    changed: Arc<Notify>,
    #[cfg(feature = "testing")]
    quiet: Arc<Quiet>,
}

/// How far the loop got, for tests that move the clock themselves.
#[cfg(feature = "testing")]
#[derive(Default)]
struct Quiet {
    asked: std::sync::atomic::AtomicU64,
    done: tokio::sync::watch::Sender<(u64, Option<i64>)>,
}

/// What the loop knows about the open chats. All of it is found again at a start, except which
/// run just ended: a quiet run settles its chat then or not at all.
#[derive(Default)]
struct Waiting {
    /// To look at now, with the run that just ended.
    touched: HashMap<ThreadId, Option<RunId>>,
    due: BTreeSet<(i64, ThreadId)>,
    due_at: HashMap<ThreadId, i64>,
    /// How long a chat whose settlement was refused waits.
    refused: HashMap<ThreadId, i64>,
    /// The run a chat works on: its finished tools end no background work.
    running: HashMap<ThreadId, RunId>,
    /// Settled or gone: their subagents may follow.
    parents: HashSet<ThreadId>,
}

impl Waiting {
    fn touch(&mut self, thread_id: &ThreadId) {
        self.refused.remove(thread_id);
        self.touched.entry(thread_id.clone()).or_default();
    }

    fn set_due(&mut self, thread_id: &ThreadId, at: Option<i64>) {
        if let Some(old) = self.due_at.remove(thread_id) {
            self.due.remove(&(old, thread_id.clone()));
        }
        if let Some(at) = at {
            self.due_at.insert(thread_id.clone(), at);
            self.due.insert((at, thread_id.clone()));
        }
    }

    fn take_due(&mut self, now: i64) {
        while let Some((at, thread_id)) = self.due.first().cloned()
            && at <= now
        {
            self.set_due(&thread_id, None);
            self.touched.entry(thread_id).or_default();
        }
    }
}

impl Settling {
    /// Reads which settle scripts still wait, so that cleanup spares their worktrees from the
    /// start.
    ///
    /// # Errors
    /// When the store cannot be read.
    pub async fn open(
        env: Env,
        commands: Arc<dyn CommandSink>,
        pulls: PullRequests,
        host: Arc<dyn Host>,
    ) -> Result<Self, Error> {
        Ok(Self {
            scripts: Arc::new(Scripts::load(&env.store).await?),
            chosen: Arc::new(Mutex::new(chosen(&env.settings.settings()))),
            changed: Arc::default(),
            #[cfg(feature = "testing")]
            quiet: Arc::default(),
            env,
            commands,
            pulls,
            host,
        })
    }

    /// Whether the settle script of the chat waits or runs, so that its worktree must stay.
    #[must_use]
    pub fn script_waits(&self, thread_id: &ThreadId) -> bool {
        self.scripts.waits(thread_id)
    }

    /// Call it after every change of the settings; it looks for itself whether it matters.
    pub fn settings_changed(&self) {
        let now = chosen(&self.env.settings.settings());
        let mut chosen = self.chosen.lock().unwrap_or_else(PoisonError::into_inner);
        if *chosen != now {
            *chosen = now;
            self.changed.notify_one();
        }
    }

    /// Waits until everything due by the clock is done, and says when something is due next.
    #[cfg(feature = "testing")]
    pub async fn quiet(&self) -> Option<i64> {
        use std::sync::atomic::Ordering::SeqCst;
        let mut done = self.quiet.done.subscribe();
        let asked = self.quiet.asked.fetch_add(1, SeqCst) + 1;
        self.changed.notify_one();
        let next = done
            .wait_for(|(done, _)| *done >= asked)
            .await
            .ok()
            .and_then(|state| state.1);
        self.scripts.quiet().await;
        next
    }

    /// Settles until the future is dropped. Call it once recovery has run.
    ///
    /// # Errors
    /// When the store cannot be read at the start.
    pub async fn run(&self) -> Result<(), Error> {
        tokio::select! {
            result = self.settle_chats() => result,
            () = self.run_scripts() => Ok(()),
        }
    }

    async fn settle_chats(&self) -> Result<(), Error> {
        let mut published = self.env.store.subscribe();
        let mut waiting = Waiting::default();
        let mut closing: JoinSet<()> = JoinSet::new();
        let mut known = None;
        loop {
            #[cfg(feature = "testing")]
            let asked = self.quiet.asked.load(std::sync::atomic::Ordering::SeqCst);
            loop {
                match published.try_recv() {
                    Ok(publication) => {
                        self.publication(&publication, &mut waiting, &mut closing)
                            .await;
                    }
                    Err(TryRecvError::Lagged(_)) => known = None,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Closed) => return Ok(()),
                }
            }
            let chosen = self
                .chosen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            // At the start and after a change of the settings, every open chat.
            if known.as_ref() != Some(&chosen) {
                let open = self
                    .env
                    .store
                    .read(|conn| candidates::ids(conn, candidates::OPEN, []));
                for thread_id in open.await? {
                    waiting.touch(&thread_id);
                }
                known = Some(chosen);
            }
            for parent in std::mem::take(&mut waiting.parents) {
                let children = self.env.store.read(move |conn| {
                    candidates::ids(conn, candidates::OPEN_CHILDREN, [parent.as_str()])
                });
                match children.await {
                    Ok(children) => children.iter().for_each(|child| waiting.touch(child)),
                    Err(error) => tracing::warn!(%error, "the subagents of a chat were not read"),
                }
            }
            waiting.take_due(self.now());
            for (thread_id, just_ended) in std::mem::take(&mut waiting.touched) {
                let next = self
                    .look_at(&thread_id, just_ended.as_ref(), &mut waiting)
                    .await;
                let next = next.unwrap_or_else(|error| {
                    tracing::warn!(thread = %thread_id, %error, "whether a chat settles was not found out");
                    Some(self.now() + REFUSED_MAX)
                });
                waiting.set_due(&thread_id, next);
            }
            let wake = waiting.due.first().map(|(at, _)| *at);
            #[cfg(feature = "testing")]
            if published.is_empty() && closing.is_empty() {
                self.quiet.done.send_replace((asked, wake));
            }
            let sleep = wake.map(|at| {
                let millis = at.saturating_sub(self.now()).clamp(0, LONGEST_SLEEP);
                std::time::Duration::from_millis(millis.unsigned_abs())
            });
            tokio::select! {
                publication = published.recv() => match publication {
                    Ok(publication) => {
                        self.publication(&publication, &mut waiting, &mut closing).await;
                    }
                    Err(RecvError::Lagged(_)) => known = None,
                    Err(RecvError::Closed) => return Ok(()),
                },
                Some(_) = closing.join_next() => {}
                () = self.changed.notified() => {}
                () = async {
                    match sleep {
                        Some(sleep) => tokio::time::sleep(sleep).await,
                        None => std::future::pending().await,
                    }
                } => {}
            }
        }
    }

    fn now(&self) -> i64 {
        self.env.clock.now().epoch_millis()
    }

    async fn publication(
        &self,
        publication: &Publication,
        waiting: &mut Waiting,
        closing: &mut JoinSet<()>,
    ) {
        for stored in &publication.events {
            match &stored.event {
                DomainEvent::ThreadCreated(event) => waiting.touch(&event.thread_id),
                DomainEvent::ThreadPullRequestLinkUpdated(event) => waiting.touch(&event.thread_id),
                DomainEvent::ThreadArchived(event) => {
                    self.thread_changed(event.r#type, &event.payload, waiting, closing)
                        .await;
                }
                DomainEvent::RunCreated(event) => {
                    if event.payload.status == RunStatus::Running {
                        let run_id = event.payload.id.clone();
                        waiting.running.insert(event.thread_id.clone(), run_id);
                    }
                }
                DomainEvent::RunUpdated(event) => {
                    let (thread_id, run) = (&event.thread_id, &event.payload);
                    if run.status == RunStatus::Running {
                        waiting.running.insert(thread_id.clone(), run.id.clone());
                    } else if waiting.running.get(thread_id) == Some(&run.id) {
                        waiting.running.remove(thread_id);
                    }
                    if is_terminal_run(run.status) {
                        waiting.touch(thread_id);
                    }
                    if run.status == RunStatus::Completed {
                        let ended = Some(run.id.clone());
                        waiting.touched.insert(thread_id.clone(), ended);
                    }
                }
                DomainEvent::SubagentUpdated(event) => {
                    let task = &event.payload;
                    if !is_active(task.status) {
                        waiting.touch(&event.thread_id);
                        // Its own chat may go once the parent has the result.
                        if let Some(child) = &task.child_thread_id {
                            waiting.touch(child);
                        }
                    }
                }
                DomainEvent::ProviderThreadUpdated(event) => {
                    if !holds_completion_tasks(&event.payload.pending_background_tasks) {
                        waiting.touch(&event.thread_id);
                    }
                }
                DomainEvent::TurnItemUpdated(event) => {
                    let item = &event.payload;
                    let is_foreground = item
                        .item_run_id()
                        .is_some_and(|run| waiting.running.get(&event.thread_id) == Some(run));
                    if !is_foreground
                        && BACKGROUND_ITEM_TYPES.contains(&item.item_type())
                        && !is_active(*item.item_status())
                    {
                        waiting.touch(&event.thread_id);
                    }
                }
                DomainEvent::RuntimeRequestUpdated(event) => waiting.touch(&event.thread_id),
                DomainEvent::ProviderSessionAttached(event) => {
                    use OrchestrationV2ProviderSessionStatus::{Running, Starting};
                    if !matches!(event.payload.status, Starting | Running) {
                        waiting.touch(&event.thread_id);
                    }
                }
                DomainEvent::ProviderSessionDetached(event) => waiting.touch(&event.thread_id),
                DomainEvent::RunBackgroundWorkCancelled(event) => waiting.touch(&event.thread_id),
                _ => {}
            }
        }
    }

    async fn thread_changed(
        &self,
        kind: ThreadEvent,
        thread: &OrchestrationV2AppThread,
        waiting: &mut Waiting,
        closing: &mut JoinSet<()>,
    ) {
        match kind {
            ThreadEvent::ThreadSettled => {
                waiting.parents.insert(thread.id.clone());
                self.scripts.settled(thread);
                self.scripts.retry();
                let (host, scripts) = (Arc::clone(&self.host), Arc::clone(&self.scripts));
                let thread_id = thread.id.clone();
                closing.spawn(async move {
                    host.close_terminals(&thread_id).await;
                    scripts.closed(&thread_id);
                });
            }
            ThreadEvent::ThreadArchived | ThreadEvent::ThreadDeleted => {
                waiting.parents.insert(thread.id.clone());
                waiting.running.remove(&thread.id);
                self.scripts.check(&self.env.store, &thread.id).await;
            }
            ThreadEvent::ThreadUnsettled | ThreadEvent::ThreadMetadataUpdated => {
                self.scripts.check(&self.env.store, &thread.id).await;
            }
            _ => {}
        }
        waiting.touch(&thread.id);
    }

    /// Settles the chat if it is due. Returns when to look again, unless something happens.
    async fn look_at(
        &self,
        thread_id: &ThreadId,
        just_ended: Option<&RunId>,
        waiting: &mut Waiting,
    ) -> Result<Option<i64>, Error> {
        let Some(mut candidate) = self.read(thread_id).await? else {
            return Ok(None);
        };
        let settings = self.env.settings.settings();
        let rules = Rules::of(&settings, &candidate.thread.project_id);
        // Whether an open pull request keeps the chat is asked for before it goes for good.
        if rules.keep_pull_requests
            && candidate.thread.branch.is_some()
            && candidate
                .thread
                .branch_pull_request
                .as_ref()
                .is_none_or(Option::is_none)
            && links_of(&candidate.thread).is_empty()
            && let Verdict::Settle { at: Some(_), .. } =
                judge(&candidate, None, rules, true, self.now())
        {
            self.pulls.look_up(thread_id).await;
            match self.read(thread_id).await? {
                Some(read) => candidate = read,
                None => return Ok(None),
            }
        }
        let mut verdict = judge(&candidate, just_ended, rules, true, self.now());
        if let Verdict::Settle {
            by_branch: true, ..
        } = verdict
            && self.is_linked_elsewhere(&candidate.thread).await?
        {
            verdict = judge(&candidate, just_ended, rules, false, self.now());
        }
        let at = match verdict {
            Verdict::Wait => return Ok(None),
            Verdict::Later(at) => return Ok(Some(at)),
            Verdict::Settle { at, .. } => at,
        };
        if self.host.has_running_program(thread_id).await {
            return Ok(Some(self.now() + BUSY));
        }
        match self.settle(&candidate.thread, at).await {
            Ok(()) => {
                waiting.refused.remove(thread_id);
                Ok(None)
            }
            // What refused it may pass without an event, as a held queue does.
            Err(error) => {
                tracing::info!(thread = %thread_id, %error, "a chat was not settled");
                let wait = waiting
                    .refused
                    .get(thread_id)
                    .map_or(REFUSED, |wait| wait * 2);
                let wait = wait.min(REFUSED_MAX);
                waiting.refused.insert(thread_id.clone(), wait);
                Ok(Some(self.now() + wait))
            }
        }
    }

    async fn read(&self, thread_id: &ThreadId) -> Result<Option<Candidate>, Error> {
        let id = thread_id.clone();
        let read = move |conn: &_| candidates::read(conn, &id);
        self.env.store.read(read).await
    }

    /// A pull request that another chat has as its own says nothing about this one.
    async fn is_linked_elsewhere(&self, thread: &OrchestrationV2AppThread) -> Result<bool, Error> {
        let Some(branch) = thread.branch_pull_request.as_ref().and_then(Option::as_ref) else {
            return Ok(false);
        };
        let pull = pull_ref(&legacy_link(branch));
        self.env
            .store
            .read(move |conn| is_linked(conn, &pull))
            .await
    }

    async fn settle(
        &self,
        thread: &OrchestrationV2AppThread,
        at: Option<i64>,
    ) -> Result<(), Error> {
        let invalid = |table| {
            move |error: &dyn std::fmt::Display| Error::StoredRecord {
                table,
                cause: error.to_string(),
            }
        };
        let id = self.env.ids.allocate(IdRequest::Command {
            fixture_name: "settling",
            command_name: "auto-settle",
        });
        let command_id = CommandId::new(format!("server:auto-settle:{}:{id}", thread.id))
            .map_err(|error| invalid("receipts")(&error))?;
        let settled_at = at
            .map(DateTimeUtc::from_epoch_millis)
            .transpose()
            .map_err(|error| invalid("threads")(&error))?;
        let command =
            OrchestrationV2Command::ThreadAutoSettle(OrchestrationV2CommandThreadAutoSettle {
                r#type: lit::ThreadAutoSettle,
                command_id,
                thread_id: thread.id.clone(),
                snapshot_at: thread.updated_at,
                settled_at,
            });
        self.commands.dispatch(command.into()).await.map(|_| ())
    }
}

fn judge(
    candidate: &Candidate,
    just_ended: Option<&RunId>,
    rules: Rules,
    with_branch: bool,
    now: i64,
) -> Verdict {
    let branch = candidate.thread.branch_pull_request.as_ref();
    let branch = branch.and_then(Option::as_ref).filter(|_| with_branch);
    let facts = Facts {
        thread: &candidate.thread,
        shell: &candidate.shell,
        resumed_at: candidate.resumed_at,
        branch: branch.and_then(|branch| branch.snapshot.as_ref()),
        just_ended,
    };
    rules::verdict(&facts, rules, now)
}

fn is_active(status: ItemStatus) -> bool {
    matches!(
        status,
        ItemStatus::Pending | ItemStatus::Running | ItemStatus::Waiting
    )
}
