//! This server: its load, its preferences and the MCP servers the user added
//! (`toolkits/environment`).

use std::sync::Arc;

use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use vanish_contracts::{
    McpServerTransport, McpServerVariable, ProjectId, ServerSettings, ServerSettingsPatch,
};

use super::Answer;
use crate::caller::Call;
use crate::error::{Failure, ToolError};
use crate::text::prefix;

const INSTRUCTIONS: usize = 4000;

/// A value of an MCP server: plain, saved by `request_secret`, or the one that is stored.
#[derive(Deserialize)]
#[serde(untagged)]
enum Given {
    Plain(String),
    Secret {
        #[serde(rename = "secretRef")]
        name: String,
        prefix: Option<String>,
    },
    Stored {},
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SignInInput {
    client_id: String,
    client_secret: Option<Given>,
}

#[derive(Deserialize)]
struct ServerInput {
    enabled: Option<bool>,
    command: Option<String>,
    args: Option<Vec<String>>,
    env: Option<IndexMap<String, Given>>,
    url: Option<String>,
    headers: Option<IndexMap<String, Given>>,
    oauth: Option<SignInInput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ReadServersInput {
    project_id: Option<ProjectId>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UpdateServerInput {
    project_id: Option<ProjectId>,
    name: String,
    /// `None` removes it.
    server: Option<ServerInput>,
}

fn preferences(settings: &ServerSettings) -> Value {
    let style = &settings.source_control_writing_style;
    let instructions = prefix(&style.custom_instructions, INSTRUCTIONS);
    let mut shown = Map::new();
    let mut show = |name: &str, value: Value| shown.insert(name.to_owned(), value);
    show("environmentName", json!(settings.environment_name));
    if let Some(mode) = settings.default_thread_env_mode {
        show("defaultThreadEnvMode", json!(mode));
    }
    show(
        "newWorktreesStartFromOrigin",
        json!(settings.new_worktrees_start_from_origin),
    );
    show(
        "enableProviderUpdateChecks",
        json!(settings.enable_provider_update_checks),
    );
    show(
        "backgroundActivity",
        json!({ "profile": settings.background_activity.profile }),
    );
    show(
        "sourceControlWritingStyle",
        json!({
            "mode": style.mode,
            "followChangeRequestTemplates": style.follow_change_request_templates,
            "customInstructions": instructions,
            "truncated": instructions.len() < style.custom_instructions.len(),
        }),
    );
    Value::Object(shown)
}

/// A secret is never shown, only whether there is one.
fn value_shown(value: &str, sensitive: bool) -> Value {
    if sensitive {
        json!({ "stored": !value.is_empty() })
    } else {
        json!(value)
    }
}

fn server_shown(enabled: bool, transport: Option<&McpServerTransport>) -> Value {
    let values = |all: &[McpServerVariable]| -> Map<String, Value> {
        all.iter()
            .map(|one| (one.name.clone(), value_shown(&one.value, one.sensitive)))
            .collect()
    };
    match transport {
        None => json!({ "enabled": enabled }),
        Some(McpServerTransport::Stdio(stdio)) => json!({
            "enabled": enabled,
            "command": stdio.command,
            "args": stdio.args,
            "env": values(&stdio.env),
        }),
        Some(McpServerTransport::Http(http)) => {
            let mut shown = json!({
                "enabled": enabled,
                "url": http.url,
                "headers": values(&http.headers),
            });
            if let Some(oauth) = &http.oauth {
                shown["oauth"] = json!({ "clientId": oauth.client_id });
                if let Some(secret) = &oauth.client_secret {
                    shown["oauth"]["clientSecret"] = value_shown(&secret.value, secret.sensitive);
                }
            }
            shown
        }
    }
}

fn servers_shown(settings: &ServerSettings, project: Option<&ProjectId>) -> Value {
    let servers: Map<String, Value> = match project {
        None => settings
            .mcp_servers
            .iter()
            .map(|(name, one)| {
                (
                    name.clone(),
                    server_shown(one.enabled, Some(&one.transport)),
                )
            })
            .collect(),
        Some(project) => settings
            .project_settings_overrides
            .get(project)
            .and_then(|own| own.mcp_servers.as_ref())
            .into_iter()
            .flatten()
            .map(|(name, one)| {
                (
                    name.clone(),
                    server_shown(one.enabled, one.transport.as_ref()),
                )
            })
            .collect(),
    };
    json!({ "servers": servers })
}

#[allow(clippy::cast_precision_loss)]
fn gigabytes(bytes: u64) -> f64 {
    (bytes as f64 / 1e9 * 10.0).round() / 10.0
}

fn is_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_-".contains(&byte))
}

fn is_stored(all: &[McpServerVariable], name: &str) -> bool {
    all.iter()
        .any(|one| one.name == name && one.sensitive && !one.value.is_empty())
}

impl Call<'_> {
    fn settings(&self) -> Result<Arc<ServerSettings>, Failure> {
        let settings = self.mcp.settings.get();
        settings.map_err(|error| Failure::internal(&error))
    }

