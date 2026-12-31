//! Questions about a thread's records that several planners and reactions ask.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use vanish_contracts::{
    CommandId, DateTimeUtc, ModelSelection, NodeId, OrchestrationV2Actor, OrchestrationV2AppThread,
    OrchestrationV2AppThreadLineage, OrchestrationV2AppThreadLineageRelationshipToParent,
    OrchestrationV2ContextSourcePoint, OrchestrationV2ContextTransfer,
    OrchestrationV2ContextTransferStatus, OrchestrationV2ContextTransferType,
    OrchestrationV2CreationSource, OrchestrationV2LinkedSender, OrchestrationV2ProviderFailure,
    OrchestrationV2ProviderFailureClass, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderTurn, OrchestrationV2Run, OrchestrationV2RunAttempt,
    OrchestrationV2RunAttemptStatus, OrchestrationV2RunModes, OrchestrationV2RunStatus,
    OrchestrationV2ThreadHandoff, OrchestrationV2ThreadLaunchWorkspaceStrategy,
    OrchestrationV2TurnItem, OrchestrationV2TurnItemError, OrchestrationV2TurnItemStatus,
    OrchestrationV2TurnItemUserMessage, OrchestrationV2UserMessageInputIntent, ProviderInstanceId,
    ProviderThreadId, RunAttemptId, RunId, ScheduledTaskId, ThreadId,
};

use super::items::TurnItemExt;
use super::queue::cancelled_before_start;
use super::{View, limit_recovery};
use crate::model::Error;

/// Once departure begins only the destination may change the conversation.
pub(crate) fn ensure_not_moved(
    thread: &OrchestrationV2AppThread,
    command_id: &CommandId,
) -> Result<(), Error> {
    let (label, departed) = match &thread.handoff {
        Some(OrchestrationV2ThreadHandoff::Departing(handoff)) => (&handoff.label, false),
        Some(OrchestrationV2ThreadHandoff::Departed(handoff)) => (&handoff.label, true),
        _ => return Ok(()),
    };
    Err(Error::ThreadMoved {
        command_id: command_id.clone(),
        thread_id: thread.id.clone(),
        label: label.clone(),
        departed,
    })
}

/// Same instance, model and options; the order of different options does not matter.
#[must_use]
pub fn model_selections_equal(left: &ModelSelection, right: &ModelSelection) -> bool {
    fn options(selection: &ModelSelection) -> Vec<&vanish_contracts::ProviderOptionSelection> {
        let mut options: Vec<_> = selection
            .options
            .iter()
            .flat_map(|options| options.0.iter())
            .collect();
        // Stable: readers use the first entry of an id.
        options.sort_by(|left, right| left.id.cmp(&right.id));
        options
    }
    left.instance_id == right.instance_id
        && left.model == right.model
        && options(left) == options(right)
}

/// The modes a run with `own` ones works in.
#[must_use]
pub fn run_modes(
    thread: &OrchestrationV2AppThread,
    own: Option<&OrchestrationV2RunModes>,
) -> OrchestrationV2RunModes {
    let chat = OrchestrationV2RunModes {
        runtime_mode: thread.runtime_mode,
        interaction_mode: thread.interaction_mode,
    };
    own.map_or(chat, |own| own.within(chat))
}

/// Whether a message with modes of its own may join the turn of `target`, which keeps the ones it
/// began with.
pub fn turn_takes(
    view: &View<'_>,
    thread: &OrchestrationV2AppThread,
    target: &OrchestrationV2Run,
    own: Option<&OrchestrationV2RunModes>,
) -> Result<bool, Error> {
    let Some(own) = own else {
        return Ok(true);
    };
    let attempt: Option<OrchestrationV2RunAttempt> = match &target.active_attempt_id {
        Some(id) => view.record("attempt", id.as_str())?,
        None => None,
    };
    let turn = attempt
        .and_then(|attempt| attempt.started_modes)
        .unwrap_or_else(|| run_modes(thread, target.modes.as_ref()));
    Ok(turn.takes(run_modes(thread, Some(own))))
}

