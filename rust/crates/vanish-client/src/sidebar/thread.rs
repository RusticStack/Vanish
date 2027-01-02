//! What the list needs to know of one thread, read from its record once per build.

use std::cell::OnceCell;

use crate::contracts::{
    DateTimeUtc, OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2AppThreadSettledOverride as SettledOverride,
    OrchestrationV2CreationSource as CreationSource,
    OrchestrationV2PendingBackgroundTask as BackgroundTask,
    OrchestrationV2PendingRuntimeRequestSummaryKind as RequestKind,
    OrchestrationV2ProviderFailureClass as FailureClass,
    OrchestrationV2ProviderGoalStatus as GoalStatus, OrchestrationV2ShellThreadStatus as Status,
    OrchestrationV2ThreadShellActivityRunStatus as ActivityStatus, ProviderInteractionMode,
    ThreadGroup, UNTIL_PULL_REQUEST_CHANGES,
};
use crate::{Phase, ThreadShell};

use super::model::Millis;
use super::pull_requests;
use super::world::Index;

pub(crate) fn millis(at: Option<DateTimeUtc>) -> Option<Millis> {
    at.map(DateTimeUtc::epoch_millis)
}

/// The latest run, as the list dates it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Run {
    pub status: Status,
    pub requested: Option<Millis>,
    pub started: Option<Millis>,
    pub completed: Option<Millis>,
}

/// What a child of a thread asks the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChildRequest {
    Input,
    Approval,
}

/// What a row says about its thread, before its own news (done, woke) and the goal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Standing {
    Connecting,
    Reconnecting,
    Offline,
    Approval,
    Input,
    Action,
    Preparing,
    Working,
    Waiting,
    Failed,
    Limited,
    Ready,
}

/// A thread with everything the list decides by.
#[derive(Debug, Clone)]
pub(crate) struct Thread<'a> {
    pub shell: &'a ThreadShell,
    /// Its server's place in the snapshots.
    pub server: usize,
    pub phase: Phase,
    /// None for a thread without a run and without background work.
    pub runtime: Option<Status>,
    pub run: Option<Run>,
    pub approvals: bool,
    /// It asks the user something, waits for something only the user can do, or ended at something
    /// it was not allowed to do and the user has not looked since.
    pub asks: bool,
    pub asked_at: Option<Millis>,
    /// Background work waits for something only the user can do.
    pub waits_on_user: bool,
    /// Background work whose end the agent waits for.
    holds_completion: bool,
    pub child_request: Option<ChildRequest>,
    /// A task it gave to another server is at work.
    pub remote_working: bool,
    /// None also while its server has groups off.
    pub group: Option<&'a ThreadGroup>,
    /// It can have a row of its own; see `World::listed`.
    pub listed: bool,
    /// Where the conversation went on when it moved to another server.
    pub moved_to: Option<Index>,
    /// No tag and no move hides it, though it may have no row of its own.
    pub visible: bool,
    /// Its project's place on its server, once something asked for it.
    pub project: OnceCell<Option<usize>>,
}

struct Task<'a> {
    awaited: bool,
    needs_user: bool,
    needs_user_at: Option<&'a str>,
    /// A subagent, or work without a command.
    agent: bool,
}

impl<'a> From<&'a BackgroundTask> for Task<'a> {
    fn from(task: &'a BackgroundTask) -> Self {
        macro_rules! read {
            ($task:ident, $agent:literal) => {
                Self {
                    awaited: $task.awaited.is_some(),
                    needs_user: $task.needs_user_action.is_some(),
                    needs_user_at: $task.needs_user_action_at.as_deref(),
                    agent: $agent,
                }
            };
        }
        match task {
            BackgroundTask::Subagent(task) => read!(task, true),
            BackgroundTask::BackgroundTask(task) => read!(task, true),
            BackgroundTask::Command(task) => read!(task, false),
            BackgroundTask::Monitor(task) => read!(task, false),
        }
    }
}

