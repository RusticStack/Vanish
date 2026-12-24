//! What a thread is loaded with besides what `vanish-codex` adds itself
//! (`codexThreadRuntimeParams`): Vanish's MCP server, the user's servers and skill switches and
//! the variables of the thread's commands.

use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex, PoisonError};

use regex::Regex;
use serde_json::{Map, Value, json};
use vanish_contracts::{McpServerTransport, McpServerVariable};

use super::{MCP_SERVER_ENV, THREAD_ENV};
use crate::model::RuntimePolicy;
use crate::sessions::mcp::{BRIDGE_ARGUMENTS, DIRECT, McpServer, McpSession, Reach};

/// `request_secret` can wait an hour; Codex's MCP timeout stays above that.
const VANISH_TOOL_TIMEOUT_SECS: u64 = 65 * 60;
pub(super) const VANISH_SERVER: &str = "vanish";
/// Holds the Vanish tools Codex must call directly, never from Code Mode.
pub(super) const VANISH_DIRECT_SERVER: &str = "vanish-direct";
const DIRECT_ONLY_TOOLS: [&str; 2] = ["vanish_thread_wait", "delegate_task"];
const DIRECT_TOOLS_HEADER: &str = "x-vanish-direct-tools";

/// A package runner that starts the Playwright or Chrome DevTools MCP server itself, one
/// argument per line.
static BROWSER_START: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"^(?:.*[\\/])?(?:npx|bunx|(?:pnpm|yarn)\ndlx|npm\nexec)\n(?:(?:-y|--yes|-q|--quiet|--bun|--)\n)*(?:@playwright/mcp|chrome-devtools-mcp)(?:@[\w.^~-]+)?(?:\n|$)",
    )
    .ok()
});

/// Such a server never reads the thread id, and an id in its variables would hide the tool
/// list Codex saved for it from every other thread.
fn is_browser_server<'a>(command: &'a str, args: impl Iterator<Item = &'a str>) -> bool {
    let command = command
        .strip_suffix(".cmd")
        .or_else(|| command.strip_suffix(".exe"))
        .unwrap_or(command);
    let line = std::iter::once(command)
        .chain(args)
        .collect::<Vec<_>>()
        .join("\n");
    BROWSER_START
        .as_ref()
        .is_some_and(|pattern| pattern.is_match(&line))
}

/// One number per thread, never given twice.
static BROWSER_THREADS: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Mutex::default);

/// Keeps a browser server private to its thread: each thread adds its number in microseconds
/// to the start limit, so Codex shares no server between them.
fn own_start_limit(thread_id: &str, seconds: f64) -> f64 {
    let mut threads = BROWSER_THREADS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let next = threads.len() + 1;
    let number = *threads.entry(thread_id.to_owned()).or_insert(next);
    seconds + number as f64 / 1e6
}

const DEFAULT_START_LIMIT_SECS: f64 = 30.0;

/// The MCP servers the user's Codex config defines.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct ServerNames {
    /// The stdio servers, which Codex starts per thread.
    stdio: Vec<String>,
    /// The browser servers, with the start limit their config sets.
    browsers: BTreeMap<String, Option<f64>>,
    /// Every server a per-name override can reach.
    all: Vec<String>,
    /// The config was read and sets no `model_auto_compact_token_limit`.
    pub default_compact_limit: bool,
}

impl ServerNames {
    /// From the `config` of `config/read`.
    pub(super) fn read(config: &Value) -> Self {
        let mut names = Self {
            default_compact_limit: config["model_auto_compact_token_limit"].is_null(),
            ..Self::default()
        };
        // Codex splits config override keys on every dot.
        let servers = config["mcp_servers"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(name, server)| !name.contains('.') && server.is_object());
        for (name, server) in servers {
            names.all.push(name.clone());
            let Some(command) = server["command"].as_str() else {
                continue;
            };
            names.stdio.push(name.clone());
            let args = server["args"].as_array();
            let browser = args.is_some_and(|args| {
                is_browser_server(command, args.iter().filter_map(Value::as_str))
            });
            if browser {
                let limit = server["startup_timeout_sec"].as_f64().or_else(|| {
                    server["startup_timeout_ms"]
                        .as_f64()
                        .map(|ms| ms / 1000.0)
                        .filter(|secs| *secs != 0.0)
                });
                names.browsers.insert(name.clone(), limit);
            }
        }
        names
    }

    /// Every server a per-name override can reach.
    pub(super) fn all(&self) -> &[String] {
        &self.all
    }

    /// Whether the user's config defines a server by this name.
    pub(super) fn defines(&self, name: &str) -> bool {
        self.all.iter().any(|known| known == name)
    }
}

fn own_server(mcp: &McpSession, direct: bool) -> Value {
    match &mcp.reach {
        Reach::Http(url) => {
            let mut headers = Map::new();
            headers.insert(
                "Authorization".to_owned(),
                mcp.authorization.expose().as_str().into(),
            );
            for (name, value) in &mcp.headers {
                headers.insert(name.clone(), value.as_str().into());
            }
            if direct {
                headers.insert(DIRECT_TOOLS_HEADER.to_owned(), "1".into());
            }
            json!({
                "url": url,
                "tool_timeout_sec": VANISH_TOOL_TIMEOUT_SECS,
                "http_headers": headers,
            })
        }
        Reach::Bridge { program, socket } => {
            let environment = mcp.bridge_environment(socket, direct.then_some(DIRECT));
            json!({
                "command": program,
                "args": BRIDGE_ARGUMENTS,
                "tool_timeout_sec": VANISH_TOOL_TIMEOUT_SECS,
                "env": environment
                    .into_iter()
                    .map(|(name, value)| (name.to_owned(), value.into()))
                    .collect::<Map<String, Value>>(),
            })
        }
    }
}

