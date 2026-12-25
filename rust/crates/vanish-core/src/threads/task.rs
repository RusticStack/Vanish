use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Duration;

use tokio::time::Instant;
use vanish_contracts::{
    ContextTransferId, MessageId, NodeId, OrchestrationV2AppThread,
    OrchestrationV2AppThreadForkedFrom as ForkedFrom, OrchestrationV2ContextTransfer,
    OrchestrationV2ContextTransferType as TransferType, OrchestrationV2ConversationMessage,
    OrchestrationV2DelegatedCompletionTaskDeliveryState as DeliveryState,
    OrchestrationV2PendingRuntimeRequestSummaryKind as RequestKind, OrchestrationV2ProviderThread,
    OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus, OrchestrationV2RuntimeRequest,
    OrchestrationV2RuntimeRequestResponseCapability as Capability, OrchestrationV2Subagent,
    OrchestrationV2SubagentOrigin as Origin, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus as ItemStatus, ProviderRequestKind, RunId, RuntimeRequestId,
    ThreadId, TurnItemId,
};
use vanish_db::rusqlite::Connection;

use super::wait::{carries_awaited_work, continuation_pending, next_change};
use super::{ThreadError, Threads};
use crate::decide::View;
use crate::decide::delegation::is_unread_steer;
use crate::decide::items::TurnItemExt as _;
use crate::decide::task_result::{
    ChildOutput, Progress, ProgressState, TaskResult, delegated_task_progress,
    delegated_task_report_runs, is_terminal_run, monitor_update_run_ids, stop_notice,
    subagent_result_for_run,
};
use crate::decide::thread_state::{latest_provider_turn_for_attempt, run_ran_after};
use crate::model::{DomainEvent, Error, EventExt as _, Publication};
use crate::recovery::notes::{
    delegated_task_awaits_work, delegated_task_result_run, delegated_task_runs, run_outcome,
};
use crate::store::reads;

/// Where a delegated task is, as its parent is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Queued,
    Starting,
    Running,
    Waiting,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

