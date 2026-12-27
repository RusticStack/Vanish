//! Going on by itself after a restart. A continuation starts a real agent turn, so every rule here
//! only ever says no: when in doubt the user sends the next message.

use serde_json::{Value, json};
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2AppThread, OrchestrationV2AppThreadForkedFrom as ForkedFrom,
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2IdleCompaction as IdleCompaction, OrchestrationV2NativeRefStrength as Strength,
    OrchestrationV2ProviderSession, OrchestrationV2ProviderSessionStatus as SessionStatus,
    OrchestrationV2ProviderThread, OrchestrationV2ProviderThreadStatus as ProviderThreadStatus,
    OrchestrationV2ProviderTurnStatus as TurnStatus, OrchestrationV2Run,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2TurnItem, ProjectId, RunId,
    ServerSettings, ThreadId,
};
use vanish_db::rusqlite::Connection;

use super::notes::{self, LossCause};
use super::reads::{self as recovery_reads, State};
use super::reconcile::is_app_owned_delegation;
use crate::Env;
use crate::decide::items::TurnItemExt as _;
use crate::decide::messages::is_maintenance;
use crate::decide::{View, restart_note, thread_state};
use crate::dispatch::CommandSink;
use crate::model::{Command, Error, EventExt as _};
use crate::sessions::bridge::is_active;
use crate::store::reads;

const CONTINUE_PROMPT: &str = "Continue where you left off. Your last turn was cut short, so a command or other action it started may have finished or may still be running. Before you repeat one that changes state, confirm it did not take effect and is not still running; if you cannot tell, say so instead of repeating it.";

/// Continuations in a row without a turn that completed.
const MAX_CHAIN: u64 = 3;
const LOOP_WINDOW_MS: i64 = 5 * 60 * 1000;

/// Whether threads of this project go on after a restart.
pub(super) fn is_enabled(settings: &ServerSettings, project_id: &ProjectId) -> bool {
    settings
        .project_settings_overrides
        .get(project_id)
        .and_then(|overrides| overrides.continue_threads_after_server_update)
        .unwrap_or(settings.continue_threads_after_server_update)
}

/// Whether the user, or the parent that delegated the task, had asked this run to stop.
pub(super) fn stop_requested(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
    run: &OrchestrationV2Run,
) -> Result<bool, Error> {
    if recovery_reads::stop_requested(conn, &run.id)? {
        return Ok(true);
    }
    let of_node = match &thread.forked_from {
        Some(ForkedFrom::Node(node)) => Some(&node.node_id),
        _ => None,
    };
    let (Some(parent_id), Some(task_id)) = (
        &thread.lineage.parent_thread_id,
        run.delegated_task_id.as_ref().or(of_node),
    ) else {
        return Ok(false);
    };
    if thread.lineage.relationship_to_parent != Some(Relationship::Subagent) {
        return Ok(false);
    }
    // A settled task no longer owns later work in its thread.
    let Some(parent_run) = reads::subagent(conn, task_id)?
        .filter(|task| {
            task.thread_id == *parent_id && task.result.is_none() && is_active(task.status)
        })
        .and_then(|task| task.run_id)
    else {
        return Ok(false);
    };
    recovery_reads::stop_requested(conn, &parent_run)
}

/// Whether the agent waited for work in this provider thread that has not ended. A delegated
/// task goes on in its own thread and reports back.
fn awaits_open_work(state: &State, provider_thread: &OrchestrationV2ProviderThread) -> bool {
    let item = state.items.iter().any(|item| {
        is_active(*item.item_status())
            && !is_app_owned_delegation(item)
            && notes::cancelled_turn_item_work(item, None)
                .is_some_and(|work| restart_note::is_awaited(&work))
            && notes::awaiting_provider_thread_id(item, &state.runs) == Some(&provider_thread.id)
    });
    item || (provider_thread.owner_node_id.is_none()
        && provider_thread
            .pending_background_tasks
            .iter()
            .any(|task| restart_note::is_awaited(&notes::cancelled_roster_task_work(task))))
}

