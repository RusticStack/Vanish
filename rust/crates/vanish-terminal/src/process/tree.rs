//! A child and everything it starts, ended together: a job object on Windows, a process group
//! elsewhere.

use std::io;
#[cfg(windows)]
use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::process::{Child, Command};

/// SIGTERM to SIGKILL, so a program can remove its lock files (Linux).
const FORCE_KILL_AFTER: Duration = Duration::from_secs(1);
/// A child in uninterruptible sleep survives SIGKILL; stop waiting for it.
const RELEASE_AFTER: Duration = Duration::from_secs(3);

/// The handle to a started tree. Dropping it leaves the processes running. On Windows they end
/// when this process dies without dropping it, so that work a restart repeats does not run twice.
#[derive(Debug)]
pub struct ProcessTree {
    #[cfg(windows)]
    job: Arc<crate::sys::Job>,
    #[cfg(unix)]
    group: rustix::process::Pid,
}

#[derive(Debug)]
pub struct TreeChild {
    pub child: Child,
    pub tree: ProcessTree,
}

impl ProcessTree {
    /// Starts `command` without a console window, so that its descendants can be ended with it.
    pub fn spawn(command: &mut Command) -> io::Result<TreeChild> {
        Self::start(command, true)
    }

    /// The same for a program that must finish what it does when this process dies.
    pub fn spawn_apart(command: &mut Command) -> io::Result<TreeChild> {
        Self::start(command, false)
    }

    #[cfg_attr(
        unix,
        expect(unused_variables, reason = "a process group outlives its owner")
    )]
    fn start(command: &mut Command, dies_with_us: bool) -> io::Result<TreeChild> {
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let job = crate::sys::Job::new()?;
            if dies_with_us {
                job.kill_on_close(true)?;
            }
            // Not suspended until it is in the job: when this process dies meanwhile, it would stay
            // like that for ever. What it starts before it is in the job, `end_early` finds.
            command.creation_flags(CREATE_NO_WINDOW);
            let mut child = command.spawn()?;
            let joined = match child.raw_handle() {
                Some(handle) => job.assign(handle),
                None => Err(io::Error::other("the process exited before it started")),
            };
            if let Err(error) = joined {
                let _ = child.start_kill();
                return Err(error);
            }
            Ok(TreeChild {
                child,
                tree: Self { job: Arc::new(job) },
            })
        }
        #[cfg(unix)]
        {
            command.process_group(0);
            let child = command.spawn()?;
            let group = child
                .id()
                .and_then(|pid| i32::try_from(pid).ok())
                .and_then(rustix::process::Pid::from_raw)
                .ok_or_else(|| io::Error::other("the process exited before it started"))?;
            Ok(TreeChild {
                child,
                tree: Self { group },
            })
        }
    }

    /// Ends every process of the tree at once.
    pub fn kill(&self) {
        #[cfg(windows)]
        let result = self.job.terminate();
        #[cfg(unix)]
        let result = rustix::process::kill_process_group(self.group, rustix::process::Signal::KILL)
            .map_err(io::Error::from);
        if let Err(error) = result {
            tracing::debug!(%error, "failed to kill a process tree");
        }
    }

    /// Ends the tree, asking first where the system can, and waits for the child; on Windows for all
    /// of them, because each holds the folder it runs in until it is gone.
    pub async fn end(&self, child: &mut Child) {
        #[cfg(unix)]
        {
            let asked =
                rustix::process::kill_process_group(self.group, rustix::process::Signal::TERM);
            if asked.is_ok()
                && tokio::time::timeout(FORCE_KILL_AFTER, child.wait())
                    .await
                    .is_ok()
            {
                // Descendants that ignore SIGTERM outlive the child.
                self.kill();
                return;
            }
        }
        #[cfg(windows)]
        let _ = FORCE_KILL_AFTER;
        #[cfg(windows)]
        let members = self.job.retain_others(child.id()).unwrap_or_else(|error| {
            tracing::warn!(%error, "cannot wait for all job members before termination");
            Vec::new()
        });
        self.kill();
        #[cfg(windows)]
        let early = end_early(child);
        #[cfg(windows)]
        let deadline = std::time::Instant::now() + RELEASE_AFTER;
        let gone = async {
            let _ = child.wait().await;
            #[cfg(windows)]
            if !members.is_empty() || !early.is_empty() {
                let _ = tokio::task::spawn_blocking(move || {
                    crate::sys::wait_for_exit(members, early, deadline);
                })
                .await;
            }
        };
        let _ = tokio::time::timeout(RELEASE_AFTER, gone).await;
    }
}