impl TaskState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
        }
    }

    #[must_use]
    pub const fn ended(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Cancelled | Self::Interrupted
        )
    }

    fn of(run: Option<&OrchestrationV2Run>) -> Self {
        match run.map(run_outcome) {
            Some(RunStatus::Queued) => Self::Queued,
            Some(RunStatus::Starting) => Self::Starting,
            Some(RunStatus::Waiting) => Self::Waiting,
            Some(RunStatus::Completed) => Self::Completed,
            Some(RunStatus::Failed) => Self::Failed,
            Some(RunStatus::Cancelled | RunStatus::RolledBack) => Self::Cancelled,
            Some(RunStatus::Interrupted) => Self::Interrupted,
            Some(RunStatus::Preparing | RunStatus::Running) | None => Self::Running,
        }
    }

    fn of_task(status: ItemStatus) -> Option<Self> {
        Some(match status {
            ItemStatus::Completed => Self::Completed,
            ItemStatus::Failed => Self::Failed,
            ItemStatus::Cancelled => Self::Cancelled,
            ItemStatus::Interrupted => Self::Interrupted,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PendingApproval {
    pub request_id: RuntimeRequestId,
    pub kind: ProviderRequestKind,
    pub run_id: RunId,
}

/// A delegated task with everything its parent may ask about it.
#[derive(Debug, Clone)]
pub struct TaskRead {
    pub task: OrchestrationV2Subagent,
    pub child: OrchestrationV2AppThread,
    /// The task's own run in the child.
    pub child_run: Option<OrchestrationV2Run>,
    pub status: TaskState,
    /// `working`, `waiting_for_children` or `result_available`.
    pub work_state: &'static str,
    pub has_pending_child_runs: bool,
    /// The run the result, or the work so far, comes from.
    pub execution_run: Option<OrchestrationV2Run>,
    pub executed_model: Option<String>,
    pub summary: Option<String>,
    pub result_transfer_id: Option<ContextTransferId>,
    pub terminal_run: Option<OrchestrationV2Run>,
    /// Absent when it is the task's own result.
    pub terminal_summary: Option<String>,
    pub terminal_transfer_id: Option<ContextTransferId>,
    pub has_pending_question: bool,
    pub pending_approval: Option<PendingApproval>,
}

impl TaskRead {
    /// Nothing more to wait for: a result, or something that needs the caller.
    #[must_use]
    pub fn ends_wait(&self) -> bool {
        self.has_pending_question || self.pending_approval.is_some() || self.status.ended()
    }

    /// The status of the newest ended run.
    #[must_use]
    pub fn terminal_status(&self) -> Option<TaskState> {
        self.terminal_run
            .as_ref()
            .map(|run| TaskState::of(Some(run)))
            .filter(|state| state.ended())
    }

    fn delivery(&self) -> Option<DeliveryState> {
        self.task
            .completion_delivery
            .as_ref()
            .map(|delivery| delivery.state)
    }

    /// The parent gave the task up: its result is not delivered.
    #[must_use]
    pub fn is_disposed(&self) -> bool {
        self.delivery() == Some(DeliveryState::Disposed)
    }

    /// There is a result, and it still has to be marked as read by the parent.
    #[must_use]
    pub fn is_unacknowledged(&self) -> bool {
        self.status.ended()
            && !matches!(
                self.delivery(),
                Some(DeliveryState::Acknowledged | DeliveryState::Disposed)
            )
    }
}

/// The records of a child thread that tell how its tasks are doing.
pub(super) struct ChildRecords {
    pub thread: Rc<OrchestrationV2AppThread>,
    pub runs: Vec<OrchestrationV2Run>,
    /// The user messages: prompts, wakes and monitor updates.
    pub messages: Vec<OrchestrationV2ConversationMessage>,
    pub subagents: Vec<OrchestrationV2Subagent>,
    pub provider_threads: Vec<OrchestrationV2ProviderThread>,
}

impl ChildRecords {
    pub fn read(view: &View<'_>, thread_id: &ThreadId) -> Result<Option<Self>, Error> {
        let Some(thread) = view.thread(thread_id)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            thread,
            runs: view.runs(thread_id)?.to_vec(),
            messages: view.bodies(
                "messages",
                "SELECT body FROM messages
                 WHERE thread_id = ?1 AND json_extract(body, '$.role') = 'user'
                 ORDER BY created_at, id",
                [thread_id.as_str()],
            )?,
            subagents: view.subagents(thread_id)?.to_vec(),
            provider_threads: view.provider_threads(thread_id)?.to_vec(),
        }))
    }

    pub fn progress(&self, unsettled: bool) -> Progress<'_> {
        delegated_task_progress(
            &self.runs.iter().collect::<Vec<_>>(),
            &self.messages,
            &self.subagents,
            &self.provider_threads,
            unsettled,
        )
    }

    pub fn task_that_started_it(&self) -> Option<&NodeId> {
        match &self.thread.forked_from {
            Some(ForkedFrom::Node(node)) => Some(&node.node_id),
            _ => None,
        }
    }

    /// Whether `result_run` cannot be the result yet: a steer into it is unread, or a restart
    /// still has to continue it or work of `task_runs`.
    fn awaits_follow_up(
        &self,
        view: &View<'_>,
        task_runs: &[&OrchestrationV2Run],
        result_run: &OrchestrationV2Run,
    ) -> Result<bool, Error> {
        let unread = view
            .open_turn_items(&self.thread.id)?
            .iter()
            .any(|item| item.item_run_id() == Some(&result_run.id) && is_unread_steer(item));
        if unread {
            return Ok(true);
        }
        let ids: BTreeSet<&RunId> = task_runs.iter().map(|run| &run.id).collect();
        for run in &self.runs {
            let counts = if ids.contains(&run.id) {
                run.id == result_run.id || run_ran_after(run, result_run)
            } else {
                carries_awaited_work(run, |id| ids.contains(id))
            };
            if counts && continuation_pending(view, &run.id)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether the task, a follow-up when `follow_up` names one, has no result to hand over yet.
    fn result_pending(&self, view: &View<'_>, follow_up: Option<&NodeId>) -> Result<bool, Error> {
        if let Some(task_id) = follow_up {
            let runs = delegated_task_runs(&self.runs, &self.messages, task_id);
            return match delegated_task_result_run(&runs) {
                Some(run)
                    if is_terminal_run(run.status)
                        && !delegated_task_awaits_work(
                            &runs,
                            &self.subagents,
                            &self.provider_threads,
                        ) =>
                {
                    self.awaits_follow_up(view, &runs, run)
                }
                _ => Ok(true),
            };
        }
        let progress = self.progress(false);
        match progress.result_run {
            Some(run) if progress.state == ProgressState::ResultAvailable => {
                self.awaits_follow_up(view, &self.runs.iter().collect::<Vec<_>>(), run)
            }
            _ => Ok(true),
        }
    }

    /// The newest run that ended with an outcome of its own. A run a restart cut has none while
    /// its continuation is pending, running, or has run.
    fn latest_terminal_run(
        &self,
        task_run: Option<&OrchestrationV2Run>,
        awaits_continuation: Option<&OrchestrationV2Run>,
    ) -> Option<&OrchestrationV2Run> {
        let refs: Vec<&OrchestrationV2Run> = self.runs.iter().collect();
        let monitor = monitor_update_run_ids(&self.messages, &refs);
        let by_id: BTreeMap<&RunId, &OrchestrationV2Run> =
            refs.iter().map(|run| (&run.id, *run)).collect();
        let mut superseded: BTreeSet<&RunId> = BTreeSet::new();
        let mut supersede = |run_id: Option<&RunId>| {
            let mut next = run_id.and_then(|id| by_id.get(id));
            while let Some(run) = next {
                if !superseded.insert(&run.id) {
                    break;
                }
                next = run
                    .restart_continuation_of_run_id
                    .as_ref()
                    .and_then(|id| by_id.get(id));
            }
        };
        supersede(awaits_continuation.map(|run| &run.id));
        for run in &self.runs {
            if !is_terminal_run(run.status)
                || (run.status != RunStatus::RolledBack && run.started_at.is_some())
            {
                supersede(run.restart_continuation_of_run_id.as_ref());
            }
        }
        self.runs
            .iter()
            .filter(|run| {
                is_terminal_run(run.status)
                    && !monitor.contains(&run.id)
                    && !superseded.contains(&run.id)
                    && run.status != RunStatus::RolledBack
                    && (task_run.is_some_and(|task_run| task_run.id == run.id)
                        || run.started_at.is_some())
            })
            .reduce(|latest, run| {
                if run_ran_after(run, latest) {
                    run
                } else {
                    latest
                }
            })
    }
}

/// The run in the child that the task was started with.
fn task_run<'a>(
    child: &'a ChildRecords,
    transfers: &[OrchestrationV2ContextTransfer],
    task: &OrchestrationV2Subagent,
) -> Option<&'a OrchestrationV2Run> {
    if let Some(run) = child
        .runs
        .iter()
        .find(|run| run.delegated_task_id.as_ref() == Some(&task.id))
    {
        return Some(run);
    }
    let spawn = transfers.iter().find(|transfer| {
        transfer.r#type == TransferType::SubagentSpawn
            && transfer.source_thread_id == task.thread_id
            && Some(&transfer.target_thread_id) == task.child_thread_id.as_ref()
    });
    match spawn {
        None => child.runs.first(),
        Some(spawn) => {
            let run_id = spawn.target_run_id.as_ref()?;
            child.runs.iter().find(|run| run.id == *run_id)
        }
    }
}