/// The modes of the turn that runs, or ran last: what its agent may do.
pub fn turn_modes(
    view: &View<'_>,
    thread: &OrchestrationV2AppThread,
) -> Result<OrchestrationV2RunModes, Error> {
    let latest = limit_recovery::latest_executed_run(view.conn(), &thread.id)?;
    Ok(run_modes(thread, latest.and_then(|run| run.modes).as_ref()))
}

/// Held queues can run out of ordinal order; unfinished runs count as latest.
#[must_use]
pub fn run_ran_after(run: &OrchestrationV2Run, other: &OrchestrationV2Run) -> bool {
    let end =
        |run: &OrchestrationV2Run| run.completed_at.map_or(i64::MAX, DateTimeUtc::epoch_millis);
    if end(run) == end(other) {
        run.ordinal > other.ordinal
    } else {
        end(run) > end(other)
    }
}

/// The run that ran last: queued runs and runs cancelled before they started did not run.
#[must_use]
pub fn latest_executed_run(runs: &[OrchestrationV2Run]) -> Option<&OrchestrationV2Run> {
    runs.iter()
        .filter(|run| {
            run.status != OrchestrationV2RunStatus::Queued
                && !(run.status == OrchestrationV2RunStatus::Cancelled && run.started_at.is_none())
        })
        .reduce(|latest, run| {
            if run_ran_after(run, latest) {
                run
            } else {
                latest
            }
        })
}

/// Work started now would run in the project checkout, not the worktree the thread asked for.
#[must_use]
pub fn worktree_pending(worktree_path: Option<&str>, runs: &[OrchestrationV2Run]) -> bool {
    use OrchestrationV2RunStatus as S;
    worktree_path.is_none()
        && latest_executed_run(runs).is_some_and(|latest| {
            matches!(latest.status, S::Preparing | S::Failed | S::Interrupted)
                && latest.started_at.is_none()
                && matches!(
                    latest.workspace_preparation,
                    Some(OrchestrationV2ThreadLaunchWorkspaceStrategy::Worktree(_))
                )
        })
}

/// The newest error of a failed run's own turn.
#[must_use]
pub fn latest_root_provider_failure_item<'a>(
    run: &OrchestrationV2Run,
    items: &'a [OrchestrationV2TurnItem],
) -> Option<&'a OrchestrationV2TurnItemError> {
    if run.status != OrchestrationV2RunStatus::Failed {
        return None;
    }
    items
        .iter()
        .filter_map(|item| match item {
            OrchestrationV2TurnItem::Error(error)
                if error.status == OrchestrationV2TurnItemStatus::Failed
                    && error.run_id.as_ref() == Some(&run.id)
                    && error.node_id == run.root_node_id =>
            {
                Some(error.as_ref())
            }
            _ => None,
        })
        .max_by(|left, right| {
            (left.updated_at, left.ordinal, &left.id).cmp(&(
                right.updated_at,
                right.ordinal,
                &right.id,
            ))
        })
}

#[must_use]
pub fn latest_root_provider_failure<'a>(
    run: &OrchestrationV2Run,
    items: &'a [OrchestrationV2TurnItem],
) -> Option<&'a OrchestrationV2ProviderFailure> {
    latest_root_provider_failure_item(run, items).map(|item| &item.failure)
}

/// The run a usage limit stopped, when it is the last one that ran.
#[must_use]
pub fn usage_limit_blocked_run<'a>(
    runs: &'a [OrchestrationV2Run],
    items: &[OrchestrationV2TurnItem],
    session_error: Option<&str>,
) -> Option<&'a OrchestrationV2Run> {
    let executed = latest_executed_run(runs)?;
    let failure = latest_root_provider_failure(executed, items)?;
    // A newer session error replaces the run's failure.
    let current = session_error.is_none_or(|error| error == failure.message);
    (current && failure.class == OrchestrationV2ProviderFailureClass::UsageLimit)
        .then_some(executed)
}

const REFUSED_CONTINUATION_BACKOFF_MINUTES: [i64; 3] = [2, 5, 15];

