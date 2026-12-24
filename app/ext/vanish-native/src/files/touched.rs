//! When an agent may have changed files of a folder.

use std::cell::Cell;

use vanish_client::files::wire::may_have_written;
use vanish_client::{Changes, Client, Phase, ServerKey};

use crate::live::{self, Listening};

/// Where a chat of a server works, and whether that server runs on this computer.
pub fn folder_of(client: &Client, server: &ServerKey, thread: &str) -> Option<String> {
    let server = client.server(server)?;
    let shell = server.chats.threads.get(thread)?;
    let project = server.chats.projects.get(shell.project_id.as_str());
    let root = project.map(|project| project.workspace_root.as_str());
    let own = shell
        .worktree_path
        .as_deref()
        .filter(|path| !path.is_empty());
    own.or(root).map(str::to_owned)
}

fn wrote_in(client: &Client, changes: &Changes, server: &ServerKey, folder: &str) -> bool {
    let chats = changes
        .chats
        .iter()
        .filter(|(key, _)| key.server == *server);
    chats
        .filter(|(_, changes)| !changes.items.is_empty())
        .any(|(key, changes)| {
            folder_of(client, server, &key.thread).as_deref() == Some(folder)
                && client
                    .chat(key)
                    .and_then(|chat| chat.data.clone())
                    .is_some_and(|data| may_have_written(&data, &changes.items))
        })
}

/// Calls `hear` when a chat that works in the folder finished a step that can write files, and
/// when the server is reached again: what happened meanwhile is unknown.
pub fn listen(server: ServerKey, folder: String, hear: impl Fn(Touch) + 'static) -> Listening {
    let session = |client: &Client, server: &ServerKey| {
        let connection = client.connection(server)?;
        (connection.phase == Phase::Connected).then_some(connection.generation)
    };
    let heard = Cell::new(live::client().and_then(|client| session(&client, &server)));
    live::listen(move |client, changes| {
        let moved = changes
            .servers
            .get(&server)
            .is_some_and(|server| server.connection);
        let now = if moved {
            session(client, &server)
        } else {
            None
        };
        if now.is_some() && heard.replace(now) != now {
            hear(Touch::Connected);
        } else if wrote_in(client, changes, &server, &folder) {
            hear(Touch::Wrote);
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Touch {
    Wrote,
    Connected,
}