/// The transfer that carried this task's result to the parent.
fn result_transfer<'a>(
    child: &ChildRecords,
    transfers: &[&'a OrchestrationV2ContextTransfer],
    task: &OrchestrationV2Subagent,
    own_run: Option<&OrchestrationV2Run>,
) -> Option<&'a OrchestrationV2ContextTransfer> {
    let original = own_run.is_none_or(|run| run.delegated_task_id.is_none());
    let of_task = |run_id: &RunId| {
        own_run.is_some_and(|run| run.id == *run_id)
            || child.runs.iter().any(|run| {
                run.id == *run_id
                    && (run.delegated_task_id.as_ref() == Some(&task.id)
                        || (own_run.is_some() && original && run.delegated_task_id.is_none()))
            })
    };
    transfers
        .iter()
        .copied()
        .find(|transfer| match &transfer.source_point.run_id {
            Some(run_id) => of_task(run_id),
            None => original,
        })
}

fn exposes_result(run: &OrchestrationV2Run) -> bool {
    run.status != RunStatus::RolledBack && TaskState::of(Some(run)).ended()
}

fn pending_approval(
    conn: &Connection,
    child: &ChildRecords,
    requests: &[OrchestrationV2RuntimeRequest],
    task: &NodeId,
    own_run: Option<&OrchestrationV2Run>,
) -> Result<Option<PendingApproval>, Error> {
    // Requests are read oldest first.
    for request in requests {
        if !matches!(request.response_capability, Capability::Live(_)) {
            continue;
        }
        let Ok(kind) = request.kind.as_str().parse() else {
            continue;
        };
        let Some(run_id) = reads::node(conn, &request.node_id)?.and_then(|node| node.run_id) else {
            continue;
        };
        let of_task = child.runs.iter().any(|run| {
            run.id == run_id
                && !is_terminal_run(run.status)
                && match &run.delegated_task_id {
                    Some(id) => id == task,
                    // The task the chat was made for names no run: it owns only the first one, not
                    // later turns of the child.
                    None => own_run.is_some_and(|own| own.id == run.id),
                }
        });
        if of_task {
            return Ok(Some(PendingApproval {
                request_id: request.id.clone(),
                kind,
                run_id,
            }));
        }
    }
    Ok(None)
}

