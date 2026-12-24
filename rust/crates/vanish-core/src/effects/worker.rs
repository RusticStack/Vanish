//! Claiming, running and settling outbox rows (`EffectWorker.ts`).
//!
//! One task per lane. It waits for a commit that queued or settled an effect, for one of its
//! executions to end, or for the next row that is waiting out a retry delay. With nothing
//! queued and nothing running it holds no timer and reads nothing.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::{mpsc, watch};
use tokio::task::{Id, JoinSet};
use tokio::time::Instant;

use crate::model::{
    BoxFuture, ClaimOptions, DelegateFilter, Effect, EffectLane, EffectRequest, EffectType, Error,
    ProviderErrorKind,
};
use crate::store::{Store, reads};
use crate::supervise;

use super::{LaneLimits, lane_limits};

/// Attempts before an effect fails.
pub const MAX_ATTEMPTS: u32 = 5;
/// Attempts before an effect that owns a starting run fails that run.
pub const STARTING_RUN_ATTEMPTS: u32 = 10;
/// The longest wait between two attempts.
const MAX_RETRY_DELAY: Duration = Duration::from_secs(30);
/// Wait after a claim that failed, so that a broken database is not read in a loop.
const CLAIM_COOL_DOWN: Duration = Duration::from_secs(1);
/// Settlement writes are tried this often before the row is given up on.
const SETTLE_TRIES: u32 = 5;
const SETTLE_WAIT: Duration = Duration::from_millis(100);

/// Why one execution did not succeed.
#[derive(Debug)]
pub enum Failure {
    Error(Error),
    /// The run's records are gone: retrying cannot repair that, so the effect fails.
    RunStateMissing(String),
    /// The attempt took longer than its effect type may.
    TimedOut(Duration),
    /// What the effect could not do, in today's words.
    Execution(String),
    /// A delegated start whose account lost its room before the prompt went out. It waits
    /// again inside the same attempt and never reaches the outbox.
    NotAdmitted,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Error(error)
    }
}

impl From<vanish_git::VcsError> for Failure {
    fn from(error: vanish_git::VcsError) -> Self {
        Self::Execution(error.to_string())
    }
}

impl From<crate::model::ProviderError> for Failure {
    fn from(error: crate::model::ProviderError) -> Self {
        Self::Error(Error::Provider(error))
    }
}

impl Failure {
    /// What the row's `last_error` and the log say.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::RunStateMissing(message) | Self::Execution(message) => message.clone(),
            Self::TimedOut(limit) => format!("Timed out after {}s.", limit.as_secs()),
            Self::NotAdmitted => "The turn has to wait for its account.".to_owned(),
            Self::Error(error) => describe(error),
        }
    }
}

/// An error with its cause, which many of today's errors keep out of their message.
#[must_use]
pub fn describe(error: &Error) -> String {
    let cause = match error {
        Error::Dispatch { cause, .. }
        | Error::CommandRejected { cause, .. }
        | Error::Projection { cause, .. }
        | Error::ProviderAdapter { cause, .. } => cause.as_deref(),
        Error::Provider(error) => error.cause.as_deref(),
        Error::EventSinkWrite { cause, .. } | Error::EffectOutbox { cause, .. } => {
            Some(cause.as_str())
        }
        _ => None,
    };
    match cause {
        Some(cause) => format!("{}: {error} {cause}", error.tag()),
        None => format!("{}: {error}", error.tag()),
    }
}

/// How long one attempt may take. Turns are limited until they have started, not while they
/// run; their limit leaves room for a worktree's setup script.
#[must_use]
pub const fn time_limit(kind: EffectType) -> Duration {
    let seconds = match kind {
        EffectType::ProviderTurnStart | EffectType::ProviderTurnRestart => 30 * 60,
        EffectType::CheckpointCapture
        | EffectType::ProviderThreadRollback
        | EffectType::ThreadContentPurge => 15 * 60,
        EffectType::ProviderTurnSteer => 10 * 60,
        EffectType::ThreadTitleGenerate
        | EffectType::ScheduledTasksCleanup
        | EffectType::TerminalCleanup
        | EffectType::PreviewCleanup
        | EffectType::AttachmentCleanup => 5 * 60,
        EffectType::ProviderRuntimeContinue
        | EffectType::ProviderSessionDetach
        | EffectType::ProviderTurnInterrupt
        | EffectType::RuntimeRequestRespond => 2 * 60,
        EffectType::ProviderSessionApplyModelSelection
        | EffectType::ProviderSessionApplyThreadTitle => 60,
        EffectType::DelegatedTasksStop => 30,
    };
    Duration::from_secs(seconds)
}

