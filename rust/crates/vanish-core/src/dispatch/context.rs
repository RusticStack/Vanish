//! What only the dispatcher knows about a command: the threads it cascades to, a stop the last
//! restart left behind, the caller's mode limit and what it holds in memory.

use std::collections::HashSet;

use vanish_contracts::{OrchestrationV2Command as Client, RunId, ThreadId};

use super::restore;
use crate::decide::View;
use crate::model::{Command, DecideContext, DispatchOptions, Error};

/// What is true only while this process runs.
#[derive(Debug, Clone, Default)]
pub(super) struct Transient {
    pub pending_restart_stop: Option<RunId>,
    pub deferred_start: Option<RunId>,
    pub worktree_setup_held: bool,
    pub workspace_retry_stopped: bool,
}

/// The context of a command as the stored state gives it.
///
/// # Errors
///
/// A stored row that cannot be read.
pub fn decide_context(
    view: &View<'_>,
    command: &Command,
    options: &DispatchOptions,
) -> Result<DecideContext, Error> {
    build(view, command, options, Transient::default())
}

pub(super) fn build(
    view: &View<'_>,
    command: &Command,
    options: &DispatchOptions,
    transient: Transient,
) -> Result<DecideContext, Error> {
    Ok(DecideContext {
        cascade: cascade_ids(view, command)?,
        pending_restart_stop: transient.pending_restart_stop,
        mode_limit: options.mode_limit,
        command_id: Some(command.command_id().clone()),
        worktree_setup_held: transient.worktree_setup_held,
        deferred_start: transient.deferred_start,
        needs_own_turn: false,
        restore_shares_workspace: restore::shares_workspace(view, command)?,
        restores_task_repositories: false,
        workspace_retry_stopped: transient.workspace_retry_stopped,
        cancelled_task: options.cancelled_task.clone(),
    })
}

/// The live threads a delete, archive or unarchive takes along, parents before children.
pub(super) fn cascade_ids(view: &View<'_>, command: &Command) -> Result<Vec<ThreadId>, Error> {
    let Command::Client(command) = command else {
        return Ok(Vec::new());
    };
    match command.as_ref() {
        Client::ThreadDelete(command) => nested(view, &command.thread_id),
        Client::ThreadArchive(command) => side_chats(view, &command.thread_id),
        Client::ThreadUnarchive(command) => side_chats(view, &command.thread_id),
        _ => Ok(Vec::new()),
    }
}

/// Side chats live inside their parent, so deleting or archiving the parent takes them too.
fn side_chats(view: &View<'_>, thread_id: &ThreadId) -> Result<Vec<ThreadId>, Error> {
    let mut found = Vec::new();
    for transfer in view.context_transfers(thread_id)?.iter() {
        if transfer.r#type.as_str() != "fork" || transfer.source_thread_id != *thread_id {
            continue;
        }
        let live = view.thread(&transfer.target_thread_id)?.is_some_and(|child| {
            child.lineage.side_chat == Some(true) && child.deleted_at.is_none()
        });
        if live {
            found.push(transfer.target_thread_id.clone());
        }
    }
    Ok(found)
}

/// Side chats and the subagents working for the thread, nested ones too. Found by lineage, not
/// by the parent's task records, which a provider can report after the child.
fn nested(view: &View<'_>, thread_id: &ThreadId) -> Result<Vec<ThreadId>, Error> {
    let mut queue = vec![thread_id.clone()];
    queue.extend(side_chats(view, thread_id)?);
    let mut visited: HashSet<ThreadId> = queue.iter().cloned().collect();
    let mut statement = view.conn().prepare_cached(
        "SELECT id FROM threads WHERE parent_id = ?1 AND deleted_at IS NULL
           AND (json_extract(body, '$.lineage.relationshipToParent') = 'subagent'
             OR json_extract(body, '$.lineage.sideChat') = 1)
         ORDER BY id",
    )?;
    let mut index = 0;
    while let Some(parent) = queue.get(index).cloned() {
        index += 1;
        let children = statement
            .query_map([parent.as_str()], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for child in children {
            let child = ThreadId::new(child.as_str()).map_err(|error| Error::StoredRecord {
                table: "threads",
                cause: error.to_string(),
            })?;
            if visited.insert(child.clone()) {
                queue.push(child);
            }
        }
    }
    queue.remove(0);
    Ok(queue)
}
