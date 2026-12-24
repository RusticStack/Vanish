//! The MCP servers that did not start in an agent, for the settings.

use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc;
use vanish_contracts::{
    McpStartupFailure as Shown, McpStartupFailureDefinedBy as DefinedBy, McpStartupFailureSignIn,
    OrchestrationV2AppThread, OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    ProjectId, ProviderInstanceId, ServerSettings, ThreadId,
};
use vanish_core::sessions::mcp::McpStartupFailure;
use vanish_mcp::user_tools::UserTools;

use crate::server::Server;

pub(crate) enum Event {
    Start {
        thread: ThreadId,
        instance: ProviderInstanceId,
        name: String,
        /// `None` when it started.
        failure: Option<McpStartupFailure>,
    },
    /// The user signed in to the server of this name.
    SignedIn(String),
}

/// One server of one account, with the chats whose agents run without it.
#[derive(Debug, PartialEq, Eq)]
struct Row {
    instance: ProviderInstanceId,
    name: String,
    defined_by: DefinedBy,
    project: Option<ProjectId>,
    waiting: Vec<(ThreadId, McpStartupFailure)>,
    /// The chat whose failure is shown.
    shown: ThreadId,
}

#[derive(Default)]
struct Rows(Vec<Row>);

/// Whether the chat has an open session on the account.
type IsOpen<'a> = &'a dyn Fn(&ThreadId, &ProviderInstanceId) -> bool;

impl Row {
    /// Whether anybody still waits. A chat without a session starts a new process, which reports
    /// again, so only the one that reports now may wait without one.
    fn choose(&mut self, reporter: Option<&ThreadId>, is_open: IsOpen<'_>) -> bool {
        let instance = &self.instance;
        self.waiting
            .retain(|(thread, _)| Some(thread) == reporter || is_open(thread, instance));
        // A chat can only use its own sign-in, so one that has any goes first.
        let mut newest = self.waiting.iter().rev();
        let chosen = newest
            .find(|(_, failure)| failure.sign_in.is_some())
            .or(self.waiting.last());
        let Some((thread, _)) = chosen else {
            return false;
        };
        self.shown = thread.clone();
        true
    }

    fn view(&self) -> Option<Shown> {
        let (thread, failure) = self.waiting.iter().find(|(id, _)| *id == self.shown)?;
        Some(Shown {
            name: self.name.clone(),
            can_disable: failure.can_disable,
            defined_by: self.defined_by,
            project_id: self.project.clone(),
            sign_in: failure
                .sign_in
                .clone()
                .map(|provider_thread_id| McpStartupFailureSignIn {
                    thread_id: thread.clone(),
                    provider_thread_id,
                }),
        })
    }
}

impl Rows {
    fn report(
        &mut self,
        thread: &ThreadId,
        instance: ProviderInstanceId,
        name: String,
        (defined_by, project): (DefinedBy, Option<ProjectId>),
        failure: Option<McpStartupFailure>,
        is_open: IsOpen<'_>,
    ) {
        let place = self.0.iter().position(|row| {
            row.instance == instance
                && row.name == name
                && row.defined_by == defined_by
                && row.project == project
        });
        let place = match (place, &failure) {
            (Some(place), _) => place,
            (None, None) => return,
            (None, Some(_)) => {
                self.0.push(Row {
                    instance,
                    name,
                    defined_by,
                    project,
                    waiting: Vec::new(),
                    shown: thread.clone(),
                });
                self.0.len() - 1
            }
        };
        let row = &mut self.0[place];
        row.waiting.retain(|(id, _)| id != thread);
        row.waiting
            .extend(failure.map(|failure| (thread.clone(), failure)));
        // What another chat reports says nothing about the process that still runs without it.
        if row.shown != *thread && is_open(&row.shown, &row.instance) {
            return;
        }
        if !row.choose(Some(thread), is_open) {
            self.0.remove(place);
        }
    }

    fn signed_in(&mut self, name: &str) {
        self.0.retain(|row| row.name != name);
    }

    /// A server that was removed, changed or switched off does not start again to say so.
    fn settings_changed(&mut self, before: &ServerSettings, now: &ServerSettings) {
        let off = UserTools::of(now, None, None).disabled_agent_servers;
        self.0.retain(|row| match &row.project {
            _ if row.defined_by == DefinedBy::Agent => !off.contains(&row.name),
            Some(project) => {
                of_project(before, project, &row.name) == of_project(now, project, &row.name)
            }
            None => before.mcp_servers.get(&row.name) == now.mcp_servers.get(&row.name),
        });
    }

    fn view(&self) -> HashMap<ProviderInstanceId, Vec<Shown>> {
        let mut view: HashMap<_, Vec<_>> = HashMap::new();
        for row in &self.0 {
            view.entry(row.instance.clone())
                .or_default()
                .extend(row.view());
        }
        view
    }
}