/// A usage-limit failure, with its reset when that is after the run ended.
fn later_usage_limit_reset<'a>(
    run: &OrchestrationV2Run,
    items: &'a [OrchestrationV2TurnItem],
) -> Option<Option<&'a str>> {
    let failure = latest_root_provider_failure(run, items)?;
    if failure.class != OrchestrationV2ProviderFailureClass::UsageLimit {
        return None;
    }
    let ended = run.completed_at.unwrap_or(run.requested_at);
    Some(
        failure
            .reset_at
            .as_ref()
            .and_then(Option::as_deref)
            .filter(|reset| DateTimeUtc::parse(reset).is_some_and(|reset| reset > ended)),
    )
}

/// `run` and the runs its continuation chain retries, as far as the backoff can count.
#[must_use]
pub fn usage_limit_continuation_chain<'a>(
    run: &'a OrchestrationV2Run,
    runs: &'a [OrchestrationV2Run],
) -> Vec<&'a OrchestrationV2Run> {
    let mut chain = vec![run];
    let mut current = run;
    while chain.len() <= REFUSED_CONTINUATION_BACKOFF_MINUTES.len() {
        let Some(source) = current.usage_limit_continuation_of_run_id.as_ref() else {
            break;
        };
        let Some(next) = runs.iter().find(|candidate| &candidate.id == source) else {
            break;
        };
        current = next;
        chain.push(current);
    }
    chain
}

/// When recovery retries a continuation refused `refusals` times in a row; `None` once it gives up.
#[must_use]
pub fn refused_continuation_retry_at(ended_at: DateTimeUtc, refusals: usize) -> Option<String> {
    let minutes = REFUSED_CONTINUATION_BACKOFF_MINUTES.get(refusals.checked_sub(1)?)?;
    DateTimeUtc::from_epoch_millis(ended_at.epoch_millis().saturating_add(minutes * 60_000))
        .ok()
        .map(|at| at.to_string())
}

/// When usage-limit recovery may resume `run`: the provider's reset when it is after the run
/// ended. A continuation refused with no later reset retries after a backoff; any other limited
/// run without a later reset has nothing to wait for.
#[must_use]
pub fn usage_limit_recovery_reset_at(
    run: &OrchestrationV2Run,
    runs: &[OrchestrationV2Run],
    items: &[OrchestrationV2TurnItem],
) -> Option<String> {
    if let Some(reset) = later_usage_limit_reset(run, items)? {
        return Some(reset.to_owned());
    }
    let refusals = usage_limit_continuation_chain(run, runs)
        .into_iter()
        .take_while(|current| {
            current.usage_limit_continuation_of_run_id.is_some()
                && later_usage_limit_reset(current, items) == Some(None)
        })
        .count();
    refused_continuation_retry_at(run.completed_at.unwrap_or(run.requested_at), refusals)
}

/// The highest-ordinal run that is neither held in the queue nor outlived before it started.
#[must_use]
pub fn latest_unheld_run(runs: &[OrchestrationV2Run]) -> Option<&OrchestrationV2Run> {
    // Steering a queued message cancels its run before it starts; the earlier run it went to
    // outlives the cancellation and presents as latest.
    let outlived = |run: &OrchestrationV2Run| {
        let Some(cancelled_at) = run.completed_at else {
            return false;
        };
        run.status == OrchestrationV2RunStatus::Cancelled
            && run.started_at.is_none()
            && runs.iter().any(|earlier| {
                earlier.ordinal < run.ordinal
                    && earlier.status != OrchestrationV2RunStatus::Queued
                    && earlier.completed_at.is_none_or(|at| at >= cancelled_at)
            })
    };
    runs.iter()
        .filter(|run| {
            !(run.status == OrchestrationV2RunStatus::Queued && run.queue_held == Some(true))
                && !outlived(run)
        })
        .max_by_key(|run| run.ordinal)
}

/// The latest provider turn of an attempt. A goal can span several turns of one attempt.
#[must_use]
pub fn latest_provider_turn_for_attempt<'a>(
    turns: &'a [OrchestrationV2ProviderTurn],
    attempt_id: Option<&RunAttemptId>,
) -> Option<&'a OrchestrationV2ProviderTurn> {
    let attempt_id = attempt_id?;
    turns
        .iter()
        .filter(|turn| turn.run_attempt_id.as_ref() == Some(attempt_id))
        .max_by_key(|turn| turn.ordinal)
}