/// Whether work is in progress, however far it got.
pub(crate) fn is_active(status: Status) -> bool {
    matches!(
        status,
        Status::Preparing | Status::Queued | Status::Starting | Status::Running | Status::Waiting
    )
}

impl<'a> Thread<'a> {
    pub fn new(shell: &'a ThreadShell, server: usize, phase: Phase, groups: bool) -> Self {
        let mut holds_completion = false;
        let mut waits_on_user = false;
        let mut asked_at = None;
        for task in shell.pending_background_tasks.iter().map(Task::from) {
            holds_completion |= task.awaited || task.agent;
            if task.needs_user {
                waits_on_user = true;
                let at = task.needs_user_at.and_then(DateTimeUtc::parse);
                asked_at = asked_at.max(millis(at));
            }
        }
        let ended = millis(shell.latest_run_completed_at.flatten());
        // What a subagent could not do is for the agent that asked it.
        let is_blocked = shell.latest_run_permission_denied.is_some()
            && shell.lineage.relationship_to_parent != Some(Relationship::Subagent)
            && millis(shell.last_visited_at.flatten()) < ended;
        if is_blocked {
            asked_at = asked_at.max(ended);
        }
        let parked = holds_completion && shell.status != Status::Failed;
        let activity = shell.activity_run_status.flatten();
        let has_runtime = shell.latest_run_id.is_some() || parked || activity.is_some();
        let runtime = has_runtime.then_some(match activity {
            _ if parked => Status::Idle,
            Some(ActivityStatus::Preparing) => Status::Preparing,
            Some(ActivityStatus::Starting) => Status::Starting,
            Some(ActivityStatus::Running) => Status::Running,
            Some(ActivityStatus::Waiting) => Status::Waiting,
            None => shell.status,
        });
        let run = shell.latest_run_id.is_some().then(|| Run {
            status: match shell.status {
                Status::Idle => Status::Completed,
                status => status,
            },
            requested: millis(shell.latest_run_requested_at.flatten()),
            started: millis(shell.latest_run_started_at.flatten()),
            completed: match shell.latest_run_completed_at {
                Some(at) => millis(at),
                None => (!is_active(shell.status)).then(|| shell.updated_at.epoch_millis()),
            },
        });
        let request = shell.pending_runtime_request.as_ref();
        let asks_input = request.filter(|request| request.kind == RequestKind::UserInput);
        Self {
            shell,
            server,
            phase,
            runtime,
            run,
            approvals: request.is_some_and(|request| {
                !matches!(
                    request.kind,
                    RequestKind::UserInput | RequestKind::AuthRefresh
                )
            }),
            asks: asks_input.is_some() || waits_on_user || is_blocked,
            asked_at: asked_at.max(asks_input.map(|request| request.created_at.epoch_millis())),
            waits_on_user,
            holds_completion,
            child_request: None,
            remote_working: false,
            group: groups.then(|| shell.group.as_ref()?.as_ref()).flatten(),
            listed: false,
            moved_to: None,
            visible: false,
            project: OnceCell::new(),
        }
    }

    pub fn is_subagent(&self) -> bool {
        self.shell.lineage.relationship_to_parent == Some(Relationship::Subagent)
    }

    pub fn is_side_chat(&self) -> bool {
        self.shell.lineage.side_chat == Some(true)
    }

    /// Whether its lineage gives it a row of its own rather than a place under its parent.
    pub fn has_own_row(&self) -> bool {
        !self.is_subagent()
            && !self.is_side_chat()
            && self.shell.lineage.workflow_step != Some(true)
    }

    /// A subagent the agent program runs itself: it asks on its parent.
    pub fn is_native_subagent(&self) -> bool {
        self.is_subagent() && self.shell.creation_source == CreationSource::Provider
    }

    pub fn is_active(&self) -> bool {
        self.runtime.is_some_and(is_active)
    }