    pub(super) async fn read_environment(&self) -> Answer {
        self.reads().await?;
        let host = &self.mcp.host;
        let settings = self.settings()?;
        let (environment, (load, pressure)) = tokio::join!(host.environment(), host.machine());
        Ok(json!({
            "environmentId": environment.environment_id,
            "label": environment.label,
            "serverVersion": environment.server_version,
            "platform": environment.platform,
            "preferences": preferences(&settings),
            "machine": {
                "pressure": {
                    "memory": pressure.memory,
                    "cpu": pressure.cpu,
                    "io": pressure.io,
                    "disk": pressure.disk,
                },
                "cpuCount": load.cpu_count,
                "cpuUsedPercent": load.cpu_utilization.map(|used| whole(used * 100.0)),
                "memoryAvailableGb": number(gigabytes(load.available_memory_bytes)),
                "memoryTotalGb": number(gigabytes(load.total_memory_bytes)),
                "diskFreeGb": load.disk_free_bytes.flatten().map(|free| number(gigabytes(free))),
            },
        }))
    }

    pub(super) async fn update_preferences(&self, patch: ServerSettingsPatch) -> Answer {
        self.acts_on_environment().await?;
        let settings = Arc::clone(&self.mcp.settings);
        let saved = super::blocking(move || settings.update(&patch)).await?;
        Ok(preferences(
            &*saved.map_err(|error| Failure::internal(&error))?,
        ))
    }

    pub(super) async fn read_servers(&self, input: ReadServersInput) -> Answer {
        self.reads().await?;
        if let Some(project) = &input.project_id {
            self.known_project(project).await?;
        }
        Ok(servers_shown(&*self.settings()?, input.project_id.as_ref()))
    }

    async fn variable(
        &self,
        name: &str,
        value: Given,
        own: Option<&ProjectId>,
    ) -> Result<Value, Failure> {
        let mut variable = self.value(value, own).await?;
        variable["name"] = json!(name);
        Ok(variable)
    }

    async fn value(&self, value: Given, own: Option<&ProjectId>) -> Result<Value, Failure> {
        Ok(match value {
            Given::Plain(value) => json!({ "value": value, "sensitive": false }),
            Given::Stored {} => json!({ "value": "", "sensitive": true, "valueRedacted": true }),
            Given::Secret { name, prefix } => {
                let own = own.ok_or_else(|| {
                    Failure::invalid(
                        "A saved secret is for the project of the thread that asked for it. This MCP client is not running inside a Vanish thread.",
                    )
                })?;
                let secret = self.mcp.host.take_secret(own, &name).await;
                let secret = secret.map_err(|error| Failure::invalid(error.0))?;
                let value = format!("{}{secret}", prefix.unwrap_or_default());
                json!({ "value": value, "sensitive": true })
            }
        })
    }