#[must_use]
pub fn provider_thread_for_run<'a>(
    provider_threads: &'a [OrchestrationV2ProviderThread],
    run: &OrchestrationV2Run,
) -> Option<&'a OrchestrationV2ProviderThread> {
    let id = run.provider_thread_id.as_ref()?;
    provider_threads.iter().find(|thread| &thread.id == id)
}

/// The provider turn of the run's current attempt.
#[must_use]
pub fn provider_turn_for_run<'a>(
    turns: &'a [OrchestrationV2ProviderTurn],
    attempts: &[OrchestrationV2RunAttempt],
    run: &OrchestrationV2Run,
) -> Option<&'a OrchestrationV2ProviderTurn> {
    let attempt_id = run.active_attempt_id.as_ref()?;
    latest_provider_turn_for_attempt(turns, Some(attempt_id)).or_else(|| {
        let named = attempts
            .iter()
            .find(|attempt| &attempt.id == attempt_id)?
            .provider_turn_id
            .as_ref()?;
        turns.iter().find(|turn| &turn.id == named)
    })
}

/// Where a context transfer from `run` starts.
#[must_use]
pub fn context_source_point_for_run(
    thread_id: &ThreadId,
    provider_threads: &[OrchestrationV2ProviderThread],
    turns: &[OrchestrationV2ProviderTurn],
    attempts: &[OrchestrationV2RunAttempt],
    run: &OrchestrationV2Run,
) -> OrchestrationV2ContextSourcePoint {
    OrchestrationV2ContextSourcePoint {
        thread_id: thread_id.clone(),
        run_id: Some(run.id.clone()),
        checkpoint_id: run.checkpoint_id.clone(),
        turn_item_id: None,
        provider_thread_ref: provider_thread_for_run(provider_threads, run)
            .and_then(|thread| thread.native_thread_ref.clone()),
        provider_turn_ref: provider_turn_for_run(turns, attempts, run)
            .and_then(|turn| turn.native_turn_ref.clone()),
    }
}

/// The fork transfer `thread_id` has not taken up yet.
#[must_use]
pub fn pending_fork_transfer<'a>(
    transfers: &'a [OrchestrationV2ContextTransfer],
    thread_id: &ThreadId,
) -> Option<&'a OrchestrationV2ContextTransfer> {
    transfers.iter().find(|transfer| {
        is_pending_into(
            transfer,
            OrchestrationV2ContextTransferType::Fork,
            thread_id,
        )
    })
}

#[must_use]
pub fn pending_merge_back_transfers<'a>(
    transfers: &'a [OrchestrationV2ContextTransfer],
    thread_id: &ThreadId,
) -> Vec<&'a OrchestrationV2ContextTransfer> {
    transfers
        .iter()
        .filter(|transfer| {
            is_pending_into(
                transfer,
                OrchestrationV2ContextTransferType::MergeBack,
                thread_id,
            )
        })
        .collect()
}

fn is_pending_into(
    transfer: &OrchestrationV2ContextTransfer,
    kind: OrchestrationV2ContextTransferType,
    thread_id: &ThreadId,
) -> bool {
    transfer.r#type == kind
        && &transfer.target_thread_id == thread_id
        && transfer.status == OrchestrationV2ContextTransferStatus::Pending
}

/// The most recently updated; the later one on a tie.
#[must_use]
pub fn latest_context_transfer<'a>(
    transfers: &[&'a OrchestrationV2ContextTransfer],
) -> Option<&'a OrchestrationV2ContextTransfer> {
    transfers
        .iter()
        .copied()
        .max_by_key(|transfer| transfer.updated_at)
}

/// A run whose messages reached a provider, so a handoff can carry it.
#[must_use]
pub fn is_handoff_source_run(run: &OrchestrationV2Run) -> bool {
    use OrchestrationV2RunStatus as S;
    matches!(run.status, S::Completed | S::Failed | S::Interrupted)
        || (run.status == S::Cancelled && run.started_at.is_some())
}

