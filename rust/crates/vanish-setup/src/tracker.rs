//! What clients see while a thread's worktree is made, and who holds a worktree meanwhile.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use vanish_contracts::{
    DateTimeUtc, ThreadId, WorktreeSetupPhase as Phase, WorktreeSetupSnapshot as Snapshot,
    WorktreeSetupStage as Stage, WorktreeSetupStageId as StageId,
    WorktreeSetupStageStatus as StageStatus, WorktreeSetupSubscribeInput,
};

use crate::random_hex;
use crate::text::clamp;

const DETAIL_MAX: usize = 200;
const TAIL_LINE_MAX: usize = 400;
const ERROR_MAX: usize = 1_000;
const TAIL_LINES: usize = 4;
/// How long a finished setup is still shown.
const FINISHED_RETENTION: Duration = Duration::from_secs(30);

const STAGE_ORDER: [StageId; 5] = [
    StageId::Fetch,
    StageId::Checkout,
    StageId::Submodules,
    StageId::SetupScript,
    StageId::Agent,
];

/// A new setup.
#[derive(Debug, Clone, Default)]
pub struct Begin {
    pub branch: Option<String>,
    pub base_ref: Option<String>,
    /// Empty for all of them. Their order here does not matter.
    pub stages: Vec<StageId>,
    /// When the check of the project began, if it came before the setup.
    pub project_check_started_at: Option<String>,
    /// Ends the work when a client cancels; `None` when it cannot be cancelled.
    pub stop: Option<CancellationToken>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End<'a> {
    Done,
    Cancelled,
    Failed(Option<&'a str>),
}

struct Setup {
    updates: watch::Sender<Option<Arc<Snapshot>>>,
    /// Goes up over all setups of the thread, so subscribers take the next one's first state.
    sequence: u64,
    attempt: u64,
    stop: Option<CancellationToken>,
}

struct Hold {
    count: usize,
    released: watch::Sender<()>,
}

#[derive(Default)]
struct State {
    setups: HashMap<ThreadId, Setup>,
    holds: HashMap<ThreadId, Hold>,
    failures: HashMap<ThreadId, String>,
    retries: HashMap<ThreadId, Vec<(u64, CancellationToken)>>,
    next_retry: u64,
}

/// The setups under way. Nothing runs and nothing is kept for a thread without one. Clones
/// share everything.
#[derive(Clone, Default)]
pub struct WorktreeSetups {
    state: Arc<Mutex<State>>,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> String {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since.as_millis())
        .ok()
        .and_then(|millis| DateTimeUtc::from_epoch_millis(millis).ok())
        .unwrap_or_default()
        .to_string()
}

fn pending(id: StageId) -> Stage {
    Stage {
        id,
        status: StageStatus::Pending,
        started_at: None,
        ended_at: None,
        percent: None,
        detail: None,
        tail: Vec::new(),
    }
}

impl Setup {
    fn new() -> Self {
        Self {
            updates: watch::Sender::new(None),
            sequence: 0,
            attempt: 0,
            stop: None,
        }
    }

    fn publish(&mut self, mut snapshot: Snapshot) -> Arc<Snapshot> {
        self.sequence += 1;
        snapshot.sequence = self.sequence;
        let snapshot = Arc::new(snapshot);
        self.updates.send_replace(Some(Arc::clone(&snapshot)));
        snapshot
    }

