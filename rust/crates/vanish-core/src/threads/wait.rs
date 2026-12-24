use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::broadcast::{self, error::RecvError};
use tokio::time::Instant;
use vanish_contracts::{
    MessageId, OrchestrationV2ConversationMessage,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent,
    OrchestrationV2PendingRuntimeRequestSummaryKind as RequestKind, OrchestrationV2ProviderThread,
    OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2RuntimeRequestResponseCapability as Capability, OrchestrationV2Subagent,
    OrchestrationV2TurnItem, RunId, RuntimeRequestId, ThreadId, canonical_json_digest,
};
use vanish_db::rusqlite::Connection;

use super::{ThreadError, Threads, live};
use crate::decide::View;
use crate::decide::background::task_run_id;
use crate::decide::delegation::is_unread_steer;
use crate::decide::restart_note::is_awaited;
use crate::decide::task_result::{
    ProgressState, delegated_task_progress, delegated_task_report_runs, is_terminal_run,
};
use crate::decide::thread_state::{latest_unheld_run, run_ran_after};
use crate::ids;
use crate::model::{DomainEvent, EffectStatus, Error, EventExt as _, Publication};
use crate::recovery::notes::{latest_restart_continuation, never_started};
use crate::store::reads;

/// What to wait for in a chat.
#[derive(Debug, Clone)]
pub struct Wait {
    pub thread_id: ThreadId,
    /// Absent: the chat's newest run.
    pub run_id: Option<RunId>,
    /// Enough that the run left the queue.
    pub until_started: bool,
    /// The run's own result, handed in, when it owes one.
    pub until_output: bool,
    /// Also the tasks the run delegated and the turns they wake.
    pub until_delegated_work_settled: bool,
    /// Ends early when the questions that hold the run are not the ones this digest names.
    pub question_cursor: Option<String>,
    pub timeout: Duration,
}

