//! What the diagnostics page says about a server: its processes and what each of them is, what
//! its logs tell, and where it sends its telemetry. Nothing here asks the server; the binding
//! does.

use std::collections::{HashMap, HashSet};

use vanish_contracts::{
    ClientServerSettingsPatch, ClientServerSettingsPatchObservability, EditorId, LaunchEditorInput,
    ObservabilitySettings, OtlpEndpointCheckResult, OtlpEndpointSource, OtlpSignal,
    ResourceTelemetryHealth, ResourceTelemetryHistory, ResourceTelemetryHistoryBucket,
    ResourceTelemetryHistoryInput, ResourceTelemetryProcessCategory as Category,
    ResourceTelemetryProcessIdentity, ResourceTelemetrySnapshot,
    ResourceTelemetrySourceStatus as Health, ServerConfig, ServerObservability,
    ServerProcessSignal, ServerSignalProcessInput, ServerSignalProcessResult,
    ServerTraceDiagnosticsErrorKind, ServerTraceDiagnosticsResult,
};

use crate::ServerSnapshot;

/// The programs of the agents, also as the server names them when a script runtime runs one.
const AGENTS: &[&str] = &["claude", "codex", "antigravity", "agy"];

/// What a terminal runs.
const SHELLS: &[&str] = &[
    "pwsh",
    "pwsh-preview",
    "powershell",
    "cmd",
    "bash",
    "zsh",
    "fish",
    "sh",
    "dash",
    "ksh",
    "nu",
    "wsl",
];

/// How long a period of the history is, in minutes, and how much of it one bar covers, in
/// seconds.
const PERIODS: [(u32, u32); 4] = [(5, 15), (15, 30), (30, 60), (60, 120)];

/// How a server says that the process is not there any more.
const GONE: [&str; 2] = ["no longer matches", "not a live descendant"];

const BAD_ADDRESS: &str =
    "Enter an http:// or https:// address, or leave it empty to send nothing.";

/// A process in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    /// Names this process, and no later one that gets its id.
    pub key: String,
    pub pid: u64,
    pub name: String,
    pub command: String,
    pub kind: &'static str,
}

/// What is known of a process, now or in the history.
struct Node<'a> {
    identity: &'a ResourceTelemetryProcessIdentity,
    parent: u64,
    category: Category,
    name: &'a str,
    command: &'a str,
}

/// What a part of the process tree belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Root {
    Agent,
    Terminal,
}

struct Tree<'a> {
    by_pid: HashMap<u64, &'a Node<'a>>,
    above_agents: HashSet<u64>,
}