/// Where the chat of a task shows a result that its parent was sent.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskReport {
    pub message_id: Option<MessageId>,
    pub turn_item_id: Option<TurnItemId>,
    /// The notice with the reason for the stop, which ends the result.
    pub notice: Option<String>,
}

/// The text a run of the child reports.
fn result_text(
    view: &View<'_>,
    child: &ChildRecords,
    run: &OrchestrationV2Run,
    look_back: bool,
) -> Result<String, Error> {
    Ok(result(view, child, run, look_back)?.0.text)
}

/// What a run of the child reports, and the notice that ends it.
fn result(
    view: &View<'_>,
    child: &ChildRecords,
    run: &OrchestrationV2Run,
    look_back: bool,
) -> Result<(TaskResult, Option<String>), Error> {
    let refs: Vec<&OrchestrationV2Run> = child.runs.iter().collect();
    let scope: Vec<&OrchestrationV2Run> = if look_back {
        delegated_task_report_runs(&refs, &child.messages, run)
    } else {
        Vec::new()
    };
    let thread_id = &child.thread.id;
    let mut messages = Vec::new();
    let mut items = Vec::new();
    let mut provider_turns = Vec::new();
    for run in std::iter::once(run).chain(scope.iter().copied()) {
        messages.extend(view.bodies::<OrchestrationV2ConversationMessage>(
            "messages",
            "SELECT body FROM messages WHERE run_id = ?1
               AND json_extract(body, '$.role') = 'assistant' ORDER BY created_at, id",
            [run.id.as_str()],
        )?);
        for kind in [
            "assistant_message",
            "error",
            "system_notice",
            "run_interrupt_result",
        ] {
            items.extend(view.run_items_of_type(thread_id, &run.id, kind)?);
        }
    }
    items.sort_by_key(|item: &OrchestrationV2TurnItem| item.item_ordinal());
    provider_turns.extend(view.provider_turns(thread_id)?.iter().cloned());
    messages.extend(child.messages.iter().cloned());
    let output = ChildOutput {
        messages: &messages,
        items: &items,
        provider_turns: &provider_turns,
    };
    Ok((
        subagent_result_for_run(&output, &scope, run),
        stop_notice(&output, run).map(str::to_owned),
    ))
}

