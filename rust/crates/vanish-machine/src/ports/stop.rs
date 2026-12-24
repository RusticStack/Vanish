//! Ending a local web server with the job it belongs to.

use std::collections::HashSet;

#[derive(Debug, Clone, Copy)]
pub(super) struct Member {
    pub(super) pid: u32,
    pub(super) parent: u32,
    pub(super) group: u32,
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

/// The command that a process with `environ` is, by `variable`: none when `parent` has the same
/// value, so that it was only inherited.
pub(super) fn own_command(environ: &[u8], parent: &[u8], variable: &str) -> Option<String> {
    let value = |environ: &[u8]| {
        let entries = environ.split(|byte| *byte == 0);
        let value = entries
            .filter_map(|entry| entry.strip_prefix(variable.as_bytes())?.strip_prefix(b"="))
            .next()?;
        Some(String::from_utf8_lossy(value).into_owned())
    };
    value(environ).filter(|command| !command.is_empty() && value(parent).as_ref() != Some(command))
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
            // One that ends meanwhile is simply not listed.
            let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
                continue;
            };
            let fields = stat
                .rfind(')')
                .and_then(|end| stat.get(end + 2..))
                .unwrap_or_default();
            let mut fields = fields
                .split(' ')
                .skip(1)
                .map_while(|field| field.parse().ok());
            if let (Some(parent), Some(group)) = (fields.next(), fields.next()) {
                members.push(Member { pid, parent, group });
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

    /// Kills the group when it does not end within three seconds of being asked to.
    pub(crate) async fn finish(group: u32, before: &[Member]) -> io::Result<()> {
        // While one of the first members is still in the group, the id was not given away.
        let is_running = || {
            table().is_ok_and(|now| {
                let mut now = now.iter().filter(|member| member.group == group);
                now.any(|member| {
                    before
                        .iter()
                        .any(|b| b.group == group && b.pid == member.pid)
                })
            })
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
    fn a_command_is_named_by_its_own_variable_only() {
        let command =
            |environ: &str, parent: &str| own_command(environ.as_bytes(), parent.as_bytes(), "ID");
        assert_eq!(command("A=1\0ID=7\0", "ID=6\0").as_deref(), Some("7"));
        assert_eq!(command("ID=7\0", "A=1\0").as_deref(), Some("7"));
        for (environ, parent) in [("ID=7\0", "ID=7\0"), ("ID=\0", ""), ("IDS=7\0", "")] {
            assert_eq!(command(environ, parent), None, "{environ}");
        }
    }

    #[test]
    fn a_group_with_an_agent_a_shell_or_the_server_is_never_ended() {
        let member = |pid, parent, group| Member { pid, parent, group };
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
