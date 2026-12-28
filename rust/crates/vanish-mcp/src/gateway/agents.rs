//! The MCP servers in the configuration files of Codex and Antigravity, which the settings offer to
//! take over. The files are only read, and written-out values stay behind: the user enters them
//! again.

use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

use futures_util::StreamExt as _;
use futures_util::stream;
use regex::Regex;
use serde_json::{Map, Value, json};
use vanish_contracts::{
    AgentMcpServer, AgentMcpServerSource, AgentMcpServers, McpServerTransport, lit,
};

use super::methods::AT_ONCE;
use crate::Mcp;
use crate::host::{AgentConfig, ConfigFormat};

/// Only a plain reference, alone or after the kind of token: a default or other text beside it can
/// be the secret itself.
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(?:Bearer|Basic|Token) )?\$\{(?:env:)?[A-Za-z_][A-Za-z0-9_]*\}$")
        .unwrap_or_else(|_| unreachable!())
});

const JSON_KEYS: [&str; 10] = [
    "type",
    "command",
    "args",
    "env",
    "url",
    "serverUrl",
    "httpUrl",
    "headers",
    "disabled",
    "enabled",
];
const CODEX_KEYS: [&str; 9] = [
    "command",
    "args",
    "env",
    "env_vars",
    "url",
    "bearer_token_env_var",
    "http_headers",
    "env_http_headers",
    "enabled",
];

/// A server as one file has it.
struct Found {
    name: String,
    transport: Option<McpServerTransport>,
    values_to_enter: Vec<String>,
    dropped: Vec<String>,
    disabled: bool,
}

/// Names and values for a server, the first of each name.
struct Variables<'a> {
    found: Vec<Value>,
    seen: HashSet<String>,
    to_enter: &'a mut Vec<String>,
    headers: bool,
}

impl<'a> Variables<'a> {
    fn of(headers: bool, to_enter: &'a mut Vec<String>) -> Self {
        Self {
            found: Vec::new(),
            seen: HashSet::new(),
            to_enter,
            headers,
        }
    }

    fn is_new(&mut self, name: &str) -> bool {
        let key = if self.headers {
            name.to_lowercase()
        } else {
            name.to_owned()
        };
        !name.is_empty() && self.seen.insert(key)
    }

    /// Values as the file has them.
    fn written(&mut self, record: Option<&Value>) {
        for (name, value) in record.and_then(Value::as_object).into_iter().flatten() {
            let (name, Some(value)) = (name.trim(), value.as_str()) else {
                continue;
            };
            if !self.is_new(name) {
                continue;
            }
            let plain = value.is_empty() || REFERENCE.is_match(value);
            if !plain {
                self.to_enter.push(if self.headers {
                    format!("{name} header")
                } else {
                    name.to_owned()
                });
            }
            let value = if plain { value } else { "" };
            self.found
                .push(json!({ "name": name, "value": value, "sensitive": !plain }));
        }
    }

    fn reference(&mut self, name: &str, value: String) {
        if self.is_new(name) {
            self.found
                .push(json!({ "name": name, "value": value, "sensitive": false }));
        }
    }
}

fn text<'a>(entry: &'a Map<String, Value>, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|name| entry.get(*name)?.as_str())
}

fn stdio(entry: &Map<String, Value>, command: &str, env: &[Value]) -> Value {
    let args = entry.get("args").and_then(Value::as_array);
    let args: Vec<&str> = args
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    json!({ "type": "stdio", "command": command, "args": args, "env": env })
}

fn dropped(entry: &Map<String, Value>, known: &[&str]) -> Vec<String> {
    let names = entry.keys().filter(|name| !known.contains(&name.as_str()));
    names.cloned().collect()
}

/// A server of the common `mcpServers` shape. One over SSE, which Vanish cannot offer, has no
/// transport.
fn of_json(name: &str, entry: &Map<String, Value>) -> Option<Found> {
    let mut values_to_enter = Vec::new();
    let transport = if let Some(command) = text(entry, &["command"]) {
        let mut env = Variables::of(false, &mut values_to_enter);
        env.written(entry.get("env"));
        Some(stdio(entry, command, &env.found))
    } else {
        let url = text(entry, &["url", "serverUrl", "httpUrl"])?;
        match text(entry, &["type"]) {
            Some("sse") => None,
            Some("ws") => return None,
            _ => {
                let mut headers = Variables::of(true, &mut values_to_enter);
                headers.written(entry.get("headers"));
                Some(json!({ "type": "http", "url": url, "headers": headers.found }))
            }
        }
    };
    Some(Found {
        name: name.to_owned(),
        transport: match transport {
            Some(transport) => Some(serde_json::from_value(transport).ok()?),
            None => None,
        },
        values_to_enter,
        dropped: dropped(entry, &JSON_KEYS),
        disabled: match entry.get("enabled") {
            Some(enabled) => enabled == false,
            None => entry
                .get("disabled")
                .is_some_and(|disabled| disabled == true),
        },
    })
}

