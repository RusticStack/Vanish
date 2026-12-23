//! What the terminal service needs from the rest of the server, and its settings.

use std::any::Any;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use crate::error::TerminalError;
use crate::pty::{NativePty, PtySpawner};
use crate::types::Env;

pub type HostFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The variables a provider instance adds to a terminal, and the inherited ones it removes.
#[derive(Debug, Default)]
pub struct ProviderEnvironment {
    pub env: Option<Env>,
    pub unset: Vec<String>,
}

/// Every method has a default that suits a server without that feature.
pub trait Host: Send + Sync + 'static {
    /// Tries to bring back a missing terminal folder. True means it may exist now.
    fn recover_cwd<'a>(&'a self, _cwd: &'a str) -> HostFuture<'a, bool> {
        Box::pin(async { false })
    }

    /// Held while a terminal is opened in `cwd`, so the workspace is not removed under it.
    fn workspace_lease<'a>(&'a self, _cwd: &'a Path) -> HostFuture<'a, Box<dyn Any + Send>> {
        Box::pin(async { Box::new(()) as Box<dyn Any + Send> })
    }

    /// The environment of a provider instance, merged over `env`.
    fn provider_environment<'a>(
        &'a self,
        provider_instance_id: &'a str,
        _env: Option<Env>,
    ) -> HostFuture<'a, Result<ProviderEnvironment, TerminalError>> {
        Box::pin(async {
            Err(TerminalError::ProviderInstanceNotFound {
                provider_instance_id: provider_instance_id.to_owned(),
            })
        })
    }

    /// The processes running in a terminal, for port discovery; `None` when it is gone.
    fn terminal_processes(&self, _thread_id: &str, _terminal_id: &str, _pids: Option<&[u32]>) {}
}

struct NoHost;

impl Host for NoHost {}

pub struct Options {
    pub logs_dir: PathBuf,
    pub history_line_limit: usize,
    pub history_byte_limit: usize,
    /// What shells inherit.
    pub env: Env,
    pub home: String,
    /// The shell to prefer over the platform's usual one.
    pub shell: Option<String>,
    /// Reported to shells as `TERM_PROGRAM_VERSION`.
    pub version: String,
    pub browser_command: Option<String>,
    pub poll_interval: Duration,
    pub kill_grace: Duration,
    pub max_inactive_sessions: usize,
    pub spawner: Arc<dyn PtySpawner>,
    pub host: Arc<dyn Host>,
    #[cfg(target_os = "linux")]
    pub agent_scopes: Option<Arc<crate::process::AgentScopes>>,
}

impl Options {
    pub fn new(logs_dir: impl Into<PathBuf>) -> Self {
        let env: Env = std::env::vars_os()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.to_string_lossy().into_owned(),
                )
            })
            .collect();
        let home = std::env::home_dir()
            .map(|h| h.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self {
            logs_dir: logs_dir.into(),
            history_line_limit: 5000,
            history_byte_limit: 8 * 1024 * 1024,
            env,
            home,
            shell: None,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            browser_command: None,
            poll_interval: Duration::from_secs(1),
            kill_grace: Duration::from_secs(1),
            max_inactive_sessions: 128,
            spawner: Arc::new(NativePty),
            host: Arc::new(NoHost),
            #[cfg(target_os = "linux")]
            agent_scopes: None,
        }
    }
}