fn report(
    conn: &Connection,
    parent: &ThreadId,
    task_id: &NodeId,
) -> Result<Option<TaskReport>, Error> {
    let view = View::new(conn);
    let task = view
        .subagent(task_id)?
        .filter(|task| task.origin == Origin::AppOwned && task.thread_id == *parent);
    let Some((task, child_id)) = task.and_then(|task| {
        let child = task.child_thread_id.clone()?;
        Some((task, child))
    }) else {
        return Ok(None);
    };
    let Some(child) = ChildRecords::read(&view, &child_id)? else {
        return Ok(None);
    };
    let transfers = view.context_transfers(&child_id)?;
    let own_run = task_run(&child, &transfers, &task);
    let results: Vec<&OrchestrationV2ContextTransfer> = transfers
        .iter()
        .filter(|transfer| {
            transfer.r#type == TransferType::SubagentResult
                && transfer.source_thread_id == child_id
                && transfer.target_thread_id == *parent
        })
        .collect();
    let Some(transfer) = result_transfer(&child, &results, &task, own_run) else {
        return Ok(None);
    };
    let run = match &transfer.source_point.run_id {
        Some(id) => child.runs.iter().find(|run| run.id == *id),
        None => own_run,
    };
    let Some(run) = run.filter(|run| exposes_result(run)) else {
        return Ok(None);
    };
    let (found, notice) = result(&view, &child, run, true)?;
    if found.message_id.is_none() && found.turn_item_id.is_none() {
        return Ok(None);
    }
    Ok(Some(TaskReport {
        message_id: found.message_id,
        turn_item_id: found.turn_item_id,
        notice,
    }))
}