fn of_codex(name: &str, entry: &Map<String, Value>) -> Option<Found> {
    let mut values_to_enter = Vec::new();
    let transport = if let Some(command) = text(entry, &["command"]) {
        let mut env = Variables::of(false, &mut values_to_enter);
        env.written(entry.get("env"));
        // Codex leaves out those that are not set; with an empty default Vanish does too.
        let passed = entry.get("env_vars").and_then(Value::as_array);
        for variable in passed.into_iter().flatten() {
            let variable = variable.as_str().or_else(|| variable.get("name")?.as_str());
            if let Some(variable) = variable.map(str::trim) {
                env.reference(variable, format!("${{{variable}:-}}"));
            }
        }
        stdio(entry, command, &env.found)
    } else {
        let url = text(entry, &["url"])?;
        let mut headers = Variables::of(true, &mut values_to_enter);
        headers.written(entry.get("http_headers"));
        let bearer = text(entry, &["bearer_token_env_var"]).map(str::trim);
        if let Some(bearer) = bearer.filter(|bearer| !bearer.is_empty()) {
            headers.reference("Authorization", format!("Bearer ${{{bearer}}}"));
        }
        let named = entry.get("env_http_headers").and_then(Value::as_object);
        for (header, variable) in named.into_iter().flatten() {
            let variable = variable.as_str().map(str::trim).unwrap_or_default();
            if !variable.is_empty() {
                headers.reference(header.trim(), format!("${{{variable}:-}}"));
            }
        }
        json!({ "type": "http", "url": url, "headers": headers.found })
    };
    Some(Found {
        name: name.to_owned(),
        transport: Some(serde_json::from_value(transport).ok()?),
        values_to_enter,
        dropped: dropped(entry, &CODEX_KEYS),
        disabled: entry.get("enabled").is_some_and(|enabled| enabled == false),
    })
}

/// Reads one entry of a file: its name and its fields.
type Read = fn(&str, &Map<String, Value>) -> Option<Found>;

fn servers_in(content: &str, format: ConfigFormat) -> Vec<Found> {
    let file: Option<Value> = match format {
        ConfigFormat::Json => serde_json::from_str(content).ok(),
        ConfigFormat::Toml => toml::from_str(content).ok(),
    };
    let (key, read): (_, Read) = match format {
        ConfigFormat::Json => ("mcpServers", of_json),
        ConfigFormat::Toml => ("mcp_servers", of_codex),
    };
    let servers = file.as_ref().and_then(|file| file.get(key)?.as_object());
    servers
        .into_iter()
        .flatten()
        .filter_map(|(name, entry)| read(name, entry.as_object()?))
        .collect()
}

fn shown(path: &Path, home: &Path) -> String {
    path.strip_prefix(home).map_or_else(
        |_| path.to_string_lossy().into_owned(),
        |rest| Path::new("~").join(rest).to_string_lossy().into_owned(),
    )
}

/// The same server in several files is listed once, with all of them. A file that is missing or
/// that its own program could not read has none.
fn collect(files: &[AgentConfig], home: &Path) -> Vec<AgentMcpServer> {
    let mut servers: Vec<AgentMcpServer> = Vec::new();
    for config in files {
        let mut named = HashSet::new();
        let found = config.paths.iter().flat_map(|path| {
            let content = std::fs::read_to_string(path).unwrap_or_default();
            let servers = servers_in(&content, config.format).into_iter();
            servers.map(move |found| (path, found))
        });
        for (path, found) in found.filter(|(_, found)| named.insert(found.name.clone())) {
            let source = AgentMcpServerSource {
                agent: config.agent.to_owned(),
                driver: config.driver.clone(),
                file: shown(path, home),
                project: None,
                disabled: found.disabled.then_some(true),
            };
            let same = servers
                .iter_mut()
                .find(|own| own.name == found.name && own.transport == found.transport);
            if let Some(same) = same {
                same.sources.push(source);
                for name in found.dropped {
                    if !same.dropped.contains(&name) {
                        same.dropped.push(name);
                    }
                }
                continue;
            }
            servers.push(AgentMcpServer {
                name: found.name,
                unsupported: found.transport.is_none().then_some(lit::Sse),
                transport: found.transport,
                values_to_enter: found.values_to_enter,
                dropped: found.dropped,
                sources: vec![source],
                icon: None,
            });
        }
    }
    servers
}

impl Mcp {
    /// The servers in the agents' own configuration files (`tools.agentMcpServers`).
    pub async fn agent_mcp_servers(&self) -> AgentMcpServers {
        let (files, home) = self.host.agent_configs();
        let servers = tokio::task::spawn_blocking(move || collect(&files, &home));
        let servers = servers.await.unwrap_or_default();
        let gateway = &self.gateway;
        let servers = stream::iter(servers)
            .map(async |mut server| {
                if let Some(McpServerTransport::Http(http)) = &server.transport {
                    server.icon = gateway.favicons.of(&gateway.client, &http.url).await;
                }
                server
            })
            .buffered(AT_ONCE)
            .collect()
            .await;
        AgentMcpServers { servers }
    }
}