/// The run an effect is starting. Its failure must not leave that run waiting forever.
#[must_use]
pub fn starting_run(request: &EffectRequest) -> Option<&vanish_contracts::RunId> {
    match request {
        EffectRequest::ProviderTurnStart { run_id }
        | EffectRequest::ProviderTurnRestart { run_id, .. } => Some(run_id),
        EffectRequest::ProviderSessionDetach { handoff_run_id, .. } => handoff_run_id.as_ref(),
        _ => None,
    }
}

/// `tokio::time::timeout` that stands still while a turn start waits for its turn (a quota
/// may take days to reset), and starts over when it goes on. `None` when the limit passed.
async fn limited<T>(
    limit: Duration,
    waiting: Option<watch::Receiver<bool>>,
    work: impl Future<Output = T>,
) -> Option<T> {
    let Some(mut waiting) = waiting else {
        return tokio::time::timeout(limit, work).await.ok();
    };
    let mut work = std::pin::pin!(work);
    let mut open = true;
    loop {
        let paused = open && *waiting.borrow_and_update();
        tokio::select! {
            biased;
            output = &mut work => return Some(output),
            changed = waiting.changed(), if open => open = changed.is_ok(),
            () = tokio::time::sleep(limit), if !paused => return None,
        }
    }
}

/// The place in the turns lane of one turn start, for [`super::Launches`].
#[derive(Clone)]
pub struct LaunchSlot {
    /// Starts the lane runs at once, less one for the user's own turns.
    pub capacity: usize,
    key: u64,
    released: mpsc::UnboundedSender<u64>,
    /// True while the start waits for its turn: the time limit of the attempt stands still.
    waiting: Arc<watch::Sender<bool>>,
    /// Set for a resend after a restart, whose attempt does not count while it waits.
    resend: Option<(Store, Arc<dyn crate::model::Clock>, String)>,
}

impl LaunchSlot {
    /// A slot of no lane.
    #[cfg(test)]
    pub(super) fn detached(capacity: usize) -> Self {
        Self {
            capacity,
            key: 0,
            released: mpsc::unbounded_channel().0,
            waiting: Arc::new(watch::Sender::new(false)),
            resend: None,
        }
    }

    /// The start waits for its turn: the lane may take other work in its place.
    pub fn release(&self) {
        // A lane that stopped has no slots to give.
        let _ = self.released.send(self.key);
    }

    /// Called around every wait for a turn. The time limit does not count the wait, and a
    /// resend that waits is marked so that a restart does not count its attempt.
    pub async fn set_resend_waiting(&self, waiting: bool) -> Result<(), Error> {
        self.waiting.send_replace(waiting);
        let Some((store, clock, effect_id)) = self.resend.clone() else {
            return Ok(());
        };
        let now = clock.now();
        store
            .transact(move |tx| tx.set_resend_waiting(&effect_id, waiting, now))
            .await
    }
}

/// What the worker runs. [`super::Effects`] is the one that does real work.
pub trait Execute: Send + Sync + 'static {
    fn execute<'a>(
        &'a self,
        effect: &'a Effect,
        will_retry: bool,
        slot: Option<LaunchSlot>,
    ) -> BoxFuture<'a, Result<(), Failure>>;

    /// Ends the run an effect was starting, after its last attempt. Does nothing when the run
    /// is no longer starting.
    fn fail_starting_run<'a>(&'a self, effect: &'a Effect) -> BoxFuture<'a, Result<(), Failure>>;

    /// Providers and models whose delegated turns wait for account quota.
    fn quota_blocks(&self) -> BoxFuture<'_, Vec<(String, Option<String>)>> {
        Box::pin(async { Vec::new() })
    }

    /// Resolves when [`Execute::quota_blocks`] may have shrunk.
    fn quota_changed(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::pending())
    }
}

