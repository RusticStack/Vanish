//! Which listeners an agent started. An agent and every job below it carry its chat in their
//! environment, so a server stays known after the shell that started it has ended.

use std::collections::HashMap;
use std::fs::{read, read_to_string};

use super::stop::{Member, own_command};

/// Set by the crates that start agents and terminals.
const THREAD_ENV: &str = "VANISH_THREAD_ID";
/// Set next to it on a tool server that an agent starts outside its own process group.
const MCP_SERVER_ENV: &str = "VANISH_MCP_SERVER";
/// A browser that an agent drives listens for its tools only.
const DEVTOOLS_ARGUMENT: &str = "--remote-debugging-port=";

/// The chat of each listening process, or `None`. A process keeps the environment it started with,
/// so it is read once for as long as it listens.
#[derive(Default)]
pub(super) struct AgentServers(HashMap<u32, Option<String>>);

impl AgentServers {
    pub(super) fn update(&mut self, pids: &[u32]) {
        let mut before = std::mem::take(&mut self.0);
        for &pid in pids {
            let thread = before.remove(&pid).unwrap_or_else(|| thread_of(pid));
            self.0.insert(pid, thread);
        }
    }

    pub(super) fn thread(&self, pid: u32) -> Option<&str> {
        self.0.get(&pid)?.as_deref()
    }

    pub(super) fn has_any(&self) -> bool {
        self.0.values().any(Option::is_some)
    }

    pub(super) fn forget(&mut self, pid: u32) {
        self.0.remove(&pid);
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }
}

/// The command of an agent that leads the group `leader`. A parent that cannot be read leaves it
/// unknown, since the name may come from there.
pub(super) fn command(leader: u32, table: &[Member], name: &str) -> Option<String> {
    let parent = table.iter().find(|member| member.pid == leader)?.parent;
    let environ = |pid: u32| read(format!("/proc/{pid}/environ")).ok();
    own_command(&environ(leader)?, &environ(parent)?, name)
}

fn variable(environ: &[u8], name: &str) -> Option<String> {
    let value = environ
        .split(|byte| *byte == 0)
        .find_map(|entry| entry.strip_prefix(name.as_bytes())?.strip_prefix(b"="))?;
    Some(String::from_utf8_lossy(value).trim().to_owned())
}

fn thread_of(pid: u32) -> Option<String> {
    let environ = read(format!("/proc/{pid}/environ")).ok()?;
    let thread = variable(&environ, THREAD_ENV).filter(|thread| !thread.is_empty())?;
    let command = read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let mut arguments = command.split(|byte| *byte == 0);
    if arguments.any(|argument| argument.starts_with(DEVTOOLS_ARGUMENT.as_bytes())) {
        return None;
    }
    let own = parent_and_group(pid);
    let is_tool_server = || {
        let (parent, group) = own?;
        let is_marked = group == pid && variable(&environ, MCP_SERVER_ENV).is_some();
        (is_marked && is_agent(parent)).then_some(())
    };
    (!is_agent(pid) && is_tool_server().is_none()).then_some(thread)
}

/// Whether this is an agent itself. Agents are started by this server and run every command in a
/// process group of its own, so what stays in the group of the agent is a part of it.
fn is_agent(pid: u32) -> bool {
    let server = std::process::id();
    let Some((parent, group)) = parent_and_group(pid) else {
        return false;
    };
    parent == server || parent_and_group(group).is_some_and(|(parent, _)| parent == server)
}

fn parent_and_group(pid: u32) -> Option<(u32, u32)> {
    let stat = read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name before it may hold spaces and parentheses.
    let mut fields = stat.get(stat.rfind(')')? + 2..)?.split(' ').skip(1);
    Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
}
