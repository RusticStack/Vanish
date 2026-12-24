//! What the diagnostics page says about a server: its processes and what each of them is, its
//! version, and where its log is. Nothing here asks the server; the binding does.

use std::collections::{HashMap, HashSet};

use vanish_contracts::{
    EditorId, ExecutionEnvironmentPlatform, ExecutionEnvironmentPlatformArch as Arch,
    ExecutionEnvironmentPlatformOs as Os, LaunchEditorInput, ResourceTelemetryHealth,
    ResourceTelemetryHistory, ResourceTelemetryHistoryBucket, ResourceTelemetryHistoryInput,
    ResourceTelemetryProcessCategory as Category, ResourceTelemetryProcessIdentity,
    ResourceTelemetrySnapshot, ResourceTelemetrySourceStatus as Health, ServerProcessSignal,
    ServerSignalProcessInput, ServerSignalProcessResult,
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

/// What a server is, as a report about a fault needs it, and where its log is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    pub version: String,
    /// Such as "Windows x64".
    pub system: String,
    /// The folder on that server.
    pub logs: String,
}

/// None until the server has told how it is set up.
#[must_use]
pub fn facts(server: &ServerSnapshot) -> Option<Facts> {
    let config = server.config.as_deref()?;
    Some(Facts {
        version: config.environment.server_version.clone(),
        system: system(&config.environment.platform),
        logs: config.observability.logs_directory_path.clone(),
    })
}

fn system(platform: &ExecutionEnvironmentPlatform) -> String {
    let os = match platform.os {
        Os::Darwin => "macOS",
        Os::Linux => "Linux",
        Os::Windows => "Windows",
        Os::Unknown => "Unknown system",
    };
    match platform.arch {
        Arch::Other => os.to_owned(),
        arch => format!("{os} {arch}"),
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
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
}
