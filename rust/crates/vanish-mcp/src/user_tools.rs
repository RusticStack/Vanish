//! The MCP servers and skills of the user's settings, as one chat gets them (`resolveAgentTools.ts`,
//! `agentTools.ts`, `mcpEnvironmentReferences.ts`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::{Captures, Regex};
use vanish_contracts::{
    AgentToolsList, AgentToolsMcpServer, AgentToolsMcpServerDefinedBy as DefinedBy,
    AgentToolsSkill, McpServerConfig, McpServerTransport, McpServerVariable, McpServers, ProjectId,
    ServerProvider, ServerSettings, ThreadToolOverrides,
};
use vanish_core::sessions::mcp::McpServer;

/// `${NAME}` and `${NAME:-default}` as in Claude Code's `.mcp.json`, `${env:NAME}` as in Cursor's.
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$\{(?:env:)?([A-Za-z_][A-Za-z0-9_]*)(?::-([^}]*))?\}")
        .unwrap_or_else(|_| unreachable!())
});

/// What a chat's sessions get of the user's tools.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UserTools {
    /// The servers that are on, by name.
    pub servers: Vec<McpServer>,
    pub disabled_skills: Vec<String>,
    /// Servers of the agent's own configuration that Vanish's sessions skip.
    pub disabled_agent_servers: Vec<String>,
}

fn project_servers(settings: &ServerSettings, project: Option<&ProjectId>) -> McpServers {
    let mut servers = settings.mcp_servers.clone();
    let own = project.and_then(|project| {
        settings
            .project_settings_overrides
            .get(project)?
            .mcp_servers
            .as_ref()
    });
    for (name, entry) in own.into_iter().flatten() {
        if let Some(transport) = &entry.transport {
            let transport = transport.clone();
            servers.insert(
                name.clone(),
                McpServerConfig {
                    enabled: entry.enabled,
                    transport,
                },
            );
        } else if let Some(inherited) = servers.get_mut(name) {
            inherited.enabled = entry.enabled;
        }
    }
    servers
}

/// Names match in any case, as the agents match them. `off` says which are switched off.
fn switched<'a>(
    disabled: &[String],
    off: impl IntoIterator<Item = (&'a String, bool)>,
) -> Vec<String> {
    let mut names: BTreeMap<String, String> = disabled
        .iter()
        .map(|name| (name.to_lowercase(), name.clone()))
        .collect();
    for (name, off) in off {
        if off {
            names
                .entry(name.to_lowercase())
                .or_insert_with(|| name.clone());
        } else {
            names.remove(&name.to_lowercase());
        }
    }
    let mut names: Vec<_> = names.into_values().collect();
    names.sort_unstable();
    names
}

fn project_skills(settings: &ServerSettings, project: Option<&ProjectId>) -> Vec<String> {
    let own = project.and_then(|project| {
        settings
            .project_settings_overrides
            .get(project)?
            .disabled_skills
            .as_ref()
    });
    match own {
        Some(own) => switched(
            &settings.disabled_skills,
            own.iter().map(|(name, off)| (name, *off)),
        ),
        None => settings.disabled_skills.clone(),
    }
}

fn chat_servers(servers: &mut McpServers, overrides: Option<&ThreadToolOverrides>) {
    let own = overrides.and_then(|own| own.mcp_servers.as_ref());
    for (name, on) in own.into_iter().flatten() {
        if let Some(server) = servers.get_mut(name) {
            server.enabled = *on;
        }
    }
}

fn chat_skills(disabled: Vec<String>, overrides: Option<&ThreadToolOverrides>) -> Vec<String> {
    match overrides.and_then(|own| own.skills.as_ref()) {
        Some(own) if !own.is_empty() => {
            switched(&disabled, own.iter().map(|(name, on)| (name, !on)))
        }
        _ => disabled,
    }
}

/// Vanish itself gives agents a server of this name, here or in some project.
fn is_own(settings: &ServerSettings, name: &str) -> bool {
    settings.mcp_servers.contains_key(name)
        || settings.project_settings_overrides.values().any(|project| {
            project
                .mcp_servers
                .as_ref()
                .and_then(|servers| servers.get(name))
                .is_some_and(|server| server.transport.is_some())
        })
}

impl UserTools {
    /// The tools of the environment, with what the project and then the chat change.
    #[must_use]
    pub fn of(
        settings: &ServerSettings,
        project: Option<&ProjectId>,
        overrides: Option<&ThreadToolOverrides>,
    ) -> Self {
        let mut servers = project_servers(settings, project);
        chat_servers(&mut servers, overrides);
        let mut servers: Vec<McpServer> = servers
            .into_iter()
            .filter(|(_, server)| server.enabled)
            .map(|(name, server)| McpServer {
                name,
                transport: server.transport,
            })
            .collect();
        servers.sort_by(|a, b| a.name.cmp(&b.name));
        let sorted = |names: Vec<String>| {
            names
                .into_iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        };
        // A server Vanish gives has its own switch; the list only reaches the agent's own.
        let off = settings
            .disabled_agent_mcp_servers
            .iter()
            .filter(|name| !is_own(settings, name));
        Self {
            servers,
            disabled_skills: sorted(chat_skills(project_skills(settings, project), overrides)),
            disabled_agent_servers: sorted(off.cloned().collect()),
        }
    }