pub(super) fn is_live_session(session: &OrchestrationV2ProviderSession) -> bool {
    !matches!(
        session.status,
        SessionStatus::Stopped | SessionStatus::Error
    )
}

/// The run to go on from: a turn the restart cut, or an ended one whose agent waited for
/// background work. `sessions` as they were before this recovery stopped any; a run that ended
/// needs a live one, so that records an old crash left cannot wake it.
pub(super) fn continuation_run<'s>(
    state: &'s State,
    sessions: &[OrchestrationV2ProviderSession],
    now: DateTimeUtc,
) -> Option<&'s OrchestrationV2Run> {
    let mut latest: Option<&OrchestrationV2Run> = None;
    for run in &state.runs {
        if run.status != RunStatus::Queued
            && !notes::never_started(run)
            && latest.is_none_or(|latest| thread_state::run_ran_after(run, latest))
        {
            latest = Some(run);
        }
    }
    let run = latest?;
    let prepared =
        run.status == RunStatus::Starting && run.restart_continuation_of_run_id.is_some();
    let settled = matches!(run.status, RunStatus::Completed | RunStatus::Waiting);
    if run.status != RunStatus::Running && !prepared && !settled {
        return None;
    }
    if is_blocked(state, run, now, settled) {
        return None;
    }
    let cut_turn = !prepared && !settled;
    if state.thread.provider_instance_id != run.provider_instance_id {
        return None;
    }
    let provider_thread = state
        .provider_threads
        .iter()
        .find(|thread| Some(&thread.id) == run.provider_thread_id.as_ref())?;
    let native = provider_thread.native_thread_ref.as_ref()?;
    if provider_thread.app_thread_id.as_ref() != Some(&state.thread.id)
        || provider_thread.owner_node_id.is_some()
        || provider_thread.provider_instance_id != run.provider_instance_id
        || native.native_id.is_none()
        || native.strength != Strength::Strong
        || native.driver != provider_thread.driver
        || (cut_turn && provider_thread.status != ProviderThreadStatus::Active)
        || matches!(
            provider_thread.status,
            ProviderThreadStatus::Closed | ProviderThreadStatus::Archived
        )
    {
        return None;
    }
    let session = sessions
        .iter()
        .find(|session| Some(&session.id) == provider_thread.provider_session_id.as_ref())?;
    if session.provider_instance_id != run.provider_instance_id
        || session.driver != provider_thread.driver
        || (!prepared && !is_live_session(session))
    {
        return None;
    }
    if settled {
        return awaits_open_work(state, provider_thread).then_some(run);
    }
    let turn_runs = state.provider_turns.iter().any(|turn| {
        turn.provider_thread_id == provider_thread.id
            && turn.run_attempt_id == run.active_attempt_id
            && turn.status == TurnStatus::Running
    });
    (!cut_turn || turn_runs).then_some(run)
}

/// Whether the thread is put away, or the run ended by itself or waits for the user.
pub(super) fn is_blocked(
    state: &State,
    run: &OrchestrationV2Run,
    now: DateTimeUtc,
    settled: bool,
) -> bool {
    restart_note::continuation_block_reason(
        &state.thread,
        &state.requests,
        &state.provider_turns,
        &state.items,
        run,
        now,
        settled,
    )
    .is_some()
}