    fn unused(&self) -> bool {
        self.updates.receiver_count() == 0 && self.updates.borrow().is_none()
    }
}

impl WorktreeSetups {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    pub fn begin(&self, thread: &ThreadId, input: Begin) {
        let started_at = now();
        let mut stages: Vec<Stage> = STAGE_ORDER
            .into_iter()
            .filter(|id| input.stages.is_empty() || input.stages.contains(id))
            .map(pending)
            .collect();
        if let Some(checked) = &input.project_check_started_at {
            let check = Stage {
                status: StageStatus::Done,
                started_at: Some(checked.clone()),
                ended_at: Some(started_at.clone()),
                ..pending(StageId::CheckProject)
            };
            stages.insert(0, check);
        }
        let snapshot = Snapshot {
            thread_id: thread.clone(),
            phase: Phase::Running,
            started_at: input.project_check_started_at.unwrap_or(started_at),
            ended_at: None,
            branch: input.branch,
            base_ref: input.base_ref,
            worktree_path: None,
            setup_script: None,
            stages,
            error: None,
            sequence: 0,
            attempt_id: random_hex().ok(),
        };
        let mut state = self.state();
        let setup = state
            .setups
            .entry(thread.clone())
            .or_insert_with(Setup::new);
        setup.attempt += 1;
        setup.stop = input.stop;
        setup.publish(snapshot);
    }

    /// Changes the state of a setup; nothing happens without one.
    pub fn update(
        &self,
        thread: &ThreadId,
        change: impl FnOnce(&mut Snapshot),
    ) -> Option<Arc<Snapshot>> {
        let mut state = self.state();
        let setup = state.setups.get_mut(thread)?;
        let mut snapshot = setup.updates.borrow().as_deref().cloned()?;
        change(&mut snapshot);
        Some(setup.publish(snapshot))
    }

    fn stage(&self, thread: &ThreadId, id: StageId, change: impl FnOnce(&mut Stage)) {
        self.update(thread, |snapshot| {
            if let Some(stage) = snapshot.stages.iter_mut().find(|stage| stage.id == id) {
                change(stage);
            }
        });
    }

    /// Sets a stage's status and times. Without `detail` the earlier one stays.
    pub fn status(
        &self,
        thread: &ThreadId,
        id: StageId,
        status: StageStatus,
        detail: Option<&str>,
    ) {
        let at = now();
        self.stage(thread, id, |stage| {
            let waits = status == StageStatus::Pending;
            if stage.started_at.is_none() && !waits {
                stage.started_at = Some(at.clone());
            }
            if waits || status == StageStatus::Running {
                stage.ended_at = None;
            } else {
                stage.ended_at.get_or_insert(at);
            }
            stage.status = status;
            if let Some(detail) = detail {
                stage.detail = Some(clamp(detail, DETAIL_MAX));
            }
        });
    }

    /// Shows how far a stage is. What is not given stays.
    pub fn progress(
        &self,
        thread: &ThreadId,
        id: StageId,
        percent: Option<u64>,
        detail: Option<&str>,
    ) {
        self.stage(thread, id, |stage| {
            if let Some(percent) = percent {
                stage.percent = Some(percent.min(100));
            }
            if let Some(detail) = detail {
                stage.detail = Some(clamp(detail, DETAIL_MAX));
            }
        });
    }

    /// Adds a line of output; the last four are shown.
    pub fn output_line(&self, thread: &ThreadId, id: StageId, line: &str) {
        self.stage(thread, id, |stage| {
            stage.tail.push(clamp(line, TAIL_LINE_MAX));
            let extra = stage.tail.len().saturating_sub(TAIL_LINES);
            stage.tail.drain(..extra);
        });
    }

    /// Ends the setup. It is shown for another 30 seconds. Needs a Tokio runtime.
    pub fn finish(&self, thread: &ThreadId, end: End<'_>) -> Option<Arc<Snapshot>> {
        let ended_at = now();
        let (phase, stage_status) = match end {
            End::Done => (Phase::Done, StageStatus::Done),
            End::Cancelled => (Phase::Cancelled, StageStatus::Skipped),
            End::Failed(_) => (Phase::Failed, StageStatus::Failed),
        };
        let snapshot = self.update(thread, |snapshot| {
            for stage in &mut snapshot.stages {
                if stage.status == StageStatus::Running {
                    stage.status = stage_status;
                    stage.ended_at = Some(ended_at.clone());
                }
            }
            snapshot.phase = phase;
            snapshot.ended_at = Some(ended_at);
            snapshot.error = match end {
                End::Failed(Some(error)) => Some(clamp(error, ERROR_MAX)),
                _ => None,
            };
        })?;
        let attempt = {
            let mut state = self.state();
            let setup = state.setups.get_mut(thread)?;
            setup.stop = None;
            setup.attempt += 1;
            setup.attempt
        };
        let (setups, thread) = (self.clone(), thread.clone());
        tokio::spawn(async move {
            tokio::time::sleep(FINISHED_RETENTION).await;
            setups.forget(&thread, attempt);
        });
        Some(snapshot)
    }