/// Ends what the child, just ended with its job, had started before it was in the job. A child that
/// ended by itself has nobody left who knows its id for sure, and is left out.
#[cfg(windows)]
fn end_early(child: &Child) -> Vec<crate::sys::Known> {
    let Some(program) = child.id() else {
        return Vec::new();
    };
    crate::sys::end_children(program)
        .inspect_err(|error| tracing::debug!(%error, program, "failed to look for early children"))
        .unwrap_or_default()
}

#[cfg(windows)]
impl ProcessTree {
    fn members(&self, program: u32) -> Members {
        Members {
            job: Arc::downgrade(&self.job),
            program,
        }
    }
}

#[cfg(windows)]
impl Drop for ProcessTree {
    fn drop(&mut self) {
        if let Err(error) = self.job.kill_on_close(false) {
            tracing::debug!(%error, "failed to let go of a process tree");
        }
    }
}

/// A program that never outlives its owner: dropping this ends everything the program started,
/// also what is left when the program itself is gone already. On Windows that happens as well when
/// this process is killed.
#[derive(Debug)]
pub struct OwnedChild {
    pub child: Child,
    tree: Option<ProcessTree>,
}

impl OwnedChild {
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        let TreeChild { child, tree } = ProcessTree::spawn(command)?;
        Ok(Self {
            child,
            tree: Some(tree),
        })
    }

    /// Takes a process that a process of this tree has started, and what it starts from now on, as
    /// a tree of its own that can end before this one. `None` where the system cannot do that, and
    /// for a process that is not, or no longer, part of this tree.
    pub fn branch(&self, pid: u32) -> Option<Branch> {
        #[cfg(windows)]
        {
            let part = self.tree.as_ref()?.job.part(pid);
            part.inspect_err(|error| tracing::debug!(%error, pid, "no part of the process tree"))
                .ok()
                .map(|job| Branch {
                    tree: ProcessTree { job: Arc::new(job) },
                    program: pid,
                })
        }
        #[cfg(unix)]
        {
            let _ = pid;
            None
        }
    }

    #[must_use]
    pub fn members(&self) -> Members {
        #[cfg(windows)]
        if let (Some(tree), Some(program)) = (&self.tree, self.child.id()) {
            return tree.members(program);
        }
        #[cfg(unix)]
        if let (Some(_), Some(program)) = (&self.tree, self.child.id()) {
            return Members::launched(program);
        }
        Members::default()
    }

    /// Keep ownership through the wait. Dropping the future during shutdown must still kill the tree.
    pub(super) async fn end(&mut self) {
        if let Some(tree) = &self.tree {
            tree.end(&mut self.child).await;
            self.let_go();
        }
    }

    /// Ends every process of the tree at once and waits for the program.
    pub async fn kill(&mut self) {
        if let Some(tree) = &self.tree {
            tree.kill();
            #[cfg(windows)]
            end_early(&self.child);
        }
        let _ = tokio::time::timeout(RELEASE_AFTER, self.child.wait()).await;
    }

    /// The program did what it was for; what it opened for the user, such as a browser, stays.
    pub fn let_go(&mut self) {
        self.tree = None;
    }
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        if let Some(tree) = &self.tree {
            tree.kill();
            #[cfg(windows)]
            end_early(&self.child);
        }
    }
}

/// See [`OwnedChild::branch`]. Dropping it ends its processes.
#[derive(Debug)]
pub struct Branch {
    tree: ProcessTree,
    #[cfg(windows)]
    program: u32,
}

impl Branch {
    #[must_use]
    pub fn members(&self) -> Members {
        #[cfg(windows)]
        return self.tree.members(self.program);
        #[cfg(unix)]
        Members::default()
    }
}

