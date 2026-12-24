//! MCP servers: the rows and words of their settings page, the form for one of them, and what is
//! sent to change them. The value of a secret never goes towards the screen: a [`Draft`] only says
//! that one is saved, and an empty field then keeps it.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::net::Ipv6Addr;

use indexmap::IndexMap;
use serde_json::json;
use vanish_contracts::{
    AgentMcpServer, AgentMcpServerSource, ClientServerSettingsPatch,
    ClientServerSettingsPatchRemoveProjectMcpServer, ClientServerSettingsPatchSetAgentMcpServerOff,
    ClientServerSettingsPatchSetMcpServerEager, CodexMcpToolApproval, CodexMcpToolApprovalServer,
    McpGatewayServer, McpGatewayServerSignIn as SignIn, McpGatewaySignOutInput,
    McpGatewayUnavailableReason as Unavailable, McpHttpTransport, McpServerConfig, McpServerOAuth,
    McpServerOAuthClientSecret, McpServerProjectOverride, McpServerTransport as Transport,
    McpServerVariable, McpServerVariableStoredAs, McpStartupFailure,
    McpStartupFailureDefinedBy as DefinedBy, McpStartupFailureSignIn, McpStdioTransport, ProjectId,
    SecretProviderConfig, SecretProviderId, ServerProvider, ServerSettingsFullWire, lit,
};

use crate::Projects;

const LONGEST_NAME: usize = 48;
const REMOVED: &str = "This server was removed in the meantime. Add it again as a new one.";

/// The headings that the servers stand under, in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    SignedIn,
    NeedsSignIn,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Ready,
    Muted,
    Warning,
    Error,
}

/// What there is to say about a server besides its group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Note {
    pub label: &'static str,
    pub detail: &'static str,
    pub tone: Tone,
}

/// A server that agents get from Vanish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub address: String,
    pub command: bool,
    pub group: Group,
    pub note: Option<Note>,
    pub can_sign_in: bool,
    pub unreachable: bool,
    pub off: bool,
    /// Whether it starts with every Claude session; `None` where there is no such choice.
    pub eager: Option<bool>,
}

/// A server as the settings hold it.
struct Saved<'a> {
    enabled: bool,
    transport: &'a Transport,
}

fn project_servers<'a>(
    settings: &'a ServerSettingsFullWire,
    project: &str,
) -> Option<&'a IndexMap<String, McpServerProjectOverride>> {
    let own = settings.project_settings_overrides.get(project)?;
    own.mcp_servers.as_ref()
}

fn saved<'a>(
    settings: &'a ServerSettingsFullWire,
    project: Option<&str>,
    name: &str,
) -> Option<Saved<'a>> {
    let Some(project) = project else {
        let config = settings.mcp_servers.get(name)?;
        return Some(Saved {
            enabled: config.enabled,
            transport: &config.transport,
        });
    };
    let own = project_servers(settings, project)?.get(name)?;
    Some(Saved {
        enabled: own.enabled,
        // Without one the project only switches the server that all projects have.
        transport: own.transport.as_ref()?,
    })
}

/// Whether Vanish gives agents a server with this name, in all projects or in one.
fn is_given(settings: &ServerSettingsFullWire, name: &str) -> bool {
    settings.mcp_servers.contains_key(name)
        || settings
            .project_settings_overrides
            .keys()
            .any(|project| saved(settings, Some(project.as_str()), name).is_some())
}

/// Whether agents skip their own server of this name. One that Vanish gives has its own switch.
fn is_off(settings: &ServerSettingsFullWire, name: &str) -> bool {
    settings
        .disabled_agent_mcp_servers
        .iter()
        .any(|off| off == name)
        && !is_given(settings, name)
}

fn is_command(transport: &Transport) -> bool {
    matches!(transport, Transport::Stdio(_))
}

fn url(transport: &Transport) -> Option<&str> {
    match transport {
        Transport::Stdio(_) => None,
        Transport::Http(http) => Some(&http.url),
    }
}

/// The command line or the address.
fn address(transport: &Transport) -> String {
    match transport {
        Transport::Stdio(command) => {
            let mut words = vec![command.command.as_str()];
            words.extend(command.args.iter().map(String::as_str));
            words.join(" ")
        }
        Transport::Http(http) => http.url.clone(),
    }
}

fn variables(transport: &Transport) -> &[McpServerVariable] {
    match transport {
        Transport::Stdio(command) => &command.env,
        Transport::Http(http) => &http.headers,
    }
}

fn eager(settings: &ServerSettingsFullWire, name: &str, transport: &Transport) -> Option<bool> {
    (settings.mcp_gateway_enabled && is_command(transport))
        .then(|| settings.eager_mcp_servers.iter().any(|eager| eager == name))
}