    fn forget(&self, thread: &ThreadId, attempt: u64) {
        let mut state = self.state();
        let Some(setup) = state.setups.get(thread) else {
            return;
        };
        if setup.attempt != attempt {
            return;
        }
        setup.updates.send_replace(None);
        if setup.unused() {
            state.setups.remove(thread);
        }
    }

    /// Call right before the agent starts, so that a late cancel cannot undo its thread.
    pub fn mark_uncancellable(&self, thread: &ThreadId) {
        if let Some(setup) = self.state().setups.get_mut(thread) {
            setup.stop = None;
        }
    }

    /// Cancels the work and waits until it has cleaned up and ended the setup. False when there
    /// is nothing to cancel.
    pub async fn cancel(&self, thread: &ThreadId) -> bool {
        let mut updates = {
            let state = self.state();
            let Some(setup) = state.setups.get(thread) else {
                return false;
            };
            let running = setup
                .updates
                .borrow()
                .as_ref()
                .is_some_and(|snapshot| snapshot.phase == Phase::Running);
            let Some(stop) = setup.stop.as_ref().filter(|_| running) else {
                return false;
            };
            stop.cancel();
            setup.updates.subscribe()
        };
        let attempt = updates
            .borrow()
            .as_ref()
            .and_then(|snapshot| snapshot.attempt_id.clone());
        let _ = updates
            .wait_for(|snapshot| {
                snapshot.as_ref().is_none_or(|snapshot| {
                    snapshot.phase != Phase::Running || snapshot.attempt_id != attempt
                })
            })
            .await;
        true
    }

    #[must_use]
    pub fn get(&self, thread: &ThreadId) -> Option<Arc<Snapshot>> {
        self.state().setups.get(thread)?.updates.borrow().clone()
    }

    /// The state of a thread's setup now and after every change; a slow reader gets the newest.
    #[must_use]
    pub fn subscribe(&self, input: &WorktreeSetupSubscribeInput) -> Updates {
        let thread = input.thread_id.clone();
        let mut updates = self
            .state()
            .setups
            .entry(thread.clone())
            .or_insert_with(Setup::new)
            .updates
            .subscribe();
        updates.mark_changed();
        Updates {
            setups: self.clone(),
            thread,
            updates: Some(updates),
            project_check: input.include_project_check == Some(true),
        }
    }

    /// Holds a new worktree while it is prepared or taken back.
    #[must_use]
    pub fn hold_workspace(&self, thread: &ThreadId) -> WorkspaceHold {
        let mut state = self.state();
        state.failures.remove(thread);
        let hold = state.holds.entry(thread.clone()).or_insert_with(|| Hold {
            count: 0,
            released: watch::Sender::new(()),
        });
        hold.count += 1;
        WorkspaceHold {
            setups: self.clone(),
            thread: thread.clone(),
        }
    }

    #[must_use]
    pub fn workspace_is_held(&self, thread: &ThreadId) -> bool {
        self.state().holds.contains_key(thread)
    }

    /// Waits until nothing holds the thread's worktree.
    pub async fn workspace_released(&self, thread: &ThreadId) {
        let released = self
            .state()
            .holds
            .get(thread)
            .map(|hold| hold.released.subscribe());
        if let Some(mut released) = released {
            // The sender goes with the last hold.
            while released.changed().await.is_ok() {}
        }
    }

