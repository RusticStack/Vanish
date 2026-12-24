//! The user's MCP servers that did not start, as the app shows them with the account whose chats
//! miss them (`McpProviderSessions.ts`).

use std::sync::{Arc, Weak};

use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use vanish_contracts::{
    McpStartupFailure as Shown, McpStartupFailureDefinedBy as DefinedBy, McpStartupFailureSignIn,
    ProjectId, ProviderInstanceId, ServerSettings, ThreadId,
};
use vanish_core::sessions::mcp::McpStartupFailure;
use vanish_core::store::reads;

use crate::Mcp;

pub(crate) enum News {
    /// How a server of a chat started; `None`: well.
    Started {
        thread: ThreadId,
        instance: ProviderInstanceId,
        server: String,
        failure: Option<McpStartupFailure>,
    },
    SignedIn(String),
}

/// A server, once for all chats of an account that go without it.
struct Row {
    instance: ProviderInstanceId,
    server: String,
    defined_by: DefinedBy,
    project: Option<ProjectId>,
    /// The newest report last.
    waiting: Vec<(ThreadId, McpStartupFailure)>,
}

impl Row {
    fn shown(&self) -> Option<Shown> {
        // A sign-in goes through the chat that asked for it, so that one is offered.
        let asks = self.waiting.iter().rfind(|(_, it)| it.sign_in.is_some());
        let (thread, failure) = asks.or(self.waiting.last())?;
        Some(Shown {
            name: self.server.clone(),
            can_disable: failure.can_disable,
            defined_by: self.defined_by.clone(),
            project_id: self.project.clone(),
            sign_in: failure.sign_in.clone().map(|id| McpStartupFailureSignIn {
                thread_id: thread.clone(),
                provider_thread_id: id,
            }),
        })
    }

    /// Whether the settings changed what failed. A server that is off or gone never reports that
    /// it is well.
    fn is_outdated(&self, before: &ServerSettings, now: &ServerSettings) -> bool {
        let own = |settings: &ServerSettings| {
            let project = settings
                .project_settings_overrides
                .get(self.project.as_ref()?)?;
            project.mcp_servers.as_ref()?.get(&self.server).cloned()
        };
        match self.defined_by {
            DefinedBy::Agent => now
                .disabled_agent_mcp_servers
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&self.server)),
            DefinedBy::Project => own(before) != own(now),
            _ => before.mcp_servers.get(&self.server) != now.mcp_servers.get(&self.server),
        }
    }
}

/// Who gave the server to the chat, and the project it is looked for in.
fn origin(
    settings: &ServerSettings,
    project: &ProjectId,
    server: &str,
) -> (DefinedBy, Option<ProjectId>) {
    let overrides = settings.project_settings_overrides.get(project);
    let own = overrides
        .and_then(|own| own.mcp_servers.as_ref()?.get(server))
        .is_some_and(|own| own.transport.is_some());
    if own {
        (DefinedBy::Project, Some(project.clone()))
    } else if settings.mcp_servers.contains_key(server) {
        (DefinedBy::Settings, None)
    } else {
        (DefinedBy::Agent, Some(project.clone()))
    }
}

pub(crate) struct Failures(UnboundedSender<News>);

impl Failures {
    pub fn new() -> (Self, UnboundedReceiver<News>) {
        let (tx, rx) = unbounded_channel();
        (Self(tx), rx)
    }

    pub fn tell(&self, news: News) {
        // Without a listener nobody is shown anything.
        let _ = self.0.send(news);
    }
}

/// Keeps the list until the tools end, and gives the server each new state of it.
pub(crate) async fn follow(mcp: Weak<Mcp>, mut news: UnboundedReceiver<News>) {
    let Some((mut changes, mut settings)) = mcp
        .upgrade()
        .and_then(|mcp| Some((mcp.settings.subscribe(), mcp.settings.get().ok()?)))
    else {
        return;
    };
    let mut rows: Vec<Row> = Vec::new();
    let mut shown = Vec::new();
    loop {
        tokio::select! {
            news = news.recv() => {
                let (Some(news), Some(mcp)) = (news, mcp.upgrade()) else {
                    return;
                };
                match news {
                    News::SignedIn(server) => rows.retain(|row| row.server != server),
                    News::Started { failure: None, .. } if rows.is_empty() => {}
                    News::Started { thread, instance, server, failure } => {
                        let Some(project) = project_of(&mcp, &thread).await else {
                            continue;
                        };
                        let open = mcp.sessions.open_sessions();
                        for row in rows.iter_mut().filter(|row| row.instance == instance) {
                            // A chat whose session ended starts its servers again and tells anew.
                            row.waiting.retain(|(id, _)| open.iter().any(|(_, open)| open == id));
                        }
                        let (defined_by, project) = origin(&settings, &project, &server);
                        report(&mut rows, thread, failure, Row {
                            instance, server, defined_by, project, waiting: Vec::new(),
                        });
                    }
                }
                rows.retain(|row| !row.waiting.is_empty());
            }
            change = changes.recv() => match change {
                Ok(now) => {
                    rows.retain(|row| !row.is_outdated(&settings, &now));
                    settings = now;
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            },
        }
        let now: Vec<(ProviderInstanceId, Shown)> = rows
            .iter()
            .filter_map(|row| Some((row.instance.clone(), row.shown()?)))
            .collect();
        if now != shown
            && let Some(mcp) = mcp.upgrade()
        {
            mcp.host.mcp_failures(now.clone());
            shown = now;
        }
    }
}

fn report(rows: &mut Vec<Row>, thread: ThreadId, failure: Option<McpStartupFailure>, of: Row) {
    let same = |row: &Row| {
        row.instance == of.instance
            && row.server == of.server
            && row.defined_by == of.defined_by
            && row.project == of.project
    };
    let at = rows.iter().position(same);
    let Some(failure) = failure else {
        if let Some(row) = at.and_then(|at| rows.get_mut(at)) {
            row.waiting.retain(|(id, _)| *id != thread);
        }
        return;
    };
    let row = match at.and_then(|at| rows.get_mut(at)) {
        Some(row) => row,
        None => rows.push_mut(of),
    };
    row.waiting.retain(|(id, _)| *id != thread);
    row.waiting.push((thread, failure));
}

async fn project_of(mcp: &Arc<Mcp>, thread: &ThreadId) -> Option<ProjectId> {
    let id = thread.clone();
    let read = mcp
        .threads
        .env()
        .store
        .read(move |conn| reads::thread(conn, &id));
    let thread = read
        .await
        .inspect_err(|error| tracing::warn!(%error, "a chat could not be read"));
    thread.ok().flatten().map(|thread| thread.project_id)
}