fn by_name(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

/// Why a server takes no sign-in of its own. That the gateway is off is said once for all.
fn reason(server: &McpGatewayServer) -> Option<Unavailable> {
    server
        .unavailable
        .filter(|reason| *reason != Unavailable::LabsOff)
}

fn group(server: &McpGatewayServer) -> Group {
    match server.sign_in {
        SignIn::SignedIn => Group::SignedIn,
        SignIn::SignedOut if reason(server).is_none() => Group::NeedsSignIn,
        _ => Group::Other,
    }
}

/// The place inside its group.
fn rank(server: &McpGatewayServer) -> u8 {
    match (server.sign_in, reason(server)) {
        (SignIn::SignedIn | SignIn::Unreachable, None) => 0,
        (SignIn::SignedIn, Some(_)) | (_, None | Some(Unavailable::RunsLocally)) => 1,
        (_, Some(Unavailable::TurnedOff)) => 3,
        (_, Some(_)) => 2,
    }
}

fn note(server: &McpGatewayServer, transport: &Transport, project: bool) -> Option<Note> {
    let (label, detail, tone) = match (reason(server), server.sign_in) {
        (None, SignIn::SignedIn | SignIn::SignedOut) => return None,
        (Some(Unavailable::TurnedOff), SignIn::SignedIn) => (
            "Turned off",
            "Turned off in settings. Vanish still holds its sign-in.",
            Tone::Warning,
        ),
        (Some(Unavailable::RunsLocally), SignIn::SignedIn) => (
            "Local",
            "Runs on this computer. Vanish still holds its sign-in.",
            Tone::Warning,
        ),
        (Some(_), SignIn::SignedIn) => (
            "Plain HTTP",
            "Plain HTTP to another computer, so Vanish sends it no sign-in. Vanish still holds its \
             sign-in.",
            Tone::Warning,
        ),
        (Some(Unavailable::TurnedOff), _) => ("Turned off", "Turned off in settings.", Tone::Muted),
        (Some(Unavailable::RunsLocally), _) => ("Local", "Runs on this computer.", Tone::Ready),
        (Some(_), _) => (
            "Plain HTTP",
            "Plain HTTP to another computer, so Vanish sends it no sign-in.",
            Tone::Warning,
        ),
        (None, SignIn::Unreachable) if server.unreachable_reason.is_some() => (
            "Untrusted certificate",
            "Could not verify its certificate to check for a sign-in. If your own authority signed \
             it, the computer of the Vanish server has to trust that authority.",
            Tone::Error,
        ),
        (None, SignIn::Unreachable) => (
            "Unreachable",
            "Could not reach it to check for a sign-in.",
            Tone::Error,
        ),
        (None, SignIn::NoSignIn) => {
            let headers = !is_command(transport) && !variables(transport).is_empty();
            let (label, detail) = match (headers, project) {
                (true, false) => (
                    "Uses headers",
                    "Uses the headers set here. Every agent gets it.",
                ),
                (true, true) => (
                    "Uses headers",
                    "Uses the headers set here. Every agent in this project gets it.",
                ),
                (false, false) => ("No sign-in", "Needs no sign-in. Every agent gets it."),
                (false, true) => (
                    "No sign-in",
                    "Needs no sign-in. Every agent in this project gets it.",
                ),
            };
            (label, detail, Tone::Ready)
        }
    };
    Some(Note {
        label,
        detail,
        tone,
    })
}

/// The servers for all projects, or a project's own, in the order of the page. `listed` is what the
/// server found out about them; one that has left the settings since is not shown.
#[must_use]
pub fn rows(
    settings: &ServerSettingsFullWire,
    project: Option<&str>,
    listed: &[McpGatewayServer],
) -> Vec<Row> {
    let mut known: Vec<_> = listed
        .iter()
        .filter_map(|server| Some((server, saved(settings, project, &server.name)?)))
        .collect();
    known.sort_by(|(a, _), (b, _)| {
        (group(a), rank(a))
            .cmp(&(group(b), rank(b)))
            .then_with(|| by_name(&a.name, &b.name))
    });
    known
        .into_iter()
        .map(|(server, saved)| Row {
            name: server.name.clone(),
            address: address(saved.transport),
            command: is_command(saved.transport),
            group: group(server),
            note: note(server, saved.transport, project.is_some()),
            can_sign_in: server.sign_in == SignIn::SignedOut && server.unavailable.is_none(),
            unreachable: server.sign_in == SignIn::Unreachable && reason(server).is_none(),
            off: !saved.enabled,
            eager: match project {
                None => eager(settings, &server.name, saved.transport),
                Some(_) => None,
            },
        })
        .collect()
}

/// Why the sign-ins of these servers are not used while the gateway is off (`on` is false).
#[must_use]
pub fn gateway_off<'a>(
    on: bool,
    listed: impl IntoIterator<Item = &'a McpGatewayServer>,
) -> Option<&'static str> {
    if on {
        return None;
    }
    let (mut held, mut wanted) = (false, false);
    for server in listed {
        if server.unavailable == Some(Unavailable::LabsOff) {
            held |= server.sign_in == SignIn::SignedIn;
            wanted |= server.sign_in == SignIn::SignedOut;
        }
    }
    match (held, wanted) {
        (true, true) => Some("The MCP gateway is off. Turn it on in Labs to use sign-ins here."),
        (false, true) => Some("The MCP gateway is off, so you cannot sign in here."),
        (true, false) => Some("The MCP gateway is off, so agents do not use these sign-ins."),
        (false, false) => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoundState {
    New,
    Added,
    Off,
    Unsupported,
}

/// A server that agents load from their own configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    /// `None` when Vanish cannot run it.
    pub address: Option<String>,
    pub command: bool,
    /// "Claude, Codex", or "Claude · harbor-api" for one that a single project has.
    pub from: String,
    /// The files that name it, one per line.
    pub files: String,
    /// The drivers of the agents. The first names in `from` are theirs, in the same order.
    pub agents: Vec<String>,
    pub state: FoundState,
    pub eager: Option<bool>,
}

fn same_address(a: &Transport, b: &Transport) -> bool {
    match (a, b) {
        (Transport::Stdio(a), Transport::Stdio(b)) => a.command == b.command && a.args == b.args,
        (Transport::Http(a), Transport::Http(b)) => a.url == b.url,
        _ => false,
    }
}

/// Whether both have the same variables or headers. The value of a secret is typed again when a
/// server is taken over, so it cannot be compared.
fn same_variables(found: &Transport, saved: &Transport) -> bool {
    let theirs = variables(found);
    let mut left: Vec<_> = variables(saved).iter().collect();
    if left.len() != theirs.len() {
        return false;
    }
    let same_name = |a: &str, b: &str| {
        if is_command(found) {
            a == b
        } else {
            a.to_lowercase() == b.to_lowercase()
        }
    };
    // Readable values first: a secret goes with any value and could take the partner of one.
    let (secret, readable): (Vec<_>, Vec<_>) =
        theirs.iter().partition(|variable| variable.sensitive);
    readable.into_iter().chain(secret).all(|variable| {
        let partner = left.iter().position(|own| {
            same_name(&own.name, &variable.name)
                && (variable.sensitive || own.value == variable.value)
        });
        partner.map(|at| left.swap_remove(at)).is_some()
    })
}