fn read(conn: &Connection, parent: &ThreadId, task_id: &NodeId) -> Result<Option<TaskRead>, Error> {
    let view = View::new(conn);
    let Some(task) = view
        .subagent(task_id)?
        .filter(|task| task.origin == Origin::AppOwned && task.thread_id == *parent)
    else {
        return Ok(None);
    };
    let Some(child_id) = task.child_thread_id.clone() else {
        return Ok(None);
    };
    let Some(child) = ChildRecords::read(&view, &child_id)? else {
        return Err(Error::ThreadNotFound {
            thread_id: child_id,
        });
    };
    let transfers = view.context_transfers(&child_id)?;
    let own_run = task_run(&child, &transfers, &task);
    let progress = child.progress(task.result.is_none() && task.cancelled_run_id.is_none());
    let follow_up = own_run.and_then(|run| run.delegated_task_id.as_ref());
    let (result_run, mut work_state) = match follow_up.filter(|id| **id == task.id) {
        None => (progress.result_run, progress.state),
        Some(id) => {
            let runs = delegated_task_runs(&child.runs, &child.messages, id);
            let run = delegated_task_result_run(&runs);
            let state = if !TaskState::of(run).ended() {
                ProgressState::Working
            } else if delegated_task_awaits_work(&runs, &child.subagents, &child.provider_threads) {
                ProgressState::WaitingForChildren
            } else {
                ProgressState::ResultAvailable
            };
            (run, state)
        }
    };
    let held = task.result.is_none()
        && work_state == ProgressState::ResultAvailable
        && child.result_pending(&view, follow_up)?;
    let terminal_run = child.latest_terminal_run(own_run, result_run.filter(|_| held));
    if task.result.is_some() {
        work_state = ProgressState::ResultAvailable;
    } else if held {
        work_state = ProgressState::Working;
    }
    let run_state = TaskState::of(result_run.or(own_run));
    let status = if task.result.is_some() {
        TaskState::of_task(task.status).unwrap_or_else(|| TaskState::of(own_run))
    } else if work_state == ProgressState::ResultAvailable {
        // A cancelled task's finished turn settles it as interrupted.
        if task.cancelled_run_id.is_some() && run_state == TaskState::Completed {
            TaskState::Interrupted
        } else {
            run_state
        }
    } else if matches!(run_state, TaskState::Queued | TaskState::Starting) {
        run_state
    } else {
        TaskState::Running
    };
    let summary_run = result_run.filter(|_| task.result.is_none() && status.ended());
    let summary = match summary_run {
        Some(run) => Some(result_text(&view, &child, run, true)?),
        None => task.result.clone(),
    };
    let same = |left: Option<&OrchestrationV2Run>, right: &OrchestrationV2Run| {
        left.is_some_and(|left| left.id == right.id)
    };
    let terminal_summary = match terminal_run {
        Some(run) if exposes_result(run) && !same(own_run, run) && !same(summary_run, run) => {
            let look_back = task.result.is_none() && same(result_run, run);
            Some(result_text(&view, &child, run, look_back)?)
                .filter(|text| Some(text) != summary.as_ref())
        }
        _ => None,
    };
    let results: Vec<&OrchestrationV2ContextTransfer> = transfers
        .iter()
        .filter(|transfer| {
            transfer.r#type == TransferType::SubagentResult
                && transfer.source_thread_id == child_id
                && transfer.target_thread_id == *parent
        })
        .collect();
    let result_transfer = result_transfer(&child, &results, &task, own_run);
    let terminal_transfer = terminal_run
        .filter(|run| exposes_result(run))
        .and_then(|run| {
            let of = |id: Option<&RunId>| {
                results
                    .iter()
                    .find(|transfer| transfer.source_point.run_id.as_ref() == id)
            };
            of(Some(&run.id)).or_else(|| same(own_run, run).then(|| of(None)).flatten())
        });
    let result_transfer_id = result_transfer.map(|transfer| transfer.id.clone());
    let terminal_transfer_id = terminal_transfer
        .map(|transfer| transfer.id.clone())
        .filter(|id| Some(id) != result_transfer_id.as_ref());
    let execution_run = if task.result.is_none() {
        result_run.or(own_run)
    } else {
        result_transfer
            .and_then(|transfer| transfer.source_point.run_id.as_ref())
            .and_then(|id| child.runs.iter().find(|run| run.id == *id))
            .or(own_run)
    };
    let executed_model = match execution_run {
        Some(run) => latest_provider_turn_for_attempt(
            &view.provider_turns(&child_id)?,
            run.active_attempt_id.as_ref(),
        )
        .and_then(|turn| turn.model.clone()),
        None => None,
    };
    let requests = if status.ended() {
        Vec::new()
    } else {
        reads::pending_runtime_requests(conn, &child_id)?
    };
    let disposed = task
        .completion_delivery
        .as_ref()
        .is_some_and(|delivery| delivery.state == DeliveryState::Disposed);
    let pending_approval = if disposed {
        None
    } else {
        pending_approval(conn, &child, &requests, &task.id, own_run)?
    };
    Ok(Some(TaskRead {
        has_pending_child_runs: child.runs.iter().any(|run| {
            !is_terminal_run(run.status)
                && !(run.status == RunStatus::Queued && run.queue_held == Some(true))
                && own_run.is_none_or(|own| run.ordinal > own.ordinal)
        }),
        has_pending_question: requests.iter().any(|request| {
            request.kind == RequestKind::UserInput
                && matches!(request.response_capability, Capability::Live(_))
        }),
        work_state: match work_state {
            ProgressState::Working => "working",
            ProgressState::WaitingForChildren => "waiting_for_children",
            ProgressState::ResultAvailable => "result_available",
        },
        child_run: own_run.cloned(),
        execution_run: execution_run.cloned(),
        terminal_run: terminal_run.cloned(),
        child: OrchestrationV2AppThread::clone(&child.thread),
        status,
        executed_model,
        summary,
        result_transfer_id,
        terminal_summary,
        terminal_transfer_id,
        pending_approval,
        task,
    }))
}

fn concerns(publication: &Publication, parent: &ThreadId, child: &ThreadId, task: &NodeId) -> bool {
    publication
        .events
        .iter()
        .map(|stored| &stored.event)
        .any(|event| {
            let thread_id = event.event_thread_id();
            match event {
                DomainEvent::SubagentUpdated(event) => {
                    thread_id == child || (thread_id == parent && event.payload.id == *task)
                }
                DomainEvent::RunUpdated(_)
                | DomainEvent::ProviderThreadUpdated(_)
                | DomainEvent::RuntimeRequestUpdated(_) => thread_id == child,
                _ => false,
            }
        })
}