enum Next {
    Skip(&'static str),
    Send(Box<Command>),
}

/// Runs a `provider-runtime.continue` effect: sends the prompt that continues `source_run_id`,
/// or logs why it does not. Safe to run twice: the message, the command and the run it creates
/// are named after the source run. `cause` is the effect's: `provider_exit`, or absent for a
/// restart. Without `process_loss_count` the chain of continuations is counted instead.
///
/// After `Ok` the caller lets the parent of a delegated task know, whether or not a continuation
/// was sent.
pub async fn continue_restarted_run(
    env: &Env,
    commands: &dyn CommandSink,
    thread_id: &ThreadId,
    source_run_id: &RunId,
    process_loss_count: Option<u64>,
    cause: Option<&str>,
) -> Result<(), Error> {
    let settings = env.settings.settings();
    let now = env.clock.now();
    let cause = match cause {
        Some("provider_exit") => LossCause::ProviderExit,
        _ => LossCause::ServerRestart,
    };
    let (thread, source) = (thread_id.clone(), source_run_id.clone());
    let next = env
        .store
        .read(move |conn| {
            next(
                conn,
                &settings,
                &thread,
                &source,
                process_loss_count,
                cause,
                now,
            )
        })
        .await?;
    let command = match next {
        Next::Skip("restart-limit") => {
            tracing::warn!(%thread_id, %source_run_id, reason = "restart-limit", "Restart continuation skipped");
            return Ok(());
        }
        Next::Skip(reason) => {
            tracing::info!(%thread_id, %source_run_id, reason, "Restart continuation skipped");
            return Ok(());
        }
        Next::Send(command) => *command,
    };
    match commands.dispatch(command).await {
        Ok(result) => {
            let created = result
                .stored_events
                .iter()
                .any(|stored| stored.event.event_type() == "run.created");
            tracing::info!(%thread_id, %source_run_id, created, replayed = result.replayed, "Restart continuation sent");
            Ok(())
        }
        // Trying again cannot help; the parent of a delegated task must still hear of it.
        Err(error) if error.to_string().contains("is disabled for project") => {
            tracing::info!(%thread_id, %source_run_id, reason = "instance-disabled", "Restart continuation skipped");
            Ok(())
        }
        Err(error) => Err(error),
    }
}

fn next(
    conn: &Connection,
    settings: &ServerSettings,
    thread_id: &ThreadId,
    source_run_id: &RunId,
    process_loss_count: Option<u64>,
    cause: LossCause,
    now: DateTimeUtc,
) -> Result<Next, Error> {
    let Some(thread) = reads::thread(conn, thread_id)? else {
        return Err(Error::ThreadNotFound {
            thread_id: thread_id.clone(),
        });
    };
    if !is_enabled(settings, &thread.project_id) {
        return Ok(Next::Skip("disabled"));
    }
    let message_id = format!("message:restart-continuation:{source_run_id}");
    let sent = conn
        .prepare_cached("SELECT 1 FROM messages WHERE id = ?1 AND thread_id = ?2")?
        .exists([message_id.as_str(), thread_id.as_str()])?;
    if sent {
        return Ok(Next::Skip("already-dispatched"));
    }
    let runs = reads::runs(conn, thread_id)?;
    let Some(source) = runs.iter().find(|run| run.id == *source_run_id) else {
        return Ok(Next::Skip("source-not-found"));
    };
    let turns = reads::provider_turns(conn, thread_id)?;
    if !restart_note::is_continuation_source(source, &turns)
        && !restart_note::continuation_failed_before_prompt(source, &turns)
    {
        return Ok(Next::Skip("source-ineligible"));
    }
    let requests = reads::runtime_requests(conn, thread_id)?;
    let secrets: Vec<OrchestrationV2TurnItem> =
        View::new(conn).run_items_of_type(thread_id, source_run_id, "secret_request")?;
    if let Some(reason) = restart_note::continuation_block_reason(
        &thread,
        &requests,
        &turns,
        &secrets,
        source,
        now,
        restart_note::is_note_source(source, &turns),
    ) {
        return Ok(Next::Skip(reason));
    }
    if runs.iter().any(|run| {
        run.id != source.id
            && run.status != RunStatus::Queued
            && !notes::cancelled_before_start(run)
            && thread_state::run_ran_after(run, source)
    }) {
        return Ok(Next::Skip("newer-run"));
    }
    if thread.provider_instance_id != source.provider_instance_id {
        return Ok(Next::Skip("provider-changed"));
    }
    // A turn that keeps crashing the server would otherwise start it forever.
    let over = match process_loss_count {
        Some(count) => count > MAX_CHAIN,
        None => chain_length(source, &runs) >= MAX_CHAIN,
    };
    if over {
        return Ok(Next::Skip("restart-limit"));
    }
    if stop_requested(conn, &thread, source)? {
        return Ok(Next::Skip("stop-requested"));
    }
    if let Some(message) = reads::message(conn, &source.user_message_id)?
        && is_maintenance(&message)
    {
        // One that was over, or that nothing waits for, is not worth another turn. The user signs
        // out by themselves.
        let again = thread_state::is_compaction_command(&message.text, false)
            && !restart_note::is_note_source(source, &turns)
            && (message.idle_compaction != Some(IdleCompaction::BeforeCacheExpires)
                || runs.iter().any(|run| {
                    run.queue_held == Some(true) && run.queue_held_for_run_id.is_some()
                }));
        if !again {
            return Ok(Next::Skip("maintenance-command"));
        }
        return send(json!({
            "type": "message.dispatch",
            "commandId": format!("command:restart-continuation:{source_run_id}"),
            "threadId": thread_id,
            "messageId": message_id,
            "text": message.text,
            "attachments": [],
            "modelSelection": source.model_selection,
            "idleCompaction": message.idle_compaction,
            "dispatchMode": { "type": "start_immediately" },
            "createdBy": message.created_by,
            "creationSource": "server",
            "restartContinuationOfRunId": source_run_id,
        }));
    }
    let attempts = reads::run_attempts(conn, thread_id)?;
    let (work, settled) = notes::restart_continuation_note(source, &runs, &turns, &attempts);
    let text = if work.is_empty() {
        CONTINUE_PROMPT.to_owned()
    } else {
        let note = notes::restart_cancelled_background_work_note(&work, cause);
        if settled {
            note
        } else {
            format!("{note}\n\n{CONTINUE_PROMPT}")
        }
    };
    let summary = match cause {
        LossCause::ProviderExit => "The agent runtime exited and stopped background work",
        LossCause::ServerRestart if settled => "Vanish restarted and stopped background work",
        LossCause::ServerRestart => "Vanish restarted and resumed this turn",
    };
    send(json!({
        "type": "message.dispatch",
        "commandId": format!("command:restart-continuation:{source_run_id}"),
        "threadId": thread_id,
        "messageId": message_id,
        "text": text,
        "notification": {
            "source": { "kind": "system" },
            "outcome": "updated",
            "summary": summary,
            "detail": text,
        },
        "attachments": [],
        "modelSelection": source.model_selection,
        "dispatchMode": { "type": "start_immediately" },
        "createdBy": "agent",
        "creationSource": "server",
        "restartContinuationOfRunId": source_run_id,
    }))
}

fn send(command: Value) -> Result<Next, Error> {
    let command = serde_json::from_value(command).map_err(|error| Error::StoredRecord {
        table: "command",
        cause: error.to_string(),
    })?;
    Ok(Next::Send(Box::new(command)))
}

/// How many continuations led to `source` within five minutes of its end.
fn chain_length(source: &OrchestrationV2Run, runs: &[OrchestrationV2Run]) -> u64 {
    let window_start = source
        .completed_at
        .unwrap_or(source.requested_at)
        .epoch_millis()
        - LOOP_WINDOW_MS;
    let mut length = 0;
    let mut current = Some(source);
    while let Some(run) = current
        && let Some(previous) = &run.restart_continuation_of_run_id
        && length < MAX_CHAIN
        && run.requested_at.epoch_millis() >= window_start
    {
        length += 1;
        current = runs.iter().find(|run| run.id == *previous);
    }
    length
}