    /// Whether a run holds the thread; a held queue does not.
    pub fn can_archive(&self) -> bool {
        match self.runtime {
            Some(Status::Queued) => self.shell.active_run_id.is_none(),
            Some(Status::Preparing | Status::Starting | Status::Running) => false,
            _ => true,
        }
    }

    pub fn is_settled(&self) -> bool {
        self.shell.settled_override == Some(SettledOverride::Settled)
    }

    pub fn is_archived(&self) -> bool {
        self.shell.archived_at.is_some()
    }

    /// The server is writing a title for it.
    pub fn is_retitling(&self) -> bool {
        let regeneration = &self.shell.title_regeneration;
        regeneration.as_ref().is_some_and(Option::is_some)
    }

    /// The server settles it on its own after a while.
    pub fn auto_settles(&self) -> bool {
        self.shell.auto_settle_disabled_at.flatten().is_none()
    }

    /// Its agent hears of a pull request until the thread is put away.
    pub fn watches(&self) -> bool {
        let mut links = self.shell.pull_requests.iter().flatten();
        links.any(|link| link.watch.is_some())
    }

    pub fn is_pinned(&self) -> bool {
        self.shell.pinned_at.flatten().is_some()
    }

    pub fn snoozed_until(&self) -> Option<Millis> {
        millis(self.shell.snoozed_until.flatten())
    }

    pub fn snoozed_at(&self) -> Option<Millis> {
        millis(self.shell.snoozed_at.flatten())
    }

    /// It sleeps until one of its pull requests changes.
    pub fn waits_for_pull_request(&self) -> bool {
        self.snoozed_until() == Some(UNTIL_PULL_REQUEST_CHANGES)
    }

    /// Something can end such a sleep: a settled thread's pull requests are not read.
    pub fn can_wait_for_pull_request(&self) -> bool {
        !self.is_settled() && pull_requests::has_unfinished(self.shell)
    }

    pub fn created(&self) -> Millis {
        self.shell.created_at.epoch_millis()
    }

    pub fn visited(&self) -> Option<Millis> {
        millis(self.shell.last_visited_at.flatten())
    }

    pub fn has_goal(&self) -> bool {
        self.shell
            .goal
            .as_ref()
            .and_then(Option::as_ref)
            .is_some_and(|goal| goal.status == GoalStatus::Active)
    }

    /// The last thing that happened in it, for its time.
    pub fn activity(&self) -> Millis {
        let run = self.run;
        millis(self.shell.latest_user_message_at)
            .max(run.and_then(|run| run.requested))
            .max(run.and_then(|run| run.started))
            .max(run.and_then(|run| run.completed))
            .unwrap_or_else(|| self.shell.updated_at.epoch_millis())
    }

    pub fn settled_time(&self) -> Millis {
        millis(self.shell.settled_at).unwrap_or_else(|| self.activity())
    }

    /// When its present work began.
    pub fn working_since(&self) -> Option<Millis> {
        if self.runtime.is_some()
            && let Some(at) = self.shell.activity_run_started_at
        {
            return millis(at);
        }
        let run = self.run.filter(|run| {
            run.completed.is_none()
                && self.runtime.is_some()
                && self.shell.latest_run_id == self.shell.active_run_id
        })?;
        run.started.or(run.requested)
    }

    /// Its last run ended with a result nobody has looked at.
    pub fn is_unread(&self) -> bool {
        let Some(run) = self.run else { return false };
        !matches!(run.status, Status::Interrupted | Status::Cancelled)
            && self.shell.latest_run_quiet != Some(true)
            && matches!((run.completed, self.visited()), (Some(done), Some(seen)) if done > seen)
    }

    /// Only an ended run with a result can be marked unread.
    pub fn can_mark_unread(&self) -> bool {
        self.run.is_some_and(|run| {
            run.completed.is_some()
                && !matches!(run.status, Status::Interrupted | Status::Cancelled)
        }) && self.shell.latest_run_quiet != Some(true)
    }

