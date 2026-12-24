//! The tools every agent session gets: Vanish's own MCP server and the user's.

use std::collections::BTreeMap;
use std::sync::Arc;

use tokio::sync::SetOnce;
use vanish_contracts::{
    McpServerConfig, McpServerTransport, McpServerVariable, OrchestrationV2AppThread,
    OrchestrationV2DelegatedCompletionCohortDisposition as Disposition,
    OrchestrationV2DelegatedCompletionTaskDeliveryState as Delivery,
    OrchestrationV2SubagentOrigin, OrchestrationV2TurnItemStatus as Status, Redacted,
    ServerSettings, ThreadId,
};
use vanish_core::model::{BoxFuture, Error, SettingsSource as _};
use vanish_core::sessions::mcp::{McpServer, McpSession, McpSessions, Reach};
use vanish_core::store::reads;
use vanish_db::rusqlite::Connection;
use vanish_mcp::Mcp;
use vanish_mcp::token::Origin;

use crate::host::records::{Records, project_settings};

/// Vanish's own tools and where they are.
pub(crate) struct Offer {
    pub(crate) mcp: Arc<Mcp>,
    pub(crate) endpoint: String,
}

pub(crate) struct Tools {
    records: Records,
    /// The variables that the user's servers may name.
    environment: BTreeMap<String, String>,
    /// Empty until the server knows its address: turns that go on after a restart wait for it.
    offer: SetOnce<Option<Offer>>,
}

impl Tools {
    pub(crate) fn new(records: Records) -> Self {
        Self {
            records,
            environment: vanish_providers::env::inherited(),
            offer: SetOnce::new(),
        }
    }

    /// `None` when agents cannot reach this server.
    pub(crate) fn offer(&self, offer: Option<Offer>) {
        let _ = self.offer.set(offer);
    }

    pub(crate) fn mcp(&self) -> Option<&Arc<Mcp>> {
        Some(&self.offer.get()?.as_ref()?.mcp)
    }

    async fn session(&self, id: &ThreadId) -> Option<McpSession> {
        let offer = self.offer.wait().await.as_ref()?;
        let thread_id = id.clone();
        let thread = self.records.store.read(move |conn| reads::thread(conn, &thread_id)).await;
        let thread = thread
            .inspect_err(|error| tracing::warn!(%error, thread = %id, "an agent gets no tools"))
            .ok()??;
        let origin = Origin {
            thread_id: thread.id.clone(),
            instance_id: thread.model_selection.instance_id.clone(),
        };
        let own = resolve(&self.records.settings.settings(), &thread);
        let lookup = |name: &str| vanish_providers::env::get(&self.environment, name);
        let mut servers = Vec::with_capacity(own.servers.len());
        for (name, transport) in own.servers {
            match expand(transport, &lookup) {
                Ok(transport) => servers.push(McpServer { name, transport }),
                Err(missing) => tracing::warn!(
                    server = name,
                    variable = missing,
                    "an MCP server is left out: its variable is not set"
                ),
            }
        }
        Some(McpSession {
            reach: Reach::Http(offer.endpoint.clone()),
            authorization: Redacted::new(format!("Bearer {}", offer.mcp.tokens().issue(&origin))),
            // The door asks this of everybody but signed files.
            headers: vec![(vanish_http::APP_HEADER.to_owned(), "agent".to_owned())],
            servers,
            disabled_skills: own.disabled_skills,
            disabled_agent_servers: own.disabled_agent_servers,
            ..McpSession::default()
        })
    }
}

impl McpSessions for Tools {
    fn mcp_session<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, Option<McpSession>> {
        Box::pin(self.session(thread_id))
    }

    fn has_pending_wake<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            let id = thread_id.clone();
            let waits = self.records.store.read(move |conn| will_wake(conn, &id)).await;
            waits.unwrap_or(false)
        })
    }
}