    async fn server_config(
        &self,
        server: ServerInput,
        existing: Option<&McpServerTransport>,
        own: Option<&ProjectId>,
    ) -> Result<Value, Failure> {
        let invalid = |why: &str| Err(Failure::invalid(why));
        if server.command.is_none() == server.url.is_none() {
            return invalid("Give either `command` or `url`.");
        }
        let local = server.command.is_some();
        if local && server.headers.is_some() {
            return invalid("`headers` go with `url`.");
        }
        if !local && (server.args.is_some() || server.env.is_some()) {
            return invalid("`args` and `env` go with `command`.");
        }
        if local && server.oauth.is_some() {
            return invalid("`oauth` goes with `url`.");
        }
        let entries = if local { server.env } else { server.headers }.unwrap_or_default();
        // A key is stored for one kind of server and does not go over to the other.
        let stored: &[McpServerVariable] = match existing {
            Some(McpServerTransport::Stdio(stdio)) if local => &stdio.env,
            Some(McpServerTransport::Http(http)) if !local => &http.headers,
            _ => &[],
        };
        // Before any secret is taken: each one is good for a single save.
        for (name, value) in &entries {
            if matches!(value, Given::Stored {}) && !is_stored(stored, name) {
                return invalid(&format!("No secret is stored for {name}."));
            }
        }
        let held = match existing {
            Some(McpServerTransport::Http(http)) => http
                .oauth
                .as_ref()
                .and_then(|oauth| oauth.client_secret.as_ref())
                .is_some_and(|secret| secret.sensitive && !secret.value.is_empty()),
            _ => false,
        };
        let client_secret = server
            .oauth
            .as_ref()
            .and_then(|oauth| oauth.client_secret.as_ref());
        if matches!(client_secret, Some(Given::Stored {})) && !held {
            return invalid("No OAuth client secret is stored for this server.");
        }
        let mut variables = Vec::with_capacity(entries.len());
        for (name, value) in entries {
            variables.push(self.variable(&name, value, own).await?);
        }
        let transport = if local {
            json!({
                "type": "stdio",
                "command": server.command,
                "args": server.args.unwrap_or_default(),
                "env": variables,
            })
        } else {
            let mut transport = json!({
                "type": "http",
                "url": server.url,
                "headers": variables,
            });
            if let Some(oauth) = server.oauth {
                transport["oauth"] = json!({ "clientId": oauth.client_id });
                if let Some(secret) = oauth.client_secret {
                    transport["oauth"]["clientSecret"] = self.value(secret, own).await?;
                }
            }
            transport
        };
        Ok(json!({ "enabled": server.enabled.unwrap_or(true), "transport": transport }))
    }

    pub(super) async fn update_server(&self, input: UpdateServerInput) -> Answer {
        let UpdateServerInput {
            project_id,
            name,
            server,
        } = input;
        if !is_name(&name) {
            return Err(ToolError::Arguments(format!(
                "Invalid parameters for tool '{}': Expected a string matching the RegExp ^[a-z][a-z0-9_-]*$\n  at [\"name\"]",
                self.tool.name
            )));
        }
        let caller = self.acts_on_environment().await?;
        let own = caller.project_id();
        let current = self.settings()?;
        let settings = Arc::clone(&self.mcp.settings);
        let inherited = current.mcp_servers.get(&name);
        let failed = |error| Failure::internal(&error);
        let Some(project) = project_id else {
            let config = match server {
                Some(server) => {
                    let existing = inherited.map(|server| &server.transport);
                    self.server_config(server, existing, own).await?
                }
                None => Value::Null,
            };
            let mut servers = Map::new();
            servers.insert(name, config);
            let patch: ServerSettingsPatch =
                serde_json::from_value(json!({ "mcpServers": servers }))
                    .map_err(|error| Failure::invalid(error.to_string()))?;
            let saved = super::blocking(move || settings.update(&patch).map_err(failed)).await??;
            return Ok(servers_shown(&saved, None));
        };
        self.known_project(&project).await?;
        let entry = match server {
            None => None,
            Some(server) if server.command.is_some() || server.url.is_some() => {
                let existing = current
                    .project_settings_overrides
                    .get(&project)
                    .and_then(|own| own.mcp_servers.as_ref()?.get(&name)?.transport.as_ref());
                Some(self.server_config(server, existing, own).await?)
            }
            Some(server) => {
                if server.args.is_some() || server.env.is_some() || server.headers.is_some() {
                    return Err(Failure::invalid(
                        "Give `command` or `url`, or only `enabled` to switch the environment's.",
                    )
                    .into());
                }
                if inherited.is_none() {
                    return Err(Failure::invalid(
                        "The environment has no server by that name to switch.",
                    )
                    .into());
                }
                Some(json!({ "enabled": server.enabled.unwrap_or(true) }))
            }
        };
        let of = project.clone();
        let saved = super::blocking(move || {
            settings
                .update_project_mcp_server(of.as_str(), &name, entry)
                .map_err(failed)
        })
        .await??;
        Ok(servers_shown(&saved, Some(&project)))
    }
}

/// A whole number without a fraction, as JavaScript writes it.
fn number(value: f64) -> Value {
    if value.fract() == 0.0 {
        whole(value)
    } else {
        json!(value)
    }
}

#[allow(clippy::cast_possible_truncation)]
fn whole(value: f64) -> Value {
    json!(value.round() as i64)
}
