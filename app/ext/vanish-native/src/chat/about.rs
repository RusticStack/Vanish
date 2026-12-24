//! Where a chat came from, and what its agent last failed at.

use nsh_core::prelude::*;
use vanish_client::chat::ChatData;
use vanish_client::contracts::{
    OrchestrationV2ProviderFailure as Failure, OrchestrationV2ProviderFailureClass as Class,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2TurnItem as Item,
    OrchestrationV2TurnItemStatus as Status,
};
use vanish_client::{Client, ServerKey};

use super::folder;
use super::rows::{shared, wire};

/// What a chat is to the one it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatOriginKind {
    Subagent,
    Side,
    /// It did a step of a workflow run.
    Workflow,
}

/// What a chat belongs to, and where that opens.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatOrigin {
    pub kind: ChatOriginKind,
    /// The chat above, or the workflow run.
    pub id: SharedString,
    /// The server that has it, when it is another one.
    pub server: Option<SharedString>,
    /// How it is called, as far as this chat knows.
    pub title: Option<SharedString>,
}

/// The server of an environment, when it is not `own`. One this app does not know keeps its id.
pub fn server_of(client: &Client, own: &ServerKey, environment: &str) -> Option<SharedString> {
    let servers = client.servers();
    let found = servers.iter().find(|server| {
        let config = server.config.as_ref();
        config.is_some_and(|config| config.environment.environment_id.as_str() == environment)
    });
    match found {
        Some(server) if server.key == *own => None,
        Some(server) => Some(shared(&*server.key.0)),
        None => Some(shared(environment)),
    }
}

/// Forks and chats that another one started say so elsewhere.
pub fn origin(data: &ChatData, client: &Client, own: &ServerKey) -> Option<ChatOrigin> {
    let thread = &data.thread;
    let lineage = &thread.lineage;
    let above = lineage.parent_thread_id.as_ref();
    let known = client.server(own);
    let here = |kind, id: &str| ChatOrigin {
        kind,
        id: shared(id),
        server: None,
        title: known
            .as_ref()
            .and_then(|server| server.chats.threads.get(id))
            .map(|above| shared(&above.title)),
    };
    let context = match lineage.side_chat {
        Some(true) => above,
        _ => lineage.side_chat_context_thread_id.as_ref(),
    };
    if let Some(context) = context {
        return Some(here(ChatOriginKind::Side, context.as_str()));
    }
    let subagent = lineage.relationship_to_parent.as_ref().map(wire).as_deref() == Some("subagent");
    if let Some(above) = above.filter(|_| subagent) {
        return Some(here(ChatOriginKind::Subagent, above.as_str()));
    }
    if let Some(run) = &thread.workflow_run {
        return Some(ChatOrigin {
            server: server_of(client, own, run.environment_id.as_str()),
            title: Some(shared(format!("{} · {}", run.workflow, run.step))),
            ..here(ChatOriginKind::Workflow, &run.run_id)
        });
    }
    let from = thread.delegated_from.as_ref()?;
    Some(ChatOrigin {
        server: server_of(client, own, from.environment_id.as_str()),
        title: Some(shared(&from.title)),
        ..here(ChatOriginKind::Subagent, from.thread_id.as_str())
    })
}

/// The error the last turn ended with.
fn failure(data: &ChatData) -> Option<&Failure> {
    let ran = data
        .runs
        .values()
        .filter(|run| !matches!(run.status, RunStatus::Queued | RunStatus::RolledBack));
    let run = ran.max_by_key(|run| run.ordinal)?;
    if run.status != RunStatus::Failed {
        return None;
    }
    let errors = data.turn_items.values().filter_map(|item| match &**item {
        Item::Error(error)
            if error.status == Status::Failed
                && error.run_id.as_ref() == Some(&run.id)
                && error.node_id == run.root_node_id =>
        {
            Some(error)
        }
        _ => None,
    });
    errors
        .max_by_key(|error| (error.updated_at.epoch_millis(), error.ordinal))
        .map(|error| &error.failure)
}

/// What went wrong with the agent. The message field says it when it is a limit of the account, and
/// a line below the messages when its folder is gone.
pub fn problem(data: &ChatData) -> Option<SharedString> {
    said(data)
        .filter(|said| folder::named(said).is_none())
        .map(shared)
}

/// The words of the last failure, unless it was a limit of the account.
pub fn said(data: &ChatData) -> Option<&str> {
    let instance = &data.thread.provider_instance_id;
    let session = data
        .provider_sessions
        .values()
        .rev()
        .find(|session| session.provider_instance_id == *instance)
        .and_then(|session| session.last_error.as_ref());
    let failure = failure(data);
    match (session, failure) {
        (session, Some(failure)) if session.is_none_or(|said| *said == failure.message) => {
            (failure.class != Class::UsageLimit).then_some(&*failure.message)
        }
        (Some(said), _) => Some(said),
        (None, _) => None,
    }
}
