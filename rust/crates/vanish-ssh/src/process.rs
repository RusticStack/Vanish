//! Child processes: no console window, and a kill that takes the helpers `ssh` started with it
//! (`ProxyCommand`, `ProxyJump`), as in vanish-git.

use std::process::Stdio;

use tokio::process::{Child, Command};
use vanish_terminal::process::OwnedChild;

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
pub(crate) struct Guard(Option<OwnedChild>);

impl Guard {
    pub(crate) fn spawn(command: &mut Command) -> std::io::Result<Self> {
        OwnedChild::spawn(command).map(|child| Self(Some(child)))
    }

    pub(crate) fn child(&mut self) -> Option<&mut Child> {
        self.0.as_mut().map(|running| &mut running.child)
    }

    /// Waits for the exit code. Cancel safe; after it returns the child is gone.
    pub(crate) async fn wait(&mut self) -> std::io::Result<Option<i32>> {
        let Some(child) = self.child() else {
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
        if let Some(mut running) = self.0.take() {
            running.kill().await;
        }
    }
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
