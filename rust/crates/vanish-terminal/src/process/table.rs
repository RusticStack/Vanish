//! The processes of the host, without spawning `ps` or PowerShell.

use std::io;

/// The identity of a running agent. The provider owns the launcher. Orphans remain
/// in the control group or become children of the supervisor at root.
#[derive(Debug, Clone)]
pub struct AgentLaunch {
    pub launcher: u32,
    pub root: u32,
    pub program: u32,
    pub started: u64,
    pub control_group: Option<String>,
    pub thread_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessEntry {
    pub pid: u32,
    pub ppid: u32,
    /// The image name (`comm` on Linux).
    pub name: String,
}

#[cfg(windows)]
pub fn process_table() -> io::Result<Vec<ProcessEntry>> {
    Ok(crate::sys::process_table()?
        .into_iter()
        .map(|(pid, ppid, name)| ProcessEntry { pid, ppid, name })
        .collect())
}

/// The name and the fields after it of a `/proc/<pid>/stat` line; the name may hold spaces or
/// parentheses.
#[cfg(unix)]
pub(crate) fn parse_stat(stat: &str) -> Option<(&str, Vec<&str>)> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let fields = stat.get(close + 2..)?.split(' ').collect();
    Some((stat.get(open + 1..close)?, fields))
}

#[cfg(unix)]
pub(crate) fn read_stat(pid: u32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()
}

#[cfg(unix)]
pub(super) fn started(pid: u32) -> Option<u64> {
    let stat = read_stat(pid)?;
    parse_stat(&stat)?.1.get(19)?.parse().ok()
}

#[cfg(unix)]
pub fn process_table() -> io::Result<Vec<ProcessEntry>> {
    let mut processes = Vec::new();
    for entry in std::fs::read_dir("/proc")? {
        let Some(pid) = entry?.file_name().to_str().and_then(|n| n.parse().ok()) else {
            continue;
        };
        // A process that has just exited is simply not listed.
        let Some(stat) = read_stat(pid) else {
            continue;
        };
        if let Some((name, fields)) = parse_stat(&stat)
            && let Some(ppid) = fields.get(1).and_then(|f| f.parse().ok())
        {
            processes.push(ProcessEntry {
                pid,
                ppid,
                name: name.to_owned(),
            });
        }
    }
    Ok(processes)
}

/// The foreground process group of the terminal `pid` is on. Windows has none.
pub fn foreground_group(pid: u32) -> Option<u32> {
    #[cfg(unix)]
    {
        let stat = read_stat(pid)?;
        let (_, fields) = parse_stat(&stat)?;
        fields.get(5)?.parse().ok()
    }
    #[cfg(windows)]
    {
        let _ = pid;
        None
    }
}