/// Whether a delegated task's result still wakes the thread.
fn will_wake(conn: &Connection, thread_id: &ThreadId) -> Result<bool, Error> {
    let Some(thread) = reads::thread(conn, thread_id)? else {
        return Ok(false);
    };
    if thread.archived_at.is_some() || thread.deleted_at.is_some() {
        return Ok(false);
    }
    for task in reads::subagents(conn, thread_id)? {
        let works = matches!(task.status, Status::Pending | Status::Running | Status::Waiting);
        let delivered = task.completion_delivery.as_ref().is_some_and(|delivery| {
            matches!(
                delivery.state,
                Delivery::Acknowledged | Delivery::Delivered | Delivery::Disposed
            )
        });
        if task.origin != OrchestrationV2SubagentOrigin::AppOwned || !works || delivered {
            continue;
        }
        let Some(run_id) = task.run_id else { continue };
        let run = reads::run(conn, &run_id)?.filter(|run| run.thread_id == *thread_id);
        if run.is_some_and(|run| {
            run.delegated_completion
                .is_none_or(|cohort| cohort.disposition == Disposition::Open)
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

struct Resolved {
    servers: Vec<(String, McpServerTransport)>,
    disabled_skills: Vec<String>,
    disabled_agent_servers: Vec<String>,
}

fn switch_skills<'a>(
    disabled: &mut BTreeMap<String, String>,
    switches: impl Iterator<Item = (&'a String, bool)>,
) {
    for (name, off) in switches {
        let key = name.to_lowercase();
        if off {
            disabled.entry(key).or_insert_with(|| name.clone());
        } else {
            disabled.remove(&key);
        }
    }
}

/// The settings with the project's switches, then the thread's own.
fn resolve(settings: &ServerSettings, thread: &OrchestrationV2AppThread) -> Resolved {
    let project = project_settings(settings, &thread.project_id);
    let own = thread.tool_overrides.as_ref();
    let mut servers = settings.mcp_servers.clone();
    for (name, entry) in project.and_then(|project| project.mcp_servers.as_ref()).into_iter().flatten() {
        if let Some(transport) = &entry.transport {
            let config = McpServerConfig {
                enabled: entry.enabled,
                transport: transport.clone(),
            };
            servers.insert(name.clone(), config);
        } else if let Some(inherited) = servers.get_mut(name) {
            inherited.enabled = entry.enabled;
        }
    }
    for (name, on) in own.and_then(|own| own.mcp_servers.as_ref()).into_iter().flatten() {
        if let Some(server) = servers.get_mut(name) {
            server.enabled = *on;
        }
    }
    let mut servers: Vec<_> = servers
        .into_iter()
        .filter(|(_, server)| server.enabled)
        .map(|(name, server)| (name, server.transport))
        .collect();
    servers.sort_by_cached_key(|(name, _)| (name.to_lowercase(), name.clone()));

    let mut skills: BTreeMap<_, _> = settings
        .disabled_skills
        .iter()
        .map(|name| (name.to_lowercase(), name.clone()))
        .collect();
    let of_project = project.and_then(|project| project.disabled_skills.as_ref());
    switch_skills(&mut skills, of_project.into_iter().flatten().map(|(name, off)| (name, *off)));
    let of_thread = own.and_then(|own| own.skills.as_ref());
    switch_skills(&mut skills, of_thread.into_iter().flatten().map(|(name, on)| (name, !*on)));
    let mut disabled_skills: Vec<_> = skills.into_values().collect();
    disabled_skills.sort();

    // A server the user gave to Vanish has its own switch; this list only reaches the agent's own.
    let ours = |name: &str| {
        settings.mcp_servers.contains_key(name)
            || settings.project_settings_overrides.values().any(|project| {
                let entry = project.mcp_servers.as_ref().and_then(|servers| servers.get(name));
                entry.is_some_and(|entry| entry.transport.is_some())
            })
    };
    let mut disabled_agent_servers: Vec<_> = settings
        .disabled_agent_mcp_servers
        .iter()
        .filter(|name| !ours(name))
        .cloned()
        .collect();
    disabled_agent_servers.sort();
    disabled_agent_servers.dedup();
    Resolved {
        servers,
        disabled_skills,
        disabled_agent_servers,
    }
}

type Lookup<'a> = dyn Fn(&str) -> Option<&'a str> + 'a;

/// Replaces the references to variables in a server's settings.
///
/// # Errors
/// The name of a variable that is not set and has no default: the server would start without its
/// password.
fn expand(mut transport: McpServerTransport, lookup: &Lookup<'_>) -> Result<McpServerTransport, String> {
    let all = |variables: &mut Vec<McpServerVariable>| {
        variables.iter_mut().try_for_each(|variable| fill(&mut variable.value, lookup))
    };
    match &mut transport {
        McpServerTransport::Stdio(program) => {
            fill(&mut program.command, lookup)?;
            program.args.iter_mut().try_for_each(|arg| fill(arg, lookup))?;
            all(&mut program.env)?;
        }
        McpServerTransport::Http(server) => {
            fill(&mut server.url, lookup)?;
            all(&mut server.headers)?;
            if let Some(oauth) = &mut server.oauth {
                fill(&mut oauth.client_id, lookup)?;
                if let Some(secret) = &mut oauth.client_secret {
                    fill(&mut secret.value, lookup)?;
                }
            }
        }
        _ => {}
    }
    Ok(transport)
}

struct Reference<'a> {
    name: &'a str,
    default: Option<&'a str>,
}

/// `NAME`, `NAME:-default` and `env:NAME`, as Claude Code and Cursor write them between braces.
fn reference(inside: &str) -> Option<Reference<'_>> {
    let inside = inside.strip_prefix("env:").unwrap_or(inside);
    let (name, default) = match inside.split_once(":-") {
        Some((name, default)) => (name, Some(default)),
        None => (inside, None),
    };
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let is_name = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(word);
    is_name.then_some(Reference { name, default })
}

fn fill(value: &mut String, lookup: &Lookup<'_>) -> Result<(), String> {
    if !value.contains("${") {
        return Ok(());
    }
    let mut filled = String::with_capacity(value.len());
    let mut rest = value.as_str();
    while let Some(start) = rest.find("${") {
        filled.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let found = after
            .find('}')
            .and_then(|end| Some((reference(&after[..end])?, &after[end + 1..])));
        let Some((reference, next)) = found else {
            filled.push_str("${");
            rest = after;
            continue;
        };
        let known = lookup(reference.name);
        filled.push_str(match reference.default {
            // As in a shell, a default also stands in for an empty variable.
            Some(default) => known.filter(|value| !value.is_empty()).unwrap_or(default),
            None => known.ok_or_else(|| reference.name.to_owned())?,
        });
        rest = next;
    }
    filled.push_str(rest);
    *value = filled;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::fill;

    #[test]
    fn variables_are_filled_in() {
        let lookup = |name: &str| match name {
            "KEY" => Some("k"),
            "EMPTY" => Some(""),
            _ => None,
        };
        let filled = |text: &str| {
            let mut value = text.to_owned();
            fill(&mut value, &lookup).map(|()| value)
        };
        assert_eq!(filled("Bearer ${KEY}/${env:KEY}").unwrap(), "Bearer k/k");
        assert_eq!(filled("${EMPTY:-x}${GONE:-y}[${EMPTY}]").unwrap(), "xy[]");
        assert_eq!(filled("${1}${ ${KEY}").unwrap(), "${1}${ k");
        assert_eq!(filled("a ${GONE}").unwrap_err(), "GONE");
    }
}
