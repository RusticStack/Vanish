//! Ending a local web server with the job it belongs to.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy)]
pub(super) struct Member {
    pub(super) pid: u32,
    pub(super) parent: u32,
    pub(super) group: u32,
    pub(super) started: u64,
}

/// The process group to end for `pid`. Shells and agents give every job a group of its own, so the
/// group is the job. `None` when it also holds the server, something above the server, or something
/// the server started itself, which is an agent or the shell of a terminal.
pub(super) fn stoppable_group(table: &[Member], pid: u32, server: u32) -> Option<u32> {
    let find = |pid: u32| table.iter().find(|member| member.pid == pid);
    let group = find(pid)?.group;
    if group <= 1 {
        return None;
    }
    let mut guarded = HashSet::from([server]);
    let mut above = find(server);
    while let Some(parent) = above
        .map(|member| member.parent)
        .filter(|parent| *parent > 1)
    {
        if !guarded.insert(parent) {
            break;
        }
        above = find(parent);
    }
    let is_guarded = |member: &&Member| guarded.contains(&member.pid) || member.parent == server;
    let mut members = table.iter().filter(|member| member.group == group);
    members.find(is_guarded).is_none().then_some(group)
}

pub(super) fn stat(proc: &Path, pid: u32) -> Option<Member> {
    let bytes = fs::read(proc.join(format!("{pid}/stat"))).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut fields = text.rsplit_once(')')?.1.split_whitespace();
    let parent = fields.nth(1)?.parse().ok()?;
    let group = fields.next()?.parse().ok()?;
    let started = fields.nth(16)?.parse().ok()?;
    Some(Member {
        pid,
        parent,
        group,
        started,
    })
}

#[cfg(unix)]
pub(super) fn unchanged(member: &Member) -> bool {
    stat(Path::new("/proc"), member.pid)
        .is_some_and(|now| now.started == member.started && now.group == member.group)
}

#[cfg(unix)]
pub(super) use unix::{finish, table, terminate};

#[cfg(unix)]
mod unix {
    use std::io;
    use std::time::Duration;

    use rustix::io::Errno;
    use rustix::process::{Pid, Signal, kill_process_group};
    use tokio::time::Instant;

    use super::Member;

    const GRACE: Duration = Duration::from_secs(3);
    const INTERVAL: Duration = Duration::from_millis(250);

    pub(crate) fn table() -> io::Result<Vec<Member>> {
        let mut members = Vec::new();
        for entry in std::fs::read_dir("/proc")? {
            let Some(pid) = entry?
                .file_name()
                .to_str()
                .and_then(|name| name.parse().ok())
            else {
                continue;
            };
            if let Some(member) = super::stat(std::path::Path::new("/proc"), pid) {
                members.push(member);
            }
        }
        Ok(members)
    }

    /// `false` when the whole group has already ended.
    fn signal(group: u32, signal: Signal) -> io::Result<bool> {
        let Some(group) = i32::try_from(group).ok().and_then(Pid::from_raw) else {
            return Ok(false);
        };
        match kill_process_group(group, signal) {
            Ok(()) => Ok(true),
            Err(Errno::SRCH) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    /// Asks the group to end. `false` when it already has.
    pub(crate) fn terminate(group: u32) -> io::Result<bool> {
        signal(group, Signal::TERM)
    }

    /// Kills the group when it does not end within `GRACE` of being asked to.
    pub(crate) async fn finish(group: u32, before: &[Member]) -> io::Result<()> {
        // While one of the first members is still in the group, the id was not given away.
        let is_running = || {
            before
                .iter()
                .filter(|member| member.group == group)
                .any(super::unchanged)
        };
        let deadline = Instant::now() + GRACE;
        while Instant::now() < deadline {
            tokio::time::sleep(INTERVAL).await;
            if !is_running() {
                return Ok(());
            }
        }
        signal(group, Signal::KILL).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_with_an_agent_a_shell_or_the_server_is_never_ended() {
        let member = |pid, parent, group| Member {
            pid,
            parent,
            group,
            started: 0,
        };
        let table = [
            member(50, 1, 50),     // what started the server
            member(100, 50, 50),   // the server
            member(200, 100, 200), // an agent
            member(210, 200, 200), // its own tool server
            member(300, 200, 300), // a command of the agent
            member(301, 300, 300), // the web server below it
            member(400, 100, 400), // a terminal's shell
            member(401, 400, 400), // a job of a shell without job control
            member(500, 1, 500),   // a server whose shell has ended
            member(600, 1, 0),
        ];
        let group = |pid| stoppable_group(&table, pid, 100);
        assert_eq!((group(301), group(500)), (Some(300), Some(500)));
        for guarded in [50, 100, 200, 210, 400, 401, 600, 999] {
            assert_eq!(group(guarded), None, "{guarded}");
        }
    }
}