#[must_use]
pub fn last_delivered_run_for_provider_thread<'a>(
    runs: &'a [OrchestrationV2Run],
    turns: &[OrchestrationV2ProviderTurn],
    provider_thread_id: &ProviderThreadId,
) -> Option<&'a OrchestrationV2Run> {
    runs.iter().rev().find(|run| {
        is_handoff_source_run(run)
            && run.provider_thread_id.as_ref() == Some(provider_thread_id)
            && (run.status == OrchestrationV2RunStatus::Completed
                || turns.iter().any(|turn| {
                    turn.run_attempt_id == run.active_attempt_id && turn.prompt_dropped.is_none()
                }))
    })
}

/// The thread's own root provider threads of one instance that can still be resumed, newest
/// first. `items` must hold the prompts of the fresh-context runs.
#[must_use]
pub fn root_provider_threads_for_provider<'a>(
    thread_id: &ThreadId,
    provider_threads: &'a [OrchestrationV2ProviderThread],
    runs: &[OrchestrationV2Run],
    items: &[OrchestrationV2TurnItem],
    instance_id: &ProviderInstanceId,
    retired_by_compaction: &HashSet<ProviderThreadId>,
) -> Vec<&'a OrchestrationV2ProviderThread> {
    let boundary = context_boundary_ordinal(runs, items);
    let prompts = Prompts::of(items);
    let started_by_scheduled_fresh = |thread: &OrchestrationV2ProviderThread| {
        runs.iter()
            .filter(|run| Some(run.ordinal) == thread.first_run_ordinal)
            .any(|run| {
                prompts.is_scheduled_fresh(run)
                    // A schedule that launched the thread sent its first run without fresh
                    // context; once another run continued that session, it is the thread's.
                    || (run.ordinal == 1
                        && thread.last_run_ordinal == Some(run.ordinal)
                        && runs.iter().any(|other| {
                            other.status != OrchestrationV2RunStatus::Queued
                                && !cancelled_before_start(other)
                                && prompts.is_scheduled_fresh(other)
                                && prompts.scheduled_task(other) == prompts.scheduled_task(run)
                        }))
            })
    };
    let mut roots: Vec<_> = provider_threads
        .iter()
        .filter(|thread| {
            &thread.provider_instance_id == instance_id
                && thread.app_thread_id.as_ref() == Some(thread_id)
                && thread.owner_node_id.is_none()
                && (boundary == 0
                    || thread
                        .first_run_ordinal
                        .is_some_and(|first| first >= boundary))
                && !retired_by_compaction.contains(&thread.id)
                && !started_by_scheduled_fresh(thread)
        })
        .collect();
    roots.sort_by_key(|thread| {
        std::cmp::Reverse((thread.last_run_ordinal.unwrap_or(0), thread.updated_at))
    });
    roots
}

/// The thread a side chat reads its context from.
#[must_use]
pub fn side_chat_context_thread_id(lineage: &OrchestrationV2AppThreadLineage) -> Option<&ThreadId> {
    if lineage.side_chat == Some(true) {
        lineage.parent_thread_id.as_ref()
    } else {
        lineage.side_chat_context_thread_id.as_ref()
    }
}

/// Subagents, side chats and workflow steps show inside their parent, never in thread lists.
#[must_use]
pub fn is_listed_lineage(lineage: &OrchestrationV2AppThreadLineage) -> bool {
    !is_subagent_lineage(lineage)
        && lineage.side_chat != Some(true)
        && lineage.workflow_step != Some(true)
}

#[must_use]
pub fn is_subagent_lineage(lineage: &OrchestrationV2AppThreadLineage) -> bool {
    lineage.relationship_to_parent
        == Some(OrchestrationV2AppThreadLineageRelationshipToParent::Subagent)
}

/// A thread an agent delegated work to, here or from another of the user's servers.
#[must_use]
pub fn is_delegated_app_thread(thread: &OrchestrationV2AppThread) -> bool {
    is_subagent_lineage(&thread.lineage) || thread.delegated_from.is_some()
}

/// Provider-native subagent threads cannot receive messages.
#[must_use]
pub fn is_native_subagent_thread(thread: &OrchestrationV2AppThread) -> bool {
    is_subagent_lineage(&thread.lineage)
        && thread.creation_source == OrchestrationV2CreationSource::Provider
}

/// A `/compact` control message.
#[must_use]
pub fn is_compaction_command(text: &str, has_attachments: bool) -> bool {
    !has_attachments && text.trim().eq_ignore_ascii_case("/compact")
}