/// Names of the servers that every session gets from Vanish itself.
fn is_reserved(name: &str) -> bool {
    CodexMcpToolApprovalServer::ALL
        .iter()
        .any(|own| own.as_str() == name)
}

/// An agent's name for a server, as Vanish takes names.
fn name_base(name: &str) -> String {
    let mut base = String::new();
    let mut replaced = false;
    for letter in name.to_lowercase().chars() {
        let fits = letter.is_ascii_alphanumeric() || matches!(letter, '_' | '-');
        if fits {
            base.push(letter);
        } else if !replaced {
            base.push('-');
        }
        replaced = !fits;
    }
    let base: String = base
        .trim_start_matches(|letter: char| !letter.is_ascii_lowercase())
        .trim_end_matches('-')
        .chars()
        .take(LONGEST_NAME)
        .collect();
    if base.is_empty() {
        "server".to_owned()
    } else {
        base
    }
}

fn numbered(base: &str, number: u32) -> String {
    let number = number.to_string();
    let kept: String = base.chars().take(LONGEST_NAME - number.len() - 1).collect();
    format!("{kept}-{number}")
}

/// The name that an agent's server gets here: its own as far as it fits, with a number when that is
/// taken.
fn free_name(settings: &ServerSettingsFullWire, name: &str) -> String {
    let base = name_base(name);
    let free = |name: &str| !settings.mcp_servers.contains_key(name) && !is_reserved(name);
    if free(&base) {
        return base;
    }
    let numbered = (2..)
        .map(|number| numbered(&base, number))
        .find(|name| free(name));
    numbered.unwrap_or(base)
}

/// Whether [`free_name`] can give `candidate` to a server that an agent calls `name`.
fn comes_from(name: &str, candidate: &str) -> bool {
    let base = name_base(name);
    let number = candidate
        .rsplit_once('-')
        .and_then(|(_, number)| number.parse::<u32>().ok());
    candidate == base
        || number.is_some_and(|number| number >= 2 && candidate == numbered(&base, number))
}

/// Whether Vanish has it already. A different server that happens to share the name does not count.
fn is_added(settings: &ServerSettingsFullWire, server: &AgentMcpServer) -> bool {
    let Some(transport) = &server.transport else {
        return false;
    };
    settings.mcp_servers.iter().any(|(name, config)| {
        comes_from(&server.name, name)
            && same_address(transport, &config.transport)
            && same_variables(transport, &config.transport)
    })
}

/// One server for each name, because everything here refers to them by name. Of several, one that
/// can still be added goes first; once it is, the next one takes its place.
fn ordered<'a>(
    settings: &ServerSettingsFullWire,
    servers: &'a [AgentMcpServer],
) -> Vec<&'a AgentMcpServer> {
    let mut ranked: Vec<_> = servers
        .iter()
        .map(|server| {
            let rank = match &server.transport {
                None => 2,
                Some(_) => u8::from(is_added(settings, server)),
            };
            (rank, server)
        })
        .collect();
    ranked.sort_by(|(a_rank, a), (b_rank, b)| {
        a_rank.cmp(b_rank).then_with(|| by_name(&a.name, &b.name))
    });
    let mut seen = HashSet::new();
    ranked
        .into_iter()
        .map(|(_, server)| server)
        .filter(|server| seen.insert(server.name.as_str()))
        .collect()
}

fn last_part(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
}

/// The agents that bring a server along and what they are called, as [`Found`] has them.
fn agents(sources: &[AgentMcpServerSource]) -> (Vec<String>, String) {
    let mut agents: Vec<String> = Vec::new();
    let mut first = Vec::new();
    let mut more = Vec::new();
    for source in sources {
        let label = match &source.project {
            None => source.agent.clone(),
            Some(project) => format!("{} · {}", source.agent, last_part(project)),
        };
        if agents.iter().all(|agent| agent != source.driver.as_str()) {
            agents.push(source.driver.as_str().to_owned());
            first.push(label);
        } else if !first.contains(&label) && !more.contains(&label) {
            more.push(label);
        }
    }
    first.append(&mut more);
    (agents, first.join(", "))
}

fn files(sources: &[AgentMcpServerSource]) -> String {
    let mut lines = Vec::new();
    for source in sources {
        let line = match &source.project {
            None => format!("{} ({})", source.agent, source.file),
            Some(project) => format!("{} · {project} ({})", source.agent, source.file),
        };
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines.join("\n")
}

/// The agents' own servers in the order of the page, then those that are turned off and that no
/// file names any more.
#[must_use]
pub fn found(settings: &ServerSettingsFullWire, servers: &[AgentMcpServer]) -> Vec<Found> {
    let mut rows: Vec<_> = ordered(settings, servers)
        .into_iter()
        .map(|server| {
            let state = if is_off(settings, &server.name) {
                FoundState::Off
            } else if server.transport.is_none() {
                FoundState::Unsupported
            } else if is_added(settings, server) {
                FoundState::Added
            } else {
                FoundState::New
            };
            // Vanish starts only what Claude loads in every project.
            let everywhere = server
                .sources
                .iter()
                .any(|source| source.driver.as_str() == "claudeAgent" && source.project.is_none());
            let transport = server.transport.as_ref();
            let (agents, from) = agents(&server.sources);
            Found {
                name: server.name.clone(),
                address: transport.map(address),
                command: transport.is_some_and(is_command),
                from,
                files: files(&server.sources),
                agents,
                state,
                eager: transport
                    .filter(|_| everywhere && state == FoundState::New)
                    .and_then(|transport| eager(settings, &server.name, transport)),
            }
        })
        .collect();
    let unlisted = settings.disabled_agent_mcp_servers.iter().filter(|name| {
        is_off(settings, name) && servers.iter().all(|server| server.name != **name)
    });
    rows.extend(unlisted.map(|name| Found {
        name: name.clone(),
        address: Some(String::new()),
        command: false,
        from: String::new(),
        files: String::new(),
        agents: Vec::new(),
        state: FoundState::Off,
        eager: None,
    }));
    rows
}

/// A server that an agent could not start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub key: String,
    pub name: String,
    pub agent: String,
    /// The project's name, when only one has the server.
    pub project: Option<String>,
    /// The chat whose agent needs a sign-in.
    pub chat: Option<String>,
    pub origin: DefinedBy,
    pub removable: bool,
}

