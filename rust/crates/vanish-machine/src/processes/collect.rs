//! One reading of the processes below this server, straight from the operating system. Blocking.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::Arc;

/// A process id and the time the process started, which tells it from a later one with that id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Identity {
    pub(crate) pid: u32,
    pub(crate) start_ms: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct Reading {
    pub(crate) identity: Identity,
    pub(crate) ppid: u32,
    pub(crate) name: Arc<str>,
    /// The name, or which agent a script runtime runs. Never the command line: it may hold secrets.
    pub(crate) label: Arc<str>,
    pub(crate) status: &'static str,
    pub(crate) cpu_ms: u64,
    pub(crate) resident_bytes: u64,
    pub(crate) virtual_bytes: u64,
    pub(crate) read_bytes: u64,
    pub(crate) written_bytes: u64,
}

#[derive(Debug, Default)]
pub(crate) struct Collected {
    pub(crate) readings: Vec<Reading>,
    pub(crate) scanned: usize,
    pub(crate) inaccessible: usize,
}

/// Reads `root` and everything it started. `known` returns the names of a process read before.
pub(crate) fn collect(
    root: u32,
    known: &dyn Fn(Identity) -> Option<(Arc<str>, Arc<str>)>,
) -> io::Result<Collected> {
    let table = vanish_terminal::process::process_table()?;
    let mut collected = Collected {
        scanned: table.len(),
        ..Collected::default()
    };
    let mut children: HashMap<u32, Vec<usize>> = HashMap::new();
    for (index, entry) in table.iter().enumerate() {
        if entry.pid != entry.ppid && entry.pid != root {
            children.entry(entry.ppid).or_default().push(index);
        }
    }
    let first = table.iter().position(|entry| entry.pid == root);
    let mut queue: VecDeque<(usize, u64)> = first.map(|index| (index, 0)).into_iter().collect();
    while let Some((index, parent_start)) = queue.pop_front() {
        let Some(entry) = table.get(index) else {
            continue;
        };
        let Some((mut reading, start)) = platform::read(entry.pid, entry.ppid) else {
            collected.inaccessible += 1;
            continue;
        };
        // A process older than its parent belonged to an earlier process with that id.
        if start < parent_start {
            continue;
        }
        (reading.name, reading.label) = known(reading.identity).unwrap_or_else(|| {
            let name: Arc<str> = entry.name.as_str().into();
            let label = agent_label(&name, || platform::command_line(entry.pid));
            (name.clone(), label.map_or(name, Arc::from))
        });
        collected.readings.push(reading);
        let below = children.get(&entry.pid).into_iter().flatten();
        queue.extend(below.map(|&child| (child, start)));
    }
    Ok(collected)
}

/// The agent that a script runtime runs, such as `claude` for `node …/claude/cli.js`.
fn agent_label(name: &str, command_line: impl FnOnce() -> Option<String>) -> Option<&'static str> {
    let runtime = name.to_lowercase();
    let runtime = runtime.strip_suffix(".exe").unwrap_or(&runtime);
    if !matches!(runtime, "node" | "nodejs" | "bun" | "deno") {
        return None;
    }
    let command = command_line()?.to_lowercase();
    ["codex", "claude", "antigravity"]
        .into_iter()
        .find(|agent| command.contains(agent))
}

#[cfg(windows)]
mod platform {
    use super::{Identity, Reading};
    use crate::sys;

    pub(super) fn read(pid: u32, ppid: u32) -> Option<(Reading, u64)> {
        let process = sys::Process::open(pid).ok()?;
        let times = process.times().ok()?;
        let usage = process.usage();
        let reading = Reading {
            identity: Identity {
                pid,
                start_ms: super::start_ms(times.started),
            },
            ppid,
            name: "".into(),
            label: "".into(),
            status: "Runnable",
            cpu_ms: times.cpu / 10_000,
            resident_bytes: usage.resident_bytes,
            virtual_bytes: usage.committed_bytes,
            read_bytes: usage.read_bytes,
            written_bytes: usage.written_bytes,
        };
        Some((reading, times.started))
    }

    pub(super) fn command_line(pid: u32) -> Option<String> {
        sys::Process::open(pid).ok()?.command_line()
    }
}

