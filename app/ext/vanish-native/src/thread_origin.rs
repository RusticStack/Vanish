//! Where the open chat came from, for the link before its title.

use nsh_core::prelude::*;
use vanish_client::contracts::OrchestrationV2AppThreadForkedFrom as ForkedFrom;
use vanish_client::{Changes, ChatKey, Client, ServerKey};

use crate::chat::{ChatOriginKind, origin as chat_origin, server_of};
use crate::live::{self, Listening, LiveValue};

/// How a chat came from there.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum ThreadOriginKind {
    Fork,
    Launched,
    Subagent,
    Side,
    Workflow,
}

/// Where a chat came from.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ThreadOrigin {
    /// How it came from there.
    pub kind: ThreadOriginKind,
    /// The chat, or the run of a workflow.
    pub id: SharedString,
    /// The server that has it, when it is another one.
    pub server: Option<SharedString>,
    /// What it is called.
    pub title: SharedString,
    /// What the link to it says.
    pub description: SharedString,
}

/// The nearest one counts: a fork of a side chat leads to the chat that was about.
fn read(client: &Client, chat: &ChatKey) -> Option<ThreadOrigin> {
    let snapshot = client.chat(chat)?;
    let data = snapshot.data.as_ref()?;
    let server = client.server(&chat.server);
    let titled = |id: &str| {
        let server = server.as_ref()?;
        Some(SharedString::from(
            server.chats.threads.get(id)?.title.clone(),
        ))
    };
    let made = |kind, id: SharedString, server, title: Option<SharedString>| {
        let title = title.unwrap_or_else(|| match kind {
            ThreadOriginKind::Fork | ThreadOriginKind::Launched => "Source thread".into(),
            _ => "Parent thread".into(),
        });
        let description = match kind {
            ThreadOriginKind::Fork => format!("Forked from {title}"),
            ThreadOriginKind::Launched => format!("Started by {title}"),
            ThreadOriginKind::Workflow => format!("Open workflow run: {title}"),
            _ => format!("Open parent thread: {title}"),
        };
        ThreadOrigin {
            kind,
            id,
            server,
            title,
            description: description.into(),
        }
    };
    if let Some(origin) = chat_origin(data, client, &chat.server) {
        let kind = match origin.kind {
            ChatOriginKind::Side => ThreadOriginKind::Side,
            ChatOriginKind::Subagent => ThreadOriginKind::Subagent,
            ChatOriginKind::Workflow => ThreadOriginKind::Workflow,
        };
        return Some(made(kind, origin.id, origin.server, origin.title));
    }
    let thread = &data.thread;
    let source = match &thread.forked_from {
        Some(ForkedFrom::Run(run)) => Some(&run.thread_id),
        _ => thread.lineage.parent_thread_id.as_ref(),
    };
    if let Some(source) = source {
        let id = source.as_str();
        return Some(made(
            ThreadOriginKind::Fork,
            id.to_owned().into(),
            None,
            titled(id),
        ));
    }
    let from = thread.launched_from.as_ref()?;
    let id = from.thread_id.as_str();
    let elsewhere = from
        .environment_id
        .as_ref()
        .and_then(|environment| server_of(client, &chat.server, environment.as_str()));
    let title = titled(id).or_else(|| from.title.clone().map(Into::into));
    Some(made(
        ThreadOriginKind::Launched,
        id.to_owned().into(),
        elsewhere,
        title,
    ))
}

/// Follows where one chat came from.
#[class]
pub struct ThreadOrigins {
    state: LiveValue<Option<ThreadOrigin>>,
    /// Keeps the chat's own data coming.
    _open: Listening,
}

#[class]
impl ThreadOrigins {
    /// Follows a chat of a server.
    pub fn new(server: String, thread: String) -> Self {
        let chat = ChatKey::new(ServerKey::new(server), thread);
        let (touched, followed) = (chat.clone(), chat.clone());
        Self {
            state: LiveValue::new(
                move |changes: &Changes| {
                    let own = changes.chats.get(&touched);
                    // The chat it came from can get another name.
                    let list = changes.servers.get(&touched.server);
                    own.is_some_and(|chat| chat.reset || chat.thread)
                        || list.is_some_and(|server| server.chats_reset || !server.chats.is_empty())
                },
                move |client| read(client, &followed),
            ),
            _open: live::open_chat(chat, |_, _| {}),
        }
    }

    /// Null for a chat that began by itself.
    pub fn now(&self) -> Option<ThreadOrigin> {
        self.state.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(origin)] listener: Callback<Option<ThreadOrigin>>) -> Stop {
        self.state.on_change(listener)
    }
}