/// What the agents that are on could not start, without the servers turned off since.
fn reported<'a>(
    settings: &'a ServerSettingsFullWire,
    providers: &'a [ServerProvider],
) -> impl Iterator<Item = (&'a ServerProvider, &'a McpStartupFailure)> {
    providers
        .iter()
        .filter(|provider| provider.enabled)
        .flat_map(|provider| {
            let failures = provider.mcp_startup_failures.iter().flatten();
            failures.map(move |failure| (provider, failure))
        })
        .filter(move |(_, failure)| !is_off(settings, &failure.name))
}

/// A project's name, or its folder when another one has the same name.
fn project_name(projects: &Projects, id: &str) -> String {
    let Some(project) = projects.get(id) else {
        return id.to_owned();
    };
    let same = projects
        .values()
        .filter(|other| other.title == project.title);
    if same.count() > 1 {
        project.workspace_root.clone()
    } else {
        project.title.clone()
    }
}

fn agent_name(provider: &ServerProvider) -> String {
    let kind = match provider.driver.as_str() {
        "claudeAgent" => "Claude",
        "codex" => "Codex",
        "antigravity" => "Antigravity",
        other => other,
    };
    provider.display_name.as_deref().unwrap_or(kind).to_owned()
}

/// The servers that need attention. For a project these are its own and the ones all projects have.
#[must_use]
pub fn failures(
    settings: &ServerSettingsFullWire,
    providers: &[ServerProvider],
    projects: &Projects,
    project: Option<&str>,
) -> Vec<Failure> {
    let mut failures = Vec::new();
    for (provider, failure) in reported(settings, providers) {
        let at = failure.project_id.as_ref().map(ProjectId::as_str);
        if project.is_some() && at.is_some() && at != project {
            continue;
        }
        let removable = match failure.defined_by {
            DefinedBy::Project => at.is_some() && saved(settings, at, &failure.name).is_some(),
            // These are for all projects, so they are not removed while one is chosen.
            DefinedBy::Settings => {
                project.is_none() && settings.mcp_servers.contains_key(&failure.name)
            }
            DefinedBy::Agent => {
                project.is_none() && failure.can_disable && !is_given(settings, &failure.name)
            }
        };
        failures.push(Failure {
            key: json!([
                provider.instance_id.as_str(),
                failure.name,
                failure.defined_by.as_str(),
                at
            ])
            .to_string(),
            name: failure.name.clone(),
            agent: agent_name(provider),
            project: at.map(|project| project_name(projects, project)),
            chat: failure
                .sign_in
                .as_ref()
                .map(|sign_in| sign_in.thread_id.as_str().to_owned()),
            origin: failure.defined_by,
            removable,
        });
    }
    failures
}

/// Where an agent waits for the sign-in to a server, in one chat.
#[must_use]
pub fn chat_sign_in(
    providers: &[ServerProvider],
    name: &str,
    chat: &str,
) -> Option<McpStartupFailureSignIn> {
    providers
        .iter()
        .flat_map(|provider| provider.mcp_startup_failures.iter().flatten())
        .filter(|failure| failure.name == name)
        .filter_map(|failure| failure.sign_in.as_ref())
        .find(|sign_in| sign_in.thread_id.as_str() == chat)
        .cloned()
}

/// Whether the address that the browser ended at answers a sign-in.
#[must_use]
pub fn is_answer(address: &str) -> bool {
    address
        .split(['?', '&', '#'])
        .skip(1)
        .any(|part| part.starts_with("code=") || part.starts_with("error="))
}

/// A tool of Vanish that Codex uses in a project without asking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub key: String,
    pub tool: String,
    pub project: String,
    pub agent: String,
}

fn approval_key(approval: &CodexMcpToolApproval) -> String {
    json!([
        approval.project_id.as_str(),
        approval.instance_id.as_str(),
        approval.server.as_str(),
        approval.tool
    ])
    .to_string()
}

#[must_use]
pub fn approvals(
    settings: &ServerSettingsFullWire,
    projects: &Projects,
    project: Option<&str>,
) -> Vec<Approval> {
    settings
        .codex_mcp_tool_approvals
        .iter()
        .filter(|approval| project.is_none_or(|project| approval.project_id.as_str() == project))
        .map(|approval| {
            let instance = settings.provider_instances.get(&approval.instance_id);
            let name = instance.and_then(|instance| instance.display_name.clone());
            Approval {
                key: approval_key(approval),
                tool: approval.tool.clone(),
                project: project_name(projects, approval.project_id.as_str()),
                agent: name.unwrap_or_else(|| match approval.instance_id.as_str() {
                    "codex" => "Codex".to_owned(),
                    other => other.to_owned(),
                }),
            }
        })
        .collect()
}

/// The patch that takes back these approvals; other keys than those of [`approvals`] do nothing.
#[must_use]
pub fn revoke(settings: &ServerSettingsFullWire, keys: &[String]) -> ClientServerSettingsPatch {
    let revoked = settings
        .codex_mcp_tool_approvals
        .iter()
        .filter(|approval| keys.contains(&approval_key(approval)));
    ClientServerSettingsPatch {
        revoke_codex_mcp_tool_approvals: Some(revoked.cloned().collect()),
        ..ClientServerSettingsPatch::default()
    }
}

/// Where a draft comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    New,
    Saved,
    /// An agent's own configuration.
    Agent,
}

/// An environment variable or a header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub value: String,
    pub secret: bool,
    /// The name that its value is saved under; an empty `value` keeps it.
    pub saved: Option<String>,
}