/// Who sent a message, for [`with_sender_note`].
#[derive(Debug, Clone, Copy)]
pub struct Sender<'a> {
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub scheduled_task_id: Option<&'a ScheduledTaskId>,
    pub sender_thread_id: Option<&'a ThreadId>,
    pub linked_sender: Option<&'a OrchestrationV2LinkedSender>,
}

/// Commands (`/…`) and skill mentions (`$name`) are parsed from the start of a prompt.
fn starts_with_command(text: &str) -> bool {
    let text = text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    let mut chars = text.chars();
    match chars.next() {
        Some('/') => true,
        // Unicode currency symbols (`\p{Sc}`).
        Some(
            '$'
            | '\u{a2}'..='\u{a5}'
            | '\u{58f}'
            | '\u{60b}'
            | '\u{7fe}'
            | '\u{7ff}'
            | '\u{9f2}'
            | '\u{9f3}'
            | '\u{9fb}'
            | '\u{af1}'
            | '\u{bf9}'
            | '\u{e3f}'
            | '\u{17db}'
            | '\u{20a0}'..='\u{20c0}'
            | '\u{a838}'
            | '\u{fdfc}'
            | '\u{fe69}'
            | '\u{ff04}'
            | '\u{ffe0}'
            | '\u{ffe1}'
            | '\u{ffe5}'
            | '\u{ffe6}'
            | '\u{11fdd}'..='\u{11fe0}'
            | '\u{1e2ff}'
            | '\u{1ecb0}',
        ) => chars
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-'))
            .any(|c| c.is_ascii_alphabetic()),
        _ => false,
    }
}

/// The text with a line the model reads first that says who sent it, unless a person typed it.
#[must_use]
pub fn with_sender_note<'a>(sender: Sender<'_>, text: &'a str) -> Cow<'a, str> {
    // Ids are strings, so their JSON is always writable.
    let quoted = |value: &str| serde_json::Value::from(value).to_string();
    let agent = sender.created_by == OrchestrationV2Actor::Agent;
    let note = match (sender.linked_sender.filter(|_| agent), sender.sender_thread_id.filter(|_| agent)) {
        (Some(linked), _) => format!(
            "[Vanish: the agent in Vanish thread {} on linked environment {} sent this message, not the user.]",
            quoted(linked.thread_id.as_str()),
            quoted(linked.environment_id.as_str()),
        ),
        (None, Some(thread_id)) => format!(
            "[Vanish: the agent in Vanish thread {} sent this message, not the user.]",
            quoted(thread_id.as_str()),
        ),
        (None, None) => match sender.scheduled_task_id {
            Some(task_id) => format!(
                "[Vanish: scheduled task {} sent this prompt, not the user typing in this chat.]",
                quoted(task_id.as_str()),
            ),
            None if agent && sender.creation_source == OrchestrationV2CreationSource::Mcp => {
                "[Vanish: this message came through Vanish's tools, not from the user typing in this chat.]"
                    .to_owned()
            }
            None => return Cow::Borrowed(text),
        },
    };
    if starts_with_command(text) {
        Cow::Borrowed(text)
    } else if text.is_empty() {
        Cow::Owned(note)
    } else {
        Cow::Owned(format!("{note}\n\n{text}"))
    }
}

/// The first prompt of each run and each message, for the context boundary.
struct Prompts<'a> {
    by_run: HashMap<&'a RunId, &'a OrchestrationV2TurnItemUserMessage>,
    by_message: HashMap<&'a vanish_contracts::MessageId, &'a OrchestrationV2TurnItemUserMessage>,
}

impl<'a> Prompts<'a> {
    fn of(items: impl IntoIterator<Item = &'a OrchestrationV2TurnItem>) -> Self {
        use OrchestrationV2UserMessageInputIntent as Intent;
        let mut prompts = Self {
            by_run: HashMap::new(),
            by_message: HashMap::new(),
        };
        for item in items {
            let OrchestrationV2TurnItem::UserMessage(item) = item else {
                continue;
            };
            // A notification can start a run, leaving a steer as its first user message.
            if !matches!(item.input_intent, Intent::TurnStart | Intent::QueuedTurn) {
                continue;
            }
            if let Some(run_id) = &item.run_id {
                let first = prompts.by_run.entry(run_id).or_insert(item);
                if item.ordinal < first.ordinal {
                    *first = item;
                }
            }
            prompts.by_message.entry(&item.message_id).or_insert(item);
        }
        prompts
    }

