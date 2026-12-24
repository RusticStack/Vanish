//! The subagents whose results an answer reports on.

use indexmap::IndexMap;
use vanish_contracts::{
    EnvironmentId, OrchestrationV2NotificationSource as Source, OrchestrationV2TurnItem as Item,
    ThreadId,
};

use super::ChatData;
use crate::shell::Threads;

/// More are not named in a reply.
const MOST: usize = 20;

#[derive(Debug, Clone, PartialEq)]
pub struct Reported {
    pub thread: ThreadId,
    /// Where its chat lives, when that is another server.
    pub environment: Option<EnvironmentId>,
    pub title: String,
}

impl Reported {
    fn key(&self) -> (Option<&str>, &str) {
        (
            self.environment.as_ref().map(EnvironmentId::as_str),
            self.thread.as_str(),
        )
    }
}

/// Those that what stands right before the turn of an item tells of: notices and messages of
/// subagents. `chats` knows the titles of those that have none here.
#[must_use]
pub fn reported(data: &ChatData, chats: &Threads, item: &str) -> Vec<Reported> {
    let rows: Vec<&Item> = data
        .timeline()
        .take_while(|(row, _)| *row.item_id != *item)
        .map(|(_, item)| item)
        .collect();
    let is_input = |item: &&&Item| matches!(item, Item::UserMessage(_) | Item::Notification(_));
    let inputs = rows
        .iter()
        .rev()
        .skip_while(|item| !is_input(item))
        .take_while(is_input);

    // What each task made, the newest word on it last.
    let mut tasks: IndexMap<&str, Reported> = IndexMap::new();
    let made = data.timeline().filter_map(|(_, item)| {
        let Item::Subagent(item) = item else {
            return None;
        };
        let child = item.child_thread_id.as_ref();
        Some((&item.subagent_id, child, &item.remote_child, None))
    });
    let known = data.subagents.values().map(|agent| {
        let child = agent.child_thread_id.as_ref();
        (&agent.id, child, &agent.remote_child, agent.title.as_ref())
    });
    for (task, child, remote, title) in made.chain(known) {
        let words = |title: Option<&String>| title.map(|title| title.trim().to_owned());
        let reported = match (child, remote) {
            (Some(thread), _) => Reported {
                thread: thread.clone(),
                environment: None,
                title: words(title).unwrap_or_default(),
            },
            (None, Some(remote)) => Reported {
                thread: remote.thread_id.clone(),
                environment: Some(remote.environment_id.clone()),
                title: words(title.or(remote.title.as_ref())).unwrap_or_default(),
            },
            (None, None) => continue,
        };
        tasks.insert(task.as_str(), reported);
    }
    let own = |thread: &ThreadId| {
        let mut own = tasks.values().filter(|task| task.environment.is_none());
        own.rfind(|task| task.thread == *thread).cloned()
    };

    let mut found: Vec<Reported> = Vec::new();
    let mut add = |task: Option<Reported>| {
        if let Some(task) = task
            && !found.iter().any(|known| known.key() == task.key())
        {
            found.push(task);
        }
    };
    for item in inputs {
        match item {
            Item::Notification(notice) => {
                let (child, ids) = match &notice.source {
                    Source::DelegatedTask(source) => {
                        (source.child_thread_id.as_ref(), &*source.task_ids)
                    }
                    Source::Subagent(source) => (source.child_thread_id.as_ref(), &[][..]),
                    _ => (None, &[][..]),
                };
                // A notice names its chat itself, so it counts though the task is not loaded.
                add(child.map(|thread| {
                    own(thread).unwrap_or_else(|| Reported {
                        thread: thread.clone(),
                        environment: None,
                        title: String::new(),
                    })
                }));
                for id in ids {
                    add(tasks.get(id.as_str()).cloned());
                }
            }
            Item::UserMessage(prompt) => {
                let message = data.messages.get(prompt.message_id.as_str());
                let done = message.and_then(|message| message.delegated_completion.as_ref());
                for id in done.map_or(&[][..], |done| &done.task_ids) {
                    add(tasks.get(id.as_str()).cloned());
                }
                // The first message of a subagent comes from the chat above, which is none.
                add(prompt.sender_thread_id.as_ref().and_then(own));
            }
            _ => {}
        }
    }
    found.truncate(MOST);
    for task in &mut found {
        if task.title.is_empty() {
            let chat = chats.get(task.thread.as_str());
            let title = chat.map(|chat| chat.title.trim()).unwrap_or_default();
            title.clone_into(&mut task.title);
        }
        if task.title.is_empty() {
            task.title = "Agent".to_owned();
        }
    }
    found
}