/// A client registered with the server's sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthClient {
    pub id: String,
    /// Empty keeps a saved one.
    pub secret: String,
    pub secret_saved: bool,
    pub issuer: String,
    pub token_endpoint: String,
}

/// A server in the form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub origin: Origin,
    /// The name of the server it was made from.
    pub source: String,
    pub name: String,
    pub command: bool,
    pub program: String,
    /// One per line.
    pub args: String,
    pub url: String,
    pub variables: Vec<Variable>,
    /// `None` when Vanish registers a client itself.
    pub client: Option<OAuthClient>,
    /// Settings of the agent that Vanish has no place for.
    pub dropped: Vec<String>,
}

fn empty_draft() -> Draft {
    Draft {
        origin: Origin::New,
        source: String::new(),
        name: String::new(),
        command: true,
        program: String::new(),
        args: String::new(),
        url: String::new(),
        variables: Vec::new(),
        client: None,
        dropped: Vec::new(),
    }
}

fn draft_of(transport: &Transport) -> Draft {
    let variables = variables(transport)
        .iter()
        .map(|variable| Variable {
            name: variable.name.clone(),
            value: if variable.sensitive {
                String::new()
            } else {
                variable.value.clone()
            },
            secret: variable.sensitive,
            saved: (variable.value_redacted == Some(true)).then(|| variable.name.clone()),
        })
        .collect();
    let draft = Draft {
        command: is_command(transport),
        variables,
        ..empty_draft()
    };
    match transport {
        Transport::Stdio(command) => Draft {
            program: command.command.clone(),
            args: command.args.join("\n"),
            ..draft
        },
        Transport::Http(http) => Draft {
            url: http.url.clone(),
            client: http.oauth.as_ref().map(|client| OAuthClient {
                id: client.client_id.clone(),
                secret: String::new(),
                secret_saved: client
                    .client_secret
                    .as_ref()
                    .is_some_and(|secret| secret.value_redacted == Some(true)),
                issuer: client.issuer.clone().unwrap_or_default(),
                token_endpoint: client.token_endpoint.clone().unwrap_or_default(),
            }),
            ..draft
        },
    }
}

/// What the form starts with; `None` when there is no such server, or none that Vanish can run.
#[must_use]
pub fn draft(
    settings: &ServerSettingsFullWire,
    found: &[AgentMcpServer],
    origin: Origin,
    source: &str,
) -> Option<Draft> {
    let (name, draft) = match origin {
        Origin::New => return Some(empty_draft()),
        Origin::Saved => {
            let config = settings.mcp_servers.get(source)?;
            (source.to_owned(), draft_of(&config.transport))
        }
        Origin::Agent => {
            let server = agents_own(settings, found, source)?;
            let draft = Draft {
                dropped: server.dropped.clone(),
                ..draft_of(server.transport.as_ref()?)
            };
            (free_name(settings, source), draft)
        }
    };
    Some(Draft {
        origin,
        source: source.to_owned(),
        name,
        ..draft
    })
}

fn agents_own<'a>(
    settings: &ServerSettingsFullWire,
    found: &'a [AgentMcpServer],
    name: &str,
) -> Option<&'a AgentMcpServer> {
    ordered(settings, found)
        .into_iter()
        .find(|server| server.name == name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Name,
    Program,
    Url,
    Variable,
    ClientId,
    Issuer,
    TokenEndpoint,
}

/// What stops a draft from being saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Problem {
    pub field: Field,
    /// Which variable; 0 for every other field.
    pub index: usize,
    pub text: &'static str,
}

/// The length of a `${NAME}`, `${NAME:-default}` or `${env:NAME}` that `text` starts with. The
/// server puts its variables in these places when a session starts.
fn reference(text: &str) -> Option<usize> {
    let body = text.strip_prefix("${")?;
    let end = body.find('}')?;
    let inside = body.get(..end)?;
    let inside = inside.strip_prefix("env:").unwrap_or(inside);
    let name = inside.split_once(":-").map_or(inside, |(name, _)| name);
    let starts = |letter: char| letter.is_ascii_alphabetic() || letter == '_';
    let valid = name.starts_with(starts)
        && name
            .chars()
            .all(|letter| starts(letter) || letter.is_ascii_digit());
    valid.then_some("${".len() + end + "}".len())
}

/// Whether this is an address of a web server, as a browser reads it.
fn is_web_address(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once("://") else {
        return false;
    };
    if !["http", "https"]
        .iter()
        .any(|known| scheme.eq_ignore_ascii_case(known))
    {
        return false;
    }
    let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    let (authority, _) = rest.split_at(end);
    let place = authority
        .rsplit_once('@')
        .map_or(authority, |(_, place)| place);
    let (host_fits, port) = if let Some((host, port)) = place
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
    {
        (host.parse::<Ipv6Addr>().is_ok(), port.strip_prefix(':'))
    } else {
        let (host, port) = match place.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (place, None),
        };
        let odd = |letter: char| {
            letter.is_whitespace() || letter.is_control() || "<>[]^|%".contains(letter)
        };
        (!host.is_empty() && !host.contains(odd), port)
    };
    host_fits && port.is_none_or(|port| port.is_empty() || port.parse::<u16>().is_ok())
}

/// Like [`is_web_address`], with variables of the server in any place.
fn is_server_address(text: &str) -> bool {
    // It can hold the whole start of the address.
    if reference(text).is_some() {
        return true;
    }
    let mut filled = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("${") {
        let (before, after) = rest.split_at(at);
        filled.push_str(before);
        let length = reference(after);
        let port = filled
            .rsplit_once(':')
            .is_some_and(|(_, digits)| digits.bytes().all(|digit| digit.is_ascii_digit()));
        filled.push_str(match length {
            Some(_) if port => "0",
            Some(_) => "x",
            None => "${",
        });
        rest = after
            .get(length.unwrap_or("${".len())..)
            .unwrap_or_default();
    }
    filled.push_str(rest);
    is_web_address(&filled)
}

