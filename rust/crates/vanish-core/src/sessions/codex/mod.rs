//! The Codex bridge: `vanish-codex` behind [`crate::model::ProviderAdapter`]
//! (`Adapters/CodexAdapter.ts`). Records are built with [`super::bridge`].
//!
//! One app-server process serves every Codex thread of an instance. A task owns its state and
//! its event stream ([`process`]), routes each message by native thread id and ends the
//! process once no session is open.
#![warn(unused_variables, dead_code)]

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

/// Today's driver kind.
const DRIVER: &str = "codex";

/// Marks what belongs to an MCP server's process group.
const MCP_SERVER_ENV: &str = "VANISH_MCP_SERVER";

/// One Codex provider instance.
#[derive(Debug, Clone)]
pub struct CodexConfig {
    pub instance_id: ProviderInstanceId,
    /// How to start the app-server: program, `CODEX_HOME`, launch arguments and variables.
    pub launch: Launch,
    /// The instance runs on a ChatGPT plan signed in to this app: no service tiers and no
    /// native subagents.
    pub subscription_sharing: bool,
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

    /// Native thread ids with a live shell worker, for a host that ends the app-server with
    /// everything it started: `Start-Process` can end while such a worker still runs, and closing
    /// the app-server would kill it. The server here ends only the app-server, so it names none.
    fn shell_worker_threads(&self) -> BoxFuture<'_, Vec<String>> {
        Box::pin(std::future::ready(Vec::new()))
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

/// The variable Codex sets on each command it starts, naming the item of that command.
pub const COMMAND_ITEM_ENV: &str = "CODEX_TOOL_CALL_ID";

/// The Codex instance's adapter.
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

    /// Signs an MCP server of a thread in through Codex: the page to open, or `None` when it is
    /// connected already. Codex takes the browser's answer itself and then reconnects the server.
    ///
    /// # Errors
    ///
    /// Fails when no app-server runs or Codex refuses the sign-in.
    pub async fn mcp_sign_in(
        &self,
        native_thread_id: &str,
        server: &str,
    ) -> Result<Option<String>, vanish_codex::Error> {
        let process = self.shared.process.lock().await.clone();
        let codex = process
            .and_then(|process| process.codex().ok())
            .ok_or(vanish_codex::Error::InputEnded)?;
        // A notice can outlive its problem, as when another client signed the server in.
        let status = codex
            .request(
                "mcpServerStatus/list",
                serde_json::json!({
                    "serverName": server,
                    "threadId": native_thread_id,
                    "detail": "toolsAndAuthOnly",
                }),
            )
            .await
            .unwrap_or_default();
        let connected = status["data"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|entry| entry["runtimeStatus"] == "connected");
        if connected {
            return Ok(None);
        }
        let login = codex
            .request(
                "mcpServer/oauth/login",
                serde_json::json!({ "name": server, "threadId": native_thread_id }),
            )
            .await?;
        Ok(login["authorizationUrl"].as_str().map(str::to_owned))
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