/// Who gives the chat the server of this name.
fn defined_by(
    settings: &ServerSettings,
    thread: &OrchestrationV2AppThread,
    name: &str,
) -> (DefinedBy, Option<ProjectId>) {
    let project = &thread.project_id;
    let tools = UserTools::of(settings, Some(project), thread.tool_overrides.as_ref());
    if !tools.servers.iter().any(|server| server.name == name) {
        (DefinedBy::Agent, Some(project.clone()))
    } else if of_project(settings, project, name).is_some() {
        (DefinedBy::Project, Some(project.clone()))
    } else {
        (DefinedBy::Settings, None)
    }
}

fn of_project<'a>(
    settings: &'a ServerSettings,
    project: &ProjectId,
    name: &str,
) -> Option<&'a vanish_contracts::McpServerProjectOverride> {
    let own = settings.project_settings_overrides.get(project)?;
    own.mcp_servers.as_ref()?.get(name)
}

/// Shows what the agents report, until the server ends.
pub(crate) async fn follow(server: &Server, mut events: mpsc::UnboundedReceiver<Event>) {
    let mut changes = server.settings.subscribe();
    let mut settings = server.settings.get().unwrap_or_default();
    let mut rows = Rows::default();
    let is_open = |thread: &ThreadId, instance: &ProviderInstanceId| {
        server.core.sessions.is_open_on(thread, instance)
    };
    loop {
        tokio::select! {
            Some(event) = events.recv() => match event {
                Event::Start { failure: None, .. } if rows.0.is_empty() => continue,
                Event::Start { thread, instance, name, failure } => {
                    match server.records.thread(&thread).await {
                        Ok(Some(thread))
                            if thread.lineage.relationship_to_parent
                                != Some(Relationship::Subagent) =>
                        {
                            let origin = defined_by(&settings, &thread, &name);
                            rows.report(&thread.id, instance, name, origin, failure, &is_open);
                        }
                        Ok(_) => continue,
                        Err(error) => {
                            tracing::warn!(%error, "a failed MCP server is not shown");
                            continue;
                        }
                    }
                }
                Event::SignedIn(name) => rows.signed_in(&name),
            },
            changed = changes.recv() => match changed {
                Ok(now) => {
                    let before = std::mem::replace(&mut settings, Arc::clone(&now));
                    rows.settings_changed(&before, &now);
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            },
            else => return,
        }
        server.providers.show_mcp_failures(rows.view());
    }
}

#[cfg(test)]
mod tests {
    use vanish_contracts::ProviderThreadId;

    use super::*;

    fn failed(sign_in: Option<&str>) -> Option<McpStartupFailure> {
        Some(McpStartupFailure {
            can_disable: true,
            sign_in: sign_in.map(|id| ProviderThreadId::new(id).expect("id")),
        })
    }

    fn report(
        rows: &mut Rows,
        thread: &str,
        failure: Option<McpStartupFailure>,
        is_open: IsOpen<'_>,
    ) {
        let origin = (DefinedBy::Settings, None);
        rows.report(
            &ThreadId::new(thread).expect("id"),
            ProviderInstanceId::new("claude").expect("id"),
            "docs".into(),
            origin,
            failure,
            is_open,
        );
    }

    fn shown(rows: &Rows) -> Vec<Option<String>> {
        let view = rows.view().into_values().flatten();
        view.map(|row| row.sign_in.map(|sign_in| sign_in.thread_id.to_string()))
            .collect()
    }

    #[test]
    fn a_server_is_shown_as_long_as_a_chat_runs_without_it() {
        let mut rows = Rows::default();
        let open = |_: &ThreadId, _: &ProviderInstanceId| true;
        report(&mut rows, "one", failed(None), &open);
        report(&mut rows, "two", failed(Some("native")), &open);
        assert_eq!(shown(&rows), [None], "the first chat still runs without it");
        report(&mut rows, "one", None, &open);
        assert_eq!(shown(&rows), [Some("two".to_owned())]);
        report(&mut rows, "two", None, &open);
        assert!(shown(&rows).is_empty());

        report(&mut rows, "one", failed(None), &open);
        let closed = |_: &ThreadId, _: &ProviderInstanceId| false;
        report(&mut rows, "two", None, &closed);
        assert!(
            shown(&rows).is_empty(),
            "the process of the first chat is gone"
        );
    }

    #[test]
    fn a_changed_server_is_no_longer_shown() {
        let settings = |url: &str| -> ServerSettings {
            serde_json::from_value(serde_json::json!({
                "mcpServers": {"docs": {"transport": {"type": "http", "url": url}}}
            }))
            .expect("settings")
        };
        let mut rows = Rows::default();
        report(&mut rows, "one", failed(None), &|_, _| true);
        let before = settings("https://one.example/mcp");
        rows.settings_changed(&before, &before);
        assert_eq!(rows.0.len(), 1);
        rows.settings_changed(&before, &settings("https://two.example/mcp"));
        assert!(rows.0.is_empty());
    }
}