    /// Puts the values of environment variables where the servers name them. A server that names a
    /// variable that is not set, without a default, is left out: it would start without its
    /// credential. Returns what was missing.
    pub fn fill_in(&mut self, lookup: impl Fn(&str) -> Option<String>) -> Vec<String> {
        let mut missing = Vec::new();
        self.servers.retain_mut(|server| {
            let mut unset = BTreeSet::new();
            let mut fill = |value: &mut String| {
                if !value.contains("${") {
                    return;
                }
                let filled = REFERENCE.replace_all(value, |found: &Captures<'_>| {
                    let variable = lookup(&found[1]);
                    match found.get(2) {
                        // As in a shell, a default also stands in for an empty variable.
                        Some(default) => variable
                            .filter(|value| !value.is_empty())
                            .unwrap_or_else(|| default.as_str().to_owned()),
                        None => variable.unwrap_or_else(|| {
                            unset.insert(found[1].to_owned());
                            String::new()
                        }),
                    }
                });
                *value = filled.into_owned();
            };
            let variables = |list: &mut Vec<McpServerVariable>,
                             fill: &mut dyn FnMut(&mut String)| {
                list.iter_mut()
                    .for_each(|variable| fill(&mut variable.value));
            };
            match &mut server.transport {
                McpServerTransport::Stdio(stdio) => {
                    fill(&mut stdio.command);
                    stdio.args.iter_mut().for_each(&mut fill);
                    variables(&mut stdio.env, &mut fill);
                }
                McpServerTransport::Http(http) => {
                    fill(&mut http.url);
                    variables(&mut http.headers, &mut fill);
                    if let Some(oauth) = &mut http.oauth {
                        fill(&mut oauth.client_id);
                        if let Some(secret) = &mut oauth.client_secret {
                            fill(&mut secret.value);
                        }
                    }
                }
            }
            missing.extend(unset.iter().map(|name| format!("{} {name}", server.name)));
            unset.is_empty()
        });
        missing
    }
}

pub(crate) fn summary(transport: &McpServerTransport) -> String {
    match transport {
        McpServerTransport::Stdio(stdio) => std::iter::once(&stdio.command)
            .chain(&stdio.args)
            .cloned()
            .collect::<Vec<_>>()
            .join(" "),
        McpServerTransport::Http(http) => http.url.clone(),
    }
}

/// What a chat's sessions get, for a client to show (`tools.list`). `folder` is where its agents
/// work: the skills found there stand in for the computer's, as in the composer.
#[must_use]
pub fn list(
    settings: &ServerSettings,
    project: Option<&ProjectId>,
    overrides: Option<&ThreadToolOverrides>,
    providers: &[ServerProvider],
    folder: Option<&str>,
) -> AgentToolsList {
    let own = project.and_then(|project| {
        settings
            .project_settings_overrides
            .get(project)?
            .mcp_servers
            .as_ref()
    });
    let configured = project_servers(settings, project);
    let mut effective = configured.clone();
    chat_servers(&mut effective, overrides);
    let mut mcp_servers: Vec<_> = configured
        .into_iter()
        .map(|(name, server)| AgentToolsMcpServer {
            summary: summary(&server.transport),
            defined_by: if own
                .and_then(|own| own.get(&name))
                .is_some_and(|own| own.transport.is_some())
            {
                DefinedBy::Project
            } else {
                DefinedBy::Settings
            },
            settings_enabled: server.enabled,
            enabled: effective.get(&name).is_some_and(|server| server.enabled),
            name,
        })
        .collect();
    mcp_servers.sort_by(|a, b| a.name.cmp(&b.name));

    let disabled = project_skills(settings, project);
    let chat_disabled = chat_skills(disabled.clone(), overrides);
    let on = |disabled: &[String], name: &str| {
        !disabled
            .iter()
            .any(|entry| entry.to_lowercase() == name.to_lowercase())
    };
    let mut skills: IndexMap<String, AgentToolsSkill> = IndexMap::new();
    for provider in providers {
        let workspace = provider.workspace_snapshots.iter().flatten();
        let found = workspace
            .filter(|snapshot| Some(snapshot.cwd.as_str()) == folder)
            .map(|snapshot| &snapshot.skills)
            .next()
            .unwrap_or(&provider.skills);
        for skill in found.iter().filter(|skill| skill.enabled) {
            let entry =
                skills
                    .entry(skill.name.to_lowercase())
                    .or_insert_with(|| AgentToolsSkill {
                        name: skill.name.clone(),
                        description: skill.description.clone(),
                        providers: Vec::new(),
                        settings_enabled: on(&disabled, &skill.name),
                        enabled: on(&chat_disabled, &skill.name),
                    });
            if !entry.providers.contains(&provider.instance_id) {
                entry.providers.push(provider.instance_id.clone());
            }
        }
    }
    let mut skills: Vec<_> = skills.into_values().collect();
    skills.sort_by_cached_key(|skill| skill.name.to_lowercase());
    AgentToolsList {
        mcp_servers,
        skills,
    }
}