    fn has_unseen_failure(&self, run: Run) -> bool {
        let failed_at = run.completed.or(run.started).or(run.requested);
        match (failed_at, self.visited()) {
            (Some(failed), Some(seen)) => failed > seen,
            _ => true,
        }
    }

    fn connection(&self) -> Option<Standing> {
        // Only work in progress goes stale with the connection.
        let follows =
            self.is_active() || (self.runtime == Some(Status::Idle) && self.holds_completion);
        if !follows {
            return None;
        }
        match self.phase {
            Phase::Connected => None,
            Phase::Connecting => Some(Standing::Connecting),
            Phase::Reconnecting => Some(Standing::Reconnecting),
            Phase::Available | Phase::Offline | Phase::Error | Phase::Unsupported => {
                Some(Standing::Offline)
            }
        }
    }

    /// Where it stands. A failure the user has opened reads as ready.
    pub fn standing(&self) -> Standing {
        if self.approvals || self.child_request == Some(ChildRequest::Approval) {
            return Standing::Approval;
        }
        let child_asks = self.child_request == Some(ChildRequest::Input);
        if self.asks || child_asks {
            let request = self.shell.pending_runtime_request.as_ref();
            let has_question =
                child_asks || request.is_some_and(|request| request.kind == RequestKind::UserInput);
            return if has_question {
                Standing::Input
            } else {
                Standing::Action
            };
        }
        if let Some(connection) = self.connection() {
            return connection;
        }
        match self.runtime {
            Some(Status::Running) if self.shell.blocked_on_thread_wait == Some(true) => {
                Standing::Waiting
            }
            Some(Status::Preparing) => Standing::Preparing,
            Some(status) if is_active(status) => Standing::Working,
            Some(Status::Idle) => Standing::Waiting,
            Some(Status::Completed) if super::agent::background(self.shell) => Standing::Working,
            _ if self.remote_working => Standing::Working,
            Some(Status::Failed) => {
                if self.shell.last_error_class.flatten() == Some(FailureClass::UsageLimit) {
                    return Standing::Limited;
                }
                match self.run {
                    Some(run) if run.status == Status::Failed && !self.has_unseen_failure(run) => {
                        Standing::Ready
                    }
                    _ => Standing::Failed,
                }
            }
            _ => Standing::Ready,
        }
    }

    fn has_open_plan(&self) -> bool {
        self.shell.interaction_mode == ProviderInteractionMode::Plan
            && self.shell.has_actionable_proposed_plan
    }

    /// Whether the Working shelf takes it: it is busy and asks nothing.
    pub fn is_working(&self) -> bool {
        if self.approvals || self.asks || self.child_request.is_some() {
            return false;
        }
        if self.remote_working {
            return true;
        }
        if !self.is_active() && self.runtime != Some(Status::Idle) {
            return false;
        }
        let run_ended = self.run.is_some_and(|run| !is_active(run.status))
            && self.shell.active_run_id != self.shell.latest_run_id;
        !(run_ended && self.has_open_plan())
    }

    /// An agent can go on moments after a run ends. Until this time a thread that just stopped
    /// stays in the Working shelf, so that it does not jump out and back in.
    pub fn working_until(&self) -> Option<Millis> {
        const GRACE: Millis = 2_000;
        let run = self.run?;
        let completed = run.completed?;
        let wants_a_look = self.approvals
            || self.asks
            || self.child_request.is_some()
            || self.has_open_plan()
            || self.shell.last_error.as_ref().is_some_and(Option::is_some)
            || run.status == Status::Failed;
        let was_moved = millis(self.shell.active_order_at.flatten()) > Some(completed);
        (!wants_a_look && !was_moved).then_some(completed + GRACE)
    }