    /// Keeps why a launch without a run got no worktree, until a new hold or a move.
    pub fn fail_workspace(&self, thread: &ThreadId, detail: &str) {
        self.state()
            .failures
            .insert(thread.clone(), detail.to_owned());
    }

    pub fn clear_workspace_failure(&self, thread: &ThreadId) {
        self.state().failures.remove(thread);
    }

    #[must_use]
    pub fn workspace_failure(&self, thread: &ThreadId) -> Option<String> {
        self.state().failures.get(thread).cloned()
    }

    /// For work that tries again to make a worktree until somebody stops the thread.
    #[must_use]
    pub fn track_workspace_retry(&self, thread: &ThreadId) -> WorkspaceRetry {
        let stopped = CancellationToken::new();
        let mut state = self.state();
        let id = state.next_retry;
        state.next_retry += 1;
        state
            .retries
            .entry(thread.clone())
            .or_default()
            .push((id, stopped.clone()));
        WorkspaceRetry {
            setups: self.clone(),
            thread: thread.clone(),
            id,
            stopped,
        }
    }

    pub fn stop_workspace_retries(&self, thread: &ThreadId) {
        for (_, stopped) in self.state().retries.get(thread).into_iter().flatten() {
            stopped.cancel();
        }
    }
}

/// See [`WorktreeSetups::subscribe`].
pub struct Updates {
    setups: WorktreeSetups,
    thread: ThreadId,
    /// Taken only when dropped.
    updates: Option<watch::Receiver<Option<Arc<Snapshot>>>>,
    project_check: bool,
}

impl Updates {
    /// The current state first, `None` inside when there is no setup. It never ends by itself.
    pub async fn next(&mut self) -> Option<Option<Snapshot>> {
        let updates = self.updates.as_mut()?;
        updates.changed().await.ok()?;
        let mut snapshot = updates.borrow_and_update().as_deref().cloned();
        if let Some(snapshot) = &mut snapshot
            && !self.project_check
        {
            snapshot
                .stages
                .retain(|stage| stage.id != StageId::CheckProject);
        }
        Some(snapshot)
    }
}

impl Drop for Updates {
    fn drop(&mut self) {
        let mut state = lock(&self.setups.state);
        self.updates = None;
        if state.setups.get(&self.thread).is_some_and(Setup::unused) {
            state.setups.remove(&self.thread);
        }
    }
}

/// See [`WorktreeSetups::hold_workspace`]. Dropping it releases the worktree.
pub struct WorkspaceHold {
    setups: WorktreeSetups,
    thread: ThreadId,
}

impl Drop for WorkspaceHold {
    fn drop(&mut self) {
        let mut state = lock(&self.setups.state);
        if let Some(hold) = state.holds.get_mut(&self.thread) {
            hold.count -= 1;
            if hold.count == 0 {
                state.holds.remove(&self.thread);
            }
        }
    }
}

/// See [`WorktreeSetups::track_workspace_retry`].
pub struct WorkspaceRetry {
    setups: WorktreeSetups,
    thread: ThreadId,
    id: u64,
    stopped: CancellationToken,
}

impl WorkspaceRetry {
    pub async fn stopped(&self) {
        self.stopped.cancelled().await;
    }

    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.stopped.is_cancelled()
    }
}