/// Unix milliseconds of a Windows file time.
#[cfg(windows)]
fn start_ms(file_time: u64) -> u64 {
    (file_time / 10_000).saturating_sub(11_644_473_600_000)
}

#[cfg(unix)]
mod platform {
    use std::fs::read_to_string;
    use std::sync::OnceLock;

    use super::{Identity, Reading};

    /// When the system started, in Unix milliseconds. Read once: it moves with the clock, and a
    /// process would then seem to be another one.
    fn boot_ms() -> u64 {
        static BOOT: OnceLock<u64> = OnceLock::new();
        *BOOT.get_or_init(|| {
            let stat = read_to_string("/proc/stat").unwrap_or_default();
            let line = stat.lines().find_map(|line| line.strip_prefix("btime "));
            line.and_then(|seconds| seconds.trim().parse::<u64>().ok())
                .unwrap_or(0)
                * 1000
        })
    }

    fn ticks_ms(ticks: u64) -> u64 {
        ticks * 1000 / rustix::param::clock_ticks_per_second().max(1)
    }

    pub(super) fn read(pid: u32, ppid: u32) -> Option<(Reading, u64)> {
        let stat = read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The name before it may hold spaces and parentheses.
        let fields: Vec<&str> = stat.get(stat.rfind(')')? + 2..)?.split(' ').collect();
        let number = |index: usize| fields.get(index)?.trim().parse::<u64>().ok();
        let started = number(19)?;
        let io = read_to_string(format!("/proc/{pid}/io")).unwrap_or_default();
        let io = |key: &str| {
            let line = io.lines().find_map(|line| line.strip_prefix(key));
            line.and_then(|bytes| bytes.trim().parse().ok())
                .unwrap_or(0)
        };
        let reading = Reading {
            identity: Identity {
                pid,
                start_ms: boot_ms() + ticks_ms(started),
            },
            ppid,
            name: "".into(),
            label: "".into(),
            status: match *fields.first()? {
                "R" => "Runnable",
                "S" => "Sleeping",
                "D" => "UninterruptibleDiskSleep",
                "Z" => "Zombie",
                "T" => "Stopped",
                "t" => "Tracing",
                "I" => "Idle",
                "X" | "x" => "Dead",
                _ => "Unknown",
            },
            cpu_ms: ticks_ms(number(11)? + number(12)?),
            resident_bytes: number(21)? * rustix::param::page_size() as u64,
            virtual_bytes: number(20)?,
            read_bytes: io("read_bytes:"),
            written_bytes: io("write_bytes:"),
        };
        Some((reading, started))
    }

    pub(super) fn command_line(pid: u32) -> Option<String> {
        let bytes = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        Some(String::from_utf8_lossy(&bytes).replace('\0', " "))
    }
}

/// Ends a process, provided that it is still the one that was read.
#[cfg(windows)]
pub(crate) fn signal(identity: Identity, _kill: bool) -> io::Result<()> {
    // Windows has no signals; Node.js ends the process for both as well.
    crate::sys::terminate(identity.pid, |started| {
        start_ms(started) == identity.start_ms
    })
}

#[cfg(unix)]
pub(crate) fn signal(identity: Identity, kill: bool) -> io::Result<()> {
    use rustix::process::{Pid, Signal, kill_process};
    let gone = || io::Error::new(io::ErrorKind::NotFound, "another process has this id now");
    let same = platform::read(identity.pid, 0).filter(|(now, _)| now.identity == identity);
    same.ok_or_else(gone)?;
    let pid = i32::try_from(identity.pid)
        .ok()
        .and_then(Pid::from_raw)
        .ok_or_else(gone)?;
    kill_process(pid, if kill { Signal::KILL } else { Signal::INT })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_is_named_without_its_command_line() {
        let line =
            || Some("C:\\node.exe C:\\npm\\@openai\\Codex\\bin.js --api-key=secret".to_owned());
        assert_eq!(agent_label("node.exe", line), Some("codex"));
        assert_eq!(
            agent_label("node", || Some("node server.js".to_owned())),
            None
        );
        let unread = || panic!("only script runtimes are looked at");
        assert_eq!(agent_label("codex.exe", unread), None);
    }
}