#[cfg(test)]
mod tests {
    use vanish_contracts::ProviderDriverKind;

    use super::*;

    const CODEX: &str = r#"
model = "gpt"
[mcp_servers.tickets]
url = "https://tickets.example/mcp"
bearer_token_env_var = "TICKETS"
http_headers = { "X-Key" = "very-secret", "X-Ref" = "${KEY}", "x-key" = "again" }
tool_timeout_sec = 5
[mcp_servers.files]
command = "files"
args = ["--root", "."]
env = { TOKEN = "very-secret" }
env_vars = ["TOKEN", "HOME", { name = "LANG" }]
enabled = false
[mcp_servers.broken]
startup = 1
"#;

    const JSON: &str = r#"{ "mcpServers": {
        "files": { "command": "files", "args": ["--root", "."], "env": { "TOKEN": "${T:-very-secret}" } },
        "old": { "type": "sse", "url": "https://old.example/sse" },
        "socket": { "type": "ws", "url": "wss://ws.example" }
    } }"#;

    #[test]
    fn servers_come_without_their_secrets() {
        let folder = tempfile::tempdir().unwrap();
        let config = |name: &str, content: &str, format, driver: &str| {
            let path = folder.path().join(name);
            std::fs::write(&path, content).unwrap();
            AgentConfig {
                agent: "Agent",
                driver: ProviderDriverKind::new(driver).unwrap(),
                paths: vec![path],
                format,
            }
        };
        let missing = AgentConfig {
            paths: vec![folder.path().join("missing")],
            ..config("a.toml", CODEX, ConfigFormat::Toml, "codex")
        };
        let files = [
            config("a.toml", CODEX, ConfigFormat::Toml, "codex"),
            config("b.toml", CODEX, ConfigFormat::Toml, "codex"),
            config("c.json", JSON, ConfigFormat::Json, "antigravity"),
            missing,
        ];
        let servers = serde_json::to_value(collect(&files, folder.path())).unwrap();
        assert!(!servers.to_string().contains("very-secret"));
        let names = |servers: &Value| -> Vec<String> {
            let servers = servers.as_array().unwrap().iter();
            servers
                .map(|own| own["name"].as_str().unwrap().to_owned())
                .collect()
        };
        let mut found = names(&servers);
        found.sort();
        assert_eq!(found, ["files", "files", "old", "tickets"]);
        let one = |name: &str| {
            let mut all = servers.as_array().unwrap().iter();
            all.find(|own| own["name"] == name).unwrap()
        };
        let tickets = one("tickets");
        assert_eq!(tickets["sources"].as_array().unwrap().len(), 2);
        assert_eq!(tickets["dropped"], json!(["tool_timeout_sec"]));
        assert_eq!(tickets["valuesToEnter"], json!(["X-Key header"]));
        let headers = &tickets["transport"]["headers"];
        let headers: Vec<(&str, &str)> = headers
            .as_array()
            .unwrap()
            .iter()
            .map(|own| {
                (
                    own["name"].as_str().unwrap(),
                    own["value"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(headers.len(), 3);
        assert!(headers.contains(&("X-Ref", "${KEY}")));
        assert!(headers.contains(&("Authorization", "Bearer ${TICKETS}")));
        let files = one("files");
        assert_eq!(files["sources"][0]["disabled"], true);
        let env = files["transport"]["env"].as_array().unwrap();
        let env: Vec<&str> = env
            .iter()
            .map(|own| own["value"].as_str().unwrap())
            .collect();
        assert_eq!(env, ["", "${HOME:-}", "${LANG:-}"]);
        assert_eq!(one("old")["unsupported"], "sse");
    }

    #[test]
    fn an_older_place_adds_only_what_the_newer_one_does_not_name() {
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, servers: Value| {
            let path = folder.path().join(name);
            std::fs::write(&path, json!({ "mcpServers": servers }).to_string()).unwrap();
            path
        };
        let new =
            json!({ "docs": { "url": "https://new.example/mcp" }, "same": { "command": "s" } });
        let old = json!({
            "docs": { "url": "https://old.example/mcp" },
            "same": { "command": "s" },
            "left": { "command": "left" },
        });
        let config = AgentConfig {
            agent: "Agent",
            driver: ProviderDriverKind::new("antigravity").unwrap(),
            paths: vec![write("new.json", new), write("old.json", old)],
            format: ConfigFormat::Json,
        };
        let servers = serde_json::to_value(collect(&[config], folder.path())).unwrap();
        let files = |server: &Value| -> Vec<String> {
            let sources = server["sources"].as_array().unwrap().iter();
            let files = sources.map(|own| own["file"].as_str().unwrap().replace('\\', "/"));
            files.collect()
        };
        let servers = servers.as_array().unwrap().iter();
        let found: Vec<_> = servers
            .map(|own| (own["name"].as_str().unwrap(), files(own)))
            .collect();
        let at = |file: &str| vec![format!("~/{file}")];
        assert_eq!(
            found,
            [
                ("docs", at("new.json")),
                ("same", at("new.json")),
                ("left", at("old.json"))
            ]
        );
    }
}
