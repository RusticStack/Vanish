//! Local servers below known Linux launches. Inspect only their scope or supervised tree.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use vanish_terminal::process::AgentLaunch;

use super::DEVTOOLS_ARGUMENT;
use super::listeners;

use super::stop::{Member as Process, stat};

fn in_scope(group: &Path) -> Option<HashSet<u32>> {
    let mut found = HashSet::new();
    let mut folders = vec![group.to_owned()];
    while let Some(folder) = folders.pop() {
        for line in fs::read_to_string(folder.join("cgroup.procs"))
            .ok()?
            .lines()
        {
            found.insert(line.parse().ok()?);
        }
        for entry in fs::read_dir(folder).ok()? {
            let entry = entry.ok()?;
            if entry.file_type().ok()?.is_dir() {
                folders.push(entry.path());
            }
        }
    }
    Some(found)
}

/// Every thread can start commands. A detached process is still in this tree because
/// the supervisor adopts it on the exit of its parent.
fn below(proc: &Path, root: u32) -> Option<HashSet<u32>> {
    let mut found = HashSet::from([root]);
    let mut pending = vec![root];
    while let Some(pid) = pending.pop() {
        for task in fs::read_dir(proc.join(format!("{pid}/task"))).ok()? {
            let children = fs::read_to_string(task.ok()?.path().join("children")).ok()?;
            for child in children.split_whitespace() {
                let child = child.parse().ok()?;
                if found.insert(child) {
                    if stat(proc, child)?.parent != pid {
                        return None;
                    }
                    pending.push(child);
                }
            }
        }
    }
    Some(found)
}

fn owned(proc: &Path, launch: &AgentLaunch) -> bool {
    stat(proc, launch.root).is_some_and(|root| {
        root.started == launch.started
            && (launch.root == launch.launcher || root.parent == launch.launcher)
    })
}

fn commands(proc: &Path, cgroups: &Path, launch: &AgentLaunch) -> Option<HashMap<u32, Process>> {
    if !owned(proc, launch) {
        return None;
    }
    let members = match &launch.control_group {
        Some(path) => in_scope(&cgroups.join(path.strip_prefix('/')?))?,
        None => below(proc, launch.root)?,
    };
    if !members.contains(&launch.root) || !members.contains(&launch.program) {
        return None;
    }
    let program = stat(proc, launch.program)?;
    if launch.root != launch.program && program.parent != launch.root {
        return None;
    }
    let mut commands = HashMap::new();
    for pid in members {
        if pid == launch.root || pid == launch.program {
            continue;
        }
        let member = stat(proc, pid)?;
        // An agent's own process group includes its tools, not its shell commands.
        if member.group != program.group {
            commands.insert(pid, member);
        }
    }
    if !owned(proc, launch) {
        return None;
    }
    Some(commands)
}

pub(super) struct Server {
    pub(super) pid: u32,
    pub(super) started: u64,
    pub(super) group: u32,
    pub(super) command: Option<String>,
}

pub(super) struct Agent {
    pub(super) launch: AgentLaunch,
    pub(super) servers: Vec<Server>,
    complete: bool,
}

impl Agent {
    fn inspect(
        proc: &Path,
        launch: AgentLaunch,
        members: Option<HashMap<u32, Process>>,
        snapshot: &listeners::Snapshot,
    ) -> Self {
        let mut agent = Self {
            launch,
            servers: Vec::new(),
            complete: false,
        };
        let Some(members) = members else { return agent };
        agent.complete = !members.keys().any(|pid| snapshot.unreadable.contains(pid));
        let pids: HashSet<_> = snapshot.listeners.iter().filter_map(|s| s.pid).collect();
        for pid in pids {
            let Some(process) = members.get(&pid) else {
                continue;
            };
            let args = fs::read(proc.join(format!("{pid}/cmdline"))).ok();
            if !stat(proc, pid)
                .is_some_and(|p| p.started == process.started && p.group == process.group)
            {
                agent.complete = false;
                continue;
            }
            let Some(args) = args else {
                agent.complete = false;
                continue;
            };
            if args
                .split(|b| *b == 0)
                .any(|arg| arg.starts_with(DEVTOOLS_ARGUMENT.as_bytes()))
            {
                continue;
            }
            let group = process.group;
            let command = members.get(&group).and_then(|leader| {
                let bytes = fs::read(proc.join(format!("{group}/cmdline"))).ok()?;
                if stat(proc, group)?.started != leader.started {
                    return None;
                }
                shell_command(&bytes)
            });
            agent.servers.push(Server {
                pid,
                started: process.started,
                group,
                command,
            });
        }
        if !owned(proc, &agent.launch) {
            agent.servers.clear();
            agent.complete = false;
        }
        agent
    }

    /// The provider owns the launcher. A shared launcher protects only the chats using it.
    pub(super) fn activity(agents: &[Self], thread: &str, processes: &[u32]) -> Option<bool> {
        let matches = |agent: &&Self| {
            let id = agent.launch.thread_id.as_deref();
            match processes.first() {
                Some(pid) => agent.launch.launcher == *pid && id.is_none_or(|id| id == thread),
                None => id == Some(thread),
            }
        };
        let mut known = processes.is_empty();
        for agent in agents.iter().filter(matches) {
            if !agent.servers.is_empty() {
                return Some(true);
            }
            if !agent.complete {
                return None;
            }
            known = true;
        }
        known.then_some(false)
    }
}

