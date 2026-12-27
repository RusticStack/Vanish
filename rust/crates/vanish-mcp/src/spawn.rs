//! Puts a chat an agent started in the thread group of the chat that started it, while thread
//! groups are on.

use serde_json::json;
use vanish_contracts::{OrchestrationV2ThreadShell as Shell, ThreadGroup, ThreadId};
use vanish_core::decide::thread_state::is_listed_lineage;
use vanish_core::model::Error;

use crate::Mcp;
use crate::caller::command;
use crate::ids::uuid;
use crate::text::prefix;

const MAX_NAME: usize = 80;

/// False for a chat that lists show below another chat.
pub(crate) fn can_share_group(shell: &Shell) -> bool {
    is_listed_lineage(&shell.lineage)
        && shell.delegated_from.is_none()
        && shell.workflow_run.is_none()
}

pub(crate) fn group_of(shell: &Shell) -> Option<&ThreadGroup> {
    shell.group.as_ref()?.as_ref()
}

/// The group of the chats that one chat starts.
fn new_group(parent: &Shell) -> ThreadGroup {
    let line = parent
        .title
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let name = prefix(&line, MAX_NAME).trim();
    ThreadGroup {
        id: ThreadGroup::led_by(&parent.id),
        name: if name.is_empty() {
            "Thread group"
        } else {
            name
        }
        .to_owned(),
        icon: None,
    }
}

fn same(left: Option<&ThreadGroup>, right: Option<&ThreadGroup>) -> bool {
    left.map(|group| &group.id) == right.map(|group| &group.id)
}

impl Mcp {
    async fn set_group(
        &self,
        id: String,
        thread: &ThreadId,
        group: Option<&ThreadGroup>,
        expected: Option<&ThreadGroup>,
    ) -> Result<(), Option<Error>> {
        let command = command(json!({
            "type": "thread.group.set",
            "commandId": id,
            "threadId": thread,
            "group": group,
            "expectedGroup": expected,
        }))
        .map_err(|_| None)?;
        self.threads
            .dispatch(command)
            .await
            .map(|_| ())
            .map_err(Some)
    }

    async fn shell(&self, id: &ThreadId) -> Option<Shell> {
        let id = id.clone();
        let read = self
            .threads
            .env()
            .store
            .read(move |conn| vanish_core::read::thread_shell(conn, &id));
        read.await.ok().flatten()
    }

    /// Never for a repeated call: by then the user may have moved the chat. A chat without a
    /// group gets a new one first and leaves it again when `child` could not join.
    pub(crate) async fn group_spawned(&self, parent: &ThreadId, child: &ThreadId) {
        if !self.threads.env().settings.settings().thread_groups_enabled {
            return;
        }
        // One at a time, so chats started side by side share one new group.
        let _one = self.grouping.lock().await;
        let Some(shell) = self.shell(parent).await.filter(can_share_group) else {
            return;
        };
        let held = group_of(&shell);
        let (group, made) = match held {
            Some(group) => (group.clone(), false),
            None => {
                let group = new_group(&shell);
                let id = format!("spawn-group:launch:{}", uuid());
                match self.set_group(id, parent, Some(&group), None).await {
                    Ok(()) => (group, true),
                    Err(_) => {
                        // The user was first: the new chat follows. A chat still without a group
                        // was refused for another reason.
                        let now = self.shell(parent).await;
                        match now.as_ref().and_then(group_of) {
                            Some(group) if !same(Some(group), held) => (group.clone(), false),
                            _ => return,
                        }
                    }
                }
            }
        };
        // The id is the chat's, so it joins once and never again after the user moves it.
        let id = format!("spawn-group:child:{child}");
        if self.set_group(id, child, Some(&group), None).await.is_err() && made {
            let id = format!("spawn-group:undo:{}", uuid());
            let undone = self.set_group(id, parent, None, Some(&group)).await;
            if let Err(error) = undone {
                tracing::debug!(?error, "a new thread group stays with its first chat");
            }
        }
    }
}