impl Drop for WorkspaceRetry {
    fn drop(&mut self) {
        let mut state = lock(&self.setups.state);
        if let Some(retries) = state.retries.get_mut(&self.thread) {
            retries.retain(|(id, _)| *id != self.id);
            if retries.is_empty() {
                state.retries.remove(&self.thread);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread() -> ThreadId {
        ThreadId::new("thread-1".to_owned()).unwrap()
    }

    fn input(include_project_check: bool) -> WorktreeSetupSubscribeInput {
        WorktreeSetupSubscribeInput {
            thread_id: thread(),
            include_project_check: include_project_check.then_some(true),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn shows_stages_and_forgets_a_finished_setup_later() {
        let setups = WorktreeSetups::default();
        let thread = thread();
        let mut updates = setups.subscribe(&input(false));
        assert_eq!(updates.next().await, Some(None));
        setups.begin(
            &thread,
            Begin {
                stages: vec![StageId::Agent, StageId::Checkout, StageId::Fetch],
                project_check_started_at: Some("2026-01-01T00:00:00.000Z".to_owned()),
                ..Begin::default()
            },
        );
        setups.status(&thread, StageId::Fetch, StageStatus::Done, Some("main"));
        setups.status(&thread, StageId::Checkout, StageStatus::Running, None);
        setups.progress(&thread, StageId::Checkout, Some(42), None);
        for line in 0..6 {
            setups.output_line(&thread, StageId::Checkout, &format!("line {line}"));
        }
        setups.output_line(&thread, StageId::Checkout, &"é".repeat(500));
        setups.finish(&thread, End::Failed(Some("boom")));

        let seen = updates.next().await.unwrap().unwrap();
        let ids: Vec<_> = seen.stages.iter().map(|stage| stage.id).collect();
        assert_eq!(ids, [StageId::Fetch, StageId::Checkout, StageId::Agent]);
        assert_eq!(seen.error.as_deref(), Some("boom"));
        let checkout = &seen.stages[1];
        assert_eq!(checkout.status, StageStatus::Failed);
        assert_eq!(checkout.percent, Some(42));
        assert_eq!(checkout.tail[..3], ["line 3", "line 4", "line 5"]);
        assert_eq!(checkout.tail[3].chars().count(), 400);
        assert_eq!(seen.stages[2].status, StageStatus::Pending);
        let full = setups.subscribe(&input(true)).next().await.unwrap();
        assert_eq!(full.unwrap().stages[0].id, StageId::CheckProject);

        // A new setup is not forgotten with the old one, and its state is newer.
        tokio::time::sleep(Duration::from_secs(20)).await;
        setups.begin(&thread, Begin::default());
        tokio::time::sleep(Duration::from_secs(20)).await;
        let next = updates.next().await.unwrap().unwrap();
        assert!(next.sequence > seen.sequence && next.attempt_id != seen.attempt_id);
        setups.finish(&thread, End::Done);
        updates.next().await;
        assert_eq!(updates.next().await, Some(None));
        drop(updates);
        assert!(setups.state().setups.is_empty());
    }

    #[tokio::test]
    async fn cancel_waits_for_the_clean_up() {
        let setups = WorktreeSetups::default();
        let stop = CancellationToken::new();
        let begin = Begin {
            stop: Some(stop.clone()),
            ..Begin::default()
        };
        assert!(!setups.cancel(&thread()).await);
        setups.begin(&thread(), begin.clone());
        let work = tokio::spawn({
            let setups = setups.clone();
            async move {
                stop.cancelled().await;
                tokio::task::yield_now().await;
                setups.finish(&thread(), End::Cancelled);
            }
        });
        assert!(setups.cancel(&thread()).await);
        assert_eq!(setups.get(&thread()).unwrap().phase, Phase::Cancelled);
        assert!(!setups.cancel(&thread()).await);
        work.await.unwrap();

        setups.begin(&thread(), begin);
        setups.mark_uncancellable(&thread());
        assert!(!setups.cancel(&thread()).await);
    }

    #[tokio::test]
    async fn a_worktree_is_held_until_the_last_hold_goes() {
        let setups = WorktreeSetups::default();
        setups.fail_workspace(&thread(), "no space");
        let first = setups.hold_workspace(&thread());
        assert_eq!(setups.workspace_failure(&thread()), None);
        let second = setups.hold_workspace(&thread());
        let waiting = tokio::spawn({
            let setups = setups.clone();
            async move { setups.workspace_released(&thread()).await }
        });
        drop(first);
        tokio::task::yield_now().await;
        assert!(setups.workspace_is_held(&thread()) && !waiting.is_finished());
        drop(second);
        waiting.await.unwrap();
        assert!(!setups.workspace_is_held(&thread()));
    }
}