impl Threads {
    /// The task `task_id` of `parent`; `None` when it has no such task with a thread here.
    pub async fn read_task(
        &self,
        parent: &ThreadId,
        task_id: &NodeId,
    ) -> Result<Option<TaskRead>, ThreadError> {
        let (parent, task_id) = (parent.clone(), task_id.clone());
        Ok(self
            .env
            .store
            .read(move |conn| read(conn, &parent, &task_id))
            .await?)
    }

    /// What the agent reports with `run`, in any chat: its last message, or why there is none.
    pub async fn reply(&self, run: &OrchestrationV2Run) -> Result<String, ThreadError> {
        let run = run.clone();
        Ok(self
            .env
            .store
            .read(move |conn| {
                let view = View::new(conn);
                match ChildRecords::read(&view, &run.thread_id)? {
                    Some(chat) => result_text(&view, &chat, &run, true),
                    None => Err(Error::ThreadNotFound {
                        thread_id: run.thread_id.clone(),
                    }),
                }
            })
            .await?)
    }

    /// The model the provider reports for `run`.
    pub async fn executed_model(&self, run: &OrchestrationV2Run) -> Result<Option<String>, Error> {
        let (thread_id, attempt) = (run.thread_id.clone(), run.active_attempt_id.clone());
        self.env
            .store
            .read(move |conn| {
                let turns = View::new(conn).provider_turns(&thread_id)?;
                let turn = latest_provider_turn_for_attempt(&turns, attempt.as_ref());
                Ok(turn.and_then(|turn| turn.model.clone()))
            })
            .await
    }

    /// The place of the result the task's parent was sent, `None` while there is none.
    pub async fn task_report(
        &self,
        parent: &ThreadId,
        task_id: &NodeId,
    ) -> Result<Option<TaskReport>, ThreadError> {
        let (parent, task_id) = (parent.clone(), task_id.clone());
        Ok(self
            .env
            .store
            .read(move |conn| report(conn, &parent, &task_id))
            .await?)
    }

    /// Waits until a task that runs on another computer has its result here. Tells whether the
    /// time ran out first.
    pub async fn wait_remote_task(
        &self,
        task_id: &NodeId,
        timeout: Duration,
    ) -> Result<bool, ThreadError> {
        let deadline = Instant::now() + timeout;
        let mut published = self.env.store.subscribe();
        loop {
            let id = task_id.clone();
            let task = self
                .env
                .store
                .read(move |conn| View::new(conn).subagent(&id))
                .await?;
            if task.is_none_or(|task| task.result.is_some()) {
                return Ok(false);
            }
            let changed = next_change(&mut published, |publication| {
                publication.events.iter().any(|stored| {
                    matches!(&stored.event, DomainEvent::SubagentUpdated(event)
                        if event.payload.id == *task_id)
                })
            });
            tokio::select! {
                changed = changed => changed?,
                () = tokio::time::sleep_until(deadline) => return Ok(true),
            }
        }
    }

    /// Waits until the task has a result or needs its parent. The flag tells whether the time ran
    /// out first. Dropping the future changes nothing.
    pub async fn wait_task(
        &self,
        parent: &ThreadId,
        task_id: &NodeId,
        timeout: Duration,
    ) -> Result<Option<(TaskRead, bool)>, ThreadError> {
        let deadline = Instant::now() + timeout;
        let mut published = self.env.store.subscribe();
        let mut last = false;
        loop {
            let Some(task) = self.read_task(parent, task_id).await? else {
                return Ok(None);
            };
            if task.ends_wait() || last {
                let timed_out = !task.ends_wait();
                return Ok(Some((task, timed_out)));
            }
            tokio::select! {
                changed = next_change(&mut published, |publication| {
                    concerns(publication, parent, &task.child.id, task_id)
                }) => changed?,
                () = tokio::time::sleep_until(deadline) => last = true,
            }
        }
    }
}
