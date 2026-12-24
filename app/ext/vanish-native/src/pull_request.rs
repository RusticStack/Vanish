//! A new chat on the branch of a pull request.

use nsh_core::prelude::*;
use vanish_client::contracts::{
    self, ChangeRequestState, GitPreparePullRequestThreadResultPullRequest as Found, methods,
};
use vanish_client::{ServerKey, adding};

use crate::live;
use crate::threads::PullRequestStatus;

/// A pull request before a chat starts on it.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct FoundPullRequest {
    /// Its number on GitHub.
    pub number: f64,
    /// Its title.
    pub title: String,
    /// The branch with its changes.
    pub from: String,
    /// The branch it goes into.
    pub into: String,
    /// Where it stands.
    pub state: PullRequestStatus,
}

/// A checkout made for a pull request.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct PullRequestCheckout {
    /// The branch it is on.
    pub branch: String,
    /// Its own folder; null when the project's folder was switched to the branch.
    pub worktree_path: Option<String>,
    /// It has the newest commit of the pull request, as far as is known.
    pub up_to_date: bool,
}

#[allow(clippy::cast_precision_loss)]
fn found(request: Found) -> FoundPullRequest {
    FoundPullRequest {
        number: request.number as f64,
        title: request.title,
        from: request.head_branch,
        into: request.base_branch,
        state: match request.state {
            ChangeRequestState::Merged => PullRequestStatus::Merged,
            ChangeRequestState::Closed => PullRequestStatus::Closed,
            ChangeRequestState::Open => PullRequestStatus::Open,
        },
    }
}

fn folder(server: &ServerKey, project: &str) -> Result<String, String> {
    live::client()
        .and_then(|client| client.server(server))
        .ok_or("Not connected to a server.")?
        .chats
        .projects
        .get(project)
        .map(|project| project.workspace_root.clone())
        .ok_or_else(|| "The project is not there any more.".to_owned())
}

/// Starts chats on pull requests.
#[module]
pub struct PullRequestChats;

#[module]
impl PullRequestChats {
    /// The pull request in what was typed or pasted: a number, its page on GitHub, or the
    /// command that checks it out. Null for anything else.
    pub fn reference(typed: String) -> Option<String> {
        adding::pull_request(&typed)
    }

    /// Looks a pull request up on GitHub.
    pub async fn find(
        server: String,
        project: String,
        reference: String,
    ) -> Result<FoundPullRequest, String> {
        let server = ServerKey::new(server);
        let input =
            serde_json::json!({ "cwd": folder(&server, &project)?, "reference": reference });
        let input = contracts::json::from_str(&input.to_string())
            .map_err(|error: serde_json::Error| error.to_string())?;
        let answer =
            live::command(|client| client.call::<methods::GitResolvePullRequest>(server, &input))
                .await?;
        Ok(found(answer.pull_request))
    }

    /// Checks a pull request out, in a worktree of its own or in the project's folder.
    pub async fn check_out(
        server: String,
        project: String,
        reference: String,
        worktree: bool,
    ) -> Result<PullRequestCheckout, String> {
        let server = ServerKey::new(server);
        let input = serde_json::json!({
            "cwd": folder(&server, &project)?,
            "reference": reference,
            "mode": if worktree { "worktree" } else { "local" },
        });
        let input = contracts::json::from_str(&input.to_string())
            .map_err(|error: serde_json::Error| error.to_string())?;
        let made = live::command(|client| {
            client.call::<methods::GitPreparePullRequestThread>(server, &input)
        })
        .await?;
        Ok(PullRequestCheckout {
            branch: made.branch,
            worktree_path: made.worktree_path,
            up_to_date: made.is_on_pull_request_head,
        })
    }
}