    fn scheduled_task(&self, run: &OrchestrationV2Run) -> Option<&'a ScheduledTaskId> {
        self.by_run
            .get(&run.id)
            .or_else(|| self.by_message.get(&run.user_message_id))?
            .scheduled_task_id
            .as_ref()
    }

    /// A fresh-session schedule run starts a side conversation; the thread's own continues past it.
    fn is_scheduled_fresh(&self, run: &OrchestrationV2Run) -> bool {
        run.fresh_context == Some(true) && self.scheduled_task(run).is_some()
    }
}

/// The schedule that sent the run's prompt. `items` must hold the run's prompts.
#[must_use]
pub fn scheduled_run_task_id<'a>(
    run: &OrchestrationV2Run,
    items: &'a [OrchestrationV2TurnItem],
) -> Option<&'a ScheduledTaskId> {
    Prompts::of(items).scheduled_task(run)
}

#[must_use]
pub fn is_scheduled_fresh_run(run: &OrchestrationV2Run, items: &[OrchestrationV2TurnItem]) -> bool {
    Prompts::of(items).is_scheduled_fresh(run)
}

/// The run holds the thread's turn now.
#[must_use]
pub fn is_active_run(run: &OrchestrationV2Run) -> bool {
    use OrchestrationV2RunStatus as S;
    matches!(
        run.status,
        S::Preparing | S::Starting | S::Running | S::Waiting
    )
}

/// The ordinal of the latest fresh-context run that counts: runs before it never reach a provider
/// again. `items` must hold the prompts of the fresh-context runs.
#[must_use]
pub fn context_boundary_ordinal<'a>(
    runs: &[OrchestrationV2Run],
    items: impl IntoIterator<Item = &'a OrchestrationV2TurnItem>,
) -> u64 {
    let prompts = Prompts::of(items);
    runs.iter()
        .filter(|run| {
            run.fresh_context == Some(true)
                && !matches!(
                    run.status,
                    OrchestrationV2RunStatus::Queued | OrchestrationV2RunStatus::RolledBack
                )
                && !cancelled_before_start(run)
                && !prompts.is_scheduled_fresh(run)
        })
        .map(|run| run.ordinal)
        .max()
        .unwrap_or(0)
}

/// The boundary, and the items of the runs from it on: all of them when nothing was cleared.
#[must_use]
pub fn turn_items_since_context_boundary<'a>(
    runs: &[OrchestrationV2Run],
    items: &[&'a OrchestrationV2TurnItem],
) -> (u64, Vec<&'a OrchestrationV2TurnItem>) {
    let boundary = context_boundary_ordinal(runs, items.iter().copied());
    if boundary == 0 {
        return (boundary, items.to_vec());
    }
    let kept: HashSet<&RunId> = runs
        .iter()
        .filter(|run| run.ordinal >= boundary)
        .map(|run| &run.id)
        .collect();
    let since = items
        .iter()
        .copied()
        .filter(|item| item.item_run_id().is_some_and(|id| kept.contains(id)))
        .collect();
    (boundary, since)
}