/// The first thing that stops this draft from being saved.
#[must_use]
pub fn problem(settings: &ServerSettingsFullWire, draft: &Draft) -> Option<Problem> {
    const ADDRESS: &str = "Enter an http:// or https:// URL.";
    let stop = |field, text| {
        Some(Problem {
            field,
            index: 0,
            text,
        })
    };
    // A saved server keeps its name.
    if draft.origin != Origin::Saved {
        let name = draft.name.trim();
        let letters = |letter: char| {
            letter.is_ascii_lowercase() || letter.is_ascii_digit() || matches!(letter, '_' | '-')
        };
        if !name.starts_with(|first: char| first.is_ascii_lowercase()) || !name.chars().all(letters)
        {
            return stop(
                Field::Name,
                "Use lowercase letters, digits, - and _, starting with a letter.",
            );
        }
        if name.len() > LONGEST_NAME {
            return stop(Field::Name, "Use at most 48 characters.");
        }
        if settings.mcp_servers.contains_key(name) || is_reserved(name) {
            return stop(Field::Name, "Vanish already has a server with this name.");
        }
    }
    if draft.command {
        if draft.program.trim().is_empty() {
            return stop(Field::Program, "Enter the command that starts the server.");
        }
    } else {
        let url = draft.url.trim();
        if url.is_empty() {
            return stop(Field::Url, "Enter the server's URL.");
        }
        if !is_server_address(url) {
            return stop(Field::Url, ADDRESS);
        }
        if let Some(client) = &draft.client {
            if client.id.trim().is_empty() {
                return stop(Field::ClientId, "Enter the client ID you registered.");
            }
            for (field, address) in [
                (Field::Issuer, client.issuer.trim()),
                (Field::TokenEndpoint, client.token_endpoint.trim()),
            ] {
                if !address.is_empty() && !is_web_address(address) {
                    return stop(field, ADDRESS);
                }
            }
        }
    }
    let mut seen = HashSet::new();
    for (index, variable) in draft.variables.iter().enumerate() {
        let name = variable.name.trim();
        let odd = |letter: char| letter.is_whitespace() || matches!(letter, '=' | ':');
        let key = if draft.command {
            name.to_owned()
        } else {
            name.to_lowercase()
        };
        let text = if name.is_empty() || name.contains(odd) {
            "Give it a name without spaces."
        } else if !seen.insert(key) {
            "This name is already used above."
        } else if variable.secret && variable.value.is_empty() && variable.saved.is_none() {
            "Enter a value, or remove it."
        } else {
            continue;
        };
        return Some(Problem {
            field: Field::Variable,
            index,
            text,
        });
    }
    None
}

fn variable(server: &str, variable: &Variable) -> McpServerVariable {
    let name = variable.name.trim().to_owned();
    match &variable.saved {
        Some(saved) if variable.value.is_empty() => McpServerVariable {
            // With the old name the server finds the value and moves it.
            stored_as: (*saved != name).then(|| McpServerVariableStoredAs {
                server: server.to_owned(),
                variable: saved.clone(),
            }),
            name,
            value: String::new(),
            sensitive: true,
            value_redacted: Some(true),
        },
        _ => McpServerVariable {
            name,
            value: variable.value.clone(),
            sensitive: variable.secret,
            value_redacted: None,
            stored_as: None,
        },
    }
}

fn oauth(client: &OAuthClient) -> McpServerOAuth {
    let filled = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
    let kept = client.secret.is_empty();
    McpServerOAuth {
        client_id: client.id.trim().to_owned(),
        issuer: filled(&client.issuer),
        token_endpoint: filled(&client.token_endpoint),
        client_secret: (!kept || client.secret_saved).then(|| McpServerOAuthClientSecret {
            value: client.secret.clone(),
            sensitive: true,
            value_redacted: kept.then_some(true),
            stored_as: None,
        }),
    }
}

/// `before` is what the draft was made from.
fn transport(draft: &Draft, name: &str, before: Option<&Transport>) -> Transport {
    let variables = draft
        .variables
        .iter()
        .map(|entry| variable(name, entry))
        .collect();
    if !draft.command {
        return Transport::Http(McpHttpTransport {
            r#type: lit::Http,
            url: draft.url.trim().to_owned(),
            headers: variables,
            oauth: draft.client.as_ref().map(oauth),
        });
    }
    // Lines cannot say an empty argument or one with a line break, so untouched ones stay.
    let args = match before {
        Some(Transport::Stdio(before)) if before.args.join("\n") == draft.args => {
            before.args.clone()
        }
        _ => draft
            .args
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(str::to_owned)
            .collect(),
    };
    Transport::Stdio(McpStdioTransport {
        r#type: lit::Stdio,
        command: draft.program.trim().to_owned(),
        args,
        env: variables,
    })
}

/// What saves a draft.
#[derive(Debug, Clone, PartialEq)]
pub struct Save {
    pub name: String,
    /// A sign-in belongs to an address. When that changes it ends first, or it would stay behind
    /// where nothing can end it.
    pub sign_out: bool,
    pub patch: ClientServerSettingsPatch,
}

/// # Errors
/// What stops the draft, or that the server it changes is gone.
pub fn save(
    settings: &ServerSettingsFullWire,
    found: &[AgentMcpServer],
    draft: &Draft,
) -> Result<Save, String> {
    let (name, before, enabled) = match draft.origin {
        Origin::New => (draft.name.trim(), None, true),
        Origin::Saved => {
            let config = settings.mcp_servers.get(&draft.source).ok_or(REMOVED)?;
            let before = Some(&config.transport);
            (draft.source.as_str(), before, config.enabled)
        }
        Origin::Agent => {
            let server = agents_own(settings, found, &draft.source);
            // It is off only when every agent that has it turned it off.
            let enabled = server.is_none_or(|server| {
                server
                    .sources
                    .iter()
                    .any(|source| source.disabled != Some(true))
            });
            let before = server.and_then(|server| server.transport.as_ref());
            (draft.name.trim(), before, enabled)
        }
    };
    if let Some(problem) = problem(settings, draft) {
        return Err(problem.text.to_owned());
    }
    let transport = transport(draft, name, before);
    let old = before
        .filter(|_| draft.origin == Origin::Saved)
        .and_then(url);
    Ok(Save {
        name: name.to_owned(),
        sign_out: old.is_some() && old != url(&transport),
        patch: put(name, Some(McpServerConfig { enabled, transport })),
    })
}