impl Wait {
    /// Until the named run, or the newest one, has ended.
    #[must_use]
    pub fn for_run(thread_id: ThreadId, run_id: Option<RunId>, timeout: Duration) -> Self {
        Self {
            thread_id,
            run_id,
            until_started: false,
            until_output: false,
            until_delegated_work_settled: false,
            question_cursor: None,
            timeout,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Waited {
    pub run: Option<OrchestrationV2Run>,
    pub timed_out: bool,
    /// The questions open now, when they ended the wait.
    pub pending_questions: Option<Vec<RuntimeRequestId>>,
    /// With delegated work: the run whose reply answers for all of it.
    pub result_run: Option<OrchestrationV2Run>,
}

/// The digest `question_cursor` is compared with.
#[must_use]
pub fn question_digest(requests: &[RuntimeRequestId]) -> String {
    canonical_json_digest(&requests.iter().map(|id| id.as_str()).collect())
}

/// The run being waited for: a restart continues it as a new run, and Send now moves its message.
#[derive(Debug, Clone)]
struct Follow {
    selected: OrchestrationV2Run,
    target: RunId,
    /// Work counts from the run that answers, so messages queued after it are left out.
    anchor: OrchestrationV2Run,
}

struct State {
    run: OrchestrationV2Run,
    /// A steer that nobody read may still become a turn of its own.
    held: bool,
    settled: bool,
    questions: Option<Vec<RuntimeRequestId>>,
    result_run: Option<OrchestrationV2Run>,
    /// A restart continuation the wait depends on. A declined one writes no event.
    continuation: Option<RunId>,
}

struct Reader<'a> {
    view: View<'a>,
    input: &'a Wait,
    follow: Follow,
    continuation: Option<RunId>,
}

type Read<T> = Result<T, ThreadError>;

/// Newest first, enough to find the run a chat is at.
fn recent_runs(view: &View<'_>, thread_id: &ThreadId) -> Result<Vec<OrchestrationV2Run>, Error> {
    view.bodies(
        "runs",
        "SELECT body FROM runs WHERE thread_id = ?1 ORDER BY ordinal DESC LIMIT 64",
        [thread_id.as_str()],
    )
}

/// The run and those that continue it after restarts.
fn with_continuations(
    view: &View<'_>,
    thread_id: &ThreadId,
    run_id: &RunId,
) -> Result<Vec<OrchestrationV2Run>, Error> {
    let mut runs: Vec<OrchestrationV2Run> = view.run(thread_id, run_id)?.into_iter().collect();
    while let Some(last) = runs.last() {
        let mut next: Vec<OrchestrationV2Run> = view.bodies(
            "runs",
            "SELECT body FROM runs WHERE thread_id = ?1 AND ordinal > ?2
               AND json_extract(body, '$.restartContinuationOfRunId') = ?3
             ORDER BY ordinal LIMIT 1",
            (
                thread_id.as_str(),
                i64::try_from(last.ordinal).unwrap_or(i64::MAX),
                last.id.as_str(),
            ),
        )?;
        match next.pop() {
            Some(run) => runs.push(run),
            None => break,
        }
    }
    Ok(runs)
}

pub(super) fn continuation_pending(view: &View<'_>, run_id: &RunId) -> Result<bool, Error> {
    let effect = view.effect(&format!("effect:restart-continuation:{run_id}"))?;
    Ok(effect.is_some_and(|effect| {
        matches!(effect.status, EffectStatus::Pending | EffectStatus::Running)
    }))
}

/// Whether the run lost awaited work of the runs `owns` names, which its continuation restarts.
pub(super) fn carries_awaited_work(
    run: &OrchestrationV2Run,
    owns: impl Fn(&RunId) -> bool,
) -> bool {
    run.restart_cancelled_background_work
        .iter()
        .flatten()
        .any(|work| is_awaited(work) && work.run_id.as_ref().is_some_and(&owns))
}

/// Everything about a thread's delegated work.
struct Work {
    runs: Vec<OrchestrationV2Run>,
    messages: Vec<OrchestrationV2ConversationMessage>,
    subagents: Vec<OrchestrationV2Subagent>,
    provider_threads: Vec<OrchestrationV2ProviderThread>,
}

impl Reader<'_> {
    fn thread_id(&self) -> &ThreadId {
        &self.input.thread_id
    }

    fn message_run(&self, message_id: &MessageId) -> Result<Option<RunId>, Error> {
        Ok(self
            .view
            .message(message_id)?
            .and_then(|message| message.run_id))
    }

    fn outcome(&mut self) -> Read<State> {
        let thread_id = self.input.thread_id.clone();
        let requested = self
            .input
            .run_id
            .clone()
            .unwrap_or_else(|| self.follow.target.clone());
        let missing = || ThreadError::RunNotFound {
            thread_id: thread_id.clone(),
            run_id: requested.clone(),
        };
        let mut chain = with_continuations(&self.view, &thread_id, &requested)?;
        let found = chain.first().cloned().ok_or_else(missing)?;
        let mut current = found.clone();
        if found.status == RunStatus::Cancelled {
            if self.input.run_id.is_none() {
                let mut runs = recent_runs(&self.view, &thread_id)?;
                runs.retain(|run| run.ordinal <= found.ordinal);
                if let Some(run) = latest_unheld_run(&runs) {
                    current = run.clone();
                }
            } else {
                // Send now cancels the queued run. Its message can move again if the turn
                // declines it or ends without reading it, so it is followed on each read.
                if let Some(moved_to) = self
                    .message_run(&found.user_message_id)?
                    .filter(|run_id| *run_id != found.id)
                {
                    let moved = with_continuations(&self.view, &thread_id, &moved_to)?;
                    if let Some(run) = moved.first() {
                        current = run.clone();
                        chain = moved;
                    }
                }
                self.follow.anchor = current.clone();
            }
            if current.id != chain[0].id {
                chain = with_continuations(&self.view, &thread_id, &current.id)?;
            }
        }
        self.follow.target = current.id.clone();
        let run = latest_restart_continuation(&chain, &current).clone();
        let terminal = is_terminal_run(run.status);
        let pending = terminal && continuation_pending(&self.view, &run.id)?;
        if pending {
            self.continuation = Some(run.id.clone());
        }
        let mut state = State {
            run,
            held: false,
            settled: false,
            questions: None,
            result_run: None,
            continuation: None,
        };
        // The turn can end before an unread steer is queued again.
        if terminal
            && (!self.input.until_started || self.input.until_delegated_work_settled)
            && self.input.run_id.is_some()
            && self.follow.anchor.user_message_id != self.follow.selected.user_message_id
            && self.steer_unread()?
        {
            state.held = true;
            return Ok(state);
        }
        let owes_output = self.input.until_output
            && state.run.status == RunStatus::Completed
            && state.run.output_schema.is_some()
            && state.run.output.is_none();
        state.settled = (terminal && !pending && !owes_output)
            || (self.input.until_started && state.run.status != RunStatus::Queued);
        Ok(state)
    }

    /// Whether the followed message was steered into a turn that has not read it.
    fn steer_unread(&self) -> Result<bool, Error> {
        let message_id = &self.follow.selected.user_message_id;
        // Some providers only report buffering once delivery starts.
        if !reads::unsettled_steer_ids(self.view.conn(), self.thread_id(), Some(message_id))?
            .is_empty()
        {
            return Ok(true);
        }
        let item = self.view.turn_item(&ids::user_turn_item(message_id))?;
        Ok(item.is_some_and(|item| is_unread_steer(&item))
            || self.message_run(message_id)?.as_ref() != Some(&self.follow.anchor.id))
    }

    /// The run that answers for `run` and its delegated work, and the runs of that work.
    fn delegated(
        &mut self,
        run: &OrchestrationV2Run,
    ) -> Result<(Option<OrchestrationV2Run>, Vec<OrchestrationV2Run>), Error> {
        let named = self.input.run_id.is_some();
        // A named run removed before it started has no work; another run's reply is not its answer.
        if named && never_started(run) {
            return Ok((Some(run.clone()), Vec::new()));
        }
        let thread_id = self.input.thread_id.clone();
        let view = &self.view;
        let messages: Vec<OrchestrationV2ConversationMessage> = view.bodies(
            "messages",
            "SELECT body FROM messages
             WHERE thread_id = ?1 AND json_extract(body, '$.role') = 'user'
             ORDER BY created_at, id",
            [thread_id.as_str()],
        )?;
        let all = Work {
            runs: view.runs(&thread_id)?.to_vec(),
            messages,
            subagents: view.subagents(&thread_id)?.to_vec(),
            provider_threads: view.provider_threads(&thread_id)?.to_vec(),
        };
        let dropped = if named {
            other_work(&all, &self.follow.anchor)
        } else {
            BTreeSet::new()
        };
        let kept = |run_id: Option<&RunId>| run_id.is_none_or(|id| !dropped.contains(id));
        let work = Work {
            runs: all
                .runs
                .iter()
                .filter(|run| kept(Some(&run.id)))
                .cloned()
                .collect(),
            messages: all
                .messages
                .iter()
                .filter(|message| kept(message.run_id.as_ref()))
                .cloned()
                .collect(),
            subagents: all
                .subagents
                .iter()
                .filter(|task| kept(task.run_id.as_ref()))
                .cloned()
                .collect(),
            provider_threads: all
                .provider_threads
                .iter()
                .cloned()
                .map(|mut thread| {
                    thread
                        .pending_background_tasks
                        .retain(|task| kept(task_run_id(task)));
                    thread
                })
                .collect(),
        };
        let runs: Vec<&OrchestrationV2Run> = work.runs.iter().collect();
        let progress = delegated_task_progress(
            &runs,
            &work.messages,
            &work.subagents,
            &work.provider_threads,
            false,
        );
        let result_run = match progress.result_run {
            // A chat rewound past all its work has no answer to wait for.
            None if work.runs.iter().all(|run| is_terminal_run(run.status)) => {
                return Ok((work.runs.last().cloned(), work.runs));
            }
            Some(run) if progress.state == ProgressState::ResultAvailable => run,
            _ => return Ok((None, work.runs)),
        };
        let unread = view.open_turn_items(&thread_id)?.iter().any(|item| {
            use crate::decide::items::TurnItemExt as _;
            is_unread_steer(item) && item.item_run_id() == Some(&result_run.id)
        });
        let mut pending = None;
        for run in &all.runs {
            let counts = if dropped.contains(&run.id) {
                carries_awaited_work(run, |id| !dropped.contains(id))
            } else {
                run.id == result_run.id || run_ran_after(run, result_run)
            };
            if counts && continuation_pending(view, &run.id)? {
                pending = Some(run.id.clone());
                break;
            }
        }
        let answer = if pending.is_some() || (dropped.is_empty() && unread) {
            None
        } else {
            Some(self.reporting_run(&work, &runs, result_run)?)
        };
        self.continuation = pending.or(self.continuation.take());
        Ok((answer, work.runs))
    }

    /// Callers read only the named run, so a wake that ended without a reply names the run that
    /// reported before it. Looking back stops at a turn that was asked something.
    fn reporting_run(
        &self,
        work: &Work,
        runs: &[&OrchestrationV2Run],
        last: &OrchestrationV2Run,
    ) -> Result<OrchestrationV2Run, Error> {
        let is_wake = |run: &OrchestrationV2Run| {
            let mut own = work
                .messages
                .iter()
                .filter(|message| message.run_id.as_ref() == Some(&run.id))
                .peekable();
            own.peek().is_some() && own.all(|message| message.notification.is_some())
        };
        let has_report = |run: &OrchestrationV2Run| -> Result<bool, Error> {
            if run.output.is_some() {
                return Ok(true);
            }
            let said =
                self.view
                    .run_items_of_type(self.thread_id(), &run.id, "assistant_message")?;
            Ok(said.iter().any(|item| {
                matches!(item, OrchestrationV2TurnItem::AssistantMessage(item)
                    if !item.text.trim().is_empty())
            }))
        };
        if last.status != RunStatus::Completed || !is_wake(last) || has_report(last)? {
            return Ok(last.clone());
        }
        for earlier in delegated_task_report_runs(runs, &work.messages, last) {
            if has_report(earlier)? {
                return Ok(earlier.clone());
            }
            if !is_wake(earlier) {
                break;
            }
        }
        Ok(last.clone())
    }

    /// The live questions the working runs among `runs` wait on.
    fn blocking_questions(
        &self,
        runs: &[OrchestrationV2Run],
    ) -> Result<Vec<RuntimeRequestId>, Error> {
        let active: Vec<&OrchestrationV2Run> = runs
            .iter()
            .filter(|run| !is_terminal_run(run.status) && run.status != RunStatus::Queued)
            .collect();
        if active.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.view.conn();
        let mut questions = Vec::new();
        for request in reads::pending_runtime_requests(conn, self.thread_id())? {
            if request.kind == RequestKind::UserInput
                && matches!(request.response_capability, Capability::Live(_))
                && let Some(node) = reads::node(conn, &request.node_id)?
                && active
                    .iter()
                    .any(|run| Some(&run.id) == node.run_id.as_ref())
            {
                questions.push(request.id);
            }
        }
        questions.sort();
        Ok(questions)
    }

    fn evaluate(mut self) -> Read<(Follow, State)> {
        let mut state = self.outcome()?;
        // Only the runs whose work holds this wait open can ask its caller a question.
        let delegated = if state.settled && self.input.until_delegated_work_settled {
            let run = state.run.clone();
            Some(self.delegated(&run)?)
        } else {
            None
        };
        if let Some(cursor) = &self.input.question_cursor
            && !state.held
        {
            let runs = match &delegated {
                Some((_, runs)) => runs.as_slice(),
                None => std::slice::from_ref(&state.run),
            };
            let questions = self.blocking_questions(runs)?;
            if question_digest(&questions) != *cursor {
                state.settled = true;
                state.questions = Some(questions);
                return Ok((self.follow, state));
            }
        }
        if let Some((result_run, _)) = delegated {
            state.settled = result_run.is_some();
            state.result_run = result_run;
        }
        state.continuation = self.continuation;
        Ok((self.follow, state))
    }
}

/// The runs that are not part of what `anchor` asked for: earlier work it does not continue, and
/// turns other messages started. A later run counts when it continues a counted run or wakes for
/// one; a notification without a source run counts too.
fn other_work(all: &Work, anchor: &OrchestrationV2Run) -> BTreeSet<RunId> {
    let by_id: BTreeMap<&RunId, &OrchestrationV2Run> =
        all.runs.iter().map(|run| (&run.id, run)).collect();
    let mut continued = BTreeSet::new();
    let mut ancestor = anchor.restart_continuation_of_run_id.as_ref();
    while let Some(id) = ancestor.filter(|id| !continued.contains(*id)) {
        continued.insert(id);
        ancestor = by_id
            .get(id)
            .and_then(|run| run.restart_continuation_of_run_id.as_ref());
    }
    let mut dropped: BTreeSet<RunId> = all
        .runs
        .iter()
        .filter(|run| run.ordinal < anchor.ordinal && !continued.contains(&run.id))
        .map(|run| run.id.clone())
        .collect();
    let mut later: Vec<&OrchestrationV2Run> = all
        .runs
        .iter()
        .filter(|run| run.ordinal > anchor.ordinal)
        .collect();
    later.sort_by_key(|run| run.ordinal);
    for run in later {
        if let Some(source_id) = &run.restart_continuation_of_run_id {
            let carries = by_id
                .get(source_id)
                .is_some_and(|source| carries_awaited_work(source, |id| !dropped.contains(id)));
            if dropped.contains(source_id) && !carries {
                dropped.insert(run.id.clone());
            }
            continue;
        }
        let own: Vec<&OrchestrationV2ConversationMessage> = all
            .messages
            .iter()
            .filter(|message| message.run_id.as_ref() == Some(&run.id))
            .collect();
        let wakes: Vec<&RunId> = own
            .iter()
            .filter_map(|message| match &message.delegated_completion {
                Some(completion) => Some(&completion.parent_run_id),
                None => message.notification.as_ref()?.source_run_id.as_ref(),
            })
            .collect();
        if wakes.iter().any(|run_id| !dropped.contains(*run_id)) {
            continue;
        }
        if !wakes.is_empty() || own.iter().any(|message| message.notification.is_none()) {
            dropped.insert(run.id.clone());
        }
    }
    dropped
}

fn first_follow(conn: &Connection, input: &Wait) -> Read<Option<Follow>> {
    live(conn, &input.thread_id)?;
    let view = View::new(conn);
    let selected =
        match &input.run_id {
            Some(run_id) => Some(view.run(&input.thread_id, run_id)?.ok_or_else(|| {
                ThreadError::RunNotFound {
                    thread_id: input.thread_id.clone(),
                    run_id: run_id.clone(),
                }
            })?),
            None => latest_unheld_run(&recent_runs(&view, &input.thread_id)?).cloned(),
        };
    Ok(selected.map(|selected| Follow {
        target: selected.id.clone(),
        anchor: selected.clone(),
        selected,
    }))
}

fn evaluate(conn: &Connection, input: &Wait, follow: Follow) -> Read<(Follow, State)> {
    live(conn, &input.thread_id)?;
    Reader {
        view: View::new(conn),
        input,
        follow,
        continuation: None,
    }
    .evaluate()
}

/// Whether a commit can have changed what the wait sees.
fn concerns(publication: &Publication, input: &Wait, follow: &Follow, held: bool) -> bool {
    let run_counts = |run: &OrchestrationV2Run| {
        input.until_delegated_work_settled
            || run.id == follow.target
            || run.restart_continuation_of_run_id.is_some()
            || if input.run_id.is_some() {
                run.user_message_id == follow.selected.user_message_id
            } else {
                run.ordinal < follow.selected.ordinal
            }
    };
    publication
        .events
        .iter()
        .map(|stored| &stored.event)
        .filter(|event| *event.event_thread_id() == input.thread_id)
        .any(|event| match event {
            DomainEvent::RunCreated(event) => run_counts(&event.payload),
            DomainEvent::RunUpdated(event) => run_counts(&event.payload),
            DomainEvent::ThreadArchived(event) => event.r#type == ThreadEvent::ThreadDeleted,
            DomainEvent::RuntimeRequestUpdated(_) => input.question_cursor.is_some(),
            DomainEvent::RunOutputSubmitted(_) => input.until_output,
            DomainEvent::SubagentUpdated(_) | DomainEvent::ProviderThreadUpdated(_) => {
                input.until_delegated_work_settled
            }
            DomainEvent::TurnItemUpdated(event) => {
                held && matches!(&event.payload, OrchestrationV2TurnItem::UserMessage(item)
                    if item.message_id == follow.selected.user_message_id)
            }
            _ => false,
        })
}

/// Returns when a commit `concerns` matches, or when commits were missed.
pub(super) async fn next_change(
    published: &mut broadcast::Receiver<Arc<Publication>>,
    concerns: impl Fn(&Publication) -> bool,
) -> Result<(), Error> {
    loop {
        match published.recv().await {
            Ok(publication) if concerns(&publication) => return Ok(()),
            Ok(_) => {}
            Err(RecvError::Lagged(_)) => return Ok(()),
            Err(RecvError::Closed) => return Err(Error::DomainEventStream),
        }
    }
}

impl Threads {
    /// Waits without polling. Dropping the future ends the wait and changes nothing.
    pub async fn wait(&self, input: Wait) -> Result<Waited, ThreadError> {
        let store = &self.env.store;
        let deadline = Instant::now() + input.timeout;
        // Taken before the first read, so nothing between it and the wait is missed.
        let mut published = store.subscribe();
        let input = Arc::new(input);
        let read = Arc::clone(&input);
        let Some(mut follow) = store
            .read(move |conn| Ok(first_follow(conn, &read)))
            .await??
        else {
            return Ok(Waited {
                run: None,
                timed_out: false,
                pending_questions: None,
                result_run: None,
            });
        };
        // Delivery of a steer settles without an event; it is waited for once per turn it went to.
        let mut steer_waited: Option<RunId> = None;
        let mut last = false;
        loop {
            let read = Arc::clone(&input);
            let from = follow;
            let (now, state) = store
                .read(move |conn| Ok(evaluate(conn, &read, from)))
                .await??;
            follow = now;
            if state.settled || last {
                return Ok(Waited {
                    timed_out: !state.settled,
                    run: Some(state.run),
                    pending_questions: state.questions,
                    result_run: state.result_run,
                });
            }
            let continuation = state.continuation.as_ref().map(|run_id| {
                let effect_id = format!("effect:restart-continuation:{run_id}");
                async move { store.effect_settled(&effect_id).await }
            });
            let steer = (state.held && steer_waited.as_ref() != Some(&follow.anchor.id))
                .then(|| self.steer_settled(&follow));
            tokio::select! {
                changed = next_change(&mut published, |publication| {
                    concerns(publication, &input, &follow, state.held)
                }) => changed?,
                settled = maybe(continuation) => settled?,
                settled = maybe(steer) => {
                    settled?;
                    steer_waited = Some(follow.anchor.id.clone());
                }
                // The run may have ended while the time ran out: one more read decides.
                () = tokio::time::sleep_until(deadline) => last = true,
            }
        }
    }

    /// Resolves once the followed message's steer was delivered or given up, and the checkpoint
    /// that keeps an unread one from being queued again is done.
    async fn steer_settled(&self, follow: &Follow) -> Result<(), Error> {
        let store = &self.env.store;
        let (thread_id, message_id) = (
            follow.selected.thread_id.clone(),
            follow.selected.user_message_id.clone(),
        );
        let effects = store
            .read(move |conn| reads::unsettled_steer_ids(conn, &thread_id, Some(&message_id)))
            .await?;
        for effect in effects {
            store.effect_settled(&effect).await?;
        }
        store
            .effect_settled(&format!("effect:checkpoint.capture:{}", follow.anchor.id))
            .await
    }
}

/// Never resolves for `None`.
async fn maybe<T>(future: Option<impl Future<Output = T>>) -> T {
    match future {
        Some(future) => future.await,
        None => std::future::pending().await,
    }
}