#[derive(Clone)]
pub struct Worker {
    pub store: Store,
    pub clock: Arc<dyn crate::model::Clock>,
    pub execute: Arc<dyn Execute>,
    /// Lane loop passes, so that tests can show that an idle worker makes none.
    pub passes: Arc<AtomicU64>,
}

/// One execution of a lane.
struct Running {
    key: u64,
    effect: Effect,
}

impl Worker {
    /// Runs every lane until the future is dropped; its executions stop with it, and their rows
    /// stay running for [`crate::store::Tx::reconcile_after_process_loss`].
    pub async fn run(&self, limits: impl Fn(EffectLane) -> LaneLimits) {
        let mut lanes = JoinSet::new();
        for lane in EffectLane::ALL {
            let (worker, limits) = (self.clone(), limits(lane));
            let mut died = false;
            lanes.spawn(supervise::keep("work queued by commands", move || {
                let (worker, again) = (worker.clone(), std::mem::replace(&mut died, true));
                async move {
                    if again {
                        worker.take_back(lane).await?;
                    }
                    worker.run_lane(lane, limits).await;
                    Ok::<_, Error>(())
                }
            }));
        }
        // A lane never ends by itself.
        while lanes.join_next().await.is_some() {}
    }

    /// The executions of a lane that died went with it. Left running, their rows would hold back
    /// every later effect of their threads.
    async fn take_back(&self, lane: EffectLane) -> Result<(), Error> {
        let lost = self
            .store
            .read(move |conn| reads::running_effects(conn, lane))
            .await?;
        for effect in lost {
            self.recover_unsettled(&effect, "The worker panicked.").await;
        }
        Ok(())
    }

    async fn run_lane(self, lane: EffectLane, limits: LaneLimits) {
        let (released_tx, mut released) = mpsc::unbounded_channel();
        let mut running: JoinSet<()> = JoinSet::new();
        let mut meta: HashMap<Id, Running> = HashMap::new();
        // Executions that still count against `running`, and when each stops counting.
        let mut soft: HashMap<u64, Instant> = HashMap::new();
        let mut next_key = 0_u64;
        loop {
            self.passes.fetch_add(1, Ordering::Relaxed);
            let mut due = None;
            let mut blocked_by_quota = false;
            while soft.len() < limits.running && running.len() < limits.hard_cap {
                let options = self.claim_options(lane, limits, running.len()).await;
                blocked_by_quota = matches!(
                    options.delegate_filter,
                    Some(DelegateFilter::Blocked(ref blocked)) if !blocked.is_empty()
                );
                match self.claim(options.clone()).await {
                    Ok(Some(effect)) => {
                        next_key += 1;
                        let key = next_key;
                        soft.insert(key, Instant::now() + limits.slot_wait);
                        let slot = (lane == EffectLane::Turns).then(|| LaunchSlot {
                            capacity: limits.running.min(limits.hard_cap).saturating_sub(1).max(1),
                            key,
                            released: released_tx.clone(),
                            waiting: Arc::new(watch::Sender::new(false)),
                            resend: resend_of(&effect).then(|| {
                                (self.store.clone(), self.clock.clone(), effect.id.clone())
                            }),
                        });
                        let task = running.spawn(self.clone().attempt(effect.clone(), slot));
                        meta.insert(task.id(), Running { key, effect });
                    }
                    Ok(None) => {
                        due = self.due(options).await;
                        break;
                    }
                    Err(error) => {
                        tracing::warn!(%error, ?lane, "Failed to claim an effect");
                        due = Some(Instant::now() + CLAIM_COOL_DOWN);
                        break;
                    }
                }
            }
            // A slot that waited long enough stops counting; that only matters when it frees room.
            let slot_deadline = (soft.len() >= limits.running && running.len() < limits.hard_cap)
                .then(|| soft.values().min().copied())
                .flatten();
            tokio::select! {
                () = self.store.lane_ready(lane) => {}
                Some(done) = running.join_next_with_id() => {
                    let (id, failed) = match done {
                        Ok((id, ())) => (id, None),
                        Err(error) => (error.id(), Some(error.to_string())),
                    };
                    if let Some(finished) = meta.remove(&id) {
                        soft.remove(&finished.key);
                        if let Some(error) = failed {
                            self.recover_unsettled(&finished.effect, &error).await;
                        }
                    }
                }
                Some(key) = released.recv() => {
                    soft.remove(&key);
                }
                () = sleep_until(slot_deadline) => {
                    let now = Instant::now();
                    soft.retain(|_, deadline| *deadline > now);
                }
                () = sleep_until(due) => {}
                () = self.quota_changed(blocked_by_quota) => {}
            }
        }
    }