/// # Errors
/// That the server is gone.
pub fn is_still_there(settings: &ServerSettingsFullWire, name: &str) -> Result<(), String> {
    if settings.mcp_servers.contains_key(name) {
        Ok(())
    } else {
        Err(REMOVED.to_owned())
    }
}

fn put(name: &str, config: Option<McpServerConfig>) -> ClientServerSettingsPatch {
    ClientServerSettingsPatch {
        mcp_servers: Some(IndexMap::from([(name.to_owned(), config)])),
        ..ClientServerSettingsPatch::default()
    }
}

/// The patch that turns a server of Vanish on again.
///
/// # Errors
/// That the server is gone.
pub fn turn_on(
    settings: &ServerSettingsFullWire,
    name: &str,
) -> Result<ClientServerSettingsPatch, String> {
    let config = settings.mcp_servers.get(name).ok_or(REMOVED)?;
    Ok(put(
        name,
        Some(McpServerConfig {
            enabled: true,
            ..config.clone()
        }),
    ))
}

/// The patch that turns an agent's own server off or on. The agent's files stay as they are.
#[must_use]
pub fn set_off(name: &str, off: bool) -> ClientServerSettingsPatch {
    ClientServerSettingsPatch {
        set_agent_mcp_server_off: Some(ClientServerSettingsPatchSetAgentMcpServerOff {
            name: name.to_owned(),
            off,
        }),
        ..ClientServerSettingsPatch::default()
    }
}

/// What a chat's notice about a missing sign-in offers besides the sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WithoutSignIn {
    /// It is the agent's own server.
    TurnOff,
    IsOff,
    DoNotAsk,
    Nothing,
}

#[must_use]
pub fn without_sign_in(settings: &ServerSettingsFullWire, name: &str) -> WithoutSignIn {
    let mut projects = settings.project_settings_overrides.values();
    let is_given = settings.mcp_servers.contains_key(name)
        || projects.any(|project| {
            let servers = project.mcp_servers.as_ref();
            servers.is_some_and(|servers| servers.contains_key(name))
        });
    if !is_given && is_off(settings, name) {
        WithoutSignIn::IsOff
    } else if !is_given && !name.contains('.') {
        // Codex splits the names in its settings at every dot.
        WithoutSignIn::TurnOff
    } else if settings
        .dismissed_mcp_sign_ins
        .iter()
        .any(|one| one == name)
    {
        WithoutSignIn::Nothing
    } else {
        WithoutSignIn::DoNotAsk
    }
}

/// The patch after which no chat asks for this sign-in again.
#[must_use]
pub fn do_not_ask(settings: &ServerSettingsFullWire, name: &str) -> ClientServerSettingsPatch {
    let mut names = settings.dismissed_mcp_sign_ins.clone();
    names.push(name.to_owned());
    ClientServerSettingsPatch {
        dismissed_mcp_sign_ins: Some(names),
        ..ClientServerSettingsPatch::default()
    }
}

/// The patch for starting a server with every Claude session.
#[must_use]
pub fn set_eager(name: &str, eager: bool) -> ClientServerSettingsPatch {
    ClientServerSettingsPatch {
        set_mcp_server_eager: Some(ClientServerSettingsPatchSetMcpServerEager {
            name: name.to_owned(),
            eager,
        }),
        ..ClientServerSettingsPatch::default()
    }
}

/// What removes a server.
#[derive(Debug, Clone, PartialEq)]
pub struct Removal {
    /// Goes first; when it fails the server stays, so that the sign-in can still be ended.
    pub sign_out: Option<McpGatewaySignOutInput>,
    pub patch: ClientServerSettingsPatch,
}

/// Removes a server from where it is defined; an agent's own one is turned off instead. Without a
/// `project` the one that reported the failure is meant.
///
/// # Errors
/// That the server is gone, or that several projects have one of this name.
pub fn removal(
    settings: &ServerSettingsFullWire,
    providers: &[ServerProvider],
    project: Option<&str>,
    name: &str,
    origin: DefinedBy,
) -> Result<Removal, String> {
    let gone = || format!("{name} is not in the settings any more.");
    let project = match origin {
        DefinedBy::Agent => {
            return Ok(Removal {
                sign_out: None,
                patch: set_off(name, true),
            });
        }
        DefinedBy::Settings => None,
        DefinedBy::Project => Some(match project {
            Some(project) => project,
            None => failing_project(settings, providers, name)?.ok_or_else(gone)?,
        }),
    };
    let saved = saved(settings, project, name).ok_or_else(gone)?;
    let project = project
        .map(ProjectId::new)
        .transpose()
        .map_err(|error| error.to_string())?;
    let sign_out = (!is_command(saved.transport)).then(|| McpGatewaySignOutInput {
        server: name.to_owned(),
        project_id: None,
        removing_from: Some(project.clone()),
    });
    let patch = match project {
        None => put(name, None),
        Some(project_id) => ClientServerSettingsPatch {
            remove_project_mcp_server: Some(ClientServerSettingsPatchRemoveProjectMcpServer {
                project_id,
                name: name.to_owned(),
            }),
            ..ClientServerSettingsPatch::default()
        },
    };
    Ok(Removal { sign_out, patch })
}

/// The project whose own server of this name did not start.
fn failing_project<'a>(
    settings: &'a ServerSettingsFullWire,
    providers: &'a [ServerProvider],
    name: &str,
) -> Result<Option<&'a str>, String> {
    let mut projects = reported(settings, providers)
        .filter(|(_, failure)| failure.name == name && failure.defined_by == DefinedBy::Project)
        .filter_map(|(_, failure)| failure.project_id.as_ref().map(ProjectId::as_str));
    let first = projects.next();
    if projects.any(|project| Some(project) != first) {
        return Err(format!(
            "Several projects have a server called {name}. Choose the project first."
        ));
    }
    Ok(first)
}

