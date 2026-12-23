//! What background work keeps a thread waiting (`orchestrationV2PendingBackgroundWork.ts`):
//! whether an ended turn still has work to wait for. Package D.

use std::collections::BTreeSet;

use vanish_contracts::{
    OrchestrationV2DelegatedCompletionTaskDeliveryState as DeliveryState,
    OrchestrationV2PendingBackgroundTask as Task, OrchestrationV2ProviderThread,
    OrchestrationV2Subagent,
    OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus, OrchestrationV2SubagentOrigin,
    OrchestrationV2TurnItem as Item, OrchestrationV2TurnItemStatus as ItemStatus,
    ProviderInstanceId, ProviderThreadId, PullRequestState, RunId, ThreadPullRequestLink,
    ThreadPullRequestLinkSource,
};

use super::items::TurnItemExt as _;

/// The turn item types that can stand for background work.
pub const BACKGROUND_ITEM_TYPES: [&str; 3] = ["command_execution", "dynamic_tool", "subagent"];

/// What is read to tell whether work still waits.
pub struct Background<'a> {
    /// The newest run that left the queue.
    pub latest_run: Option<&'a OrchestrationV2Run>,
    /// Whether some run is preparing, starting or running.
    pub has_active_run: bool,
    pub runs: &'a [OrchestrationV2Run],
    pub provider_threads: &'a [OrchestrationV2ProviderThread],
    pub active_provider_thread_id: Option<&'a ProviderThreadId>,
    /// The thread's unsettled items of [`BACKGROUND_ITEM_TYPES`].
    pub items: &'a [&'a Item],
    pub pull_requests: &'a [ThreadPullRequestLink],
}

impl<'a> Background<'a> {
    fn provider_threads(&self) -> impl Iterator<Item = &'a OrchestrationV2ProviderThread> {
        let active = self.active_provider_thread_id;
        self.provider_threads
            .iter()
            .filter(move |thread| active.is_none_or(|id| thread.id == *id))
    }

    fn running_items(&self) -> impl Iterator<Item = &'a Item> {
        let runs = self.runs;
        self.items.iter().copied().filter(move |item| {
            matches!(
                item.item_status(),
                ItemStatus::Pending | ItemStatus::Running | ItemStatus::Waiting
            ) && !is_persistent_tool(item)
                && !item.item_run_id().is_some_and(|id| {
                    runs.iter()
                        .any(|run| run.id == *id && run.status == RunStatus::RolledBack)
                })
        })
    }

    /// `backgroundWorkHoldsCompletion(derivePendingBackgroundWork(..))`.
    #[must_use]
    pub fn holds_completion(&self) -> bool {
        if self.has_active_run {
            return false;
        }
        let watch_holds = self.pull_requests.iter().any(watch_holds);
        // A rewind leaves the thread's pull request watches in place.
        let Some(latest) = self
            .latest_run
            .filter(|run| run.status != RunStatus::RolledBack)
        else {
            return watch_holds;
        };
        if !matches!(
            latest.status,
            RunStatus::Cancelled
                | RunStatus::Completed
                | RunStatus::Failed
                | RunStatus::Interrupted
                | RunStatus::Waiting
        ) {
            return false;
        }
        if watch_holds {
            return true;
        }
        let mut known = BTreeSet::new();
        for thread in self.provider_threads() {
            for task in &thread.pending_background_tasks {
                let id = task_id(task);
                if !id.is_empty() && known.insert(id.to_owned()) && task_holds_completion(task) {
                    return true;
                }
            }
        }
        self.running_items().any(|item| {
            // A command is as often a dev server as a wait: only a marked one holds.
            !matches!(item, Item::CommandExecution(_)) && !known.contains(&item_task_id(item))
        })
    }

    /// Whether a background subagent of this provider instance still runs.
    #[must_use]
    pub fn has_subagent(&self, instance: &ProviderInstanceId) -> bool {
        if self.has_active_run {
            return false;
        }
        self.provider_threads().any(|thread| {
            thread.provider_instance_id == *instance
                && thread
                    .pending_background_tasks
                    .iter()
                    .any(|task| matches!(task, Task::Subagent(_)) && !task_id(task).is_empty())
        }) || self.running_items().any(|item| {
            matches!(item, Item::Subagent(subagent) if subagent.provider_instance_id == *instance)
        })
    }
}

/// Whether any task of a provider thread's list holds its turn (`backgroundWorkHoldsCompletion`).
pub(crate) fn holds_completion_tasks<'t>(tasks: impl IntoIterator<Item = &'t Task>) -> bool {
    tasks.into_iter().any(task_holds_completion)
}

/// Whether a delegated task still owes its parent (`subagentHoldsCompletion`). Publishing a
/// child's result precedes scheduling the parent's wake.
pub(crate) fn subagent_holds_completion(task: &OrchestrationV2Subagent) -> bool {
    use ItemStatus as S;
    matches!(task.status, S::Pending | S::Running | S::Waiting)
        || (task.status != S::Idle
            && task.completion_delivery.as_ref().is_some_and(|delivery| {
                matches!(
                    delivery.state,
                    DeliveryState::Pending | DeliveryState::Claimed
                )
            }))
}

/// Commands and monitors hold a turn open only when the agent marked them awaited.
#[must_use]
pub fn task_holds_completion(task: &Task) -> bool {
    match task {
        Task::Subagent(_) | Task::BackgroundTask(_) => true,
        Task::Command(task) => task.awaited.is_some(),
        Task::Monitor(task) => task.awaited.is_some(),
    }
}

#[must_use]
pub fn task_id(task: &Task) -> &str {
    match task {
        Task::Subagent(task) => &task.task_id,
        Task::Command(task) => &task.task_id,
        Task::Monitor(task) => &task.task_id,
        Task::BackgroundTask(task) => &task.task_id,
    }
}

/// The run whose turn started the task, when the provider told.
#[must_use]
pub fn task_run_id(task: &Task) -> Option<&RunId> {
    match task {
        Task::Subagent(task) => task.run_id.as_ref(),
        Task::Command(task) => task.run_id.as_ref(),
        Task::Monitor(task) => task.run_id.as_ref(),
        Task::BackgroundTask(task) => task.run_id.as_ref(),
    }
}

/// The id a provider task list names the item by.
fn item_task_id(item: &Item) -> String {
    if let Item::Subagent(subagent) = item
        && subagent.origin == OrchestrationV2SubagentOrigin::AppOwned
    {
        return subagent.subagent_id.as_str().to_owned();
    }
    item.item_native_ref()
        .and_then(|reference| reference.native_id.as_deref())
        .filter(|id| !id.is_empty())
        .map_or_else(|| item.item_id().as_str().to_owned(), str::to_owned)
}

fn is_persistent_tool(item: &Item) -> bool {
    matches!(item, Item::DynamicTool(tool)
        if tool.input.get("persistent") == Some(&serde_json::Value::Bool(true)))
}

/// A watch holds while its checks run, or while it waits for the merge it was told to act on.
fn watch_holds(link: &ThreadPullRequestLink) -> bool {
    link.source != ThreadPullRequestLinkSource::StackDismissed
        && link.watch.as_ref().is_some_and(|watch| {
            watch.checks_pending != Some(false)
                || watch.until.is_some()
                || link
                    .snapshot
                    .as_ref()
                    .is_some_and(|snapshot| snapshot.state == PullRequestState::Merged)
        })
}
