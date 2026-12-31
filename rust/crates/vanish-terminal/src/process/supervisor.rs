//! One standalone Linux agent, including commands which leave its process group.
//! A separate subreaper per launch makes an orphan our child even after setsid.

use std::ffi::OsString;
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Duration;

use rustix::fs::inotify::WatchFlags;
use rustix::io::Errno;
use rustix::process::{self, Pid, Signal, WaitOptions};
use tokio::signal::unix::{SignalKind, signal};

use super::scope::{Changes, LAUNCH_SCRIPT, LEFTOVER_LIMIT};

pub const COMMAND: &str = "--supervise-agent";

/// The server holds this writer until the supervisor exits, including while it starts.
/// Closing the last handle also signals the supervisor if the server dies without cleanup.
pub(super) struct Lease {
    path: PathBuf,
    _writer: File,
}

impl Lease {
    pub(super) fn create(path: PathBuf) -> io::Result<Self> {
        let writer = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        Ok(Self {
            path,
            _writer: writer,
        })
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The state directory is exclusively held. Unlink only a launch's control file, then
/// wait for its subreaper to finish. A stale PID in a file never authorizes a signal.
pub(super) async fn stop_all(folder: PathBuf) {
    let controls = tokio::task::spawn_blocking(move || -> io::Result<Vec<File>> {
        std::fs::create_dir_all(&folder)?;
        let mut locks = Vec::new();
        for entry in std::fs::read_dir(&folder)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if !name.starts_with("vanish-")
                || !name.ends_with(".scope")
                || !entry.file_type()?.is_file()
            {
                continue;
            }
            if let Ok(file) = File::open(entry.path()) {
                std::fs::remove_file(entry.path()).or_else(|error| {
                    if error.kind() == io::ErrorKind::NotFound {
                        Ok(())
                    } else {
                        Err(error)
                    }
                })?;
                locks.push(file);
            }
        }
        Ok(locks)
    });
    let end = async {
        let locks = controls.await.map_err(io::Error::other)??;
        wait_for_exit(locks).await
    };
    if !matches!(
        tokio::time::timeout(Duration::from_secs(30), end).await,
        Ok(Ok(()))
    ) {
        tracing::warn!("could not confirm that all supervised agents ended");
    }
}

// A blocking lock in spawn_blocking would still hang runtime shutdown after a timeout.
async fn wait_for_exit(locks: Vec<File>) -> io::Result<()> {
    for file in locks {
        loop {
            match file.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) => {
                    tokio::time::sleep(Duration::from_millis(25)).await
                }
                Err(TryLockError::Error(error)) => return Err(error),
            }
        }
    }
    Ok(())
}

/// Entry point of the private helper in the Vanish server executable.
/// It runs before any other children or asynchronous tasks are started.
pub fn supervise_agent(arguments: Vec<OsString>) -> io::Result<ExitCode> {
    let [server, lease, started, command, args @ ..] = arguments.as_slice() else {
        return Err(io::Error::other("invalid supervisor arguments"));
    };
    let server = server
        .to_str()
        .and_then(|s| s.parse().ok())
        .and_then(Pid::from_raw)
        .ok_or_else(|| io::Error::other("invalid server pid"))?;
    let parent = process::getppid()
        .filter(|pid| !pid.is_init())
        .ok_or_else(|| io::Error::other("the launcher ended"))?;
    // The launcher receives signals to its group. Stay alive to reap the children when it dies.
    process::setsid()?;
    process::set_child_subreaper(Some(Pid::INIT))?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut exited = signal(SignalKind::child())?;
            let mut stop = signal(SignalKind::terminate())?;
            process::set_parent_process_death_signal(Some(Signal::TERM))?;
            let lost = Changes::on(
                Path::new(lease),
                WatchFlags::CLOSE_WRITE | WatchFlags::ATTRIB,
            )?;
            let guard = File::open(lease)?;
            guard.try_lock().map_err(io::Error::other)?;
            if process::getppid() != Some(parent) || guard.metadata()?.nlink() == 0 {
                return Err(io::Error::other("the launch was cancelled"));
            }
            process::test_kill_process(server)?;
            let mut program = Command::new("/bin/sh");
            program
                .args(["-c", LAUNCH_SCRIPT, "vanish-agent"])
                .arg(command)
                .args(args)
                .process_group(0);
            let child = program.spawn()?;
            let pid = Pid::from_child(&child);
            let record = format!(
                "{} {} {}",
                parent.as_raw_pid(),
                std::process::id(),
                child.id()
            );
            let published = std::fs::write(started, record);
            let mut result = None;
            if published.is_ok() {
                while collect(pid, &mut result)? && result.is_none() {
                    tokio::select! {
                        _ = exited.recv() => {}
                        _ = stop.recv() => break,
                        () = lost.next() => break,
                    }
                }
            }
            let deadline = tokio::time::Instant::now() + LEFTOVER_LIMIT;
            let mut force = false;
            while collect(pid, &mut result)? {
                end_children(if force { Signal::KILL } else { Signal::TERM })?;
                tokio::select! {
                    _ = exited.recv() => {}
                    () = tokio::time::sleep_until(deadline), if !force => force = true,
                }
            }
            published?;
            Ok(ExitCode::from(result.unwrap_or(1)))
        })
}

/// There is exactly one waiter in this process. A direct child's PID cannot be
/// reassigned before this waiter collects it, even if it exits during the read.
fn end_children(signal: Signal) -> io::Result<()> {
    for task in std::fs::read_dir("/proc/self/task")? {
        let path = task?.path().join("children");
        for number in std::fs::read_to_string(path)?.split_whitespace() {
            let pid = number
                .parse()
                .ok()
                .and_then(Pid::from_raw)
                .ok_or_else(|| io::Error::other("invalid child pid"))?;
            match process::kill_process(pid, signal) {
                Ok(()) | Err(Errno::SRCH) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(())
}

/// Drain all exits after a single (possibly coalesced) SIGCHLD.
fn collect(program: Pid, result: &mut Option<u8>) -> io::Result<bool> {
    loop {
        match process::wait(WaitOptions::NOHANG) {
            Ok(Some((pid, status))) if pid == program => {
                let code = status
                    .exit_status()
                    .or_else(|| status.terminating_signal().map(|n| 128 + n));
                *result = Some(code.and_then(|n| u8::try_from(n).ok()).unwrap_or(1));
            }
            Ok(Some(_)) | Err(Errno::INTR) => {}
            Ok(None) => return Ok(true),
            Err(Errno::CHILD) => return Ok(false),
            Err(error) => return Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_stalled_supervisor_does_not_hold_up_shutdown() {
        let control = tempfile::NamedTempFile::new().unwrap();
        let supervisor = File::open(control.path()).unwrap();
        supervisor.try_lock().unwrap();
        let wait = || wait_for_exit(vec![File::open(control.path()).unwrap()]);
        assert!(
            tokio::time::timeout(Duration::from_secs(1), wait())
                .await
                .is_err()
        );
        drop(supervisor);
        wait().await.unwrap();
    }
}
