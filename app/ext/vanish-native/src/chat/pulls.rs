//! The pull requests of a chat: which one a text names, and what the user does with it.

use nsh_core::prelude::*;
use vanish_client::contracts::{self, RepositoryIdentity, ThreadPullRequestLink, methods};
use vanish_client::pull_requests::{PullRequestPlace, own_commit, typed};
use vanish_client::{ChatKey, ServerKey, ServerSnapshot, ThreadCommand, ThreadShell};

use super::rows::shared;
use super::standing::{ChatWatched, watched};
use crate::live;

/// Names one pull request.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct PullRequestName {
    pub host: String,
    /// `owner/name`.
    pub repository: String,
    pub number: f64,
}

impl From<PullRequestPlace> for PullRequestName {
    #[expect(clippy::cast_precision_loss, reason = "a small number")]
    fn from(place: PullRequestPlace) -> Self {
        Self {
            host: place.host,
            repository: place.repository,
            number: place.number as f64,
        }
    }
}

impl From<PullRequestName> for PullRequestPlace {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a small number"
    )]
    fn from(name: PullRequestName) -> Self {
        Self {
            host: name.host,
            repository: name.repository,
            number: name.number as u64,
        }
    }
}

/// A pull request linked to a chat.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatPullLink {
    /// The agent hears what happens to it.
    pub watched: bool,
    /// None until the server has asked GitHub.
    pub now: Option<ChatWatched>,
}

fn chat<T>(
    server: &str,
    thread: &str,
    read: impl FnOnce(&ServerSnapshot, &ThreadShell) -> T,
) -> Option<T> {
    let snapshot = live::client()?.server(&ServerKey::new(server))?;
    let shell = snapshot.chats.threads.get(thread)?;
    Some(read(&snapshot, shell))
}

fn repository<'a>(
    server: &'a ServerSnapshot,
    thread: &ThreadShell,
) -> Option<&'a RepositoryIdentity> {
    let project = server.chats.projects.get(thread.project_id.as_str())?;
    project.repository_identity.as_ref()?.as_ref()
}

fn linked(link: &ThreadPullRequestLink) -> ChatPullLink {
    ChatPullLink {
        watched: link.watch.is_some(),
        now: watched(link),
    }
}

async fn send(server: String, thread: String, command: ThreadCommand) -> Result<(), String> {
    let chat = ChatKey::new(ServerKey::new(server), thread);
    live::command(|client| client.thread_command(chat, command)).await?;
    Ok(())
}

/// The pull requests of a chat.
#[module]
pub struct ChatPulls;

#[module]
impl ChatPulls {
    /// The address of the pull request that was typed or pasted; null for anything else. A number
    /// alone is one of the project's own repository.
    pub fn address(server: String, thread: String, text: String) -> Result<Option<String>, String> {
        let place = chat(&server, &thread, |server, thread| {
            typed(&text, repository(server, thread))
        });
        let place = place.unwrap_or_else(|| typed(&text, None))?;
        Ok(place.map(|place| place.address()))
    }

    /// What the chat keeps of a pull request, or null when it is not linked.
    pub fn linked(server: String, thread: String, address: String) -> Option<ChatPullLink> {
        let place = PullRequestPlace::at(&address)?;
        chat(&server, &thread, |_, thread| {
            place.linked(thread).map(linked)
        })?
    }

    /// The name of the pull request at an address.
    pub fn name(address: String) -> Option<PullRequestName> {
        PullRequestPlace::at(&address).map(PullRequestName::from)
    }

    /// The commit at an address, when it is one of the project's own repository and there in the
    /// chat's folder.
    pub async fn commit(server: String, thread: String, address: String) -> Option<String> {
        let (sha, folder) = chat(&server, &thread, |server, thread| {
            let sha = own_commit(&address, repository(server, thread)?)?;
            let project = server.chats.projects.get(thread.project_id.as_str())?;
            let own = thread.worktree_path.clone();
            Some((sha, own.unwrap_or_else(|| project.workspace_root.clone())))
        })??;
        let input = serde_json::json!({ "cwd": folder, "commitSha": sha });
        let input = contracts::json::from_str(&input.to_string()).ok()?;
        let server = ServerKey::new(server);
        let diff =
            live::command(|client| client.call::<methods::ReviewGetDiffPreview>(server, &input));
        let found = diff.await.ok()?.sources;
        found
            .iter()
            .any(|source| source.head_ref.as_deref() == Some(&*sha))
            .then_some(sha)
    }

    /// Links a pull request to a chat.
    pub async fn link(server: String, thread: String, address: String) -> Result<(), String> {
        let place = PullRequestPlace::at(&address).ok_or("This is no pull request.")?;
        send(server, thread, ThreadCommand::LinkPullRequest(place)).await
    }

    /// Takes a pull request off a chat.
    pub async fn unlink(
        server: String,
        thread: String,
        pull: PullRequestName,
    ) -> Result<(), String> {
        send(
            server,
            thread,
            ThreadCommand::UnlinkPullRequest(pull.into()),
        )
        .await
    }

    /// Lets the agent hear what happens to a linked pull request, or not any more.
    pub async fn watch(
        server: String,
        thread: String,
        pull: PullRequestName,
        watching: bool,
    ) -> Result<(), String> {
        let command = ThreadCommand::WatchPullRequest {
            place: pull.into(),
            watching,
        };
        send(server, thread, command).await
    }
}
