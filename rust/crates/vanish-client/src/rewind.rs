//! Going back to a checkpoint. The server takes the command at once and goes back afterwards, so
//! how it went stands only in the chat.

use std::rc::Rc;
use std::time::Duration;

use vanish_contracts::OrchestrationV2RunStatus as RunStatus;

use crate::chat::ChatData;
use crate::commands::{self, ThreadCommand, new_command_id};
use crate::core::Core;
use crate::errors::CommandError;
use crate::{ChatKey, Id};

const LIMIT: Duration = Duration::from_secs(120);
const LOOK_EVERY: Duration = Duration::from_millis(100);

/// The last run that is over: going back takes it and every other one after the checkpoint in
/// one step.
fn last_over(data: &ChatData, after: u64) -> Option<Id> {
    let over = data.runs.iter().filter(|(_, run)| {
        run.ordinal > after
            && matches!(
                run.status,
                RunStatus::Completed
                    | RunStatus::Interrupted
                    | RunStatus::Failed
                    | RunStatus::Cancelled
            )
    });
    over.max_by_key(|(_, run)| run.ordinal)
        .map(|(id, _)| id.clone())
}

/// How it went; none while it goes on.
fn outcome(
    data: &ChatData,
    command: &str,
    last: &str,
) -> Option<Result<Vec<String>, CommandError>> {
    if let Some(Some(failure)) = &data.thread.rollback_failure
        && failure.request_id.as_str() == command
    {
        return Some(Err(CommandError::Refused {
            tag: None,
            message: failure.message.clone(),
        }));
    }
    if data.runs.get(last)?.status != RunStatus::RolledBack {
        return None;
    }
    let left = data.thread.rollback_unrestored.as_ref();
    let left = left.and_then(Option::as_ref);
    let left = left.filter(|left| left.request_id.as_str() == command);
    Some(Ok(
        left.map_or_else(Vec::new, |left| left.repositories.clone())
    ))
}

/// Looks into a chat: none while it is not known, else what came of it.
type Look<'a> = &'a dyn Fn(&ChatData) -> Option<Result<Vec<String>, CommandError>>;

/// Goes back to `checkpoint`, before the turns after `turn`. Gives the repositories whose files
/// the server could not bring back.
pub(crate) async fn rewind(
    core: Rc<Core>,
    chat: ChatKey,
    turn: u64,
    command: ThreadCommand,
) -> Result<Vec<String>, CommandError> {
    let read = |look: Look<'_>| {
        core.with(|state| {
            let server = state.servers.get(&chat.server)?;
            look(server.chats.get(&chat.thread)?.data.as_deref()?)
        })
    };
    let last = core.with(|state| {
        let server = state.servers.get(&chat.server)?;
        last_over(server.chats.get(&chat.thread)?.data.as_deref()?, turn)
    });
    let last = last.ok_or_else(|| CommandError::Refused {
        tag: None,
        message: "The thread has changed. Select a message to rewind again.".to_owned(),
    })?;
    let id = new_command_id()?;
    commands::thread_command_as(core.clone(), chat.clone(), command, &id).await?;
    let went = async {
        loop {
            if let Some(outcome) = read(&|data| outcome(data, &id, &last)) {
                return outcome;
            }
            tokio::time::sleep(LOOK_EVERY).await;
        }
    };
    tokio::time::timeout(LIMIT, went).await.unwrap_or_else(|_| {
        Err(CommandError::Refused {
            tag: None,
            message: "Timed out waiting for the thread to rewind.".to_owned(),
        })
    })
}