/// Root provider threads another one has compacted past: resuming one would bring back what that
/// compaction dropped. `items` must hold the prompts of the fresh-context runs.
#[must_use]
pub fn provider_threads_retired_by_compaction(
    thread_id: &ThreadId,
    provider_threads: &[OrchestrationV2ProviderThread],
    runs: &[OrchestrationV2Run],
    items: &[OrchestrationV2TurnItem],
    completed_compactions: &[OrchestrationV2TurnItem],
) -> HashSet<ProviderThreadId> {
    let roots: Vec<&OrchestrationV2ProviderThread> = provider_threads
        .iter()
        .filter(|thread| {
            thread.app_thread_id.as_ref() == Some(thread_id) && thread.owner_node_id.is_none()
        })
        .collect();
    // A fresh-session schedule run compacts its own side conversation, not the thread's.
    let prompts = Prompts::of(items);
    let ordinals: HashMap<&RunId, u64> = runs
        .iter()
        .filter(|run| {
            run.status != OrchestrationV2RunStatus::RolledBack && !prompts.is_scheduled_fresh(run)
        })
        .map(|run| (&run.id, run.ordinal))
        .collect();
    let mut compacted_at: HashMap<&ProviderThreadId, u64> = HashMap::new();
    for item in completed_compactions {
        let OrchestrationV2TurnItem::Compaction(item) = item else {
            continue;
        };
        if item.status != OrchestrationV2TurnItemStatus::Completed {
            continue;
        }
        let Some(provider_thread_id) = &item.provider_thread_id else {
            continue;
        };
        if !roots.iter().any(|root| &root.id == provider_thread_id) {
            continue;
        }
        if let Some(&ordinal) = item.run_id.as_ref().and_then(|id| ordinals.get(id)) {
            let at = compacted_at.entry(provider_thread_id).or_insert(0);
            *at = (*at).max(ordinal);
        }
    }
    roots
        .into_iter()
        .filter(|root| {
            // Imported, forked and rewound roots hold native history; reservations do not.
            let last = root
                .last_run_ordinal
                .or_else(|| root.native_thread_ref.is_some().then_some(0));
            last.is_some_and(|last| {
                compacted_at
                    .iter()
                    .any(|(&id, &ordinal)| id != &root.id && ordinal > last)
            })
        })
        .map(|root| root.id.clone())
        .collect()
}

/// Which turn items belong to the conversation.
pub struct Visibility<'a> {
    /// Rolled-back runs, and runs whose queued input was never delivered.
    hidden_runs: HashMap<&'a RunId, OrchestrationV2RunStatus>,
    superseded_roots: HashSet<(&'a RunId, &'a NodeId)>,
    interrupted_runs: HashSet<RunId>,
}

impl<'a> Visibility<'a> {
    pub fn new<'i>(
        runs: &'a [OrchestrationV2Run],
        attempts: &'a [OrchestrationV2RunAttempt],
        items: impl IntoIterator<Item = &'i OrchestrationV2TurnItem>,
    ) -> Self {
        use OrchestrationV2RunStatus as S;
        let hidden_runs = runs
            .iter()
            .filter(|run| {
                matches!(run.status, S::RolledBack | S::Queued)
                    || (run.status == S::Cancelled && run.started_at.is_none())
            })
            .map(|run| (&run.id, run.status))
            .collect();
        let superseded_roots: HashSet<_> = attempts
            .iter()
            .filter(|attempt| attempt.status == OrchestrationV2RunAttemptStatus::Superseded)
            .map(|attempt| (&attempt.run_id, &attempt.root_node_id))
            .collect();
        let interrupted_runs = if superseded_roots.is_empty() {
            HashSet::new()
        } else {
            items
                .into_iter()
                .filter_map(|item| match item {
                    OrchestrationV2TurnItem::RunInterruptRequest(request)
                        if request.status != OrchestrationV2TurnItemStatus::Cancelled =>
                    {
                        request.run_id.clone()
                    }
                    _ => None,
                })
                .collect()
        };
        Self {
            hidden_runs,
            superseded_roots,
            interrupted_runs,
        }
    }

    #[must_use]
    pub fn shows(&self, item: &OrchestrationV2TurnItem) -> bool {
        let status = item.item_run_id().and_then(|id| self.hidden_runs.get(id));
        if status == Some(&OrchestrationV2RunStatus::RolledBack) {
            return false;
        }
        match item {
            OrchestrationV2TurnItem::UserMessage(message) => {
                status.is_none()
                    || message.input_intent != OrchestrationV2UserMessageInputIntent::QueuedTurn
            }
            // A stop that was folded into a steer shows only when it was asked for.
            OrchestrationV2TurnItem::RunInterruptResult(result) => {
                match (&result.run_id, &result.node_id) {
                    (Some(run_id), Some(node_id)) => {
                        !self.superseded_roots.contains(&(run_id, node_id))
                            || self.interrupted_runs.contains(run_id)
                    }
                    _ => true,
                }
            }
            _ => true,
        }
    }
}
