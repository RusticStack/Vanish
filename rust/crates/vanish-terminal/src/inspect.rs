//! Whether a terminal's shell is running a command, and which.

use std::collections::{HashMap, HashSet};

use crate::process::ProcessEntry;

const MAX_LABEL_UNITS: usize = 128;

/// The wire limit is in UTF-16 units; a character is never split.
pub(crate) fn truncate_label(value: &str) -> &str {
    let mut units = 0;
    for (at, c) in value.char_indices() {
        units += c.len_utf16();
        if units > MAX_LABEL_UNITS {
            return &value[..at];
        }
    }
    value
}

/// A root with one of these names is still an interactive shell, e.g. after `.bashrc` runs
/// `exec zsh`.
const INTERACTIVE_SHELLS: [&str; 10] = [
    "bash", "zsh", "fish", "sh", "dash", "ksh", "mksh", "tcsh", "csh", "nu",
];

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Activity {
    pub running: bool,
    pub command: Option<String>,
    /// The shell and all its descendants, when a command runs.
    pub pids: Vec<u32>,
}

pub(crate) struct Table {
    names: HashMap<u32, String>,
    children: HashMap<u32, Vec<u32>>,
}

fn command_name(raw: &str, windows: bool) -> Option<&str> {
    let mut name = raw.trim();
    if let Some(inner) = name
        .strip_prefix('[')
        .and_then(|n| n.strip_suffix(']'))
        .or_else(|| name.strip_prefix('(').and_then(|n| n.strip_suffix(')')))
    {
        name = inner.trim();
    }
    let separators: &[char] = if windows { &['\\', '/'] } else { &['/'] };
    name = name.rsplit(separators).next().unwrap_or(name).trim();
    if windows
        && name.len() >= 4
        && name.is_char_boundary(name.len() - 4)
        && name[name.len() - 4..].eq_ignore_ascii_case(".exe")
    {
        name = &name[..name.len() - 4];
    }
    (!name.is_empty()).then_some(name)
}

impl Table {
    pub fn new(processes: Vec<ProcessEntry>) -> Self {
        let mut table = Self {
            names: HashMap::with_capacity(processes.len()),
            children: HashMap::new(),
        };
        for process in processes {
            table
                .children
                .entry(process.ppid)
                .or_default()
                .push(process.pid);
            table.names.insert(process.pid, process.name);
        }
        table
    }

    pub fn contains(&self, pid: u32) -> bool {
        self.names.contains_key(&pid)
    }

    fn name(&self, pid: u32, windows: bool) -> Option<&str> {
        command_name(self.names.get(&pid)?, windows)
    }

    fn children(&self, pid: u32) -> &[u32] {
        self.children.get(&pid).map_or(&[], Vec::as_slice)
    }

    /// Whether only the foreground group can tell a shell-named child from a running command.
    pub fn is_ambiguous(&self, shell_pid: u32, activity: &Activity, windows: bool) -> bool {
        !activity.running && !windows && !self.children(shell_pid).is_empty()
    }

    pub fn inspect(
        &self,
        shell_pid: u32,
        shell: Option<&str>,
        windows: bool,
        foreground_group: Option<u32>,
    ) -> Activity {
        let shell_name = self.name(shell_pid, windows);
        // `exec <command>` replaces the shell, leaving the command itself as the root.
        let root_is_command = !windows
            && shell.zip(shell_name).is_some_and(|(shell, name)| {
                Some(name) != command_name(shell, windows)
                    && !INTERACTIVE_SHELLS.contains(&name.strip_prefix('-').unwrap_or(name))
            });
        // Async prompt themes fork childless shell helpers that are not user commands; a
        // foreground job owns the terminal's process group. Windows never forks, so a
        // shell-named child there is a nested shell.
        let child = if root_is_command {
            Some(shell_pid)
        } else {
            self.children(shell_pid).iter().copied().find(|&pid| {
                windows
                    || shell_name.is_none()
                    || self.name(pid, windows) != shell_name
                    || !self.children(pid).is_empty()
                    || foreground_group.is_some_and(|group| group != shell_pid)
            })
        };
        let Some(child) = child else {
            return Activity::default();
        };
        let mut seen = HashSet::from([shell_pid]);
        let mut pids = vec![shell_pid];
        let mut at = 0;
        while at < pids.len() {
            for &next in self.children(pids[at]) {
                if seen.insert(next) {
                    pids.push(next);
                }
            }
            at += 1;
        }
        Activity {
            running: true,
            command: self
                .name(child, windows)
                .map(|n| truncate_label(n).to_owned()),
            pids,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(entries: &[(u32, u32, &str)]) -> Table {
        Table::new(
            entries
                .iter()
                .map(|&(pid, ppid, name)| ProcessEntry {
                    pid,
                    ppid,
                    name: name.into(),
                })
                .collect(),
        )
    }

    #[test]
    fn names_the_first_command_under_the_shell() {
        let table = table(&[(1, 0, "bash"), (2, 1, "/usr/bin/vim"), (3, 2, "rg")]);
        let activity = table.inspect(1, Some("/bin/bash"), false, None);
        assert_eq!(activity.command.as_deref(), Some("vim"));
        assert_eq!(activity.pids, [1, 2, 3]);
    }

    #[test]
    fn a_childless_shell_helper_counts_only_in_the_foreground() {
        let table = table(&[(1, 0, "zsh"), (2, 1, "zsh")]);
        let idle = table.inspect(1, Some("zsh"), false, None);
        assert!(!idle.running && table.is_ambiguous(1, &idle, false));
        assert!(!table.inspect(1, Some("zsh"), false, Some(1)).running);
        assert!(table.inspect(1, Some("zsh"), false, Some(2)).running);
    }

    #[test]
    fn an_exec_replaced_shell_is_the_command() {
        let table = table(&[(1, 0, "htop")]);
        assert_eq!(
            table
                .inspect(1, Some("/bin/bash"), false, None)
                .command
                .as_deref(),
            Some("htop")
        );
    }

    #[test]
    fn windows_drops_exe_and_counts_nested_shells() {
        let table = table(&[(1, 0, "pwsh.exe"), (2, 1, "pwsh.EXE")]);
        let activity = table.inspect(1, Some("pwsh.exe"), true, None);
        assert_eq!(activity.command.as_deref(), Some("pwsh"));
    }
}