/// The `config` overrides of one thread.
pub(super) fn thread_config(
    thread_id: Option<&str>,
    mcp: Option<&McpSession>,
    names: &ServerNames,
    policy: Option<&RuntimePolicy>,
) -> Map<String, Value> {
    let mut servers = Map::new();
    if let Some(mcp) = mcp {
        // Only Vanish's servers are set whole, so servers from launch arguments survive.
        for server in &mcp.servers {
            servers.insert(
                format!("mcp_servers.{}", server.name),
                user_server(server, thread_id),
            );
        }
        let mut plain = own_server(mcp, false);
        plain["disabled_tools"] = json!(DIRECT_ONLY_TOOLS);
        servers.insert(format!("mcp_servers.{VANISH_SERVER}"), plain);
        // Code Mode runs a blocking wait as a nested call that the model keeps polling; a
        // second, direct-only registration makes it a plain tool call.
        let mut direct = own_server(mcp, true);
        direct["enabled_tools"] = json!(DIRECT_ONLY_TOOLS);
        direct["omit_tools_from"] = json!(["code_mode", "deferred"]);
        servers.insert(format!("mcp_servers.{VANISH_DIRECT_SERVER}"), direct);
    }

    let mut config = Map::new();
    if let Some(thread_id) = thread_id {
        // One app-server serves many threads, so the id goes in per-thread shell config.
        config.insert(
            format!("shell_environment_policy.set.{THREAD_ENV}"),
            thread_id.into(),
        );
        for (name, value) in policy.into_iter().flat_map(|policy| &policy.environment) {
            config.insert(
                format!("shell_environment_policy.set.{name}"),
                value.expose().as_str().into(),
            );
        }
        // Codex starts stdio MCP servers per thread, outside the shell policy.
        for name in &names.stdio {
            if servers.contains_key(&format!("mcp_servers.{name}")) {
                continue;
            }
            match names.browsers.get(name) {
                Some(limit) => config.insert(
                    format!("mcp_servers.{name}.startup_timeout_sec"),
                    own_start_limit(thread_id, limit.unwrap_or(DEFAULT_START_LIMIT_SECS)).into(),
                ),
                None => config.insert(
                    format!("mcp_servers.{name}.env.{THREAD_ENV}"),
                    thread_id.into(),
                ),
            };
            config.insert(
                format!("mcp_servers.{name}.env.{MCP_SERVER_ENV}"),
                "1".into(),
            );
        }
    }
    let Some(mcp) = mcp else {
        return config;
    };
    // A partial entry for a server Codex has no definition of fails the thread.
    let disabled: Vec<String> = mcp
        .disabled_agent_servers
        .iter()
        .filter(|name| names.defines(name) && !servers.contains_key(&format!("mcp_servers.{name}")))
        .map(|name| format!("mcp_servers.{name}.enabled"))
        .collect();
    config.extend(servers);
    config.extend(disabled.into_iter().map(|key| (key, false.into())));
    // Thread config is Codex's session-flags layer; a later name rule wins.
    if !mcp.disabled_skills.is_empty() {
        let skills: Vec<Value> = mcp
            .disabled_skills
            .iter()
            .map(|name| json!({ "name": name, "enabled": false }))
            .collect();
        config.insert("skills".to_owned(), json!({ "config": skills }));
    }
    config
}

/// A redacted value that was never filled in is dropped.
fn unmaterialized(variable: &McpServerVariable) -> bool {
    variable.value_redacted == Some(true) && variable.value.is_empty()
}

fn user_server(server: &McpServer, thread_id: Option<&str>) -> Value {
    match &server.transport {
        McpServerTransport::Stdio(stdio) => {
            let browser = is_browser_server(&stdio.command, stdio.args.iter().map(String::as_str));
            let mut env: Map<String, Value> = stdio
                .env
                .iter()
                // A redacted value that never materialized is dropped.
                .filter(|variable| !unmaterialized(variable))
                .map(|variable| (variable.name.clone(), variable.value.clone().into()))
                .collect();
            let mut entry = json!({ "command": stdio.command, "args": stdio.args });
            if let Some(thread_id) = thread_id {
                if !browser {
                    env.insert(THREAD_ENV.to_owned(), thread_id.into());
                }
                env.insert(MCP_SERVER_ENV.to_owned(), "1".into());
                if browser {
                    entry["startup_timeout_sec"] =
                        own_start_limit(thread_id, DEFAULT_START_LIMIT_SECS).into();
                }
            }
            entry["env"] = env.into();
            entry
        }
        McpServerTransport::Http(http) => {
            let headers: Map<String, Value> = http
                .headers
                .iter()
                .filter(|variable| !unmaterialized(variable))
                .map(|variable| (variable.name.clone(), variable.value.clone().into()))
                .collect();
            let mut entry = json!({ "url": http.url, "http_headers": headers });
            if let Some(oauth) = &http.oauth {
                let mut client = json!({ "client_id": oauth.client_id });
                if let Some(secret) = oauth
                    .client_secret
                    .as_ref()
                    .filter(|secret| !secret.value.is_empty())
                {
                    client["client_secret"] = secret.value.clone().into();
                }
                entry["oauth"] = client;
            }
            entry
        }
    }
}
