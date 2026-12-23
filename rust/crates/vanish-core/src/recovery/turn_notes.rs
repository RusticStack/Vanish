//! What a turn that starts now has to be told about work that a restart, a server failure or a
//! Stop ended (the context part of `ProviderTurnStartService.ts`).

use std::collections::BTreeSet;

use vanish_contracts::{
    MessageId, OrchestrationV2AppThread, OrchestrationV2ProviderTurn, OrchestrationV2Run,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2Subagent, RunId, ThreadId,
};
use vanish_db::rusqlite::Connection;

use super::notes::{self, History, LossCause};
use crate::decide::View;
use crate::model::Error;
use crate::store::reads;

/// What [`turn_context_notes`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TurnNotes {
    /// The notes, separated by blank lines. Empty when there is nothing to tell.
    pub text: String,
    /// The run continues after a restart and its own prompt already names the lost work.
    pub restart_note_continuation: bool,
}

/// The notes for the turn that `run` starts. A failed read must fail the start: a turn that ran
/// without its note would count as having told it.
pub(crate) fn turn_context_notes(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
    run: &OrchestrationV2Run,
) -> Result<TurnNotes, Error> {
    let compaction = reads::message(conn, &run.user_message_id)?
        .is_some_and(|message| message.role.as_str() == "user" && opens_command(&message.text));
    let mut parts = Vec::new();
    if !compaction && server_interrupted_previous(conn, run)? {
        parts.push(notes::SERVER_FAILURE_INTERRUPT_NOTE.to_owned());
    }
    let links = thread.pull_requests.as_deref().unwrap_or_default();
    let watch_stopped = links.iter().any(|link| {
        link.ended_watch
            .as_ref()
            .is_some_and(|watch| watch.stopped_at.is_some())
    });
    // Whole lists of a thread are read only when some run or watch has something to tell.
    if run.restart_continuation_of_run_id.is_none()
        && !watch_stopped
        && !has_ended_work(conn, run)?
    {
        return Ok(TurnNotes {
            text: parts.join("\n\n"),
            restart_note_continuation: false,
        });
    }
    let runs = reads::runs(conn, &thread.id)?;
    let provider_turns = reads::provider_turns(conn, &thread.id)?;
    let attempts = reads::run_attempts(conn, &thread.id)?;
    let compaction_message_ids = command_message_ids(conn, &thread.id)?;
    let history = History {
        runs: &runs,
        provider_turns: &provider_turns,
        attempts: &attempts,
        compaction_message_ids: &compaction_message_ids,
    };
    let provider_thread_id = run.provider_thread_id.as_ref();
    let lost = notes::pending_restart_cancelled_background_work(&history, run);
    if !lost.is_empty() {
        parts.push(notes::restart_cancelled_background_work_note(
            &lost,
            LossCause::ServerRestart,
        ));
    }
    if !compaction {
        let stopped = notes::stopped_run_ids_on_provider_thread(&runs, provider_thread_id);
        let tasks = interrupted_tasks(conn, &thread.id, &stopped)?;
        let tasks = notes::pending_stopped_delegated_tasks(&history, provider_thread_id, &tasks);
        if !tasks.is_empty() {
            parts.push(notes::stopped_delegated_tasks_note(&tasks));
        }
        let watches = notes::pending_stopped_pull_request_watches(&history, provider_thread_id, links);
        if !watches.is_empty() {
            parts.push(notes::stopped_pull_request_watches_note(&watches));
        }
    }
    Ok(TurnNotes {
        text: parts.join("\n\n"),
        restart_note_continuation: notes::is_restart_note_continuation(
            run,
            &runs,
            &provider_turns,
            &attempts,
        ),
    })
}

fn is_space(character: char) -> bool {
    character.is_whitespace() || character == '\u{feff}'
}

