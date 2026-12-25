//! Which listeners the commands of an agent left behind (Windows).

use vanish_terminal::process::ProcessEntry;

/// The shells in which agents run commands. `cmd` is none of them: agents start tool servers such as
/// `npx` with it.
const SHELLS: [&str; 4] = ["bash", "powershell", "pwsh", "sh"];

/// Whether a command of an agent started `pid`. `processes` are the agent, first, and all it started.
/// What an agent starts without a shell, such as a tool server, is a part of it, and it holds on to
/// its parts: a process whose parent has ended is none of them.
pub(super) fn is_of_a_command(table: &[ProcessEntry], processes: &[u32], pid: u32) -> bool {
    let Some((program, others)) = processes.split_first() else {
        return false;
    };
    let mut at = pid;
    // One step for each process at most.
    for _ in others {
        let Some(entry) = table.iter().find(|entry| entry.pid == at) else {
            return false;
        };
        let name = entry.name.to_ascii_lowercase();
        if SHELLS.contains(&name.trim_end_matches(".exe")) {
            return true;
        }
        if entry.ppid == *program {
            return false;
        }
        if !others.contains(&entry.ppid) {
            return true;
        }
        at = entry.ppid;
    }
    false
}

/// Such a browser listens for the tools of the agent only.
#[cfg(windows)]
pub(super) fn is_driven_browser(pid: u32) -> bool {
    let command = crate::sys::Process::open(pid)
        .ok()
        .and_then(|process| process.command_line());
    command.is_some_and(|command| command.contains(super::DEVTOOLS_ARGUMENT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_server_of_an_agent_is_a_part_of_it() {
        let entry = |pid, ppid, name: &str| ProcessEntry {
            pid,
            ppid,
            name: name.to_owned(),
        };
        let table = [
            entry(100, 10, "claude.exe"),
            entry(110, 100, "node.exe"),
            entry(120, 100, "cmd.exe"),
            entry(121, 120, "node.exe"),
            entry(130, 100, "PowerShell.exe"),
            entry(131, 130, "cmd.exe"),
            entry(132, 131, "node.exe"),
            entry(140, 139, "node.exe"),
        ];
        let processes = [100, 110, 120, 121, 130, 131, 132, 140];
        let left = |pid| is_of_a_command(&table, &processes, pid);
        assert_eq!([110, 121].map(left), [false, false], "tool servers");
        assert!(left(132), "below a running shell");
        assert!(left(140), "its shell has ended");
        assert!(!left(150), "it has ended meanwhile");
        assert!(!is_of_a_command(&table, &[], 140));
    }
}