/// What the server's answer about its MCP servers depends on. When this differs, ask again.
#[derive(Debug, Clone, PartialEq)]
pub struct Basis {
    gateway: bool,
    servers: IndexMap<String, McpServerConfig>,
    stores: IndexMap<SecretProviderId, SecretProviderConfig>,
    own: Option<IndexMap<String, McpServerProjectOverride>>,
}

impl Basis {
    #[must_use]
    pub fn of(settings: &ServerSettingsFullWire, project: Option<&str>) -> Self {
        Self {
            gateway: settings.mcp_gateway_enabled,
            servers: settings.mcp_servers.clone(),
            stores: settings.secret_providers.clone(),
            own: project
                .and_then(|project| project_servers(settings, project))
                .cloned(),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::Value;

    use super::*;

    fn settings(servers: Value) -> ServerSettingsFullWire {
        ServerSettingsFullWire {
            mcp_servers: serde_json::from_value(servers).unwrap(),
            ..ServerSettingsFullWire::default()
        }
    }

    fn at(url: &str) -> Value {
        json!({"transport": {"type": "http", "url": url}})
    }

    #[test]
    fn a_saved_secret_stays_on_the_server_and_follows_its_new_name() {
        let settings = settings(json!({"linear": {"transport": {
            "type": "http",
            "url": "https://mcp.linear.app/mcp",
            "headers": [
                {"name": "Authorization", "value": "", "sensitive": true, "valueRedacted": true},
            ],
        }}}));
        let mut draft = draft(&settings, &[], Origin::Saved, "linear").unwrap();
        assert_eq!(draft.variables[0].saved.as_deref(), Some("Authorization"));

        draft.variables[0].name = "X-Key".to_owned();
        let kept = save(&settings, &[], &draft).unwrap();
        assert!(!kept.sign_out);
        assert_eq!(
            serde_json::to_value(&kept.patch).unwrap(),
            json!({"mcpServers": {"linear": {"enabled": true, "transport": {
                "type": "http",
                "url": "https://mcp.linear.app/mcp",
                "headers": [{
                    "name": "X-Key",
                    "value": "",
                    "sensitive": true,
                    "valueRedacted": true,
                    "storedAs": {"server": "linear", "variable": "Authorization"},
                }],
            }}}})
        );

        draft.url = "https://elsewhere.test/mcp".to_owned();
        assert!(save(&settings, &[], &draft).unwrap().sign_out);
    }

    #[test]
    fn of_two_found_servers_with_one_name_the_second_follows_once_the_first_is_added() {
        let one = |url: &str| -> AgentMcpServer {
            serde_json::from_value(json!({
                "name": "My Docs",
                "transport": {"type": "http", "url": url},
                "valuesToEnter": [],
                "dropped": [],
                "sources": [{"agent": "Codex", "driver": "codex", "file": "~/.codex/config.toml"}],
            }))
            .unwrap()
        };
        let servers = [one("https://a.test/mcp"), one("https://b.test/mcp")];
        let next = |settings: &ServerSettingsFullWire| {
            let rows = found(settings, &servers);
            assert_eq!(rows.len(), 1);
            let draft = draft(settings, &servers, Origin::Agent, "My Docs").unwrap();
            (rows[0].state, draft.url, draft.name)
        };
        assert_eq!(
            next(&settings(json!({}))),
            (
                FoundState::New,
                "https://a.test/mcp".to_owned(),
                "my-docs".to_owned()
            )
        );
        assert_eq!(
            next(&settings(json!({"my-docs": at("https://a.test/mcp")}))),
            (
                FoundState::New,
                "https://b.test/mcp".to_owned(),
                "my-docs-2".to_owned()
            )
        );
        let both = settings(json!({
            "my-docs": at("https://a.test/mcp"),
            "my-docs-2": at("https://b.test/mcp"),
        }));
        assert_eq!(next(&both).0, FoundState::Added);
    }

    #[test]
    fn with_the_gateway_off_servers_keep_their_group_but_take_no_sign_in() {
        let settings = settings(json!({
            "docs": at("https://docs.test/mcp"),
            "linear": at("https://linear.test/mcp"),
            "sentry": at("https://sentry.test/mcp"),
        }));
        let listed: Vec<McpGatewayServer> = serde_json::from_value(json!([
            {"name": "docs", "summary": "", "signIn": "unreachable"},
            {"name": "gone", "summary": "", "signIn": "no-sign-in"},
            {"name": "sentry", "summary": "", "signIn": "signed-out", "unavailable": "labs-off"},
            {"name": "linear", "summary": "", "signIn": "signed-in", "unavailable": "labs-off"},
        ]))
        .unwrap();
        let rows = rows(&settings, None, &listed);
        let shown: Vec<_> = rows
            .iter()
            .map(|row| (row.name.as_str(), row.group, row.can_sign_in))
            .collect();
        assert_eq!(
            shown,
            [
                ("linear", Group::SignedIn, false),
                ("sentry", Group::NeedsSignIn, false),
                ("docs", Group::Other, false),
            ]
        );
        assert_eq!(
            gateway_off(false, &listed),
            Some("The MCP gateway is off. Turn it on in Labs to use sign-ins here.")
        );
    }

    #[test]
    fn variables_may_stand_anywhere_in_an_address() {
        for fits in [
            "https://a.test/mcp",
            "HTTP://[::1]:3000",
            "${ADDRESS}/mcp",
            "https://${env:HOST}:${PORT:-8080}/mcp?key=${KEY}",
        ] {
            assert!(is_server_address(fits), "{fits}");
        }
        for not in [
            "a.test/mcp",
            "ftp://a.test",
            "https://",
            "https://a test/",
            "http://a.test:port/",
            "${NOT A NAME}/mcp",
        ] {
            assert!(!is_server_address(not), "{not}");
        }
    }
}