    async fn quota_changed(&self, blocked: bool) {
        if blocked {
            self.execute.quota_changed().await;
        } else {
            std::future::pending::<()>().await;
        }
    }

    /// Holds back agent-started turns when the lane is nearly full or their account is at its
    /// limit.
    async fn claim_options(
        &self,
        lane: EffectLane,
        limits: LaneLimits,
        in_flight: usize,
    ) -> ClaimOptions {
        let free = limits.hard_cap.saturating_sub(in_flight);
        let delegate_filter = if lane != EffectLane::Turns || limits.hard_cap <= 1 {
            None
        } else if free <= 1 {
            Some(DelegateFilter::Foreground)
        } else if free == 2 && limits.hard_cap > 2 {
            Some(DelegateFilter::Blocked(self.execute.quota_blocks().await))
        } else {
            None
        };
        ClaimOptions {
            lane: Some(lane),
            delegate_filter,
            exclude_restart_continuations: false,
        }
    }

    async fn claim(&self, options: ClaimOptions) -> Result<Option<Effect>, Error> {
        let now = self.clock.now();
        // A read first: an idle wake-up needs no write transaction.
        let peek = options.clone();
        let waiting = self
            .store
            .read(move |conn| reads::next_claimable_at(conn, &peek, now))
            .await?;
        if waiting.is_none_or(|at| at > now) {
            return Ok(None);
        }
        self.store
            .transact(move |tx| tx.claim_next(&options, now))
            .await
    }

    /// When the next row these options could take becomes available.
    async fn due(&self, options: ClaimOptions) -> Option<Instant> {
        let now = self.clock.now();
        let next = self
            .store
            .read(move |conn| reads::next_claimable_at(conn, &options, now))
            .await;
        match next {
            Ok(Some(at)) => {
                let wait = at.epoch_millis() - self.clock.now().epoch_millis();
                let wait = u64::try_from(wait).unwrap_or(0).max(25);
                Some(Instant::now() + Duration::from_millis(wait))
            }
            Ok(None) => None,
            Err(error) => {
                tracing::warn!(%error, "Failed to read the next effect deadline");
                Some(Instant::now() + CLAIM_COOL_DOWN)
            }
        }
    }

    /// One claimed row from execution to settlement. A commit that cancels it stops it.
    async fn attempt(self, effect: Effect, slot: Option<LaunchSlot>) {
        let will_retry = effect.attempt_count < MAX_ATTEMPTS;
        let kind = effect.request.effect_type();
        let limit = time_limit(kind);
        let waiting = slot.as_ref().map(|slot| slot.waiting.subscribe());
        let execution = limited(
            limit,
            waiting,
            self.execute.execute(&effect, will_retry, slot),
        );
        let outcome = tokio::select! {
            biased;
            () = self.store.effect_cancelled(&effect.id) => return,
            outcome = execution => outcome.unwrap_or_else(|| Err(Failure::TimedOut(limit))),
        };
        match outcome {
            Ok(()) => self.settle_success(&effect).await,
            Err(failure) => self.settle_failure(&effect, failure).await,
        }
    }

    async fn settle_success(&self, effect: &Effect) {
        let id = effect.id.clone();
        let now = self.clock.now();
        if let Err(error) = self.settle(move |tx| tx.succeed(&id, now)).await {
            self.recover_unsettled(effect, &describe(&error)).await;
        }
    }