    /// Whether a turn is about to start, and when time alone changes the answer. A message just
    /// sent counts as one.
    fn is_queued(&self, now: Millis) -> (bool, Option<Millis>) {
        const GRACE: Millis = 120_000;
        if matches!(
            self.runtime,
            Some(Status::Preparing | Status::Queued | Status::Starting)
        ) {
            return (true, None);
        }
        let Some(sent) =
            millis(self.shell.latest_user_message_at).filter(|sent| now <= sent + GRACE)
        else {
            return (false, None);
        };
        let answered = self.run.is_some_and(|run| {
            [run.requested, run.started, run.completed]
                .into_iter()
                .flatten()
                .any(|at| at >= sent)
        });
        if answered {
            (false, None)
        } else if now < sent - GRACE {
            // Another machine's clock is ahead.
            (false, Some(sent - GRACE))
        } else {
            (true, Some(sent + GRACE + 1))
        }
    }

    fn asks_more_than_a_question(&self) -> bool {
        self.approvals
            || self
                .shell
                .pending_runtime_request
                .as_ref()
                .is_some_and(|request| request.kind != RequestKind::UserInput)
    }

    /// Whether it can be snoozed, and when time alone changes the answer.
    pub fn can_snooze(&self, now: Millis) -> (bool, Option<Millis>) {
        if self.asks_more_than_a_question() || self.child_request.is_some() {
            return (false, None);
        }
        let (is_queued, changes_at) = self.is_queued(now);
        (!is_queued, changes_at)
    }

    /// The failure that would end a snooze: None without one, `Some(None)` when it has no date.
    fn failure(&self) -> Option<Option<Millis>> {
        if self.runtime != Some(Status::Failed) {
            return None;
        }
        Some(match self.run {
            Some(run) if run.status == Status::Failed => run.completed,
            _ => Some(self.shell.updated_at.epoch_millis()),
        })
    }

    /// Whether a request or a new failure ended its snooze early. Finished runs never do.
    fn raised_hand(&self) -> bool {
        if self.asks_more_than_a_question() {
            return true;
        }
        let snoozed_at = self.snoozed_at();
        // Snoozing an open question means "ask me later": only a newer one wakes the thread.
        let asked_before = matches!(
            (self.asked_at, snoozed_at),
            (Some(asked), Some(snoozed)) if asked <= snoozed
        );
        if (self.asks && !asked_before) || self.child_request.is_some() {
            return true;
        }
        self.failure()
            .is_some_and(|failed| match (failed, snoozed_at) {
                (_, None) => true,
                (Some(failed), Some(snoozed)) => failed > snoozed,
                (None, Some(_)) => false,
            })
    }

    pub fn is_snoozed(&self, now: Millis) -> bool {
        self.snoozed_until().is_some_and(|until| until > now) && !self.raised_hand()
    }

    /// When it came back from a snooze.
    fn woke_at(&self, now: Millis) -> Option<Millis> {
        let until = self.snoozed_until()?;
        if !self.raised_hand() {
            return (until <= now).then_some(until);
        }
        let snoozed_at = self.snoozed_at();
        let failed = self
            .failure()
            .flatten()
            .filter(|failed| snoozed_at.is_none_or(|snoozed| *failed > snoozed));
        let asked = self
            .asked_at
            .filter(|asked| snoozed_at.is_some_and(|snoozed| *asked > snoozed));
        match (failed, asked) {
            (Some(failed), asked) if asked.is_none_or(|asked| failed >= asked) => Some(failed),
            (_, Some(asked)) => Some(asked),
            _ if self.runtime.is_some() => Some(self.shell.updated_at.epoch_millis()),
            _ => snoozed_at,
        }
    }

    /// When it came back from a snooze, while nobody has looked at it since.
    pub fn unseen_wake(&self, now: Millis) -> Option<Millis> {
        self.woke_at(now)
            .filter(|woke| self.visited().is_none_or(|seen| seen < *woke))
    }

    /// Whether the list says that it woke.
    pub fn is_woke(&self, now: Millis) -> bool {
        !self.is_settled() && self.unseen_wake(now).is_some()
    }
}
