//! The Codex bridge: `vanish-codex` behind [`crate::model::ProviderAdapter`]. Records are built
//! with [`super::bridge`].
//!
//! One app-server process serves every Codex thread of an instance. A single task owns its
//! state and event stream, routes each message by native thread id and ends the process
//! when the last session closes.

mod config;
mod errors;
mod goals;
mod images;
mod input;
mod items;
mod notifications;
mod open;
mod process;
mod records;
mod requests;
mod retry;
mod session;
mod state;
mod subagents;
mod tools;
mod turns;
mod usage;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Weak};

use tokio::sync::Mutex;
use vanish_codex::{Codex, Events, Launch, UsageWindow};
use vanish_contracts::{
    CodexMcpToolApproval, OrchestrationV2ProviderCapabilities, ProviderDriverKind,
    ProviderInstanceId, ServerProviderModel,
};

use crate::Env;
use crate::model::{BoxFuture, OpenSession, Opened, ProviderAdapter, ProviderResult};

use super::THREAD_ENV;
use super::mcp::McpSessions;

use process::Process;

const DRIVER: &str = "codex";

/// Marks what belongs to an MCP server's process group.
const MCP_SERVER_ENV: &str = "VANISH_MCP_SERVER";

#[derive(Debug, Clone)]
pub struct CodexConfig {
    pub instance_id: ProviderInstanceId,
    /// How to start the app-server: program, `CODEX_HOME`, launch arguments and variables.
    pub launch: Launch,
    /// Instances with the same key resume each other's threads: `codex:home:<shared home>`.
    pub continuation_key: String,
    /// False for an instance the user turned off.
    pub enabled: bool,
}

/// What the bridge needs from the server around it.
pub trait CodexHost: McpSessions + 'static {
    /// Starts the app-server. Tests connect to a fake one instead.
    fn connect<'a>(
        &'a self,
        launch: &'a Launch,
    ) -> BoxFuture<'a, Result<(Codex, Events), vanish_codex::Error>> {
        Box::pin(Codex::spawn(launch))
    }

    /// Saves an approved Vanish tool for its project. `false` when it could not be saved.
    fn remember_tool_approval(&self, approval: CodexMcpToolApproval) -> BoxFuture<'_, bool> {
        let _ = approval;
        Box::pin(std::future::ready(false))
    }

    /// The directory attachment files are stored in.
    fn attachments_dir(&self) -> PathBuf;

    /// The instance's published models.
    fn models(&self) -> Vec<ServerProviderModel>;

    /// Whether an organization's rules allow no sandbox but the read-only one.
    fn only_reads(&self) -> bool {
        false
    }

    /// Allowance windows Codex reported.
    fn usage_limits(&self, windows: &[UsageWindow]) {
        let _ = windows;
    }

    /// A `thread/sample` answer. The call leaves no rollout, so its token counts are
    /// only in this answer.
    fn sample_usage(&self, sample: SampleUsage<'_>) {
        let _ = sample;
    }
}

/// One `thread/sample` answer, for the usage records.
#[derive(Debug, Clone, Copy)]
pub struct SampleUsage<'a> {
    pub native_thread_id: &'a str,
    pub native_turn_id: &'a str,
    pub model: &'a str,
    pub service_tier: Option<&'a str>,
    /// With `responseId`, `inputTokens`, `cachedInputTokens` and `outputTokens`.
    pub response: &'a serde_json::Value,
}

pub struct CodexAdapter {
    shared: Arc<Shared>,
}

/// Reaches an adapter for as long as it or one of its sessions lives.
#[derive(Clone)]
pub struct WeakCodexAdapter(Weak<Shared>);

impl WeakCodexAdapter {
    #[must_use]
    pub fn upgrade(&self) -> Option<CodexAdapter> {
        let shared = self.0.upgrade()?;
        Some(CodexAdapter { shared })
    }
}