/// A tool item can be matched only while the group's original shell is still there.
fn shell_command(command: &[u8]) -> Option<String> {
    let mut args = command.split(|b| *b == 0);
    let name = std::str::from_utf8(args.next()?).ok()?.rsplit('/').next()?;
    if !matches!(name, "bash" | "sh" | "dash" | "zsh" | "fish") {
        return None;
    }
    args.find(|flag| matches!(*flag, b"-c" | b"-lc"))?;
    Some(std::str::from_utf8(args.next()?).ok()?.to_owned())
}

#[cfg(unix)]
pub(super) fn scan(
    launches: Vec<AgentLaunch>,
    mut terminals: HashSet<u32>,
) -> Option<(Vec<listeners::Listener>, Vec<Agent>)> {
    let proc = Path::new("/proc");
    let members: Vec<_> = launches
        .into_iter()
        .map(|launch| {
            let processes = commands(proc, Path::new("/sys/fs/cgroup"), &launch);
            if let Some(processes) = &processes {
                terminals.extend(processes.keys().copied());
            }
            (launch, processes)
        })
        .collect();
    let snapshot = listeners::snapshot(&terminals)?;
    let agents = members
        .into_iter()
        .map(|(launch, members)| Agent::inspect(proc, launch, members, &snapshot))
        .collect();
    Some((snapshot.listeners, agents))
}

#[cfg(test)]
mod tests {
    use super::listeners::{Listener, Snapshot};
    use super::*;

    fn process(proc: &Path, pid: u32, parent: u32, group: u32, started: u64, children: &str) {
        let path = proc.join(pid.to_string());
        let task = path.join("task").join(pid.to_string());
        fs::create_dir_all(&task).unwrap();
        fs::write(task.join("children"), children).unwrap();
        let zeros = "0 ".repeat(16);
        fs::write(
            path.join("stat"),
            format!("{pid} (a ) name) S {parent} {group} {zeros}{started} 0"),
        )
        .unwrap();
        fs::write(path.join("cmdline"), "bash\0-lc\0npm start\0").unwrap();
    }

    fn launch() -> AgentLaunch {
        AgentLaunch {
            launcher: 10,
            root: 11,
            program: 12,
            started: 80,
            control_group: None,
            thread_id: Some("chat".into()),
        }
    }

    #[test]
    fn detached_servers_are_protected_until_a_complete_fresh_check() {
        let dir = tempfile::tempdir().unwrap();
        let proc = dir.path();
        process(proc, 11, 10, 11, 80, "12 20");
        process(proc, 12, 11, 12, 81, "13");
        process(proc, 13, 12, 12, 83, "");
        process(proc, 20, 11, 20, 85, "");
        let sockets = |pid, unreadable| Snapshot {
            listeners: vec![Listener { port: 3000, pid }],
            unreadable,
        };
        let query = |launch: AgentLaunch, snapshot: &Snapshot| {
            let members = commands(proc, proc, &launch);
            Agent::inspect(proc, launch, members, snapshot)
        };
        let unreadable = query(launch(), &sockets(None, HashSet::from([20])));
        assert_eq!(Agent::activity(&[unreadable], "chat", &[10]), None);
        let confirmed = query(launch(), &sockets(Some(20), HashSet::new()));
        assert_eq!(confirmed.servers.len(), 1);
        let server = &confirmed.servers[0];
        assert_eq!((server.pid, server.started, server.group), (20, 85, 20));
        assert_eq!(server.command.as_deref(), Some("npm start"));
        assert_eq!(Agent::activity(&[confirmed], "chat", &[10]), Some(true));
        let gone = query(launch(), &sockets(None, HashSet::from([13, 1000])));
        assert_eq!(Agent::activity(&[gone], "chat", &[10]), Some(false));

        let mut shared = launch();
        shared.thread_id = None;
        let shared = query(shared, &sockets(Some(20), HashSet::new()));
        assert_eq!(
            Agent::activity(std::slice::from_ref(&shared), "other", &[10]),
            Some(true)
        );
        assert_eq!(Agent::activity(&[shared], "other", &[999]), None);
        let before = commands(proc, proc, &launch());
        process(proc, 11, 1, 11, 80, "12 20");
        let lost = Agent::inspect(proc, launch(), before, &sockets(None, HashSet::new()));
        assert_eq!(
            Agent::activity(&[lost], "chat", &[10]),
            None,
            "the launcher exited during the scan"
        );
        process(proc, 11, 10, 11, 99, "12 20");
        let reused = query(launch(), &sockets(Some(20), HashSet::new()));
        assert_eq!(Agent::activity(&[reused], "chat", &[10]), None);
    }

    #[test]
    fn the_owned_scope_includes_nested_commands_and_rejects_an_incomplete_read() {
        let dir = tempfile::tempdir().unwrap();
        let proc = dir.path();
        let mut launch = launch();
        launch.program = launch.root;
        launch.control_group = Some("/ours".into());
        process(proc, 11, 10, 11, 80, "");
        process(proc, 20, 1, 20, 85, "");
        let nested = proc.join("ours/subgroup");
        fs::create_dir_all(&nested).unwrap();
        fs::write(proc.join("ours/cgroup.procs"), "11").unwrap();
        assert!(commands(proc, proc, &launch).is_none());
        fs::write(nested.join("cgroup.procs"), "20").unwrap();
        let found = commands(proc, proc, &launch).unwrap();
        assert_eq!(found.len(), 1);
        assert!(found.contains_key(&20));
        fs::write(nested.join("cgroup.procs"), "20\nabc").unwrap();
        assert!(commands(proc, proc, &launch).is_none());
    }
}
