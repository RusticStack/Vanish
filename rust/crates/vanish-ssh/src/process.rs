//! Child processes: no console window, and a kill that takes the helpers `ssh` started with it
//! (`ProxyCommand`, `ProxyJump`), as in vanish-git.

use std::process::Stdio;
use std::time::Duration;

use tokio::process::{Child, Command};

/// A child in uninterruptible sleep survives a kill; stop waiting for it.
const RELEASE_AFTER: Duration = Duration::from_secs(3);
const KEEP_BYTES: usize = 64 * 1024;

#[cfg(windows)]
pub(crate) fn prepare(command: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
}

#[cfg(unix)]
pub(crate) fn prepare(command: &mut Command) {
    command.process_group(0);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
}

/// A running child that is killed, with its descendants, if its owner goes away first.
#[derive(Debug)]
pub(crate) struct Guard(Option<Child>);

impl Guard {
    pub(crate) fn spawn(command: &mut Command) -> std::io::Result<Self> {
        command.kill_on_drop(true);
        command.spawn().map(|child| Self(Some(child)))
    }

    pub(crate) fn child(&mut self) -> Option<&mut Child> {
        self.0.as_mut()
    }

    /// Waits for the exit code. Cancel safe; after it returns the child is gone.
    pub(crate) async fn wait(&mut self) -> std::io::Result<Option<i32>> {
        let Some(child) = self.0.as_mut() else {
            return Ok(None);
        };
        let status = child.wait().await?;
        self.0 = None;
        Ok(status.code())
    }

    pub(crate) fn none() -> Self {
        Self(None)
    }

    pub(crate) async fn kill(mut self) {
        if let Some(child) = self.0.take() {
            terminate(child).await;
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        let Some(child) = self.0.take() else {
            return;
        };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(terminate(child));
        }
    }
}

#[cfg(windows)]
async fn terminate(mut child: Child) {
    if let Some(pid) = child.id() {
        let mut kill = Command::new("taskkill");
        kill.args(["/pid", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null());
        prepare(&mut kill);
        let killed = tokio::time::timeout(RELEASE_AFTER, kill.output()).await;
        if !matches!(killed, Ok(Ok(output)) if output.status.success()) {
            let _ = child.start_kill();
        }
    }
    let _ = tokio::time::timeout(RELEASE_AFTER, child.wait()).await;
}

#[cfg(unix)]
async fn terminate(mut child: Child) {
    use rustix::process::{Pid, Signal, kill_process_group};

    let group = child
        .id()
        .and_then(|pid| i32::try_from(pid).ok())
        .and_then(Pid::from_raw);
    if let Some(group) = group {
        let _ = kill_process_group(group, Signal::KILL);
    }
    let _ = tokio::time::timeout(RELEASE_AFTER, child.wait()).await;
}

/// The last bytes of a stream.
#[derive(Debug, Default)]
pub(crate) struct Tail(Vec<u8>);

impl Tail {
    pub(crate) fn push(&mut self, chunk: &[u8]) {
        self.0.extend_from_slice(chunk);
        if self.0.len() > KEEP_BYTES * 2 {
            self.0.drain(..self.0.len() - KEEP_BYTES);
        }
    }

    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.0[self.0.len().saturating_sub(KEEP_BYTES)..]).into_owned()
    }
}