impl<'a> Tree<'a> {
    fn of(nodes: &'a [Node<'a>]) -> Self {
        Self {
            by_pid: nodes.iter().map(|node| (node.identity.pid, node)).collect(),
            above_agents: nodes
                .iter()
                .filter(|node| is_agent(node))
                .map(|node| node.parent)
                .collect(),
        }
    }

    /// What begins at this process. A server that does not say so itself is read by the names:
    /// an agent anywhere, and a shell right below the server.
    fn root(&self, node: &Node<'_>) -> Option<Root> {
        match node.category {
            Category::ProviderRoot => Some(Root::Agent),
            Category::TerminalRoot => Some(Root::Terminal),
            Category::ServerChild if is_agent(node) => Some(Root::Agent),
            Category::ServerChild if self.is_server(node.parent) => {
                let program = stem(node.name);
                if program == "cmd" && self.above_agents.contains(&node.identity.pid) {
                    // An agent that is installed as a batch file runs below a shell of its own.
                    Some(Root::Agent)
                } else if SHELLS.contains(&program.as_str()) {
                    Some(Root::Terminal)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn is_server(&self, pid: u64) -> bool {
        self.by_pid
            .get(&pid)
            .is_some_and(|node| node.category == Category::Server)
    }

    fn kind(&self, node: &'a Node<'a>) -> &'static str {
        match node.category {
            Category::Server => return "Server",
            Category::ServerChild | Category::ProviderRoot | Category::TerminalRoot => {}
            _ => return "Other",
        }
        // The outermost one counts: an agent started in a terminal is part of that terminal.
        let mut found = self.root(node).map(|root| (root, true));
        let mut at = node;
        // Ids are used again, so what looks like the parents can go round in a circle.
        for _ in 0..self.by_pid.len() {
            let Some(parent) = self.by_pid.get(&at.parent).copied() else {
                break;
            };
            if let Some(root) = self.root(parent) {
                found = Some((root, false));
            }
            at = parent;
        }
        match found {
            Some((Root::Agent, true)) => "Agent",
            Some((Root::Agent, false)) => "Below an agent",
            Some((Root::Terminal, true)) => "Terminal",
            Some((Root::Terminal, false)) => "Below a terminal",
            None => "Below the server",
        }
    }
}

/// The name of a program without its folder's or system's additions, to compare it.
fn stem(name: &str) -> String {
    let name = name.trim().to_lowercase();
    match name.strip_suffix(".exe") {
        Some(stem) => stem.to_owned(),
        None => name,
    }
}

/// What the server found a script runtime to run: one bare word in place of a command line.
fn label(command: &str) -> Option<&str> {
    let command = command.trim();
    let is_word = !command.is_empty()
        && !command.contains(|c: char| c.is_whitespace() || c == '/' || c == '\\');
    is_word.then_some(command)
}

fn is_agent(node: &Node<'_>) -> bool {
    let is_one = |text: &str| {
        let program = stem(text);
        AGENTS.iter().any(|&agent| {
            program
                .strip_prefix(agent)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', '_']))
        })
    };
    is_one(node.name) || label(node.command).is_some_and(is_one)
}

/// The program's name, as "claude (node.exe)" where a script runtime runs it.
fn shown_name(name: &str, command: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        let first = command.split_whitespace().next().unwrap_or_default();
        return first
            .trim_matches(['\'', '"'])
            .rsplit(['/', '\\'])
            .find(|part| !part.is_empty())
            .unwrap_or("Unknown")
            .to_owned();
    }
    match label(command) {
        Some(label) if stem(label) != stem(name) => format!("{label} ({name})"),
        _ => name.to_owned(),
    }
}

fn describe(nodes: &[Node<'_>]) -> Vec<Process> {
    let tree = Tree::of(nodes);
    nodes
        .iter()
        .map(|node| {
            let command = node.command.trim();
            Process {
                key: format!("{}:{}", node.identity.pid, node.identity.start_time_ms),
                pid: node.identity.pid,
                name: shown_name(node.name, command),
                command: if command.is_empty() {
                    node.name.to_owned()
                } else {
                    command.to_owned()
                },
                kind: tree.kind(node),
            }
        })
        .collect()
}

/// The processes of a reading in words, in its order: parents before their children.
#[must_use]
pub fn running(snapshot: &ResourceTelemetrySnapshot) -> Vec<Process> {
    let nodes: Vec<Node<'_>> = snapshot
        .processes
        .iter()
        .map(|process| Node {
            identity: &process.identity,
            parent: process.ppid,
            category: process.category,
            name: &process.name,
            command: &process.command,
        })
        .collect();
    describe(&nodes)
}

/// The processes of the history in words, in its order: what used the most first.
#[must_use]
pub fn measured(history: &ResourceTelemetryHistory) -> Vec<Process> {
    let nodes: Vec<Node<'_>> = history
        .top_processes
        .iter()
        .map(|process| Node {
            identity: &process.identity,
            parent: process.ppid,
            category: process.category,
            name: &process.name,
            command: &process.command,
        })
        .collect();
    describe(&nodes)
}

/// The process id of the server itself; 0 before it was measured.
#[must_use]
pub fn server_pid(snapshot: &ResourceTelemetrySnapshot) -> u64 {
    snapshot
        .processes
        .iter()
        .find(|process| process.category == Category::Server)
        .map_or(0, |process| process.identity.pid)
}

/// Whether the server lets this process be stopped: only what it started.
#[must_use]
pub fn can_stop(category: Category) -> bool {
    matches!(
        category,
        Category::ServerChild | Category::ProviderRoot | Category::TerminalRoot
    )
}

/// Why the server could not measure its processes, if it could not.
#[must_use]
pub fn failure(health: &ResourceTelemetryHealth) -> Option<String> {
    match health.native.status {
        Health::Healthy | Health::Starting => None,
        Health::Degraded | Health::Unavailable | Health::Stopped => {
            let said = health.native.last_error.0.clone();
            Some(said.unwrap_or_else(|| "The server cannot measure its processes now.".to_owned()))
        }
    }
}

/// Asks for the shortest period that holds this many minutes.
#[must_use]
pub fn history_input(minutes: f64) -> ResourceTelemetryHistoryInput {
    let [.., longest] = PERIODS;
    let (period, bar) = PERIODS
        .into_iter()
        .find(|(period, _)| minutes <= f64::from(*period))
        .unwrap_or(longest);
    ResourceTelemetryHistoryInput {
        window_ms: u64::from(period) * 60_000,
        bucket_ms: u64::from(bar) * 1_000,
        since_timestamp: None,
    }
}

/// The bars of the history. A server that measured nothing sends empty ones; they are left out.
#[must_use]
pub fn bars(history: &ResourceTelemetryHistory) -> &[ResourceTelemetryHistoryBucket] {
    if history.retained_sample_count == 0 {
        &[]
    } else {
        &history.buckets
    }
}

/// Asks a process to end, or ends it at once. `None` for a key that no process has.
#[must_use]
pub fn stop_input(key: &str, force: bool) -> Option<ServerSignalProcessInput> {
    let (pid, started) = key.split_once(':')?;
    Some(ServerSignalProcessInput {
        pid: pid.parse().ok()?,
        start_time_ms: started.parse().ok()?,
        signal: if force {
            ServerProcessSignal::Sigkill
        } else {
            ServerProcessSignal::Sigint
        },
    })
}

/// What came of stopping a process: a text when it had ended before.
///
/// # Errors
/// Returns the server's reason when it did not stop the process.
pub fn stopped(answer: ServerSignalProcessResult) -> Result<Option<String>, String> {
    if answer.signaled {
        return Ok(None);
    }
    match answer.message.0 {
        Some(message) if GONE.iter().any(|said| message.contains(*said)) => {
            Ok(Some("The process had already ended.".to_owned()))
        }
        Some(message) => Err(message),
        None => Err(format!("The server did not stop process {}.", answer.pid)),
    }
}

/// The level of a log line as a word.
#[must_use]
pub fn level(said: &str) -> String {
    match said.to_lowercase().as_str() {
        "warn" | "warning" => "Warning".to_owned(),
        "error" => "Error".to_owned(),
        "fatal" => "Fatal".to_owned(),
        _ => said.to_owned(),
    }
}

/// What keeps the report about the logs from being complete.
#[must_use]
pub fn log_note(report: &ServerTraceDiagnosticsResult) -> Option<String> {
    let error = report.error.0.as_ref()?;
    Some(match error.kind {
        ServerTraceDiagnosticsErrorKind::TraceFileNotFound => {
            "The server has not written down any steps yet.".to_owned()
        }
        ServerTraceDiagnosticsErrorKind::TraceFileReadFailed
            if report.partial_failure.0 == Some(true) =>
        {
            format!(
                "Some log files could not be read, so this may not be complete. {}",
                error.message
            )
        }
        ServerTraceDiagnosticsErrorKind::TraceFileReadFailed => error.message.clone(),
    })
}

/// Why there is no report about the logs. A server without one names only its method.
#[must_use]
pub fn logs_refusal(error: String) -> String {
    if error.contains("is not available yet") {
        "This server cannot sum up its logs yet. Open the logs folder to read them.".to_owned()
    } else {
        error
    }
}

/// Opens the folder of the logs in the file manager.
///
/// # Errors
/// Says where the logs are when the folder cannot be shown here.
pub fn open_logs_input(server: &ServerSnapshot) -> Result<LaunchEditorInput, String> {
    let label = &server.label;
    let Some(config) = &server.config else {
        return Err(format!("{label} has not said yet where its logs are."));
    };
    let folder = &config.observability.logs_directory_path;
    if !server.this_machine {
        return Err(format!("The logs are on {label}, in {folder}."));
    }
    if !config.available_editors.contains(&EditorId::FileManager) {
        return Err(format!(
            "There is no file manager to open it with. The logs are in {folder}."
        ));
    }
    Ok(LaunchEditorInput {
        cwd: folder.clone(),
        editor: EditorId::FileManager,
        position: None,
        project_root: None,
        reveal: None,
    })
}

/// Where a server sends one kind of its telemetry. An empty address sends nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    pub signal: OtlpSignal,
    pub saved: String,
    pub running: String,
    /// What the running address comes from when it goes before the saved one.
    pub fixed_by: Option<String>,
}

/// The addresses that are saved and those the server runs with.
#[must_use]
pub fn exports(saved: &ObservabilitySettings, now: &ServerObservability) -> Vec<Export> {
    let export = |signal: OtlpSignal,
                  saved: &str,
                  running: Option<&str>,
                  source: Option<OtlpEndpointSource>,
                  variable: Option<&str>| {
        let origin = match source {
            Some(OtlpEndpointSource::Environment) => Some("an environment variable of the server"),
            Some(OtlpEndpointSource::Bootstrap) => Some("the program that started the server"),
            Some(OtlpEndpointSource::Settings) | None => None,
        };
        Export {
            signal,
            saved: saved.to_owned(),
            running: running.unwrap_or_default().to_owned(),
            fixed_by: running
                .and(origin)
                .map(|origin| variable.unwrap_or(origin).to_owned()),
        }
    };
    vec![
        export(
            OtlpSignal::Traces,
            &saved.otlp_traces_url,
            now.otlp_traces_url.as_deref(),
            now.otlp_traces_source,
            now.otlp_traces_variable.as_deref(),
        ),
        export(
            OtlpSignal::Metrics,
            &saved.otlp_metrics_url,
            now.otlp_metrics_url.as_deref(),
            now.otlp_metrics_source,
            now.otlp_metrics_variable.as_deref(),
        ),
        export(
            OtlpSignal::Logs,
            &saved.otlp_logs_url,
            now.otlp_logs_url.as_deref(),
            now.otlp_logs_source,
            now.otlp_logs_variable.as_deref(),
        ),
    ]
}

fn is_address(text: &str) -> bool {
    let text = text.to_lowercase();
    ["http://", "https://"].into_iter().any(|scheme| {
        text.strip_prefix(scheme)
            .is_some_and(|rest| !rest.is_empty())
    })
}

/// The patch that saves these addresses; `None` when they are saved already. It names only what
/// differs, so that it does not undo what another window saved.
///
/// # Errors
/// Says what is wrong with an address.
pub fn save_exports(
    saved: &ObservabilitySettings,
    wanted: &ObservabilitySettings,
) -> Result<Option<ClientServerSettingsPatch>, String> {
    let changed = |saved: &str, wanted: &str| {
        let wanted = wanted.trim();
        if wanted == saved {
            Ok(None)
        } else if wanted.is_empty() || is_address(wanted) {
            Ok(Some(wanted.to_owned()))
        } else {
            Err(BAD_ADDRESS.to_owned())
        }
    };
    let patch = ClientServerSettingsPatchObservability {
        otlp_traces_url: changed(&saved.otlp_traces_url, &wanted.otlp_traces_url)?,
        otlp_metrics_url: changed(&saved.otlp_metrics_url, &wanted.otlp_metrics_url)?,
        otlp_logs_url: changed(&saved.otlp_logs_url, &wanted.otlp_logs_url)?,
    };
    if patch == ClientServerSettingsPatchObservability::default() {
        return Ok(None);
    }
    Ok(Some(ClientServerSettingsPatch {
        observability: Some(patch),
        ..ClientServerSettingsPatch::default()
    }))
}

/// Whether this address can be tested by this server.
///
/// # Errors
/// Says why it cannot.
pub fn can_check(config: &ServerConfig, address: &str) -> Result<(), String> {
    if !is_address(address) {
        return Err(BAD_ADDRESS.to_owned());
    }
    if config.environment.capabilities.otlp_endpoint_check != Some(true) {
        return Err("This server cannot test an address yet".to_owned());
    }
    Ok(())
}

/// Whether the collector took what was sent to test it, and what happened.
#[must_use]
pub fn checked(result: &OtlpEndpointCheckResult) -> (bool, String) {
    match result {
        OtlpEndpointCheckResult::Accepted(answer) => {
            (true, format!("Connected in {} ms", answer.latency_ms.round()))
        }
        OtlpEndpointCheckResult::Rejected(answer) => {
            (false, format!("Refused with HTTP {}", answer.status))
        }
        OtlpEndpointCheckResult::Unreachable(answer) if answer.timed_out => {
            (false, "Timed out".to_owned())
        }
        OtlpEndpointCheckResult::Unreachable(_) => (false, "Unreachable".to_owned()),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::json;
    use vanish_contracts::EffectOption;

    use super::*;

    fn identity(pid: u64) -> ResourceTelemetryProcessIdentity {
        ResourceTelemetryProcessIdentity {
            pid,
            start_time_ms: 7,
        }
    }

    #[test]
    fn a_process_belongs_to_the_outermost_agent_or_terminal() {
        let started = [
            (1, 0, "vanish-server.exe", "vanish-server.exe", "Server"),
            (2, 1, "node.exe", "claude", "Agent"),
            (3, 2, "bash.exe", "bash.exe", "Below an agent"),
            (4, 1, "pwsh.exe", "pwsh.exe", "Terminal"),
            (5, 4, "codex.exe", "codex.exe", "Below a terminal"),
            (6, 1, "cmd.exe", "cmd.exe", "Agent"),
            (7, 6, "codex.exe", "codex.exe", "Below an agent"),
            (8, 1, "git.exe", "git.exe", "Below the server"),
            (9, 8, "sh.exe", "sh.exe", "Below the server"),
            // Two ids that were used again and now name each other as the parent.
            (10, 11, "a.exe", "a.exe", "Below the server"),
            (11, 10, "b.exe", "b.exe", "Below the server"),
        ];
        let identities = started.map(|(pid, ..)| identity(pid));
        let nodes: Vec<Node<'_>> = started
            .iter()
            .zip(&identities)
            .map(|(&(pid, parent, name, command, _), identity)| Node {
                identity,
                parent,
                category: if pid == 1 {
                    Category::Server
                } else {
                    Category::ServerChild
                },
                name,
                command,
            })
            .collect();
        let shown = describe(&nodes);
        let kinds: Vec<_> = shown.iter().map(|process| process.kind).collect();
        assert_eq!(kinds, started.map(|(.., kind)| kind));
        assert_eq!(shown[1].name, "claude (node.exe)");
        assert_eq!(shown[3].name, "pwsh.exe");
    }

    #[test]
    fn a_process_is_stopped_by_id_and_start_and_may_have_ended_before() {
        let input = stop_input("42:1700", false).unwrap();
        assert_eq!((input.pid, input.start_time_ms), (42, 1700));
        assert_eq!(input.signal, ServerProcessSignal::Sigint);
        assert!(stop_input("42", true).is_none());

        let answer = |signaled, message: &str| {
            stopped(ServerSignalProcessResult {
                pid: 42,
                signal: ServerProcessSignal::Sigint,
                signaled,
                message: EffectOption((!message.is_empty()).then(|| message.to_owned())),
            })
        };
        assert_eq!(answer(true, ""), Ok(None));
        let gone = "Process 42 no longer matches the selected process identity.";
        assert!(answer(false, gone).unwrap().is_some());
        let refused = "Refusing to signal the Vanish server process.";
        assert_eq!(answer(false, refused), Err(refused.to_owned()));
    }

    #[test]
    fn only_changed_addresses_are_saved_and_wrong_ones_are_refused() {
        let saved = ObservabilitySettings {
            otlp_traces_url: "http://a/v1/traces".to_owned(),
            otlp_logs_url: "http://a/v1/logs".to_owned(),
            ..ObservabilitySettings::default()
        };
        assert_eq!(save_exports(&saved, &saved), Ok(None));
        let mut wanted = saved.clone();
        wanted.otlp_logs_url = " ".to_owned();
        let patch = save_exports(&saved, &wanted).unwrap().unwrap();
        assert_eq!(
            serde_json::to_value(patch).unwrap(),
            json!({ "observability": { "otlpLogsUrl": "" } })
        );
        wanted.otlp_metrics_url = "localhost:4318".to_owned();
        assert!(save_exports(&saved, &wanted).is_err());
    }

    #[test]
    fn an_address_set_from_outside_goes_before_the_saved_one() {
        let now: ServerObservability = serde_json::from_value(json!({
            "logsDirectoryPath": "/logs",
            "localTracingEnabled": true,
            "otlpTracesUrl": "http://b/v1/traces",
            "otlpTracesSource": "environment",
            "otlpTracesVariable": "OTEL_EXPORTER_OTLP_ENDPOINT",
            "otlpTracesEnabled": true,
            "otlpMetricsUrl": "http://a/v1/metrics",
            "otlpMetricsSource": "settings",
            "otlpMetricsEnabled": true,
        }))
        .unwrap();
        let shown = exports(&ObservabilitySettings::default(), &now);
        assert_eq!(shown[0].running, "http://b/v1/traces");
        let fixed: Vec<_> = shown.iter().map(|one| one.fixed_by.as_deref()).collect();
        assert_eq!(fixed, [Some("OTEL_EXPORTER_OTLP_ENDPOINT"), None, None]);
    }
}
