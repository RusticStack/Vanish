//! The ACP bridge for Antigravity, Devin and Grok Build behind [`crate::model::ProviderAdapter`]. Records
//! are built with [`super::bridge`].
//!
//! Every session has its own program with one native session. A single task owns the program,
//! the turn and the update stream. It wakes only for messages and deadlines. `agy` ends each
//! reply with a `usage_update`, takes a second prompt as steering and can resume on its own
//! after background work. The bridge records those later replies as continuation runs.
//!
//! What needs which `agy`: everything here 1.5.0 (`agy acp`, steering by a second prompt), replies
//! after a turn 1.5.10, copies of a chat 1.5.23 (announced as `session/fork`, see
//! `canForkThread` of an open session), accounts of their own 1.5.30. Releases older than
//! [`vanish_acp::MINIMUM_VERSION`] are refused, because they share one sign-in between profiles.
//!
//! [`super::replay`] uses the same bridge with an agent that lives in this process.

mod background;
mod failure;
mod grep;
mod input;
mod late;
mod open;
mod plans;
mod process;
mod reads;
mod records;
mod requests;
mod session;
mod settings;
mod state;
mod steer;
mod swarm;
mod text;
mod tools;
mod turns;
mod usage;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use vanish_acp::{Agent, Launch, SessionInfo, SessionOptions};
use vanish_contracts::{
    OrchestrationV2ProviderCapabilities, ProviderDriverKind, ProviderInstanceId,
};

use crate::Env;
use crate::model::{BoxFuture, OpenSession, Opened, ProviderAdapter, ProviderResult};

use super::mcp::McpSessions;

const DRIVER: &str = "antigravity";

#[derive(Debug, Clone)]
pub struct AcpConfig {
    pub instance_id: ProviderInstanceId,
    /// How to start the provider's own ACP program.
    pub launch: Launch,
    /// The model of chats that leave the choice to the account.
    pub default_model: Option<String>,
    /// See [`ProviderFacts::continuation_key`](crate::model::ProviderFacts::continuation_key).
    pub continuation_key: Option<String>,
    pub enabled: bool,
}

/// What the bridge needs from the server around it.
pub trait AcpHost: McpSessions + 'static {
    /// Starts the agent and opens the session. The replay provider and tests connect to one in
    /// this process instead.
    fn connect<'a>(
        &'a self,
        options: &'a SessionOptions,
    ) -> BoxFuture<'a, Result<(Agent, SessionInfo), vanish_acp::Error>> {
        Box::pin(Agent::start(options))
    }

    /// The directory attachment files are stored in.
    fn attachments_dir(&self) -> PathBuf;

    /// The agent reported other commands or options for a session in `cwd`. The current values
    /// may be what the chat itself chose: `agy` reports those the same way.
    fn session_changed(&self, cwd: &Path, info: &SessionInfo) {
        let _ = (cwd, info);
    }

    /// The CLI needs a new login to configure the session or answer a prompt.
    fn login_required(&self) {}

    /// The names of the skills a chat in `cwd` offers, which a message names as `$name`.
    fn skills<'a>(&'a self, cwd: &'a Path) -> BoxFuture<'a, HashSet<String>> {
        let _ = cwd;
        Box::pin(std::future::ready(HashSet::new()))
    }
}

/// The agent behind the bridge.
#[derive(Debug, Clone)]
pub(super) struct Agency {
    pub driver: ProviderDriverKind,
    /// The program's name, as shown to people and told to the model.
    pub name: &'static str,
    /// Older releases are refused.
    pub minimum_version: Option<[u32; 3]>,
}

/// The adapter of one instance.
pub struct AcpAdapter {
    shared: Arc<Shared>,
}

/// What every session of one instance shares.
struct Shared {
    env: Env,
    host: Arc<dyn AcpHost>,
    config: AcpConfig,
    agency: Agency,
}

impl AcpAdapter {
    #[must_use]
    pub fn new(env: Env, host: Arc<dyn AcpHost>, config: AcpConfig) -> Self {
        let agency = Agency {
            driver: driver(DRIVER),
            name: "Antigravity",
            minimum_version: Some(vanish_acp::MINIMUM_VERSION),
        };
        Self::of(env, host, config, agency)
    }

    /// Connects a CLI that owns its profile and reports its settings through ACP.
    #[must_use]
    pub fn cli(env: Env, host: Arc<dyn AcpHost>, config: AcpConfig, cli: vanish_acp::Cli) -> Self {
        Self::of(
            env,
            host,
            config,
            Agency {
                driver: driver(cli.driver()),
                name: cli.name(),
                minimum_version: None,
            },
        )
    }

    pub(super) fn of(env: Env, host: Arc<dyn AcpHost>, config: AcpConfig, agency: Agency) -> Self {
        Self {
            shared: Arc::new(Shared {
                env,
                host,
                config,
                agency,
            }),
        }
    }
}

#[allow(clippy::expect_used, reason = "the callers pass constants")]
pub(super) fn driver(kind: &str) -> ProviderDriverKind {
    ProviderDriverKind::new(kind).expect("constant driver kind")
}

#[allow(
    clippy::expect_used,
    reason = "the file is part of this crate; a test reads it"
)]
static CAPABILITIES: LazyLock<OrchestrationV2ProviderCapabilities> = LazyLock::new(|| {
    serde_json::from_str(include_str!("capabilities.json")).expect("constant capabilities")
});

impl Shared {
    fn cli(&self) -> Option<vanish_acp::Cli> {
        vanish_acp::Cli::from_driver(self.agency.driver.as_str())
    }

    fn capabilities(&self) -> OrchestrationV2ProviderCapabilities {
        let mut caps = CAPABILITIES.clone();
        if self.cli().is_some() {
            // A second concurrent prompt is agy steering, not standard ACP.
            caps.turns.supports_active_steering = false;
            caps.tools.supports_background_wait = Some(false);
            caps.subagents.supports_subagents = true;
            caps.subagents.exposes_subagent_thread_ids = true;
            caps.subagents.emits_subagent_lifecycle = true;
            caps.threads.can_rollback_thread = false;
            caps.checkpointing.provider_rollback_returns_snapshot = false;
        }
        caps
    }
}

impl ProviderAdapter for AcpAdapter {
    fn instance_id(&self) -> &ProviderInstanceId {
        &self.shared.config.instance_id
    }

    fn driver(&self) -> &ProviderDriverKind {
        &self.shared.agency.driver
    }

    /// Without a fork: only the running program says whether it can, so the capabilities of an
    /// open session may offer more.
    fn capabilities(&self) -> OrchestrationV2ProviderCapabilities {
        self.shared.capabilities()
    }

    fn continuation_key(&self) -> Option<String> {
        self.shared.config.continuation_key.clone()
    }

    fn enabled(&self) -> bool {
        self.shared.config.enabled
    }

    fn open(&self, request: OpenSession) -> BoxFuture<'_, ProviderResult<Opened>> {
        Box::pin(open::open(Arc::clone(&self.shared), request))
    }
}
