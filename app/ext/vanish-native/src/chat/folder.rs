//! The folder a chat works in, when it is gone.

use nsh_core::prelude::*;
use vanish_client::chat::ChatData;
use vanish_client::contracts::{
    FilesystemEntryMetadataKind as Kind, FilesystemGetMetadataInput,
    ThreadWorkspaceDestination as To, ThreadWorkspaceDestinationDirectory as Directory,
    ThreadWorkspaceDestinationProjectDirectory as ProjectDirectory,
    ThreadWorkspaceDestinationScratch as Scratch, ThreadsMoveWorkspaceInput, lit, methods,
};
use vanish_client::sidebar::{can_change_folder, is_scratch};
use vanish_client::{ChatKey, ServerSnapshot};

use super::about;
use super::rows::shared;
use crate::live;

/// How the server says it; the folder follows.
const GONE: &str = "This thread's workspace folder no longer exists or is not a directory: ";
/// What older servers added.
const RESTORE: &str = ". Restore the folder at this path before retrying.";

/// A chat whose last turn did not find its folder.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatMissingFolder {
    pub path: SharedString,
    /// It is the folder of the project, not only of this chat.
    pub of_project: bool,
    /// Another folder can be given to it.
    pub can_move: bool,
    /// It can go on in an empty folder.
    pub can_leave: bool,
}

/// The folder that a message says is gone.
pub fn named(said: &str) -> Option<&str> {
    let path = said.strip_prefix(GONE)?;
    Some(path.strip_suffix(RESTORE).unwrap_or(path))
}

/// The folder of a chat, when the agent last failed because it is gone. A chat that got another
/// one since has none.
pub fn missing(data: &ChatData, server: &ServerSnapshot) -> Option<ChatMissingFolder> {
    let gone = named(about::said(data)?)?;
    let thread = server.chats.threads.get(data.thread.id.as_str())?;
    let project = server.chats.projects.get(thread.project_id.as_str());
    let own = thread.worktree_path.as_deref();
    let root = project.map(|project| project.workspace_root.as_str());
    (own.or(root) == Some(gone)).then(|| ChatMissingFolder {
        path: shared(gone),
        of_project: own.is_none() && !is_scratch(server, gone),
        can_move: can_change_folder(thread),
        can_leave: thread.lineage.side_chat != Some(true),
    })
}

/// Whether the folder is there after all.
pub async fn is_there(chat: ChatKey, path: String) -> Result<bool, String> {
    let input = FilesystemGetMetadataInput { paths: vec![path] };
    let found = live::command(|client| {
        client.call::<methods::FilesystemGetMetadata>(chat.server.clone(), &input)
    });
    let entry = found.await?.entries.into_iter().next().flatten();
    Ok(entry.is_some_and(|entry| entry.kind == Kind::Directory))
}

/// Gives the chat, or its project, another folder. Without a path it goes on in an empty one.
pub async fn change(chat: ChatKey, path: Option<String>, of_project: bool) -> Result<(), String> {
    let target = match path {
        None => To::Scratch(Scratch {
            r#type: lit::Scratch,
        }),
        Some(path) if of_project => To::ProjectDirectory(ProjectDirectory {
            r#type: lit::ProjectDirectory,
            path,
        }),
        Some(path) => To::Directory(Directory {
            r#type: lit::Directory,
            path,
        }),
    };
    let input = ThreadsMoveWorkspaceInput {
        thread_id: vanish_client::contracts::ThreadId::new(&*chat.thread)
            .map_err(|error| error.to_string())?,
        target,
    };
    let done = live::command(|client| {
        client.call::<methods::ThreadsMoveWorkspace>(chat.server.clone(), &input)
    });
    done.await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_names_the_folder_that_is_gone() {
        assert_eq!(named(&format!("{GONE}/w/orchard")), Some("/w/orchard"));
        assert_eq!(named(&format!("{GONE}C:\\w{RESTORE}")), Some("C:\\w"));
        assert_eq!(named("The model is busy."), None);
    }
}