impl Drop for Branch {
    fn drop(&mut self) {
        self.tree.kill();
    }
}

/// Tells which processes a program has, without keeping any of them. A process stays one of them
/// when what started it has ended. Linux also checks the scope or supervisor of the launch.
#[derive(Debug, Clone, Default)]
pub struct Members {
    #[cfg(windows)]
    job: Weak<crate::sys::Job>,
    #[cfg(unix)]
    started: Option<u64>,
    program: u32,
}

impl Members {
    /// Record the identity while the provider still owns this process.
    #[cfg(unix)]
    pub fn launched(program: u32) -> Self {
        Self {
            program,
            started: super::table::started(program),
        }
    }

    /// The program first and, on Windows, its job members. None if enumeration failed.
    #[must_use]
    pub fn pids(&self) -> Option<Vec<u32>> {
        #[cfg(windows)]
        if let Some(job) = self.job.upgrade() {
            let pids = job
                .pids()
                .inspect_err(|error| tracing::debug!(%error, "cannot enumerate job members"))
                .ok()?;
            let others = pids.into_iter().filter(|pid| *pid != self.program);
            return Some(std::iter::once(self.program).chain(others).collect());
        }
        #[cfg(unix)]
        if self.program != 0 {
            return (self.started? == super::table::started(self.program)?)
                .then(|| vec![self.program]);
        }
        Some(Vec::new())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn waiting() -> Command {
        let mut command = Command::new("ping");
        command
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null());
        command
    }

    #[tokio::test]
    async fn what_a_program_left_running_is_still_one_of_its_processes() {
        let mut command = Command::new("cmd.exe");
        command
            .args(["/d", "/c", "start", "/b", "ping", "-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null());
        let mut shell = OwnedChild::spawn(&mut command).unwrap();
        let (members, program) = (shell.members(), shell.child.id().unwrap());
        shell.child.wait().await.unwrap();
        let pids = members.pids().unwrap();
        assert_eq!(pids[0], program);
        assert!(pids.len() > 1, "{pids:?}");
        drop(shell);
        assert!(members.pids().unwrap().is_empty());
    }

    #[tokio::test]
    async fn what_was_started_before_the_job_was_there_ends_as_well() {
        use tokio::io::AsyncBufReadExt;
        let mut command = Command::new("cmd.exe");
        command
            .args(["/d", "/c", "ping", "-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::piped());
        let mut child = command.spawn().unwrap();
        // Only ping writes, so it runs once there is a line.
        let mut lines = tokio::io::BufReader::new(child.stdout.take().unwrap()).lines();
        lines.next_line().await.unwrap();
        let program = child.id().unwrap();
        let table = crate::sys::process_table().unwrap();
        let (early, _, _) = table.iter().find(|(_, of, _)| *of == program).unwrap();

        let job = crate::sys::Job::new().unwrap();
        job.assign(child.raw_handle().unwrap()).unwrap();
        let tree = ProcessTree { job: Arc::new(job) };
        assert!(
            !tree.job.pids().unwrap().contains(early),
            "ping came before the job"
        );
        tree.end(&mut child).await;
        let left = crate::sys::process_table().unwrap();
        assert!(!left.iter().any(|(pid, _, _)| pid == early));
    }

    #[tokio::test]
    async fn a_dropped_tree_goes_on_and_a_lost_one_ends() {
        let TreeChild { mut child, tree } = ProcessTree::spawn(&mut waiting()).unwrap();
        drop(tree);
        let ended = tokio::time::timeout(Duration::from_millis(500), child.wait()).await;
        assert!(ended.is_err(), "a dropped tree keeps running");
        child.kill().await.unwrap();

        // A crash closes the handle without the drop above.
        let job = crate::sys::Job::new().unwrap();
        job.kill_on_close(true).unwrap();
        let mut child = waiting().spawn().unwrap();
        job.assign(child.raw_handle().unwrap()).unwrap();
        drop(job);
        tokio::time::timeout(Duration::from_secs(5), child.wait())
            .await
            .expect("the child ends with its job")
            .unwrap();
    }
}
