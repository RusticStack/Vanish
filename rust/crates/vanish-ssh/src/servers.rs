//! The SSH servers in use: at most one tunnel, and one `ssh` process, per saved server.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use crate::askpass::Secrets;
use crate::error::SshError;
use crate::remote::{ClaudeFiles, Host, Probe, ServerInstall, Stopped};
use crate::ssh::{Ssh, SshOptions};
use crate::target::SshTarget;
use crate::tunnel::{Connection, Link};

#[derive(Debug, Default)]
struct Slot {
    connection: Option<Connection>,
    secrets: Secrets,
    /// Reused so that URLs stored for this server stay valid.
    port: Option<u16>,
}

impl Slot {
    async fn close(&mut self) {
        if let Some(connection) = self.connection.take() {
            self.port = Some(connection.local_port());
            connection.close().await;
        }
    }
}

/// Operations on one server wait for each other, so a reconnect cannot reuse a server that is
/// being stopped.
#[derive(Debug)]
pub struct SshServers {
    ssh: Arc<Ssh>,
    install: Arc<ServerInstall>,
    slots: Mutex<HashMap<String, Arc<tokio::sync::Mutex<Slot>>>>,
}

impl SshServers {
    /// # Errors
    /// If the version or the launcher id of `install` is not usable.
    pub fn new(options: SshOptions, install: ServerInstall) -> Result<Self, SshError> {
        install.check()?;
        Ok(Self {
            ssh: Arc::new(Ssh::new(options)),
            install: Arc::new(install),
            slots: Mutex::default(),
        })
    }

    fn slot(&self, target: &SshTarget) -> Arc<tokio::sync::Mutex<Slot>> {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(slots.entry(target.key()).or_default())
    }

    /// What the user's config makes of `alias`, for display.
    pub async fn resolve(&self, alias: &str) -> SshTarget {
        self.ssh.resolve(alias).await
    }

    /// Signs in and looks at the host. Changes nothing there.
    ///
    /// # Errors
    /// The reason a connection would fail.
    pub async fn test(&self, target: &SshTarget) -> Result<Probe, SshError> {
        let slot = self.slot(target);
        let slot = slot.lock().await;
        let host = Host {
            ssh: &self.ssh,
            target,
            secrets: &slot.secrets,
        };
        host.probe(&self.install.binaries.version).await
    }

    /// The tunnel to the server on `target`, installing or updating and starting it as needed.
    ///
    /// # Errors
    /// The reason it could not be reached or started.
    pub async fn connect(&self, target: &SshTarget) -> Result<Connection, SshError> {
        let slot = self.slot(target);
        let mut slot = slot.lock().await;
        if let Some(connection) = &slot.connection
            && connection.usable(self.ssh.options.timeouts.probe).await
        {
            return Ok(connection.clone());
        }
        slot.close().await;
        let link = Link {
            ssh: Arc::clone(&self.ssh),
            install: Arc::clone(&self.install),
            target: target.clone(),
            secrets: slot.secrets.clone(),
        };
        // Opening can deploy a server and answer password prompts. Keep that state out of
        // callers' stacks, and allocate it only when the tunnel cannot be reused.
        let connection = Box::pin(Connection::open(link, slot.port)).await?;
        slot.port = Some(connection.local_port());
        slot.connection = Some(connection.clone());
        Ok(connection)
    }

    /// The local port to try first for `target`, as saved from an earlier run of the app.
    pub async fn prefer_port(&self, target: &SshTarget, port: u16) {
        self.slot(target).lock().await.port = Some(port);
    }

    /// Sends what Claude needs to the server this app runs on `target`, unless it is there: some
    /// thirty megabytes, so only for a host where Claude is used. Other operations do not wait for
    /// it. `sending` is called once it turns out to be needed.
    ///
    /// # Errors
    /// If the host cannot be reached or does not take it.
    pub async fn ensure_claude(
        &self,
        target: &SshTarget,
        sending: impl FnOnce(),
    ) -> Result<ClaudeFiles, SshError> {
        let secrets = self.slot(target).lock().await.secrets.clone();
        let host = Host {
            ssh: &self.ssh,
            target,
            secrets: &secrets,
        };
        host.ensure_claude(&self.install, sending).await
    }

    /// Puts the required server on the host before an explicit stop and update.
    ///
    /// # Errors
    /// The current connection stays open if this installation cannot update the server.
    pub async fn prepare_update(&self, target: &SshTarget) -> Result<(), SshError> {
        let slot = self.slot(target);
        let slot = slot.lock().await;
        let host = Host {
            ssh: &self.ssh,
            target,
            secrets: &slot.secrets,
        };
        host.prepare_update(&self.install).await
    }

    /// Closes the tunnel. The server on the host keeps running.
    pub async fn disconnect(&self, target: &SshTarget) {
        let slot = self.slot(target);
        let mut slot = slot.lock().await;
        slot.close().await;
        slot.secrets.clear();
    }

    /// Closes the tunnel and stops the server this installation started.
    ///
    /// # Errors
    /// If the host cannot be reached or the server does not stop.
    pub async fn stop(&self, target: &SshTarget) -> Result<Stopped, SshError> {
        self.end(target, false).await
    }

    /// Stops the server and deletes its program from the host. Projects and chats stay.
    ///
    /// # Errors
    /// As [`Self::stop`].
    pub async fn remove(&self, target: &SshTarget) -> Result<Stopped, SshError> {
        self.end(target, true).await
    }

    async fn end(&self, target: &SshTarget, remove: bool) -> Result<Stopped, SshError> {
        let slot = self.slot(target);
        let mut slot = slot.lock().await;
        slot.close().await;
        slot.port = None;
        let host = Host {
            ssh: &self.ssh,
            target,
            secrets: &slot.secrets,
        };
        let stopped = host.stop(self.install.launcher_id.as_deref(), remove).await;
        slot.secrets.clear();
        stopped
    }

    /// Closes every tunnel, on quit.
    pub async fn close_all(&self) {
        let slots: Vec<_> = self
            .slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect();
        for slot in slots {
            slot.lock().await.close().await;
        }
    }
}