    async fn settle_failure(&self, effect: &Effect, failure: Failure) {
        let kind = effect.request.effect_type();
        // The turn had ended before the Stop reached it.
        if kind == EffectType::ProviderTurnInterrupt
            && matches!(&failure, Failure::Error(Error::Provider(error))
                if error.kind == ProviderErrorKind::NothingToInterrupt)
        {
            return self.settle_success(effect).await;
        }
        let mut message = failure.describe();
        tracing::warn!(
            effect_id = %effect.id,
            effect_type = kind.as_str(),
            attempt_count = effect.attempt_count,
            error = %message,
            "Effect execution failed"
        );
        let starting = starting_run(&effect.request).is_some();
        let gives_up = effect.attempt_count >= MAX_ATTEMPTS
            && (!starting || matches!(failure, Failure::RunStateMissing(_)));
        let mut fails = gives_up;
        if !gives_up && starting && effect.attempt_count >= STARTING_RUN_ATTEMPTS {
            match self.execute.fail_starting_run(effect).await {
                Ok(()) => fails = true,
                // Without the run settled, the row must stay its owner.
                Err(error) => message = error.describe(),
            }
        }
        let id = effect.id.clone();
        let now = self.clock.now();
        let delay = retry_delay(effect.attempt_count);
        let due = vanish_contracts::DateTimeUtc::from_epoch_millis(
            now.epoch_millis().saturating_add(millis(delay)),
        )
        .unwrap_or(now);
        let settled = self
            .settle(move |tx| {
                if fails {
                    tx.fail(&id, &message, now)
                } else {
                    tx.retry(&id, &message, due, now)
                }
            })
            .await;
        if let Err(error) = settled {
            self.recover_unsettled(effect, &describe(&error)).await;
        }
    }

    /// The row could not be settled, or its execution died. A running row holds back every later
    /// effect of its thread until a restart, so it goes back to pending when running it twice is
    /// safe and fails otherwise.
    async fn recover_unsettled(&self, effect: &Effect, cause: &str) {
        let id = effect.id.clone();
        let now = self.clock.now();
        let bound = effect.request.effect_type().is_process_bound();
        let message = if bound {
            format!(
                "Worker failed to settle a process-bound effect after execution started: {cause}"
            )
        } else {
            format!("Worker failed before settling the claimed effect: {cause}")
        };
        let result = self
            .settle(move |tx| {
                if bound {
                    tx.fail(&id, &message, now)
                } else {
                    tx.retry(&id, &message, now, now)
                }
            })
            .await;
        if let Err(error) = result {
            tracing::error!(effect_id = %effect.id, %error, "Failed to settle an effect");
        }
    }

    async fn settle<F>(&self, write: F) -> Result<bool, Error>
    where
        F: Fn(&mut crate::store::Tx<'_>) -> Result<bool, Error> + Send + Sync + 'static,
    {
        let write = Arc::new(write);
        let mut tries = 1;
        loop {
            let write = write.clone();
            match self.store.transact(move |tx| write(tx)).await {
                Err(Error::Database(error)) if tries < SETTLE_TRIES => {
                    tracing::warn!(%error, "Retrying an effect settlement");
                    tries += 1;
                    tokio::time::sleep(SETTLE_WAIT).await;
                }
                result => return result,
            }
        }
    }
}

/// A resend after a restart waits for its account without using up an attempt.
fn resend_of(effect: &Effect) -> bool {
    matches!(&effect.request, EffectRequest::ProviderTurnStart { run_id }
        if effect.attempt_count == 1
            && effect.command_id.as_str().strip_prefix("command:restart-resend:")
                == Some(run_id.as_str()))
}

fn retry_delay(attempt: u32) -> Duration {
    let factor = 1_u32
        .checked_shl(attempt.saturating_sub(1))
        .unwrap_or(u32::MAX);
    Duration::from_millis(100)
        .saturating_mul(factor)
        .min(MAX_RETRY_DELAY)
}

fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

#[must_use]
pub const fn default_limits(lane: EffectLane) -> LaneLimits {
    lane_limits(lane)
}
