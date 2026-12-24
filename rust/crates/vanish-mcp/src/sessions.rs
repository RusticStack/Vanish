//! What the bridges of Claude Code, Codex and Antigravity connect a chat's session to.

use std::sync::{Arc, OnceLock};

use tokio::sync::SetOnce;
use vanish_contracts::{
    McpServerTransport, OrchestrationV2AppThread,
    OrchestrationV2DelegatedCompletionCohortDisposition as Disposition,
    OrchestrationV2DelegatedCompletionTaskDeliveryState as State,
    OrchestrationV2SubagentOrigin as Origins, ProviderInstanceId, Redacted, ServerSettings,
    ThreadId,
};
use vanish_core::decide::View;
use vanish_core::model::{self, BoxFuture};
use vanish_core::sessions::mcp::{McpSession, McpSessions, McpStartupFailure, Reach};
use vanish_core::store::reads;
use vanish_db::rusqlite::Connection;

use crate::Mcp;
use crate::token::Origin;
use crate::tools::{browser_for, devices_for};
use crate::user_tools::UserTools;

/// Told when one of a chat's MCP servers did not start, or did after all (`None`).
pub type StartupReport =
    dyn Fn(&ThreadId, &ProviderInstanceId, &str, Option<McpStartupFailure>) + Send + Sync;

/// The sessions' side of [`Mcp`]. The accounts need it before the tools exist, which need the
/// accounts; so it starts empty and [`connect`](Self::connect) fills it. Sessions that open
/// before, as those of turns that go on after a restart, wait for it.
#[derive(Default)]
pub struct ChatSessions {
    mcp: SetOnce<Option<Arc<Mcp>>>,
    report: OnceLock<Box<StartupReport>>,
}

/// Whether a task the chat gave away still wakes it with its result.
fn waits(conn: &Connection, id: &ThreadId) -> Result<bool, model::Error> {
    let view = View::new(conn);
    let tasks = view.active_subagents(id)?;
    if tasks.is_empty() {
        return Ok(false);
    }
    let stays = |thread: &OrchestrationV2AppThread| {
        thread.archived_at.is_none() && thread.deleted_at.is_none()
    };
    if !reads::thread(conn, id)?.as_ref().is_some_and(stays) {
        return Ok(false);
    }
    for task in tasks {
        let Some(run) = task.run_id.as_ref() else {
            continue;
        };
        if task.origin != Origins::AppOwned {
            continue;
        }
        let told = task.completion_delivery.as_ref().is_some_and(|delivery| {
            matches!(
                delivery.state,
                State::Acknowledged | State::Delivered | State::Disposed
            )
        });
        let open = view.run(id, run)?.is_some_and(|run| {
            run.delegated_completion
                .is_none_or(|cohort| cohort.disposition == Disposition::Open)
        });
        if open && !told {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Vanish keeps a client secret from the program when it signs in to the servers itself.
fn without_client_secrets(tools: &mut UserTools) {
    for server in &mut tools.servers {
        if let McpServerTransport::Http(http) = &mut server.transport
            && let Some(oauth) = &mut http.oauth
        {
            oauth.client_secret = None;
        }
    }
}

fn user_tools(
    mcp: &Mcp,
    settings: &ServerSettings,
    thread: &OrchestrationV2AppThread,
) -> UserTools {
    let mut tools = UserTools::of(
        settings,
        Some(&thread.project_id),
        thread.tool_overrides.as_ref(),
    );
    let missing = tools.fill_in(|name| mcp.host.variable(name));
    if !missing.is_empty() {
        tracing::warn!(
            thread_id = %thread.id,
            ?missing,
            "MCP servers whose environment variables are not set are left out"
        );
    }
    if settings.mcp_gateway_enabled {
        without_client_secrets(&mut tools);
    }
    tools
}

impl ChatSessions {
    /// Connects the sessions to the tools; with `None` they go without. Only the first call counts.
    pub fn connect(&self, mcp: Option<Arc<Mcp>>) {
        let _ = self.mcp.set(mcp);
    }

    /// Where starts of the user's servers are told. Only the first call counts.
    pub fn report_to(&self, report: Box<StartupReport>) {
        let _ = self.report.set(report);
    }

    async fn session(&self, thread_id: &ThreadId) -> Option<McpSession> {
        let mcp = self.mcp.wait().await.as_ref()?;
        let id = thread_id.clone();
        let thread = mcp
            .threads
            .env()
            .store
            .read(move |conn| reads::thread(conn, &id))
            .await;
        let thread = thread
            .inspect_err(
                |error| tracing::warn!(%error, %thread_id, "the chat's tools could not be read"),
            )
            .ok()
            .flatten()?;
        let settings = mcp
            .settings
            .get()
            .inspect_err(
                |error| tracing::warn!(%error, "the chat gets none of the user's MCP servers"),
            )
            .ok();
        let tools = match &settings {
            Some(settings) => user_tools(mcp, settings, &thread),
            None => UserTools {
                // What the chat itself switched off stays off.
                disabled_skills: UserTools::of(
                    &ServerSettings::default(),
                    None,
                    thread.tool_overrides.as_ref(),
                )
                .disabled_skills,
                ..UserTools::default()
            },
        };
        let origin = Origin {
            thread_id: thread_id.clone(),
            instance_id: thread.provider_instance_id.clone(),
        };
        Some(McpSession {
            reach: match mcp.host.bridge() {
                Some(bridge) => Reach::Bridge {
                    program: bridge.program,
                    socket: bridge.socket,
                },
                None => Reach::Http(format!("{}/mcp", mcp.host.origin()?)),
            },
            authorization: Redacted::new(format!("Bearer {}", mcp.tokens.issue(&origin))),
            headers: vec![(vanish_http::APP_HEADER.to_owned(), "agent".to_owned())],
            servers: tools.servers,
            disabled_skills: tools.disabled_skills,
            disabled_agent_servers: tools.disabled_agent_servers,
            browser_tools: settings.as_ref().is_some_and(|settings| {
                browser_for(&*mcp.host, settings, &thread.project_id).is_some()
            }),
            device_tools: settings.is_some_and(|settings| {
                devices_for(&*mcp.host, &settings, &thread.project_id).is_some()
            }),
            ..McpSession::default()
        })
    }
}

impl McpSessions for ChatSessions {
    fn mcp_session<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, Option<McpSession>> {
        Box::pin(self.session(thread_id))
    }

    fn report_mcp_startup(
        &self,
        thread_id: &ThreadId,
        instance_id: &ProviderInstanceId,
        server: &str,
        failure: Option<McpStartupFailure>,
    ) {
        if let Some(report) = self.report.get() {
            report(thread_id, instance_id, server, failure);
        }
    }

    fn has_pending_wake<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, bool> {
        let id = thread_id.clone();
        Box::pin(async move {
            let Some(mcp) = self.mcp.wait().await else {
                return false;
            };
            let waits = mcp
                .threads
                .env()
                .store
                .read(move |conn| waits(conn, &id))
                .await;
            waits.unwrap_or_else(|error| {
                tracing::warn!(%error, "whether a task wakes the chat could not be read");
                false
            })
        })
    }
}
