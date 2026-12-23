//! The other threads an archive, unarchive or delete reaches. The dispatcher locks them, so they
//! are known before the decision.

use std::collections::HashSet;

use vanish_contracts::{OrchestrationV2Command, OrchestrationV2ContextTransferType, ThreadId};

use crate::decide::View;
use crate::model::{Command, Error};
use crate::store::reads;

/// In the order the command goes through them: a parent before what it holds.
pub(crate) fn cascade(view: &View<'_>, command: &Command) -> Result<Vec<ThreadId>, Error> {
    let Command::Client(client) = command else {
        return Ok(Vec::new());
    };
    match client.as_ref() {
        OrchestrationV2Command::ThreadArchive(_) | OrchestrationV2Command::ThreadUnarchive(_) => {
            side_chats(view, command.thread_id())
        }
        OrchestrationV2Command::ThreadDelete(_) => nested(view, command.thread_id()),
        _ => Ok(Vec::new()),
    }
}

/// Side chats live inside their parent.
fn side_chats(view: &View<'_>, thread_id: &ThreadId) -> Result<Vec<ThreadId>, Error> {
    let mut found = Vec::new();
    for transfer in reads::context_transfers(view.conn(), thread_id)? {
        if transfer.r#type == OrchestrationV2ContextTransferType::Fork
            && transfer.source_thread_id == *thread_id
            && let Some(chat) = view.thread(&transfer.target_thread_id)?
            && chat.lineage.side_chat == Some(true)
            && chat.deleted_at.is_none()
        {
            found.push(chat.id.clone());
        }
    }
    Ok(found)
}

/// The side chats and the subagents that work for the thread, theirs too. A fork the user made
/// is a thread of its own and stays.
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
    let mut next = 0;
    while let Some(parent) = queue.get(next) {
        next += 1;
        let children = statement
            .query_map([parent.as_str()], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for child in children.into_iter().filter_map(|id| ThreadId::new(id).ok()) {
            if visited.insert(child.clone()) {
                queue.push(child);
            }
        }
    }
    Ok(queue.split_off(1))
}