/// Whether a prompt opens with a slash command (`isSlashCommandMessage`). A first word with a
/// second slash is a path.
fn opens_command(text: &str) -> bool {
    let Some(rest) = text.trim_start_matches(is_space).strip_prefix('/') else {
        return false;
    };
    let word = rest
        .find(|c: char| is_space(c) || c == '/')
        .unwrap_or(rest.len());
    word > 0 && !rest[word..].starts_with('/')
}

/// The user messages that are slash commands: their turns carry no notes.
fn command_message_ids(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<BTreeSet<MessageId>, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT id, json_extract(body, '$.text') FROM messages
         WHERE thread_id = ?1 AND json_extract(body, '$.role') = 'user'
           AND instr(json_extract(body, '$.text'), '/') > 0",
    )?;
    let mut rows = statement.query([thread_id.as_str()])?;
    let mut ids = BTreeSet::new();
    while let Some(row) = rows.next()? {
        if opens_command(&row.get::<_, String>(1)?) {
            ids.insert(MessageId::new(row.get::<_, String>(0)?).map_err(|error| {
                Error::StoredRecord {
                    table: "message",
                    cause: error.to_string(),
                }
            })?);
        }
    }
    Ok(ids)
}

/// Whether a run of this provider thread lost work to a restart, or was stopped with delegated
/// tasks.
fn has_ended_work(conn: &Connection, run: &OrchestrationV2Run) -> Result<bool, Error> {
    let Some(provider_thread_id) = &run.provider_thread_id else {
        return Ok(false);
    };
    let mut statement = conn.prepare_cached(
        "SELECT 1 FROM runs WHERE thread_id = ?1
           AND json_extract(body, '$.providerThreadId') = ?2
           AND (json_array_length(body, '$.restartCancelledBackgroundWork') > 0
             OR json_extract(body, '$.delegatedCompletion.disposition') = 'stopped'
             OR json_type(body, '$.delegatedCompletion.reopenedAfterStop') IS NOT NULL)
         LIMIT 1",
    )?;
    Ok(statement.exists([run.thread_id.as_str(), provider_thread_id.as_str()])?)
}

/// Whether the run before this one failed and the app interrupted its turn. Reads that one run.
fn server_interrupted_previous(conn: &Connection, run: &OrchestrationV2Run) -> Result<bool, Error> {
    let view = View::new(conn);
    let mut previous = None;
    view.each_run_from_latest(&run.thread_id, |other| {
        let ran = other.id != run.id
            && other.provider_thread_id == run.provider_thread_id
            && !notes::never_started(other);
        Ok(if ran {
            previous = Some(other.clone());
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        })
    })?;
    let Some(previous) = previous.filter(|previous| previous.status == RunStatus::Failed) else {
        return Ok(false);
    };
    let turns: Vec<OrchestrationV2ProviderTurn> =
        view.run_records(&run.thread_id, "provider_turn", &previous.id)?;
    Ok(notes::previous_turn_interrupted_on_failure(
        run,
        &[previous],
        &turns,
    ))
}

/// The delegated tasks of these runs that were interrupted.
fn interrupted_tasks(
    conn: &Connection,
    thread_id: &ThreadId,
    run_ids: &[&RunId],
) -> Result<Vec<OrchestrationV2Subagent>, Error> {
    let view = View::new(conn);
    let mut tasks = Vec::new();
    for run_id in run_ids {
        tasks.extend(view.run_subagents(thread_id, run_id)?);
    }
    tasks.retain(|task| task.status.as_str() == "interrupted");
    tasks.sort_by(|a, b| (a.started_at, a.id.as_str()).cmp(&(b.started_at, b.id.as_str())));
    Ok(tasks)
}

#[cfg(test)]
mod tests {
    use super::opens_command;

    #[test]
    fn a_path_is_not_a_command() {
        assert!(opens_command("/compact"));
        assert!(opens_command("  /review the change"));
        assert!(!opens_command("/home/me is full"));
        assert!(!opens_command("see /compact"));
        assert!(!opens_command("/ alone"));
        assert!(!opens_command("/"));
    }
}