/// What every session of one instance shares.
struct Shared {
    env: Env,
    host: Arc<dyn CodexHost>,
    config: CodexConfig,
    driver: ProviderDriverKind,
    /// The running app-server.
    process: Mutex<Option<Arc<Process>>>,
    /// The name Codex last took for each native thread. It outlives the app-server, which is
    /// closed whenever no thread is open.
    thread_names: std::sync::Mutex<HashMap<String, String>>,
}

impl Shared {
    fn thread_names(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.thread_names
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl CodexAdapter {
    #[must_use]
    pub fn new(env: Env, host: Arc<dyn CodexHost>, config: CodexConfig) -> Self {
        Self {
            shared: Arc::new(Shared {
                env,
                host,
                config,
                driver: driver(),
                process: Mutex::new(None),
                thread_names: std::sync::Mutex::default(),
            }),
        }
    }

    #[must_use]
    pub fn downgrade(&self) -> WeakCodexAdapter {
        WeakCodexAdapter(Arc::downgrade(&self.shared))
    }

    /// Only an unambiguous active item of this exact app-server can identify a shell.
    #[cfg(unix)]
    pub async fn command_at(
        &self,
        launcher: u32,
        script: &str,
    ) -> Option<(vanish_contracts::ThreadId, String)> {
        let process = self.shared.process.lock().await.clone()?;
        if process.codex().ok()?.processes()?.first() != Some(&launcher) {
            return None;
        }
        let script = script.to_owned();
        process
            .with(move |state| {
                let mut matching = state
                    .turns
                    .values()
                    .flat_map(|turn| {
                        turn.work
                            .commands
                            .iter()
                            .map(move |(id, item)| (&turn.scope.thread_id, id, item))
                    })
                    .filter(|(_, _, item)| item.command == script);
                let (thread, item, _) = matching.next()?;
                matching
                    .next()
                    .is_none()
                    .then(|| (thread.clone(), item.clone()))
            })
            .await
            .ok()
            .flatten()
    }

    /// The host saw the user stop the command of this item, outside a turn's interrupt.
    pub async fn command_stopped(&self, item_id: String) {
        let process = self.shared.process.lock().await.clone();
        if let Some(process) = process {
            // A process that just ended has no command left to mark.
            let _ = process
                .with(move |state| state.command_stopped(&item_id))
                .await;
        }
    }

    /// That stop did not happen: the command's end asks for a new turn again.
    pub async fn command_stop_abandoned(&self, item_id: String) {
        let process = self.shared.process.lock().await.clone();
        if let Some(process) = process {
            // A process that just ended has no command left to mark.
            let _ = process
                .with(move |state| state.user_stopped.remove(&item_id))
                .await;
        }
    }
}

#[allow(clippy::expect_used, reason = "a constant id")]
fn driver() -> ProviderDriverKind {
    ProviderDriverKind::new(DRIVER).expect("constant driver kind")
}

#[allow(
    clippy::expect_used,
    reason = "the file is part of this crate; a test reads it"
)]
static CAPABILITIES: LazyLock<OrchestrationV2ProviderCapabilities> = LazyLock::new(|| {
    serde_json::from_str(include_str!("capabilities.json")).expect("constant capabilities")
});

impl ProviderAdapter for CodexAdapter {
    fn instance_id(&self) -> &ProviderInstanceId {
        &self.shared.config.instance_id
    }

    fn driver(&self) -> &ProviderDriverKind {
        &self.shared.driver
    }

    fn capabilities(&self) -> OrchestrationV2ProviderCapabilities {
        CAPABILITIES.clone()
    }

    fn continuation_key(&self) -> Option<String> {
        Some(self.shared.config.continuation_key.clone())
    }

    fn enabled(&self) -> bool {
        self.shared.config.enabled
    }

    fn open(&self, request: OpenSession) -> BoxFuture<'_, ProviderResult<Opened>> {
        Box::pin(open::open(Arc::clone(&self.shared), request))
    }
}
